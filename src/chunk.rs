//! 分块下载模块
//!
//! # 并发下载原理
//!
//! 将一个大文件分成多个块，每个块由独立的任务下载：
//!
//! ```text
//! 文件: 100MB, 并发数: 4, 块大小: 1MB
//!
//! ┌─────────────────────────────────────────────────────┐
//! │  文件 (100MB = 100 chunks)                          │
//! └─────────────────────────────────────────────────────┘
//!   │      │      │      │      │
//!   ▼      ▼      ▼      ▼      ▼
//! ┌────┐ ┌────┐ ┌────┐ ┌────┐ ┌────┐
//! │ #0 │ │ #1 │ │ #2 │ │ #3 │ │ #4 │ ... (共 100 个块)
//! └────┘ └────┘ └────┘ └────┘ └────┘
//!
//! ┌───────────────────────────────────────────────────┐
//! │  Worker 1  │  Worker 2  │  Worker 3  │  Worker 4  │
//! │  下载块 #0  │  下载块 #1  │  下载块 #2  │  下载块 #3  │
//! │    → #4    │    → #5    │    → #6    │    → #7    │
//! │    → #8    │    → #9    │    → #10   │    → #11   │
//! │    ...     │    ...     │    ...     │    ...     │
//! └───────────────────────────────────────────────────┘
//! ```
//!
//! # 任务分配策略
//!
//! ## 工作窃取 (Work Stealing)
//! - 每个 Worker 有一个任务队列
//! - 完成当前任务后，从全局队列获取新任务
//! - 避免某个 Worker 提前空闲
//!
//! ## 在本实现中
//! 使用 `tokio::sync::mpsc` channel 实现：
//! - 主线程：发送所有下载任务到 channel
//! - Worker 线程：从 channel 接收任务并执行
//! - 当 channel 空了，Worker 自动结束

use bytes::Bytes;
use std::ops::Range;
use crate::client::HttpClient;
use crate::error::Result;
use crate::progress::ProgressState;

/// 下载块
///
/// # 字段说明
/// - `index`: 块的序号（从 0 开始），用于确定写入文件的位置
/// - `range`: 字节范围，用于 HTTP Range 请求
/// - `data`: 下载的数据
#[derive(Debug)]
pub struct DownloadChunk {
    /// 块序号，用于计算写入位置: offset = index * chunk_size
    pub index: usize,
    /// 字节范围: [start, end]（闭区间）
    pub range: Range<u64>,
    /// 下载的数据
    pub data: Bytes,
}

impl DownloadChunk {
    /// 创建新的下载块（未下载状态）
    ///
    /// # 参数
    /// - `index`: 块序号
    /// - `start`: 起始字节位置
    /// - `end`: 结束字节位置
    ///
    /// # 示例
    /// ```rust
    /// # use rget::chunk::DownloadChunk;
    /// let chunk = DownloadChunk::new(0, 0, 1023);
    /// assert_eq!(chunk.index, 0);
    /// assert_eq!(chunk.range.start, 0);
    /// assert_eq!(chunk.range.end, 1024);  // 注意：Range 是半开区间 [start, end)
    /// ```
    pub fn new(index: usize, start: u64, end: u64) -> Self {
        // Range<u64> 是半开区间 [start, end)
        // 但 HTTP Range 是闭区间 [start, end]
        // 所以需要 +1
        Self {
            index,
            range: Range { start, end: end + 1 },
            data: Bytes::new(),
        }
    }

    /// 获取块的大小（字节数）
    pub fn size(&self) -> u64 {
        self.range.end - self.range.start
    }

    /// 获取 HTTP Range 请求头值
    ///
    /// # 格式
    /// HTTP Range 是闭区间，所以需要 -1
    /// `bytes=start-end` 其中 end 包含在内
    ///
    /// # 示例
    /// ```rust
    /// # use rget::chunk::DownloadChunk;
    /// let chunk = DownloadChunk::new(0, 0, 1023);
    /// // range: 0..1024 (半开)
    /// // HTTP: bytes=0-1023 (闭区间)
    /// assert_eq!(chunk.to_range_header(), "bytes=0-1023");
    /// ```
    pub fn to_range_header(&self) -> String {
        // HTTP Range: bytes=start-end (闭区间)
        // Rust Range: start..end (半开区间)
        format!("bytes={}-{}", self.range.start, self.range.end - 1)
    }

