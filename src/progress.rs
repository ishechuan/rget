//! 进度条模块 - 线程安全的进度显示
//!
//! # Rust 并发核心概念：Arc + Mutex
//!
//! ## 问题场景
//! 多个线程同时更新下载进度：
//! - 线程 1: 下载了 100 字节
//! - 线程 2: 下载了 200 字节
//! - 主线程: 需要读取总进度显示
//!
//! ## 解决方案：Arc + Mutex
//!
//! ```text
//! ┌─────────────────────────────────────────┐
//! │  Arc<ProgressState>                     │
//! │  ┌───────────────────────────────────┐  │
//! │  │  Mutex<u64>                       │  │
//! │  │  ┌─────────────────────────────┐  │  │
//! │  │  │  bytes_downloaded: u64      │  │  │
//! │  │  └─────────────────────────────┘  │  │
//! │  └───────────────────────────────────┘  │
//! └─────────────────────────────────────────┘
//!           │            │
//!       ┌───┴───┐    ┌──┴──┐
//!       │ 线程1 │    │ 线程2│
//!       └───────┘    └─────┘
//! ```
//!
//! ### Arc (Atomic Reference Counting)
//! - **作用**: 允许多个所有者共享同一份数据
//! - **原理**: 原子操作维护引用计数，线程安全
//! - **对比 Rc**: `Rc` 非线程安全，`Arc` 使用原子指令
//!
//! ### Mutex (Mutual Exclusion)
//! - **作用**: 同一时刻只允许一个线程访问数据
//! - **原理**: 获取锁 → 修改数据 → 释放锁
//! - **死锁**: 忘记释放锁会导致死锁，Rust 通过 RAII 自动处理
//!
//! ### 使用模式
//! ```rust
//! use std::sync::{Arc, Mutex};
//! let state = Arc::new(Mutex::new(0));
//! let state1 = Arc::clone(&state);  // 增加引用计数
//!
//! // 线程 1: 更新
//! {
//!     let mut data = state1.lock().unwrap();  // 获取锁
//!     *data += 1;                              // 修改
//!     // drop(data) 时自动释放锁
//! }
//!
//! // 线程 2: 读取
//! let value = state.lock().unwrap();  // 等待锁释放
//! ```

use std::sync::{Arc, Mutex};
use indicatif::{ProgressBar, ProgressStyle};

/// 线程安全的进度状态
///
/// # 为什么使用 Arc<Mutex<T>>?
///
/// ## Arc
/// - 允许多个线程共享同一个进度状态
/// - 当所有克隆都 drop 后，数据才被释放
///
/// ## Mutex
/// - 保护 `bytes_downloaded` 不被并发修改
/// - `lock()` 返回 `MutexGuard`，RAII 自动释放锁
///
/// # 内存布局
/// ```text
/// Arc 包含:
/// - 指针: ────────┐
/// - 引用计数: 2   │
///                ↓
///            ┌──────────┐
///            │  Mutex   │
///            │  ┌────┐  │
///            │  │ 42 │  │
///            │  └────┘  │
///            └──────────┘
/// ```
#[derive(Debug, Clone)]
pub struct ProgressState {
    /// Arc: 共享所有权，Mutex: 内部可变性 + 线程安全
    bytes_downloaded: Arc<Mutex<u64>>,
    /// 总文件大小，用于计算百分比
    total_bytes: u64,
}

impl ProgressState {
    /// 创建新的进度状态
    ///
    /// # 示例
    /// ```rust
    /// # use rget::progress::ProgressState;
    /// let state = ProgressState::new(1024 * 1024);  // 1MB
    /// ```
    pub fn new(total_bytes: u64) -> Self {
        Self {
            bytes_downloaded: Arc::new(Mutex::new(0)),
            total_bytes,
        }
    }

