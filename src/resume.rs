//! 断点续传模块
//!
//! # 断点续传原理
//!
//! 当下载中断时，记录已下载的位置，下次启动时从断点继续：
//!
//! ```text
//! 第一次下载: [████░░░░] 中断在 40%
//! 恢复下载:    [████████] 从 40% 继续到 100%
//! ```
//!
//! # 实现方式
//!
//! ## 方式 1: 检查文件大小
//! - 优点: 简单，无需额外文件
//! - 缺点: 无法检测数据损坏
//!
//! ## 方式 2: 使用临时状态文件
//! - 记录每个块的下载状态
//! - 优点: 精确恢复，支持校验
//! - 缺点: 需要额外的 I/O
//!
//! # 本实现
//! 使用方式 1（基于文件大小），简单且够用。

use std::path::{Path, PathBuf};
use tokio::fs;

use crate::error::{DownloadError, Result};

/// 断点续传管理器
///
/// # 职责
/// 1. 检查是否存在未完成的下载
/// 2. 获取已下载的字节数
/// 3. 清理临时文件
pub struct ResumeManager {
    /// 输出文件路径
    output_path: PathBuf,
    /// 临时文件路径（用于记录下载状态）
    temp_path: PathBuf,
}

impl ResumeManager {
    /// 创建断点续传管理器
    ///
    /// # 参数
    /// - `output_path`: 最终输出文件的路径
    ///
    /// # 临时文件命名规则
    /// 原文件: `/path/to/file.zip`
    /// 临时: `/path/to/.file.zip.temp`
    pub fn new(output_path: &Path) -> Self {
        let file_name = output_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download");

        let temp_name = format!(".{}.temp", file_name);
        let temp_path = output_path
            .parent()
            .unwrap_or(Path::new("."))
            .join(temp_name);

        Self {
            output_path: output_path.to_path_buf(),
            temp_path,
        }
    }

    /// 检查是否可以恢复下载
    ///
    /// # 条件
    /// 1. 输出文件存在
    /// 2. 文件大小大于 0
    /// 3. 文件可读可写
    ///
    /// # 返回
    /// `Ok(Some(bytes))`: 可以恢复，返回已下载的字节数
    /// `Ok(None)`: 无需恢复（文件不存在或已完成）
    /// `Err(e)`: 文件状态异常（无法恢复）
    pub async fn check_resume(&self) -> Result<Option<u64>> {
        // 检查输出文件是否存在
        if !self.output_path.exists() {
            return Ok(None);
        }

        // 获取文件元数据
        let metadata = fs::metadata(&self.output_path).await?;

        // 检查文件大小
        let downloaded = metadata.len();
        if downloaded == 0 {
            // 空文件，删除重新下载
            fs::remove_file(&self.output_path).await?;
            return Ok(None);
        }

        // 检查临时文件是否存在
        if self.temp_path.exists() {
            // 临时文件存在，说明上次下载未正常完成
            let temp_metadata = fs::metadata(&self.temp_path).await?;
            let temp_size = temp_metadata.len();

            // 读取临时文件中的记录大小
            // 如果不一致，说明文件可能损坏
            if temp_size as u64 != downloaded {
                return Err(DownloadError::InvalidResumeFile {
                    expected: temp_size as u64,
                    found: downloaded,
                });
            }
        }

        Ok(Some(downloaded))
    }

    /// 创建临时状态文件
    ///
    /// # 作用
    /// 记录下载目标大小，用于下次启动时验证
    pub async fn create_temp_file(&self, total_size: u64) -> Result<()> {
        let mut file = fs::File::create(&self.temp_path).await?;

        // 写入目标文件大小
        use tokio::io::AsyncWriteExt;
        file.write_all(&total_size.to_be_bytes()).await?;

        Ok(())
    }

    /// 清理临时文件
    ///
    /// # 调用时机
    /// 下载完成后调用
    pub async fn cleanup(&self) -> Result<()> {
        if self.temp_path.exists() {
            fs::remove_file(&self.temp_path).await?;
        }
        Ok(())
    }

