import SwiftUI

/// 题目列表：按章节（含全部下级，与桌面端筛选语义一致）或全部。
struct QuestionListView: View {
    let chapter: String?
    let title: String

    @State private var questions: [QuestionSummary] = []
    @State private var loading = false
    @State private var error: String?

    var body: some View {
        Group {
            if let error {
                ContentUnavailableLabel(text: error)
            } else if loading && questions.isEmpty {
                ProgressView("加载中…")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if questions.isEmpty {
                ContentUnavailableLabel(text: "本范围还没有题目")
            } else {
                List(questions) { q in
                    NavigationLink {
                        QuestionDetailView(questionId: q.id)
                    } label: {
                        QuestionRowView(question: q)
                    }
                }
            }
        }
        .navigationTitle(title)
        .task { await load() }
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

/// 列表行：正文片段 + 元信息（与桌面端纯文本场景一致用 snippet；数学渲染在详情页）。
struct QuestionRowView: View {
    let question: QuestionSummary

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(question.snippet.isEmpty ? question.body : question.snippet)
                .font(.callout)
                .lineLimit(3)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 8) {
                if let t = question.qtype, !t.isEmpty {
                    Tag(text: t, tint: .blue)
                }
                if let d = question.difficulty {
                    Tag(text: "难度 \(d)", tint: .gray)
                }
                if let s = question.source, !s.isEmpty {
                    Tag(text: s, tint: .teal)
                }
                Spacer(minLength: 0)
            }
        }
        .padding(.vertical, 2)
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
