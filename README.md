# QuestionVault 集题

本地优先的大学课程题库应用：Markdown 文件是真相源，SQLite 是可重建的派生索引，AI 管线把扫描件/图片自动转成结构化题目，支持检索、相似题推荐、组卷与 LaTeX 导出。

- 应用代码：MIT 开源（可分享）
- 题库数据：完全是用户的本地文件夹（可私有、可用 git 管理）

## 当前版本：v0.48.10

### v0.48.10（2026-12-23）修复导入页粘贴截图/拖入暂存 + 列表卡片公式截断
- **根因**：macOS 的 WKWebView 只在**可编辑元素聚焦**时才派发 `paste` 事件。此前 `onPaste` 挂在导入页普通 div 上：没点进输入框时按 ⌘V 浏览器根本不产生事件；点过勾选框 / 空白处后（Safari 会把焦点掉到 body）也一样，所以提示语说“在本页任意位置按 ⌘V”，实际只有光标在输入框里时才有反应
- **修复**：导入页激活时用一个 1px 不可见的 textarea 当“粘贴承接器”持有焦点（`active` 由 App 按 `module === "import" && importTab === "import"` 传入；`pointer: coarse` 触屏不启用，避免 iPad 聚焦可编辑元素弹软键盘），所有 ⌘V 的 `paste` 事件经它冒泡到原有 `onPasteImages`；点输入框 / 下拉框聚焦照常归它们，`mouseup` 后再把焦点还给承接器（不抢正在编辑的输入框、`select` / 链接与文字选区）；承接器里空格 / 方向键 / PageUp/Down / Home/End 改为滚动导入页卡片，键盘滚动不退化
- **兼容**：图片取自 `clipboardData.items` 的 `image/*` 文件，`items` 拿不到时回退 `clipboardData.files`；`png / jpeg(jpg) / webp / gif` 直传后端，macOS 剪贴板的 `image/tiff` 等后端不接受的格式用 canvas 转 PNG 再传（此前直接拿 MIME 子串当扩展名，`image/jpeg` 变 `jpeg`、`image/tiff` 会被后端拒绝）；纯文本粘贴不受影响
- **暂存流程**：⌘V / Ctrl+V 或把图片文件拖进导入页后不再立刻启动导入，而是在提示框里显示缩略图；可继续粘贴/拖入累加（最多 64 张，每张可 × 移除或「清空」），缩略图全部就绪前「开始导入」置灰，全部就绪后点它才把暂存的图片一次送入 `import_paste`
- **拖入图片**：新增 Tauri 命令 `read_image_file`（`src-tauri/src/commands.rs`，桌面/iOS 两份 invoke 列表均注册）按路径读 png / jpeg / webp / gif（单张 ≤30MB，与 `import_paste` 一致）成 base64；前端监听 `getCurrentWebview().onDragDropEvent`（仅导入页激活时）识别拖入并转成暂存项，非图片文件忽略并提示，另有 HTML5 drag/drop 兜底
- 来源校验移到点「开始导入」时：未选来源也可以先粘贴/拖入暂存，开始按钮禁用并悬停提示缺什么
- 验证：`npm run typecheck`、`npx vitest run src/lib/clipboardImages.test.ts`（8 个用例）、`npm run build` 通过；根因依赖 WKWebView 焦点行为，本轮未做桌面真机实测
- 新增：`src/lib/clipboardImages.ts`（`imageFilesFromClipboard` / `imageExtFromMime` / `isTextEditable`）与单测 `src/lib/clipboardImages.test.ts`
- 验证（暂存 / 拖入改动）：`npm run typecheck`、`npx vitest run src/lib`（20 个用例）、`npm run build`、`cargo check` 通过；`npx tauri build --bundles app` 重新打包成功（`target/release/bundle/macos/QuestionVault.app`）；拖放与缩略图交互尚未人工实测

**列表卡片公式截断**
- **根因**：列表用的 `QuestionSummary.body` 在 Rust 侧截到 400 字，旧逻辑只检查 `$` 是否成对。若截断点落在 `\[…\]`（本用例是 `\(…\)` 与 `$…$` 都成对、之后开始一段 `\[ \Omega_{n}(a)=…`）中间，`\[` 没有对应的 `\]`，卡片（`Markdown lite`）整段公式退化成原文；右侧详情读的是完整正文所以正常
- **修复**：`core/src/db.rs` 的 `row_to_summary` 改用 `pipeline::truncate_math_safe`（覆盖 `$…$`、`$$…$$`、`\(…\)`、`\[…\]` 四种定界符），把未闭合的公式连同开定界符一并截掉；答案标记前的 400 字上限不变
- 验证：`cargo test -p quizvault-core list_body_truncation` 两个用例通过（含新增 `list_body_truncation_drops_unclosed_bracket_math` 复现 MA 题库 `01a24556`）

### v0.48.9（2026-12-16）助手悬浮抽屉桌面/iPad 统一 + 三缘把手与尺寸记忆
- **桌面统一悬浮**：桌面端助手抽屉改与 iPad 同款绝对定位覆盖层，不再挤占各栏；移除旧流式 5px 拖拽列与按钮列宽补偿
- **悬浮质感**：四缘内缩（右缘 4px、上下 5px）、全圆角 + 全边框 + 加深圆角阴影 `0 16px 48px`；外层不再 overflow-hidden（此前裁掉圆角阴影的根因）；收起时阴影置 none 避免出屏漏影
- **三缘把手**：左缘中部宽度把手 + 上/下缘中部高度把手（Pointer 鼠标/触控通用；上缘拖拽同时移位置，最小高 200px）
- **尺寸记忆**：宽/高/上缘偏移拖拽抬起落盘（`qv.assistantWidth/Height/OffTop`），收起再滑出按上次尺寸恢复；窗口变小时自动钳进可用区
- 验证：`tsc` 通过；桌面真机运行实测；iPad 真机包编译（安装待设备可达）

### v0.48.8（2026-12-16）iPad 题库助手悬浮抽屉
- **悬浮不挤压**：iPad（触屏）下助手抽屉改绝对定位覆盖层，从右缘平移滑入/滑出，宽度 `min(asstW, 78vw)`，不再占用流式宽度挤压各栏；桌面端保持原挤压式不变
- **左缘中部宽度把手**：竖向胶囊条 Pointer 触控拖拽改宽（224–760px，落盘记忆）；收回走面板头部 X / 顶栏开关（抽屉上缘在工具条之下，开关不被遮）
- 视觉：左圆角 + 左边线 + 投影，浮起卡片质感；收起时平移出右缘被父容器裁掉，对话常驻 DOM 不丢
- 验证：`tsc` 通过；iPad 真机包编译、devicectl 安装启动实测

### v0.48.7（2026-12-16）桌面端章节排序对齐 iPhone 版中文序数规则
- **问题**：桌面端 `chapterTree.ts` 排序只认名称第 0 位的数字/「第」，「§1.1」「（一）」等序数写法识别不出 → 拼音序（「（二）」(er) 排在「（一）」(yi) 前）；与已修复的 iPhone 端规则不一致
- **修复**（与 iPhone 端 `QvChapter.swift` dfe0059 版完全对齐）：`leadingNumber` 先剥掉开头「§/第/章/节」序数标记，阿拉伯数字用 `[0-9]` 显式限定，中文数字一~亿（十/百/千组合）不变；`compareName` 只有一个有数值时**有序数的排前面**，双无数值回落 **Unicode 码位序（不再按拼音）**
- 影响范围：题库管理侧栏 + 组卷工作台的章节树排序（`buildChapterTree` 内部唯一调用点）
- 验证：19 个混合名称（§1.1/第N章/（一）/中文数字/纯汉字/ASCII/数字开头）在 TS 实码排序与 Python 复刻 Swift 版排序**逐项一致**

### v0.48.6（2026-12-16）iPhone 版层级内搜索 + 助手改底部抽屉
- **各级题目列表内置搜索框**：全部题目/任意章节列表页下拉到头出现搜索框（`.searchable`），回车即搜**本层级**——筛选语义与列表完全一致（章节前缀命中全部下级）；清空搜索框自动恢复完整列表；无命中时提示「没有命中『关键词』的题目」
- **底部工具栏改版**：取消「搜索」标签页（搜索入口已并入各级列表）；「助手」标签改为**向上弹出的对话抽屉**——点按钮弹 `.sheet`（medium 停靠高度、可上拉 large），内容与写操作审批流程与原助手页完全一致（复用 AssistantView，会话用全局单例不因关抽屉丢失），抽屉导航栏加「完成」关闭
- 实现要点：TabView selection 监听——助手占位标签（Color.clear）选中即弹抽屉并把选择态回退到上次标签；抽屉高度 `presentationDetents([.medium, .large])`（iOS 16+）；SearchView 文件保留备用不再进 Tab
- 验证：Swift 静态评审（searchable/Tab selection 回退/presentationDetents 均为 iOS 16 可用 API）；编译首验在用户 Mac

### v0.48.5（2026-12-16）iPhone 版章节树排序切换 + 卡片右下角试题代码泡泡
- **章节列表排序切换**：题库页工具栏新增排序菜单，可在「按名称 / 按题目数」之间切换（默认按名称，与原行为一致，章节目录树本就按 qvCompareName 排序）；按题目数为降序，并列回落名称序。纯展示层排序，`QVChapterTree.build` 增加 sort 参数（name/count），`VaultStore` 缓存 stats 后切换排序即时重排无需重扫库
- **题目卡片右下角试题代码泡泡**：每卡底部行右侧新增唯一区分代码（`q_20261201_0083` 式数字字符串）的浅色泡泡——11px 等宽字体、浅灰底 `rgba(120,113,108,.13)`、圆角 999px、超长省略；有来源行时与来源同排右对齐，无来源时独占一行靠右（`margin-left:auto` 兜底）；深色模式自动适配
- 验证：Chromium 端到端双卡片（有来源/无来源）截图——泡泡均落右下角；Swift 编译检查

### v0.48.4（2026-12-16）iPhone 版题目卡片化 + 行内公式回流
- **题目卡片**（列表页）：整页 12px 留白（原先内容贴边），卡片白底/圆角/阴影（深色模式自动切 #1c1c1e 底），卡片间距 12px
- **卡片顶行**：编号泡泡（列表序号）+ 题型标签 + **难度星级**（★★★☆☆，0–5 钳制，未评不显示）
- **卡片底部来源行**：来源大类 + 细分合并显示（如 「习题集：数学分析习题集（第三版）」），无来源不显示
- **行内公式修复**：原渲染管线把每个文本段单独 `marked.parse`，每段被包成独立 `<p>`，行内 `$...$` 掉在两个段落之间被顶成**独占一行**（"设 $f$ 是在区间…"的故障样例）——改为占位符方案：整篇一次解析，公式 HTML 先存数组、markdown 里留纯文本占位符（无 markdown 特殊字符，marked 不改写），解析完原位换回；`$$` 行间公式仍独立成行居中；兜底抢救的 `$...$` 走同一占位路径（详情页/待入库预览同管线受益）
- 验证：渲染器 18/18；Chromium 端到端——用户截图的原句行内回流正确、$$ 仍块级居中、卡片/星级/来源行齐全

### v0.48.3（2026-12-16）iPhone 版白屏根因修复：自定义 scheme 的 URL host 陷阱
- **所有题目列表页（全部题目/任意章节/搜索）标题+白屏的根因**：内嵌 HTML 用 `qvres://math/marked.min.js` 引用包内资源，但自定义 scheme 的 URL 解析把**首段 `math` 当成 host**、`url.path` 只剩 `/marked.min.js`——scheme handler 按 path 取文件必然 404，脚本以空响应"加载成功"，`QV` 未定义，行渲染循环首行即抛、整页空白。题目/待入库图片的 `qvimg://`、`qvinbox://` 同病（详情页与预览的图从来就没加载出来过）
- **修复**：模板与 qv-renderer.js 统一改三段式 `qvres:///math/...`（空 host，全路径落 path）；handler 同时兼容旧两段式（host 非空时拼回首段），历史内容双保险
- 验证：URL 解析仿真 7 种形态全部命中正确文件；渲染器测试 18/18（图片重写断言同步更新为三段式）；Chromium 端到端渲染 + 故障注入通过；确认 katex/math 目录引用在 Resources phase（文件确实在包内，纯解析问题）

### v0.48.2（2026-12-16）iPhone 版列表页加固：单行渲染降级 + 分批首屏 + JS 错误浮层
- **章节子目录列表空白加固**（真机复现：1000+ 题「全部题目」可渲染，但「§1 …」子目录页整页空白）：宿主侧已验证 core/FFI 章节前缀匹配对含「§/空格」章节名返回正确（新增 `qv-ffi/tests/chapter_search.rs`：子目录 4 题/父章节 7 题全命中），Swift 过滤链路无误——剩余风险收敛为**数据相关的 JS 渲染异常拖垮整页**，本版三重加固：
  - 每行 `QV.renderBody` 包 try/catch，单行异常降级为原始文本显示，不再中断整页循环
  - `window.onerror` 红色浮层直绘页面顶部，真机截图即可拿到错误信息
  - 页脚显示「共 N 题」确认行数，空白/截断一眼可辨
- **1000+ 题列表首屏提速**：行渲染改 50 行/批 setTimeout 让出主线程，首屏即刻可滚动（原先整页同步渲染卡白屏约 10 秒）
- 验证：核心→FFI 章节过滤测试全绿；4 行样例在 Chromium 无头渲染截图正常（KaTeX 公式、meta 徽章齐全）

### v0.48.1（2026-12-15）iPhone 版启动闪退修复：章节树构建 assert + 列表数学渲染
- **修复启动闪退**（真机 Debug 构建 100% 复现，崩溃日志 `EXC_BREAKPOINT` 于 `QVChapterTree.merge`）：原实现顶层 `insert` 把待插入链 merge 进合成根节点时 id 必然不等，`assert(a.id == b.id)` 在 Debug 下直接触发 Swift runtime trap；库里有任何章节即崩
- 顺带修复同一函数 Release 语义的两个隐藏 bug（Python 复刻桌面 chapterTree.ts 语义验证）：顶层 merge 丢失链首节点自身（叶子章节不进树）、子孙计数错位——重写为逐层 find-or-create（每层 `count += exactCount`），与桌面端 buildChapterTree 完全一致
- **修复点开题目卡死/闪退**（控制台 `NSInvalidArgumentException ... Invalid top-level type in JSON write`）：`QvHTML.json(_:)` 用 `JSONSerialization.data(withJSONObject:)` 写**顶层 String**，Foundation 直接 raise ObjC 异常（Swift `try?` 接不住）——改用 `JSONEncoder.encode(String)`（详情页/待入库预览同路径受益）
- **题库列表与搜索结果改为行内渲染数学**（对齐桌面端）：整页单个 webview（`QvHTML.questionListHTML`，行内 KaTeX），行内图片移除不加载，点行经 JS 消息桥（`window.webkit.messageHandlers.qvnav`）进详情；`MathWebView` 增加 `scrollEnabled`/`onNavigate` 列表模式
- 验证：崩溃栈与日志逐帧吻合；修正算法对"叶子+父级混合/多级路径/空白段"用例输出与桌面端一致；JS 渲染管线 18/18 不变；纯 Swift 改动，qv-ffi 未动

### v0.48.0（2026-12-15）iPhone 版大功能补齐：同步三方向 / 题库助手 / 智能组卷 / 导入 lite
> 以 GitHub 最新版（v0.47.4）为基线；qv-ffi 新增 22 个导出，Swift 侧新增 6 个文件（2 store + 4 视图），全部功能复用 quizvault-core，与桌面端同一引擎。

- **同步设置（与桌面端设置页对齐）**：
  - 题库同步三种方式：双向合并（默认，mtime 新者胜、双份保留、删除不传播）/ 以本地为准 / 以远端为准；镜像方向先出预览（将上传/下载/删除多少）再确认执行，删除数超过对侧一半被防误删保护阻止（`qv_sync_preview` + MirrorPreview）
  - 设置同步：从 WebDAV 拉取设置 / 上传设置到 WebDAV（`qv_settings_pull/push`，设备专属字段保留本机；embedding 配置变化自动清旧向量）
  - `qv_sync_start` 增加 direction 参数；每日自动全量校验只对合并方向触发（与桌面端一致）
- **题库助手**（桌面端 v0.32.0 起功能的 iPhone 版）：流式对话（事件 kind=assistant-event，delta/tool/approval/done/error）、写操作审批弹窗（复用桌面端审批协议）、停止、清会话；写权限模式（询问/自动/只读）与阈值沿用设置；iOS 无 git 提交（core 已 cfg 掉）、无 python 工具（恒 false）
- **智能组卷**（组卷工作台核心动作的 lite 版）：章节多选圈范围 + 题型/难度过滤 + 排除已用题 → `draw_from_scope` 随机抽题（种子可复现）→ 逐题换一题（`redraw_one`）→ 保存/查看/删除试卷；导出 LaTeX 不在本期（需 tectonic）
- **导入题目 lite**：拍照（相机）/ 相册多选（≤50 张）/ PDF（≤100 页，Swift 侧 PDFKit 逐页渲染 PNG——core 的 poppler 拆页是桌面端方案，iOS 不可用），统一以 Images 输入进 core 导入管线（云端 PaddleOCR/视觉大模型 → 结构化 → 语义查重 → 待入库）；来源/来源说明/智能筛选/不导入例题与桌面端同语义；待入库队列支持预览（Markdown+图片，qvinbox:// 直读）、单题入库（可改章节）/丢弃/全部入库
- **设置页新增**：大模型（base_url/api_key/model/vision_model）、助手（专用模型、写权限模式、免确认上限）、OCR（云服务/视觉大模型、token、端点）四段配置，设置保存只动这四段 + webdav，桌面端其余字段不丢
- 相机用途说明（NSCameraUsageDescription）已加入构建设置；新增 qvinbox:// 图片 scheme（qv-renderer.js 的 renderBody 增可选 scheme 参数，向后兼容）
- 验证：cargo check（core+qv-ffi）零警告、cargo test 177+1 全绿（FFI 冒烟新增组卷/助手/导入方向校验 5 组断言）、tsc、vite build；JS 渲染管线 18/18；Swift 侧静态评审（沙盒无 Swift 工具链，编译在用户 Mac 验证）
- 说明：vitest 默认匹配会把 ios/Resources/math/qv-renderer.test.cjs 也抓进来报 ENOENT（相对路径读 marked.min.js）——上游基线即如此，该文件以 `node qv-renderer.test.cjs` 为准

### v0.47.4（2026-12-14）iPad 切模块与分隔条拖拽流畅度修复
- **题库管理常驻 DOM**：与导入、组卷一致改用 `hidden` 切换显隐，不再在切模块时卸载整棵题库界面（章节树 + 题目列表 + 详情 + KaTeX）；切回题库管理不再重建界面，约半秒延迟消除，章节展开/滚动等状态也随页面保留
- **分隔条拖动直改 DOM**：题库管理与组卷工作台的栏宽、范围树高度拖动期间，经 `requestAnimationFrame` 直接写入对应栏根节点样式；不再让每次 `pointermove` 都触发 React 整页重渲染，松手时才提交状态和落盘记忆值
- **范围**：题库管理两栏、组卷工作台左右两栏与左侧上下分栏；不改变栏宽上下限、localStorage 记忆键和现有布局计算语义

### v0.47.3（2026-12-14）iPad 同步后助手题数偏低修复
- **根因**：iPad 打开题库时先扫描当时已有的本地题目；WebDAV 随后下载其余题目，但同步完成只刷新云端状态，没有重建 SQLite 索引。题库助手的 `vault_overview` 读取旧索引，因此 1900+ 题的题库可能只报告同步前的 700+ 题；桌面端通常早已下载完整，所以不易触发
- **后端**：同步成功、失败和取消后统一执行增量扫描——即使中途取消，已下载到磁盘的题目也会进入索引；索引失败通过 `sync-done.index_error` 明确提示
- **前端**：同步结束后同时刷新题数、题目列表、搜索、待入库与组卷视图；常驻组卷工作台监听 `stats.question_count`，候选池不再停留旧计数
- **回归验证**：模拟「首次索引后又下载新题」，验证重扫后总数与按 id 查询均包含新题

### v0.47.2（2026-12-13）iPhone 版二次构建热修
- **`QuestionDetailView` 编译错误**：`"\(s, specifier: "%g") 分"` 不是合法 Swift 插值语法，改为 `String(format: "%g", s)` 并补 `import Foundation`（score 为 Double?，%g 去尾零）
- 教训：Swift 字符串插值不支持 format specifier，格式化一律走 `String(format:)`

### v0.47.1（2026-12-13）iPhone 版首次 Mac 构建热修（4 项）
> 用户 Mac 首构建的 issue navigator 截图定位，全部修复后重新打包。

- **文件名大小写**：`ios/Sources/Store/QVChapter.swift` → `QvChapter.swift`、`ios/Sources/Theme/QVColors.swift` → `QvColors.swift`，与 pbxproj 引用一致（macOS 磁盘大小写不敏感但 Xcode 项目项校验大小写，报错 "capitalization on disk is ..."）
- **`ALWAYS_SEARCH_USER_PATHS = NO`**：加入 Debug/Release 两处构建设置，消除 "Traditional header search style is no longer supported" 警告
- **`QvSchemeHandler` 补齐 `webView(_:stop:)`**：`WKURLSchemeHandler` 协议要求 start/stop 两个方法都实现，此前只有 start（任务同步完成，stop 为空实现）
- 版本号同步：Cargo.toml / tauri.conf.json / package.json / version.ts / MARKETING_VERSION / QVVersion.swift

### v0.47.0（2026-12-13）iPhone 原生版（SwiftUI）第 1 期 + UniFFI 桥接层
> 与 iPad 版（Tauri iOS，WKWebView 前端）并行的新产品线：UI 为 SwiftUI 原生重写，复用全部 Rust 核心。

- **新增 `qv-ffi` crate**（workspace 成员）：UniFFI 0.28 把 `quizvault-core` 包成 13 个函数 + `QvEventSink` 事件回调，复杂类型 JSON 过边界；主机端冒烟测试 `tests/ffi_smoke.rs`（建临时题库走通 打开→统计→搜索→CJK FTS→详情→知识点→设置读写→错误路径→事件注册 全链路）
- **iPhone 应用**（`ios/`）：打开/创建题库（容器 Documents/QuestionVault，文件 App 可见）、章节树（中文数字前缀排序，与桌面端同规则）、题目列表、详情页、全文搜索、WebDAV 同步（复用 core 同步引擎：合并方向、mtime 新者胜、断点续传、每日自动校验全部保留）、深浅色随系统
- **数学渲染**：详情页 WKWebView 内嵌 KaTeX 0.19.1（离线，含字体），`ios/Resources/math/qv-renderer.js` 平移桌面端 v0.46.0 全部修复（宏表、≠ 复合折叠、分数线 transform + 行距注入、环境映射、OCR 符号纠偏、`$` 价格保护、跨行公式拼回、HTML 清洗）；沙盒 node 测试 18/18
- **图片**：正文 `imgN.png` 由 JS 重写为 `qvimg://` 自定义 scheme，Swift 侧 handler 从题库目录直接读文件
- **设置保真**：iPhone 版只动 settings.json 的 `webdav` 段，桌面端新增字段不丢
- 构建：`./ios/Scripts/build-rust-xcframework.sh` 编 Rust 核心为 xcframework → Xcode 打开 `ios/QuestionVault.xcodeproj` 选 Team 即跑；详见 `ios/README.md`
- 第 1 期不做：编辑、导入（拍照/OCR）、组卷、导出、版本历史（与 iPad 版 v1 决策一致）
- 验证：`cargo check --workspace` 零警告、`cargo test`（core + qv-ffi）全绿、`tsc`、vite build；Swift 侧静态评审（沙盒无 Swift 工具链），iOS 编译在用户 Mac 首验

### v0.46.0（2026-12-09）Markdown 渲染改进：公式补丁链收敛 + GFM 导出对账
> 按《QuestionVault-Markdown渲染改进方案.md》（对 AFFiNE/BlockSuite 调研结论）分阶段实施；P3（列表截断改 mdast 块边界切）收益中等且涉及索引重建语义，本次未做，留待单独评估。

- **P0 公式补丁链收敛**：新增 `src/lib/remarkQvMathNormalize.ts`（mdast 层），原 `remarkRescueDollarMath` 并入；rescued 公式现在同样套用完整内容修复管线（环境映射 → 节点修复 → 行距加宽 → 符号纠偏，修复原插件 rescued 节点遗漏 `mapTexEnvironments` 的缺口）
- **跨表格单元格安全**：`\(...\)` 定界符改为「行级 + 表格单元格边界感知」配平（`qvMath.ts`），`\(a\) | b\)` 这类跨单元格残留不再被粘成公式；`\[...\]` 改为「连续非空行块」内配平，跨段落不粘合
- **P1 GFM 能力矩阵对账**（借鉴 AFFiNE `gfm.ts` 显式清单）：前端 remark 插件清单集中在 `src/lib/qvMarkdown.ts`；Rust `md_to_tex` 顶部声明同一张矩阵——表格/删除线/任务列表/脚注/自动链接五类「渲染✓ 导出✗」语法导出时**警告而非静默降级**：导出页显示 amber 警告块、试卷目录写 `<卷名>_导出警告.txt` 旁车文件、`exam-export-done` 事件携带 warnings
- **P2 KaTeX 宏表外置**：`\diver/\rot/\grad/\bm` 宏移到 `src/lib/katexMacros.ts`；README 运维说明：遇红色公式先用 `node --input-type=module -e "import katex from 'katex'; ..."` 探针确认「KaTeX 不支持该命令」再加宏映射
- **工程结构**：纯文本公式修复函数集中到 `src/lib/qvMath.ts`（Markdown 渲染 / mdast 插件 / 编辑器矫正三处共用，消除循环引用风险）；新增 vitest 前端测试（12 例：价格文本不救、跨单元格不粘合、$ 后空格公式提升、环境映射等）
- **顺手修复上游编译错误**：`std::fs::set_times` 自由函数至今 nightly-only（v0.44.11 引入），stable 工具链编译失败——两处改用稳定的 `File::set_modified`（Rust 1.75+）
- 明确不做（按方案）：不引入 BlockSuite/Yjs；不换 MathJax；不动 `list_body` 索引语义；`$` 奇偶性截断不变式、KaTeX 20px 最小字号均保留
- 验证：`cargo test` core 全绿（新增 `gfm_unsupported_syntaxes_warn`）、前端 vitest 12 例通过、`tsc`、vite build

### v0.45.13（2026-12-06）iPad 三栏布局与题目操作栏
- **iPad 章节栏改为常驻分栏**：章节筛选项固定在题目列表左侧，不再以浮层遮罩覆盖题目列表
- **三栏宽度可调**：章节、题目列表、详情栏之间的分隔条支持 iPad 触控拖拽，宽度记忆在本地
- **题目详情操作栏**：相似题、编辑、生成答案、删除统一加 Lucide 图标并移到知识点标签下一排居左；新增当前题「生成答案」按钮
- 验证：前端构建、iPad 模拟器编译与安装运行通过

### v0.45.12（2026-12-06）题库管理与 iPad 同步修复
- **设置新增题库管理**：列出已注册题库，支持新建、打开/切换、移出列表和删除；桌面与 iPad 共用同一套交互
- **安全删除**：删除题库文件时移到同目录下的隐藏回收站 `.QuestionVault-trash/`，可手动恢复；当前正在使用的题库需先切换后才能移除或删除
- **合并入口预留**：设置中提供「合并题库」即将推出占位
- **修复 iPad WebDAV 设置同步慢**：测试连接、状态检查、镜像预览以及应用设置拉取/上传改为阻塞线程执行，避免占用 Tauri 异步执行器
- 验证：前端构建、Rust `cargo check`、同步单测 25 项通过；桌面 App 与 iPad 模拟器应用均构建成功

### v0.45.11（2026-12-05）手动三方向同步
- **同步方向手动可选**：设置页与顶栏同步按钮均提供「双向合并 / 以本地为准 / 以远端为准」。双向合并保持原行为（修改时间新者胜、冲突双份保留、删除不传播）；以本地为准会上传本地改动并删除远端多余文件；以远端为准会拉取远端改动并删除本地多余文件
- **修复本地删题后同步又回来**：需让云端删除生效时选「以本地为准」；回退本地改动或新设备对齐云端选「以远端为准」
- **镜像删除保护**：执行前预览上传/下载/删除数量并要求确认；删除超过对侧文件总数 50% 自动中止；本地删除移入 `.qb/trash/<时间戳>/` 可恢复，不硬删
- **顶栏同步改为方向选择对话框**：镜像方向在对话框内完成二次确认；每日自动全量校验只在双向合并方向触发
- 验证：`cargo check`、core 测试 175 通过（1 个既有 macOS 符号链接环境失败与本次无关）、新增 4 个镜像计划单测、`tsc` 通过

### v0.45.10（2026-12-05）待入库 LLM 终审与结构化元数据丢失修复
- **待入库手动 LLM 终审**：对比面板每道相似题下新增「LLM 终审」按钮（与题库详情页同款交互），直接读待入库 question.md 正文与库题正文，经 `judge_similarity` 给出 同题/变体/部分重合/相关/不同 + 置信度；切换预览题自动清空结果
- **修复批量导入元数据整体丢失**：防概括检查只拿题干与含长解答的整段转写比长度，证明题题干天然远短于原文，被误判「压缩」→ 重试仍误判 → 兜底原始转写，题型/章节/难度/知识点/关键词全部为空。现按「题干+答案」合计长度检查，重试警告措辞同步修正，不再与题干/答案分离规则矛盾
- **修复待入库列表公式不渲染**：摘要压成单行后 `\[...\]` 紧跟文字，归一化为 `$$...$$` 时未补前导换行，开头 `$$` 粘在文字行尾不在行首，remark-math 无法按块级解析而退化为源码（预览面板因 `\[` 独占一行不受影响）；现统一让 `$$` 独占一行
- 验证：`cargo test`（新增长证明回归用例）、`tsc`、react-markdown SSR 探针（单行/多行/连续公式/行内 `\(...\)`/单行 `$$` 五情形）通过；若旧版导入已产生空元数据待入库题，需人工补填或由助手补全

### v0.45.9（2026-12-05）公式环境渲染与待入库解析修复
- **修复公式环境渲染**：单行 `$$...$$`（定界符与内容同行）被 remark-math 解析成行内数学，align/alignat/gather 等 display-only 环境报错——现归一化为块级公式，行内兜底强制按行间渲染；`flalign`/`eqnarray`/`multline` 映射到 KaTeX 支持的 `aligned`/`gathered`
- **修复待入库编辑模式不显示知识点/关键词**：`parseQuestionDoc` 只接受缩进列表项，而题库渲染器写出的 YAML 列表项顶格（无缩进），导致解析结果恒为空
- **同步页布局**：「应用设置同步（settings.json）」区块移到「立即同步」按钮之后，用分割线隔开，去掉灰色卡片底
- 验证：`tsc`、react-markdown SSR 探针（含真实题库文件）通过

### v0.45.8（2026-12-05）设置同步独立化与 iPad 紧凑 UI
- **应用设置同步与题库同步分开**：题库同步不再自动读写 `settings.json`；设置 →「同步」新增显式「从 WebDAV 拉取设置」「上传设置到 WebDAV」两个按钮，覆盖式同步 LLM（含密钥）、助手、OCR 云端字段与自定义来源；WebDAV 凭据、本机 OCR 路径保留本机；embedding 配置变化自动清空旧向量
- **iPad 默认紧凑 UI**：粗指针设备根字号 18px→16px，iPad 导航默认只显示图标（手动关过后尊重用户选择）
- **LLM 请求重试**：`LlmClient::post` 对 429/5xx 增加 3 次重试（2s/4s 退避），减少批量结构化因瞬时故障走兜底丢元数据
- 验证：`cargo check`、`tsc` 通过

### v0.45.7（2026-12-04）公式渲染与 iPad 平台识别
- **应用设置跨设备同步**：`<远程目录>/_qv_app/settings.json` 保存共享设置，题库同步前先拉取并按 `updated_at` 合并，再上传本地较新版本；API Key、embedding key、助手 key、OCR token 同步，WebDAV 凭据、本机 OCR 路径和设备开关保留本机
- **OCR 公式规范化**：align/align*/alignat/gather/multline 等独立显示环境改用 `\[...\]`，不再用 `$$...$$` 包裹；全局删除不支持的 `\displaylimits`。视觉转写、Paddle 本地/云 OCR、结构化、LaTeX 导入和答案转写统一应用
- **修复待入库列表公式退化为源码**：摘要截断旧逻辑只校验单个 `$`，截断点落在 `$$...$$` 内会留下未闭合定界符；现在正确识别 `$...$`、`$$...$$`、`\(...\)`、`\[...\]` 并在公式内部截断时回退到公式起点
- **修复 iPad 被识别为桌面端**：iPadOS 默认使用 Macintosh UA，`isIOS()` 增加 `MacIntel + maxTouchPoints > 1` 判定；iPad 启动直接打开默认题库
- 验证：OCR/答案/截断回归测试通过；`cargo check`、`tsc` 通过

