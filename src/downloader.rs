//! 下载器模块 - 并发下载核心逻辑
//!
//! # Rust 异步编程核心概念
//!
//! ## Future
//! `Future` 是一个可能还没有完成的计算：
//! ```rust
//! use std::pin::Pin;
//! use std::task::{Context, Poll};
//! trait Future {
//!     type Output;
//!     fn poll(self: Pin<&mut Self>, cx: &mut Context) -> Poll<Self::Output>;
//! }
//! ```
//!
//! ## async/await
//! - `async fn`: 返回一个 `Future` 而不是直接执行
//! - `.await`: 等待 Future 完成（让出 CPU 控制权）
//!
//! ## tokio::spawn
//! 在后台运行一个新的异步任务：
//! ```rust
//! # async fn example() {
//! let handle = tokio::spawn(async move {
//!     // 异步代码
//!     42
//! });
//! let result = handle.await.unwrap();  // 等待任务完成
//! # }
//! ```
//!
//! # mpsc Channel
//! 多生产者单消费者通道，用于线程间通信：
//! ```text
//! ┌─────────┐                    ┌─────────┐
//! │ Sender  │ ──────────────────> │ Receiver│
//! └─────────┘                    └─────────┘
//!     │                                │
//!     └── clone() ──> 可以有多个 Sender
//! ```

use std::io::SeekFrom;
use tokio::fs::File;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use futures::StreamExt;

use crate::chunk::{create_chunks, ChunkTask};
use crate::client::HttpClient;
use crate::config::DownloadConfig;
use crate::error::{DownloadError, Result};
use crate::progress::DownloadProgress;
use crate::resume::ResumeManager;

/// 下载器
///
/// # 生命周期
/// 1. 检查服务器（是否支持 Range、文件大小）
/// 2. 创建文件并预分配空间
/// 3. 启动 Worker 线程
/// 4. 发送下载任务
/// 5. 收集下载的数据并写入文件
/// 6. 完成下载
pub struct Downloader {
    /// HTTP 客户端
    client: HttpClient,
    /// 下载配置
    config: DownloadConfig,
    /// 进度条
    progress: DownloadProgress,
}

impl Downloader {
    /// 创建新的下载器
    ///
    /// # 示例
    /// ```rust
    /// # use rget::downloader::Downloader;
    /// # use rget::config::DownloadConfig;
    /// # async fn test() -> Result<(), Box<dyn std::error::Error>> {
    /// let config = DownloadConfig {
    ///     url: "https://example.com/file.zip".to_string(),
    ///     output: std::path::PathBuf::from("file.zip"),
    ///     concurrent: 4,
    ///     chunk_size: 1024 * 1024,
    ///     limit: None,
    ///     resume: true,
    ///     show_progress: true,
    /// };
    /// let downloader = Downloader::new(config);
    /// # Ok(())
    /// # }
    /// ```
    pub fn new(config: DownloadConfig) -> Self {
        // 检查服务器并获取文件大小
        // 注意：这里我们暂时用 0 初始化，稍后会更新

        Self {
            client: HttpClient::new(),
            config,
            progress: DownloadProgress::new(0, false), // 临时创建
        }
    }

    /// 检查服务器能力
    ///
    /// # 返回
    /// `(supports_range, file_size)`
    async fn check_server(&self) -> Result<(bool, u64)> {
        self.client.check_server(&self.config.url).await
    }

    /// 创建输出文件并预分配空间
    ///
    /// # 为什么要预分配？
    /// 1. **性能**: 避免文件碎片
    /// 2. **即时反馈**: 磁盘空间不足可以立即发现
    /// 3. **支持随机写入**: 可以直接 seek 到任意位置写入
    ///
    /// # 实现
    /// 在 Unix 系统使用 `fallocate`，Windows 使用 `SetEndOfFile`
    async fn create_file(&self, size: u64) -> Result<File> {
        let path = &self.config.output;

        // 确保父目录存在
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        // 创建文件（覆盖已存在的）
        let file = File::create(path).await?;

        // 预分配空间
        // set_len 会将文件扩展到指定大小，填充零
        file.set_len(size).await?;

        Ok(file)
    }

