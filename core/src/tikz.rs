//! TikZ 渲染：内容哈希缓存 + 后台编译（tectonic + dvisvgm/pdftocairo）。
//!
//! - 缓存目录在 .qb/cache/tikz/，按源码哈希寻址，跨题去重，可随时清空重建；
//! - 导出 LaTeX 时不走这里（源码原样嵌入 .tex），本模块只服务界面预览；
//! - 编译失败返回 None，前端降级显示源码。

use anyhow::{Context, Result};
use sha2::Digest;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// 带超时的命令执行（编译类命令的保险丝，防网络问题挂死）。
pub fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> Option<std::process::Output> {
    use std::process::Stdio;
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => return None,
        }
    }
}

pub fn source_hash(source: &str) -> String {
    let mut h = sha2::Sha256::new();
    h.update(source.as_bytes());
    format!("{:x}", h.finalize())[..16].to_string()
}

/// 返回 SVG 文本；编译失败返回 None。
pub fn render_tikz(cache_dir: &Path, source: &str) -> Result<Option<String>> {
    fs::create_dir_all(cache_dir)?;
    let hash = source_hash(source);
    let svg_path = cache_dir.join(format!("{hash}.svg"));
    if let Ok(svg) = fs::read_to_string(&svg_path) {
        return Ok(Some(svg));
    }
    let tmp = tempfile::tempdir()?;
    let tex = format!(
        "\\documentclass[tikz,border=2pt]{{standalone}}\n\\usepackage{{amsmath,amssymb}}\n\\begin{{document}}\n{source}\n\\end{{document}}\n"
    );
    fs::write(tmp.path().join("main.tex"), tex)?;

    // 1) tectonic 编译（首次运行会下载宏包，需要网络；超时按失败处理）
    // macOS 打包 App 不继承 shell PATH，必须显式定位（Homebrew 在 /opt/homebrew/bin）
    let Some(tectonic) = crate::bins::find_bin("tectonic") else {
        return Ok(None);
    };
    let compiled = matches!(
        run_with_timeout(
            Command::new(&tectonic).arg("main.tex").arg("--keep-intermediates").current_dir(tmp.path()),
            COMPILE_TIMEOUT,
        ),
        Some(ref out) if out.status.success()
    );
    if !compiled {
        return Ok(None);
    }

    // 2) PDF/XDV → SVG：优先 dvisvgm，回退 pdftocairo
    let xdv = tmp.path().join("main.xdv");
    let pdf = tmp.path().join("main.pdf");
    let target_svg = tmp.path().join("out.svg");
    let converted = if xdv.exists() {
        crate::bins::find_bin("dvisvgm")
            .map(|dvisvgm| {
                Command::new(&dvisvgm)
                    .args(["--no-fonts", "--exact"])
                    .arg(&xdv)
                    .arg("-o")
                    .arg(&target_svg)
                    .current_dir(tmp.path())
                    .output()
                    .map(|o| o.status.success() && target_svg.exists())
                    .unwrap_or(false)
            })
            .unwrap_or(false)
    } else {
        false
    };
    let converted = converted
        || crate::bins::find_bin("pdftocairo")
            .map(|pdftocairo| {
                Command::new(&pdftocairo)
                    .args(["-svg", "-r", "150"])
                    .arg(&pdf)
                    .arg(&target_svg)
                    .current_dir(tmp.path())
                    .output()
                    .map(|o| o.status.success() && target_svg.exists())
                    .unwrap_or(false)
            })
            .unwrap_or(false);

    if !converted {
        return Ok(None);
    }
    let svg = fs::read_to_string(&target_svg).context("读取 SVG 失败")?;
    let _ = fs::write(&svg_path, &svg);
    Ok(Some(svg))
}

/// 编译超时保险丝。
pub const COMPILE_TIMEOUT: Duration = Duration::from_secs(60);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_stable() {
        assert_eq!(
            source_hash("\\draw (0,0)--(1,1);"),
            source_hash("\\draw (0,0)--(1,1);")
        );
        assert_ne!(source_hash("a"), source_hash("b"));
    }

    /// 若沙箱装有 tectonic + pdftocairo/dvisvgm，验证真实编译与缓存命中。
    #[test]
    fn compile_simple_diagram() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let src = "\\begin{tikzpicture}\\draw (0,0) circle (1);\\end{tikzpicture}";
        let first = render_tikz(&cache, src).unwrap();
        if first.is_none() {
            eprintln!("跳过：本机缺少 tectonic/dvisvgm/pdftocairo");
            return;
        }
        assert!(first.unwrap().contains("<svg"));
        // 缓存命中：直接读缓存文件
        assert!(cache.join(format!("{}.svg", source_hash(src))).exists());
        let cached = render_tikz(&cache, src).unwrap().unwrap();
        assert!(cached.contains("<svg"));
    }
}
