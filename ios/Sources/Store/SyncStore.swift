import Foundation
import Combine

/// WebDAV 同步状态机：设置读写、测试连接、状态检查、启动/取消同步、事件分发。
@MainActor
final class SyncStore: ObservableObject {

    // 设置（与桌面端同步设置页一致的四项 + 全量校验开关）
    @Published var serverUrl = ""
    @Published var username = ""
    @Published var password = ""
    @Published var remoteDir = ""
    @Published var fullCheck = false
    @Published var configured = false

    // 运行态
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

    private var sink: QvEventSinkImpl?

    /// App 启动时注册事件出口（同步进度/完成由 Rust 线程推回来）。
    func attachSink() {
        let impl = QvEventSinkImpl { [weak self] eventJson in
            guard let self,
                  let data = eventJson.data(using: .utf8),
                  let event = try? JSONDecoder().decode(QvEvent.self, from: data)
            else { return }
            Task { @MainActor in self.handle(event) }
        }
        sink = impl
        qvSetEventSink(sink: impl)
    }

    private func handle(_ e: QvEvent) {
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
        case "sync-error":
            running = false
            banner = e.message ?? "同步失败"
        default:
            break
        }
    }

    // MARK: 设置

    /// 从 Rust 读设置到界面。
    func loadSettings() {
        do {
            guard let webdav = try QvBridge.webdavSettings() else {
                configured = false
                return
            }
            serverUrl = webdav["server_url"] as? String ?? ""
            username = webdav["username"] as? String ?? ""
            password = webdav["password"] as? String ?? ""
            remoteDir = webdav["remote_dir"] as? String ?? ""
            configured = !serverUrl.trimmingCharacters(in: .whitespaces).isEmpty
        } catch {
            banner = String(describing: error)
        }
    }

    /// 把界面四项写回设置（只动 webdav 段，其余设置原样保留）。
    func saveSettings() {
        var webdav: [String: Any] = [
            "server_url": serverUrl.trimmingCharacters(in: .whitespaces),
            "username": username.trimmingCharacters(in: .whitespaces),
            "password": password,
            "remote_dir": remoteDir.trimmingCharacters(in: .whitespaces),
            "sync_git_dir": false
        ]
        // 服务器留空 = 清除配置（未配置态）
        if (webdav["server_url"] as? String ?? "").isEmpty {
            webdav = [:]
        }
        do {
            if webdav.isEmpty {
                try QvBridge.saveWebdavSettings(nil)
                configured = false
            } else {
                try QvBridge.saveWebdavSettings(webdav)
                configured = true
            }
        } catch {
            banner = String(describing: error)
        }
    }

    // MARK: 操作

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

    func startSync() {
        saveSettings()
        banner = nil
        do {
            try QvBridge.syncStart(fullCheck: fullCheck)
            running = true
            phase = "准备"
            notice = "正在连接远端…"
        } catch {
            banner = String(describing: error)
        }
    }

    func cancelSync() {
        QvBridge.syncCancel()
    }
}
