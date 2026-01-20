//! # rget - 并发 HTTP 下载器
//!
//! 这是一个用 Rust 编写的并发下载器，用于学习 Rust 并发编程。
//!
//! ## 特性
//!
//! - 并发分块下载（支持 Range 请求）
//! - 断点续传
//! - 进度显示
//!
//! ## 模块结构
//!
//! - [`config`][]: CLI 参数解析和配置管理
//! - [`error`][]: 错误类型定义
//! - [`client`][]: HTTP 客户端封装
//! - [`chunk`][]: 分块下载实现
//! - [`progress`][]: 线程安全的进度显示
//! - [`downloader`][]: 核心下载逻辑
//! - [`resume`][]: 断点续传管理

pub mod client;
pub mod chunk;
pub mod config;
pub mod downloader;
pub mod error;
pub mod progress;
pub mod resume;

// 导出常用类型
pub use error::{DownloadError, Result};
pub use config::{Args, DownloadConfig};
pub use downloader::Downloader;

/// 库的版本信息
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 获取库的版本
pub fn version() -> &'static str {
    VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version() {
        assert!(!VERSION.is_empty());
        assert_eq!(version(), VERSION);
    }
}