### v0.45.6（2026-12-03）iPad 版：VaultPicker 一键创建
- **iPad 专属欢迎页**：iOS 没有目录浏览 UI，「选择位置并创建」无意义——VaultPicker 在 iPad 上只显示一个「创建题库」按钮，一键打开应用容器默认题库（`Documents/QuestionVault`，已存在则直接打开），并注明「文件」App 中可见；桌面端按钮布局不变
- `isIOS()` 判定从 App.tsx 提取为共享模块 `src/lib/platform.ts`
- 验证：`tsc -b`、`vite build` 通过；mock 截图双 UA 验证（iPad UA 单按钮 / 桌面 UA 原布局）

### v0.45.5（2026-12-03）iOS 链接修复：补 [lib] 声明
- **修复 iOS build 最后一步失败**：v0.45.0 拆出 lib.rs 时遗漏 `src-tauri/Cargo.toml` 的 `[lib]` 段——Rust 交叉编译全部成功（含 objc2/ring/sqlite 等 C 依赖），但产物里没有 `libquestionvault.a` 静态库，链接阶段报 `Library not found`。补上 `crate-type = ["staticlib", "cdylib", "rlib"]`（staticlib 给 iOS 链接、rlib 给桌面 main.rs，桌面行为不变）
- 验证：`cargo check --workspace` 通过；iPad 模拟器（iPadOS 27.0）`tauri ios dev` 首次完整跑通（此前被 Homebrew 旧 Rust 遮挡的问题需先 `brew uninstall rust`，详见下条排查记录）

### v0.45.4（2026-12-03）同步：列举为空根因实锤修复
- **diag 定位双重根因**（v0.45.2 矛盾守卫按设计触发，sync.log 第 8 行）：PROPFIND 返回 `status 207、raw 16`，样例 href 全部带 `/dav` 前缀，而 remote_root 是 `/QuestionVault/MA`——
  1. **前缀失配**：v0.44.4 的「剥重复段」把 remote_root 里的 `/dav` 剥掉了（URL 拼接不需要），但服务器返回的 href 永远带 `/dav`，`strip_root` 直接比较全部失配 → 16 个条目被全过滤 → 列举恒空。上传/清单/下载不走这条比较所以一直正常
  2. **Depth 方言**：坚果云的 Depth: infinity 实测只返回一层子项（1934 文件的库 raw=16），而 Depth:1 只返回目录自身（被当 Depth:0）——即使前缀对了，逐目录遍历也会空手而归
- **修复**：新增 `canonical()`（服务器 href 体系前缀 = base path + remote_root），一切 strip 比较走它；遍历栈改存相对路径，子目录名从带 `/dav` 的 href 对着带 `/dav` 的前缀剥，杜绝 `/dav/dav/...` 二次拼接；`list_dir` 加「Depth:1 只见自身 → infinity 重试当 Depth:1 用」的坚果云兜底；infinity 快路径的结果必须含嵌套路径才采信（防 depth 降级误判），否则退逐目录遍历
- **回归守卫**：canonical 前缀剥离、双体系自身过滤、相对路径栈防 /dav 翻倍三个新测试
- 验证：`cargo test` 162 通过、1 忽略；`cargo check --workspace`、`tsc -b`、`vite build` 通过
- **请做一次验证**：设置 → 同步 → 勾选「同步前全量校验远端」→ 同步。预期播报「远端实际 1934 个文件，待传输 0 个」（首次逐目录列举约 2000 次 PROPFIND，撞 429 会自动退避，耐心等待）；把 `.qb/sync.log` 尾部几行发来确认

### v0.45.3（2026-12-03）
- **模版样张编译日志落盘**：每次编译把完整 stdout/stderr 写入 `templates/<模版名>/compile.log`；成功也覆盖更新，避免误看旧失败日志。日志头含模版名与结果，正文保留完整命令、下载信息、字体/TeX 错误
- **超时也保留中止前日志**：新增详细进程执行结果，区分无法启动、超时与正常退出；600 秒超时终止 Tectonic 后仍收回并保存已经产生的输出，不再只剩一句「超时」
- **失败提示可直接打开日志**：设置 → 模版的失败提示显示完整路径，并提供「打开编译日志」「所在文件夹」；开始新编译或成功后清除旧日志入口
- 验证：`cargo test` 159 通过、1 忽略（新增日志落盘与超时输出保留回归）；`cargo check --workspace`、`tsc -b`、`vite build` 通过；mock 界面截图确认失败提示与两个日志操作按钮

### v0.45.2（2026-12-03）同步：全量列举恒空根治
- **sync.log 五连行实锤的根因**：日志显示「清单 GET 正常（50→550 增长）而全量校验列举 remote=0」——上传/清单/下载全部正常，唯独 PROPFIND 列举返回空，每次全量校验都把整库 1934 个文件判成「远端缺失」反复补传。最可能的原因：**坚果云对无尾斜杠的目录 PROPFIND 只返回目录自身**（Depth:1 被当 Depth:0），207 状态正常但条目只有自身一个，过滤后恒为空
- **修复：集合 PROPFIND 统一补尾斜杠**（`propfind_request` + infinity 快路径），回归测试覆盖中文目录名编码与斜杠不 double
- **「列举为空 × 清单非空」矛盾守卫**：全量校验前先取一次清单作旁证；清单显示远端有文件而列举为空（矛盾 = 列举通路不可信）→ **中止同步并明确报错**，绝不整库误传——即使还有未覆盖的服务器方言，也不可能再出现循环重传
- **sync.log 诊断增强**：新增 `diag`（原始条目数 / 首个 PROPFIND 状态码 / 是否 infinity / 前 3 个 href 样例）与 `errors_detail`（前 5 条错误明细）——再有问题凭日志直接定性
- 验证：`cargo test` 157 通过；`cargo check --workspace` 零警告；`tsc`、`vite build` 通过
- **请做一次验证**：设置 → 同步 → 勾选「同步前全量校验远端」→ 同步。预期播报「远端实际 N 个文件，待传输 M 个」且 N≈550+；无论结果如何，把 `.qb/sync.log` 尾部几行发来确认

### v0.45.1（2026-12-03）
- **修复自定义模版首次导入样张必超时**：样张编译单独使用 600 秒时限（原普通 PDF 编译统一 60 秒），允许 Tectonic 冷缓存首次下载 ctex、文档类依赖与字体；普通试卷导出及手动编译仍保持 60 秒，超时提示补充网络与缓存说明
- **修复大量下载日志阻塞编译进程**：`run_with_timeout` 改为后台线程持续排空 stdout/stderr——旧实现等子进程退出后才读日志，首次下载宏包时管道写满会把 Tectonic 阻塞，最终形成「60 秒超时」假象；新增 2000 行双管道大输出回归测试
- **模版上传状态提示**：入库后明确显示「首次编译可能持续数分钟（最多 10 分钟），后续使用缓存」，避免等待期间误判为卡死
- 验证：`cargo test` 157 通过、1 忽略；`cargo check --workspace`、`tsc -b`、`vite build` 通过

### v0.45.0（2026-12-03）iPad 版第 1 期
- **Tauri 入口拆分（iOS 链接前提）**：`src-tauri` 拆出 `lib.rs`——`run()` 挂 `#[cfg_attr(mobile, tauri::mobile_entry_point)]`，`main.rs` 只剩一行调用；invoke_handler 按平台分支（git 版本历史类命令不进 iOS，iOS 侧补 `open_default_vault_cmd`）。macOS/Windows/Linux 行为不变
- **iOS 配置目录兜底**：`dirs` 在 iOS 无平台实现（返回 None），`core` 的 `app_config_dir` 增加 iOS 分支——用应用容器 `HOME/Library/Application Support`（可写且稳定）
- **iPad 默认题库**：iOS 启动/切回时前端自动调用 `open_default_vault_cmd`——在容器 `Documents/QuestionVault`（Files App 可见）自动建/开默认题库；桌面无此命令，仍走 VaultPicker
- **iPad 布局适配**（`pointer: coarse` 自动生效，不影响桌面）：
  - 章节/筛选侧栏改**抽屉浮层**（工具条最左「章节」按钮唤出，点遮罩或选好章节收回）——iPad mini 也能题目列表 + 详情双栏
  - 鼠标拖拽分隔条（栏宽/助手抽屉）触屏下隐藏；列表栏宽上限按无常驻侧栏计算
  - 根字号 16→18px：Tailwind v4 全部 rem 计价，按钮/行高/圆角整体 +12.5%，触控目标放大
- **拖拽总线指针事件化**：dndBus 从 mouse 事件全面切到 Pointer 事件（鼠标/触屏通用），三个拖拽源（题目列表、章节树、组卷题卡）同步改 `onPointerDown`；触屏滚动接管手势（pointercancel）时取消拖拽不误触 drop
- **vite `host: true`**：`tauri ios dev` 从设备/模拟器可访问开发服务器
- `open_path_cmd` / `reveal_path_cmd` iOS 显式报错（指引去 Files App），不再静默空转
- 验证：`cargo test` 153 通过；`cargo check --workspace` 零警告；`tsc`、`vite build` 通过
- **Mac 侧 iOS 首构建步骤（一次性）**：
  1. `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`
  2. `npm install`（如依赖有变动）
  3. `npm run tauri ios init`（生成 `src-tauri/gen/apple` Xcode 工程；Bundle ID 已含在 tauri.conf.json 的 `identifier`）
  4. `npm run tauri ios dev`（真机插线 trust 后选设备）或 `npm run tauri ios build`；Xcode 打开 `src-tauri/gen/apple/*.xcworkspace` 可签名/调 Info.plist
  - 注：沙盒 Linux 无法交叉验证 iOS target——objc2-exception-helper 的 build script 需要 macOS `xcrun`，iOS 编译以 Mac 为准

### v0.44.17（2026-12-03）
- **「标记已传却远端缺失」不再静默全量重传**（用户实测：传到 300 停止后再同步，1634 个旧文件被整体重传）：
  - 定性：刚传的 300 个**算数**（在远端清单里，不会重传）；被重传的 1634 个是凭信任指纹"声称已传"的历史文件，全量校验真实列举时发现它们**在当前远程目录里不存在**——典型来源是早期配置错误时期（如远程目录误填 `/dav/QuestionVault` 实际传到 `/dav/dav/...`）的上传
  - **每日自动校验补传上限 100 个/次**：超限停止并明确报告"⚠ N 个此前标记为已传的文件在远端缺失，本次先补 100 个，剩 M 个——勾选「同步前全量校验远端」再点同步继续"；手动同步不设上限
  - **同步日志**：每次同步（含取消）把实际对比数字追加到 `.qb/sync.log`（JSON 行：本地数/远端实际数/上传/下载/未变/信任重传数/截断数），超 256KB 自动裁尾——争议场景凭日志定性
  - 设置页同步结果新增对应告警行
  - 验证：`cargo test` 153 通过；`cargo check --workspace` 零警告；`tsc`、`vite build` 通过

### v0.44.16（2026-12-03）
- **修复"取消后显示绿色已同步 + 点继续全部重新同步"**（用户实测，含一个数据安全风险）：
  - **时钟源 bug（严重）**：上传口径指纹的 remote_mtime 记的是**本地时钟**，而全量校验的真实列举是**服务器时钟**——两台机器差几秒，build_plan 就把整库误判成"远端变了"→ **集体下载覆盖本地**（用户看到的"重新同步、之前的都没了"）；期间本地若有新改动会被旧内容覆盖。修复：上传口径指纹只做**大小比对**（同大小=未变），远端真实缺失仍会上传补齐、真实改大小仍会下载——新增回归测试覆盖时钟偏差/大小变化/远端缺失三种场景
  - **"已同步未核实"不再显示实心绿**：计划为空但仍有信任指纹（=上次同步没跑完，文件靠本地指纹"声称已传"、远端清单未核实）时，顶栏显示**琥珀云** + 提示"N 个文件凭本地信任指纹判为已传，但远端清单尚未核实——点同步继续，每日自动校验兜底，或勾选「同步前全量校验远端」立即核实"；取消后还会带上"上次同步已取消"前缀
  - 验证：`cargo test` 153 通过（新增 full_check_does_not_mass_download_on_clock_skew）；`cargo check --workspace` 零警告；`tsc`、`vite build` 通过

### v0.44.15（2026-12-03）
- **断点续传验证 + 待传数量可见**（用户要求：确认停止后下次能接着传完；同步前显示还剩多少）：
  - **续传正确性**：新增单测模拟"同步到一半被取消"的三方状态——已入清单的、已 PUT 成功但清单未回写的（凭指纹信任）、还没排的，断言续传计划**只包含未传过的文件**，其余一律不重传；全量校验口径下信任文件必须回到待传列表
  - **取消后立刻显示剩余量**：此前取消后状态停在无信息的"上次同步已取消"，改为取消即复检——顶栏直接显示"待传 N"（悬停可见"待上传 X 个、待下载 Y 个"）
  - 验证：`cargo test` 152 通过（新增 resume_after_cancel_only_uploads_remaining）；`cargo check --workspace` 零警告；`tsc`、`vite build` 通过

### v0.44.14（2026-12-03）
- **同步进度全程可见**（用户实测：停止后再开同步，顶栏只剩一条无数字进度条）：
  - 原因：完成/总数要等传输计划构建完才有；而重启同步后引擎先连远端（确认目录、读清单），账号还在限流窗口时每一步都在 429 退避——这段时间计数只能是 0/0，顶栏无数字。且限流提示只显示在设置页，顶栏从不显示提示语
  - 修复：① 顶栏进度条旁直接显示「阶段 + 计数 + 提示语」（如"限流等待　坚果云限流（HTTP 429…），45 秒后自动重试"），不再只靠悬停；② 同步启动即播报"准备：正在连接远端…"，计划构建前的等待期也有明确阶段提示
  - 验证：`cargo check --workspace` 零警告；`cargo test` 151 通过；`tsc`、`vite build` 通过

### v0.44.13（2026-12-03）
- **同步进度计数在限流期间不再消失**（用户实测：取消后续传，进度条不再显示 已完成/总数）：
  - 原因：v0.44.12 的「限流等待」通知用 0/0 覆盖进度事件，顶栏计数只在 total>0 时显示——每次进入 429 退避（最长 300 秒），计数就消失、进度条退成 40% 无数字
  - 修复：进度回调与限流通知共享最近一次 done/total，「限流等待」事件携带真实计数——等待期间持续显示如"限流等待 1282/1936 坚果云限流（HTTP 429…），N 秒后自动重试"
  - 附带：取消后重同步时旋转图标不再显示红色（红色只属于空闲时的错误态，运行中为蓝色）
  - 验证：`cargo check --workspace` 零警告；`cargo test` 151 通过；`tsc`、`vite build` 通过

### v0.44.12（2026-12-03）
- **同步限流（429）根治**（用户实测：大库上传停在 1282/1936 长时间不动）：
  - **原因**：坚果云免费版限 600 请求/30 分钟。旧逻辑对 429 只退避 2 次（45s/90s）就把文件记为错误——对 30 分钟配额窗口毫无意义，之后每个文件都在"睡 135 秒 → 失败"里空转，计数器看似卡死，还会留下一大堆假错误
  - **不限次耐心退避**：429/503 改为等到窗口滑过为止（45s 起步每次 +45s、封顶 300s，尊重 Retry-After；分片睡眠随时可取消），**429 永不记为文件错误**，配额一恢复即续传
  - **全局自适应降速**：首次 429 后请求间隔降至 3s，再撞翻倍（封顶 30s），连续成功 30 次减半直至恢复全速——把请求速率摊平到配额曲线以下，不再反复撞墙
  - **限流可见**：进入退避时进度区显示"限流等待：坚果云限流（HTTP 429…），N 秒后自动重试；已自动降速，耐心等待即可"（10s 节流防刷屏），不再是无解释的静止计数
  - 验证：`cargo test` 151 通过（新增 rate_limit_pace_bumps_caps_and_decays：3s→6s→12s→24s→封顶 30s、成功 30 次减半）；`cargo check --workspace` 零警告

### v0.44.11（2026-12-03）
- **清理全部编译警告**：`filetime` 弃用 API 换 `std::fs::set_times`（下载回写 mtime、测试拨时间两处）；`db.rs` 多余 `mut`；移除 core 与工作区不再使用的 `thiserror`/`filetime` 依赖。现在 `cargo check --workspace` 零警告
- **全量校验透明度**（回应"重算相似索引后整体重新上传"的疑问）：重算索引只写 `.qb/index.sqlite3`（同步排除），不会也不能改动任何题目文件；看到的批量上传是 v0.44.10 每日自动校验首次运行时在补齐此前从未传完的远端缺口（只传远端真正缺失/不同的文件，本身即"只更新改动的部分"）。本版让这个过程完全可见：
  - 全量校验开始传输前，进度区先显示"远端实际 N 个文件，与本地比对后待传输 M 个"——传多少、为什么不传，一目了然
  - 设置页同步结果标注"（含每日自动校验）"，区分快速同步结果与自检第二轮结果
  - 验证：`cargo test` 150 通过；`cargo check --workspace` 零警告；`tsc`、`vite build` 通过

### v0.44.10（2026-12-03）
- **同步「快速完成」的透明度与自动收敛加固**（回应"1900+ 题没传完却说同步完成，会不会错判"）：
  - **透明度**：状态提示现在写明判定依据——"与远端一致（远端清单 N 个文件，其中 M 个凭本地信任指纹（每日自动校验兜底））"。快速完成 = 远端清单里 N 个文件与本地逐一比对无差异，其中 M 个是靠上次上传的本地信任指纹判定（清单缺失时的续传信任），不是凭空相信
  - **自动收敛（每日一次全量校验）**：每次零传输的快速同步完成后，若距上次全量校验 ≥24h（或从未做过），自动在后台再跑一次全量校验（禁用信任指纹、真实列举远端每个文件）：远端被删/被改的文件会立即重新上传自愈。UI 显示"自动校验远端（每日自检，全量列举，请稍候）"，期间仍可取消。完成后刷新时间戳，一天最多触发一次
  - 关键正确性：全量校验必须**同时**禁用信任指纹**并跳过**同步末尾的"信任补登清单"——否则远端删除会被补登机制永远掩盖，校验形同虚设（新增测试覆盖 trust=false 时信任文件回到待传列表）
  - 验证：`cargo test` 150 通过（新增 auto_full_check_gate：从未校验→触发 / 24h 内→不触发 / 25h→触发）；`cargo check --workspace`、`tsc -b`、`vite build` 通过

### v0.44.9（2026-12-03）
- **修复大题库（1900+ 题）打开变慢/假死**：
  - **主线程阻塞（假死转圈的真凶）**：`sync_status_cmd` / `sync_test_cmd` 是同步命令、跑在 Tauri 主线程上，打开题库时的同步状态检查会联网读远端清单——网络不通时整个 App 转菊花最长 60s+。两个命令改为 `#[tauri::command(async)]`（离开主线程），状态检查用 10s 短超时、测试连接 15s（拿不到结果就按错误态显示，绝不拖住打开流程）
  - **索引全量重建（随题数变慢的主因）**：`scan()` 此前每次打开都重读重解析全部题目且逐题逐语句自动提交（1900 题 ≈ 上万次事务+FTS5 全量分词）。改为：① questions 表新增 `file_mtime`/`file_size` 列（老库自动迁移，首次全量重建一次），扫描时按文件 mtime+size 跳过未改动题目——重开题库只处理差异，毫秒级；② 全部写入 + 缺失删除合并为**单事务**（`IndexDb::sync_scan`）
  - 批量生成答案 / 批量编辑写库时顺带记录文件元数据，避免之后一次无谓重扫
  - 验证：`cargo test` 149 通过（新增 `scan_is_incremental`：未改跳过、改动拾取、删除清理）；`cargo check --workspace`、`tsc -b`、`vite build` 通过

### v0.44.8（2026-12-03）
- **同步中图标的旋转方向改为逆时针**（顶栏 refresh-cw）：keyframes 不变，加 `[animation-direction:reverse]` 反转播放方向
- 验证：`tsc -b`、`vite build` 通过

### v0.44.7（2026-12-02）
- **断点续传精确化**（用户实测反馈：1736 个待传、236 时停止、重开却从 1536 开始的账要算清）：
  - **原因**：远端清单每 200 个文件才回写一次，重开同步时只有清单里记了的文件算"已完成"——停在 236 时盘上清单只记到 200，所以 1736−200=1536；本地指纹虽记到 225（每 25 节流），但"清单没有 = 待上传"仍被重传
  - **取消前最终落盘**：取消时把已完成文件的指纹最后写一次盘，236 停 → 盘上就是 236（消灭 25 节流批次的尾差）
  - **续传信任**：本地有文件、远端清单没有、但指纹表明上次 PUT 已成功且本地未再改 → 判为不变、不重传；同步正常结束时把这些文件补登进远端清单，一次同步彻底收敛
  - 远端清单回写批次 200 → 50（尾差上限从 199 降到 49；信任机制下仅作为本地状态丢失时的兜底粒度）；`sync_status` 在远端根变化时不再使用旧指纹做信任判定
  - 效果：停在 N 个时重开，从 总数−N 继续（误差 ≤ 取消瞬间正在传的少数几个文件）
  - 验证：`cargo test` 149 通过（新增 build_plan_resume_trusts_uploaded_fingerprints）；`cargo check --workspace`、`tsc -b`、`vite build` 通过

### v0.44.6（2026-12-02）
- **WebDAV 增量续传**：大题库（数千至上万题）同步从「每次全库重传、动辄失败」改为只传差异 + 断点续传。传输计划本就是增量的（build_plan 只列差异文件），本版消除的是计划之外的请求风暴与「失败即归零」：
  - **每文件 1 个 PUT（原 6–7 个请求）**：新增远端目录存在性记忆（`ensure_parent_dirs` + `missing_dir_chain`，由远端清单预填已确认目录），上传不再对每个文件逐级 MKCOL；万题库同步请求数从 ~7 万次降到 ~1 万次，不再撞坚果云 600 次/30 分钟限流
  - **断点续传**：每成功一个文件立即更新双端指纹——本地 `.qb/sync_state.json` 每 25 个文件节流落盘、远端 manifest 每 200 个文件回写一次；中途失败/断网/杀进程后，下次同步自动跳过已完成文件，只补剩下的
  - **限流退避**：PUT/GET/清单读写遇 429/503 自动 45s/90s 分片退避重试（等待期间可取消）；瞬时网络抖动 5s/10s 自动重试
  - **3 线程并行传输**：请求总数不变，墙钟时间约为原来的 1/3
  - 冲突处理口径不变（双份保留），指纹更新与结束重建一致；取消时已传文件的断点记录同样保留
  - 验证：`cargo test` 148 通过（新增 missing_dir_chain_basic 单测）；`cargo check --workspace`、`tsc -b`、`vite build` 通过

### v0.44.5（2026-12-02）
- **多题库分文件夹同步 + 顶栏同步按钮状态机**：
  - **远端结构**：每个题库同步为「远程目录」下的同名子文件夹（vault 根目录文件夹名，如 `/QuestionVault/Test`）；`vault_remote_root` 统一计算（含 v0.44.4 的 /dav 剥重），manifest / 冲突副本 / 指纹全部按库隔离
  - **同步状态检查**：新命令 `sync_status_cmd` → `sync::sync_status`（1 次 GET 清单 + 本地遍历 + build_plan 三方比对；清单缺失不做全量列举、按待同步处理）；打开题库、同步完成、设置对话框关闭时自动复检
  - **顶栏按钮四态**：与远端一致 = 绿色 cloud-check；有差异待同步 = cloud-upload（Lucide 无 cloud-backup，用云+上箭头表示有待同步）；同步中 = refresh-cw 旋转（原有）；上次同步出错 = 红色 cloud-alert；未配置 WebDAV 仍为灰色 refresh-cw-off。悬停提示显示状态详情（待上传/下载数量、错误信息）；错误态点击可重试
  - icons.tsx 新增 IconCloudCheck / IconCloudAlert（cloud-backup 在 lucide 中不存在，未采用）
  - 验证：`cargo test` 146 通过（新增 vault_remote_root_uses_subfolder 单测）；`cargo check --workspace`、`tsc -b`、`vite build` 通过；mock 截图验证 synced（绿）/pending（灰云）/error（红云）/深色主题四态渲染

### v0.44.4（2026-12-02）
- **修复 409 AncestorsNotFound + 远程目录 /dav 重复前缀自动剥离**：错误信息显示用户把远程目录填成了 `/dav/QuestionVault`——实际请求打到 `…/dav/dav/QuestionVault`，坚果云对祖先缺失的路径返回 409 Conflict（AncestorsNotFound）而非 404。两层修复：
  - `norm_remote_dir_for`：规范化远程目录时按段剥离与服务器地址路径尾部重复的前缀（server=…/dav 且 remote_dir=/dav/xxx → /xxx；整段匹配，/davison 不会被误剥；只剥与服务器地址重合的段，其它服务器不受影响）
  - 409 一律视同「目录不存在」：list_dir 空返回（与 404/410 并列）、mkcol_all 容忍（与 405 并列）、测试连接的目录探测视为「将自动创建」；status_hint 加 409 中文提示（含「检查是否多填了 /dav」指引）
  - 设置页同步提示补充：远程目录填网盘根下路径即可，不要包含地址里的 /dav
- 验证：`cargo test` 145 通过（新增 norm_remote_dir_strips_duplicate_dav_prefix 6 断言单测）；`cargo check --workspace`、`tsc -b`、`vite build` 通过

### v0.44.3（2026-12-02）
- **顶栏右端新增同步按钮**（Lucide refresh-cw）：同步状态全局共享（新 `src/lib/syncJob.ts` store，事件只在 App 启动时注册一次），从顶栏或设置页启动效果一致——同步进行中按钮图标旋转，左侧紧邻显示进度条（done/total + 百分比）和停止按钮（Lucide square，点击即取消）；直接点顶栏按钮也可开始同步；未配置 WebDAV（服务器/用户名/应用密码任一为空）时显示 refresh-cw-off 灰色不可点击样式，悬停提示去设置。设置页同步区的运行/进度/结果展示改用同一 store（行为不变），设置对话框关闭后顶栏按钮可用状态自动刷新
- 验证：`tsc -b`、`vite build` 通过；mock 截图验证浅色/深色两主题下运行态（进度条+停止+旋转图标）与空闲态渲染

### v0.44.2（2026-12-02）
- **修复 WebDAV 同步全部请求 410 Gone 的真正根因**：`encode_path` 丢失前导 `/`——`"/QuestionVault"` 被编码成 `"QuestionVault"`，与去掉结尾 `/` 的 base 拼成 `https://dav.jianguoyun.com/davQuestionVault`（路径并进主机名），坚果云网关对未知路径一律返回 410 Gone。表现为 v0.44.0 的「PROPFIND 410」和 v0.44.1 的「MKCOL 410」，一切非根路径请求全军覆没。修复后逐段编码保留 `/`（含开头），新增两个回归守卫单测：`encode_decode_path_roundtrip` 加前导斜杠断言、`url_composition_keeps_slashes` 验证 base+path 拼接
- 验证：`cargo test` 144 通过；`cargo check --workspace`、`tsc -b`、`vite build` 通过

### v0.44.1（2026-12-02）
- **修复 WebDAV 同步 410 Gone 失败 + 新增测试连接按钮 + 远端清单快速同步**：
  - **410 Gone 修复**：坚果云对不存在的目录 PROPFIND 返回 410（而非 404），旧版把 410 当致命错误直接失败。现在 410 与 404 同等视为「目录不存在」→ 自动 MKCOL 创建，首次同步不再报错
  - **测试连接**：同步设置页新增「测试连接」按钮（`sync_test_cmd` → `sync::test_connection`），用表单当前值探测两步——先 PROPFIND 服务器地址本身（网络/认证/WebDAV 支持），再探测远程目录；返回中文诊断：401/403 → 应用密码不对（坚果云用第三方应用密码不是登录密码）、404/410 → 地址可能少了结尾的 `/dav`、目录不存在 → 将自动创建。不保存配置、不改远端数据
  - **远端清单（manifest）快速同步**：每次同步后把远端文件现状（路径→mtime/size）回写到远端 `.qv-sync/manifest.json`；下次同步默认只读清单（1 次 GET）不再逐目录 PROPFIND 全量遍历——坚果云免费版限 600 次请求/30 分钟，2000 题的题库逐题列目录必超限。清单缺失/损坏自动退化为全量列举并回写新清单（自愈）；两端都用本引擎同步时清单即远端权威视图。设置页新增「同步前全量校验远端」复选框（按需，慢）。PROPFIND 返回 206（单页 750 条上限）时给出明确中文提示
  - 同步结束后也不再全量重列远端：远端视图 = 旧清单视图 + 上传文件以本地元数据覆盖，回写清单并重建本地指纹
  - 常见状态码统一带中文提示尾巴（`status_hint`：401/403 认证、404/410 地址、429 限流）
  - 验证：`cargo test` 143 通过（新增 remote_manifest_json_roundtrip 单测）；`cargo check --workspace`、`tsc -b`、`vite build` 通过；mock 截图验证同步页浅色/深色渲染（测试连接按钮 + 全量校验复选框）

### v0.44.0（2026-12-02）
- **WebDAV 双向同步（桌面与 iPad 两端内置同一套同步引擎，iPad 版落地前先上桌面）**：
  - 新增 `core/src/sync.rs`：阻塞式 WebDAV 客户端（PROPFIND Depth:1 逐目录遍历、先尝试 Depth: infinity 一次拿全；GET/PUT/MKCOL；Basic 认证），quick-xml 解析 multistatus、httpdate 解析 getlastmodified、filetime 回写下载文件的 mtime（防止回传震荡）
  - 同步策略：手动点「立即同步」+ 按修改时间新者胜；**不传播删除**；上次同步后两端都改过的文件双份保留（本地副本在 `.qb/conflicts/<时间戳>/`，远端副本存为 `<路径>.qvconflict-<时间戳>`）；无同步记录的存量文件按 mtime 新者胜（首次同步不会被冲突复制淹没）；`.qb/`（索引+锁+同步状态）与 `.git/`（可选，默认关）不参与同步
  - 同步状态（路径 → 双端 mtime/size 指纹）存 `.qb/sync_state.json`，每次同步成功结束后整体重建自愈；远端根目录不存在自动 MKCOL
  - 后台线程执行（不占 vault 主锁），进度走 `sync-progress` 事件、结果走 `sync-done` 事件，支持中途取消（`sync_cancel_cmd`，文件粒度响应）
  - 设置对话框新增「同步」标签页：服务器/用户名/应用密码/远程目录/是否同步 .git + 立即同步按钮 + 进度与结果展示；`AppSettings.webdav` 带 serde(default)，旧 settings.json 兼容
  - 验证：`cargo test` 142 通过（新增 sync 模块 5 个单测：路径编解码、multistatus 解析、build_plan 各分支、本地遍历排除 .qb/.git、strip_root 变体）；`cargo check --workspace`、`tsc -b`、`vite build` 通过；mock 截图验证同步标签页浅色/深色两主题渲染正常

### v0.43.0（2026-12-02）
- **iPad 版移植 · 第 0 期：iOS 平台隔离改造**。目标是用 Tauri 2 官方 iOS 目标把应用带上 iPad（mini / Air / Pro 一套代码自适应），本期为纯编译层改造，桌面行为零变化：
  - `git2`（libgit2 为 C 库 + OpenSSL 依赖，iOS 交叉编译代价高）移入 core 的非 iOS target 专属依赖；`git` 模块在非 iOS target 才编译
  - iOS 上五个 git 命令（history/commit/reset/fork/merge）保留同名桩函数，调用返回「iPad 版暂不支持版本历史」友好错误；`ensure_repo` / `commit_vault_git` / 助手自动提交在 iOS 为空操作（写操作照常落盘，仅不提交）
  - `bins::find_bin` 在 iOS 一律返回 None（iOS 禁止 fork/exec）：pdftoppm 拆页、tectonic 编译、dvisvgm 等调用点全部走既有的「外部工具不可用」优雅降级路径；PDF 拆页将由 PDFKit 插件承担（第 2 期）、tectonic 改静态库内置（第 3 期）
  - macOS 菜单栏（.menu/.on_menu_event）仅编译进桌面 target
  - `tauri.conf.json` 新增 `bundle.iOS.minimumSystemVersion = 15.0`
- 验证：`cargo test`（core 137 通过）、`cargo check --workspace`、`tsc -b`、`vite build` 全部通过
- iPad 版分期计划与已拍板决策见开发记录（tectonic 移植进 App、WebDAV 两端内置同步引擎、付费开发者账号分发、Lucide 图标、拍照导入）

### v0.42.8（2026-11-19）
- **题库列表头部显示真实命中数**：原「500 题」是渲染上限（limit 500）不是真实数量；现在并行调用 v0.42.4 的 `search_questions_count`（与列表查询同一 WHERE，只取 COUNT 不受 LIMIT 影响），超出时显示「1350 题（显示前 500 道）」，未超出显示真实数字，与组卷候选池同一模式。目录树「全部 (N)」与各章计数经查证本来就是 `COUNT(*)` 真实值，无上限问题，未改动
- 验证：`tsc -b`、`vite build` 通过；mock 桩 count=1350 / 返回 2 条，截图确认头部显示「1350 题（显示前 2 道）」。纯前端改动，Rust 侧与 v0.42.4 相同