    /// 增加已下载字节数
    ///
    /// # 线程安全
    /// - `lock()` 会阻塞直到获取锁
    /// - 多个线程同时调用时会排队执行
    /// - `MutexGuard` 离开作用域自动释放锁
    ///
    /// # 性能考虑
    /// 频繁 lock/unlock 有开销，可以批量更新：
    /// ```rust
    /// # use rget::progress::ProgressState;
    /// # let state = ProgressState::new(1024);
    /// // 不好的做法: 每次下载一点就更新
    /// # for _ in 0..10 {
    /// #     state.add(1);  // 频繁 lock
    /// # }
    /// # let stream = vec![0u8; 100];
    /// // 好的做法: 累积一批再更新
    /// # let mut buffer = Vec::new();
    /// # for byte in stream {
    /// #     buffer.push(byte);
    /// #     if buffer.len() >= 4096 {
    /// #         state.add(buffer.len() as u64);
    /// #         buffer.clear();
    /// #     }
    /// # }
    /// ```
    pub fn add(&self, bytes: u64) {
        // lock() 返回 Result<MutexGuard, PoisonError>
        // - 成功: 获得锁，返回守卫
        // - 失败: 其他线程 panic 导致锁被污染
        let mut downloaded = self.bytes_downloaded.lock().unwrap();
        *downloaded += bytes;
    }

    /// 获取当前已下载字节数
    ///
    /// # 返回
    /// 当前已下载的总字节数
    pub fn get(&self) -> u64 {
        *self.bytes_downloaded.lock().unwrap()
    }

    /// 获取总字节数
    pub fn total(&self) -> u64 {
        self.total_bytes
    }

    /// 获取进度百分比
    pub fn percent(&self) -> f64 {
        let downloaded = self.get();
        if self.total_bytes == 0 {
            0.0
        } else {
            (downloaded as f64 / self.total_bytes as f64) * 100.0
        }
    }
}

/// 下载进度条
///
/// # 为什么需要这个结构体？
///
/// `indicatif::ProgressBar` 本身不是线程安全的，
/// 所以需要用 `Arc<Mutex<>>` 包装才能在多线程中安全使用。
///
/// # 线程安全策略
/// - `ProgressState`: 跨线程共享状态（Arc<Mutex<T>>）
/// - `ProgressBar`: 主线程独占，通过 channel 接收更新
pub struct DownloadProgress {
    /// 进度状态：多线程共享
    state: ProgressState,
    /// 进度条：主线程更新
    bar: ProgressBar,
}

impl DownloadProgress {
    /// 创建新的进度条
    ///
    /// # 参数
    /// - `total_bytes`: 总文件大小
    /// - `show_progress`: 是否显示进度条
    pub fn new(total_bytes: u64, show_progress: bool) -> Self {
        let state = ProgressState::new(total_bytes);

        // 如果不需要显示进度，创建隐藏的进度条
        if !show_progress || total_bytes == 0 {
            return Self {
                state,
                bar: ProgressBar::hidden(),
            };
        }

        let bar = ProgressBar::new(total_bytes);
        bar.set_style(
            ProgressStyle::default_bar()
                .template(
                    "{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] \
                     {bytes}/{total_bytes} ({eta} @ {bytes_per_sec})",
                )
                .unwrap()
                .progress_chars("##-"),
        );

        Self { state, bar }
    }

    /// 获取进度状态的克隆（用于传递给其他线程）
    ///
    /// # Arc::clone vs 普通克隆
    /// ```rust
    /// # use std::sync::Arc;
    /// let arc = Arc::new(5);
    /// let a = Arc::clone(&arc);  // 只增加引用计数，不复制数据
    /// let b = arc.clone();        // 等价于 Arc::clone
    ///
    /// // 对比普通克隆
    /// let vec = vec![1, 2, 3];
    /// let vec2 = vec.clone();     // 深拷贝，复制所有元素
    /// ```
    ///
    /// # 返回
    /// `ProgressState` 的克隆（共享底层的 Arc<Mutex<u64>>）
    pub fn state(&self) -> ProgressState {
        self.state.clone()
    }

