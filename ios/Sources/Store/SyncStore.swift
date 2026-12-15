import Foundation
import Combine

/// 设置与 WebDAV 同步状态机：
/// - 同步：方向选择（双向合并/以本地为准/以远端为准，镜像方向先预览确认）、
///   测试连接、状态检查、启动/取消、事件分发；
/// - 事件路由：Rust 推来的 JSON 按 kind 分发给 同步/助手/导入 三个 store；
/// - 大模型/助手/OCR 配置（助手与导入功能的前提，与桌面端设置页同字段）。
@MainActor
final class SyncStore: ObservableObject {

    // MARK: WebDAV 设置（与桌面端同步设置页一致的四项 + 全量校验开关）

    @Published var serverUrl = ""
    @Published var username = ""
    @Published var password = ""
    @Published var remoteDir = ""
    @Published var fullCheck = false
    @Published var configured = false

    /// 同步方向（v0.48.0，与桌面端设置页三种方式一致）
    @Published var direction: QvSyncDirection = .merge

    // MARK: 大模型 / 助手 / OCR 设置（v0.48.0）

    @Published var llmBaseUrl = ""
    @Published var llmApiKey = ""
    @Published var llmModel = ""
    @Published var llmVisionModel = ""
    @Published var assistantModel = ""
    @Published var assistantWriteMode = "ask"   // ask | yolo | readonly
    @Published var assistantWriteThreshold = 5
    @Published var ocrMode = "paddle_cloud"     // paddle_cloud | vision_llm
    @Published var ocrCloudToken = ""
    @Published var ocrCloudApiUrl = ""

    // MARK: 运行态

    @Published var running = false
    @Published var phase = ""
    @Published var done = 0
    @Published var total = 0
    @Published var notice = ""

    // 检查结果 / 最近一次同步报告
    @Published var statusMessage = ""
    @Published var statusState: QvSyncState = .unknown
    @Published var pendingUploads = 0
    @Published var lastReport: SyncReport?
    @Published var lastAutoCheck = false
    @Published var banner: String?

    /// 设置同步（拉取/上传）进行中
    @Published var settingsSyncBusy = false

    /// 镜像方向待确认的预览
    @Published var pendingPreview: (direction: QvSyncDirection, preview: MirrorPreview)?

    // MARK: 远端题库选取（v0.48.1：本地默认题库名与远端不一致时仍可同步）

    /// 空串 = 跟随本地题库目录名；否则同步打到远端同名题库目录
    @Published var remoteVaultOverride = ""
    @Published var remoteVaults: [String] = []
    @Published var loadingRemoteVaults = false
    private var boundVaultPath = ""
    private static let overrideKey = "qv.syncRemoteVaultOverride"

    /// 绑定当前题库路径并恢复其远端题库名覆盖（设置页 onAppear / 切库后调用）。
    func bindVault(path: String) {
        boundVaultPath = path
        let map = UserDefaults.standard.dictionary(forKey: Self.overrideKey) as? [String: String] ?? [:]
        remoteVaultOverride = map[path] ?? ""
        QvBridge.setSyncVaultOverride(remoteVaultOverride)
    }

    func setRemoteVaultOverride(_ name: String) {
        remoteVaultOverride = name
        var map = UserDefaults.standard.dictionary(forKey: Self.overrideKey) as? [String: String] ?? [:]
        if name.isEmpty {
            map.removeValue(forKey: boundVaultPath)
        } else {
            map[boundVaultPath] = name
        }
        UserDefaults.standard.set(map, forKey: Self.overrideKey)
        QvBridge.setSyncVaultOverride(name)
        refreshStatus()
    }

    /// 拉取远端一级题库目录名（供选取）。
    func loadRemoteVaults() {
        loadingRemoteVaults = true
        Task.detached {
            do {
                let names = try QvBridge.syncRemoteVaults()
                await MainActor.run {
                    self.remoteVaults = names
                    self.loadingRemoteVaults = false
                }
            } catch {
                await MainActor.run {
                    self.banner = String(describing: error)
                    self.loadingRemoteVaults = false
                }
            }
        }
    }