### v0.42.7（2026-11-19）
- **题库管理三栏宽度再平衡**：右侧单题详情栏原先没有显式最小宽，但实际被「题目列表栏上限 600px」顶住——宽屏下列表右分割线最多拖到 600，详情栏独占剩余全部宽度。现在详情栏最小宽 = 原先有效最小宽（列表拉满 600 时详情所剩宽度）的 **50%**（保底 320px），列表栏上限随行宽动态计算：2560px 窗口下从 600 放宽到约 1380。窗口变窄 / 章节栏拖宽导致上限缩小时自动钳回，不会挤没详情栏
- 验证：`tsc -b`、`vite build` 通过；mock 宽屏（2560px）模拟拖拽确认：拖 +800px → 列表 1180px；猛拖 +2000px → 钳在 1382px，详情栏徽标/题目/答案渲染正常。纯前端改动，Rust 侧与 v0.42.4 相同

### v0.42.6（2026-11-19）
- **修复组卷工作台右栏试卷卡片编辑后不刷新**：把题加入右侧试卷列表后，点卡片铅笔图标编辑保存，卡片上的题干正文、题型徽标、难度星标等仍停留在加入时的旧值（编辑其实已落盘，重新打开编辑器能看到新内容）。根因：paper 里存的是加入那一刻的 `summary` 快照，编辑保存回调原先只刷新了中间候选池。现在保存后用完整题号走后端 id 前缀检索回读最新 summary，替换试卷里对应条目的快照，卡片立即显示新正文与新 frontmatter（题型/难度/章节/知识点随卡片徽标一并更新）
- 验证：`tsc -b`、`vite build` 通过。纯前端改动，Rust 侧与 v0.42.4 相同

### v0.42.5（2026-11-19）
- **修复导出页试卷下拉列表不及时更新**（题数/总分停留在旧值）：导出页常驻挂载（hidden），试卷管理里的直接改动——重命名、「保存列表」、题目内嵌编辑（改动即存）、删除——原先只刷新试卷管理本栏 + 题量统计，从不通知导出页。现在这些路径统一 bump `examToken`（与工作台保存试卷同一信号），导出页监听到即重新拉取试卷列表，下拉选项的「N 题 · 共 X 分」实时同步
- **「保存列表」防旧副本覆盖**：该按钮原先把本地 `exam` 副本的题目列表/分值整体回写——「继续加题」刚保存完就点它时，若本地还没回读到新数据，会把刚加的题覆盖掉。现在先回读最新试卷再回写
- 验证：`tsc -b`、`vite build` 通过；mock 截图确认导出页下拉正常渲染「N 题 · 共 X 分」。纯前端改动，Rust 侧与 v0.42.4 相同

### v0.42.4（2026-11-19）
- **候选题池显示真实总数**：原列表上限 `limit: 1000` 导致「候选题池 · N 道」最高只显示 1000；后端新增 `search_questions_count` 命令（与 `search_questions` 共用同一 WHERE 拼接 `build_search_where`，只取 COUNT 不受 LIMIT 截断），前端并行拉取，超过 1000 时显示「候选题池 · 1350 道（显示前 1000 道）」。随机抽题走后端 `exam_draw_scope` 全量范围，不受此上限影响，行为不变
- **候选题池全文检索**：题数后面新增与题库管理同款搜索框（中文/公式/LaTeX/题号），250ms 防抖增量搜索——检索词与左侧范围/过滤条叠加生效（后端 FTS + 题号前缀匹配），空结果提示「没有匹配「…」的题目」
- 验证：core `cargo test` 130 项全过（新增 `search_count_ignores_limit_and_matches_search` 回归）、workspace `cargo check`、`tsc -b`、`vite build` 通过；mock 截图确认 1205 道时显示「1205 道（显示前 1000 道）」与检索「第 1200」命中 1 道

### v0.42.3（2026-11-19）
- **题库管理列表题号再调**（v0.42.2 的后续微调，经 A/B 预览后用户定稿）：显示格式由「编号01a1ef49」改为「**#01a1ef49**」；胶囊背景由 stone-700 调浅至 **stone-500**（#77777f），保持浅字（stone-100，悬停转白、底色加深至 stone-600）。选中/未选中行、亮/暗主题下均清晰
- 验证：tsc、vite build 通过；mock 截图确认亮（claudette-paper）/暗（notion-night）主题下选中行与未选中行的题号胶囊均可读。纯前端改动，Rust 侧与 v0.42.1 相同

### v0.42.2（2026-11-19）
- **题库管理列表题号改版**（右下角小字）：原为 `text-stone-300` 裸字，在选中行（浅蓝/深蓝底）上几乎不可见；改为深色底白字胶囊（`chip` 样式：stone-700 底 + stone-100 字，悬停微亮），浅/深主题与选中态下都清晰。显示格式由纯 id 前 8 位改为「编号01a1ef49」。`Qid` 组件新增 `label`（前缀）与 `chip`（深色底）两个可选属性，其余调用点（组卷工作台/试卷/待入库/详情）行为不变
- 验证：tsc、vite build 通过；mock 截图确认亮（claudette-paper）/暗（notion-night）主题下未选中与选中行的题号胶囊均可读。纯前端改动，Rust 侧与 v0.42.1 相同

### v0.42.1（2026-11-17）
- **候选题池文字禁拖选**：v0.42.0 的 `.qv-nosel` 对 Markdown 正文留了「可选中」例外，组卷工作台候选池条目里的题干文字拖过仍会被选中；新增 `.qv-nosel-all` 强制类（覆盖内容例外），应用到候选池每个条目——题干、来源徽标、展开详情整卡都不再响应拖选。题库管理列表的题目摘要保持可选中复制不变

### v0.42.0（2026-11-17）
- **待入库一键清除选择**：待确认队列工具条在全选框右侧新增「清除」按钮，只清勾选、不动队列（无勾选时置灰）
- **控件区禁拖选文字**（题库管理 + 组卷工作台）：新增 `.qv-nosel` 工具类，导航列、题库树、工具条、组卷工作台三栏、题目卡片标题/徽标等控件区域拖过不再选中文字；真正的内容区（输入框、Markdown 正文、题目摘要）显式放开，保持可选中可复制
- **题库助手权限分级三档**：输入框右侧、发送按钮上方对齐新增分段控件——**最严**（只读，助手只能检索与建议）、**适中**（写操作超阈值或删除类操作前弹窗确认）、**宽松 YOLO**（写操作全部自动执行）；改档即写回设置并在面板徽标实时反映，后端 `WriteMode` 三态逻辑不变

### v0.41.3（2026-11-16）
- **题库助手可改写待入库题**（延续 v0.41.2 的待入库选中快照）：助手获得两个新写工具，直接修改待入库队列中题目的 frontmatter 与正文——**编辑不等于入库**，入库/丢弃仍由用户在待入库界面按钮决定
  - `update_inbox_question_meta`（key = 块里的 batch/question_id）：改题型/难度/来源/来源详细说明/关键词/知识点/分值；chapter 走导入管线同款 `constrain_chapter` 白名单约束（只能归入题库现有章节，命不中归未分类，**不允许助手发明新章节**）
  - `update_inbox_question_body`：整替正文（题干 + `## 答案`）；忠实性红线与导入决策一致（v0.24.0）——原题有答案节则新正文必须保留（可修订内容，**整节丢弃直接被拒**），原题无答案不得虚构新增
  - 写回用题库同款 `render_question`（与 v0.40.9 待入库编辑器同一条路径），格式约定不破；updated 日期自动刷新
  - **权限门复用 v0.34.0 机制**：ask 模式影响题数超阈值先弹窗确认，readonly 全部禁用，yolo 自动执行；无删除类工具
  - **无 git/WriteLog**：按 v0.26.3 决策，助手对待入库题的编辑不触发 git 提交（队列题本就只在确认入库时入版本历史），但写完成会发 `assistant-vault-changed` 事件——待入库队列与打开的预览即时回读刷新
  - 系统提示与【待入库选中】上下文块同步更新：告知模型这两个工具的存在与用法；`patch_meta_fields` 从 `tool_update_meta` 提取为共用 helper（题库/待入库两个 meta 工具同源）
  - 已知边界：若用户正在预览编辑器里打开同一道题，助手的改写会被编辑器里尚未保存的旧内容覆盖——保存前请注意（后续版本再处理）

### v0.41.2（2026-11-16）
- **待入库勾选题对题库助手可见**：待入库列表勾选若干题后打开助手抽屉，输入区提示条自动带上「已选中 N 题（含待入库 M）」，发送时随消息快照给助手——后端拼【待入库选中】上下文块：这些题**尚未入库、不在索引中**（写工具不能直接作用于它们的 id），每题题干直接贴在块内（截掉答案节、限 800 字符），助手基于贴出的题干作答即可，入库/删除仍由用户在界面操作。与题库管理的【界面选中】（v0.39.2）并存，两类勾选可同时携带
- 实现：InboxView 勾选变化经 `onSelectionChange` 上报 App（`inboxSel`）→ `assistant_send_cmd` 新增 `inbox_selected` 参数 → core `build_inbox_selection_context`（纯函数读 inbox 目录 question.md，去重保序、缺文件计数忽略）+ 系统提示新增【待入库选中】说明 + 回归测试

### v0.41.1（2026-11-16）
- **拖拽体验修复（题库管理 + 智能组卷）**：
  - **拖动只拖整张卡片，不再跨卡片/UI 拖选文字**：拖拽总线开始时给 body 挂 `qv-dragging`（全局 `user-select: none` + `grabbing` 光标），结束/取消/ESC 自动恢复
  - **拖动悬浮卡升级**：原来只是小黑条标签，现在是带蓝边的白色卡片——标题栏（N 道题 / 目录名）+ 被抓取题的正文片段 + 落点提示，随鼠标移动（题库管理拖入章节树、组卷拖排序同款）
  - **落点确定时间缩减 40%**：章节树停留执行从 2 秒改为 1.2 秒；悬浮卡和目标行横线都带确定进度条
  - **拖放成功后选择器计数归零**：题目拖入目录后「已选 N」自动清零
  - **组卷试卷排序弃用 HTML5 拖放**（WKWebView 不可靠且拖选文字）：改走鼠标事件总线，拖动整卡、蓝色插入线指示落点、悬浮卡跟随，松开即插入；上移/下移按钮保留
- **导入查重接入 LLM 终审（LLM-as-a-judge，默认关，在设置 → 大模型设置里手动开启）**：embedding 阈值初判后，对进入「疑似/丢弃带」的候选对请大模型三分类（同题/变体/不同题）——**确认同题** → 自动去重；**确认不同题** → 摘除疑似标记放行；**变体与低置信** → 照旧留人工。调用失败自动回落原阈值判定并记一条导入日志，不阻断导入。规则要点：数学等价优先于表面文本（a+b≡b+a、不同 LaTeX 宏写法算同题）；题干截掉答案节再比对

### v0.41.0（2026-11-16）
- **相似度引擎修复：无关短题霸榜相似题面板**。用户实测：二重积分不等式（长证明题）的相似题 Top-N 被 `∫sin³x/cos²x dx`（92.0%）和 `lim_{x→0}(cos x)^{1/x²}`（91.7%）两道无关计算题占据。根因有两个，本版都修掉：
  - **长度失衡折扣的门槛量错了对象**：v0.27.3 的修复约定"较短签名 < 24 字符就按长度比打折"，但签名里每个字符间有空格填充、外面包 `[]`——`lim_{x→0}(cos x)^{1/x²}` 实际只有 11 个内容字符，量出来却是 24 字符，恰好越过 `< 24` 门槛，折扣被跳过；LCS 命中 22/24 = 91.7%。修复：长度一律按**内容字符**（去空格/括号）计量
  - **embedding 输入表示换为规范化 LaTeX**：v0.26.x 起公式被剥成单字符签名（`[_ x 0 ( x ) ^ 1 x ^ 2]`）再送 embedding，公式语义全丢。本版双通道分离：embedding 吃 `clean_embed_text`（归一化 LaTeX：`\dfrac`→`\frac`、去 `\left/\right/\mathrm`、数学模式空白删除、`^{3}`→`^3`），LCS 近逐字通道继续吃 `clean_sig_text` 字符骨架签名。两路文本都存进 `embeddings` 表（新列 `etext`）
- **沙盒实测（BGE-M3，同一对题）**：负例余弦 0.64→0.51、0.59→0.48（与正例"同主题积分不等式"0.72 拉开）；同题不同写法 0.81→0.88（规范化收益）；近逐字中文对不受影响
- **旧向量自动失效**：打开题库时迁移（user_version 3）会清空全部旧向量（旧向量与新查询文本不在同一分布）——**升级后请点一次顶栏「重新计算相似索引」**（按题量消耗 embedding API 调用）
- **设置里更换 embedding 配置自动清空旧索引**：保存设置时若 embedding 模型/接口/key 变化（含"未单独配置时改主接口地址"的情形），旧相似索引自动清空并提示重算，避免新旧向量混用导致相似度悄悄失真；「大模型」设置页 embedding 区域新增提示文案（含 Ollama + bge-m3 本地免费方案填法）

### v0.40.10（2026-11-14）
- **设置对话框改为 macOS 系统设置式构型**：顶部横排标签页改为左侧竖排标签栏（图标 + 文字，选中项高亮圆角块，参照 macOS 系统设置「聚焦」面板样式）；右侧为所选标签页的内容区，显示不下时内容区独立上下滚屏，不再撑高整个对话框
- **对话框总大小跨标签页恒定**：主体固定 540px 高（用 `shrink-0` + 固定高度类实现——注意 `flex-1` 的 `flex-basis: 0%` 会覆盖内联 height，是本次排查到的坑），切换 外观 / 大模型 / 助手 / OCR / 模版 任一页对话框尺寸都不变；宽度 600 → 660 以容纳侧栏 + 双列主题卡片

### v0.40.9（2026-11-14）
- **待入库预览编辑改为题库同款编辑器**：v0.40.8 的 question.md 原文编辑框换成与题库管理单个题目完全相同的 QuestionEditor——frontmatter 以表单填空呈现（章节下拉仅既有章节、题型 datalist 补全、难度 1–5、分值、知识点/关键词、来源/来源详细说明），正文为带 Markdown/LaTeX 语法高亮的编辑框（复制/剪切/粘贴/全选、渲染预览切换、一键矫正公式、导入答案转写、截图粘贴插图），保存/取消按钮在编辑器底部
- **图片支持**：编辑期间粘贴的截图写入待入库题目目录（新增 `inbox_images` 命令顺延 imgN 编号，与题库 `question_images` 对齐）；渲染预览按 batch+题目目录显示真图
- **保存链路**：`update_inbox_question` 入参从原文 text 改为解析后的 QuestionDoc + 图片（与题库 `update_question` 同构），后端用 `frontmatter::render_question` 规范回写；保存成功后回读磁盘刷新预览，保证显示与文件一致

### v0.40.8（2026-11-14）
- **新增 Notion 主题（日间/夜间/跟随系统）**：按 DESIGN.md（Notion 设计规范分析）token 严格映射新增主题预设——亮色 stone 阶 ← Notion 中性色（surface `#f6f5f4`、hairline `#e5e3df`、charcoal `#37352f`、ink `#1a1a1a`），blue 阶 ← Notion 紫（primary `#5645d4`、pressed `#4534b3`、brand-purple `#7b3ff2`、淡彩 lavender `#e6e0f5`）；暗色按「深色表面 + Notion 强调色」派生（brand-navy 系表面 `#070f24`/`#0a1530`，主 CTA 深底提亮 `#6f5fe3`）。预设专属几何规范：按钮 8px 矩形（rounded.md，非 pill）、白底卡片 12px（rounded.lg）、输入框 8px、紫色文字选区、Inter 优先字体栈——只作用于 Notion 预设，其他主题零影响（选择器挂 `html[data-qv-preset="notion-…"]`，特异度高于组件工具类）
- **全量 UI 元素跨主题审查：补齐暗色映射缺口 ~60 条**：逐个核对组件实际用到的颜色工具类与 `.dark` 映射表，把此前未映射、暗色下会刺眼/不可读的类按语义归入 `--d-*`（对全部暗色预设同时生效）——如 `text-stone-400/300`（次级文字）、`text-amber-200`（未点亮星标暗底改灰）、`bg-stone-800`（黑按钮）、`bg-amber-500`（拖放指示）、`bg-red-500/400`（危险操作）、`text-emerald-600`（成功提示）、`border-blue-500/400`、`accent-blue-600`（勾选框）等；`.dark` 基础变量新增 `--d-red/--d-red-hover/--d-emerald-hover`
- **待入库预览栏直接编辑（新功能）**：预览最右栏标题行新增「编辑」按钮，点击后整栏切换为 `question.md` 原文编辑框（frontmatter 的题型/章节/难度/来源/知识点 + 题干 + `## 答案` 一次全改），「保存/取消」确认后回写 inbox 对应文件并刷新预览解析与队列摘要；后端新命令 `update_inbox_question` 写入前用题库同款解析器校验 frontmatter（不闭合/YAML 非法直接拒绝），inbox 未进索引、写完无需重建

### v0.40.7（2026-11-13）
- **来源树视觉与章节目录对齐**：来源大类前改为文件夹图标（展开=开口，折叠=闭合，点击图标开合，与章节树同一 `FolderIcon` 组件与配色）；细分子项、「（未知来源）」行前也挂闭合文件夹图标；父子行缩进改为与章节树同一套（父层 4px、子层 18px，原先子层 28px 过深）
- **来源角标按子分类计数**：勾选整大类时角标数字 = 该大类的子分类个数（如「试卷」下挂 3 个子分类则计 3），勾单个细分仍计 1；无子分类的大类与「未知来源」计 1

### v0.40.6（2026-11-13）
- **来源树 checkbox 多选（含子项）**：左栏「来源」标签页的每个来源大类、每个细分子项前都有 checkbox，任意勾选组合（跨大类的子项也可以）取并集筛选；大类只勾了部分子项时显示半选（indeterminate）状态，整大类勾选时其下子项全部联动勾选。筛选模型相应从「单个大类 + 可选细分」升级为 `SearchFilter.source_sel: Vec<SourceSel>`（每项 = 大类 + 可选细分，SQL 按 OR 并集）
- **「未知来源」常驻兜底项**：来源树最后固定一行「（未知来源）」（未填 frontmatter source 的题，数量 = 总数 − 已知来源合计，数量为 0 也保留入口），可与其他来源并集勾选
- **有图/无图筛选（题库管理 + 智能组卷）**：两处筛选栏都新增「图片」下拉（不限 / 有图 / 无图），与难度、答案筛选并列，基于 frontmatter `has_images` 索引列过滤。注：智能组卷工作台里该筛选（与既有来源/答案筛选一致）作用于候选池列表；「随机抽 N 道」按钮走服务端按目录范围抽题，不受筛选栏约束（既有设计，未改动）

### v0.40.5（2026-11-13）
- **来源筛选升级为多选 + 标签页数字角标**：左栏「来源」标签页里，来源大类（含「未填来源」）可点选多个，题目列表取并集（命中任一选中来源即列出）；只要选中 ≥1 个来源，「来源」标签上显示蓝色数字角标——切到「章节」标签或点知识点时也能看到当前正处在来源子集里，继续挑选是在缩小这个子集。二级细分行为不变：点细分仍收窄为「单选该大类 + 该细分」，多选大类后细分自动失效。涉及 `SearchFilter.source: Option<String>` → `sources: Vec<String>`（SQL 改 OR 并集，含空串哨兵 → IS NULL）

### v0.40.4（2026-11-12）
- **题目配图显示修复**：待入库预览里带图题只显示 `[图：题目配图]` 占位——lite 模式一律不加载图片，且 inbox 题目未进索引、按 id 读图会「题目不存在」。本版：① 新增 `read_inbox_asset` 命令（按 batch + 题目目录直接读图）；② Markdown 组件新增 `inboxRef` 图片作用域，只要传了作用域（题库题 `questionId` / 待入库 `inboxRef`）就解析图片，lite 下解析成功也显示真图（限高 12rem），失败才回落占位；③ 待入库预览（题干/答案/全文）、待入库相似题对比、试卷管理题目预览、组卷工作台展开全文、题目详情相似题、编辑器渲染预览均接入真图。密集列表的收起态三行预览仍显示占位，不加载图片

### v0.40.3（2026-11-12）
- **应用图标重制为「满幅无框」**：v0.40.2 的满幅版是把原图放大裁剪，玻璃气泡边缘被画布切出的一圈蓝框很难看；本版改为重建背景——从原图内部蓝色渐变采样拟合出铺满 1024 画布的连续渐变底（原气泡边缘辉光被 48px 羽化过渡替换），卡片/Σ/星芒/网络图形原样保留。蓝色真正顶满四边、四角不透明，系统裁圆角后即为标准 macOS 图标效果
- 全部为 RGBA（alpha 全 255），满足 Tauri 构建校验；历史版本备份在图标交付包 `旧图标备份/`

### v0.40.2（2026-11-12）
- **热修：v0.40.1 在 Mac 上 `tauri build` 报错** `icon 32x32.png is not RGBA`——v0.40.1 的满幅图标存成了 RGB 模式，而 Tauri 构建时校验 `bundle.icon` 中每个 PNG 必须是 RGBA；本版同一批满幅图标全部改为 RGBA（alpha 全 255，视觉与满幅效果不变，只是补上了全不透明 alpha 通道），icns/ico 同步重制

### v0.40.1（2026-11-12）
- **应用图标改为满幅**：蓝色玻璃方块铺满整个 1024 画布、不含任何透明留白（圆角由系统裁切）。修复 Launchpad/Dock 里图标外圈出现白色圆角底板的问题——v0.40.0 的图标方块只占画布约 92%、外圈透明，macOS（尤其 Tahoe 26 之后）会把透明区渲染成白底；满幅后白底不再出现
- 纯资源与版本号变更，无功能改动；图标全部重制（icns/ico/各尺寸 PNG 均自满幅母版重新生成）；带留白的旧玻璃版备份在图标交付包 `旧图标备份/玻璃版-带留白(有白边)/`
- 更新后若仍显示白边，是 macOS 图标缓存，需用管理员权限清一次：`sudo rm -rf /Library/Caches/com.apple.iconservices.store; sudo killall iconservicesagent 2>/dev/null; killall Dock`，或直接重启 Mac

### v0.40.0（2026-11-12）
- **全新应用图标「Σ·AI」**：玻璃水泡版——苹果蓝渐变圆角方块上，磨砂玻璃层叠题卡（前卡希腊字母 Σ，呼应数学求和与题库），左上一颗白色大四角星芒、右上一颗青色大四角星芒，左下一组三节点神经网络连线（象征 AI 导入/批量生成答案）；随源码包直接内置 `src-tauri/icons/`，`npm run tauri build` 打出的 dmg 即为新图标（旧「Qv」字母图标退役，历史各版图标备份在图标交付包的 `旧图标备份/`）
- 纯资源与版本号变更，无功能改动；若 Dock/启动台仍显示旧图标，是 macOS 图标缓存：`rm -rf /Library/Caches/com.apple.iconservices.store 2>/dev/null; killall Dock`

### v0.39.2（2026-11-11）
- **界面选中对题库助手可见**：在题库管理里无论用什么方式勾选题目（逐题勾选、全选等），发送消息时勾选快照（题目 id 列表）会一并传给助手——助手消息开头自动附上【界面选中】上下文块：每题的完整 id + 章节/题型/难度/片段预览（前 100 题）+ 完整 id 列表（上限 1000），系统提示同步说明"选中的题/这些题"即指该列表，助手可直接对这些 id 调用写工具（改元数据、移动、删除等），无需再搜索圈定；权限门不变（超阈值/删除仍弹确认）
- 助手抽屉输入区上方新增提示条「✨ 已选中 N 题，发送时助手可见」，点击可展开查看勾选的 id 列表
- 发送时不勾选 = 行为与以前完全一致（不拼上下文块）；已被删除的 id 自动跳过并在块内注明
- 新增 Rust 命令参数 `selected`（`assistant_send_cmd`）与 core 纯函数 `build_selection_context`（去重保序、缺失标注、预览/上限截断均有单测，共 3 个新回归测试）；索引层新增 `summaries_by_ids` 批量取摘要

### v0.39.1（2026-11-11）
- 设置 / 切换题库 按钮从顶栏移到左侧导航栏**底部**，上下排列，样式与「题库管理」等模块项一致（图标 + 文字，上方一条分隔线）；顶栏只保留应用名称与题库路径
- 文字显隐跟随设置中的「紧凑导航栏」开关：开启后两个按钮与模块项一样只显示图标，悬停提示补充功能说明

### v0.39.0（2026-11-10）
- 题库管理全文搜索支持**按题号检索**：题号是 32 位十六进制（UUIDv7，0-9 与小写 a-f），在搜索框粘贴完整题号或前 8 位（及以上任意前缀，≥4 位即触发，不区分大小写）即可命中题目；其他查询仍走正文 FTS 索引，行为不变
- 搜索框占位提示更新为「全文检索（中文/公式/LaTeX/题号）」
- 回归测试 `search_by_id_prefix` 锁定该行为

### v0.38.9（2026-11-10）
- 题目详情：难度徽标改为星级显示（实心 ★ + 浅色补齐，悬停仍显示 N/5）
- 智能组卷工作台：试卷列表每题新增「相似题」按钮（✨ 图标，位于换一题与编辑之间）——点击弹出挑选框，列出与本题最相似的最多 8 道题（自动排除本题与已在卷题目），每题显示可点击复制的编号、题型、难度星级与题干预览，勾选后可一键「加入选中」，插入到本题之后
- 所有题目编号展示统一为可点击复制：点击编号（显示 id 前 8 位）即将完整 id 复制到系统剪贴板，原地变为「已复制」约 1.2 秒；覆盖题目详情头部与相似题块、题库列表卡片右下角、组卷工作台候选池与试卷列表、试卷管理题目行、待入库相似题列表（新增 Qid 组件，含剪贴板插件 → navigator.clipboard → execCommand 三级回退）

### v0.38.8（2026-11-09）
- 待入库「与题库相似的题」列表每行新增：唯一编号（id 前 8 位等宽字体，悬停看完整 id，便于回溯定位源文件）与难度星级（琥珀色 ★，悬停显示 N/5）

### v0.38.7（2026-11-09）
- 题目来源新增固定大类「考研真题」（详细说明引导：考试信息，如 2025 数学一 / 某校考研真题）
- 来源支持**题库级自定义大类**：导入页分类行末尾「＋ 新增大类」，输入名称确认后即存入题库 `.qb/vault.json`（跟随题库走、换机同步题库后直接用，与固定大类同样要求填详细说明）；新增即选中，蓝色边框与固定大类区分
- 自定义大类在导入页以蓝框胶囊出现；批量修改对话框的来源候选同步包含固定大类 + 题库自定义大类 + 「其它」自填记忆
- 新增 Rust 命令 `vault_source_categories` / `vault_source_category_add`（Mac 端需重新 cargo 构建）
- 修复模版卡片缩略图「一直生成中」：样张在但缩略图缺失时（上次生成失败/被打断），打开/刷新模版列表自动重试生成；`template-ready` 事件新增 `preview` 字段，样张编译成功但缩略图失败（通常是缺 pdftoppm/poppler）时设置页给出明确提示，卡片占位文案也补上排查方向

### v0.38.6（2026-11-09）
- 试卷管理分值框下方的「= N 分」行仅在信息不重复时出现：输入纯数字时隐藏（框内数字 + 「分」后缀已自足）；填算式（如 6+4）仍显示算出的总分，非法输入仍显示红色「无法解析」

### v0.38.5（2026-11-09）
- 试卷管理每题分值输入框内常驻「分」字后缀（视觉提示，不参与输入值，解析不受影响）：有分值时随框内文字呈琥珀色，留空时变淡提示可填；下方的「= N 分」合计行保持不变

### v0.38.4（2026-11-09）
- 修复 v0.38.3 引入的 Rust 编译错误（E0382）：`compile_tex_cmd` 里 `path` 被移进线程闭包后又在返回值使用——克隆一份给闭包，修复后 `tauri dev` / `tauri build` 正常

### v0.38.3（2026-11-09）
- 导出页 LaTeX 区新增「编译」按钮（锤子图标）：先把编辑器里的源码写回 .tex 文件（清除未保存标记），再后台用 tectonic 重新生成 PDF；编译中图标旋转，结束后通过 `tex-compile-done` 事件刷新预览与结果消息，改完代码点一下即可看新 PDF
- 导出页双窗口等高、顶部对齐：LaTeX 源码窗与 PDF 预览窗的内容区高度取 `min(页图自然高度, 72vh − 两侧头行较高者)`，两侧头行（「LaTeX 源码」/「PDF 预览」标题与各自按钮行）测高后用占位补齐到同一基线，顶部与底部严格对齐；窗口缩放、页图加载完成、缩放比例变化时自动重测

### v0.38.2（2026-11-09）
- 组卷工作台「随机抽 N 道」按钮图标化：去掉按钮内文字只留刷新图标（抽题中图标旋转表示进行中），按钮从约 110px 收窄到 30px；完整说明并入 title 提示（悬停可见）

### v0.38.1（2026-11-09）
- 选区限制：LaTeX 代码区、大模型对话区内用鼠标或键盘选词/选代码时，蓝色高亮不再溢出到其它界面元素
  - 对话抽屉：抽屉默认不可选，仅消息正文可选；从消息拖出抽屉时选区端点自动钳回抽屉内（`selectionchange` 钳制，头部/按钮/审批卡片不入选）
  - 代码编辑区：编辑区外壳与高亮层 `user-select: none`，从 textarea 拖出产生的"游离文档选区"被自动清除（抬手后短窗口清扫，且会快照并恢复 textarea 自身的选区，框内选码、复制不受影响）

### v0.38.0（2026-11-09）
- 导出页 LaTeX 源码框与右侧 PDF 预览框初始高度对齐（两者都封顶 72vh，随缩放/页图加载/窗口尺寸自动重测；小屏堆叠时恢复默认行高）
- 导出页源码切换为纯 LaTeX 词法高亮：`%` 注释灰斜体、`\command` 蓝粗、`\begin/\end` 紫粗、`{}` 琥珀、`[]` 淡琥珀、`$...$`/`$$...$$` 公式蓝色定界符 + 绿色公式体（题面编辑器维持原 Markdown 高亮不变）
- 修复导出页源码框键盘输入静默丢失（TexEditor 手写输入未接 onValueChange）
- 修复试卷管理展开试卷后的渲染死循环（`exam.overrides ?? {}` 每次渲染都是新对象、作 effect 依赖导致无限 setDocs；改为键值依赖）——此前展开任意试卷会持续占用 CPU、每题 KaTeX 反复重渲染

### v0.37.9 — 全部按钮图标统一为 lucide 风格
- `src/components/icons.tsx` 整体重写：45 个图标全部换成 lucide 官方路径（lucide-static v1.70.0，ISC 许可，与 TinyTalk 文件树同款风格），组件名不变、drop-in 替换
- 覆盖范围：导航栏、题库侧栏（排序/展开折叠/新建目录）、题目列表排序按钮（名称/时间/日期/难度/来源）、工具栏（保存/另存/复制/剪切/粘贴/全选/查找/替换/下载）、试卷题目列表（换/改/删/上移/下移）、编辑题目弹窗（含预览眼睛、矫正公式魔法棒）、导入控制（暂停/中断/可切走）、顶部（设置/切换题库/版本历史/题库助手）

### v0.37.8 — 文件夹图标换成 TinyTalk 同款的 lucide 描边版
- 用户指定采用 TinyTalk 文件树同款：lucide-react 的 folder / folder-open（ISC 许可，路径取自 lucide-static v1.70）
- 描边风格（stroke=currentColor），延续 v0.37.7 的主题 accent 配色，展开/闭合、浅色/深色、选中态全部自动适配

### v0.37.7 — 文件夹图标改回 Rounded 描边版 + 颜色跟随主题
- 按用户要求，目录树文件夹图标改回 v0.37.5 的 Material Symbols Rounded 描边版（v0.37.6 的 Filled 实心版弃用）
- **颜色主题化**：文件夹颜色从固定的 sky 蓝改为 accent 蓝（`text-blue-500` 60%/50% 透明度），随主题预设自动换色——纸韵/陶土主题变陶土色、晴蓝主题变晴蓝、暗色主题变暗色蓝，选中态仍为亮蓝

### v0.37.6 — 目录树文件夹图标换成 Material Icons 实心填充版
- 按用户要求从 Material Symbols Rounded 描边版改为 Material Icons **Filled** 实心版 folder / folder_open（fonts.google.com 图标集选定，Apache-2.0 许可）
- 仍为 currentColor 绘制，跟随主题与选中态变色

### v0.37.5 — 目录树文件夹图标换成 Material Symbols Rounded
- 题库侧栏与组卷工作台范围树的文件夹图标换成 Google Material Symbols Rounded 的 folder / folder_open（用户从 fonts.google.com 图标集中选定，Apache-2.0 许可）
- 图标用 currentColor 绘制，跟随主题与选中态自动变色，展开/闭合两种形态

### v0.37.4 — 编辑题目弹窗按钮图标化
- 正文工具栏的 复制 / 剪切 / 粘贴 / 全选 中文按钮改为图标按钮（悬停仍有中文提示）
- 「预览渲染 / 返回编辑」改为眼睛 / 铅笔图标（预览中高亮蓝色）；「矫正公式」改为魔法棒图标
- 新增图标组件 `IconWand`（`IconEye` 复用已有组件）

### v0.37.3 — 试卷题目列表右侧单字按钮图标化
- 试卷管理 → 题目列表每行右侧的 换 / 改 / 删 / 上移 / 下移 单字中文按钮全部改为图标按钮（旋转箭头/铅笔/红色垃圾桶/上下箭头），悬停仍显示中文提示
- 试卷列表每行右侧的「删」同步改为垃圾桶图标（悬停提示：删除这份试卷，题目仍保留在题库里）
- 新增图标组件 `IconChevronUp` / `IconChevronDown`