    /// 并发下载文件
    ///
    /// # 流程
    /// ```text
    /// 1. 检查服务器 → 支持 Range? 文件大小?
    /// 2. 检查断点续传 → 是否需要恢复?
    /// 3. 创建/打开文件 → 预分配空间
    /// 4. 创建块列表 → 根据文件大小和块大小
    /// 5. 启动 Workers → 根据并发数
    /// 6. 分发任务 → 通过 channel
    /// 7. 收集结果 → 每个 Worker 返回下载的块
    /// 8. 写入文件 → 随机写入对应位置
    /// ```
    pub async fn download(&mut self) -> Result<()> {
        // 1. 检查服务器
        let (supports_range, file_size) = self.check_server().await?;

        // 初始化进度条
        self.progress = DownloadProgress::new(file_size, self.config.show_progress);

        // 2. 如果不支持 Range，使用简单下载
        if !supports_range {
            return self.download_simple().await;
        }

        // 3. 断点续传检查
        let resume_manager = ResumeManager::new(&self.config.output);
        let mut start_offset = 0u64;

        if self.config.resume {
            match resume_manager.check_resume().await {
                Ok(Some(downloaded)) => {
                    start_offset = downloaded;
                    if start_offset > 0 {
                        eprintln!("Resuming download from byte {}", start_offset);
                    }
                }
                Ok(None) => {
                    // 没有可恢复的下载，从头开始
                }
                Err(e) => {
                    eprintln!("Resume check failed: {}, starting fresh", e);
                }
            }
        }

        // 4. 创建文件（如果需要）
        let mut file = if start_offset > 0 && self.config.output.exists() {
            // 打开已存在的文件继续写入
            let f = File::open(&self.config.output).await?;
            // 确保文件大小正确
            f.set_len(file_size).await?;
            f
        } else {
            // 创建新文件
            self.create_file(file_size).await?
        };

        // 5. 创建下载块（只创建需要下载的块）
        let chunks = create_chunks(file_size, self.config.chunk_size);

        // 过滤掉已经下载的块
        let chunks_to_download: Vec<_> = chunks
            .into_iter()
            .filter(|chunk| {
                let chunk_end = (chunk.index as u64 + 1) * self.config.chunk_size;
                chunk_end > start_offset
            })
            .collect();

        // 如果所有块都已下载，直接完成
        if chunks_to_download.is_empty() {
            self.progress.finish();
            println!("\nDownloaded: {} (already complete)", self.config.output.display());
            return Ok(());
        }

        // 根据实际块数调整并发数
        let concurrent = self.config.concurrent.min(chunks_to_download.len());
        if concurrent < chunks_to_download.len() {
            eprintln!(
                "Warning: Reducing concurrent downloads from {} to {} (file has only {} chunks)",
                self.config.concurrent, concurrent, chunks_to_download.len()
            );
        }

        // 6. 创建任务列表并使用 futures 进行并发下载
        let progress = self.progress.state();
        let client = self.client.clone();
        let url = self.config.url.clone();

        // 收集所有下载任务
        let mut tasks = Vec::new();
        for chunk in chunks_to_download {
            let task = ChunkTask {
                url: url.clone(),
                chunk,
            };
            tasks.push(task);
        }

        // 使用 buffer_unlimited 控制并发数
        let mut results = Vec::new();
        let mut task_stream = futures::stream::iter(tasks).map(|task| {
            let client = client.clone();
            let progress = progress.clone();
            let url = task.url.clone();

            tokio::spawn(async move {
                let mut chunk = task.chunk;
                chunk.download(&client, &url, &progress).await?;
                Ok::<_, DownloadError>(chunk)
            })
        }).buffer_unordered(concurrent);

        // 等待所有任务完成
        while let Some(result) = task_stream.next().await {
            match result {
                Ok(Ok(chunk)) => results.push(chunk),
                Ok(Err(e)) => eprintln!("Download error: {}", e),
                Err(e) => eprintln!("Task error: {}", e),
            }
            // 更新进度条
            self.progress.tick();
        }

        // 7. 写入文件（按顺序写入）
        results.sort_by_key(|c| c.index);
        for chunk in results {
            // Seek 到块的位置
            file.seek(SeekFrom::Start(
                chunk.index as u64 * self.config.chunk_size,
            ))
            .await?;
            // 写入数据
            file.write_all(&chunk.data).await?;
        }

        // 8. 完成
        self.progress.finish();
        println!("\nDownloaded: {}", self.config.output.display());

        Ok(())
    }

