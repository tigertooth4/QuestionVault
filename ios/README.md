# QuestionVault iPhone 原生版（SwiftUI）

与桌面版（Tauri）和 iPad 版（Tauri iOS）共享同一个 Rust 核心 `quizvault-core`，
UI 为 SwiftUI 原生重写。第 1 期范围：**只读核心 + WebDAV 同步**。

## 架构

```
ios/
├── QuestionVault.xcodeproj/   Xcode 工程（手写 pbxproj，Swift 文件在 Sources/ 下按目录分组）
├── Sources/
│   ├── App/                   @main 入口、版本号
│   ├── Bridge/                UniFFI 生成绑定（QvBindings.swift）+ qv_ffiFFI.h/modulemap
│   │                          QvBridge.swift = JSON 编解码封装、设置保真往返、事件出口
│   ├── Models/                Codable 模型（JSON key 与 core serde 一致，snake_case）
│   ├── Store/                 VaultStore（题库/章节树）、SyncStore（同步状态机）、QVChapter（树+中文排序）
│   ├── Views/                 欢迎页 / 三标签主页 / 章节树 / 列表 / 详情 / 搜索 / 设置
│   ├── Math/                  MathWebView：WKWebView + qvres/qvimg 自定义 scheme + 高度自适应
│   └── Theme/                 颜色
├── Resources/
│   ├── katex/                 KaTeX 0.19.1（离线公式渲染，含字体）
│   ├── math/                  marked + qv-renderer.js（桌面端数学修复管线的 JS 平移）
│   └── Assets.xcassets/       应用图标
├── Scripts/build-rust-xcframework.sh   构建 Rust 核心 → ios/Rust/QvCore.xcframework
└── Rust/                      QvCore.xcframework 输出位置（git/tarball 不包含，脚本生成）
```

- **桥接**：`../qv-ffi/` crate（UniFFI）把 core 包成 13 个函数 + 事件回调，复杂类型走 JSON。
- **数学渲染**：详情页正文在 WKWebView 里跑 qv-renderer.js（KaTeX + marked），
  桌面端 v0.46.0 的全部修复已平移（宏表、≠ 折叠、分数线 transform、行距注入、
  环境映射、OCR 符号纠偏、\$ 价格保护、跨行公式拼回、HTML 清洗），
  沙盒 node 测试 18/18（qv-ffi 的 JS 管线改动了要同步更新测试）。
- **图片**：正文里的 `imgN.png` 由 JS 重写为 `qvimg://<题目目录>/<文件名>`，
  Swift 侧 scheme handler 从 `<题库>/questions/` 直接读文件，不经 base64。
- **设置**：走 raw JSON object 往返，桌面端新增的设置字段不会被 iPhone 版丢掉。

## Mac 构建（首次）

```bash
cd QuestionVault
./ios/Scripts/build-rust-xcframework.sh
open ios/QuestionVault.xcodeproj
```

1. 首次构建脚本会下载 iOS Rust target 并编译核心（几分钟）。
2. Xcode 打开后：选 QuestionVault 目标 → Signing & Capabilities → Team 选你的 Apple ID。
3. 连 iPhone，⌘R 运行（模拟器也可以，相机类功能本版没有）。

## 与桌面端的差异（第 1 期）

- 列表行用纯文本片段（snippet），数学渲染在详情页（桌面端列表渲染 KaTeX）。
- 无：编辑、导入（拍照/OCR）、组卷、导出、版本历史、智能助手。
- 同步只有「合并」方向（与桌面端手动同步默认一致）。
- 题库固定在应用「文件」目录的 QuestionVault 文件夹（无多题库管理）。

## 版本历史

- **0.47.0**（2026-12-13）：iPhone 原生版第 1 期——打开/创建题库、章节树、
  题目列表、详情（KaTeX 全修复管线）、全文搜索、WebDAV 同步（复用 core 同步引擎）、
  深浅色随系统。新增 `qv-ffi` crate（UniFFI 桥接，含主机端冒烟测试）。
