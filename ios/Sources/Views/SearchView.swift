import SwiftUI

/// 全文搜索（CJK bigram FTS，索引覆盖正文，与桌面端一致）。
/// 结果列表与题库列表同机制：整页 webview 行内渲染数学，点行进详情。
/// 注：v0.48.6 起不再是独立标签页——搜索入口并入各级题目列表的下拉搜索框
/// （QuestionListView.searchable，按当前章节层级过滤）；本页暂保留备用。
struct SearchView: View {
    @State private var query = ""
    @State private var results: [QuestionSummary] = []
    @State private var searched = false
    @State private var error: String?
    @State private var webHeight: CGFloat = 600
    @State private var selectedId: String?
    @State private var showDetail = false

    var body: some View {
        Group {
            if let error {
                ContentUnavailableLabel(text: error)
            } else if results.isEmpty {
                ContentUnavailableLabel(
                    text: searched ? "没有命中「\(query)」的题目" : "输入关键词，回车搜索正文、题号…"
                )
            } else {
                MathWebView(
                    html: QvHTML.questionListHTML(results),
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
        .navigationTitle("搜索")
        .navigationDestination(isPresented: $showDetail) {
            if let selectedId {
                QuestionDetailView(questionId: selectedId)
            }
        }
        .searchable(text: $query, prompt: "搜索正文、题号…")
        .onSubmit(of: .search) {
            Task { await runSearch() }
        }
        .onChange(of: query) { _ in
            // 清空 query 时回到空白态；输入变化不自动搜（回车/搜索键触发）
            if query.isEmpty {
                results = []
                searched = false
            }
        }
    }

    private func runSearch() async {
        let q = query
        guard !q.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        do {
            let list = try await Task.detached {
                try QvBridge.search(q, filter: SearchFilter())
            }.value
            results = list
            searched = true
            error = nil
        } catch {
            self.error = String(describing: error)
        }
    }
}