### v0.37.2 — 导出页图标按钮化 + 下载/打开文件夹按钮（替代底部文件列表）
- 导出结果区的中文文字按钮全部改为图标按钮（保存/另存为/拷贝/剪切/粘贴/全选/查找/替换），悬停显示中文提示，界面更简洁
- 去掉底部「生成产物」文件列表区（打开/定位/刷新文件列表）；改为一目了然的操作按钮
- LaTeX 源码窗右上角新增**下载按钮**：弹保存对话框，把 .tex 拷贝到另选位置
- PDF 预览窗右上角新增**下载按钮**（同上，拷贝 .pdf）和**打开所在文件夹按钮**（在 Finder/文件管理器中定位 PDF），即使页图渲染失败也可用
- 新增后端命令 `copy_file_cmd`（扩展名白名单 pdf/tex，防误拷任意文件）

### v0.37.1 — 模版卡片只显示名称；修复重复导出后 LaTeX 源码窗消失
- **设置 → 模版 卡片简化**：按用户要求只展示样张截图 + 模版名称，去掉通配符体检徽章与附属文件徽章
- **修复「再次导出只显示 PDF、源码窗消失」**：同一张卷重复导出时 `.tex` 路径字符串不变，React 状态不更新，加载源码的 effect 不会重跑，源码窗只剩第一次导出可见。现在每次导出自增 `texLoadKey`，强制 effect 重新从磁盘读入源码；已验证连续导出两次，两次都是源码窗 + PDF 并排

### v0.37.0 — 模版文件夹化 + 设置页模版卡片网格 + 导出页 LaTeX/PDF 并排与 PDF 缩放
- **模版文件夹存储**：每套模版在 vault 的 `templates/` 下单独一个文件夹 `templates/<名>/`——`main.tex`（模板正文）、附属文件按原名放同文件夹（`.cls`/`.sty`/`.bst`）、`sample.pdf`（样张）、`preview.png`（卡片缩略图）。打开模版列表/导出时自动把旧版平铺存储（`<名>.tex` / `<名>.pdf` / `<名>.png` / `<名>.__aux__.<原名>`）幂等迁入文件夹，不覆盖同名
- **设置 → 模版 改为卡片网格**：卡片上方是样张首页截图（未生成时占位提示），下方是模版名称（如「测试模版 / 期末考试模版 / 习题集模版」），一眼看出每套模版长什么样；卡内附附属文件徽章、通配符体检徽章（含疑似写错的红色提示）；删除按钮悬停出现（需确认），连同整个文件夹一起删
- **导出页左右并排**：LaTeX 源码编辑器与 PDF 预览在两者都就绪时左右并排（窄屏自动上下堆叠），PDF 预览独立滚动
- **PDF 可缩放**：预览工具栏 − / ＋ / 百分比按钮（25%–400%，步进 ×1.25），双击页图复位 100%；放大后页宽超出时在预览栏内横向滚动

### v0.36.7 — 模版选择不再静默回退内置模版（找不到点名的模版文件时明确报错）
- **症状**：导出页选了用户模版，生成的 .tex 却是内置 ctexart 默认卷——Rust 侧 `templates/<名>.tex` 读不到时静默回退内置，用户无从察觉。典型场景：`qv.exportTemplate` 的记忆跨 vault，切到没有该模版的 vault 后旧名字指向不存在的文件
- **修复**：后端点名的模版文件读不到时直接报错并提示去 设置 → 模版 重传；前端模版列表加载后校验记忆的选择是否在当前 vault 的列表里，不在就清掉、下拉归位「内置默认模版」

### v0.36.6 — 清扫残留 `__ANSWERS__` 锚点（修复带答案段的模板在不导出答案时编译必崩）
- **症状**：模板声明了 `% ==ANSWER==` 段、但本次导出未勾选「导出答案」时，生成的 .tex 里残留字面 `__ANSWERS__`（`_` 在文本模式非法），XeTeX 报 Missing $ inserted 崩掉
- **修复**：`build_document` 收尾时把 `__QUESTIONS__`/`__ANSWERS__` 等全部文档级锚点统一兜底清扫（有内容时早已替换完，清扫是无害空操作）；新增回归测试 `build_document_sweeps_leftover_doc_markers`（无答案导出 + 带答案导出两个方向）
- 附带交付了与段式引擎契约一致的完整 quiz 模版（`quiz-template.tex`）：`\section*` 标题用静态文字（`__QTYPE__` 等题目级通配符写在段外会被清扫成空串），经 tectonic 双模式编译验证

### v0.36.5 — 修复 LaTeX 源码编辑器行号栏把全文撑出编辑框（行画到框外）
- **症状**：导出页「LaTeX 源码」编辑器在文件行数多于显示行数时（几乎总是如此），第 17 行起的文字画在编辑框底边之外——看起来「代码出框」，且页面被撑出几屏高
- **根因**：v0.36.3 引入的行号栏作为 flex 子项撑满**全文**高度，把外层容器撑高；高亮 pre 是 `absolute inset-0`，跟着被撑大的容器走，超出固定 16 行的 textarea 底边继续往下画（textarea 本体早已裁剪，pre 没有）
- **修复**：行号槽改为 `absolute` 定位锚定到 textarea 高度（自身 `overflow-hidden` 裁掉全文高度，滚动同步逻辑不变），流内放一个等宽 spacer 占位，布局几何不变；无行号模式的其它复用处（题目编辑器等）不受影响
- 已验证：190+ 行文件在 1440/1100/900/760px 窗口宽度下，编辑框底边都在窗口内、无水平溢出、全文在编辑框内滚动

### v0.36.4 — `% ==QUESTION==` 段位置即题目锚点（修复段式模板导出必崩）
- **症状**：模板写了 `% ==QUESTION==` 段但没写 `__QUESTIONS__` 标记时，导出的 .tex 里 enumerate 是空的、全部 `\item` 被塞到 `\end{document}` 之前（enumerate 外），XeTeX 报 `\item` 环境错误编不过
- **修复**：段语义修正——`% ==QUESTION==` 段的内容是「每题模板」，题目自然应渲染到**段所在的位置**；parse_template 现在在段处隐式插入 `__QUESTIONS__` 锚点（已有显式 `__QUESTIONS__`/`__ANSWERS__` 的模板不重复插入），`% ==ANSWER==` 同理。模板作者只需把段写进 enumerate，不必再记位置标记
- 新增回归测试：锚点落在 `\begin{enumerate}` 与 `\end{enumerate}` 之间、显式标记不重复

### v0.36.3

### v0.36.3 — LaTeX 源码编辑器左侧行号栏
- 导出页「LaTeX 源码」编辑区左侧新增行号栏：与编辑区同字体/行高、滚动同步（含查找跳转后的滚动跟随），宽度随行数位数自适应
- `TexEditor` 新增可选 `lineNumbers` 属性（默认关闭，不影响题目编辑器等其它复用处）；亮色/暗色主题均已验证对齐

### v0.36.2

### v0.36.2 — 导出兜底清扫正文残留的题目级通配符（修复旧式模板导出必崩）
- **症状**：模板把 `__QTYPE__`/`__STEM__` 等直接写在正文（没有 `% ==QUESTION==` 段）时，导出报 `Missing $ inserted`——正文里的通配符没人替换，`_` 在文本模式非法，XeTeX 直接崩
- **修复**：`build_document` 末尾兜底——已知题目级通配符若仍残留在最终文档里（= 模板没把它们放进 `% ==QUESTION==` 段），一律替换为空串保证可编译；正常段式模板不受影响（段内通配符在逐题渲染阶段就已替换完）
- 注意：兜底是「能编过」，不是「按每题展开」——正文通配符要逐题生效，正确写法是把 `\item (__SCORE_LABEL__) __STEM__` 这类行挪进 `% ==QUESTION==` … `% ==END==` 段；新增回归测试 `build_document_sweeps_leftover_question_wildcards`

### v0.36.1

### v0.36.1 — 样张编译前自动填充通配符假数据（修复含 __TITLE__ 的模板永远编译失败）
- **症状**：用户模板里写 `{\Large\underline{\textbf{__TITLE__}}}` 这类用法，样张编译报 `Missing $ inserted`——通配符里的 `_` 是 LaTeX 数学模式专用字符，任何含通配符的模板上传后样张永远编不出
- **修复**：编译样张前把 17 个已知通配符全部替换成安全的假数据（如 __TITLE__→「样张试卷」、__STEM__→含行内数学的样题、__QUESTIONS__→三道样题 enumerate），样张展示的正好是「填满数据的卷面」；写错的通配符保持原样，编译报错恰好暴露它（与管理页红色标出的体检结果互相印证）
- 新增 `template_sample_fill` core 函数与单元测试（断言填充后无已知通配符残留、普通 LaTeX 不受影响）

### v0.36.0

### v0.36.0 — 模板支持自定义文档类：上传 .tex 时可附带 .cls/.sty/.bst
- **需求**：模板里写 `\documentclass{mycls}` 这类自定义类时，tectonic 编译需要 mycls.cls 与主文件在同一目录，此前无途径带入
- **上传**：设置 → 模版页的文件对话框现在支持**一次多选**——1 个 .tex + 任意个 .cls/.sty/.bst；附属文件存为 templates/ 下 `<模板名>.__aux__.<原名>`，归属该模板（同名覆盖、删除模板时一并清理、模板行上以紫色徽标展示）
- **编译**：样张改在临时目录编译（tex + 附属文件按原名放在一起）；导出试卷时附属文件自动展开进 `<卷名>/` 目录再调 tectonic——两条编译路径都能找到自定义文档类
- 白名单限制扩展名（cls/sty/bst）+ 仅取文件名存储，防路径穿越；新增 `template_aux_list` / `stage_template_aux` core 函数与单元测试（含跨模板不串扰断言）

### v0.35.4

### v0.35.4 — 助手循环判定智能化：按「重复同一操作」识别死循环，不再数轮数
- **症状**：助手分批清洗 137 道题、连续调用 10 次 run_python（每次参数不同、都是正当步骤），被「工具调用轮数超过上限（10）」误杀
- **修复**：轮数硬上限 10 → 30（仅作安全兜底）；真正的死循环改由**重复检测**拦截——同一个「工具名 + 参数」连续重复 ≥3 次才判定模型陷入循环并终止，报错会说明是哪个工具、提示可补充说明重发或清空对话；分批处理、参数各不相同的连续调用不再受限
- 新增 `track_repeat` 单元测试：同调用连击 3 次判循环、换参数/换工具归零、交替调用永不误报

### v0.35.3

### v0.35.3 — 热修：git 提交询问卡片无法答复（invalid value: integer -1, expected u64）
- **症状**：助手一轮写操作结束、弹出「是否记入 git 版本历史？」卡片后，点任何按钮都报错 `答气失败: invalid args id for command assistant_approve_cmd: invalid value: integer -1, expected u64`——git 记录流程整体卡死
- **根因**：git-ask 事件里 `approval_id` 是 `None`，前端兜底成 `-1` 回传给命令，而命令参数是 `u64`，反序列化直接失败。原实现想用 `u64::MAX` 当 git-ask 哨兵，但 JS 的 Number 无法精确表示 2^64−1，此路也不通
- **修复**：git-ask 改用哨兵 id `0`（审批 id 从 1 自增，0 空闲且 JS 安全）——事件、槽位、回传三处统一；审批匹配简化为纯 id 相等

### v0.35.2

### v0.35.2 — 热修：长会话裁剪不再切断工具调用组（修复 DeepSeek 400 循环报错）
- **症状**：助手对话轮数多了以后，每一轮都报 `400 Bad Request: Messages with role 'tool' must be a response to a preceding message with 'tool_calls'`，会话彻底不可用，只能清空重来
- **根因**：`trim_context` 把上下文裁到最近 40 条时按原始条数下刀，裁剪点可能正好落在「assistant 发起工具调用 → 工具返回结果」的消息组**中间**——窗口以孤儿 tool 消息开头（其应答的 assistant 已被裁掉），DeepSeek 校验直接拒绝；对称地，尾部剩 assistant(tool_calls) 而 tool 回复被裁掉也同样 400
- **修复**：裁剪后做组对齐——丢弃保留窗口开头的连续孤儿 tool 消息、丢弃尾部 tool 回复已被裁掉的 assistant(tool_calls) 消息，保证结构合法
- 新增回归测试 `trim_context_never_splits_tool_call_groups`：构造超长会话断言裁剪结果无孤儿 tool、无悬空 tool_calls

### v0.35.1 — 热修：Python 开关切换即保存 + 修设置保存清空自定义来源
- **run_python 权限开关改为即时保存**：此前设置弹窗里所有改动都必须点右下角「保存」才落盘，勾了复选框直接关弹窗等于没开——「已开权限但助手提示未开启」的头号原因；现在该开关切换即保存生效（带「✓ 已保存」反馈），无需再点「保存」
- **修复保存设置会清空自定义来源的存量 bug**：`save_settings` 的 payload 缺 `custom_sources` 字段，Rust 侧 serde 默认值 `[]` 整体覆盖（自 v0.32.0 起存在）；现在保存时带回
- 系统提示补充：已开启 run_python 时应直接调用工具执行而不是只贴脚本文本；权限未开启时如实告知用户，不假装已执行

### v0.35.0 — 助手 Python 脚本执行（run_python，默认关闭）
- **新写工具 `run_python`**：LLM 生成 Python 脚本并用 python3 执行——工作目录 = 题库根目录，注入 `VAULT_ROOT` 环境变量，`PYTHONUNBUFFERED` 输出；最长 60 秒超时强制终止；stdout/stderr/exit_code 截断后作为工具结果回给模型，供它继续后续操作
- **权限从严**：设置页「助手」标签新增开关（**默认关闭**）；开启后 ask 模式下**执行前永远弹审批卡片并展示脚本全文**（等宽滚动区，最多 4000 字符），YOLO 模式下自动执行；readonly 模式不可用；未开启时模型调用直接返回「未在设置中开启」
- **与其它写工具同一套机制**：执行后 `vault.scan()` 重建索引 + `assistant-vault-changed` 刷新视图 + 计入 WriteLog 走 git 询问/自动提交；临时脚本文件名每次唯一（同进程并行调用不互相覆盖）
- 适用场景：专用写工具覆盖不了的批量处理（正则清洗正文、按自定义规则批量重命名、图片整理、统计报表）

### v0.34.0 — 题库助手开放写权限：读写工具 + 权限门 + 版本记录
- **写工具**（core/agent.rs，纯 core 函数）：`update_question_meta`（批量改章节/题型/难度/来源/关键词/知识点/分值）、`update_question_body`（整体替换正文）、`rename_question`（题目目录/id 重命名）、`move_questions`（跨章节移动）、`delete_questions`（整目录删除）、`move_question_image`（图片移到题库内固定文件夹并改写正文引用）；写后统一 `vault.scan()` 重建索引
- **权限门**（三档，设置页「助手」标签可配）：
  - 只读：不开放写工具，助手退回浏览/统计；
  - 超量确认（默认）：影响题数 ≤ 阈值（默认 5，可调 1–100）直接执行，超过则抽屉里弹**审批卡片**（工具名 + 影响题数 + 示例 id），用户允许后才执行；
  - 全自动（YOLO）：写操作全部直接执行。**删除类操作在 ask 模式下无论数量多少都要确认**；
  - 审批/停止互通：等待审批时点「停止」视为拒绝；后台 agent 线程经 mpsc 阻塞等待前端 `assistant_approve_cmd` 答复
- **版本记录**：一轮对话里的写操作累计成摘要（如「移动 12 题到『第三章』；删除 2 题」），结束后按设置**弹窗询问**（默认）或**自动** git 提交（信息带「助手：」前缀，与确认入库同一机制发 git-commit 事件）；所有写操作可通过版本历史回溯恢复
- **界面**：助手头部徽标随权限模式变化（读写·超量确认 / 读写·全自动 / 只读）；写操作完成后发 `assistant-vault-changed`，题库列表/详情/组卷自动刷新；agent 循环上限 6 → 10 轮（写流程常为 搜索→读题→改写 多轮串联）；系统提示更新为写权限说明
- 架构说明：审批/git 询问均为 core 层 `AgentHooks` 注入的阻塞闭包（core 可测、与 Tauri 解耦）；Python sidecar 脚本执行预留为后续版本

### v0.33.5 — 题库助手抽屉最小栏宽 320 → 224（减 30%）
- 左缘分隔条拖拽的宽度下限、启动时读取 `qv.assistantWidth` 的合法范围同步收紧（224–760）
- 抽屉极窄（≤300px）时头部自动藏起「只读模式」提示，避免与「清空对话 / 关闭」按钮挤压溢出

### v0.33.4 — 开关列改绝对定位，抽屉真正占满按钮下方（修复 v0.33.3 未生效）
- **v0.33.3 的抽屉加宽实际没有伸到开关列下方**：开关列是流式 flex 行的最后一列，兄弟元素永不重叠——抽屉加宽只是把中间内容栏挤窄，按钮列下方那条留白原地不动。本版把开关列改为**绝对定位**浮在布局之上（内容行加 `relative`），抽屉作为最后一列才真正钻到按钮列正下方：打开时抽屉右缘直达窗口右缘（距 3px，与按钮右缘齐平），按钮以下整条竖带都是抽屉内容
- 抽屉收起时内容栏恢复用满全宽（右缘条带不再被空置，即 v0.33.0 的原始意图）；v0.33.3 的「开合动画纯宽度滑动」保持不变

### v0.33.3 — 抽屉直达窗口右缘（按钮列下方归抽屉）+ 开合动画高度恒定（有缺陷，见 v0.33.4）
- **打开抽屉后右边不再留白**：抽屉宽度 = 内容宽 + 开关列宽，滑到开关列正下方——按钮下方原来那条空置竖带整个归题库助手栏目（输入框、对话区一直延伸到窗口右缘），按钮保持钉在右缘不动，抽屉右缘与按钮右缘、内容卡片右边线齐平（距窗口右边线 3px）
- **开合动画纯宽度滑动**：此前抽屉收起时高度 100%、打开时高度 calc(100% - 上缘 - 3px)，开抽屉会伴随一段「高度缩小」的动画；现改为上缘/高度在开、关状态保持同一值（宽度 0 时本来看不见），拉出抽屉只有横向展开

### v0.33.2 — 题库助手按钮钉在窗口右缘不动 + 待入库列表滚动流畅化
- **题库助手开关改为窗口级固定列**：按钮从模块页顶行挪到内容行最右一列（独立 3px 内边距的竖列），抽屉开/关都从该列**左侧**滑出——按钮永远钉在窗口右边线，不再随抽屉状态漂移（此前 v0.33.x 的按钮嵌在页顶行里，抽屉打开会把行内 flex 重新分配，按钮跟着左移）
- **待入库列表滚动卡顿修复**：每行列表项都跑一遍 ReactMarkdown + remark-math + KaTeX 全量渲染，行数一多滚动掉帧。改为**增量渲染**——先渲染前 80 行，列表底部哨兵进入视口前 400px 时再追加 80 行（IntersectionObserver）；「导入 → 待入库」标签切换也不再全量挂载全部行，首帧立即可见

### v0.33.1 — 题库助手按钮贴至窗口右边线
- 页顶行的题库助手开关用负右边距抵消行内边距，右缘距窗口右边线 3px（与内容卡片右边线齐平），原先悬在 12px 行内边距内侧

### v0.33.0 — 待入库并入导入题目 + 题库助手开关移至页顶行
- **导航结构调整**：左侧导航只保留 题库管理 / 导入题目 / 智能组卷 三个模块；原「待入库」并入导入题目作为第二标签页（导入 | 待入库），标签栏样式参考智能组卷板块，**待入库题数角标显示在标签右上角**（原导航栏角标挪过来）；旧版 localStorage 里记忆的 `inbox` 模块自动归位到导入页
- **题库助手开关挪位**：从窗口右缘竖条手柄改为各模块页顶行最右端的按钮（导入/智能组卷在标签行右端，题库管理在工具条右端），与「组卷工作台」标签平行；抽屉仍从右缘向左滑出，但**右缘竖条带整个还给内容栏**（内容列全宽利用），抽屉右缘留 3px 与内容卡片右边线对齐
- 两个导入标签页常驻 DOM、hidden 切换——切标签再切回，导入表单与待入库勾选状态都保留

### v0.32.8 — 题库管理工具条底色透明 + 助手抽屉上缘对齐卡片 + 发送按钮纸飞机图标
- 题库管理工具条（新建题目 / 重新扫描 / 相似题索引 / 重算索引 / 版本历史）的底从硬编码白色改为透明，露出主题底色（纸色主题下不再是一条白条；暗色同样生效）
- 助手抽屉上缘与左侧圆角卡片顶精确齐平：改为运行时测量当前模块第一个圆角卡片到内容行顶的距离（v0.32.7 的固定 10px 只对组卷页近似成立，字体度量在不同平台有 1–2px 偏差）；题库管理 / 智能组卷 / 待入库均自动对齐
- 助手发送按钮：文字「发送」改为纸飞机图标，按钮收窄（输入框随之加宽）；回复中显示旋转图标

### v0.32.7 — 抽屉上缘对齐 + 回答泡泡加宽
- 智能组卷页打开助手抽屉时，抽屉边框上缘下移 10px，与「组卷工作台 / 试卷管理 / 导出」标签栏上缘齐平（其他模块保持顶格不变）
- 助手回答泡泡最大宽度 78% → 94%（加宽约 20%，向左贴边、向右更宽）；用户自己的气泡不变

### v0.32.6 — 助手手柄居中放大 + 区域圆角边界 + 宽度/输入框高度可拖调

- 右缘手柄：图标 + 竖排「题库助手」整体纵向居中，尺寸与左栏「题库管理」一致（图标 18px / 文字 14px），手柄改为圆角矩形胶囊（含边界线）
- 题库助手区域（抽屉）使用圆角矩形边界；**宽度可拖拽调整**——左缘分隔条即区域左边线，左拖变宽、右拖变窄（320–760px，记忆在 `qv.assistantWidth`）
- 助手输入框高度可拖调：输入区上缘的把手向上拖放大（56–280px）

### v0.32.5 — 抽屉空间分担 + 右缘手柄放大
- 题库管理三栏（章节目录 / 题目列表 / 编辑区）不再固定不可压缩：打开智能助手抽屉时，三栏按各自宽度**等比例分担**空间（目录最小 150px、列表最小 200px），编辑区不再被整段挤没/覆盖
- 右缘手柄在抽屉隐藏时加大：宽度 16→24px，图标 12→16px，文字 10→12px；抽屉打开时保持纤细不占空间

### v0.32.4 — 题库助手开关移至窗口右缘手柄

### v0.32.4 — 题库助手开关移至窗口右缘手柄
- 左栏底部不再放置助手入口；窗口最右缘新增竖条手柄（图标 + 竖排「题库助手」），点击拉出/收起右侧抽屉，其他栏目整体左移、不遮挡（行为不变）
- 抽屉内布局不变：回复在上、输入框在下；标题栏 ✕ 与手柄均可收起
- 仅改前端（App.tsx / NavRail.tsx），助手逻辑与配置不变

### v0.32.3 — 助手流式请求自动重试 + 空响应防护

### v0.32.3 — 助手流式请求自动重试 + 空响应防护
- 助手对话的流式请求对 429/5xx（含 DeepSeek 高峰期常见的 503）自动重试，最多 3 次、退避 2s/4s，仍失败时给出可操作建议；非瞬时错误（如 401/422）不重试、原样报错
- 模型返回空流（正文与工具调用均为空）时给出明确报错，不再静默显示空白回复
- 仅改 core/src/llm.rs 的 chat_stream；其余功能不变

### v0.32.2 — 题库助手改为右侧抽屉（不再占用模块页）

### v0.32.2 — 题库助手改为右侧抽屉（不再占用模块页）
- **交互重做**：「题库助手」从左栏模块页改为**右侧抽屉**——左栏底部保留助手图标（蓝色高亮表示打开），点击后抽屉从右侧滑出（宽度动画，其余栏目整体左移），收起（✕ 或再点图标）后布局完全恢复；开关状态记忆在 localStorage
- 抽屉常驻 DOM：收起不丢对话；抽屉内可随时「清空对话」「停止」
- 模块页移除：localStorage 里残留的 assistant 模块值自动回落到题库管理
- 验证：tsc、vite build、mock 截图（亮/暗主题：抽屉展开推挤布局 + 收起恢复）

### v0.32.1 — 修复助手第二轮对话 DeepSeek 报 422（tool 消息缺 tool_call_id）
- **根因**：agent 循环回传 tool 角色消息时漏了 OpenAI 协议必需的 `tool_call_id` 字段，首轮正常、第二轮带工具历史时 DeepSeek 严格校验直接 422（`missing field tool_call_id`）
- 修复：`Message` 增加 `tool_call_id` 字段（普通消息不序列化该字段），agent 循环的 tool 消息带上了对应的调用 id；新增回归测试锁定协议形状（assistant.tool_calls ↔ tool.tool_call_id 配对、普通消息不泄漏空字段）
- 验证：101 项 cargo 测试全过（含新回归测试）、workspace cargo check

### v0.32.0 — 题库智能助手（一期：只读 agent）
- **左栏新增「题库助手」模块**：对话式智能助手（右侧大对话框），常驻 DOM 切换不丢对话。可提问"帮我统计每个章节各有多少题"、"找出所有带 W9 编号的题"、"有图片的题有多少"等，助手自动调用题库工具（流式输出 + 工具调用徽标 + Markdown/KaTeX 渲染）
- **Agent 循环（core/agent.rs）**：OpenAI 兼容 tools 协议；一期 5 个只读工具（题库概览 / 列章节 / 全文搜索 / 读题 / 列题目图片），v0.34.0 起追加 6 个写工具并加权限门（见 v0.34.0 条目），最多 10 轮自动执行，上下文裁剪到最近 40 条，工具结果超长截断防烧 token
- **真流式**：`llm.rs` 新增 `chat_stream`（阻塞式 SSE 解析，支持 tools 分片累积）；增量经 `assistant-event` 事件推送，工具轮次的模型叙述也会实时显示
- **助手模型独立配置（设置 → 助手）**：base_url / API key / 模型名可单独指定（批量改写等复杂任务可配更强模型），留空则沿用「大模型」标签页配置；带「测试连接」
- **安全边界**：v0.34.0 起写工具经权限门（只读 / 超量确认 / YOLO 三档，删除永远要确认），批量写后按设置记入 git 版本历史可回溯；会话存于内存（关闭应用即清空），「清空对话」一键重置；「停止」在工具轮之间与审批等待时生效
- 设计决策：助手走**进程内工具调用**而非 MCP（工具逻辑强耦合 vault 锁/索引/git，拆进程只增一致性风险）；工具实现为纯 core 函数、可序列化，将来题库可作为 MCP server 开放给外部 agent（已搁置）
- 后续路线：v0.34.0 已把原计划二期（批量改写）/ 三期（文件操作）合并为「工具直调 + 权限门」交付；v0.35.0 交付 Python 脚本执行（run_python，默认关闭、ask 下执行前必审脚本）
- 验证：101 项 cargo 测试全过（含 agent 工具 schema/截断/上下文裁剪）、workspace cargo check、tsc、vite build、mock 截图（亮/暗主题：对话气泡 + 工具徽标 + 流式回复）

### v0.31.3 — 导出页 LaTeX 源码可编辑：查找替换 + 编辑菜单（保存/另存为/拷贝/剪切/粘贴/全选）
- **源码编辑器可编辑**：导出页内嵌的 LaTeX 源码从只读改为可编辑微调（语法高亮保留），缓冲与磁盘不一致时显示「● 未保存」
- **查找 / 替换**：⌘/Ctrl+F 查找、⌘/Ctrl+H 替换；全部命中琥珀色高亮、当前命中加深；Enter/Shift+Enter 上下跳转、区分大小写开关、逐个替换与全部替换；有选区打开时自动带入选区文字
- **编辑菜单**：工具栏 保存（⌘/Ctrl+S 写回磁盘）/ 另存为（⌘/Ctrl+Shift+S，系统对话框选新路径）/ 拷贝（无选区拷全文）/ 剪切 / 粘贴 / 全选 / 查找 / 替换；拷贝粘贴走系统剪贴板（clipboard-manager 插件，WKWebView 里原生 ⌘C/V/X/A 同样可用）；操作结果有小字回显（已保存/已拷贝…）
- 后端新增 `write_tex_source`（扩展名校验 + 父目录自动创建）与 `export_tex_save` 命令；重新导出仍会覆盖本文件（以题库内容为准）
- 验证：98 项 cargo 测试全过、tsc、vite build、workspace cargo check、mock 截图（亮/暗主题：编辑工具栏 + 查找替换栏 + 命中高亮）

### v0.31.2 — 修复独行公式空行炸整卷 PDF / 模版样张缩略图 / 导出页内嵌源码与 PDF 预览
- **修复「独行公式（`$$…$$`）内部空行导致整卷 PDF 编译失败」**：旧版转换器把公式块内的空行原样写进 `\[…\]`，XeTeX 报 `! Missing $ inserted` 一张 PDF 都出不来（如「数学分析测试三」第 3 题的 `\[…\]` 中混入空行）。现在 `md_to_tex` 会丢弃独行公式内部的空行、未闭合的 `$$` 在文件尾自动补 `\]`，这类问题不再发生；附两条回归测试
- **模版列表显示样张缩略图**：上传模板成功编译出样张 PDF 后，自动用 pdftoppm 生成首页缩略图（60dpi，存 `templates/<名称>.png`），模版管理列表与导出页模版下拉旁直接可见效果
- **导出页内嵌预览**：导出完成后直接在同一页查看——生成的 LaTeX 源码（只读、带语法高亮的 TexEditor）+ PDF 逐页渲染图（pdftoppm 110dpi，最多 30 页），不用跳去外部程序；产物列表（打开/定位）保留
- 验证：97 项 cargo 测试全过、tsc、vite build、mock 截图（导出页内嵌源码+PDF 页 / 模版页缩略图与通配符体检）

### v0.31.1 — 移除旧「智能组卷」入口 / LaTeX 模版两级通配符
- **移除旧「智能组卷」按钮与组卷弹窗**：试卷管理页头的「智能组卷」按钮、组卷弹窗（ExamPanel）、选题托盘（SelectionTray）全部下线——组卷统一走「组卷工作台」，试卷管理只管每卷的题目列表/继续加题/导出，勾选题目现在只服务于题库管理的批量修改。后端同步移除规则组卷采样器（`compose::compose` / `exam_compose` 命令），保留工作台的范围抽题（`draw_from_scope`）
- **LaTeX 模版通配符体系（两级）**：
  - **文档级**（一份卷替换一次）：`__TITLE__` 试卷名、`__DATE__` 导出日期、`__COUNT__` 题数、`__TOTAL_SCORE__` 卷面总分、`__QUESTIONS__` 全部题目位置、`__ANSWERS__` 全部答案位置
  - **题目级**（在 `% ==QUESTION==` / `% ==ANSWER==` 段内每题套用一次）：`__INDEX__` 题号、`__STEM__` 题干、`__ANSWER__` 本题答案、`__SCORE__` / `__SCORE_LABEL__` 分值、`__QTYPE__` / `__DIFFICULTY__` / `__CHAPTER__` / `__KNOWLEDGE__` / `__SOURCE__` 元信息、`__TAGLINE__` 旧版右侧小字标签整串
  - **每题包裹代码模板化**：模板里用 `% ==QUESTION==` … `% ==END==` 圈出每题的包裹代码（蓝框、题号样式、分值位置随心改）；`% ==ANSWER==` 段同样定义每题答案的包裹
  - **完全向后兼容**：旧模板（无段标记、无 `__QUESTIONS__`）照旧——题目按内置格式插到 `\end{document}` 之前，答案自动带「参考答案」标题；声明了 `__ANSWERS__` 或答案段则由模板全权控制。不认识的 `__XXX__` 原样保留进 PDF，写错一眼能看到
- **模版管理新增通配符体检**：每个模板下方展示识别到的文档级（蓝）/ 题目级（绿）通配符、题目段/答案段标记，疑似写错的通配符红色 `?__XXX__` 提示
- 验证：95 项 cargo 测试全过（含旧模板兼容回归）、workspace cargo check、tsc、vite build、mock 截图（试卷管理无组卷按钮 / 模版页通配符展示）

### v0.31.0 — Typora 主题化配色（重做外观设置）
- **外观设置重做**：原有 7 个预设配色（现代简约/明亮经典/纸墨柔和/暗夜经典/石墨深空/Monokai 午夜/高对比）全部弃用，改为 **Typora 风格主题库**：15 个主题（Phycat-neon、Claudette、Claude-Like、Inkwell Blue、Sylvan、Graphite Void、Paperglow、Ivory Flow、GruvBox、Solarized、Dropbox、Gothic、Whitney、night、newsprint）
- **两级选择**：先选「主题」，再选该主题下的「配色」；主题卡片显示色板三连点 + 简介 + 配色数量；配色芯片带亮/暗/自动标签
- **跟随系统**：同时提供亮、暗配色的主题（Claude-Like / Paperglow / GruvBox / Solarized）追加「跟随系统」伪配色，随 macOS 外观实时切换；单一配色主题无此项
- **实现**：主题→配色两级模型（ThemeInfo/SchemeInfo），`html[data-qv-preset="<主题>-<配色>"]` 应用；亮色配色重映射 stone/blue token 色阶，暗色配色重映射 `--d-*` 变量；旧 localStorage 的 light/dark/system 取值自动回落默认主题（Claudette）
- **默认主题**：Claudette（暖纸陶土），首次启动即该主题

