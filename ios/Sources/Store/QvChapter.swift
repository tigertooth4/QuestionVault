import Foundation

/// 章节树节点（从 src/lib/chapterTree.ts 平移）。
struct ChapterNode: Identifiable {
    /// 完整路径（= 筛选值），根节点为 ""
    let id: String
    let name: String
    /// 含全部子孙的题目数（建树时逐层累加，故为 var）
    var count: Int
    var children: [ChapterNode]?
}

enum QVChapterTree {

    /// 章节树排序方式（v0.48.5：BrowseView 工具栏可切换）
    enum ChapterSort {
        case name   // 名称：中文序数/数字前缀优先，其余 Unicode 序（非拼音）
        case count  // 数量：含子孙题目数降序，同数按名称
    }

    /// 从 VaultStats.chapters（"一级/二级" 扁平路径 + 各自精确计数）建树，
    /// 每层 count 累加为含子孙的总数，层内按指定方式排序。
    /// 语义与桌面端 chapterTree.ts buildChapterTree 一致：逐层 find-or-create。
    static func build(_ stats: VaultStats, sort: ChapterSort = .name) -> [ChapterNode] {
        var roots: [ChapterNode] = []
        for c in stats.chapters where !c.chapter.isEmpty {
            let parts = c.chapter
                .split(separator: "/", omittingEmptySubsequences: true)
                .map(String.init)
                .filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
            insert(parts, into: &roots, id: "", exactCount: c.count)
        }
        var root = ChapterNode(id: "", name: "", count: 0, children: roots)
        sortRec(&root, sort: sort)
        return root.children ?? []
    }

    /// 在兄弟列表 list 中按路径逐层 find-or-create，每层 count += exactCount
    /// （祖先自然含全部子孙数——与桌面端 node.count += count 逐层累加一致）。
    private static func insert(_ parts: [String], into list: inout [ChapterNode], id: String, exactCount: Int) {
        guard !parts.isEmpty else { return }
        let name = parts[0]
        let full = id.isEmpty ? name : "\(id)/\(name)"
        var idx = list.firstIndex(where: { $0.id == full }) ?? -1
        if idx < 0 {
            list.append(ChapterNode(id: full, name: name, count: 0, children: nil))
            idx = list.count - 1
        }
        list[idx].count += exactCount
        if parts.count > 1 {
            var children = list[idx].children ?? []
            insert(Array(parts.dropFirst()), into: &children, id: full, exactCount: exactCount)
            list[idx].children = children
        }
    }

    private static func sortRec(_ node: inout ChapterNode, sort: ChapterSort) {
        guard var children = node.children else { return }
        switch sort {
        case .name:
            children.sort { qvCompareName($0.name, $1.name) }
        case .count:
            children.sort { $0.count != $1.count ? $0.count > $1.count : qvCompareName($0.name, $1.name) }
        }
        for i in children.indices {
            sortRec(&children[i], sort: sort)
        }
        node.children = children
    }

    // MARK: - 排序（chapterTree.ts leadingNumber/compareName 平移）

    /// 名称开头的"数值"：阿拉伯数字或中文数字（一~亿，支持 十/百/千 组合）。
    /// v0.48.7：先剥掉 §/第 等序数标记再解析——「§5 …」 previously 解析不出数值
    /// 而落到拼音排序，导致章节顺序错乱。
    static func qvLeadingNumber(_ s: String) -> Int? {
        var trimmed = s.trimmingCharacters(in: .whitespacesAndNewlines)
        while let first = trimmed.first, first == "§" || first == "第" || first == "章" || first == "节" {
            trimmed = String(trimmed.dropFirst())
        }
        // 注意：ICU 的 \d 会匹配中文数字（「一」也算），必须用 [0-9] 限定阿拉伯数字，
        // 否则中文序数在这里提前返回 nil（v0.48.7 实锤 bug）。
        if let digits = trimmed.range(of: #"^(?:第)?[0-9]+"#, options: .regularExpression) {
            let n = trimmed[digits].replacingOccurrences(of: "第", with: "")
            if let v = Int(n) { return v }
        }
        let zh: [Character: Int] = ["零": 0, "一": 1, "二": 2, "两": 2, "三": 3, "四": 4, "五": 5, "六": 6, "七": 7, "八": 8, "九": 9]
        var rest = trimmed.hasPrefix("第") ? String(trimmed.dropFirst()) : trimmed
        var total = 0
        var section = 0
        var saw = false
        while let ch = rest.first {
            if let v = zh[ch] {
                section += v
                saw = true
            } else if ch == "十" {
                section = (section == 0 ? 1 : section) * 10
                saw = true
            } else if ch == "百" {
                section = (section == 0 ? 1 : section) * 100
                saw = true
            } else if ch == "千" {
                section = (section == 0 ? 1 : section) * 1000
                saw = true
            } else if ch == "万" || ch == "亿" {
                total = (total + section) * (ch == "万" ? 10000 : 100000000)
                section = 0
                saw = true
            } else {
                break
            }
            rest = String(rest.dropFirst())
        }
        return saw ? total + section : nil
    }

    /// 名称比较：都有数值前缀先比数值（中文序数/阿拉伯数字）；
    /// 无数值时按 Unicode 码位序（部首笔画序），不用拼音首字母（v0.48.7）。
    static func qvCompareName(_ a: String, _ b: String) -> Bool {
        let na = qvLeadingNumber(a)
        let nb = qvLeadingNumber(b)
        if let na, let nb, na != nb {
            return na < nb
        }
        if (na == nil) != (nb == nil) {
            return na != nil   // 有序数的排前面
        }
        return a < b
    }
}