    private var sink: QvEventSinkImpl?

    // MARK: 事件出口（App 启动时注册一次）

    func attachSink() {
        let impl = QvEventSinkImpl { [weak self] eventJson in
            guard let self, let data = eventJson.data(using: .utf8) else { return }
            self.route(data)
        }
        sink = impl
        qvSetEventSink(sink: impl)
    }

    /// 按 kind 分发事件（assistant/import 事件转给对应 store）。
    private func route(_ data: Data) {
        guard let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let kind = obj["kind"] as? String
        else { return }
        let decoder = JSONDecoder()
        switch kind {
        case "sync-progress", "sync-done", "sync-error":
            guard let e = try? decoder.decode(QvEvent.self, from: data) else { return }
            Task { @MainActor in self.handle(event: e) }
        case "assistant-event":
            guard let raw = obj["event"], let sub = try? JSONSerialization.data(withJSONObject: raw),
                  let e = try? decoder.decode(AssistantEvent.self, from: sub)
            else { return }
            Task { @MainActor in AssistantStore.shared.handle(e) }
        case "assistant-vault-changed":
            Task { @MainActor in
                AssistantStore.shared.onVaultChanged()
                VaultStoreRefresh.shared.trigger()
            }
        case "import-progress":
            guard let raw = obj["progress"], let sub = try? JSONSerialization.data(withJSONObject: raw),
                  let p = try? decoder.decode(ImportProgress.self, from: sub)
            else { return }
            Task { @MainActor in ImportStore.shared.handleProgress(p) }
        case "import-done":
            Task { @MainActor in
                if let raw = obj["report"], let sub = try? JSONSerialization.data(withJSONObject: raw),
                   let r = try? decoder.decode(ImportReport.self, from: sub) {
                    ImportStore.shared.handleDone(report: r)
                } else {
                    ImportStore.shared.handleDone(report: nil)
                }
            }
        case "import-error":
            Task { @MainActor in
                ImportStore.shared.handleError(
                    message: obj["message"] as? String ?? "导入失败",
                    cancelled: obj["cancelled"] as? Bool ?? false
                )
            }
        default:
            break
        }
    }

    // MARK: 同步事件

    private func handle(event e: QvEvent) {
        switch e.kind {
        case "sync-progress":
            running = true
            phase = e.phase ?? ""
            done = e.done ?? 0
            total = e.total ?? 0
            notice = e.path ?? ""
        case "sync-done":
            running = false
            phase = ""
            notice = ""
            lastReport = e.report
            lastAutoCheck = e.autoCheck ?? false
            if let r = e.report {
                var parts: [String] = []
                parts.append("上传 \(r.uploaded) 个、下载 \(r.downloaded) 个、未变 \(r.unchanged) 个")
                if !r.conflicts.isEmpty { parts.append("冲突 \(r.conflicts.count) 个（本地副本在 .qb/conflicts/）") }
                if !r.errors.isEmpty { parts.append("失败 \(r.errors.count) 个") }
                if r.trustedRewuploaded > 0 { parts.append("补传此前缺失 \(r.trustedRewuploaded) 个") }
                if r.healCapped { parts.append("补传达每日上限，剩余 \(r.healRemaining) 个待手动同步") }
                if lastAutoCheck { parts.append("（含每日自动校验）") }
                banner = parts.joined(separator: "；")
            } else {
                banner = "同步完成"
            }
            refreshStatus()
            VaultStoreRefresh.shared.trigger()
        case "sync-error":
            running = false
            banner = e.message ?? "同步失败"
        default:
            break
        }
    }

    // MARK: 设置读写