### v0.30.8 — 图标光晕居中
- 图标背景的蓝调光晕改为从正中心发出（中心最亮，向四周均匀衰减到深蓝），与「Qv」字形中心呼应

### v0.30.7 — 全新应用图标
- 图标风格焕新：iOS 连续圆角方块 + 苹果蓝光晕渐变底（中心亮、边缘深，顶部柔光斑）+ 白色圆体「Qv」前景（柔和投影），尺寸 1024 基准，全套图标（32/128/256/512 PNG、ICO、ICNS）重新生成

### v0.30.6 — 继续加题跳工作台 / 首题后亮白线修复 / 导出独立成页
- **「继续加题」重做**：按钮移到每份卷的按钮排（与 保存列表 / 导出 / 删 并列），点击跳回**组卷工作台**，该卷题目列表（含本卷覆盖稿、原顺序）自动载入右栏试卷面板；顶部显示「正在编辑」徽标，保存按钮变为「保存修改」——更新原卷而不是新建，分值等原卷设置保留；可「退出编辑」。旧的组卷弹窗加题入口移除
- **修复每份试卷第一题后的亮白分割线（真·UI bug）**：根因是暗色映射里 divide 分隔线的换色选择器「有前驱兄弟」漏掉了第一个子元素——Tailwind v4 的 divide-y 给除末位外所有子元素画 border-bottom，第 1 题恰好拿到未换色的浅色底边，暗色下成亮白线；现在换色规则覆盖全部子元素
- **新增「导出」标签页**（与 组卷工作台 / 试卷管理 并列，位于其后）：试卷管理里的两个导出按钮合并为「导出…」，点击跳到导出页统一设置——**是否导出答案**（勾选）、**导出到哪里**（目录选择/清除，可记忆）、**用什么 LaTeX 模版**（内置默认或已上传模版）；导出完成后直接在这里**查看生成的 PDF 与 LaTeX 文件**（列表 + 「打开」系统默认应用查看 / 「定位」在 Finder 中选中），PDF 编译结果自动回显
- 试卷管理页不再显示任何模版相关入口（顶部「默认模版」与各卷「模版」下拉均移除，模版上传/管理仍在 设置 → 模版）

### v0.30.5 — 修复暗色主题下编辑题目正文看不到文字
- 根因：暗色下「表单控件深色实底」规则（`.dark textarea`）优先级压过了编辑器自带的 `bg-transparent`，把正文编辑器的透明叠层变成了不透明深色底，盖住了底下负责显色的语法高亮层（文字本身是透明的）——整个编辑区看似空白
- 修复：给 TexEditor 叠层输入框加标记类并豁免该规则，暗色下恢复透明底，公式翠绿 / 命令玫红 / 标题紫等语法高亮正常显示

### v0.30.4 — 暗色 hr 亮线修复 / 题号加粗 / 导出目录与模版跟着试卷走 / DMG 版本号同步
- **修复暗色下题目间的高亮白线**：题目正文里的 `---` 渲染成 `<hr>`，其默认边框色跟随文字色，暗色下变成亮白线（浅色下是低调灰色所以看不出）；现在显式定死为主题分隔色，与题目间隔线一致
- **「第 x 题」编号凸显**：试卷管理列表的题号由浅灰小字改为加粗深色（text-xs font-bold text-stone-800），深浅主题下都醒目
- **导出目录与模版跟着试卷走（UI 重构）**：每份卷的卷信息行直接显示本卷导出目录（未单独设置时标注「跟随全局」+实际路径），「更改…」「清除」与「模版」下拉在同一行操作；顶部保留「默认导出目录 / 默认模版」作为全局兜底；「模版管理」从试卷管理页迁入**设置对话框的「模版」标签页**（上传 / 样张状态 / 删除）；模版选择升级为**每卷独立**（存进试卷记录，可「跟随全局」），导出时本卷模版优先于全局默认
- **DMG 版本号同步**：tauri.conf.json 与 Cargo workspace 版本此前停在 0.28.2，导致 dmg 名一直是旧版本号；已改为与 APP_VERSION 同步（0.30.4），以后发版三处一起升（version.ts / tauri.conf.json / Cargo.toml）

### v0.30.3 — 题号位置微调 / 暗色主题正文编辑器文字不可见修复
- **题号移到来源后面**：试题池每题 badge 行的题号（id 前 8 位）从行首移到「来源」之后
- **修复暗色主题下编辑题目时正文看不见**：正文编辑器（TexEditor 语法高亮层）的公式翠绿 `emerald-800`、命令玫红 `rose-600`、定界符 `blue-500` 此前没有暗色映射，深色系压在深底上几乎不可见——这三色已补进暗色映射（公式翠绿 / 命令亮红 / 定界符亮蓝），光标颜色在暗色下同步调亮

### v0.30.2 — 试卷头部排版 / 数学模式中文标点编译失败修复 / 题号回溯与临时改题
- **试卷名与题量·分数同基线**：两者按文字基线对齐（不再一高一低）；字号对调——试卷名大（text-lg），「N 题 · 共 X 分」稍小（text-sm）；修复暗色主题下黑字看不清（`.dark .text-stone-900` 补入暗色映射，全站生效）
- **修复含全角标点的公式整卷编译失败**：`$$...$$` 里的 `；` `。` `，` 等全角标点此前原样进 .tex，XeTeX 数学字体没有这些字形，直接 "There is no 。 (U+3002) in font" + "Missing $ inserted" 整卷失败。现在导出时数学段自动净化：全角标点 → 半角/等义 LaTeX 命令（＝→=，×→\times，≤→\le …），残留中文包进 `\text{}` 交给 xeCJK——**Markdown 能显示的式子，导出的 .tex 保证能编译**
- **修复 `$$` 定界符配对 bug**：闭合行此前输出 `$$\]`（多一个 `$$`，XeTeX 里等于又开一段数学环境）；单行 `$$...$$` 此前只开不闭。两者都改为正确的 `\[` … `\]`
- **题号常显，方便回溯**：组卷工作台候选池、试卷面板、试卷管理列表每题都显示题号（id 前 8 位，悬停看完整 id，mono 字族）
- **试卷管理每题新增「改」按钮**：临时改题，保存时二选一——「更新题库源文件」（所有引用同步）或「仅保存到本卷」（修改存进试卷记录，导出/显示以本卷稿为准，题库不动）；有本卷修改的题标注「本卷已改」，卷信息行汇总「本卷有 N 处修改未回写题库」

### v0.30.1 — 修复 Mac 编译错误（模版功能三处）
- **修复 `src-tauri` 三处编译错误**（v0.30.0 在 Mac 上 `cargo build` 报错）：
  1. `template_upload` 文件名过滤用了非法字符字面量 `'.'`（两个字符），改为按 `char` 过滤 `/`、`\`、`.` 与不可见字符
  2. `模板文件不存在` 等处把 `&str` / `String` 当 anyhow 错误返回，改为 `anyhow::anyhow!(...)` / `io::Error`
  3. `stem` 变量移入线程闭包后又被使用（use-after-move），克隆一份再传
- 功能与 v0.30.0 完全一致，仅修复编译问题；沙箱内已用 `cargo check` + 94 项 `cargo test` 验证通过

### v0.30.0 — 试卷管理：分值体系 / 输出目录结构 / LaTeX 模板 / PDF 编译反馈
- **每题分值设定（可精确到小题）**：试卷管理每题「第 x 题」下方新增分值输入框，支持小题细分写法（如 `6+4`），设定后分值与求和结果醒目显示（琥珀色）；题头改动即保存
- **自动总分**：每份卷的名称后以更大更黑的字体标注「N 题 · 共 X 分」；试卷名改黑体加粗放大 20%（text-base），**点击名称即可重命名**（回车/失焦保存，Esc 取消）
- **题目列表高度可拖**：每份卷题目列表底部有手柄，上下拖动调整高度（记忆 `qv.examListH`）
- **卷面分值进导出**：导出的 LaTeX 题头优先显示本卷设定分值（含细分），未设定时退回题目自带分值；保存试卷时自动用题目自带分值预填
- **LaTeX 模板系统**：试卷管理顶部「模版管理」可上传 .tex 样例文件（存到题库 `templates/`），后台自动用 tectonic 编译**样张 PDF**；导出时的「模版」下拉选用任一模板——约定：完整 LaTeX 文档，`__TITLE__` 替换为试卷名，生成的题目插入 `\end{document}` 之前；模板可删除
- **PDF 编译结果回显**：之前 tectonic 静默失败、PDF 迟迟不出现；现在编译完成（成功或失败）都会推送事件，界面显示 PDF 路径或失败原因；未安装 tectonic 时明确提示 `brew install tectonic`
- **每卷独立输出目录**：每份卷可设自己的导出根目录（存进试卷记录，随库持久）；目录结构统一为 `<输出目录>/<试卷名>/` 存放 .tex 与图片文件，**PDF 编译进 `<输出目录>/<试卷名>/output/`**
- **修复含图题目导出后 PDF 编译失败**：图片此前以裸文件名引用、实际在 `_files/` 子目录，tectonic 找不到图即整卷失败；现在引用带相对目录
- **数据格式**：exams 表的 spec 列从纯题目 id 数组升级为完整 JSON（旧数据读取自动兼容）

### v0.29.1 — 组卷工作台：右栏拖拽方向修复 / 试卷面板三行预览+点击展开 / 试卷保存可见性

### v0.29.1 — 组卷工作台：右栏拖拽方向修复 / 试卷面板三行预览+点击展开 / 试卷保存可见性
- **修复右栏拖拽方向反了**：试卷面板右缘锚定，拖其左侧分隔条时鼠标左移应变宽（v0.29.0 写反成左移变窄）
- **试卷面板与候选池行为一致**：每题正文固定三行预览（min-height 60px，不足三行留白对齐），点击题干展开完整正文 + 底部 frontmatter 区（来源细分 / 知识点），再点收起；同时只展开一道
- **试卷列表保存可见性**：试卷管理每份卷新增「保存列表」按钮（排序 / 更换 / 移出本就即时写盘，此按钮给用户显式确认，成功后提示已存至 `.qb/index.db`）；卡片信息行标注「列表已存至题库 .qb/index.db」——试卷列表存在题库目录下 `.qb/index.db` 的 SQLite 里（本地文件、随题库文件夹走、关应用不丢），并非内存临时数据

### v0.29.0 — 组卷工作台：可拖拽分栏 / 展开不缩高 / 保存即见 / 导出目录可选 / 来源两级筛选

### v0.29.0 — 组卷工作台：可拖拽分栏 / 展开不缩高 / 保存即见 / 导出目录可选 / 来源两级筛选
- **三栏可拖拽调宽**：组卷工作台的左栏、中栏（候选题池）、右栏（试卷面板）之间各加竖向拖拽条（隐形热区、悬停出细蓝线，与题库管理同风格），宽度记忆在 localStorage（`qv.composeLeftW` / `qv.composeRightW`）
- **范围 / 筛选上下分栏手柄**：左栏内「出题范围」与下方筛选条件之间加横向拖拽手柄，拖动调整目录树高度，筛选区自动占满剩余并独立滚动（`qv.composeTreeH`）
- **点击展开不缩高**：之前不足三行的题一点展开、显示详细信息后行高反而变小，反直觉；现在展开只增不减——正文保留三行最小高度，来源细分 / 知识点作为底部 frontmatter 区（虚线分隔）追加；原本超三行的题仍按原样平滑增高
- **保存试卷即出现在试卷管理**：修复「保存后试卷消失」——根因是工作台保存后只刷了统计、没通知常驻的试卷管理列表刷新；现在保存成功即刷新列表并自动切到「试卷管理」页，立刻能看到刚存的卷
- **导出落盘目录可设置**：试卷管理页新增「导出目录」一行（默认仍是题库 vault 的 `exams/`），点「更改…」选择本地任意文件夹并记忆（`qv.exportDir`），首次导出会弹目录选择器；`.tex`、图片与后台编译的 `.pdf` 都落在所选目录（后端 `export_exam_cmd` 新增 `out_dir` 参数）
- **来源筛选细化到具体书 / 习题集**：来源下拉改为两级——先选大类（教科书 / 习题集 / …），大类下再有细分下拉（《数学分析》/ 某习题集 / …，两级聚合与搜索的 `source_detail` 过滤此前已就绪，本次接上 UI）；换大类时细分自动重置
- **重置工作台移到筛选项最底部**：按钮原先夹在筛选条中间，现统一放到筛选区最后

### v0.28.2 — 组卷工作台：状态保留 / 三行题干预览 / 排序筛选 / 星标难度 / 点击展开全文
- **切标签不丢状态**：组卷工作台与试卷管理改为常驻 DOM、hidden 切换——切过去再切回来，已选目录、过滤条件、排序、右侧试卷原样保留；左栏底部新增「重置工作台」按钮（确认后一键回到初始状态）
- **候选题三行预览**：每题正文固定显示 3 行（text-sm 行高 5 → min-height 60px），不足 3 行留白对齐
- **排序**：候选池顶部新增排序控件——按更新日期 / 导入日期 / 难度 / 来源四种方式 + 升/降序切换（走后端 search 的 sort/sort_asc）
- **筛选**：左栏目录树下方新增「来源」（含「未填来源」哨兵）和「有无答案」两个筛选，与既有题型/难度/知识点一起即时刷新候选池
- **难度星标**：候选池与试卷面板的难度一律改为 ★★★★★（实心 + 灰色补齐）显示，与题库列表一致
- **点击展开全文**：点候选题整行展开完整正文（淡入上移动画，CSS qv-expand），展开态额外显示来源细分与知识点；再点收起回三行；同时只展开一道，选中另一道时前一道自动收起

### v0.28.1 — 组卷工作台：切模块卡顿修复 + 范围树文件夹图标/一键折叠展开
- **切到智能组卷卡顿**：根因是候选池一次性挂载最多 1000 条 KaTeX 预览，切模块时浏览器要一口气排版渲染全部公式；改为与题库列表相同的分批渲染（每批 60 条，滚到底部再追加，底部显示加载进度 n/total）
- **范围树图标**：展开/折叠的小三角形换成与题库侧栏一致的文件夹图标（开口=展开，闭合=折叠，无下级也显示闭合图标），一眼就懂
- **一键折叠/展开**：范围树标题栏右侧新增切换按钮（逻辑与题库侧栏相同：只要还有一个展开着就全部折叠，反之全部展开）；`FolderIcon` 从 Sidebar 导出共用

### v0.28.0 — 组卷工作台：目录圈范围 + 随机抽题 + 可视化排卷（替代多规则试错）
- **背景**：旧的智能组卷是「堆规则」——每加一条规则（题型/章节/难度/知识点）多一个交集约束，规则之间要心算会不会把池子抽干，组一份卷要反复试抽调整；且规则里章节是单值精确匹配，选「第三章」命不中「第三章/3.1 导数」
- **新范式：先圈范围、再随机抽、人看着挑**。组卷栏目改为「组卷工作台 / 试卷管理」两个标签页，工作台是默认入口，三栏布局与题库管理一致：
  - **左栏＝出题范围**：章节目录树多选勾选（勾父节点 = 整棵子树，前缀匹配，与题库搜索同一语义），下挂题型/难度/知识点三个轻量过滤条（是过滤不是规则，不参与抽题逻辑）
  - **中栏＝候选题池**：范围内题目列表（KaTeX 渲染预览），每题「＋加入」；顶部「随机抽 N 道」一键在范围内洗牌抽取（已入卷自动排除），可反复抽
  - **右栏＝试卷面板**：已选题有序列表，HTML5 拖拽排序（macOS WKWebView 不可靠，▲▼ 按钮保底）、**换一题**（同范围随机替换该题）、**编辑**（复用题目编辑器弹窗）、移除；底部题型分布小计 + 试卷名称 + 「保存为试卷」（存储格式不变）
- **后端**：`compose.rs` 新增 `draw_from_scope` / `redraw_one`（复用原 xorshift64* + Fisher-Yates，种子可复现）与 `ScopeDrawRequest`；候选池走既有 `db.search`（章节前缀匹配在 SQL 层）；新命令 `exam_draw_scope`；旧的规则组卷（ExamPanel）保留为「试卷管理」页内的加题入口，复杂约束场景仍可用
- **重构**：章节树构建/排序逻辑抽出为 `src/lib/chapterTree.ts`，题库侧栏与组卷工作台共用（行为不变）；新增 6 个范围抽题单元测试（前缀命中/多选并集/去重排除/种子复现/换一题兜底）

### v0.27.8 — 含图题目：图形区域裁剪（替代整页照搬）
- **背景**：之前含 `[FIGURE]` 的题把**整页书页图**存为 img1.png，题在页面中间时显示一整页扫描图；显示链路（Markdown → read_question_asset → data URL）本身无恙
- **改法**：结构化提示词新增 `figure_bbox` 字段（[x1,y1,x2,y2] 相对坐标 0-1，左上原点），视觉模型本就看着原页图做结构化，顺带定位图形区域；`figure_crop_rect` 校验（坐标有序、面积占比 0.5%~100%、拒绝 NaN/inf、越界收拢、像素不越界）后按框裁剪存为 img1.png
- **兜底**：模型不给框、框不合格或裁剪失败，一律退回整页复制——题目始终至少有原页图可核对；编辑器粘贴截图的 imgN.png 机制不受影响

### v0.27.7 — 修复导入漏题：分段输出截断被静默吞掉（80 页只切出 42 题）
- **症状**：438 页教材导入，筛选出 80 页习题页，最终却只切出 42 题（去重后 38 题入库），远低于正常密度（单页习题常含多题）
- **根因**：分段阶段把全部书页转写拼成一次 LLM 调用，且提示词要求逐字拷贝每道题——输出体量≈输入体量，必超模型单次输出上限被 max_tokens 截断；而容错解析的配平括号扫描会把截断的半截 JSON 救活成"合法的部分数组"，不报错、不触发题号兜底，静默丢题
- **修复**：分段改为按页分块（每块 ≤8 页且 ≤12000 字符）逐块切分后拼接，题号统一重排；新增 `json_value_complete` 截断检测（首个 JSON 值未闭合即视为截断），块被截断或形态无法消化时按页对半细分重试（最多 2 层），仍失败才按题号规则兜底并记警告
- **顺带修正**：`src-tauri/tauri.conf.json` 版本号长期停留在 0.26.13，已对齐

### v0.27.6 — 修复 mac 构建失败：两处 SearchFilter 字面量漏加 source_detail
- **症状**：`cargo tauri build` 报 `error[E0063]: missing field source_detail in initializer of SearchFilter`（src-tauri/src/commands.rs exam_compose 命令）
- **根因**：v0.27.4 给 `SearchFilter` 新增 `source_detail` 字段时，只改写了 core 里的调用点，`src-tauri` 命令层与 core 测试里两处「全字段枚举」的 `SearchFilter { … }` 字面量漏加该字段；其余调用点都走 `..Default::default()` 不受影响
- **修复**：`src-tauri/src/commands.rs`（exam_compose 候选池）与 `core/src/vault.rs`（测试 fixture）各补上 `source_detail: None`

### v0.27.5 — 组卷选题托盘：说明选题来源 + 一键清空
- **答疑**：有用户发现两道"不认识"的题出现在智能组卷栏目的「已选 N 道题」里——这不是 bug：托盘显示的就是题库列表左侧勾选框的选中集（同一选择集同时驱动批量修改/生成答案/组卷），不小心勾到的题（勾选框在每行最左端，挨着点选行）就会出现在这里，且勾选状态在切模块/详情页来回时都保留
- **托盘头部加来源说明**：「已选 N 道题 · 来自题库列表的勾选（与批量修改共用）· 点击下方题目可移出」，让用户一眼明白这些题从哪来
- **新增「清空」按钮**（托盘头部右侧）：一键取消题库列表中的全部勾选，不用切回题库管理再点「清除」；逐题移出的 ✕ 保持不变

### v0.27.4 — 来源分类支持二级细分树（大类 → source_detail）
- **左栏「来源」标签页改为两级树**：第一级是来源大类（教科书/习题集/…），可展开第二级细分（来源详细说明，如 习题集 → 数分1作业、数分2作业）；未填细分的归入「（未细分）」
- 交互：点大类 = 筛整个大类；点细分 = 只筛该细分（再点一次退回大类全部）；细分选中时所属组强制展开；「清除」同时撤销两级选择；大类全部未细分时不显示展开箭头（保持原样）
- 后端：`SourceStat` 带 `details: Vec<SourceDetailStat>`（一次 GROUP BY 聚合）；`SearchFilter` 新增 `source_detail`（空串哨兵 = 该来源下未细分，匹配 NULL 和空串）
- 新增测试 `search_source_detail_two_level`（两级聚合 + 细分筛选 + 未细分哨兵）；截图验证树形交互

### v0.27.3 — 相似度虚高修复：短题干 LCS 失衡折扣 + 连续 LaTeX 命令名泄漏
- **现象**：单公式题 `∫xdx/(4+x²)` 与二重积分不等式证明题被判 94.1% 高度相似
- **根因 1（LCS 长度失衡）**：混合相似度的文本分是 LCS ÷ 较短文本长度。单公式题清洗后签名只有 17 字符（`[x d x 4 + x ^ 2]`），而长题签名（70 字符）里恰好按顺序含有这些字符（来自 x²+y²≤1、dxdy、…2x+2y…、末尾的 4]），短签名几乎整段是长签名的子序列 → containment 0.9412 原样显示成 94.1%。修复：较短文本不足 24 字符且两题长度比 < 0.5 时，文本分按长度比线性折扣（本例 ×0.49 → 0.46），交还 embedding 主导；近逐字题干（v0.26.6 目标案例，长度相近）不受影响
- **根因 2（命令名泄漏）**：清洗签名的状态机把"命令中遇到反斜杠"当作命令结束，`\int\frac` 这类连续命令的第二个命令名（frac）被当普通字母漏进签名——所有多命令公式共享 frac/sqrt/sin 碎片互相抬分。修复：命令中遇到反斜杠视为新命令开始，仍在命令模式
- **老库迁移**：`PRAGMA user_version` 记录签名格式版本，打开旧库时自动按新规则本地重算 `embeddings.sig`（纯本地、不耗 embedding 配额；向量本身不变）
- 验证：全部既有测试案例（v0.26.5 公式撞车、v0.26.6 近逐字、v0.26.7 题量惩罚）+ 本案例逐一复算通过；新增回归测试 `hybrid_discounts_length_imbalance`

### v0.27.2 — 导入页表单跨模块保留 + 组卷按钮居中 + 三栏目卡片边框统一
- **导入页编辑内容不再丢失**：导入题目/待入库/智能组卷三个栏目改为常驻 DOM、`hidden` 切换显隐（App.tsx）。之前条件渲染在切模块时卸载组件，导入页填了一半的路径/书名/目录/页码切去别的模块再切回来就被清空；现在切来切去都保留（待入库勾选、组卷导出提示等同理），直到开始导入后由导入任务自身重置
- **智能组卷按钮移到上方居中**（ExamBoard）：原在栏目右上角，现绝对定位在栏目标题行水平居中；空态提示文案同步改为「点上方『智能组卷』」
- **三栏目边框统一**：导入题目/待入库/智能组卷的容器改为与题库管理一致的 `rounded-2xl border border-stone-200/80 bg-white shadow-sm` 圆角卡片，外栏 `bg-stone-50` + 3px 留白（暗色主题自动适配）；组卷栏目正文区补了卡片内边距
- 截图验证：三个栏目空态均呈统一圆角卡片，组卷按钮真居中

### v0.27.1 — 正文内嵌原始 HTML（表格/上下标）渲染 + 安全清理
- **支持原始 HTML**：AI 转写常把题目里的表格、上下标写成 HTML 源码（`<table border=1 style=…><tr><td>…`），此前 react-markdown 默认转义成纯文本整段刷屏。引入 `rehype-raw` 放行正文中的原始 HTML，表格、`<sub>`/`<sup>`/`<span style>` 等正常排版
- **安全清理**（`rehypeQvSanitize`，紧跟 rehype-raw）：题库内容可能来自外部转写，剥掉 `script/iframe/object/embed/form/meta/link/base` 标签、所有 `on*` 事件属性与 `javascript:` 链接；`style` 样式保留（转写表格靠它居中/加边框）
- **表格样式**：Tailwind preflight 会把所有元素 `border-width` 清零导致 `border=1` 失效，`.qv-md table[border]` 补回边框与单元格内边距（深色主题用 `--d-border`）
- 验证：用户截图案例（化学反应速度数据表）渲染为 2×9 带框居中表格、提示公式 `$ m = ae^{bt} $` 正常 KaTeX；script/iframe/onclick/javascript: 全部剔除、良性 span 保留

### v0.27.0 — 题目详情空行修复 + 编辑器 LaTeX 语法高亮
- **修复详情页空行被吞（段落连成一片）**：v0.26.9 的"跨行 $ 配对"正则用 `\n+` 匹配，会把空行也跨过——正文里一行以 `$...$` 收尾、空行后的下一段又以 `$` 开头时，两段被粘成一段（(1)(2)(3) 小问连成一片），且拼接时直接丢弃两个 $ 定界符。重写为行级逻辑：仅当本行 $ 落单（奇数个、非 `$$` 块）、下一行非空且含 $、双方都不在 `$$` 块内时，才把两行拼回一行（保留 OCR 拆行公式的修复能力）；空行分段、`$a$ 文字 / $b$ 文字` 这类各自完整的相邻行不再受影响
- **编辑器语法高亮**（新组件 `TexEditor`）：正文编辑框升级为透明文字 textarea + 高亮底层的叠加结构——`$...$` / `$$...$$` 公式绿色底调（`$` 定界符蓝色），公式内 `\command` 红色加粗，`#` 标题紫色，`![...](...)` 图片琥珀色；输入中未闭合的 `$...\command` 也实时高亮。光标、选区、复制/剪切/粘贴/图片粘贴、滚动同步全部保持原生行为

### v0.26.13 — 修复独行 $$ 公式渲染失败（v0.26.12 回归）
- **根因**：v0.26.12 的 `wrapBareTexSegments` 对 $$ 块内容行也生效——块内 `\cos`、`\frac` 等命令被包成 `$...$`，display 公式里嵌入定界符导致 KaTeX 整段渲染失败，所有独行 $$ 公式全挂
- **修复**：`normalizeTexDelimiters` 跨行追踪 `$$` 围栏状态，块内内容行一律原样输出（不做落单 $ 配对、不做裸命令包裹）；含 `$$` 的行走 `fixTrailingDollarDisplay`（v0.26.12 处理行尾 `$$` 的逻辑，保持不变）
- 回归验证：六个 v0.26.12 案例 + 三种独行 $$ 形态（标准块、块内空行、多命令单行）全部解析正确；v0.26.12 案例无回归

### v0.26.12 — 公式渲染管线大修复：裸命令包裹 + math 节点内容矫正
- **裸 LaTeX 命令段自动包裹**（`wrapBareTexSegments`，render 前调用）：行内前后无 `$` 的 `\command` 段（如 `证明 \iint_{|x|+|y|\le 1} f(x+y)\,dx\,dy = \int_{-1}^{1} f(u)\,du.`），扩展 `{}` 组到中文标点/空白边界后用 KaTeX 宽松模式（strict:ignore + displayMode 双模式）验证，通过则包 `$...$`；已在 `$...$` 对内的段跳过；修复字符类把 `\infty`/`\in` 误当单字符命令的正则 bug
- **`$$` 行尾裸命令整段包裹**（`fixTrailingDollarDisplay`）：行尾有 `$$` 但前面是 `...dx $$`（命令段在 `$$` 之前）时，把行按 `$` 分段、只把含 `\command` 且可渲染的段包 `$$...$$`，不再误吞整行（v0.26.12 初版整行包裹会把已有 `$...$` 公式吃掉，已改分段处理）
- **math 节点内容修复**（`fixMathNodeValue`，remarkLoosenArrays 内调用）：对解析后的 math/inlineMath 节点——值含 `$` 时拆成两个公式（OCR 把两公式写进一对定界符）；值含裸 `\command` 时把连续命令组合并包 `$...$`（修复 `$yu_x+xu_y=\frac{x}{y} u$` 这类公式内部混入第二段命令）
- **落单 `$` 配对收紧**：只在两 `$` 紧邻（`$...$$`）时合并，不再做"同句内找前一个落单 $"的宽松配对（v0.26.11 会把尾 `$` 与前面完整公式的 `$` 错配）
- 六个用户截图案例（80.5%、79.6%、74.1%、73.3%、69.4%、68.9%）逐一在真实管线上验证通过；正常公式（`$\sum \frac{1}{n^2}$`）保持不变

### v0.26.11 — 公式矫正工具：编辑器一键修复常见 LaTeX 结构性错误
- **新增「矫正公式」按钮**（题目编辑器正文工具栏，琥珀色）：一键扫描正文里所有 `$...$` / `$$...$$` 片段，逐段用 KaTeX 试渲染；失败的做启发式修复，修不了的保留原样并提示几处失败
- **修复规则**（v0.26.11 公式矫正器 `fixTexFormula`）：`\mathop{...}` → `\operatorname{...}`（OCR 把 `\phi` 误识为 `\mathop` 类拼写错误的语义保留修复）、落单 `\left`/`\right` 互相补配或转字面括号、末尾多余 `}` 逐层剥除、从 KaTeX 错误消息解析出错列做窄段替换
- **落单 `$` 就地配对**（`normalizeTexDelimiters` 升级）：同句内出现奇数个 `$` 时，先尝试与前一个落单 `$` 配成一对；找不到前驱才在行尾补 `$` 闭合——修复截图中"在坐标变换 `\left\{…\right.` 下的表达式"这类后面公式裸奔的情形，且不会误伤前面已有完整公式的行
- 矫正是纯文本变换，不联网、不调用 LLM，点击即改，可继续手动编辑

### v0.26.10 — 导入拆页截图条修复：后段页有图了 + 角标显示相对页码
- **后几页缩略图空白（v0.26.4 回归）**：并行拆页时只给前 80 页发送缩略图数据，第 81 页起发空串，截图条后段全白。现在全部页都发（页数 >150 时降为 240px 宽度控制事件总量）
- **角标页码统一为相对页码**：截图条每张缩略图下方的数字改为"本次导入的第几页"（1 起，与进度文案"第 N/共 M 页"一致）；原始页码移到缩略图悬停提示（`原始第 N 页`）。顺带修复 v0.26.4 拆页事件 `page` 字段误用顺序号（与转写阶段的原始页码两种键混排，导入页码区间时截图条出现两套数字）——拆页事件恢复携带原始页码（v0.26.2 定的规矩）
- 无数据/索引变更，老导入数据不受影响

### v0.26.9 — 压平正则修复（v0.26.8 回归）：行内 $...$ 与 $$ 块不再错配
- **回归现象**：v0.26.8 的跨行压平正则 `\$([^$\n]*)\n+([^$\n]*)\$` 没排除 `$$` 定界符——「行内 `$...$`，证明：\n\n`$$`...」场景下，正则把行内公式的闭 `$` 与 `$$` 块的首 `$` 错配成一对，吞掉 `$$` 开头，整块行间公式退回原始文本（用户实测：`$$\left(x\partial_x+y\partial_y\right)^k f\equiv0$$` 显示为原文）
- **修复**：正则加前后瞻 `(?<!\$)\$(?!\$)`...`\$(?!\$)`，三个回归用例（行内+$$ 混排、$$ 内跨行、单行 $ 跨行）逐一验证；`tsc -b`、`vite build` 通过

### v0.26.8 — 跨行公式修复 + 详情页 metaBar 固定布局

### v0.26.8 — 跨行公式修复 + 详情页 metaBar 固定布局
- **跨行公式不渲染**：OCR/AI 转写常把单个 `$...$` 公式拆到多行（如 `$$\n a\|x\|\n \leqslant f(x)\n$$`），remark-math 对跨空行的 `$` 配对直接失败，整段退回原始文本。`normalizeTexDelimiters` 新增一步：压平跨行 `$...$`（`$$` 不动）——内容合并为一行即可正常配对（用户实测：「使得 $$\n a‖x‖≤f(x)≤b‖x‖\n $$」曾整块显示为红/原始文本）
- **详情页元信息固定布局**：metaBar 从 flex-wrap 一排混排改为固定两排——第一排：编号 | 题型 | 章节 | 难度 | 分值 | 来源 | AI 答案 | 收录日期；第二排：知识点标签（带"知识点"引导词）| …（右侧操作按钮 相似题/编辑/删除）。章节与来源过长时截断显示（悬停看全文），属性各就各位不再依次往下排
- **验证**：mock 后端截图确认新布局（含多知识点标签、长章节名截断）；`tsc -b`、`vite build` 通过

### v0.26.7 — 题量差惩罚 + 公式结构符保留

