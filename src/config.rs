//! 配置模块 - CLI 参数解析和下载配置
//!
//! # clap 派生宏详解
//!
//! clap 的 `derive(Parser)` 宏会根据结构体定义自动生成 CLI 参数解析代码：
//!
//! ## 常用属性
//! - `#[command(name = "...")]`: 程序名称
//! - `#[command(about = "...")]`: 简短描述（显示在 --help）
//! - `#[command(long_about = "...")]`: 详细描述
//! - `#[arg(short, long)]`: 同时支持短参数 (-c) 和长参数 (--concurrent)
//! - `#[arg(default_value = "...")]`: 默认值
//! - `#[arg(value_name = "...")]`: 在 help 中显示的参数名称
//! - `#[arg(validator)]`: 自定义验证函数

use std::path::PathBuf;
use clap::Parser;
use crate::error::{DownloadError, Result};

/// rget - 并发 HTTP 下载器
///
/// # 使用示例
///
/// ```bash
/// # 基础下载
/// rget https://example.com/file.zip
///
/// # 指定并发数
/// rget -c 8 https://example.com/file.zip
///
/// # 指定输出路径
/// rget -o /tmp/file.zip https://example.com/file.zip
/// ```
#[derive(Parser, Debug, Clone)]
#[command(name = "rget")]
#[command(about = "A concurrent HTTP downloader", long_about = None)]
#[command(version)]
pub struct Args {
    /// 下载的 URL 地址
    ///
    /// # 支持的协议
    /// - http://
    /// - https://
    #[arg(value_name = "URL")]
    pub url: String,

    /// 输出文件路径
    ///
    /// # 默认行为
    /// 如果不指定，从 URL 中提取文件名作为输出文件名。
    ///
    /// # 示例
    /// ```bash
    /// rget -o custom_name.zip https://example.com/file.zip
    /// ```
    #[arg(short, long, value_name = "PATH")]
    pub output: Option<PathBuf>,

    /// 并发下载数量
    ///
    /// # 原理
    /// 将文件分成 N 个块，每个块由独立的任务下载。
    ///
    /// # 推荐值
    /// - 小文件 (< 10MB): 1-2
    /// - 中等文件 (10-100MB): 4-8
    /// - 大文件 (> 100MB): 8-16
    ///
    /// # 注意
    /// 过高的并发数可能导致：
    /// - 服务器限流（429 Too Many Requests）
    /// - 本地资源耗尽（文件句柄、内存）
    #[arg(short, long, default_value = "4", value_name = "NUM")]
    pub concurrent: usize,

    /// 单个下载块的大小（字节）
    ///
    /// # 格式
    /// 支持以下单位：
    /// - 无后缀: 字节（如 1048576）
    /// - K: KB（如 1024K = 1MB）
    /// - M: MB（如 1M）
    /// - G: GB（如 1G）
    ///
    /// # 自动调整
    /// 如果 文件大小 / chunk_size < concurrent，会自动减少并发数。
    #[arg(short = 's', long, default_value = "1M", value_name = "SIZE")]
    pub chunk_size: String,

    /// 下载速度限制
    ///
    /// # 格式
    /// 同 chunk_size，支持 K/M/G 后缀。
    ///
    /// # 示例
    /// ```bash
    /// rget --limit 1M https://example.com/file.zip
    /// ```
    #[arg(long, value_name = "RATE")]
    pub limit: Option<String>,

    /// 禁用断点续传
    ///
    /// # 默认行为
    /// 默认启用断点续传：如果输出文件已存在，
    /// 会检查文件大小并从断点继续下载。
    ///
    /// # 使用场景
    /// 需要重新下载完整文件时。
    #[arg(long)]
    pub no_resume: bool,

    /// 静默模式，不显示进度条
    #[arg(long, short)]
    pub quiet: bool,
}

