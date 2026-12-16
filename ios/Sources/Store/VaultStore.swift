import Foundation
import Combine

/// 全局题库状态：打开/创建题库、统计、章节树。
@MainActor
final class VaultStore: ObservableObject {

    @Published var phase: Phase = .starting
    @Published var vaultName = ""
    @Published var vaultPath = ""
    @Published var stats: VaultStats?
    @Published var chapterTree: [ChapterNode] = []
    /// 章节树排序方式（false = 按名称，true = 按题目数；v0.48.5 起 BrowseView 工具栏可切换）
    @Published var chapterSortByCount = false
    @Published var errorMessage: String?
    @Published var vaults: [VaultEntry] = []

    enum Phase {
        case starting   // 启动中（正在尝试打开最近题库）
        case welcome    // 无题库，显示创建入口
        case opened     // 已打开
        case busy(String) // 正在创建/打开（附提示文字）
    }

    /// App 启动时调用：尝试直接打开最近使用的题库。
    func openLastOnLaunch() {
        phase = .starting
        Task.detached {
            do {
                if let result = try QvBridge.openLastVault() {
                    await self.applyOpen(result)
                } else {
                    await MainActor.run { self.phase = .welcome }
                }
            } catch {
                await MainActor.run {
                    self.phase = .welcome
                    self.errorMessage = String(describing: error)
                }
            }
        }
    }

    /// 欢迎页「创建题库」：打开（必要时创建）容器默认题库。
    func createDefaultVault() {
        phase = .busy("正在创建题库…")
        errorMessage = nil
        Task.detached {
            do {
                let result = try QvBridge.openDefaultVault()
                await self.applyOpen(result)
            } catch {
                await MainActor.run {
                    self.phase = .welcome
                    self.errorMessage = String(describing: error)
                }
            }
        }
    }

    /// 设置页题库列表：拉取已注册题库。
    func loadVaults() {
        Task.detached {
            do {
                let vs = try QvBridge.listVaults()
                await MainActor.run { self.vaults = vs }
            } catch {
                await MainActor.run { self.errorMessage = String(describing: error) }
            }
        }
    }

    /// 切换到已注册题库。
    func switchVault(path: String) {
        guard path != vaultPath else { return }
        phase = .busy("正在切换题库…")
        errorMessage = nil
        Task.detached {
            do {
                let result = try QvBridge.openVault(path: path)
                await self.applyOpen(result)
                await MainActor.run { self.loadVaults() }
            } catch {
                await MainActor.run {
                    self.errorMessage = String(describing: error)
                    self.phase = self.vaultPath.isEmpty ? .welcome : .opened
                }
            }
        }
    }

    /// 新建 named 题库并打开。
    func createVault(name: String) {
        phase = .busy("正在创建题库…")
        errorMessage = nil
        Task.detached {
            do {
                let result = try QvBridge.createVault(name: name)
                await self.applyOpen(result)
                await MainActor.run { self.loadVaults() }
            } catch {
                await MainActor.run {
                    self.errorMessage = String(describing: error)
                    self.phase = self.vaultPath.isEmpty ? .welcome : .opened
                }
            }
        }
    }

    /// 重命名当前题库（远端同步根随之改变）。
    func renameVault(name: String) {
        phase = .busy("正在重命名题库…")
        errorMessage = nil
        Task.detached {
            do {
                let result = try QvBridge.renameVault(name: name)
                await self.applyOpen(result)
                await MainActor.run { self.loadVaults() }
            } catch {
                await MainActor.run {
                    self.errorMessage = String(describing: error)
                    self.phase = .opened
                }
            }
        }
    }

    /// 设置页「重新扫描」。
    func rescan() {
        Task.detached {
            do {
                let s = try QvBridge.vaultStats()
                await MainActor.run { self.applyStats(s) }
            } catch {
                await MainActor.run { self.errorMessage = String(describing: error) }
            }
        }
    }

    private func applyOpen(_ result: OpenResult) async {
        vaultName = result.name
        vaultPath = result.path
        applyStats(result.stats)
        phase = .opened
        QvSchemeHandler.shared.vaultRootURL = URL(fileURLWithPath: result.path)
    }

    private func applyStats(_ s: VaultStats) {
        stats = s
        chapterTree = QVChapterTree.build(s, sort: chapterSortByCount ? .count : .name)
    }

    /// 切换章节树排序方式（名称/数量），立即用现有统计重建树。
    func setChapterSort(byCount: Bool) {
        chapterSortByCount = byCount
        if let s = stats {
            chapterTree = QVChapterTree.build(s, sort: byCount ? .count : .name)
        }
    }
}

/// 题库数据变更通知总线：助手写操作 / 同步完成 / 入库确认后
/// 各 store 通过它让 VaultStore 重新统计（解环：VaultStore 不依赖其它 store）。
@MainActor
final class VaultStoreRefresh: ObservableObject {
    static let shared = VaultStoreRefresh()
    @Published var token = 0
    private init() {}
    func trigger() { token += 1 }
}
