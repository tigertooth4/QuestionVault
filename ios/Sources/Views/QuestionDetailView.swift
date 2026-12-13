import SwiftUI
import Foundation

/// 题目详情：frontmatter 元信息 + 正文（Markdown + KaTeX，全部修复管线）。
struct QuestionDetailView: View {
    let questionId: String

    @State private var record: QuestionRecord?
    @State private var error: String?
    @State private var webHeight: CGFloat = 120

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if let record {
                    metaChips(record.doc.meta)
                    Divider()
                    MathWebView(html: html(for: record), height: $webHeight)
                        .frame(height: max(webHeight, 40))
                } else if let error {
                    ContentUnavailableLabel(text: error)
                } else {
                    ProgressView("加载中…")
                        .frame(maxWidth: .infinity, alignment: .center)
                        .padding(.top, 40)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
        }
        .navigationTitle("题目详情")
        .navigationBarTitleDisplayMode(.inline)
        .task { await load() }
    }

    @ViewBuilder
    private func metaChips(_ meta: QuestionMeta) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                if let t = meta.qtype, !t.isEmpty { Tag(text: t, tint: .blue) }
                if let c = meta.chapter, !c.isEmpty { Tag(text: c, tint: .indigo) }
                if let d = meta.difficulty { Tag(text: "难度 \(d)", tint: .gray) }
                if let s = meta.score { Tag(text: "\(String(format: "%g", s)) 分", tint: .gray) }
                if let src = meta.source, !src.isEmpty {
                    Tag(text: src + (meta.sourceDetail.map { "·\($0)" } ?? ""), tint: .teal)
                }
            }
            if !meta.knowledge.isEmpty {
                HStack(spacing: 6) {
                    Image(systemName: "tag")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    ForEach(meta.knowledge, id: \.self) { k in
                        Tag(text: k, tint: .purple)
                    }
                }
            }
        }
    }

    private func html(for record: QuestionRecord) -> String {
        // 图片目录 = relpath 去掉文件名（相对 questions/），先 URL 编码（JS 不再重复编码目录）
        let dir = (record.relpath as NSString).deletingLastPathComponent
            .addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? ""
        return QvHTML.questionHTML(body: record.doc.body, imageDir: dir)
    }

    private func load() async {
        do {
            record = try await Task.detached { try QvBridge.question(id: questionId) }.value
            error = nil
        } catch {
            self.error = String(describing: error)
        }
    }
}