    /// 简单下载（不支持 Range 的情况）
    ///
    /// # 单线程下载
    /// 当服务器不支持 Range 时，使用传统的单线程下载
    async fn download_simple(&mut self) -> Result<()> {
        let response = self.client.download_full(&self.config.url).await?;

        let total_bytes = response.content_length().unwrap_or(0);
        self.progress = DownloadProgress::new(total_bytes, self.config.show_progress);

        // 创建文件
        let mut file = self.create_file(total_bytes).await?;

        // 使用进度条包装响应
        let progress = self.progress.state();

        // 下载并写入
        // 注意：这里简化处理，实际应该用流式读取
        let bytes = response.bytes().await?;
        progress.add(bytes.len() as u64);
        file.write_all(&bytes).await?;

        self.progress.finish();
        println!("\nDownloaded: {}", self.config.output.display());

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_downloader_creation() {
        let config = DownloadConfig {
            url: "https://example.com/file.zip".to_string(),
            output: PathBuf::from("test.zip"),
            concurrent: 4,
            chunk_size: 1024 * 1024,
            limit: None,
            resume: true,
            show_progress: true,
        };
        let downloader = Downloader::new(config);
        assert_eq!(downloader.config.concurrent, 4);
    }

    #[tokio::test]
    async fn test_create_file() {
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let file_path = dir.path().join("test.txt");

        let config = DownloadConfig {
            url: "https://example.com/file.zip".to_string(),
            output: file_path.clone(),
            concurrent: 4,
            chunk_size: 1024,
            limit: None,
            resume: true,
            show_progress: false,
        };

        let downloader = Downloader::new(config);

        // 创建 1MB 的文件
        let file = downloader.create_file(1024 * 1024).await.unwrap();
        file.sync_all().await.unwrap();

        // 验证文件大小
        let metadata = tokio::fs::metadata(&file_path).await.unwrap();
        assert_eq!(metadata.len(), 1024 * 1024);
    }

    #[test]
    fn test_calculate_concurrent() {
        let concurrent = 4;

        // 块数 >= 并发数
        assert_eq!(concurrent.min(10), 4);

        // 块数 < 并发数
        assert_eq!(concurrent.min(2), 2);
    }

    #[tokio::test]
    async fn test_create_file_creates_parent_dirs() {
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let file_path = dir.path().join("subdir").join("test.txt");

        let config = DownloadConfig {
            url: "https://example.com/file.zip".to_string(),
            output: file_path.clone(),
            concurrent: 4,
            chunk_size: 1024,
            limit: None,
            resume: true,
            show_progress: false,
        };

        let downloader = Downloader::new(config);

        // 创建文件（父目录应该自动创建）
        let _file = downloader.create_file(1024).await.unwrap();

        assert!(file_path.exists());
    }

    #[tokio::test]
    async fn test_create_file_zero_size() {
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let file_path = dir.path().join("empty.txt");

        let config = DownloadConfig {
            url: "https://example.com/file.zip".to_string(),
            output: file_path.clone(),
            concurrent: 4,
            chunk_size: 1024,
            limit: None,
            resume: true,
            show_progress: false,
        };

        let downloader = Downloader::new(config);

        // 创建 0 字节的文件
        let file = downloader.create_file(0).await.unwrap();
        file.sync_all().await.unwrap();

        let metadata = tokio::fs::metadata(&file_path).await.unwrap();
        assert_eq!(metadata.len(), 0);
    }

    #[test]
    fn test_downloader_config_clone() {
        let config = DownloadConfig {
            url: "https://example.com/file.zip".to_string(),
            output: PathBuf::from("test.zip"),
            concurrent: 8,
            chunk_size: 2 * 1024 * 1024,
            limit: Some(1024 * 1024),
            resume: false,
            show_progress: false,
        };
        let config_clone = config.clone();
        assert_eq!(config_clone.concurrent, 8);
        assert_eq!(config_clone.chunk_size, 2 * 1024 * 1024);
        assert_eq!(config_clone.limit, Some(1024 * 1024));
        assert_eq!(config_clone.resume, false);
    }
}
