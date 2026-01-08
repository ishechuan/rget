# rget - Rust 并发下载器

一个用 Rust 编写的并发 HTTP 下载器，支持分块下载、断点续传，适合学习 Rust 并发编程。

## 功能特性

### 基础功能
- **HTTP/HTTPS 下载** - 支持常见协议，自动跟随重定向
- **并发分块下载** - 将文件分成多个块同时下载，充分利用带宽
- **断点续传** - 下载中断后可恢复，避免重复下载
- **进度显示** - 实时显示下载进度、速度、剩余时间

### 高级功能
- **自定义并发数** - 通过 `-c` 参数控制并发连接数
- **自定义输出路径** - 通过 `-o` 参数指定保存位置
- **限速功能** - 可选的下载速度限制
- **文件校验** - 支持下载完成后进行 SHA256 校验

## 涉及的 Rust 核心概念

### 并发编程
- **线程 (std::thread)** - 使用多线程并发下载
- **消息传递 (std::sync::mpsc)** - 线程间通信
- **同步原语**
  - `Mutex<T>` - 互斥锁，保护共享数据
  - `Arc<T>` - 原子引用计数，多线程共享所有权
  - `RwLock<T>` - 读写锁
  - `Condvar` - 条件变量

### 异步编程 (tokio)
- **async/await** - 异步函数语法
- **Future** - 异步计算的核心抽象
- **Task** - 轻量级异步任务
- **Runtime** - 异步运行时

### 网络编程
- **HTTP 客户端** - 使用 reqwest 发起请求
- **Range 请求** - 实现分块下载
- **超时控制** - 处理网络超时

### 错误处理
- **Result<T, E>** - 可恢复的错误
- **thiserror** - 自定义错误类型
- **anyhow** - 上下文错误链

## 使用示例

```bash
# 基础下载
rget https://example.com/file.zip

# 指定并发数（默认 4）
rget -c 8 https://example.com/file.zip

# 指定输出路径
rget -o /tmp/file.zip https://example.com/file.zip

# 断点续传（自动检测）
rget https://example.com/file.zip
# 中断后再次执行相同命令即可恢复

# 限速（每秒最多 1MB）
rget --limit 1M https://example.com/file.zip
```

## 安装

```bash
cargo install --path .
```

## 构建项目

```bash
# 开发构建
cargo build

# 发布构建（优化性能）
cargo build --release

# 运行测试
cargo test
```

## 学习路径

建议按以下顺序阅读代码，逐步理解 Rust 并发编程：

### 阶段一：基础结构
1. **src/main.rs** - 程序入口，`#[tokio::main]` 异步运行时
2. **src/config.rs** - CLI 参数解析（clap derive 宏）
3. **src/error.rs** - 自定义错误类型（thiserror + Display trait）

### 阶段二：网络与数据结构
4. **src/client.rs** - HTTP 客户端封装，Range 请求原理
5. **src/chunk.rs** - 下载块定义和分块计算逻辑

### 阶段三：并发核心（重点学习）
6. **src/progress.rs** - 线程安全状态管理（`Arc<Mutex<T>>`）
7. **src/downloader.rs** - 并发下载实现（`tokio::spawn` + `StreamExt`）

### 阶段四：高级功能
8. **src/resume.rs** - 断点续传实现
9. **src/lib.rs** - 模块导出和组织

## 依赖项

```toml
[dependencies]
clap = { version = "4.5", features = ["derive"] }  # CLI 参数解析
reqwest = { version = "0.12", features = ["rustls-tls", "stream"] }  # HTTP 客户端
tokio = { version = "1.42", features = ["full"] }  # 异步运行时
thiserror = "2.0"          # 自定义错误
anyhow = "1.0"             # 错误上下文
indicatif = "0.17"         # 进度条
bytes = "1.9"              # 字节缓冲
futures = "0.3"            # 异步流处理

[dev-dependencies]
wiremock = "0.6"           # HTTP mock 服务器
tokio-test = "0.4"         # 测试辅助工具
tempfile = "3.16"          # 临时文件处理
```

## 对比其他工具

| 特性 | rget | wget | curl |
|------|------|------|------|
| 并发下载 | ✅ | ❌ | ❌ |
| 断点续传 | ✅ | ✅ | ✅ |
| 进度显示 | ✅ | ✅ | ❌ |
| 异步实现 | ✅ | ❌ | ❌ |

## 许可证

MIT

## 学习资源

- [The Rust Book](https://doc.rust-lang.org/book/)
- [Rust Async Book](https://rust-lang.github.io/async-book/)
- [Tokio 官方文档](https://tokio.rs/)