### v0.26.7 — 题量差惩罚 + 公式结构符保留
- **题量惩罚**：题干小问数不同（`(1)(2)(3)` vs 只有 `(2)`）时，即便共享小问逐字相同也不再判 100%/疑似重复。题量 = `[公式]` 签名块数 + `(N)`/`（N）` 枚举标记数（之前取 max 会漏掉"每小题恰好一块公式"的结构）。题量不一致时 embedding 余弦封顶 0.75，文本分同步乘惩罚（覆盖过半 0.75、明显不同 0.6）。用户实测：(1)(2) 两小题 vs 单小题从 100%→0.75（"可能相关"而非"重复"）；8 小题 vs 1 小题从 97%→0.56（不再提示疑似重复）
- **公式结构符保留**（v0.26.6 回归修复）：签名不再丢掉 `= + - ( ) ^ _`，`xy''+y'-y=0` 与 `y^{(4)}=y` 的骨架差异得以保留——之前两式只剩 `xyyyy0` vs `y4y` 几乎重合，LCS 100% 撞车
- **是否换 embedding 模型**：暂不换。text-embedding-3-small 对纯文本中文题干能力足够，之前的假阳性是清洗规则丢了公式结构所致，非模型本身问题。若之后仍不满意，可试 Qwen3-Embedding（阿里 OpenAI 兼容接口）或 bge-m3——需要你在设置里提供对应 API 端点
- **验证**：`cargo test` 80 个测试（新增 `hybrid_penalizes_different_question_count`：题量 4 vs 1 应 <0.8、题量一致不惩罚、不同方程骨架不撞车；更新结构符断言）、`cargo check --workspace`、`tsc -b`、`vite build` 全部通过。更新后请再点一次「重算索引」

### v0.26.6 — 待入库列表 LaTeX 修复 + 混合相似度（LCS 覆盖率兜底）

### v0.26.6 — 待入库列表 LaTeX 修复 + 混合相似度（LCS 覆盖率兜底）
- **待入库列表公式显示为原始文本**：snippet 直接掐 200 字符，长公式被拦腰截断留下奇数个 `$`，remark-math 配对失败整段退化成原始文本。现共用 db.rs 的 math-safe 截断（`pipeline::truncate_math_safe`）：换行转空格 → 截 200 字 → `$` 为奇数时把最后一个未配对 `$` 连同半截公式丢弃
- **混合相似度**（`embed::hybrid_score`）：embedding 余弦与 **LCS 覆盖率**（最长公共子序列 ÷ 较短文本长，各截前 240 字）取较大者。用户实测"证明极限惟一性、局部有界性…" vs "叙述…极限唯一性、局部有界性…"（个别字不同）embedding 只有 0.84 但应判近重复——LCS 覆盖率达 0.88+，与直觉一致；真正改写的题 embedding 仍主导。性能：文本 DP 只在 cos ≥ 0.45 时才跑（近逐字文本 cos 必然 ≥0.8），无关题直接跳过
- **落地三处**：导入管线自动去重（`semantic_dedup`）、待入库批量相似检测（`draft_best_matches`）、详情页/对比面板相似题（`similar_questions` + `inbox_similar_list_cmd`）。清洗规则统一为 `clean_embed_text`
- **embeddings 表新增 sig 列**（清洗后题干文本，老库自动补列、留空；重算索引时回填）。导入管线查重的草稿文本也统一走 `clean_embed_text`（此前是裸截 2000 字）
- **验证**：`cargo test` 79 个测试（新增 `lcs_containment_near_identical_chinese`：近逐字 >0.85、不同题 <0.5、hybrid 取大、cos 门槛短路）、`cargo check --workspace`、`tsc -b`、`vite build` 全部通过。更新后请点一次「重算索引」回填 sig 列

### v0.26.5 — 侧栏标签云不再占满整栏 + 相似度"100% 撞车"修复 + 详情页显示来源

### v0.26.5 — 侧栏标签云不再占满整栏 + 相似度"100% 撞车"修复 + 详情页显示来源
- **侧栏布局**：知识点标签云改为 `flex-1 + min-h-0`（上限 16rem）——只占剩余空间、内部滚屏，不再顶占整栏下部，上方章节列表分割线可以一路下拖
- **相似度 100% 假阳性修复**（v0.26.4 引入的回归）：统一「[公式]」占位把不同题干压成同一骨架（"设 [公式]，求 [公式]"互相 100%）。现改为提取公式内的**变量/数字签名**：丢掉 LaTeX 命令名（`\frac`/`\int`/`\dfrac`…多字母命令整体丢弃）与全部结构符，保留字母数字 token——`\frac{x^3}{(x^2+y^2)^{3/2}}` → `[x 3 x 2 y 2 3 2]`，`\int_0^{xy}e^{-t^2}dt` → `[0 xy e t 2 dt]`。命令写法差异（`\dfrac` vs `\frac`）抹平，公式内容差异保留。嵌入模型仍只收到纯文本签名，无 LaTeX 噪音
- **配套**：v0.26.5 更新后请再点一次顶栏「重算索引」（v0.26.4 的向量是按统一占位文本算的，同样失真）
- **详情页来源**：题目详情 metaBar 新增来源徽章（source + source_detail，悬停显示完整来源说明）
- **验证**：`cargo test` 78 个测试（新增/更新 `clean_embed_text_*` 三例，覆盖命令丢弃、签名差异、`\dfrac`≡`\frac`）、`cargo check --workspace`、`tsc -b`、`vite build` 全部通过

### v0.26.4 — 拆页并行化（JPEG + 真实进度）+ 嵌入文本清洗 + 一键重算索引

### v0.26.4 — 拆页并行化（JPEG + 真实进度）+ 嵌入文本清洗 + 一键重算索引
- **拆页提速**：`collect_pages` 重写——(1) pdftoppm 按连续页段切成 ≤8 页的小块，2–6 进程并行渲染（poppler 单进程只吃单核，50 页教材 PDF 拆页从 5 分钟级降到约 1/3）；(2) `-png -r 200` 改 `-jpeg -jpegopt quality=90 -r 200`，编码快、单页文件小 2–4 倍，云端 OCR 上传同步受益，识别质量无损；(3) 边渲染边发真实逐页进度（此前整本渲染完才有进度，前端长时间停在「准备输入文件…」）；(4) 页码范围经 `-f`/`-l` 提前传给 pdftoppm，不再渲染被筛掉的页；(5) 总页数用 `pdfinfo` 读取，取不到时回退 500 页上限
- **页码错位顺手修复**：页码范围导入时 `page_nos` 现在就是真实 PDF 页码（collect_pages 直接返回 `(页码, 页图)`），筛选/OCR/分段事件的「第 N 页」标头不再从 1 重新计数
- **嵌入文本清洗**（`embed::clean_embed_text`）：embedding 前先 ① 按 `## 答案` 切掉答案，遇任何 `## ` 小节标题也截断（去掉 `## 解析` 等）——答案/解析的有无和详略不再把相同题干的向量拉偏；② `$...$`/`$$...$$`/`\(...\)`/`\[...\]` 公式一律替换为「[公式]」占位——LaTeX 命令（`\frac`、`\begin{aligned}`）对 embedding 模型只是噪音，且同一题 OCR 写法常不一致（`\dfrac` vs `\frac`）会制造假差异；③ 再截前 2000 字符。题库补算（`embed_missing`）、待入库查重（`draft_best_matches` 两处调用）统一走同一清洗
- **重算索引**：顶栏新增「重算索引」按钮（`embed_reset_cmd`：清空全部旧向量 → 全量重算，走 ConfirmDialog 确认）——v0.26.4 之前的旧向量是"带答案+原始 LaTeX"文本算的，与新清洗后文本不在同一分布，直接比较会失真；更新后请点一次「重算索引」。数据库新增 `clear_embeddings()`
- **验证**：`cargo test` 77 个测试（新增 `clean_embed_text_strips_answer_and_math`、`clean_embed_text_keeps_body_without_answer`、`contiguous_runs_merge_and_split`）、`cargo check --workspace`、`tsc -b`、`vite build` 全部通过

### v0.26.3 — 待入库角标同步删除 + git 提交挪到确认入库 + 回溯后未来提交暗色可见
- **待入库角标同步**：在待入库列表删除题目（单个/批量）后，左栏「待入库」图标上的数字立即刷新（`doConfirmedDiscard` 删除成功后补调 `onVaultChanged()`，与收入路径一致）
- **git 提交时机**：导入管线完成**不再**自动提交 git——题目停留在待入库期间不再产生版本节点；只有「确认入库」（单个 `accept_inbox` / 批量 `inbox_accept_batch`，且确有题目入库时）才提交一次，提交信息为「确认入库 N 题」。版本历史副标题、顶栏按钮提示同步更新
- **回溯后历史仍可见**：git 回溯（reset 到旧节点）后，比 HEAD 新的提交经由 reflog 继续列出，但标记 `on_head=false`——版本历史中以 45% 透明度暗色呈现并标注「回溯前」，可随时点「恢复」跳回；「当前」标记与蓝点从"列表第 0 行"改为"第一个 `on_head` 行"（`CommitInfo` 新增 `on_head` 字段，Rust 侧 `history()` 用 HEAD revwalk 计算可达集 + reflog 补充遍历，排序加 `TOPOLOGICAL` 保证父提交不顶到子提交前面——同秒提交下纯 TIME 排序曾把初始提交排到最前）
- **验证**：`cargo test` 74 个测试（含扩展后的 `ensure_commit_history_reset`：回溯后断言未来提交仍列出且 `on_head=false`）、`cargo check --workspace`、`tsc -b`、`vite build` 全部通过；mock 截图确认亮/暗主题下暗色行、「回溯前」标签、当前标记位置正确

### v0.26.2 — 筛页后页码错位修复 + 分栏去分割线/收窄间距 + 警告逐条分行
- **修复（导入）**：智能筛选后剩余页被重新编号 1..N，导致 OCR 文本、结构化高亮、页图全配到错误的原始页码上——被 blackout 的页会被"点亮"并配上别页的 OCR 文本，看起来像"非习题页仍在被扫描"。现在 `page_nos` 与 `pages` 并行维护，OCR 事件、`===== 第 N 页 =====` 标头、结构化高亮、去重报告一律使用原始页码
- **UI（题库管理）**：三栏之间的可见分割线移除（只留 3px 隐形拖拽热区，悬停出细蓝线提示可拖）；分栏间距 8px → 3px（缩小约 60%）
- **UI（导入）**：导入警告从「；」拼接的单行改为逐条一行列出
- **验证**：`cargo test` 74 个测试、`tsc -b`、`vite build` 通过；mock 截图确认警告分行、分栏无分割线、OCR 图文并列与 blackout 标注正常

### v0.26.1 — 「导入的题目出现在智能组卷」排查结论 + 回归测试锁定不变量

### v0.26.1 — 「导入的题目出现在智能组卷」排查结论 + 回归测试锁定不变量
- **排查结论**：智能组卷候选池（`exam_compose`）= SQLite 索引中的题目，而索引只扫描 `questions/`；全代码库只有三条加索引路径（`vault.scan()`、`accept_inbox`/`inbox_accept_batch`、编辑器新建），导入管线只写 `inbox/` 绝不自动入库。因此待入库题目结构上不可能进组卷；出现该现象的唯一路径是题目被「确认入库」（移动进 `questions/` 并索引）
- **回归测试**：新增 `inbox_questions_never_enter_exam_pool_until_accepted`——模拟导入产物落 inbox 后扫描，断言检索/组卷候选池为空、按 id 查不到；确认入库后断言进入候选池；丢弃路径断言仍在池外
- **验证**：`cargo check --workspace`、74 个 core 测试全部通过

### v0.26.0 — 导入可视化：筛页 blackout、OCR 图文并列、查重阈值预设 0.98

### v0.26.0 — 导入可视化：筛页 blackout、OCR 图文并列、查重阈值预设 0.98
- **筛页 blackout**：智能筛选判定为非习题页的，页面预览条自动以半透明暗色前景覆盖，居中标注「非习题页」——哪些页被跳过一目了然（进度事件新增 `screened_out_pages` 字段）
- **OCR 图文并列**：每页转写完成后，主预览变为左图右文——页面图在左（扫描动画保留在页图上），该页 OCR 的 Markdown 文本在右（11px 等宽小字体、可滚动），随页推进逐页更新（进度事件新增 `ocr_text` 字段，截断 2000 字）
- **查重阈值预设 0.98**：语义查重「自动丢弃」阈值默认值从 0.92 调至 0.98（core 兜底值 + 设置页显示值 + 说明文字），降低同书重扫/同型题被误杀的概率；阈值仍可在设置页「大模型」标签调整
- **验证**：`cargo check`（core + workspace）、`cargo test` 73 个测试、`tsc -b`、`vite build` 全部通过；mock 后端截图确认亮/暗主题下 blackout 标注与图文并列渲染正常

### v0.25.1 — 导入报告记录每步丢弃的页码/题号，便于定位"习题数量远少于预期"

### v0.25.1 — 导入报告记录每步丢弃的页码/题号，便于定位"习题数量远少于预期"
- **智能筛选**：跳过页的记录从"跳过 N 页"细化为"跳过 N 页非习题页（第 x、y、z 页）"，可直接核对被误杀的页
- **例题过滤**：被过滤的例题现在列出题号（"过滤 N 道例题（题号 3、7、…）"）
- **结构化兜底**："第 N 题结构化不完整"的警告补上页码（第 N 页）
- **自动去重**："已自动去重"的警告补上页码和题干开头 30 字（"第 N 页 …与题库题目 xxx 相似度 94%，未导入（题干开头：…）"），便于判断是否误杀
- **分段兜底**：LLM 分段失败退回题号规则时，新增一条"题号规则兜底切分出 N 题"提示——若远少于书上题数，即题号格式未识别、整页被合并
- **列表截断**：页码/题号列表超过 20 个显示"…等 N 个"，避免警告单行无限膨胀
- **验证**：`cargo check`、`cargo test`（73 个测试，含新增 `list_nums_formats_and_caps`）全部通过；纯 Rust 改动，前端无变化

### v0.25.0 — 现代简约 UI 重塑：圆角卡片分栏 + 可见分割线
- **圆角卡片分栏**：题库管理三栏（章节侧栏 / 题目列表 / 详情·编辑器）改为悬浮卡片式布局——白色圆角（rounded-2xl）面板 + 细边框 + 轻投影，栏间以 8px 间隙过渡，整体更像现代 macOS 应用（Finder/备忘录风格）
- **分割线略可见**：栏间拖拽条改为常驻细竖线（stone-300/70），hover/拖拽时变为 Apple 蓝；顶栏、工具栏底部分隔线保持细发丝线
- **配色**：延续 Apple 系统蓝点缀（#007AFF / 暗色 #0A84FE，v0.13.2 用户指定），中性色维持冷灰现代色阶；暗色主题下卡片自动切至深灰面板（--d-panel），分隔线同步变体
- **实现方式**：仅改根节点类名与 App.tsx 布局包裹，组件类名零改动；暗色由既有 `.dark` 工具类映射自动适配
- **验证**：`tsc -b`、`vite build` 通过；mock 后端截图确认亮/暗两种主题下三栏圆角卡片、分割线、详情页渲染正常（纯前端改动，Rust 侧与 v0.24.4 相同）

### v0.24.4 — 内置教材常用 LaTeX 算子宏（\diver / \rot / \grad / \bm）
- **红色公式修复**：部分教材（尤其场论/微分形式章节）使用 KaTeX 未内置的命令——`\diver`、`\rot`、`\grad`（以及 `\bm`），遇到未知命令 KaTeX 整段抛错，前端按红色错误源码回显。现在渲染器内置宏映射：`\diver`→`\operatorname{div}`、`\rot`→`\operatorname{rot}`、`\grad`→`\operatorname{grad}`、`\bm`→`\boldsymbol`，题目原文不用改
- **验证**：`tsc -b`、`vite build` 通过；KaTeX 渲染该源码确认不再抛错（纯前端改动，Rust 侧与 v0.24.3 相同）



### v0.24.3 — 题库目录增加「有无答案」过滤
- **答案过滤**：题库管理左栏筛选区「难度」之后新增「答案」下拉——不限 / 有答案 / 无答案。判定口径 = 正文 `## 答案`（含 `## 参考答案`/`# 答案`）小节是否非空，与详情页/组卷拆分答案的口径一致
- **实现**：索引库 questions 表新增 `answer_len` 列（写入时按答案小节字符数填充，0=无答案），老库打开时自动补列并按内容回填；`SearchFilter` 新增 `has_answer` 字段贯通 前端筛选 → search 命令 → SQL（`answer_len > 0` / `= 0`）。编辑清空答案后重新索引即落入「无答案」
- **验证**：core `cargo test`（新增 `search_filter_has_answer` 单测：有/无/空小节三态 + 清空后回落）、`cargo check --workspace`、`tsc -b`、`vite build` 通过



### v0.24.2 — 待入库角标三位数、生成答案后立即刷新详情、新试卷立即出现在组卷栏目
- **待入库角标支持三位数**：左栏「待入库」图标右上角计数原先超过 99 就显示 99+，改为完整显示三位数（如 128），超过 999 才显示 999+
- **生成答案后立即刷新题目详情**：批量生成答案完成后，右侧打开的题目详情原先要切到别的题再切回来才显示新答案——现在 answer-done 事件同时触发 `reloadToken`，QuestionView 立即重新加载当前题
- **新试卷立即出现在智能组卷栏目**：组卷弹窗「生成试卷 / 保存」后，试卷列表原先要切到其他模块再切回来才刷新——现在保存回调递增 `examToken`，ExamBoard 立即重新拉取试卷列表
- **验证**：`tsc -b`、`vite build` 通过（纯前端改动，Rust 侧与 v0.24.1 相同，此前 cargo 全量验证仍成立）



### v0.24.1 — 结构化进度与扫描页面对应、拆页动画始终可见
- **结构化的题与扫描动画对应**：导入进度事件新增 `page` 字段（页码）。结构化阶段每处理一道题，进度事件带上该题所在页的页码与页面图（分段自带页码归属 `seg_page_index`），前端大预览图与扫描光带随之切到该题所在的页——「正在处理：第 N 题」与画面严格对应，不再停在转写阶段最后一页
- **拆页/转写/结构化全程显示页面截图条**：截图条原先只在「拆页」阶段出现，转写/结构化阶段消失；现在只要已有页面缩略图就常驻，高亮页跟随 `page`（拆页=当前拆出页，转写=当前转写页，结构化=正在处理题所在页）
- **拆页动画不再一闪而过**：拆页事件由后端成批发出（pdftoppm 先把全部页渲染完再逐页发事件），前端一帧内直接跳到最后一页，看不到逐页滚动。现在截图条内部维护一个「显示序号」，以每 70ms 一格的速度向目标页步进——无论事件多快，都能看到缩略图条逐页推进、当前页平滑滚动居中（高亮边框跟随滚动位置，不提前跳到目标页）
- **验证**：`cargo check --workspace`（无警告）、core `cargo test`（71 全过）、`tsc -b`、`vite build` 通过；mock 截图复核结构化阶段截图条高亮第 2 页、大预览与「正在处理」文本一致



### v0.24.0 — 导入只转写已有答案、批量生成答案、编辑时导入答案（代码/截图转写）
- **导入不再自动生成答案**：导入题目时，LLM 结构化只对「原文已含答案」的题目转写答案（原样保留）；原文没有答案的题目答案留空（不再生成「（待补充）」占位），`## 答案` 小节也不再写入。分段/LaTeX 两份提示词同步收紧（「仅当原文已含答案时保留，否则留空字符串，不要自行编写答案」），`answer_ai_generated` 改为 `!answer_from_source && !answer.is_empty()`——空答案不再被误标为 AI 生成。结构化失败的兜底草稿同样不生成答案
- **题库管理·批量生成答案**：勾选任意数量题目后点「生成答案」（批量修改旁，绿色按钮）——后台任务对答案为空的题用大语言模型独立求解，写回 `## 答案` 小节并标记 `answer_ai_generated: true`；已有答案（人工或 AI）的题自动跳过。沿用相似索引的线程模型：独立线程 + 第二条 SQLite 连接，全程不占 vault 主锁，可正常检索/编辑；进度走 `answer-progress` 事件（工具条下方绿色进度条 + 已完成/总数），结束走 `answer-done`（顶部提示「新生成 X 题，跳过已有答案 Y 题」并刷新列表）。新增 core 模块 `answers.rs`（生成提示词、写回答案小节、逐题写盘 + 重建索引）与命令 `generate_answers_start_cmd`（`AppState.ans_running` 防重复启动）
- **编辑器·导入答案**：题目编辑器新增「导入答案」折叠区——① 粘贴答案代码（LaTeX / Markdown / 混排）点「转写文本答案」；② 选择答案截图点「转写截图」。两个无状态命令（`transcribe_answer_text_cmd` / `transcribe_answer_image_cmd`，后者走视觉模型）把内容转写为干净 Markdown 后自动填入/替换正文的 `## 答案` 小节（与后端 `set_answer_section` 同规则），保存时标记 `answer_ai_generated`；文本转写会剥掉模型偶尔包裹的 ``` 代码块
- **验证**：core `cargo test`（71 个测试全过，新增 `set_answer_section` 追加/替换/新建 3 个单测）、`cargo check --workspace`（无警告）、`tsc -b`、`vite build` 通过；mock 截图复核勾选后「生成答案」按钮与完成提示、编辑器导入答案面板与转写回填



### v0.23.0 — 组卷预览可选题/看答案/星级难度、不导入例题、拆页截图进度条、待入库三行与多字段排序
- **组卷预览可勾选题目**：预览抽题的每道题前新增勾选框（默认全选，头部可全选/全不选，半透明显示未选题）；「生成试卷」只收录勾选的题（已选 x/y 提示，0 选时禁用）
- **预览可显示答案**：「显示答案」开关——每题题干下展开答案区（虚线分隔，仅当转写含 `## 答案` 时显示）
- **预览难度星级化**：「难度 3」文本改为 ★★★☆☆ 五星（与题库/待入库一致）
- **不导入例题（新导入选项）**：勾选后分段阶段排除讲解性例题。识别方案两层——① 主识别：分段提示词约束 LLM 只切分习题，例题（题号「例 3.1」「例2、」等）不纳入输出，LaTeX 源码同样约束（`\begin{example}` 环境排除）；② 兜底：对分段结果跑题号规则 `^例\s*\d+(\.\d+)?`（数字编号后须跟空白/分隔符/结尾，排除「例如」「例3个」等正文用语），LLM 漏判也能滤掉。过滤数量记入导入报告 errors
- **拆页进度页面截图条**：拆页阶段逐页发送页面缩略图（本地降采样，超 80 页截断），导入页横向截图条按页序排列、当前页蓝色高亮并平滑滚动居中（转写阶段复用同一条，随进度推进）；下方大图预览与高度拖拽条不变
- **待确认队列固定三行**：题目摘要行高固定为三行（`line-clamp-3` + `min-height`），内容不足留白、超出截断，列表行高不再参差
- **待确认列表多字段排序**：工具条「排序」下拉支持 导入时间（原队列序）/ 相似度（嵌入检测分或导入查重分）/ 来源（中文排序），右侧 ↑/↓ 一键切换方向；相似度未检测时按导入查重相似度排
- **验证**：core `cargo test`（68 个测试全过，新增例题识别单测）、`cargo check`（workspace，含 `skip_examples` 全链路参数）、`tsc -b`、`vite build` 通过；mock 截图复核待入库排序与三行、拆页截图条、组卷预览勾选/答案/星级


### v0.22.0 — 待入库预览栏宽可拖、组卷按钮随内容改名、扫描页预览可调高
- **待确认队列 / 预览栏纵向分割线可左右拖动**：预览栏宽度原先固定 560px，现在两栏夹缝处有纵向拖拽条（圆点握把，悬停高亮），左右拖动即可调节，范围 320px ~ 容器宽-260px，位置记忆在 `qv.inboxPw`——题目长、公式宽时把预览栏拉宽看全
- **组卷按钮随内容切换文案**：智能组卷栏目右上角按钮在「没有试卷且没有选题」时显示「智能组卷」，一旦出现试卷或勾选题目即变为「继续加题」；空态引导文案同步更新
- **扫描页预览可调高**：导入进度中的页面截图下方新增高度拖拽条，上下拖动即可放大页面（140 ~ 720px，记忆在 `qv.scanH`），扫描件字小也能看清；扫描光带、暂停/中断、耗时预估布局不变
- **验证**：`tsc -b`、`vite build` 通过（纯前端改动，Rust 侧与 v0.20.0 相同）；mock 截图复核待入库分割线与预览栏、空态「智能组卷」按钮、扫描页拖拽条


### v0.21.0 — 试卷预览内嵌智能组卷栏目、弹窗只负责加题、组卷按钮移到右上角
- **试卷预览内嵌栏目**：智能组卷模块不再是"居中空按钮 → 弹窗看题"——试卷卡片直接平铺在栏目里，每道题完整预览（与题库一致的 Markdown/KaTeX 渲染 + 题型/章节/星级难度/分值徽章），↑↓ 排序、同章节换题、移出均即改即存；导出（题目卷 / 题目+答案）与删卷按钮在卡片头部
- **弹窗职责收缩为"继续加题"**：原组卷弹窗里的试卷列表整体移出，弹窗只保留规则抽题（预览抽题/换一批/生成试卷）与「用选中题目组卷」两个加题入口，标题改为「智能组卷（组新卷 / 给试卷加题）」
- **组卷按钮移到栏目右上角**：栏目标题「试卷（N 份）」在左，「打开智能组卷（继续加题）」蓝色按钮固定在右；没有试卷时栏目内给出引导文案
- **选题托盘复用**：题库列表勾选题目后，托盘出现在试卷列表上方（逐题预览、× 移出并同步取消勾选），其底部按钮由栏目右上角按钮取代（`SelectionTray` 新增 `showButton` 开关）
- **结构**：新增 `ExamBoard.tsx`（栏目面板）与 `ExamQuestions.tsx`（试卷题目编辑器，自 ExamPanel 抽出复用）；`ExamPanel.tsx` 收缩为纯组卷弹窗
- **验证**：`tsc -b`、`vite build` 通过（Rust 侧与 v0.20.0 相同，此前 cargo 全量验证仍成立）；mock 截图复核内嵌试卷编辑器、右上角按钮与加题弹窗


### v0.20.0 — 组卷卡死修复、试卷题目预览/排序/更换/删除、右栏选题托盘
- **导出卡死修复**：此前导出试卷时 tectonic 编译 PDF 在 vault 全局锁内同步执行（最长 60 秒超时），期间搜索/统计/组卷等所有命令全部冻结——「点打开智能组卷卡死一段时间」的根因。现在 `export_exam_cmd` 锁内只生成 .tex 并取出 exams 目录，tectonic 移到后台线程尽力编译：导出立即返回、界面全程可交互，PDF 稍后出现在同目录（编译失败也不影响 .tex 交付）。core 新增 `export::compile_tex_pdf`（tectonic 可用才编译），`export_exam`/`export_named` 只负责生成 .tex
- **试卷题目编辑器**：试卷卡片从「一行题号」改为可展开的题目列表——点卡片标题/「展开题目」显示每题的完整题干预览（与题库一致的 Markdown/KaTeX 渲染，含题型/章节/星级难度/分值徽章）；每题支持 ↑↓ 排序（改动即保存）、「换」（从该题同章节拉取候选、下拉选择替换，自动排除卷内已有题）、「删」（从试卷中移出，不删题库题目）。新增后端命令 `update_exam_cmd`（`save_exam` UPSERT 保留创建时间）与前端 `api.updateExam`
- **组卷模块右栏选题托盘**：未选题时保持「打开智能组卷」按钮居中；勾选题目后右栏改为选题托盘——每道题显示题干预览与元信息徽章，× 移出单题，「打开智能组卷」按钮移到题目列表下方（已选 N 道提示），与题库列表勾选状态双向同步
- **验证**：沙盒 `cargo test`（core 全过）、`cargo check`（workspace，含新命令与线程化导出）、`tsc -b`、`vite build` 通过；mock 截图复核展开的题目编辑器与选题托盘


### v0.19.0 — 知识点输入移除、待入库图标按钮、预览星级难度、宽屏布局、按题库现有章节分类
- **移除知识点填空**：左栏筛选区的「回车加入筛选」输入框删除，知识点回归纯标签云点选（聚合自全库 frontmatter，多选并集过滤、一键清除不变）
- **待入库图标按钮**：题目行的「✓ 收入题库 / 预览 / 丢弃」改为图标按钮（对勾 / 眼睛 / 垃圾桶，悬停有功能提示），预览窗格「关闭预览」改为 × 图标——行内更紧凑
- **预览难度星级化**：待入库预览徽章栏的「难度 3/5」改为 ★★★☆☆ 五星显示（琥珀色实心 + 浅灰空星，悬停提示数值），与列表行星级一致
- **宽屏布局**：导入题目、待入库模块的内容区由固定 max-width（4xl/6xl 居中、两侧大片留白）改为 `min(95%, 100%-20px)`——默认占栏宽 95%、两侧留白最少 10px；智能组卷面板 720 → 1080px 宽、高度 85vh → 92vh
- **按题库现有章节分类（新导入选项）**：导入页新增勾选——勾选后后端打开索引读出题库全部既有章节（含手工建的空章节，经 `db.chapters()`），与「本书目录」合并成章节白名单：AI 只能把新题归入这些既有章节，不会新建章节；与「按文件夹结构归纳」可叠加（子文件夹强制章节，根目录文件回落到合并白名单）
- **验证**：沙盒 `cargo test`（core 67 个测试全过）、`cargo check`（workspace，含 `import_start` 新参数）、`tsc -b`、`vite build` 通过；mock 截图复核图标按钮、星级难度、新勾选项与 95% 宽度布局

### v0.18.0 — 丢弃确认时序与消失动画、macOS 菜单栏（⌘Q/⌘W）
- **丢弃流程时序修正 + 消失动画**：点「丢弃」只弹确认窗，点「确认删除」后行先播放收起动画（高度收拢 + 淡出 + 右移，320ms，期间禁用点击），动画结束才调后端真正删除并刷新列表——「点丢弃 → 弹窗 → 确认 → 行消失、列表前移」的时序明确可感知；后端删除失败时行动画回滚并提示「删除失败」。单行丢弃与批量删除共用同一流程
- **macOS 菜单栏**：新增完整菜单——应用菜单（关于 / 隐藏 / 退出，**⌘Q 退出**）、**文件**（**⌘W 关闭窗口**——采用隐藏而非销毁窗口，应用保持运行、不丢前端状态，Dock 点击或 ⌘Tab 唤回并聚焦；销毁重建会丢题库界面状态，故不采用）、**编辑**（撤销/重做/剪切/复制/粘贴/全选，v0.14.1 起）、**帮助**（关于——原生对话框显示版本号；键盘快捷键说明）。⌘Q/⌘W 走 Tauri 菜单 accelerators（Linux/Windows 下显示 Ctrl+Q/W，菜单结构同样生效）；`RunEvent::Reopen` 仅在 macOS 编译（`#[cfg(target_os = "macos")]`）
- **验证**：沙盒 `cargo test`（core 67 个测试全过）、`cargo check`（workspace，含菜单与 Reopen 的跨平台 cfg）、`tsc -b`、`vite build` 通过；mock 截图复核待入库列表渲染

### v0.17.0 — 待入库预览按题目详情渲染、预览分栏高度可调、PDF 页码范围提示
- **待入库预览与题目详情一致**：新增共享解析器 `src/lib/parseDoc.ts`（轻量解析 question.md 的 frontmatter：标量字段 + `knowledge`/`keywords` 列表；题库详情的 embedded 预览也改用它，替换原来的简化解析）。待入库对比预览的上栏不再整段渲染原始 YAML——改为徽章栏（题型 / 章节 / 难度 / 分值 / 来源 · 详细说明 / AI 答案 / 知识点标签）+ 题干区（超高自滚）+ 发丝分割线「答 案」锚点 + 答案区独立滚屏，与题目详情页同款；读取失败仍降级为原文显示，绝不丢内容
- **预览分栏高度可调**：对比预览的上下两栏之间新增拖拽条（圆点握把，悬停高亮），上下拖动调节「与题库相似的题」列表高度（120px ~ 面板高-200px），位置记忆在 `qv.inboxSimH`
- **PDF 页码范围增强**：页码范围功能此前已有（如 `128-141, 215-228`，留空 = 全部页），本版让它更好用——选中 PDF 后自动用 pdfinfo 读出总页数显示在输入框内（「共 N 页」，打包 App 同样走 find_bin 定位）；点「开始导入」前客户端预检格式与越界（如「页码 500 超出范围（该 PDF 共 328 页）」），格式错误 / 区间反了 / 越界都会红框提示并阻止启动
- **验证**：沙盒 `cargo test`（core 67 个测试全过）、`cargo check`（workspace，含新命令 `pdf_page_count`）、`tsc -b`、`vite build` 通过；mock 后端截图复核亮/暗主题下的对比预览（徽章栏 + 题干/答案分段 + 拖拽条 + 相似题列表）与导入页

### v0.16.0 — 待入库批量勾选收入/删除、按文件夹结构归纳章节
- **待入库批量操作**：待确认队列每行新增勾选框，工具条新增「全选」复选与「✓ 收入所选（N）」「删除所选（N）」按钮（删除走应用内确认对话框，不可恢复）；新增后端命令 `inbox_accept_batch` / `inbox_discard_batch`（循环收入/删除并逐题更新索引，返回实际数量），单题删除也从不可靠的 `window.confirm` 改为确认对话框；操作完成显示「已收入/已删除 N 题」提示
- **按文件夹结构归纳章节**：导入页新增「按文件夹结构归纳章节」选项（仅文件夹导入有效）。选择图片文件夹后，后端 `collect_by_structure` 递归按子文件夹分组，子文件夹路径（如 `第三章/第一节`）即题目章节，根目录文件回落到目录白名单；对应章节自动预创建，导入进度前缀显示「【组 i/N · 章节】」；PDF / 单个 .tex 不支持（后端明确报错提示）
- **验证**：沙盒 `cargo test`（core 67 个测试全过）、`cargo check`（workspace）、`tsc -b`、`vite build` 通过；mock 后端截图复核待入库勾选/批量按钮与导入选项