    /// 从 Rust 读全部设置到界面（webdav + llm + assistant + ocr 各段）。
    func loadSettings() {
        do {
            let obj = try QvBridge.settingsObject()
            if let webdav = obj["webdav"] as? [String: Any] {
                serverUrl = webdav["server_url"] as? String ?? ""
                username = webdav["username"] as? String ?? ""
                password = webdav["password"] as? String ?? ""
                remoteDir = webdav["remote_dir"] as? String ?? ""
                configured = !serverUrl.trimmingCharacters(in: .whitespaces).isEmpty
            } else {
                configured = false
            }
            if let llm = obj["llm"] as? [String: Any] {
                llmBaseUrl = llm["base_url"] as? String ?? ""
                llmApiKey = llm["api_key"] as? String ?? ""
                llmModel = llm["model"] as? String ?? ""
                llmVisionModel = llm["vision_model"] as? String ?? ""
            }
            if let a = obj["assistant"] as? [String: Any] {
                assistantModel = a["model"] as? String ?? ""
                assistantWriteMode = a["write_mode"] as? String ?? "ask"
                assistantWriteThreshold = a["write_threshold"] as? Int ?? 5
            }
            if let ocr = obj["ocr"] as? [String: Any] {
                ocrMode = ocr["mode"] as? String ?? "paddle_cloud"
                ocrCloudToken = ocr["cloud_token"] as? String ?? ""
                ocrCloudApiUrl = ocr["cloud_api_url"] as? String ?? ""
            }
        } catch {
            banner = String(describing: error)
        }
    }

    /// 把界面写回设置（只动 webdav/llm/assistant/ocr 四段，其余设置原样保留）。
    func saveSettings() {
        do {
            var obj = try QvBridge.settingsObject()

            var webdav: [String: Any] = [
                "server_url": serverUrl.trimmingCharacters(in: .whitespaces),
                "username": username.trimmingCharacters(in: .whitespaces),
                "password": password,
                "remote_dir": remoteDir.trimmingCharacters(in: .whitespaces),
                "sync_git_dir": false
            ]
            if (webdav["server_url"] as? String ?? "").isEmpty {
                webdav = [:]
            }
            if webdav.isEmpty {
                obj.removeValue(forKey: "webdav")
            } else {
                obj["webdav"] = webdav
            }

            var llm = obj["llm"] as? [String: Any] ?? [:]
            llm["base_url"] = llmBaseUrl.trimmingCharacters(in: .whitespaces)
            llm["api_key"] = llmApiKey.trimmingCharacters(in: .whitespaces)
            llm["model"] = llmModel.trimmingCharacters(in: .whitespaces)
            llm["vision_model"] = llmVisionModel.trimmingCharacters(in: .whitespaces)
            obj["llm"] = llm

            var a = obj["assistant"] as? [String: Any] ?? [:]
            a["base_url"] = ""
            a["api_key"] = ""
            a["model"] = assistantModel.trimmingCharacters(in: .whitespaces)
            a["write_mode"] = assistantWriteMode
            a["write_threshold"] = assistantWriteThreshold
            obj["assistant"] = a

            var ocr = obj["ocr"] as? [String: Any] ?? [:]
            ocr["mode"] = ocrMode
            ocr["cloud_token"] = ocrCloudToken.trimmingCharacters(in: .whitespaces)
            ocr["cloud_api_url"] = ocrCloudApiUrl.trimmingCharacters(in: .whitespaces)
            obj["ocr"] = ocr

            try QvBridge.saveSettingsObject(obj)
            configured = !(serverUrl.trimmingCharacters(in: .whitespaces).isEmpty)
        } catch {
            banner = String(describing: error)
        }
    }

    // MARK: 同步操作

    /// 测试连接（后台线程，结果写到 banner）。
    func testConnection() {
        banner = "正在测试连接…"
        Task.detached {
            do {
                let r = try QvBridge.syncTest()
                await MainActor.run { self.banner = r.message }
            } catch {
                await MainActor.run { self.banner = String(describing: error) }
            }
        }
    }

    /// 轻量状态检查（待传/待下载数）。
    func refreshStatus() {
        QvBridge.setSyncVaultOverride(remoteVaultOverride)
        Task.detached {
            do {
                let r = try QvBridge.syncStatus()
                await MainActor.run {
                    self.statusState = QvSyncState(rawValue: r.state) ?? .unknown
                    self.statusMessage = r.message
                    self.pendingUploads = r.uploads
                }
            } catch {
                await MainActor.run {
                    self.statusState = .error
                    self.statusMessage = String(describing: error)
                }
            }
        }
    }

