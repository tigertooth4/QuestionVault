# QuestionVault iPhone（SwiftUI 原生版）

Tauri 桌面版的 iPhone 原生移植：同一个 `quizvault-core`（Rust），同一套数据格式
（Markdown 题库 + SQLite FTS5 派生索引 + `app_settings.json`），同一套 WebDAV 同步语义。

设计目标：**只换壳不换芯**。UI 是 SwiftUI，但所有重活（解析、搜索、组卷、
同步、智能助手、OCR 导入）都在 Rust 核心里跑，Swift 只做界面和系统桥接。

## 当前状态（v0.48.0）

- ✅ 完整题库浏览（目录树 / 章节题目列表 / 详情含 KaTeX 公式与配图）
- ✅ 全文搜索（FTS5，高亮 + 筛选）
- ✅ WebDAV 同步：合并 / 推送 / 拉取 三方向（镜像方向先预览、超 50% 删除拦截）
- ✅ 设置同步：从远端拉取 / 推送到远端（含嵌入重置语义）
- ✅ 设置项：服务器、凭据、嵌入、大模型（base_url/api_key/model）、
  助手（write_mode/自动提交阈值）、OCR（token/api_url）
- ✅ 题库助手：流式对话、工具调用展示、写盘审批（桌面版同款协议）
- ✅ 智能组卷：圈范围抽题、逐题换题、保存/管理试卷
- ✅ 导入题目（lite 版）：拍照 / 相册选图 / PDF（≤100 页，PDFKit 逐页渲染成图）
  → 云端 OCR + 大模型切题 → 待入库队列（确认入库/丢弃、疑似重复提示）
- ⬜ 编辑题目、导出、版本历史（后续版本）

## 构建

需要 macOS + Xcode + Rust 工具链（`cargo`）。

```bash
./ios/Scripts/build-rust-xcframework.sh   # 构建 qv-ffi → xcframework（首次必跑）
open ios/QuestionVault.xcodeproj           # 选 iPhone 真机或模拟器，⌘R
```

改动 Rust（`qv-ffi` / `quizvault-core`）后必须重跑第一条脚本；
只改 Swift 则直接 ⌘R。

## 目录结构

```
ios/
  Scripts/build-rust-xcframework.sh   # cargo build --target aarch64-apple-ios 等
  Sources/
    App/        QuestionVaultApp（启动、文件目录准备）、QVVersion
    Bridge/     QvBridge（Swift 封装 35 个 qv_* FFI 函数 + 事件回调）、
                QvBindings/qv_ffiFFI（UniFFI 生成，勿手改）、module.modulemap
    Models/     QvModels（章节/题目/同步预览/助手事件/试卷/待入库…）
    Store/      VaultStore（题库状态）、SyncStore（同步+事件路由）、
                AssistantStore、ImportStore、VaultStoreRefresh
    Views/      HomeView（六页）、LibraryView、SearchView、QuestionView、
                ComposeView、ImportView、InboxView、AssistantView、SettingsView
    Math/       MathWebView（KaTeX 渲染 + qvimg/qvinbox 自定义 scheme）
    Theme/      QVTheme
  Resources/    题库样例 assets、KaTeX 资源、math/qv-renderer.js
  QuestionVault.xcodeproj
```

## 与桌面端的关系

- **数据完全互通**：iPhone 与桌面端指向同一个 WebDAV 目录即可互相同步
  （推荐日常用「合并」，镜像方向先看预览）。
- **功能对齐**：同步（三方向+设置同步）、题库助手、智能组卷、拍照/相册/PDF
  导入 lite 版均与桌面版同语义，差异只在 UI。
- **iOS 特有的简化**：PDF 不走 poppler，用 PDFKit 渲染成图片后喂 Images 输入；
  助手的 python 工具与 git 提交在 iOS 上关闭；编辑器、导出、版本历史未移植。
- **桌面模拟**：模拟器可用，相机类功能在模拟器上回退到相册。

## 桥接细节

- UniFFI：`qv-ffi` crate 暴露 `qv_*` 函数；Swift 侧 `QvBridge` 单例统一调用，
  事件经 `register_sink` 单一路由（`SyncStore.route`）按 `kind` 分发给
  同步/助手/导入三个 store。
- 题库图片：Markdown 里的 `imgN.png` 经自定义 scheme `qvimg://`（inbox 用
  `qvinbox://`）供 WKWebView 加载，根目录为 App 容器内题库根。
