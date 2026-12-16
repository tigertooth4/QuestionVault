import SwiftUI

/// 题目列表：按章节（含全部下级，与桌面端筛选语义一致）或全部。
/// 整页单个 webview 渲染（行内 KaTeX，与桌面端列表一致；点行经 JS 桥进详情）。
struct QuestionListView: View {
    let chapter: String?
    let title: String

    @State private var questions: [QuestionSummary] = []
    @State private var loading = false
    @State private var error: String?
    @State private var webHeight: CGFloat = 600
    @State private var selectedId: String?
    @State private var showDetail = false
    // v0.48.6：下拉到头的搜索框，搜索本层级（章节前缀语义由 core 保证，含全部下级）
    @State private var query = ""
    @State private var searched = false

    var body: some View {
        Group {
            if let error {
                ContentUnavailableLabel(text: error)
            } else if loading && questions.isEmpty {
                ProgressView("加载中…")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if questions.isEmpty {
                ContentUnavailableLabel(
                    text: searched ? "没有命中「\(query)」的题目" : "本范围还没有题目"
                )
            } else {
                MathWebView(
                    html: QvHTML.questionListHTML(questions),
                    height: $webHeight,
                    scrollEnabled: true,
                    onNavigate: { qid in
                        selectedId = qid
                        showDetail = true
                    }
                )
                // 列表模式不做高度自适应（KVO 已关），必须显式给满尺寸，否则 webview 零大小空白
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .navigationTitle(title)
        .navigationDestination(isPresented: $showDetail) {
            if let selectedId {
                QuestionDetailView(questionId: selectedId)
            }
        }
        .searchable(text: $query, prompt: Text(chapter == nil ? "搜索全部题目…" : "搜索本范围题目…"))
        .onSubmit(of: .search) {
            Task { await runSearch() }
        }
        .onChange(of: query) { _ in
            // 清空搜索框即恢复完整列表；输入过程不自动搜（回车/搜索键触发）
            if query.isEmpty && searched {
                searched = false
                Task { await load() }
            }
        }
        .task { await load() }
    }

    /// 本层级搜索：与完整列表同一筛选语义（章节前缀命中下级），query 为空回退完整列表。
    private func runSearch() async {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else {
            searched = false
            await load()
            return
        }
        do {
            var filter = SearchFilter()
            if let chapter {
                filter.chapters = [chapter]
            }
            let list = try await Task.detached { try QvBridge.search(q, filter: filter) }.value
            questions = list
            searched = true
            error = nil
        } catch {
            self.error = String(describing: error)
        }
    }

    private func load() async {
        loading = true
        defer { loading = false }
        do {
            var filter = SearchFilter()
            if let chapter {
                filter.chapters = [chapter] // 前缀匹配语义由 core 保证（命中下级）
            }
            let list = try await Task.detached { try QvBridge.search("", filter: filter) }.value
            questions = list
            error = nil
        } catch {
            self.error = String(describing: error)
        }
    }
}


struct Tag: View {
    let text: String
    var tint: Color = .gray
    var body: some View {
        Text(text)
            .font(.caption2)
            .foregroundStyle(tint)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(tint.opacity(0.12), in: Capsule())
    }
}

/// iOS 16 没有 ContentUnavailableView（iOS 17+），用占位替代。
struct ContentUnavailableLabel: View {
    let text: String
    var body: some View {
        VStack(spacing: 8) {
            Spacer()
            Image(systemName: "tray")
                .font(.largeTitle)
                .foregroundStyle(.tertiary)
            Text(text)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