    /// 下载这个块的数据
    ///
    /// # 异步函数
    /// `async` 表示这个函数可能需要等待网络 I/O
    ///
    /// # await 关键字
    /// `.await` 会暂停当前函数，等待 Future 完成
    ///
    /// # 进度更新
    /// 下载完成后更新进度状态
    pub async fn download(
        &mut self,
        client: &HttpClient,
        url: &str,
        progress: &ProgressState,
    ) -> Result<()> {
        // 发起 Range 请求
        let response = client
            .download_range(url, self.range.start, self.range.end - 1)
            .await?;

        // 获取响应体的字节数
        // `bytes()` 方法返回 `impl Future<Output = Result<Bytes>>`
        let data = response.bytes().await?;

        // 验证数据大小
        let expected_size = self.size();
        let actual_size = data.len() as u64;

        if actual_size != expected_size {
            return Err(crate::error::DownloadError::ChunkSizeMismatch {
                expected: expected_size,
                actual: actual_size as usize,
            });
        }

        self.data = data;

        // 更新进度
        progress.add(actual_size);

        Ok(())
    }
}

/// 块下载任务
///
/// # 作用
/// 包装下载所需的所有信息，可以发送到 channel
#[derive(Debug)]
pub struct ChunkTask {
    /// URL
    pub url: String,
    /// 块信息
    pub chunk: DownloadChunk,
}

impl ChunkTask {
    /// 执行下载任务
    ///
    /// # 为什么需要单独的结构？
    ///
    /// 1. **类型安全**: 编译器确保所有必要参数都存在
    /// 2. **易于扩展**: 将来可以添加重试逻辑、超时控制等
    /// 3. **便于测试**: 可以构造假任务进行测试
    pub async fn execute(
        self,
        client: &HttpClient,
        progress: &ProgressState,
    ) -> Result<DownloadChunk> {
        let mut chunk = self.chunk;
        chunk.download(client, &self.url, progress).await?;
        Ok(chunk)
    }
}

/// 计算文件应该分成多少个块
///
/// # 参数
/// - `file_size`: 文件总大小（字节）
/// - `chunk_size`: 每个块的大小（字节）
///
/// # 计算公式
/// ```text
/// num_chunks = ceil(file_size / chunk_size)
///            = (file_size + chunk_size - 1) / chunk_size
/// ```
///
/// # 示例
/// ```rust
/// # use rget::chunk::calculate_num_chunks;
/// // 100MB 文件, 1MB 块
/// assert_eq!(calculate_num_chunks(100 * 1024 * 1024, 1024 * 1024), 100);
///
/// // 1.5MB 文件, 1MB 块
/// assert_eq!(calculate_num_chunks(1536 * 1024, 1024 * 1024), 2);
///
/// // 512KB 文件, 1MB 块
/// assert_eq!(calculate_num_chunks(512 * 1024, 1024 * 1024), 1);
/// ```
pub fn calculate_num_chunks(file_size: u64, chunk_size: u64) -> usize {
    if file_size == 0 {
        return 0;
    }
    if chunk_size == 0 {
        return 1;
    }
    // 向上取整
    ((file_size + chunk_size - 1) / chunk_size) as usize
}