impl Args {
    /// 解析大小字符串为字节数
    ///
    /// # 格式支持
    /// - `1048576` -> 1048576
    /// - `1024K` -> 1048576
    /// - `1M` -> 1048576
    /// - `1G` -> 1073741824
    ///
    /// # 返回
    /// `Result<u64>` - 成功返回字节数，失败返回解析错误
    pub fn parse_size(size_str: &str) -> Result<u64> {
        let size_str = size_str.trim().to_uppercase();

        // 提取数字部分和单位部分
        let (num_str, unit) = if size_str.ends_with('K') {
            (&size_str[..size_str.len() - 1], 1024)
        } else if size_str.ends_with('M') {
            (&size_str[..size_str.len() - 1], 1024 * 1024)
        } else if size_str.ends_with('G') {
            (&size_str[..size_str.len() - 1], 1024 * 1024 * 1024)
        } else {
            (&size_str[..], 1)
        };

        // 解析数字
        let num: u64 = num_str.parse().map_err(|_| {
            DownloadError::InvalidUrl(format!("Invalid size format: {size_str}"), url::ParseError::EmptyHost)
        })?;

        Ok(num.saturating_mul(unit))
    }

    /// 获取解析后的块大小（字节）
    pub fn get_chunk_size(&self) -> Result<u64> {
        Self::parse_size(&self.chunk_size)
    }

    /// 获取解析后的限速（字节/秒）
    pub fn get_limit(&self) -> Result<Option<u64>> {
        match &self.limit {
            Some(s) => Ok(Some(Self::parse_size(s)?)),
            None => Ok(None),
        }
    }

    /// 从 URL 提取默认文件名
    ///
    /// # 逻辑
    /// 1. 解析 URL 获取路径部分
    /// 2. 提取路径最后一段作为文件名
    /// 3. 如果为空，使用默认名称 "downloaded_file"
    pub fn default_filename(&self) -> Result<PathBuf> {
        let url = reqwest::Url::parse(&self.url)
            .map_err(|e| DownloadError::InvalidUrl(self.url.clone(), e))?;

        let path = url.path();
        let filename = path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("downloaded_file");

        Ok(PathBuf::from(filename))
    }

    /// 获取输出文件路径
    ///
    /// # 优先级
    /// 1. 用户指定的 -o 参数
    /// 2. 从 URL 提取的文件名
    pub fn get_output_path(&self) -> Result<PathBuf> {
        match &self.output {
            Some(path) => Ok(path.clone()),
            None => self.default_filename(),
        }
    }

    /// 验证参数合法性
    ///
    /// # 检查项
    /// - concurrent >= 1
    /// - chunk_size >= 1024 (1KB)
    pub fn validate(&self) -> Result<()> {
        if self.concurrent == 0 {
            return Err(DownloadError::InvalidUrl(
                "concurrent must be at least 1".to_string(),
                url::ParseError::EmptyHost,
            ));
        }

        let chunk_size = self.get_chunk_size()?;
        if chunk_size < 1024 {
            return Err(DownloadError::InvalidUrl(
                "chunk_size must be at least 1KB".to_string(),
                url::ParseError::EmptyHost,
            ));
        }

        Ok(())
    }
}

/// 下载配置
///
/// # 为什么分离 Args 和 DownloadConfig？
///
/// - **Args**: CLI 参数解析，面向用户输入
/// - **DownloadConfig**: 下载业务配置，面向内部逻辑
///
/// 这样分离的好处：
/// 1. 单一职责：Args 只负责解析，Config 只负责业务
/// 2. 易于测试：可以直接构造 Config 进行单元测试
/// 3. 灵活扩展：将来可以从配置文件读取，不止 CLI
#[derive(Debug, Clone)]
pub struct DownloadConfig {
    /// 下载 URL
    pub url: String,
    /// 输出文件路径
    pub output: PathBuf,
    /// 并发数
    pub concurrent: usize,
    /// 块大小（字节）
    pub chunk_size: u64,
    /// 速度限制（字节/秒）
    pub limit: Option<u64>,
    /// 是否启用断点续传
    pub resume: bool,
    /// 是否显示进度条
    pub show_progress: bool,
}

impl TryFrom<Args> for DownloadConfig {
    type Error = DownloadError;

