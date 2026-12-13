import SwiftUI

/// 全文搜索（CJK bigram FTS，索引覆盖正文，与桌面端一致）。
struct SearchView: View {
    @State private var query = ""
    @State private var results: [QuestionSummary] = []
    @State private var searched = false
    @State private var error: String?

    var body: some View {
        List(results) { q in
            NavigationLink {
                QuestionDetailView(questionId: q.id)
            } label: {
                QuestionRowView(question: q)
            }
        }
        .overlay {
            if searched && results.isEmpty && error == nil {
                ContentUnavailableLabel(text: "没有命中「\(query)」的题目")
            }
        }
        .navigationTitle("搜索")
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
