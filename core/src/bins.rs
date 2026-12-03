//! 外部命令定位。
//!
//! macOS 上打包的 App 从访达/启动台启动时不继承 shell 的 PATH（通常只有
//! /usr/bin:/bin:/usr/sbin:/sbin），Homebrew 安装的工具（/opt/homebrew/bin 等）
//! 直接 `Command::new("pdftoppm")` 会报 os error 2。这里先在 PATH 里找，
//! 再回落到常见安装目录。

use std::path::PathBuf;

/// 在 PATH 与常见安装目录中定位外部命令（pdftoppm / tectonic / dvisvgm …）。
///
/// iOS 禁止 fork/exec 子进程：一律返回 None。所有调用点本来就把 None 当作
/// 「外部工具不可用」优雅降级；PDF 拆页由 PDFKit 插件承担（iPad 第 2 期），
/// tectonic 以静态库形式内置（iPad 第 3 期），届时这两个调用点另行改造。
pub fn find_bin(name: &str) -> Option<PathBuf> {
    #[cfg(target_os = "ios")]
    {
        let _ = name;
        return None;
    }
    #[cfg(not(target_os = "ios"))]
    {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        // macOS Homebrew（Apple Silicon / Intel）、系统目录
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/usr/bin"));
        dirs.push(PathBuf::from("/bin"));
        // 用户级安装
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join(".cargo/bin"));
            dirs.push(home.join(".local/bin"));
            dirs.push(home.join("homebrew/bin"));
        }
        dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
    }
}