/// 创建所有下载块
///
/// # 参数
/// - `file_size`: 文件总大小
/// - `chunk_size`: 每个块的大小
///
/// # 返回
/// `Vec<DownloadChunk>` 包含所有块的列表
///
/// # 示例
/// ```rust
/// # use rget::chunk::create_chunks;
/// // 10MB 文件, 1MB 块 → 10 个块
/// let chunks = create_chunks(10 * 1024 * 1024, 1024 * 1024);
/// assert_eq!(chunks.len(), 10);
///
/// // 验证第一个块
/// assert_eq!(chunks[0].index, 0);
/// assert_eq!(chunks[0].range.start, 0);
/// assert_eq!(chunks[0].range.end, 1024 * 1024);
///
/// // 验证最后一个块
/// assert_eq!(chunks[9].index, 9);
/// assert_eq!(chunks[9].range.start, 9 * 1024 * 1024);
/// assert_eq!(chunks[9].range.end, 10 * 1024 * 1024);
/// ```
pub fn create_chunks(file_size: u64, chunk_size: u64) -> Vec<DownloadChunk> {
    let num_chunks = calculate_num_chunks(file_size, chunk_size);
    let mut chunks = Vec::with_capacity(num_chunks);

    for i in 0..num_chunks {
        let start = (i as u64) * chunk_size;
        // 最后一块可能小于 chunk_size
        let end = std::cmp::min(start + chunk_size - 1, file_size - 1);
        chunks.push(DownloadChunk::new(i, start, end));
    }

    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chunk_creation() {
        let chunk = DownloadChunk::new(0, 0, 1023);
        assert_eq!(chunk.index, 0);
        assert_eq!(chunk.range.start, 0);
        assert_eq!(chunk.range.end, 1024);
        assert_eq!(chunk.size(), 1024);
    }

    #[test]
    fn test_chunk_range_header() {
        let chunk = DownloadChunk::new(0, 0, 1023);
        assert_eq!(chunk.to_range_header(), "bytes=0-1023");

        let chunk = DownloadChunk::new(5, 1024, 2047);
        assert_eq!(chunk.to_range_header(), "bytes=1024-2047");
    }

    #[test]
    fn test_chunk_last_block_smaller() {
        // 文件 1.5MB, 块大小 1MB
        // 最后一块只有 0.5MB
        let chunk = DownloadChunk::new(1, 1024 * 1024, 1536 * 1024 - 1);
        assert_eq!(chunk.size(), 512 * 1024);
    }

    #[test]
    fn test_calculate_num_chunks() {
        // 整除
        assert_eq!(calculate_num_chunks(100, 10), 10);
        assert_eq!(calculate_num_chunks(1000, 100), 10);

        // 向上取整
        assert_eq!(calculate_num_chunks(105, 10), 11);
        assert_eq!(calculate_num_chunks(101, 100), 2);

        // 边界情况
        assert_eq!(calculate_num_chunks(0, 10), 0);
        assert_eq!(calculate_num_chunks(10, 0), 1);
        assert_eq!(calculate_num_chunks(10, 100), 1);
    }

    #[test]
    fn test_create_chunks_exact_division() {
        // 10MB 文件, 1MB 块 → 10 个完整块
        let chunks = create_chunks(10 * 1024 * 1024, 1024 * 1024);
        assert_eq!(chunks.len(), 10);

        // 验证每个块
        for (i, chunk) in chunks.iter().enumerate() {
            assert_eq!(chunk.index, i);
            assert_eq!(chunk.range.start, (i as u64) * 1024 * 1024);
            assert_eq!(chunk.range.end, ((i as u64) + 1) * 1024 * 1024);
            assert_eq!(chunk.size(), 1024 * 1024);
        }
    }

    #[test]
    fn test_create_chunks_with_remainder() {
        // 1.5MB 文件, 1MB 块 → 2 个块，最后一个不完整
        let chunks = create_chunks(1536 * 1024, 1024 * 1024);
        assert_eq!(chunks.len(), 2);

        // 第一块: 1MB
        assert_eq!(chunks[0].size(), 1024 * 1024);

        // 第二块: 0.5MB
        assert_eq!(chunks[1].size(), 512 * 1024);
    }

    #[test]
    fn test_create_chunks_single_chunk() {
        // 文件小于块大小 → 只有一个块
        let chunks = create_chunks(512 * 1024, 1024 * 1024);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].size(), 512 * 1024);
    }

    #[test]
    fn test_create_chunks_empty_file() {
        let chunks = create_chunks(0, 1024);
        assert_eq!(chunks.len(), 0);
    }

    #[test]
    fn test_create_chunks_large_file() {
        // 100MB 文件, 1MB 块
        let chunks = create_chunks(100 * 1024 * 1024, 1024 * 1024);
        assert_eq!(chunks.len(), 100);

        // 验证最后一块的结束位置
        let last_chunk = &chunks[chunks.len() - 1];
        assert_eq!(last_chunk.range.end, 100 * 1024 * 1024);
    }

    #[test]
    fn test_chunk_task_creation() {
        let chunk = DownloadChunk::new(0, 0, 1023);
        let task = ChunkTask {
            url: "https://example.com/file".to_string(),
            chunk,
        };
        assert_eq!(task.url, "https://example.com/file");
        assert_eq!(task.chunk.index, 0);
    }
}
