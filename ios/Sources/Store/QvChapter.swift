import Foundation

/// 章节树节点（从 src/lib/chapterTree.ts 平移）。
struct ChapterNode: Identifiable {
    /// 完整路径（= 筛选值），根节点为 ""
    let id: String
    let name: String
    /// 含全部子孙的题目数
    let count: Int
    var children: [ChapterNode]?
}

enum QVChapterTree {

    /// 从 VaultStats.chapters（"一级/二级" 扁平路径 + 各自精确计数）建树，
    /// count 累加为含子孙的总数，层内按 compareName 排序。
    static func build(_ stats: VaultStats) -> [ChapterNode] {
        var root = ChapterNode(id: "", name: "", count: 0, children: [])
        for c in stats.chapters where !c.chapter.isEmpty {
            insert(&root, path: c.chapter, exactCount: c.count)
        }
        sortRec(&root)
        return root.children ?? []
    }

    private static func insert(_ root: inout ChapterNode, path: String, exactCount: Int) {
        let parts = path.split(separator: "/", omittingEmptySubsequences: true).map(String.init)
        guard !parts.isEmpty else { return }
        var node = root
        var built = buildChain(id: "", parts: parts, exactCount: exactCount)
        merge(&node, with: &built)
        root = node
    }

    /// 递归构造/合并一层：路径上每一层都带本题数——与桌面端
    /// buildChapterTree「node.count += count」一致，祖先含全部子孙数。
    private static func buildChain(id: String, parts: [String], exactCount: Int) -> ChapterNode {
        let name = parts[0]
        let full = id.isEmpty ? name : "\(id)/\(name)"
        if parts.count == 1 {
            return ChapterNode(id: full, name: name, count: exactCount, children: nil)
        }
        let child = buildChain(id: full, parts: Array(parts.dropFirst()), exactCount: exactCount)
        return ChapterNode(id: full, name: name, count: exactCount, children: [child])
    }

    private static func merge(_ a: inout ChapterNode, with b: inout ChapterNode) {
        assert(a.id == b.id)
        a = ChapterNode(id: a.id, name: a.name, count: a.count + b.count, children: mergeChildren(a.children, b.children))
    }

    private static func mergeChildren(_ x: [ChapterNode]?, _ y: [ChapterNode]?) -> [ChapterNode]? {
        var list = x ?? []
        for var child in y ?? [] {
            if let idx = list.firstIndex(where: { $0.id == child.id }) {
                merge(&list[idx], with: &child)
            } else {
                list.append(child)
            }
        }
        return list.isEmpty ? nil : list
    }

    private static func sortRec(_ node: inout ChapterNode) {
        guard var children = node.children else { return }
        children.sort { qvCompareName($0.name, $1.name) }
        for i in children.indices {
            sortRec(&children[i])
        }
        node.children = children
    }

    // MARK: - 排序（chapterTree.ts leadingNumber/compareName 平移）

    /// 名称开头的"数值"：阿拉伯数字或中文数字（一~亿，支持 十/百/千 组合）。
    static func qvLeadingNumber(_ s: String) -> Int? {
        let trimmed = s
        if let digits = trimmed.range(of: #"^(?:第)?\d+"#, options: .regularExpression) {
            let n = trimmed[digits].replacingOccurrences(of: "第", with: "")
            return Int(n)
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

    /// 名称比较：都有数值前缀先比数值，其余按中文拼音。
    static func qvCompareName(_ a: String, _ b: String) -> Bool {
        let na = qvLeadingNumber(a)
        let nb = qvLeadingNumber(b)
        if let na, let nb, na != nb {
            return na < nb
        }
        let r = a.compare(b, options: [], range: nil, locale: Locale(identifier: "zh-Hans-CN"))
        return r == .orderedAscending
    }
}