### v0.15.0 — 来源分类细化（试卷/竞赛 + 必填详细说明）、题干丢失兜底、相似对比面板重做
- **题目来源分类扩充**：来源选项新增「试卷」「竞赛」，共 教科书 / 习题集 / 网络资源 / 试卷 / 竞赛 / 自拟题目 / 其它 七类；除「其它」外，选定分类后必须再填一条详细说明（教科书/习题集→书名，网络资源→出处，试卷→年代·期中/期末，竞赛→赛事年份，自拟题目→备注），未填时开始按钮置灰并给出提示；详细说明写入 frontmatter 新字段 `source_detail`（SQLite 索引同步加列，老库自动迁移），列表/待入库的来源签显示为「分类 · 详细说明」，编辑器与批量修改对话框均可编辑
- **题干丢失兜底（扫描切分不准）**：强化分段/结构化提示词，明确要求逐字完整转写、不得概括省略、不得自编「待补充」占位文字；新增 `looks_compressed` 检查——结构化正文相对转写原文严重缩水（<1/4）或出现模型自编的占位话术时，带警告重试一次；仍失败则该题保留原始转写全文进入待确认队列（日志中提示），题干不再整段丢失，元数据人工补
- **修复「相似值高但点对比看不到题」**：旧逻辑只取单一 duplicate_of/match_id 且取题失败时静默空白；新增 `inbox_similar_list_cmd` 命令，打开对比时现场对本题做 embedding，返回题库 Top-N（默认 8 道）相似题，取题失败逐条降级显示「该题已不存在或加载失败」，embedding 不可用时明确提示原因
- **相似对比面板重做**：待入库预览改为上下两栏——上栏「新导入的题」完整显示（栏内滚动），下栏「与题库相似的题」按相似度列出全部匹配题的题干（不显示答案，栏内滚轮翻页），每道带相似度百分比（≥80% 红 / ≥60% 琥珀）与章节、题型标签
- **验证**：沙盒 `cargo test`（core 67 个测试全过，含新增 `looks_compressed` / `strip_page_headers` 用例）、`cargo check`（workspace）、`tsc -b`、`vite build` 通过；mock 后端截图复核亮/暗主题下的导入页来源选择、待入库列表与对比面板

### v0.14.3 — 修复打包版 App 导入 PDF 报「调用 pdftoppm 失败」（外部命令定位）
- **原因**：macOS 上打包的 App 从访达/启动台启动时不继承 shell 的 PATH（通常只剩 /usr/bin:/bin:/usr/sbin:/sbin），Homebrew 装在 /opt/homebrew/bin 的 pdftoppm 直接 `Command::new("pdftoppm")` 找不到，报 os error 2
- **修复**：新增 `core/src/bins.rs` 的 `find_bin()`——先在 PATH 各目录查找，再回落 /opt/homebrew/bin、/usr/local/bin、~/.cargo/bin、~/.local/bin 等常见安装目录，返回完整路径再执行；找不到时给出明确提示（Mac：`brew install poppler`）
- 同一根因的隐患一并修掉：tikz 预览的 tectonic / dvisvgm / pdftocairo（tikz.rs）、组卷导出 PDF 的 tectonic（export.rs，同时删掉不可靠的 `which` 探测）都改走 `find_bin()`
- **验证**：`cargo check`（workspace）通过、`core` 65 个测试全过、`tsc -b` 与 `vite build` 通过

### v0.14.2 — 修复图片粘贴功能在 Mac 上无法编译（v0.14.1 的 Rust 错误）
- `write_uploaded_images` 返回值写成了 `Result<(), String>`，但函数体内用了 `anyhow::bail!` / `anyhow::anyhow!`，两处调用方又在 `anyhow::Result` 闭包里用 `?`——导致 5 个编译错误（E0308/E0277），v0.14.1 整个包编不过
- 修复：签名改为 `anyhow::Result<()>`（一行改动），bail / map_err / `fs::write` 的 `?` 全部恢复正常
- **验证**：沙盒 `cargo check`（src-tauri）通过、`core` 65 个测试全过、`tsc -b` 与 `vite build` 通过

### v0.14.1 — Markdown 编辑与外部应用互通复制/粘贴（文本 + 图片）
- **系统剪贴板互通**：题目编辑器正文区新增「复制 / 剪切 / 粘贴 / 全选」工具栏；Tauri 侧接入官方 clipboard-manager 插件（`tauri-plugin-clipboard-manager`，并声明 `clipboard-manager:default` 权限），前端再回退 `navigator.clipboard` / `execCommand`，从本 App 复制的内容可粘到任何外部应用，外部文本也能粘进编辑器（光标处插入）
- **快捷键与右键可用**：macOS 菜单栏显式增加「编辑」菜单（撤销/重做/剪切/复制/粘贴/全选），WKWebView 的 Cmd+C/V/X/A 与右键编辑动作走 first responder，全应用输入框生效
- **图片直接粘贴**：编辑时把截图等图片 Cmd+V 粘进正文——自动命名 `imgN.png`（在既有图片与本次已粘贴基础上顺延），光标处插入 `![](imgN.png)`，保存题目时随 `question_create` / `update_question` 新增的 images 参数写入题目目录（base64 传输，后端白名单校验 png/jpg/jpeg/webp/gif，文件名取 basename 防路径穿越）
- 编辑器显示「已粘贴 N 张图片…保存时写入」提示；新建题目同样支持（保存建目录时一并写图）
- **验证**：`tsc -b`、`vite build` 通过；Rust 改动为 main.rs（菜单 + 插件注册）、commands.rs（images 参数与写盘）、capabilities（插件权限），请在 Mac 上 `cargo check --workspace` 复核

### v0.14.0 — 更名「集题」+ 可拖拽弹窗 + 多主题设置

### v0.14.0 — 更名「集题」+ 可拖拽弹窗 + 多主题设置
- **应用更名**：中文名「题仓」改为「**集题**」（英文名 QuestionVault 不变），窗口标题、启动页、顶栏、git 提交署名同步更新
- **全新应用图标**：苹果蓝圆角底 + 白色无衬线「Qv」字样（icon.png / 128 / 128@2x / 32 / icon.ico 全套）
- **待入库角标修正**：左栏「待入库」角标此前显示的是**批次数（导入次数）**，现改为统计所有批次下的 `q_*` 题目目录总数 = **当前真正待确认的题目数**（Rust 端 `stats_with` 递归计数）
- **弹窗可拖拽 + 失焦不消失**：新增共用 `DraggableModal` 组件——抓住标题栏即可拖动（范围限制在窗口内），点击遮罩/弹窗外区域**不再关闭**，只有 ✕ / ESC / 取消按钮能关闭。版本历史、设置、批量修改、组卷、确认框全部换用
- **设置改为标签页**：外观 / 大模型 / OCR 三个标签页，底部统一「保存/取消」
- **外观多主题（类 VSCode 经典配色）**：
  - 亮色方案：**现代简约**（默认莫兰迪蓝）、**明亮经典**（VSCode Light+）、**纸墨柔和**（Solarized Light）
  - 暗色方案：**暗夜经典**（VSCode Dark+）、**石墨深空**（One Dark Pro）、**Monokai 午夜**、**高对比**（黑底白字黄点缀）
  - 实现：亮色方案重定义 Tailwind v4 `--color-*` 令牌；暗色映射整体重构为 `--d-*` CSS 变量驱动，各方案覆盖变量即换肤，组件类名零改动；「现代简约」为中性方案，仍由亮/暗/跟随系统开关决定变体
  - 设置中以色板卡片选择方案，点击立即生效（存 localStorage，不进题库设置文件）
- **验证**：`vite build` 通过；Rust 改动仅 `vault.rs` 角标计数与 `git.rs` 署名（请在 Mac 上 `cargo check --workspace` 复核）
- **打包清理**：去掉 `quizvault-app` crate 名（src-tauri 包更名 `questionvault`，二进制/产物不再带 quizvault 字样）；workspace / tauri.conf / package.json 版本统一为 0.14.0
- **Mac 安装包**：`tauri.conf.json` 新增 `bundle` 配置——目标 `dmg`，分类 `public.app-category.education`，最低系统 macOS 12，补齐 `icons/icon.icns`（由新图标生成）。Mac 上执行 `npm run tauri build` 即可产出 `src-tauri/target/release/bundle/dmg/QuestionVault_0.14.0_aarch64.dmg`（默认构建本机架构；`-- --target x86_64-apple-darwin` 可出 Intel 版）

### v0.13.2 — 点缀色换回 Apple 系统蓝（正常饱和度）

### v0.13.2 — 点缀色换回 Apple 系统蓝（正常饱和度）
- 上一版莫兰迪蓝（低饱和灰调）观感发灰，本版把 blue 色板换成 **Apple 系统蓝**一族：亮 `#007AFF`（hover/按压 `#0063D1`，文字深蓝 `#004FB3`，浅底 `#F2F7FF~#C4DEFF`）；暗色模式自动切 **#0A84FE** 一族（暗浅底 `#16273D`、暗文字 `#409CFF`、暗边框 `#29466B/#33517C`），与 macOS 菜单高亮一致
- sky（文件夹图标/来源徽章）、amber（难度星标/角标）撤销降饱和覆盖，恢复默认饱和度
- 布局/交互语言不变（仍是 v0.13.1 的现代简约骨架：白灰底、炭黑文、平化圆角、选中 = 蓝浅底 + 蓝字、CTA 蓝实心）
- **验证**：`tsc -b`、`vite build` 通过；mock 后端截图核验亮色/暗色（选中态、排序激活、题徽、星标均为正常饱和系统蓝）

### v0.13.1 — 全界面换肤：现代简约（Modern Minimalist）
- **设计令牌重映射**（`index.css` 的 `@theme`，组件类名零改动）：
  - stone 灰阶 → 纯白 `#FFFFFF` / 高级浅灰 `#F7F7F9` 底，文字用炭黑 `#1A1A1A`（不用纯黑）
  - blue → **莫兰迪蓝**低饱和灰调蓝（`#6f8aa8` 一族），只出现在选中态 / CTA / 状态指示（≤10% 面积）
  - sky（文件夹图标、来源徽章）同族降饱和；amber（难度星标、角标）muted gold
- **交互态统一「选中 = 莫兰迪蓝浅底 + 蓝字」**：章节树选中行、来源列表选中行、「全部」入口、题型/知识点标签激活态全部从炭黑实心块换成蓝浅底圆角块（数量小字配套蓝色）
- **CTA 蓝色实心**：启动页「打开已有题库」、题目列表「批量修改」、排序激活按钮、导入模式切换等核心按钮用莫兰迪蓝实心（hover 加深一档）
- **顶栏纯白平化**：去掉深色毛玻璃，改为白底 + 发丝底线 + 极轻弥散投影；路径文字中灰、设置/切换题库按钮浅灰悬停
- **整体收敛投影**：模块导航选中项、底部导入进度条等重 shadow 全部降为柔和弥散；导航底色微透明融入灰底
- **字体**：系统无衬线栈置顶 SF Pro / Inter（`-apple-system, BlinkMacSystemFont, "SF Pro Text", Inter, PingFang SC`），字重层级保持「标题 medium、正文 regular」
- 暗色主题的蓝色系覆盖值同步换为低饱和暗色版（藏蓝灰 `#232c38` / `#35455a`），亮色暗色观感一致
- **验证**：`tsc -b`、`vite build` 通过（Rust 无改动，沿用 v0.13.0 的 65 测试与 workspace check）；mock 后端截图核验亮色/暗色主界面 + 启动页

### v0.13.0 — 详情页题干/答案分栏滚动 + 全界面精修美化
- **题目与答案之间加入发丝分割线**：详情页按正文里的 `## 答案` 标题切成题干区/答案区两段，中间是一条 1px 发丝分割线（居中「答 案」锚点小字）；**答案区独立滚屏**——滚动答案不再带动题干，题干超高时也只在自身区域内滚动；没有 `## 答案` 标题的题目回退为单一滚动区，行为不变
- **全界面按极简/通透/现代风格精修**：
  - **题目列表**：行从通栏边框线改为**卡片式**（圆角 + 发丝边框 + 柔和投影，悬停加深），选中态用蓝色浅底 + 细描边 + 光环代替整行填色；栏头检索框吸顶并加毛玻璃模糊（`backdrop-blur`），聚焦态带蓝色光环；暗色下选中行加深色描边/底，辨识度足够
  - **左栏选择区**：「章节 | 来源」标签页改为**分段控件**（灰底圆角槽 + 白色浮起选中块），区块标题（题型/难度/知识点）改为小字距加宽的中灰标签，输入框统一圆角 + 聚焦光环
  - **模块导航**：选中模块项从方角块改为**圆角 + 柔和投影 + 顶部 1px 高光**，导航栏底色略降透明融入整体
  - **题库维护工具条**：新建题目 / 重新扫描 / 相似题索引 / 版本历史 四个按钮统一为白底发丝边框 + 柔影的胶囊按钮
  - **全局**：滚动条统一变细、选区文字淡蓝色高亮、顶栏毛玻璃（半透明深底 + 模糊 + 1px 顶部高光）
  - 暗色映射补齐本次新增的所有透明度变体类（`bg-stone-50/40`、`border-stone-200/80`、`bg-blue-50/70`、`ring-blue-100`、`border-blue-800` 等）
- **验证**：core 65 测试全过、`cargo check --workspace`、`tsc -b`、`vite build` 通过；mock 后端无头截图逐面核验（亮色/暗色：卡片列表、分段标签页、发丝分割线与独立滚动的答案区、选中高亮）

### v0.12.3
- **题目列表的章节标签加深加底**：行首所属章节从浅灰无底色文字改为「深一档文字色 + 浅灰圆角底」的小徽章（悬停显示完整章节路径），暗色主题下走既有的 stone 反色映射，观感一致

### v0.12.2
- **题目列表右下角标注题目编号**：每行预览右下角显示题号前 8 位（等宽小字，与详情页头部徽标同款取法），悬停显示完整编号；行容器加相对定位，不影响原有渐隐截断

### v0.12.1
- **左栏选择区新增「来源」标签页**：章节区块顶部改为「章节 | 来源」两个标签页；来源页列出全部来源（含持题数，降序）+「（未填来源）」分组（总数 − 已知来源合计），点选即筛选中栏题目（与章节/题型/难度/知识点/搜索叠加），再点取消，选中后可一键「清除」
  - 后端：`SearchFilter` 新增 `source` 字段（空串哨兵 = 未填来源 → `IS NULL`）；`VaultStats` 新增 `sources` 聚合（非空来源按持题数降序）
  - 附 core 测试（聚合排序、按来源筛选、空串哨兵、不筛选 = 全部），65 个测试全过；`cargo check --workspace`、`tsc -b`、`vite build` 通过；mock 后端截图验证选中来源后列表正确过滤

### v0.12.0 — 大改版：模块导航布局 + 暗色主题
- **新整体布局**：顶栏（左 = 应用图标 + 名称；中 = 题库路径与全局提示；右 = 设置、切换题库按钮）→ 下方左栏为**功能模块导航**（题库管理 / 导入题目 / 待入库 / 智能组卷），右栏为**内容区**；左栏永远不消失，随时切换模块，选中模块高亮，当前模块记忆在 localStorage
  - 每个模块图标 + 文字；**紧凑模式**（设置中开启）只显示图标、悬停看提示
  - 「待入库」图标带待确认数量角标；「导入题目」图标在后台导入时显示转圈/暂停标记
- **题库管理**：内容区顶部新增题库维护工具条（新建题目 / 重新扫描 / 相似题索引 / 版本历史 Git），下方保持三栏——左 = 目录树 + 题型/难度 + 知识点标签（选择区），中 = 题目列表（排序/勾选/批量修改/拖拽到目录），右 = 题目详情与编辑（含新建题目编辑器）；原顶栏各入口按钮全部按逻辑位置落位
- **导入题目**：原导入工作台独立成模块（原「AI 导入」页签）；切到其他模块导入在**后台继续**，底部迷你进度条（已用时/预计还需）点击即跳回导入模块
- **待入库**：原「待确认队列」页签独立成模块，界面与交互不变（收入题库 / 丢弃 / 预览 / 相似度检测与排序）
- **智能组卷**：维持现状（组卷面板对话框）
- **暗色主题**：设置新增「外观」——亮色 / 暗色 / **跟随系统**（macOS 系统外观变化实时响应）；暗色下对现有 stone 浅色界面做反色映射（`html.dark` + 工具类覆盖），组件代码零改动；Markdown 正文、代码块、表单控件均已适配
- **实现**：新增 `lib/theme.ts`（主题/紧凑模式，localStorage）、`components/NavRail.tsx`（模块导航）、`components/ImportView.tsx`、`components/InboxView.tsx`（由原 ImportDialog 拆分，后者删除）；App.tsx 重构为「顶栏 + 导航栏 + 模块内容区」骨架
- 验证：`tsc -b`、`vite build` 通过；mock 后端截图逐项检查（题库三栏、导入、待入库、紧凑模式、暗色主题）；Rust 侧未改动（v0.11.1 已验证 cargo check workspace + 64 测试全过）

### v0.11.1
- **修复 Mac 编译错误**（`src-tauri/src/commands.rs:635`）：v0.11.0 把 `SearchFilter.knowledge` 从 `Option<String>` 改为 `Vec<String>`，但 `exam_compose` 命令里构造全量筛选的调用点仍写 `knowledge: None`，导致 E0308 类型不匹配、整个 app 编译失败。改为 `Vec::new()`（组卷本来就不按知识点过滤）。沙盒 `cargo check --workspace` + 64 个 core 测试 + `tsc -b` + `vite build` 全部通过

### v0.11.0
- **左栏知识点标签云**：左栏底部新增「知识点标签」区块，汇总全库 frontmatter knowledge 去重计数（按持题数降序），小字号圆角标签 + 持题数
  - **点选多选**：点击加入筛选（选中变深底白字），再点取消；多选为并集（命中任一标签即列出）；与章节/题型/难度/搜索词叠加过滤
  - **一键撤销**：选中后标题栏出现「清除 ×N」按钮，一次清空全部知识点选择
  - 列表自身可滚动（max-h-44），显示不下滚动浏览；题目增删后自动刷新
  - 原「知识点」输入框保留，回车把输入词加入同一多选集合
  - 后端：`SearchFilter.knowledge` 由单值改为数组（任一命中），新增 `knowledge_tags` 聚合命令；附测试（聚合排序、多选并集、单选、空=不限），quizvault-core 64 个测试全过

### v0.10.12
- **章节栏按钮图标化**：「全展开/全折叠」「＋目录」两个文字按钮改为与排序按钮同风格的图标（双箭头展开/折叠、文件夹加号），悬停提示不变

### v0.10.11
- **导入分段阶段容错机制**（97 页转写完成后仅因 LLM 分段输出不合法而整个导入作废，太可惜）：
  - **JSON 解析四级容错**：直接解析 → 去 ```` ``` ```` 围栏 → 截取第一个括号配平的 JSON 值（吃掉尾部解释文字/第二个围栏，修复 "trailing characters" 类错误）→ 放弃。字符串内的括号按转义状态处理，不会误截
  - **分段规则兜底**：LLM 分段失败或输出无法消化时，自动按行首题号标记（`第3题`/`3、`/`3.`/`【3】`/`[3]`、LaTeX 的 `\section`/`\begin{problem}` 等）切分，转写成果不作废；兜底时进度条标注来源，错误列表记录"已按题号规则兜底"便于事后核查
  - 结构化阶段本来就是单题失败跳过，现在全流程只剩"模型服务完全不可用"才会中断导入
  - 附 8 个新测试（围栏+尾缀、字符串内括号、题号变体、页标头等），quizvault-core 63 个测试全过

### v0.10.10
- **修复题目列表里整段公式显示为原始 `$...$` 文本**：查明是索引层 `list_body` 的硬截断——列表预览取正文前 400 字符（截到「## 答案」之前），截断点正好切在某道 `$...$` 公式中间、把闭 `$` 切掉时，剩余 `$` 数为奇数，remark-math 配对失败，整段公式退回原文显示（详情页读全文不受影响，所以详情正常、只有列表露馅）。修复：截断后 `$` 数为奇数时，自动回退到最后一个未配对 `$` 之前，把半截公式连同其开 `$` 一并丢弃（预览底部本就有渐隐截断，观感不变）。附回归测试

### v0.10.9
- **`\neq` 修复升级（渲染层根治）**：v0.10.8 把 `\neq` 换成字面 `≠` 没修好——查明 KaTeX 0.19 对 `\neq`/`\ne` **和字面 `≠` 走同一条 `\html@mathml` 路径**，HTML 分支都是「私有区斜杠字形 U+E020 放 `.rlap` 零宽盒里叠到等号上」的复合结构；该叠加在 Chromium 上斜杠完全不可见（只见等号），在 macOS WKWebView 上斜杠被挤到等号左边（用户看到「/ =」）。根治：自写 rehype-katex 等价插件 `rehypeKatexQv`，渲染出的 HTML 串里把这个确定性的复合结构**折叠回单字形 `≠`**（KaTeX_Main 字体本身含 ≠），任何输入路径（`\neq`、`\ne`、字面 `≠`、OCR 残骸 `/=`）都覆盖；端到端管线 + 截图验证通过
- **设置对话框显示版本号**：标题栏显示当前版本（如 v0.10.9），便于确认本地跑的是不是最新构建
- **落单 `$...$` 公式兜底渲染**：新增 remark 插件 `remarkRescueDollarMath`——remark-math 的 `$` 配对规则很严格（定界符后不能跟空格、内部不能有空行等），AI 转写/OCR 的公式踩一条就整段退回纯文本（题目列表里出现大段未渲染的 `$...$`）。现在在纯文本节点里二次扫描：成对的 `$...$` 且内容含 LaTeX 命令（`\command`）时就地转交 KaTeX 渲染；价格类文本（`$5到$10`，无反斜杠）不碰
- 新增运行时依赖：hast-util-from-html-isomorphic、hast-util-to-text、unist-util-visit-parents（自写 rehype 插件所需，`npm install` 即可）

### v0.10.8
- **修复 `\neq` 渲染成「斜杠 + 等号」**：查明 KaTeX 0.19 的 `\neq`/`\ne` 在 HTML 分支是 `\html@mathml{\not=}{…}` 组合实现——斜杠放在零宽 `.rlap` 盒里叠加到等号上；该定位在 macOS WKWebView 上失效，斜杠独立占宽把等号挤开（沙盒 Chromium 无法复现，属 WebKit 排版差异）。修复：Markdown 数学节点规范化时把 `\neq`/`\ne`/`\not=` 统一替换为字面 `≠`（KaTeX_Main 单字形，KaTeX 支持 unicode 数学符号输入，无任何叠加定位）；顺带把 OCR 残骸 `/=`（独立成符上下文）、`<=`/`>=` 纠偏为 `≠`/`\le`/`\ge`。正渲染与 MathML 输出均验证正常

### v0.10.7
- **修复 cases/aligned 多行公式行重叠**：沙盒 Chromium 复现确认两个叠加原因——(1) KaTeX 多行环境（cases/aligned 等）行距只按内容高度排，分数高的行在 13-15px 字号下像素取整吃掉间隙；(2) v0.9.3 的 .mfrac transform 修复让分数视觉盒向下逃逸 3px，加剧与下一行的碰撞。CSS 改不了 KaTeX 内部行偏移（JS 算好的固定值），改为在 Markdown 渲染管线注入真实行距：`loosenArrayRows` 给 cases/align/aligned/gathered/array/matrix 家族环境的裸 `\\` 行分隔符注入 `\\[0.7em]`（KaTeX 支持的可选行距，vlist 会吸收），与 transform 修复配套（0.7em 经 13px/15px 两档截图扫参验证：吸收 3px 逃逸后仍有清晰间隙）。已带 `\\[6pt]` 的不重复注入；transform 修复保留（13px 下分数线与分子的间隙仍靠它）

### v0.10.6
- **相似题推荐直接展开题目预览**：点「相似题」后，每道相似题以卡片呈现——头部显示相似度百分比（≥80% 红 / ≥60% 琥珀）、所在章节、题型、难度，正文直接在下方渲染（公式完整、超高渐隐截断），无需逐题点开即可逐条比对；点卡片头部仍跳转打开该题

### v0.10.5
- **删除题目必须先确认**：新增应用内确认对话框 ConfirmDialog（Tauri 的 WKWebView 里 `window.confirm` 不弹窗直接放行，这就是之前点删除秒删的原因）；题目视图点「删除」弹出确认框（红色删除键，ESC/点遮罩取消），确认后才会删
- **待确认队列：一键并排比对相似题**
  - 「与题库相似 N%」徽标（手动检测相似度 ≥50% 时）变为可点击，点击即并排展示新题与题库中最相似题的完整正文（此前只有悬停摘要）
  - 导入时标出的「疑似重复 N%」徽标同样可点击对比
  - 匹配来源：优先导入时查重的 `duplicate_of`（≥80%），否则用手动检测的 `match_id`（≥50%）；对比头部显示相似度百分比与匹配题所在章节
- 新增可复用组件 `ConfirmDialog`，后续其他破坏性操作（如章节删除）可逐步迁移

### v0.10.4
- **导入耗时预估**：导入进行中，进度卡片右上角实时显示「已用时 X · 预计还需 Y」（每秒刷新）；底部迷你进度条（导入界面收起时）同样显示预计剩余时间
  - 算法：按各阶段经验权重（转写 45%、结构化 25%、筛选 12%、查重 10%、分段 5%、拆页 3%）把当前阶段进度折算成整体进度，用「已用时 ÷ 进度分数」外推总时长；运行满 15 秒且进度 ≥3% 才出数，避免起步极端值
  - 暂停期间不计入耗时（恢复时自动扣除暂停时长）；导入完成后状态行显示本次总用时
  - 预估为参考值：LLM 速度随服务商负载波动，越到后期越准

### v0.10.3
- **Embedding 报错提示按服务商定制**：不再一律提示「DeepSeek 没有 embedding 接口」——DeepSeek 地址仍提示另配接口；智谱地址提示「账户余额/资源包不足，请到 open.bigmodel.cn 控制台充值或领取资源包」；其余 429 提示限流重试；其他错误提示检查模型名与余额。依据：智谱对 embedding 欠费返回 429 + code 1113「余额不足或无可用资源包」

### v0.10.2
- **批量修改 frontmatter**：题目列表勾选题目（复选框现与组卷共用选择集，悬停提示已更新）后，栏头出现「批量修改」按钮，打开对话框可统一修改：
  - **题目来源**：设置为固定选项/常用来源/自填（下拉联想 + datalist），或一键清空；设为新的自定义来源会自动记入常用来源列表
  - **难度**：统一设为 1-5 星，或清空
  - **题型**：设为既有题型（下拉联想）或自填，或清空
  - **去除分值信息**：清掉 frontmatter 的 score 字段，并复用导入管线的 `strip_leading_score` 剥掉正文开头的「（本题 5 分）」「(5 points)」等标记
  - 每项操作独立勾选才生效；只回写真正变化的文件（updated 日期随之刷新），完成后提示实际改动题数
- **列表头部新增「全选/清除」**：一键勾选当前全部检索结果或清空选择，配合批量修改/组卷使用
- 实现：`Vault::batch_edit`（core，逐题读改回写 + 重建索引，章节搬移仍归拖放/章节命令管），专项测试覆盖 设置/清除/去分值/无变化不计数/非法难度报错

### v0.10.1
- **来源标签颜色调浅**：题目列表的来源徽标改为浅蓝底淡蓝字（sky 50/500），在目录徽标旁更协调不抢眼
- **Embedding 接口独立配置**（修复「相似索引失败：404」）：DeepSeek 等服务商**没有** embedding 接口（DeepSeek 只有 deepseek-flash / deepseek-v4-pro 两个对话模型），把 OpenAI 的 text-embedding-3-small 配在 DeepSeek 地址上必然 404。设置里新增「Embedding 接口地址」「Embedding API Key」两个可选项——填一个提供 embedding 的 OpenAI 兼容服务商（如 OpenAI 官方 `https://api.openai.com/v1` 或 SiliconFlow 等），留空则回退到 Base URL/主 Key；结构化/视觉转写继续用 DeepSeek 不受影响
- 错误提示更明确：embedding 请求失败时会说明该服务商可能没有 embedding 接口，并提示去设置里单独配置

### v0.10.0
- **本地 git 版本记录**（大版本）：vault 打开时自动 `git init`（`.qb/` 元数据写入 .gitignore 不进版本库），每次导入结束自动提交（信息如「导入 58 题（128 页，来源：教科书）」，中断也会提交已有成果），也可随时手动「记录当前状态」
- **版本历史对话框**（顶栏 git 分支图标）：类 GitHub 的横向分支图（SVG 绘制，支持合并提交的双父连线与多轨道并行），每条提交显示说明/时间/哈希，点击「恢复」硬重置到该版本（之后的提交仍留在历史里可再恢复；恢复后自动重建索引）
- **Fork**：一键把当前题库本地克隆到任意目录（含完整提交历史），自动注册进题库切换列表，可立即切换使用
- **合并仓库**：选择另一个已注册题库（通常是自己的 fork）合并进当前题库——标准三方合并，改不同文件自动干净合并并生成双父合并提交；同文件冲突时列出冲突文件不做任何改动，也可选「优先当前/优先对方」策略直接取舍；合并后自动重建索引
- 实现：Rust 端 git2（纯本地对象库，无网络依赖），4 个专项测试覆盖 提交/历史/恢复/fork/干净合并/冲突与取舍/同源空合并

### v0.9.13
- **来源记忆**：导入时「其它」里自填的来源自动记住（存应用设置，去重置前、上限 50 条，内置选项不记）；下次导入选「其它」时，输入框带自动补全，下方出现「用过的来源」快捷标签，点击即填入

### v0.9.12
- **列表显示题目来源**：习题列表每行显示来源徽章（蓝色，过长省略号截断，悬浮看全文），与题型/难度/分数同行
- **按来源排序**：列表头部排序按钮区新增来源按钮（书本图标，升序/降序切换），未填来源的题沉底
- **导入自动去除分数标注**：AI 导入的题正文前导的 `（20分）`、`(10 points)`、`【满分 20 分】`、`满分20分` 等标注连同括号一起剥掉（分数仍在 frontmatter 的 score 字段，列表照常显示「N 分」）；支持全角数字/小数、markdown 加粗包裹、`(20分) * ` 列表符号残留
- **粘贴图片导入**：AI 导入页可直接 ⌘V 粘贴剪贴板截图（支持一次多页，纯文本粘贴不受影响），图片来源、智能筛选、本书目录等选项与文件导入一致；临时图片写入 vault 的 `.qb/paste/` 并在导入结束后自动清理

### v0.9.11
- **待确认队列相似度检测**：队列顶部新增「检测相似度」按钮，为每道待导入题目计算与题库现有题目的最佳相似度（后台线程 + 独立数据库连接，不影响其他操作），每题显示「与题库相似 N%」徽章——红色 ≥80% 疑似重复、琥珀 ≥60% 可能相关，悬浮可看到题库中最相似题的章节与正文摘录
- **按相似度排序**：检测完成后出现「按相似度排序」按钮，三态切换：原顺序 → 最相似在前（↓）→ 最相似在后（↑），未检测出分数的题排在最后

### v0.9.10
- **相似索引后台化**：点击「相似题索引」后立即返回，计算在独立后台线程 + 第二条数据库连接中进行，期间搜索、编辑、导入等其他操作完全不受影响；主界面锁只在启动时短暂持有以读取索引路径
- 进行中重复点击会被忽略，进度仍走顶栏进度条，结束后通过 `embed-done` 事件提示「已为 N 道题建立相似索引」；数据库连接统一加 `busy_timeout=5s`，两条并发连接不再互相报 database is locked

### v0.9.9
- **相似题索引进度提示**：点「相似题索引」后顶栏提示条不再是一句静态文字——显示进度条和已计算题数（如 128/450）。后端每批（32 题）embed 完通过 `embed-progress` 事件推送，前端顶栏实时渲染；全部算完提示"已为 N 道题建立相似索引"，无需索引时立即提示

### v0.9.8
- **导入时题目来源必填**：AI 导入页新增「题目来源 *」选项——教科书 / 习题集 / 网络资源 / 自拟题目 / 其它（选「其它」展开输入框手写内容，如"2024 秋季期中试卷"）。未选来源时「开始导入」按钮禁用（悬停提示），点按也会拦下并提示。来源整批统一写入每道题的 frontmatter `source:` 字段（题库索引、详情页、编辑器里都能看到/修改）；实现上 `import_start` 新增 `source` 参数，`PendingDraft` 贯穿到 `question.md` 的 meta，LaTeX 源码导入同样生效

