import Foundation
import Combine

/// 导入与待入库状态机（v0.48.0，lite：拍照/相册图片 + ≤100 页 PDF，云端转写）。
@MainActor
final class ImportStore: ObservableObject {

    static let shared = ImportStore()

    // MARK: 导入运行态

    @Published var running = false
    @Published var phase = ""
    @Published var current = 0
    @Published var total = 0
    @Published var message = ""

    /// 最近一次导入结果（完成或中断）
    @Published var lastReport: ImportReport?
    @Published var banner: String?

    // MARK: 待入库队列

    @Published var inboxItems: [InboxItem] = []
    @Published var inboxLoading = false

    private init() {}

    // MARK: 事件（由 SyncStore 的事件路由转发）

    func handleProgress(_ p: ImportProgress) {
        running = true
        phase = p.phase
        current = p.current
        total = p.total
        message = p.message
    }

    func handleDone(report r: ImportReport?) {
        running = false
        lastReport = r
        if let r {
            var parts = ["导入完成：\(r.pages) 页 → \(r.questions) 题"]
            if r.duplicates > 0 { parts.append("自动去重 \(r.duplicates) 题") }
            banner = parts.joined(separator: "；")
        } else {
            banner = "导入完成"
        }
        loadInbox()
    }

    func handleError(message: String, cancelled: Bool) {
        running = false
        banner = cancelled ? "导入已中断（已完成的页保留在待入库）" : message
        loadInbox()
    }

    // MARK: 操作

    /// 启动导入：images = 页图文件路径（Swift 侧已落盘的 png/jpg，顺序即页序）。
    func start(images: [String], source: String, sourceDetail: String, screenExercises: Bool, skipExamples: Bool) {
        guard !images.isEmpty else {
            banner = "没有可导入的图片"
            return
        }
        banner = nil
        lastReport = nil
        let jobId = "ios-\(UUID().uuidString.prefix(8))"
        do {
            try QvBridge.importStart(
                jobId: jobId,
                images: images,
                source: source,
                sourceDetail: sourceDetail,
                screenExercises: screenExercises,
                skipExamples: skipExamples
            )
            running = true
            phase = "拆页"
            message = "准备输入文件…"
            current = 0
            total = 0
        } catch {
            banner = String(describing: error)
        }
    }

    func cancel() {
        QvBridge.importCancel()
    }

    func loadInbox() {
        inboxLoading = true
        Task.detached {
            do {
                let items = try QvBridge.inboxList()
                await MainActor.run {
                    self.inboxItems = items
                    self.inboxLoading = false
                }
            } catch {
                await MainActor.run {
                    self.inboxLoading = false
                    self.banner = String(describing: error)
                }
            }
        }
    }

    /// 确认入库一题；chapter 非空则覆盖 frontmatter 章节。
    func accept(_ item: InboxItem, chapter: String = "") {
        Task.detached {
            do {
                try QvBridge.inboxAccept(batch: item.batch, questionId: item.questionId, chapter: chapter)
                await MainActor.run {
                    self.inboxItems.removeAll { $0.id == item.id }
                    VaultStoreRefresh.shared.trigger()
                }
            } catch {
                await MainActor.run { self.banner = String(describing: error) }
            }
        }
    }

    func acceptAll() {
        Task.detached {
            do {
                let n = try QvBridge.inboxAcceptAll()
                await MainActor.run {
                    self.banner = n > 0 ? "已入库 \(n) 题" : "没有可入库的题目"
                    self.inboxItems.removeAll()
                    VaultStoreRefresh.shared.trigger()
                }
            } catch {
                await MainActor.run { self.banner = String(describing: error) }
            }
        }
    }

    func discard(_ item: InboxItem) {
        Task.detached {
            do {
                try QvBridge.inboxDiscard(batch: item.batch, questionId: item.questionId)
                await MainActor.run {
                    self.inboxItems.removeAll { $0.id == item.id }
                }
            } catch {
                await MainActor.run { self.banner = String(describing: error) }
            }
        }
    }
}
