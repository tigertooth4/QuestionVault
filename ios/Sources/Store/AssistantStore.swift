import Foundation
import Combine

/// 题库助手状态机（v0.48.0，对应桌面端 v0.32.0 起的智能助手）：
/// 消息列表、流式增量、工具展示、写操作审批、停止/清会话。
@MainActor
final class AssistantStore: ObservableObject {

    static let shared = AssistantStore()

    @Published var messages: [AssistantMessage] = []
    @Published var running = false
    /// 挂起的写操作审批（一次最多一个，与 Rust 侧槽位一致）
    @Published var pendingApproval: PendingApproval?
    @Published var banner: String?

    private init() {}

    // MARK: 发送 / 停止 / 审批

    func send(_ text: String, selected: [String] = []) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        messages.append(AssistantMessage(id: UUID(), role: "user", text: trimmed, tools: [], isError: false))
        banner = nil
        do {
            try QvBridge.assistantSend(text: trimmed, selected: selected)
            running = true
        } catch {
            banner = String(describing: error)
            appendAssistantError(String(describing: error))
        }
    }

    func stop() {
        QvBridge.assistantStop()
    }

    func approve(allow: Bool) {
        guard let p = pendingApproval else { return }
        pendingApproval = nil
        QvBridge.assistantApprove(id: p.id, allow: allow)
    }

    func clearSession() {
        QvBridge.assistantClearSession()
        messages.removeAll()
        banner = nil
    }

    // MARK: 事件（由 SyncStore 的事件路由转发过来）

    func handle(_ e: AssistantEvent) {
        switch e.kind {
        case "delta":
            // 流式增量：追加到最后一条助手消息（没有则新开一条）
            let delta = e.text ?? ""
            if var last = messages.last, last.role == "assistant", !last.isError {
                last.text += delta
                messages[messages.count - 1] = last
            } else {
                messages.append(AssistantMessage(id: UUID(), role: "assistant", text: delta, tools: [], isError: false))
            }
        case "tool":
            if var last = messages.last, last.role == "assistant", !last.isError {
                if let t = e.tool, !t.isEmpty { last.tools.append(t) }
                messages[messages.count - 1] = last
            }
        case "approval":
            guard let id = e.approvalId else { return }
            pendingApproval = PendingApproval(
                id: id,
                summary: e.summary ?? e.text ?? "助手请求写操作",
                affected: e.affected ?? 0,
                detail: e.detail
            )
        case "done":
            running = false
        case "error":
            running = false
            appendAssistantError(e.error ?? "未知错误")
        default:
            break
        }
    }

    /// 助手改了题库文件：通知各界面刷新（统计/列表 onReceive 自行处理）。
    func onVaultChanged() {
        VaultStoreRefresh.shared.trigger()
    }

    private func appendAssistantError(_ text: String) {
        messages.append(AssistantMessage(id: UUID(), role: "assistant", text: text, tools: [], isError: true))
    }
}