    /// 删除不完整的下载文件
    ///
    /// # 调用时机
    /// 检测到文件损坏或无法恢复时
    pub async fn clean_failed_download(&self) -> Result<()> {
        if self.output_path.exists() {
            fs::remove_file(&self.output_path).await?;
        }
        if self.temp_path.exists() {
            fs::remove_file(&self.temp_path).await?;
        }
        Ok(())
    }

    /// 获取已下载的字节数
    ///
    /// # 实现
    /// 直接读取文件大小
    pub async fn get_downloaded_bytes(&self) -> Result<u64> {
        if !self.output_path.exists() {
            return Ok(0);
        }

        let metadata = fs::metadata(&self.output_path).await?;
        Ok(metadata.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn test_resume_manager_creation() {
        let output = PathBuf::from("/tmp/test.zip");
        let manager = ResumeManager::new(&output);

        assert_eq!(manager.output_path, PathBuf::from("/tmp/test.zip"));
        assert_eq!(manager.temp_path, PathBuf::from("/tmp/.test.zip.temp"));
    }

    #[tokio::test]
    async fn test_resume_manager_no_file() {
        let dir = tempdir().unwrap();
        let output = dir.path().join("test.zip");
        let manager = ResumeManager::new(&output);

        // 文件不存在
        let result = manager.check_resume().await.unwrap();
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn test_resume_manager_with_file() {
        let dir = tempdir().unwrap();
        let output = dir.path().join("test.zip");

        // 创建一个部分下载的文件
        use tokio::io::AsyncWriteExt;
        let mut file = fs::File::create(&output).await.unwrap();
        file.write_all(b"partial data").await.unwrap();
        file.flush().await.unwrap();

        let manager = ResumeManager::new(&output);

        // 检查恢复状态
        let result = manager.check_resume().await.unwrap();
        assert_eq!(result, Some(12)); // "partial data" = 12 bytes
    }

    #[tokio::test]
    async fn test_resume_manager_empty_file() {
        let dir = tempdir().unwrap();
        let output = dir.path().join("test.zip");

        // 创建空文件
        fs::File::create(&output).await.unwrap();

        let manager = ResumeManager::new(&output);

        // 空文件应该被删除
        let result = manager.check_resume().await.unwrap();
        assert!(result.is_none());
        assert!(!output.exists());
    }

    #[tokio::test]
    async fn test_create_temp_file() {
        let dir = tempdir().unwrap();
        let output = dir.path().join("test.zip");
        let manager = ResumeManager::new(&output);

        manager.create_temp_file(1024 * 1024).await.unwrap();

        assert!(manager.temp_path.exists());
    }

    #[tokio::test]
    async fn test_cleanup() {
        let dir = tempdir().unwrap();
        let output = dir.path().join("test.zip");
        let manager = ResumeManager::new(&output);

        // 创建临时文件
        manager.create_temp_file(1024).await.unwrap();
        assert!(manager.temp_path.exists());

        // 清理
        manager.cleanup().await.unwrap();
        assert!(!manager.temp_path.exists());
    }

    #[tokio::test]
    async fn test_get_downloaded_bytes() {
        let dir = tempdir().unwrap();
        let output = dir.path().join("test.zip");
        let manager = ResumeManager::new(&output);

        // 文件不存在
        assert_eq!(manager.get_downloaded_bytes().await.unwrap(), 0);

        // 创建文件并写入数据
        use tokio::io::AsyncWriteExt;
        let mut file = fs::File::create(&output).await.unwrap();
        file.write_all(b"test data").await.unwrap();
        file.flush().await.unwrap();

        // 检查大小
        assert_eq!(manager.get_downloaded_bytes().await.unwrap(), 9);
    }

    #[tokio::test]
    async fn test_clean_failed_download() {
        let dir = tempdir().unwrap();
        let output = dir.path().join("test.zip");
        let manager = ResumeManager::new(&output);

        // 创建文件和临时文件
        fs::File::create(&output).await.unwrap();
        manager.create_temp_file(1024).await.unwrap();

        assert!(output.exists());
        assert!(manager.temp_path.exists());

        // 清理
        manager.clean_failed_download().await.unwrap();

        assert!(!output.exists());
        assert!(!manager.temp_path.exists());
    }
}
