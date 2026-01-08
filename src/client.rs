//! HTTP 客户端模块
//!
//! # Range 请求原理
//!
//! HTTP Range 请求允许客户端只下载文件的某一部分，
//! 这是实现并发下载和断点续传的基础。
//!
//! ## 请求头格式
//! ```http
//! Range: bytes=0-1023      # 下载前 1KB
//! Range: bytes=1024-2047  # 下载第 2KB
//! Range: bytes=0-         # 从 0 开始下载到结尾
//! Range: bytes=-500       # 下载最后 500 字节
//! ```
//!
//! ## 响应状态码
//! - `206 Partial Content`: 成功返回部分内容
//! - `200 OK`: 不支持 Range，返回完整内容
//! - `416 Range Not Satisfiable`: Range 无效
//!
//! ## 响应头
//! ```http
//! Accept-Ranges: bytes     # 服务器支持 Range
//! Content-Range: bytes 0-1023/2048  # 当前块的范围
//! Content-Length: 1024     # 当前块的大小
//! ```

use reqwest::{Client, ClientBuilder, Response};
use std::time::Duration;
use crate::error::{DownloadError, Result};

/// HTTP 客户端配置
///
/// # 为什么要封装 Client？
///
/// 1. **配置复用**: 避免每个请求都重新配置
/// 2. **连接池**: reqwest 会自动复用 TCP 连接
/// 3. **超时控制**: 统一设置超时时间
#[derive(Debug, Clone)]
pub struct HttpClient {
    /// reqwest::Client 是线程安全的，可以跨线程共享
    client: Client,
}

impl HttpClient {
    /// 创建新的 HTTP 客户端
    ///
    /// # 默认配置
    /// - 连接超时: 30 秒
    /// - 读取超时: 60 秒
    /// - 自动跟随重定向
    /// - 启用连接池
    ///
    /// # 示例
    /// ```rust
    /// # use rget::client::HttpClient;
    /// let client = HttpClient::new();
    /// ```
    pub fn new() -> Self {
        Self::with_timeout(Duration::from_secs(30), Duration::from_secs(60))
    }

    /// 使用自定义超时创建客户端
    ///
    /// # 参数
    /// - `connect_timeout`: 建立 TCP 连接的超时时间
    /// - `read_timeout`: 读取数据的超时时间
    pub fn with_timeout(connect_timeout: Duration, read_timeout: Duration) -> Self {
        // ClientBuilder 提供链式配置 API
        let client = ClientBuilder::new()
            .connect_timeout(connect_timeout)
            .timeout(read_timeout)
            // 自动跟随重定向（最多 10 次）
            .redirect(reqwest::redirect::Policy::limited(10))
            // 使用 rustls 而不是系统的 TLS 库（跨平台一致性）
            .build()
            .unwrap();

        Self { client }
    }

    /// 检查服务器是否支持 Range 请求
    ///
    /// # 实现原理
    /// 1. 发送 HEAD 请求获取响应头
    /// 2. 检查 `Accept-Ranges` 响应头
    /// 3. 如果值为 `bytes` 则支持
    ///
    /// # 为什么用 HEAD 而不是 GET？
    /// - HEAD 只返回响应头，不返回 body
    /// - 更快、更省流量
    ///
    /// # 返回
    /// `Ok(true)`: 支持 Range
    /// `Ok(false)`: 不支持 Range
    /// `Err(e)`: 请求失败
    pub async fn check_range_support(&self, url: &str) -> Result<bool> {
        // HEAD 请求：只获取响应头，不下载内容
        let response = self.client.head(url).send().await?;

        // 检查 Accept-Ranges 响应头
        // 格式: "Accept-Ranges: bytes" 或 "Accept-Ranges: none"
        let supports_range = response
            .headers()
            .get("Accept-Ranges")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_lowercase() == "bytes")
            .unwrap_or(false);

