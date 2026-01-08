//! rget - 并发 HTTP 下载器
//!
//! # 异步运行时 (Async Runtime)
//!
//! Rust 的 async/await 需要一个运行时来执行：
//! - **tokio**: 最流行的异步运行时
//! - **async-std**: 另一个选择
//! - **smol**: 轻量级运行时
//!
//! # tokio::main 宏
//!
//! `#[tokio::main]` 自动创建运行时并在其中执行 main 函数：
//!
//! ```rust
//! # async fn example() {
//! # // 这里的代码会在 tokio 运行时中执行
//! # // let result = reqwest::get("https://example.com").await;
//! # }
//! ```
//!
//! 展开后等价于：
//! ```rust
//! # use tokio::runtime::Runtime;
//! fn main() {
//!     let rt = Runtime::new().unwrap();
//!     rt.block_on(async_main());
//! }
//!
//! async fn async_main() {
//!     // ...
//! }
//! ```

use clap::Parser;
use rget::{Args, DownloadConfig, Downloader, Result};

/// 程序入口点
///
/// # 执行流程
///
/// 1. 解析命令行参数
/// 2. 转换为下载配置
/// 3. 创建下载器
/// 4. 执行下载
/// 5. 处理错误
#[tokio::main]
async fn main() {
    // 解析命令行参数
    // clap::Parser::parse() 会自动从命令行读取参数
    // 如果参数格式错误，会自动显示帮助信息并退出
    let args = Args::parse();

    // 运行下载器
    // 使用 ? 运算符进行错误处理会在这里中断程序
    // 所以我们使用 match 来手动处理错误
    if let Err(e) = run(args).await {
        // 错误处理
        eprintln!("Error: {e}");

        // 根据错误类型给出不同的退出码
        // Unix 惯例: 0 表示成功, 1 表示错误
        std::process::exit(1);
    }
}

/// 运行下载器
///
/// # 错误处理模式
///
/// ## Result<T, E>
/// 表示可能失败的操作：
/// ```rust
/// enum Result<T, E> {
///     Ok(T),   // 成功，包含值
///     Err(E),  // 失败，包含错误
/// }
/// ```
///
/// ## ? 运算符
/// 自动传播错误：
/// ```rust
/// fn run() -> Result<()> {
///     let config = parse_config()?;  // 如果出错，立即返回 Err
///     download(&config)?;            // 同上
///     Ok(())                         // 返回成功
/// }
/// ```
///
/// # 返回值
/// `Result<()>` 表示成功返回空值，失败返回错误
async fn run(args: Args) -> Result<()> {
    // 将 Args 转换为 DownloadConfig
    // TryFrom trait 可以在转换失败时返回错误
    let config = DownloadConfig::try_from(args)?;

    // 打印下载信息
    println!("Starting download:");
    println!("  URL: {}", config.url);
    println!("  Output: {}", config.output.display());
    println!("  Concurrent: {}", config.concurrent);
    println!("  Chunk size: {} bytes", config.chunk_size);

    // 创建下载器
    let mut downloader = Downloader::new(config);

    // 执行下载
    downloader.download().await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_args_parse() {
        // 测试命令行参数解析
        let args = Args {
            url: "https://example.com/file.zip".to_string(),
            output: None,
            concurrent: 4,
            chunk_size: "1M".to_string(),
            limit: None,
            no_resume: false,
            quiet: false,
        };

        assert_eq!(args.url, "https://example.com/file.zip");
        assert_eq!(args.concurrent, 4);
    }

    #[test]
    fn test_args_to_config() {
        let args = Args {
            url: "https://example.com/file.zip".to_string(),
            output: Some(std::path::PathBuf::from("test.zip")),
            concurrent: 8,
            chunk_size: "2M".to_string(),
            limit: None,
            no_resume: true,
            quiet: false,
        };

        let config = DownloadConfig::try_from(args).unwrap();
        assert_eq!(config.url, "https://example.com/file.zip");
        assert_eq!(config.concurrent, 8);
        assert_eq!(config.chunk_size, 2 * 1024 * 1024);
        assert!(!config.resume);
    }
}