    /// 开始同步：合并方向直接跑；镜像方向（push/pull）先预览、确认后执行
    /// （与桌面端同一防误删规则：预览 blocked 或删除超过对侧一半则阻止）。
    func startSync() {
        saveSettings()
        QvBridge.setSyncVaultOverride(remoteVaultOverride)
        banner = nil
        if direction == .merge {
            do {
                try QvBridge.syncStart(fullCheck: fullCheck, direction: .merge)
                running = true
                phase = "准备"
                notice = "正在连接远端…"
            } catch {
                banner = String(describing: error)
            }
            return
        }
        // 镜像方向：先出预览（联网，后台线程）
        phase = ""
        banner = "正在计算预览…"
        let dir = direction
        Task.detached {
            do {
                let p = try QvBridge.syncPreview(direction: dir)
                await MainActor.run {
                    self.banner = nil
                    self.pendingPreview = (dir, p)
                }
            } catch {
                await MainActor.run { self.banner = String(describing: error) }
            }
        }
    }

    /// 确认镜像同步（预览弹窗的「继续」）。
    func confirmMirrorSync() {
        guard let pending = pendingPreview else { return }
        pendingPreview = nil
        QvBridge.setSyncVaultOverride(remoteVaultOverride)
        do {
            try QvBridge.syncStart(fullCheck: fullCheck, direction: pending.direction)
            running = true
            phase = "准备"
            notice = "正在连接远端…"
        } catch {
            banner = String(describing: error)
        }
    }

    /// 镜像预览的描述文案（确认弹窗用）。
    func previewText(_ p: MirrorPreview, direction: QvSyncDirection) -> String {
        var lines: [String] = []
        lines.append("将上传 \(p.uploads) 个、下载 \(p.downloads) 个、无变化 \(p.unchanged) 个")
        if direction == .push {
            lines.append("将删除远端 \(p.deletesRemote) 个多余文件")
        } else {
            lines.append("本地 \(p.deletesLocal) 个多余文件将移入 .qb/trash/（可恢复）")
        }
        if p.blocked {
            lines.append("⚠️ 删除数量超过对侧总数的一半，执行时会被防误删保护中止")
        }
        lines.append(direction == .push
            ? "以本地为准：远端将被改成与本地一致"
            : "以远端为准：本地将被改成与远端一致")
        return lines.joined(separator: "\n")
    }

    func cancelSync() {
        QvBridge.syncCancel()
    }

    // MARK: 设置同步（独立于题库同步）

    func pullSettings() {
        guard !settingsSyncBusy else { return }
        saveSettings()
        settingsSyncBusy = true
        banner = "正在从 WebDAV 拉取设置…"
        Task.detached {
            do {
                let r = try QvBridge.settingsPull()
                await MainActor.run {
                    self.settingsSyncBusy = false
                    self.loadSettings()
                    var parts = ["设置已拉取（\(r.action)）"]
                    if r.embReset { parts.append("相似题索引已按新 embedding 配置清空") }
                    self.banner = parts.joined(separator: "；")
                }
            } catch {
                await MainActor.run {
                    self.settingsSyncBusy = false
                    self.banner = String(describing: error)
                }
            }
        }
    }

    func pushSettings() {
        guard !settingsSyncBusy else { return }
        saveSettings()
        settingsSyncBusy = true
        banner = "正在上传设置到 WebDAV…"
        Task.detached {
            do {
                let r = try QvBridge.settingsPush()
                await MainActor.run {
                    self.settingsSyncBusy = false
                    var parts = ["设置已上传（\(r.action)）"]
                    if r.embReset { parts.append("相似题索引已按新 embedding 配置清空") }
                    self.banner = parts.joined(separator: "；")
                }
            } catch {
                await MainActor.run {
                    self.settingsSyncBusy = false
                    self.banner = String(describing: error)
                }
            }
        }
    }
}