        Ok(supports_range)
    }

    /// 获取文件大小
    ///
    /// # 实现原理
    /// 发送 HEAD 请求，读取 `Content-Length` 响应头
    ///
    /// # 返回
    /// 文件总大小（字节数）
    pub async fn get_content_length(&self, url: &str) -> Result<u64> {
        let response = self.client.head(url).send().await?;

        // Content-Length 头格式: "Content-Length: 12345"
        response
            .content_length()
            .ok_or(DownloadError::UnknownFileSize)
    }

    /// 同时检查 Range 支持和获取文件大小
    ///
    /// # 优化
    /// 合并两个 HEAD 请求为一个，减少网络开销
    pub async fn check_server(&self, url: &str) -> Result<(bool, u64)> {
        let response = self.client.head(url).send().await?;

        // 检查状态码
        if !response.status().is_success() {
            return Err(DownloadError::HttpStatus {
                status: response.status().as_u16(),
                message: response.status().canonical_reason().map(|s| s.to_string()),
            });
        }

        // 检查 Accept-Ranges
        let supports_range = response
            .headers()
            .get("Accept-Ranges")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_lowercase() == "bytes")
            .unwrap_or(false);

        // 获取 Content-Length
        let size = response
            .content_length()
            .ok_or(DownloadError::UnknownFileSize)?;

        Ok((supports_range, size))
    }

    /// 发起 Range 请求下载指定范围的数据
    ///
    /// # 参数
    /// - `url`: 下载地址
    /// - `start`: 起始字节位置（包含）
    /// - `end`: 结束字节位置（包含）
    ///
    /// # Range 头格式
    /// ```http
    /// Range: bytes=start-end
    /// ```
    /// 例如：`bytes=0-1023` 表示下载前 1024 字节
    ///
    /// # 示例
    /// ```rust
    /// # use rget::client::HttpClient;
    /// # async fn test() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = HttpClient::new();
    /// let response = client.download_range("https://example.com/file", 0, 1023).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn download_range(&self, url: &str, start: u64, end: u64) -> Result<Response> {
        // Range 格式: bytes=start-end
        let range_header = format!("bytes={}-{}", start, end);

        let response = self
            .client
            .get(url)
            // 设置 Range 请求头
            .header("Range", range_header)
            .send()
            .await?;

        // 检查响应状态码
        // 206: Partial Content（成功返回部分内容）
        // 200: OK（服务器不支持 Range，返回全部内容）
        let status = response.status();
        if status == 206 || status == 200 {
            Ok(response)
        } else {
            Err(DownloadError::HttpStatus {
                status: status.as_u16(),
                message: status.canonical_reason().map(|s| s.to_string()),
            })
        }
    }

    /// 下载完整文件（用于不支持 Range 的情况）
    pub async fn download_full(&self, url: &str) -> Result<Response> {
        let response = self.client.get(url).send().await?;

        let status = response.status();
        if status.is_success() {
            Ok(response)
        } else {
            Err(DownloadError::HttpStatus {
                status: status.as_u16(),
                message: status.canonical_reason().map(|s| s.to_string()),
            })
        }
    }
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_client_creation() {
        let _ = HttpClient::new();
    }

    #[tokio::test]
    async fn test_client_custom_timeout() {
        let _ = HttpClient::with_timeout(
            Duration::from_secs(10),
            Duration::from_secs(20),
        );
    }

    #[tokio::test]
    async fn test_default() {
        let _ = HttpClient::default();
    }

    #[test]
    fn test_range_header_format() {
        // 测试 Range 头格式是否正确
        let start = 0u64;
        let end = 1023u64;
        let range_header = format!("bytes={}-{}", start, end);
        assert_eq!(range_header, "bytes=0-1023");

        let start = 1024u64;
        let end = 2047u64;
        let range_header = format!("bytes={}-{}", start, end);
        assert_eq!(range_header, "bytes=1024-2047");
    }
}
