use rget::{DownloadConfig, Downloader};
use std::path::PathBuf;
use tempfile::tempdir;

fn create_test_config(url: &str, output: PathBuf) -> DownloadConfig {
    DownloadConfig {
        url: url.to_string(),
        output,
        concurrent: 4,
        chunk_size: 1024,
        limit: None,
        resume: true,
        show_progress: false,
    }
}

#[tokio::test]
async fn test_integration_download_small_file() {
    let dir = tempdir().unwrap();
    let output_path = dir.path().join("small_file.txt");

    let config = create_test_config("https://example.com/small.txt", output_path.clone());

    let mut downloader = Downloader::new(config);
    let _result = downloader.download().await;
}

#[tokio::test]
async fn test_integration_simple_download() {
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock_server = MockServer::start().await;

    let content = b"Hello, World! This is test content.";
    let content_length = content.len() as u64;

    Mock::given(wiremock::matchers::method("HEAD"))
        .and(wiremock::matchers::path("/simple"))
        .respond_with(ResponseTemplate::new(200)
            .insert_header("Content-Length", content_length.to_string()))
        .mount(&mock_server)
        .await;

    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/simple"))
        .respond_with(ResponseTemplate::new(200)
            .set_body_bytes(content.to_vec()))
        .mount(&mock_server)
        .await;

    let dir = tempdir().unwrap();
    let output_path = dir.path().join("simple.txt");

    let config = DownloadConfig {
        url: format!("{}/simple", mock_server.uri()),
        output: output_path.clone(),
        concurrent: 4,
        chunk_size: 1024,
        limit: None,
        resume: true,
        show_progress: false,
    };

    let mut downloader = Downloader::new(config);
    let result = downloader.download().await;

    assert!(result.is_ok());
}

#[tokio::test]
async fn test_integration_server_no_range_support() {
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock_server = MockServer::start().await;

    let content = b"Full content without range support";
    let content_length = content.len() as u64;

    Mock::given(wiremock::matchers::method("HEAD"))
        .and(wiremock::matchers::path("/no-range"))
        .respond_with(ResponseTemplate::new(200)
            .insert_header("Content-Length", content_length.to_string()))
        .mount(&mock_server)
        .await;

    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/no-range"))
        .respond_with(ResponseTemplate::new(200)
            .set_body_bytes(content.to_vec()))
        .mount(&mock_server)
        .await;

    let dir = tempdir().unwrap();
    let output_path = dir.path().join("no_range.txt");

    let config = DownloadConfig {
        url: format!("{}/no-range", mock_server.uri()),
        output: output_path.clone(),
        concurrent: 4,
        chunk_size: 1024,
        limit: None,
        resume: true,
        show_progress: false,
    };

    let mut downloader = Downloader::new(config);
    let result = downloader.download().await;

    assert!(result.is_ok());

    let metadata = tokio::fs::metadata(&output_path).await.unwrap();
    assert_eq!(metadata.len(), content_length);
}

#[tokio::test]
async fn test_integration_server_with_range_support() {
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock_server = MockServer::start().await;

    let content = b"Content with range support for partial downloads.";
    let content_length = content.len() as u64;

    Mock::given(wiremock::matchers::method("HEAD"))
        .and(wiremock::matchers::path("/range"))
        .respond_with(ResponseTemplate::new(200)
            .insert_header("Accept-Ranges", "bytes")
            .insert_header("Content-Length", content_length.to_string()))
        .mount(&mock_server)
        .await;

    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/range"))
        .respond_with(ResponseTemplate::new(200)
            .set_body_bytes(content.to_vec()))
        .mount(&mock_server)
        .await;

    let dir = tempdir().unwrap();
    let output_path = dir.path().join("range_test.txt");

    let config = DownloadConfig {
        url: format!("{}/range", mock_server.uri()),
        output: output_path.clone(),
        concurrent: 4,
        chunk_size: 1024,
        limit: None,
        resume: true,
        show_progress: false,
    };

    let mut downloader = Downloader::new(config);
    let result = downloader.download().await;

    assert!(result.is_ok());
    assert!(output_path.exists());
}

#[tokio::test]
async fn test_integration_file_creation() {
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock_server = MockServer::start().await;

    let content = b"Test content for file creation";
    let content_length = content.len() as u64;

    Mock::given(wiremock::matchers::method("HEAD"))
        .and(wiremock::matchers::path("/create"))
        .respond_with(ResponseTemplate::new(200)
            .insert_header("Content-Length", content_length.to_string()))
        .mount(&mock_server)
        .await;

    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/create"))
        .respond_with(ResponseTemplate::new(200)
            .set_body_bytes(content.to_vec()))
        .mount(&mock_server)
        .await;

    let dir = tempdir().unwrap();
    let output_path = dir.path().join("subdir").join("nested").join("test.txt");

    assert!(!output_path.exists());

    let config = DownloadConfig {
        url: format!("{}/create", mock_server.uri()),
        output: output_path.clone(),
        concurrent: 4,
        chunk_size: 1024,
        limit: None,
        resume: true,
        show_progress: false,
    };

    let mut downloader = Downloader::new(config);
    let result = downloader.download().await;

    assert!(result.is_ok());
    assert!(output_path.exists());
}

#[tokio::test]
async fn test_integration_404_response() {
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock_server = MockServer::start().await;

    Mock::given(wiremock::matchers::method("HEAD"))
        .and(wiremock::matchers::path("/not-found"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&mock_server)
        .await;

    let dir = tempdir().unwrap();
    let output_path = dir.path().join("404.txt");

    let config = DownloadConfig {
        url: format!("{}/not-found", mock_server.uri()),
        output: output_path.clone(),
        concurrent: 4,
        chunk_size: 1024,
        limit: None,
        resume: true,
        show_progress: false,
    };

    let mut downloader = Downloader::new(config);
    let result = downloader.download().await;

    assert!(result.is_err());
}

#[tokio::test]
async fn test_integration_large_file() {
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock_server = MockServer::start().await;

    let content_length = 10240u64;
    let content: Vec<u8> = (0u8..=255).cycle().take(content_length as usize).collect();

    Mock::given(wiremock::matchers::method("HEAD"))
        .and(wiremock::matchers::path("/large"))
        .respond_with(ResponseTemplate::new(200)
            .insert_header("Content-Length", content_length.to_string()))
        .mount(&mock_server)
        .await;

    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/large"))
        .respond_with(ResponseTemplate::new(200)
            .set_body_bytes(content.to_vec()))
        .mount(&mock_server)
        .await;

    let dir = tempdir().unwrap();
    let output_path = dir.path().join("large.txt");

    let config = DownloadConfig {
        url: format!("{}/large", mock_server.uri()),
        output: output_path.clone(),
        concurrent: 8,
        chunk_size: 2048,
        limit: None,
        resume: true,
        show_progress: false,
    };

    let mut downloader = Downloader::new(config);
    let result = downloader.download().await;

    assert!(result.is_ok());
    assert!(output_path.exists());

    let metadata = tokio::fs::metadata(&output_path).await.unwrap();
    assert_eq!(metadata.len(), content_length);
}
