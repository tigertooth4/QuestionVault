#!/bin/bash
# 构建 qv-ffi 静态库并打包成 QvCore.xcframework（iPhone 原生版 Rust 核心）
# 用法：在 Mac 上  ./ios/Scripts/build-rust-xcframework.sh
# 依赖：rustup（会自动装 iOS target）、Xcode 命令行工具（xcodebuild）
set -e
cd "$(dirname "$0")/../.."

export PATH="$HOME/.cargo/bin:$PATH"

if ! command -v cargo >/dev/null 2>&1; then
  echo "未找到 cargo：请先安装 rustup（https://rustup.rs）"
  exit 1
fi

echo "==> 安装 iOS Rust target"
rustup target add aarch64-apple-ios aarch64-apple-ios-sim

echo "==> 编译真机静态库（release）"
cargo build -p qv-ffi --release --target aarch64-apple-ios

echo "==> 编译模拟器静态库（release）"
cargo build -p qv-ffi --release --target aarch64-apple-ios-sim

echo "==> 打包 xcframework"
rm -rf ios/Rust/QvCore.xcframework
xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libqv_ffi.a \
  -library target/aarch64-apple-ios-sim/release/libqv_ffi.a \
  -output ios/Rust/QvCore.xcframework

echo "完成：ios/Rust/QvCore.xcframework"
echo "现在可打开 ios/QuestionVault.xcodeproj 构建（首次需选 Team）"