    /// 更新进度条显示
    ///
    /// # 注意
    /// 这个方法应该在主线程定期调用，
    /// 而不是在每个下载线程中调用（避免竞态条件）
    pub fn tick(&self) {
        let downloaded = self.state.get();
        self.bar.set_position(downloaded);
    }

    /// 完成下载
    ///
    /// # 效果
    /// - 停止动画
    /// - 显示最终状态
    pub fn finish(&self) {
        self.bar.finish_with_message("Download complete!");
    }

    /// 下载失败
    pub fn abandon(&self) {
        self.bar.abandon_with_message("Download failed.");
    }

    /// 获取当前进度百分比
    pub fn percent(&self) -> f64 {
        self.state.percent()
    }
}

/// 简单的进度条包装器，用于测试
///
/// # 为什么需要这个？
///
/// 在单元测试中，我们不需要真实的进度条输出，
/// 只需要验证状态更新是否正确。
#[cfg(test)]
pub struct MockProgress {
    state: ProgressState,
}

#[cfg(test)]
impl MockProgress {
    pub fn new(total_bytes: u64) -> Self {
        Self {
            state: ProgressState::new(total_bytes),
        }
    }

    pub fn state(&self) -> ProgressState {
        self.state.clone()
    }

    pub fn get(&self) -> u64 {
        self.state.get()
    }

    pub fn percent(&self) -> f64 {
        self.state.percent()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_progress_state_creation() {
        let state = ProgressState::new(1000);
        assert_eq!(state.get(), 0);
        assert_eq!(state.total(), 1000);
    }

    #[test]
    fn test_progress_state_add() {
        let state = ProgressState::new(1000);
        state.add(100);
        assert_eq!(state.get(), 100);
        state.add(200);
        assert_eq!(state.get(), 300);
    }

    #[test]
    fn test_progress_state_percent() {
        let state = ProgressState::new(1000);
        assert_eq!(state.percent(), 0.0);

        state.add(500);
        assert_eq!(state.percent(), 50.0);

        state.add(500);
        assert_eq!(state.percent(), 100.0);
    }

    #[test]
    fn test_progress_state_zero_total() {
        let state = ProgressState::new(0);
        state.add(100);
        assert_eq!(state.percent(), 0.0);
    }

    #[test]
    fn test_progress_state_clone() {
        let state1 = ProgressState::new(1000);
        let state2 = state1.clone();

        state1.add(100);
        assert_eq!(state2.get(), 100);  // 共享同一个状态

        state2.add(200);
        assert_eq!(state1.get(), 300);
    }

    #[test]
    fn test_download_progress_creation() {
        let progress = DownloadProgress::new(1000, true);
        assert_eq!(progress.state().get(), 0);
    }

    #[test]
    fn test_download_progress_hidden() {
        let progress = DownloadProgress::new(1000, false);
        // 隐藏的进度条不应该有输出
        progress.tick();
        progress.finish();
    }

    #[test]
    fn test_download_progress_zero_size() {
        let progress = DownloadProgress::new(0, true);
        assert_eq!(progress.state().total(), 0);
    }

    #[test]
    fn test_concurrent_progress_updates() {
        use std::thread;

        let state = ProgressState::new(1000);
        let mut handles = vec![];

        // 启动 10 个线程，每个增加 100
        for _ in 0..10 {
            let s = state.clone();
            let handle = thread::spawn(move || {
                for _ in 0..10 {
                    s.add(10);
                }
            });
            handles.push(handle);
        }

        // 等待所有线程完成
        for handle in handles {
            handle.join().unwrap();
        }

        // 验证最终结果
        assert_eq!(state.get(), 1000);
    }

    #[test]
    fn test_mock_progress() {
        let progress = MockProgress::new(1000);
        let state = progress.state();

        state.add(500);
        assert_eq!(progress.get(), 500);
        assert_eq!(progress.percent(), 50.0);
    }
}