### v0.9.7
- **全文搜索框移到习题列表栏**：左侧栏顶部不再放搜索框，习题列表栏新增吸顶头部——上面是全文检索输入框（行为不变：250ms 防抖增量检索），下面是排序按钮行（左侧显示命中题数）
- **习题列表排序**：新增按添加日期、按难度排序，加上原有的更新日期共三个排序键，全部用图标按钮（时钟=更新、日历=添加、星星=难度），升序/降序是不同图标（右侧小箭头向上/向下）；点激活的图标切换方向，点其他图标换排序键；未填日期/难度的题始终沉底；默认仍是更新日期降序
- **目录树名称排序改图标**：「名称↑/名称↓」文字按钮换成 A→Z / Z→A 图标（右侧箭头标明方向），悬停提示当前方向
- **实现**：`SearchFilter` 新增 `sort`/`sort_asc` 字段（后端 ORDER BY 白名单拼接，无注入面）；新增 8 个排序图标；db 层新增排序测试（添加日期升/降序、难度升/降序）

### v0.9.6
- **修复：分子/分母与分数线重叠 + 上下标过大**。v0.9.2 把分数线下移 2px 只加了上侧间隙，分母一侧反而更挤（截图中 `u=x₁x₂x₃/(a+x₁)…` 分子下标贴线、分母顶线）。改为 transform 平移三行：分数线 +1.5px、分母行 +3px，上下间隙各 +1.5px 对称留出（分数行是 height:0 的相对定位盒，transform 互不干扰，与字号、屏幕缩放无关）；上下标 0.7em → 0.62em（只作用于带 mtight 的脚本内容，不影响正文里的 `\footnotesize` 等用户字号命令）。浏览器截图验证：详情 15px 与列表 13px 下双侧间隙干净，嵌套分数不受影响

### v0.9.5
- **去掉多选后的合并操作**：勾选多个目录后不再出现「合并选中的 N 个目录…」按钮（截图显示勾选 58 个目录时该按钮占据栏首，有误触风险）；右键菜单的「合并到…」也只在单选时出现，且只作用于右键的那一个目录。目录拖拽合并（拖到同级目录上 2 秒）不受影响

### v0.9.4
- **文件夹增量搜索**：章节区新增「过滤目录」输入框，输入即筛选——只显示命中目录及其祖先路径（自动展开露出命中项），命中文字琥珀色高亮；清空即恢复整棵树。目录多时不必再滚动查找
- **多选目录列题确认增强**：关键词全文搜索（顶部输入框，250ms 防抖增量检索）与「选中多个文件夹 → 列出这些文件夹（含全部子文件夹）中的题目」此前已实现（复选框多选 + 后端前缀匹配）；本版补了回归测试锁定该行为（多选并集、父子同选不重复、关键词×目录交集），并新增 **⌘/Ctrl+单击目录名 = 加入/移出多选**（与复选框同规则：选目录即含其全部下级），章节区操作提示移到悬停 tooltip，栏头不再挤行
- **实现**：`Sidebar` 新增 `chQuery` 树过滤状态（`filterChapterTree` 保留命中子树与祖先链）；`clickChapter` 支持修饰键多选；`db.rs` 测试补充多选/交集/去重断言

### v0.9.3
- **导入支持暂停/恢复**：AI 导入状态行新增暂停键，点 ⏸ 后管线停在当前页/题（正在转写的页会自然完成，不会半截丢弃），状态行和底部进度条显示「已暂停」、扫描动画冻结；点 ▶ 从暂停处继续。暂停/等待完全在前端发起，不需要重新扫描已完成的部分
- **导入状态行改为图标按钮**：「后台继续」「中断」文字按钮与新增的「暂停/恢复」统一改为图标按钮（悬停均有功能说明）。中断仍保留确认弹窗；暂停中也可点中断（会先解除暂停让管线看到中断信号），中断前的成果照旧保留在待确认队列
- **实现**：`AppState` 新增 `import_pause: Arc<AtomicBool>`；`pipeline` 新增 `wait_if_paused`（暂停置位时每 100ms 轮询，暂停中仍可被中断），在筛选批循环、转写派发、分段/结构化逐题循环、查重前等全部既有检查点等待；`import_cancel` 现在同时清除暂停标志；新增 `import_pause` / `import_resume` 两个命令；前端 `importJob` store 记录暂停状态，导入工作台与底部迷你进度条同步显示

### v0.9.2
- **修复：公式字体过大 + 分数线上标仍重叠**。v0.8.3 用「公式最小 20px」规避上标贴分数线，公式明显变大且在你机器上未根治。改为对症修复：分数线像素级下移 2px（`.frac-line { margin-top: 2px }`）——间隙变成「原间隙 + 2px」，与字号无关，任何屏幕缩放比例下都保留可见间隙；公式字号恢复自然大小（列表 13px、详情 1.21em），不再被强制放大

### v0.9.1
- **功能按钮移到顶栏，图标代替文字**：左侧栏底部的「导入题目 / 待确认 / 组卷 / 重新扫描 / 相似题索引 / 设置」六个文字按钮全部移到顶部栏右侧，改为描边图标按钮（鼠标悬停显示功能说明）。待确认带琥珀色数字角标（>99 显示 99+），重新扫描在扫描中图标旋转，切换题库保留文字并配图标。侧栏因此少了底部按钮区，筛选区更紧凑

### v0.9.0
- **新建题目**：顶部栏新增「＋ 新建题目」按钮，打开编辑器手写一道题。正文用 Markdown + LaTeX（`$…$` 行内、`$$…$$` 独立公式），答案写在 `## 答案` 小节；可同时填写题型、难度（1–5）、分值、知识点（≤5）、关键词（≤5）、来源。章节只能从既有章节里选（左侧只勾了一个章节时自动预选它），与拖拽归类同一套「不新增章节」规则，留空归未分类。保存后题目立即入库并出现在列表中
- **编辑题目**：题目详情的「编辑」按钮改为打开完整编辑器（原来只有正文/章节/难度/知识点四个字段的内嵌小编辑已替换）。可改全部标签字段，正文可手写修改 LaTeX 源码，并新增「预览渲染」按钮——编辑与渲染效果一键切换，保存前即可确认公式无误
- **章节变更即搬移**：在编辑器里改章节后，题目文件夹会随之移动到对应目录（原来是只改字段不动文件夹，两者会脱节）；同样只允许移入既有章节
- **实现**：新增 `question_create` 命令（UUIDv7 id、写 `questions/<章节>/<id>/question.md`、入库）；`update_question` 在章节变化时先走 `set_questions_chapter` 搬移再回写全文；前端新增 `QuestionEditor` 组件，新建/编辑共用

### v0.8.3
- **修复：LaTeX 渲染符号重叠**（如 `\frac{1}{2^2}` 分母的上标"2"贴上分数线）。这是 KaTeX 上游已知问题（KaTeX issue #41）：公式排版全部用 em 相对定位，字号小于约 20px 时，浏览器把偏移量取整到物理像素的过程中会吃掉上标与分数线之间本就极小的间隙，且应用此前还把 lite 模式公式压到 1em（13px，重叠更严重）。现改为：题目列表（.qv-md-lite）与题目详情（.qv-md）中的公式限定最小渲染字号 `max(1.21em, 20px)`——正文小字号时公式以 20px 显示保证间隙，大字号容器仍按 1.21em 随文缩放；公式只会略微变大，不再与分数线相触

### v0.8.2
- **三栏宽度可拖拽调整**：章节侧栏与题目列表之间、题目列表与题目详情之间各有一条竖向分隔条，按住左右拖动即调栏宽（悬停高亮蓝色）。侧栏 180–400px、列表 240–600px，宽度记忆在本地，重启不变；题目详情栏始终自动占满剩余空间

### v0.8.1
- **按目录整本导入（章节白名单）**：导入页新增「本书目录」框——把书上的目录结构抄进去（每行一个章节路径，多级用 / 分隔，如 `一、多元函数微分学/泰勒公式`），也可以点「从题库填入」在现有章节基础上改。提供目录后：
  - 章节树立即出现这些目录（预建空目录），导入过程中心里始终有数
  - 结构化提示词注入白名单，AI **只能**把题目归入这些既有章节，不许自由发挥造新章节名
  - 后端再兜底校正：精确匹配 → 末级主题名补全（"偏导数" → "多元函数微分学/偏导数"）→ 包含匹配（去书名号等杂质）；都不中则归未分类，配合拖拽归类兜底
  - 扫描件与 LaTeX 源码两种导入方式都支持；留空则维持原有行为

### v0.8.0
- **导入可视化**：转写阶段显示刚完成页的缩略图，页面上有一条蓝色扫描光带来回扫动；结构化阶段在下方显示"正在处理：〈该题开头 120 字〉"；全程有分阶段进度条（拆页/筛选/转写/分段/结构化/查重）
- **中断导入**：导入状态栏新增「中断」按钮，确认后后端在页/题粒度上尽快停止（正在进行的页转写会跑完当前页）；中断前的成果全部保留在待确认队列，界面按"已中断"（琥珀色）提示，不算失败
- **后台导入**：状态栏新增「后台继续」按钮——收起导入界面，任务照常运行，底部中央出现迷你进度条（阶段 + 页码/题号 + 进度条）；点击进度条随时调回导入工作台查看完整画面。任务结束后面包屑显示"导入完成：N 题待确认 / 已中断 / 失败"，可点 ✕ 不再提示
- **实现**：后端 `ImportProgress` 新增 `page_image`（720px 缩略图 data URL）与 `snippet` 字段；中断通过共享 `AtomicBool` 信号贯穿拆页/筛选/转写/分段/结构化各环节；前端新增全局导入任务 store（`lib/importJob.ts`），导入界面关闭后状态不丢

### v0.7.12
- **题目列表固定行高**：每个条目正文统一为 5 行文字的高度（13px × 1.375 行距），超出部分裁掉并在底部渐隐提示截断——条目完全等高，长题短题视觉对齐，扫题时不再忽高忽低

### v0.7.11
- **修复：按名称排序时中文数字顺序不对**。之前按拼音排，"一"(yi) 落到"五"(wu) 后面。现在名称开头有数字（阿拉伯数字、`第N章`、中文数字一~亿，支持 十/百/千 组合如 十二、一百零五）先按数值排，再退回拼音排序
- **文件夹开合图标**：展开/折叠不再用小三角——所有目录用文件夹图标表示，开口为展开、闭口为折叠（无下级目录恒为闭口），点击图标即可开合，层级一眼可辨
- **一键折叠/展开**：章节标题栏新增「全折叠 / 全展开」按钮，一键开合全部一级目录（只要还有一个展开就先全部折叠）
- **修复：题目列表行高不一致**。`$$...$$` 独立公式是块级元素，不参与 line-clamp 的行数统计，含独立公式的题会"漏出"截断变高。lite 模式下 display 公式改为随文内联排版，并给行高加上限兜底

### v0.7.10
- **章节列表按名称排序**：章节标题栏新增「名称↑/↓」开关，升序/降序一键切换（中文按拼音排序），每级目录都生效；选择记忆在本地，重启不变
- **一级目录文件夹图标**：每个一级章节前面显示文件夹图标，层级一眼可辨

### v0.7.9
- **修复：部分题目公式渲染成原始 LaTeX 代码**。AI 转写输出的公式定界符不统一：有的用 `$...$`（能渲染），有的用 LaTeX 原生 `\(...\)` / `\[...\]`（remark-math 不认，直接当普通文字显示）。现在渲染入口先做定界符归一化——按配对把 `\(...\)` 换成 `$...$`、`\[...\]` 换成 `$$...$$`，无法配对的定界符原样保留。题库列表、题目详情、导入确认页、组卷预览所有渲染处一并生效，旧数据无需重导

### v0.7.8
- **题目拖入章节**：题目列表中按住一行拖到左侧章节树——停在目录行中部 2 秒，题目存入该章节；停在某行的上/下边缘（出现横线，宽度随进度增长）2 秒，题目存入该条目所在的父级目录（顶层条目之间 = 未分类）。拖已勾选的行会把全部勾选题一起移动；拖未勾选的行只移动这一道。只许移入已存在的章节，不会新增章节（目标不存在会被后端拒绝并提示）
- **章节目录任意移动**：目录不仅可以放到另一目录上（中部 2 秒：同级合并、异级变子目录），还可以停在目标行的上/下边缘 2 秒，把目录移到该条目所在的父级（同一级目录）——横线就是插入位置
- **拖拽引擎重构**：题目列表与章节树共用一套鼠标拖拽总线（`lib/dndBus.ts`），前/中/后三种落点统一由行内纵向位置（<35% / >65%）判定，横线指示 + 2 秒停留执行的交互保持一致；拖拽结束后的幽灵点击统一抑制

### v0.7.7
- **修复：分段结果解析失败（invalid type: map, expected a sequence）**。模型返回的 JSON 形态多变，解析器现在宽容处理：顶层数组之外，兼容 `{"questions"/"segments"/"items"/"results"/"result"/"data"/"题目": [...]}` 等各种包壳（含双重包裹）、单题对象（漏了数组包裹）、以序号为键的 map；`text` 字段支持 `content`/`markdown`/`body` 别名，`no` 缺省为 0。结构化阶段同样加了包壳剥离（`{"result": {...}}` 等）。解析仍失败时，错误信息会附上模型返回的前 200 字符，方便定位

### v0.7.6
- **导入工作台改为内嵌面板**：「导入题目 / 待确认队列」不再是悬浮弹窗，而是占据主内容区的工作台（左侧章节栏保留）。彻底告别 macOS 弹窗的焦点与幽灵点击问题——选文件、切窗口、来回点都不会再把它弄消失。✕ 返回按钮或 ESC 切回题库视图

### v0.7.5
- **修复：选择文件后导入对话框仍会被关掉**。根因是 macOS 的一个怪癖——原生文件面板关闭时会向光标位置补发一次"幽灵点击"，落在遮罩上触发了关闭。现在只有"按下和抬起都发生在遮罩上"的点击才关闭对话框，幽灵点击（只有抬起、没有按下）被忽略。导入 / 组卷 / 设置三个弹窗统一应用此防护

### v0.7.4
- **修复：选择文件后导入对话框消失**。v0.7.3 新增的"窗口失焦自动关闭"与 macOS 原生文件面板冲突——面板一打开主窗口就失焦，对话框被误关。已撤掉失焦关闭，保留 ESC / 点遮罩 / ✕ 三种关闭方式

### v0.7.3
- **章节拖拽重写为鼠标事件实现**：macOS 的 WKWebView 对 HTML5 drag-and-drop 支持不可靠，导致 v0.7.1 的拖拽合并/移位无反应。改为 mousedown/mousemove/mouseup 自实现后行为确定：
  - 按住目录行拖动（5px 阈值区分点击），光标旁有悬浮提示，目标行琥珀色高亮 + 进度条走满 2 秒执行
  - 同级目录 → 合并（名随目标）；异级目录 → 移动为其子目录（名不变）；提前松手或拖出列表即取消
  - 层级按路径段数判断（修复了根目录 depth 计算错误导致的合并/移位行为错位）
  - 拖完回到原按钮上补发的 click 会被抑制，不会误触发单选
- **导入对话框关闭方式**：新增 ESC 关闭、窗口失焦自动关闭（导入进行中除外，避免打断任务）；原有遮罩点击与 ✕ 按钮保留

### v0.7.2
- **待确认队列打磨**：
  - **前导题号识别增强**：新覆盖 Markdown 加粗/斜体包裹（`**3.** 设函数`）、Markdown 标题（`### 3. 求解`）、方括号题号（`【3】`/`〔3〕`/`［3］`）、冒号分隔（`3：设函数`）、全角数字（`３．`/`第３题`）、题号独占一行（`3.\n设函数…`）等形态；小数（`1.5`）与时间（`12:30`）仍不误剥，且始终只剥开头一个序号，不动正文里的小问编号。旧批次队列列表展示时也会统一剥掉题号（入库文件内容不受影响）
  - 列表每题正文由 2 行改为**最多 4 行**（line-clamp-4）
  - 题目之间改为**卡片式留白**（圆角边框 + 间距），替换原先的分隔线
  - 公式在列表中照常以 KaTeX 渲染（lite 模式）

### v0.7.1
- **章节目录拖拽**（解决同名目录按名字选目标有歧义的问题）：
  - 把目录 B **拖到同级目录 A 上停留约 2 秒**（目标行出现琥珀色进度条）→ 两目录合并，**目录名跟随 A**，B 名下题目（含下级）全部并入；拖到一半移开或提前松手即取消
  - 把目录（如二级主题）**拖到其他层级的目录上**停留 2 秒 → 移动为其子目录，目录名不变（`多元函数微分学/偏导数` 拖到 `积分学` 上 → `积分学/偏导数`）
  - 不能拖到自己和自己的下级上；目标为折叠目录时自动展开；目录树有同名目录时以指针指向的节点为准，不再依赖名字匹配
  - v0.7.0 的右键菜单（重命名/合并到…/删除空目录）保留，作为拖拽之外的补充方式

### v0.7.0
- **章节目录管理**（右键章节树节点）：
  - **重命名**：目录及其全部下级的题目一起改名——每题 frontmatter 的 `chapter` 字段、磁盘上的题目文件夹、检索索引三处同步更新，搬空的旧目录自动清理
  - **合并**：把多个目录（复选后点"合并选中"，或右键"合并到…"）并入一个目标目录，名下题目（含全部下级）随之搬入；比目标多级的目录保留末级主题名（`A/x` 并入 `综合` → `综合/x`；`A` 并入 `综合` → `综合`）。目标可以是已有目录，也可以输入新名字（合并即建）
  - **新建目录**：章节面板右上角"＋目录"，可先搭好目录结构（支持 `/` 分层，如 `多元函数微分学/偏导数`），空目录会显示在树里，导入/确认题目时选它
  - **删除空目录**：仅对名下无题的目录可用；有题目的目录拒绝删除
  - 目录操作完成后自动刷新章节树；进行中的章节筛选会清空以避免引用旧目录名

### v0.6.0
- **书籍导入效率三件套**（300 页书、习题占比 <1/5 的场景）：
  - **页码范围**：导入对话框可填 `128-141, 215-228`（逗号分隔、支持横线与单页），只对习题所在的连续页段跑管线，其余直接跳过——看眼书的目录就能省 80% 费用
  - **智能筛选习题页**（默认开启）：精转写之前先把书页缩略图（压到 1000px 宽）分批送视觉模型判别"是否含练习题正文"，非习题页跳过昂贵的版面分析转写；判不准的页保守保留，筛选失败自动降级为全量转写
  - **转写并发**：云服务任务制转写改为 4 路并发（提交+轮询），300 页转写墙钟时间约降为 1/4
- 导入进度新增"筛选"阶段显示；报告与警告里会注明跳过了多少页非习题页

### v0.5.2
- **语义查重阈值可调**：设置 → 大模型区块新增"查重·自动丢弃阈值"（默认 0.92）与"查重·疑似标记阈值"（默认 0.80），导入去重的灵敏度可按 embedding 模型实际表现校准；非法值/乱序自动回落默认
- **疑似重复并排预览**：待确认队列中带"疑似重复 N%"的题，点预览后右侧面板分左右两栏——左栏新导入的题、右栏题库中匹配的那道题（标注相似度），人工确认是否收入库

### v0.5.1
- 修复编译错误：`exam_compose` 未跟上 v0.5.0 的 SearchFilter 字段改动（`chapter` → `chapters`），app crate 编译失败；顺手消除 ocr_server.rs 的 unused_assignments 警告。v0.5.0 包作废，请用本包

### v0.5.0
- **章节树**：左侧章节面板改为层级树。章节名用 `/` 分层（如 `多元函数微分学/偏导数`），导入时 AI 会按"一级章节/二级主题"填写并自动归一化（全角斜杠、多余空格）：
  - 目录可展开/折叠（箭头切换，折叠状态记忆）；
  - 单击目录名 = 单选该目录，列出其下所有题目（含全部下级）；再点一次取消；
  - 复选框 = 多选主题（选中整个子树，半选状态显示子孙中已有部分选中）；
  - 每个节点显示含下级的题目总数
- 检索接口章节过滤相应改为多选前缀匹配；已有平级章节名不受影响（无 `/` 即为一级叶子）

### v0.4.2
- **大题库性能优化**（100+ 题卡顿修复）：
  - 检索接口的列表正文由"整篇前 2000 字符"截为"答案标记之前、最多 400 字符"，传输量与每行 KaTeX 渲染量下降约 5 倍
  - 题目列表行组件 memo 化：点选/勾选只重渲染涉及的一两行，不再全表重排
  - 列表分批渲染：首批 60 行，滚动到底自动追加（检索上限仍是 500）
  - 待确认队列行同样 memo 化，接受/丢弃一题不再整表重渲染

### v0.4.1
- 左侧栏**章节列表高度可拖拽调整**（列表下方出现拖动条，80~600px，高度记忆在本地）

### v0.4.0
- **待确认队列渲染数学公式**：队列条目与预览面板复用题库的 Markdown/KaTeX 渲染（行内/行间公式、图片占位），预览改为读取完整 question.md
- **自动去掉题目前导序号**：导入时剥离开头的原始题号（`3.`、`12、`、`（2）`、`第 5 题：`等，小数与小问编号不误伤），题号由题库/组卷统一生成
- **导入语义查重（自动去重）**：结构化后为每题计算 embedding，与全库已有题目 + 本批新题比对——相似度 ≥92% 自动丢弃并在报告中记明细；80%~92% 进入待确认队列时标"疑似重复 N%"黄签，由人工确认；embedding 接口不可用时仅警告、不阻断导入。已有题目向量缺失时自动增量补算（复用相似题引擎）

### v0.3.3
- 修复 **PaddleOCR 云服务全部转写失败**（44/44 页 "500 Internal Server Error"）：官方云服务已把同步 base64 接口（paddleocr-core-service）下线，切换为任务制异步 API（`POST …/api/v2/ocr/jobs`，`Authorization: bearer <TOKEN>`，模型 PaddleOCR-VL-1.6）：提交任务 → 轮询 → 取 JSONL 结果。设置里 API_URL 现在**留空即可**（自动用官方端点），自建/企业端点才需要填（形如 `…/api/v2/ocr/jobs`）；鉴权头由 `token` 改为 `bearer`

### v0.3.2
- 修复 **vault 锁残留**：应用退出（含强退/崩溃）后，锁文件里的 pid 已死时再次打开自动接管，不再等待 24 小时；应用正常退出时主动释放锁。正常双开保护不受影响（活进程持锁仍会被拒绝）

### v0.3.1
- 默认 OCR 模式改回 **PaddleOCR 云服务**（免安装、免维护），本地 PaddleOCR 仍为设置中的可选项（隐私优先场景）

### v0.3.0
- **智能组卷**：按规则（题型 / 章节 / 难度 / 知识点 / 数量 / 每题分值）自动随机抽题，规则按顺序抽取且全局不重复；支持规则外自由补题数、"排除已在其他试卷中的题目"、同种子结果可复现的"换一批"；预览显示每题信息、总分与候选不足警告，确认后一键生成试卷并沿用现有 LaTeX/答案分离导出

### v0.2.2
- 默认 OCR 模式由云端切换为**本地 PaddleOCR**（数据不出机、零费用；约 3 GB 磁盘、纯 CPU），云服务降级为可选兜底，设置页选项顺序同步调整

### v0.2.1
- 题目列表与预览渲染 LaTeX 公式（KaTeX），列表项精简模式（行数截断 + TikZ/图片占位）

### v0.2.0（导入功能版）

已实现：

| 模块 | 内容 |
| --- | --- |
| 多题库 | Obsidian 式 vault：注册表、创建/打开/切换、进程锁 |
| 存储 | 每题一个文件夹（question.md + 图片），frontmatter 规范 |
| 检索 | SQLite FTS5 + 自研 CJK bigram 分词，中文/公式混合检索，章节/题型/难度/知识点过滤 |
| AI 导入 | 三种来源：扫描件 PDF / 图片、**LaTeX 源码**（.tex 文件或文件夹） |
| OCR 三模式 | ① PaddleOCR 官方云服务（任务制 API，只需 TOKEN，见 [aistudio PaddleOCR](https://aistudio.baidu.com/paddleocr/task)）② 本地 PaddleOCR sidecar（PP-StructureV3 / PaddleOCR-VL / PP-OCRv5，数据不出机）③ 视觉大模型 |
| 导入管线 | 拆页 → OCR 转写 → LLM 分段（记录页码）→ LLM 结构化（知识点 ≤5 / 难度 1-5 / 答案：原文优先、AI 生成标注）→ 待确认队列 → 收入题库 |
| 导入 UI | 全程状态提示（"正在进行 OCR 转写…（第 3/10 页）" 等），逐题接受/丢弃 |
| 相似题 | OpenAI 兼容 embedding + 本地余弦检索（10K 量级无需向量库） |
| 组卷导出 | 手动选题 + **智能组卷**（规则约束自动抽样，见更新日志 v0.3.0）→ 组卷方案 → ctexart 模板导出 .tex（题目模式 / 题目+答案模式），tikz 源码原样嵌入，tectonic 尽力编译 PDF |
| TikZ 预览 | 后台编译 + 内容哈希 SVG 缓存（tectonic + dvisvgm/pdftocairo） |
| 设置 | 大模型（OpenAI 兼容接口）+ OCR 模式配置，连接/服务测试 |

## 构建与运行（macOS）

前置依赖：

```bash
# 1. Xcode 命令行工具
xcode-select --install

# 2. Rust（若已装过 rustup 可跳过）
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y

# 3. Node.js 20+（brew install node）

# 4. tectonic（TikZ 渲染与 PDF 编译；首次运行需联网下载宏包）
brew install tectonic

# 5. poppler（PDF 拆页）
brew install poppler
```

开发模式：

```bash
npm install
npm run tauri dev
```

发布构建：

```bash
npm run tauri build
# 产物在 src-tauri/target/release/ 以及 dmg/bundle 目录
```

Linux / Windows 同理（Tauri 天然跨平台；Linux 需 webkit2gtk 等开发包，见 Tauri 官方文档）。

## 使用流程

1. 启动后「新建题库」：一个文件夹 = 一门课（vault），位置任意（可放 iCloud/Dropbox 目录，同步功能后续版本提供）。
2. 「设置」里完成两类配置：
   - **大模型**（OpenAI 兼容接口：OpenAI / DeepSeek / Moonshot / 本地 vLLM 等均可），用于分段、结构化、embedding；
   - **OCR 模式**（默认云端，设置里可切换）：
     - **PaddleOCR 云服务（默认）**：只需填 TOKEN（在 [aistudio PaddleOCR](https://aistudio.baidu.com/paddleocr/task) 任务页获取）；API_URL 留空即可，应用内部走官方任务制异步 API（`…/api/v2/ocr/jobs`，模型 PaddleOCR-VL-1.6）。旧同步端点已下线（一律 500）。免安装免维护。计费按页：星河社区免费 API 目前每日上限 2 万页（限时免费政策），企业级 API 按量 0.18 元/页起；
     - **本地 PaddleOCR**：数据不出机、零费用，开销约 3 GB 磁盘（Python 环境约 1 GB + 模型首次运行自动下载约 1.5–2.5 GB）、纯 CPU 可跑（文字页 1–3 秒/页、带公式页 3–8 秒/页，内存峰值 2–4 GB，建议机器 8 GB+）。使用前先在 `ocr-server/` 目录执行 `pip install -r requirements.txt`；
     - **视觉大模型**：走已配置的大模型 API（按 token 计费），无需额外 OCR 依赖。
3. 「导入题目」，三种来源：
   - **扫描件 PDF**：本地拆页 → OCR 转写；
   - **图片文件夹**：逐张 OCR 转写；
   - **LaTeX 源码**（.tex 文件或文件夹）：直接 LLM 分段与结构化，公式保留 LaTeX，`tikzpicture` 转为 ` ```tikz ` 块。
   全程有状态提示（"正在进行 OCR 转写…" 等），产物进入「待确认队列」。
4. 在队列里逐题「收入题库 / 丢弃」。入库后即可全文检索、按章节/题型/难度/知识点过滤。
5. 点「相似题索引」计算 embedding（一次即可，增量补算）；题目详情页可看相似题推荐。
6. 列表勾选题目 → 「组卷」→ 保存方案 → 导出「题目卷」或「题目+答案」LaTeX（PDF 尽力编译）。

## 题库目录结构（vault）

```text
我的题库/
├── .qb/                  应用元数据（不同步、可整体删除重建）
│   ├── index.sqlite3     派生索引（FTS5 + 向量）
│   ├── cache/tikz/       TikZ 渲染缓存（内容寻址）
│   ├── lock              进程锁
│   └── config.yaml       vault 级配置（预留）
├── questions/            题目（每题一个文件夹，文件夹名即题目 ID）
│   └── 微分中值定理/
│       └── 018f3a2c…/question.md + img1.png
├── exams/                组卷方案（.json）与导出（.tex/.pdf）
├── inbox/                AI 导入待确认队列
└── templates/            自定义 LaTeX 模板（覆盖内置，预留）
```

题目文件格式：

```markdown
---
id: 018f3a2c9b7d4e
type: 计算题
source: 高等数学（第七版）§3.2
chapter: 微分中值定理
knowledge: [罗尔定理, 拉格朗日中值定理]
difficulty: 3
score: 10
keywords: [中值定理, 证明]
has_images: false
has_tikz: false
answer_ai_generated: true
created: 2026-10-15
updated: 2026-10-15
---

题目正文（LaTeX 公式、```tikz 图、![配图](./img1.png)）

## 答案

参考答案（组卷导出时按此标题拆分题目卷/答案卷）
```

## 设计决策记录

**为什么 LLM 走 API key 而不是 MCP？**

- 批量导入管线要的是稳定的 JSON 输出、可预期的成本、可断点重跑——OpenAI 兼容协议 + JSON mode 是最稳的路径，各家模型都能接。
- 应用内对话式助手（v0.32.0 落地）最终是**进程内 agent 循环**（core/agent.rs，OpenAI tools 协议，依然走 API key，不走 MCP），与管线共享同一份 QuestionDraft 数据结构。此前曾规划“管线用 API key，助手用 MCP”，重新评估后修改结论：应用内助手走 MCP 是负优化——工具逻辑强耦合 vault 锁/索引/git 快照，拆成独立进程只增加序列化开销与一致性风险。
- MCP 对本项目真正合适的角色是「题库作为 MCP server 供外部 agent（Claude Desktop 等）使用」，该方向已搁置；工具层已按纯 core 函数 + 可序列化设计，将来包 MCP 适配层是低成本增量。

**为什么每题一个文件夹而不是单文件？**

图片、将来可能的附属数据都随题自包含；删题/移题是原子操作；Obsidian/Joplin 已在 10 万级文件量验证此模式。

**为什么索引要自研 CJK 分词？**

SQLite FTS5 自带 unicode61 对中文按"整段连续汉字"建词，单字检索失效。CJK bigram（单字 + 双字）入索引、查询端同样分词后 AND 连接，10K 题毫秒级且无外部依赖。

**为什么向量检索不用向量数据库？**

10K × 1536 维 float32 ≈ 60MB 内存余弦相似度，毫秒级，零依赖。

## 路线图

- [x] 双向同步（Zotero 式：同步单元 = 题目文件 + 版本号，索引不参与）—— v0.44.0 已落地 WebDAV 双向同步（桌面 / iPad / iPhone 共用 core 同步引擎：push/pull、mtime 新者胜、断点续传、每日校验）
- [x] OCR 三模式（云服务 / 本地 sidecar / 视觉大模型）
- [x] LaTeX 源码导入（tikzpicture → ```tikz 块；`\includegraphics` 源图提取 TODO）
- [x] 题库智能助手（v0.32.0 一期只读 agent；二期计划式批量改写、三期文件操作、四期可选 Python 工具）
- [ ] 题库作为 MCP server 开放给外部 agent（应用内助手不走 MCP，见设计决策记录）
- [x] 条件组卷（按章节/知识点/难度/题量约束自动抽样，v0.3.0；总分均衡约束留待后续）
- [ ] Beamer 模板导出、自定义模板热加载
- [ ] 整书扫描的分章批次管理、断点续导
- [ ] 题目双链（`[[]]` 显式链接 + embedding 相似链合并展示）
- [ ] 网络爬虫插件（竞赛/题库网站抓取，注意版权与 robots 协议）
- [ ] 知识点词表管理（课程级 taxonomy，AI 标签自动对齐）

## 开发

```bash
cargo test -p quizvault-core   # 核心库单元测试
npx vitest run                 # 前端 remark 插件测试（src/lib/*.test.ts）
npm run typecheck              # 前端类型检查
```

架构：`core/` 是纯 Rust 核心库（不依赖 Tauri，可单独测试），`src-tauri/` 是薄命令层，`src/` 是 React 19 + Tailwind 4 前端。

### 运维说明：遇到红色公式

红色 `katex-error` = KaTeX 不认识公式里的某条命令（不是语法高亮）。排查顺序：

1. 先用探针确认是「命令不支持」还是「结构错误」：
   ```bash
   node --input-type=module -e "import katex from 'katex'; console.log(katex.renderToString('\\\\bm{x}'))"
   ```
   探针能渲染 → 结构问题，走 `fixTexFormula`（编辑器「矫正公式」）；探针报 undefined control sequence → 宏表加映射。
2. 教材宏（如 `\diver/\rot/\grad/\bm`）在 `src/lib/katexMacros.ts` 集中维护，新增宏必须先用上面的探针验证「映射后的命令 KaTeX 内置支持」再合入。
3. 不改渲染器的其他红线：不换 MathJax；`\neq` 复合字形折回（WKWebView 下 "/ ="）由 `rehypeKatexQv` 处理，勿在源文里换写法。

## License

MIT（应用代码）。题库数据属于用户，不受本 License 约束。
