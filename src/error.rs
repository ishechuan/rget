//! 错误类型定义
//!
//! # Rust 错误处理核心概念
//!
//! ## 1. 错误分类
//! - `Result<T, E>`: 可恢复的错误（如文件未找到、网络超时）
//! - `panic!`: 不可恢复的错误（如数组越界、空指针解引用）
//!
//! ## 2. thiserror 宏
//! `#[derive(Error)]` 自动实现 `std::error::Error` trait：
//! - `Display`: 提供 user-facing 错误描述
//! - `Debug`: 提供 developer-facing 错误详情
//! - `error()`: 实现 `Error` trait 的 source() 方法
//!
//! ## 3. 常用宏属性
//! - `#[error("...")]`: 定义 Display 格式字符串
//! - `#[error(transparent)]`: 直接使用内部类型的 Display
//! - `#[from]`: 自动实现 `From<E>` 转换，支持 `?` 运算符

use std::fmt;
use std::io;
use thiserror::Error;

/// 项目的统一错误类型
///
/// # 设计原则
/// 1. **具体化**: 每种错误情况对应一个变体，便于精确处理
/// 2. **层级化**: 使用 source() 链式追踪错误根源
/// 3. **自包含**: 错误信息包含所有必要的上下文
#[derive(Error, Debug)]
pub enum DownloadError {
    /// URL 无效或格式错误
    ///
    /// # 示例
    /// ```
    /// # use rget::error::DownloadError;
    /// let url = "not a url";
    /// let result = url.parse::<reqwest::Url>()
    ///     .map_err(|e| DownloadError::InvalidUrl(url.to_string(), e));
    /// ```
    InvalidUrl(String, #[source] url::ParseError),

    /// HTTP 请求失败（网络错误、DNS 解析失败等）
    ///
    /// `transparent` 表示直接使用 reqwest::Error 的 Display 实现，
    /// 不需要额外的格式化字符串。
    RequestFailed(#[from] reqwest::Error),

    /// 文件操作失败（打开、写入、 seek 等）
    ///
    /// `#[from]` 自动实现 `From<io::Error>`，可以直接用 `?` 转换：
    /// ```rust
    /// # use std::fs::File;
    /// # use rget::error::DownloadError;
    /// # fn foo() -> Result<(), DownloadError> {
    /// let file = File::open("test.txt")?;  // io::Error 自动转换为 DownloadError
    /// # Ok(())
    /// # }
    /// ```
    Io(#[from] io::Error),

    /// 服务器返回错误状态码
    ///
    /// 存储状态码和可选的错误消息，便于用户理解问题。
    HttpStatus {
        /// HTTP 状态码
        status: u16,
        /// 可选的错误消息
        message: Option<String>,
    },

    /// 服务器不支持 Range 请求（无法并发下载）
    ///
    /// 当服务器未返回 `Accept-Ranges: bytes` 头时发生。
    RangeNotSupported,

    /// 文件大小获取失败
    ///
    /// Content-Length 头缺失或无效。
    UnknownFileSize,

    /// 并发下载的块大小不匹配
    ///
    /// 下载的数据块与预期大小不一致，可能数据损坏。
    ChunkSizeMismatch { expected: u64, actual: usize },

    /// 所有下载任务都失败了
    ///
    /// 并发下载时，每个任务都返回了错误。
    AllAttemptsFailed,

    /// 断点续传文件无效
    ///
    /// 现有文件大小与记录的不一致。
    InvalidResumeFile { expected: u64, found: u64 },
}

/// 自定义 Display 实现，处理 HttpStatus 中的 Option<String>
///
/// # 为什么需要手动实现？
///
/// `thiserror` 的 `#[error]` 宏默认要求所有字段都实现 `Display`，
/// 但 `Option<String>` 没有实现 `Display`，所以需要手动处理。
impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // HttpStatus 需要特殊处理
            DownloadError::HttpStatus { status, message } => {
                write!(f, "HTTP error: {status}")?;
                if let Some(msg) = message {
                    write!(f, " - {msg}")?;
                }
                Ok(())
            }
            // 其他变体使用 thiserror 生成的默认实现
            DownloadError::InvalidUrl(url, e) => {
                write!(f, "Invalid URL '{url}': {e}")
            }
            DownloadError::RequestFailed(e) => {
                write!(f, "HTTP request failed: {e}")
            }
            DownloadError::Io(e) => {
                write!(f, "File I/O error: {e}")
            }
            DownloadError::RangeNotSupported => {
                write!(f, "Server does not support range requests")
            }
            DownloadError::UnknownFileSize => {
                write!(f, "Cannot determine file size")
            }
            DownloadError::ChunkSizeMismatch { expected, actual } => {
                write!(f, "Chunk size mismatch: expected {expected} bytes, got {actual} bytes")
            }
            DownloadError::AllAttemptsFailed => {
                write!(f, "All download attempts failed")
            }
            DownloadError::InvalidResumeFile { expected, found } => {
                write!(f, "Resume file corrupted: expected {expected} bytes, found {found} bytes")
            }
        }
    }
}

/// 项目统一的 Result 类型
///
/// # 为什么要定义类型别名？
///
/// 1. **简化代码**: 不用每次都写 `std::result::Result<T, DownloadError>`
/// 2. **统一错误类型**: 保证整个项目使用相同的错误处理
/// 3. **便于修改**: 将来修改错误类型时只需改一处
///
/// # 示例
/// ```rust
/// use rget::error::{DownloadError, Result};
///
/// fn download_file() -> Result<()> {
///     Ok(())  // 自动推断为 Result<(), DownloadError>
/// }
/// ```
pub type Result<T> = std::result::Result<T, DownloadError>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error;

    #[test]
    fn test_error_display() {
        let err = DownloadError::RangeNotSupported;
        assert!(err.to_string().contains("range requests"));
    }

    #[test]
    fn test_invalid_url() {
        let err = DownloadError::InvalidUrl(
            "not a url".to_string(),
            url::ParseError::EmptyHost,
        );
        assert!(err.to_string().contains("not a url"));
    }

    #[test]
    fn test_http_status() {
        let err = DownloadError::HttpStatus {
            status: 404,
            message: Some("Not Found".to_string()),
        };
        assert!(err.to_string().contains("404"));
        assert!(err.to_string().contains("Not Found"));
    }

    #[test]
    fn test_chunk_size_mismatch() {
        let err = DownloadError::ChunkSizeMismatch {
            expected: 1000,
            actual: 500,
        };
        let msg = err.to_string();
        assert!(msg.contains("1000") && msg.contains("500"));
    }

    #[test]
    fn test_error_source() {
        // 测试错误链：IoError -> DownloadError
        let io_err = io::Error::new(io::ErrorKind::NotFound, "file not found");
        let download_err: DownloadError = io_err.into();
        assert!(download_err.source().is_some());
    }

    #[test]
    fn test_invalid_resume_file() {
        let err = DownloadError::InvalidResumeFile {
            expected: 1000,
            found: 500,
        };
        let msg = err.to_string();
        assert!(msg.contains("1000") && msg.contains("500") && msg.contains("corrupted"));
    }
}