    fn try_from(args: Args) -> Result<Self> {
        args.validate()?;

        // 先调用方法，再移动字段
        let output = args.get_output_path()?;
        let chunk_size = args.get_chunk_size()?;
        let limit = args.get_limit()?;

        Ok(Self {
            url: args.url,
            output,
            concurrent: args.concurrent,
            chunk_size,
            limit,
            resume: !args.no_resume,
            show_progress: !args.quiet,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_size_bytes() {
        assert_eq!(Args::parse_size("1024").unwrap(), 1024);
        assert_eq!(Args::parse_size("1048576").unwrap(), 1048576);
    }

    #[test]
    fn test_parse_size_kilobytes() {
        assert_eq!(Args::parse_size("1K").unwrap(), 1024);
        assert_eq!(Args::parse_size("1024K").unwrap(), 1024 * 1024);
    }

    #[test]
    fn test_parse_size_megabytes() {
        assert_eq!(Args::parse_size("1M").unwrap(), 1024 * 1024);
        assert_eq!(Args::parse_size("10M").unwrap(), 10 * 1024 * 1024);
    }

    #[test]
    fn test_parse_size_gigabytes() {
        assert_eq!(Args::parse_size("1G").unwrap(), 1024 * 1024 * 1024);
    }

    #[test]
    fn test_parse_size_lowercase() {
        assert_eq!(Args::parse_size("1m").unwrap(), 1024 * 1024);
        assert_eq!(Args::parse_size("1k").unwrap(), 1024);
    }

    #[test]
    fn test_parse_size_invalid() {
        assert!(Args::parse_size("invalid").is_err());
        assert!(Args::parse_size("").is_err());
    }

    #[test]
    fn test_default_filename() {
        let args = Args {
            url: "https://example.com/path/to/file.zip".to_string(),
            output: None,
            concurrent: 4,
            chunk_size: "1M".to_string(),
            limit: None,
            no_resume: false,
            quiet: false,
        };
        assert_eq!(args.default_filename().unwrap(), PathBuf::from("file.zip"));
    }

    #[test]
    fn test_default_filename_no_extension() {
        let args = Args {
            url: "https://example.com/download".to_string(),
            output: None,
            concurrent: 4,
            chunk_size: "1M".to_string(),
            limit: None,
            no_resume: false,
            quiet: false,
        };
        assert_eq!(args.default_filename().unwrap(), PathBuf::from("download"));
    }

    #[test]
    fn test_default_filename_url_trailing_slash() {
        let args = Args {
            url: "https://example.com/path/".to_string(),
            output: None,
            concurrent: 4,
            chunk_size: "1M".to_string(),
            limit: None,
            no_resume: false,
            quiet: false,
        };
        assert_eq!(args.default_filename().unwrap(), PathBuf::from("downloaded_file"));
    }

    #[test]
    fn test_get_output_path_explicit() {
        let args = Args {
            url: "https://example.com/file.zip".to_string(),
            output: Some(PathBuf::from("/tmp/custom.zip")),
            concurrent: 4,
            chunk_size: "1M".to_string(),
            limit: None,
            no_resume: false,
            quiet: false,
        };
        assert_eq!(args.get_output_path().unwrap(), PathBuf::from("/tmp/custom.zip"));
    }

    #[test]
    fn test_validate_concurrent_zero() {
        let args = Args {
            url: "https://example.com/file.zip".to_string(),
            output: None,
            concurrent: 0,
            chunk_size: "1M".to_string(),
            limit: None,
            no_resume: false,
            quiet: false,
        };
        assert!(args.validate().is_err());
    }

    #[test]
    fn test_validate_chunk_size_too_small() {
        let args = Args {
            url: "https://example.com/file.zip".to_string(),
            output: None,
            concurrent: 4,
            chunk_size: "512".to_string(),
            limit: None,
            no_resume: false,
            quiet: false,
        };
        assert!(args.validate().is_err());
    }

    #[test]
    fn test_args_to_config() {
        let args = Args {
            url: "https://example.com/file.zip".to_string(),
            output: None,
            concurrent: 8,
            chunk_size: "2M".to_string(),
            limit: Some("1M".to_string()),
            no_resume: true,
            quiet: true,
        };
        let config = DownloadConfig::try_from(args).unwrap();
        assert_eq!(config.url, "https://example.com/file.zip");
        assert_eq!(config.concurrent, 8);
        assert_eq!(config.chunk_size, 2 * 1024 * 1024);
        assert_eq!(config.limit, Some(1024 * 1024));
        assert_eq!(config.resume, false);
        assert_eq!(config.show_progress, false);
    }
}
