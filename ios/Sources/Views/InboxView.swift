import Foundation
import SwiftUI

/// 待入库队列（v0.48.0）：确认入库 / 丢弃 / 全部入库。
/// 题目正文用题目详情同款渲染管线；图片经 qvinbox:// 从题库 inbox 目录直读。
struct InboxView: View {

    @StateObject private var store = ImportStore.shared
    @State private var detailItem: InboxItem?

    var body: some View {
        Group {
            if store.inboxLoading && store.inboxItems.isEmpty {
                ProgressView("加载中…")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if store.inboxItems.isEmpty {
                ContentUnavailableLabel(text: "待入库队列为空\n导入完成后题目会先进入这里，确认后才进题库")
            } else {
                List {
                    ForEach(store.inboxItems) { item in
                        inboxRow(item)
                            .contentShape(Rectangle())
                            .onTapGesture { detailItem = item }
                            .swipeActions(edge: .trailing, allowsFullSwipe: true) {
                                Button("丢弃", role: .destructive) { store.discard(item) }
                            }
                            .swipeActions(edge: .leading, allowsFullSwipe: true) {
                                Button("入库") { store.accept(item) }
                                    .tint(.green)
                            }
                    }
                }
                .listStyle(.insetGrouped)
            }
        }
        .navigationTitle("待入库（\(store.inboxItems.count)）")
        .toolbar {
            if !store.inboxItems.isEmpty {
                ToolbarItem(placement: .navigationBarTrailing) {
                    Button("全部入库") { store.acceptAll() }
                }
            }
        }
        .onAppear { store.loadInbox() }
        .sheet(item: $detailItem) { item in
            NavigationStack {
                InboxQuestionView(item: item)
            }
        }
    }

    private func inboxRow(_ item: InboxItem) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                if let t = item.qtype { Tag(text: t, tint: .blue) }
                if let c = item.chapter { Tag(text: c, tint: .indigo) }
                if let sim = item.similarity {
                    Tag(text: String(format: "疑似重复 %.0f%%", sim * 100), tint: .orange)
                }
                Spacer()
            }
            Text(item.snippet)
                .font(.callout)
                .lineLimit(3)
        }
        .padding(.vertical, 2)
    }
}

/// 待入库题目详情：Markdown + 图片（qvinbox://），确认/丢弃。
private struct InboxQuestionView: View {
    let item: InboxItem
    @StateObject private var store = ImportStore.shared
    @State private var bodyText: String?
    @State private var error: String?
    @State private var webHeight: CGFloat = 120
    @State private var chapter = ""

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if let bodyText {
                    MathWebView(html: html(for: bodyText), height: $webHeight)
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
        .navigationTitle("题目预览")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItemGroup(placement: .navigationBarTrailing) {
                Button("丢弃", role: .destructive) {
                    store.discard(item)
                    dismiss()
                }
                Button("确认入库") {
                    store.accept(item, chapter: chapter.trimmingCharacters(in: .whitespaces))
                    dismiss()
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .safeAreaInset(edge: .bottom) {
            HStack {
                TextField("章节（留空用识别结果）", text: $chapter)
                    .textFieldStyle(.roundedBorder)
                    .autocapitalization(.none)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .background(.bar)
        }
        .task { await load() }
    }

    @Environment(\.dismiss) private var dismiss

    private func html(for md: String) -> String {
        // 图片目录 = inbox/<batch>/q_<id>（相对题库根），经 qvinbox:// 直读
        let dir = "inbox/\(item.batch)/q_\(item.questionId)"
            .addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? ""
        return QvHTML.questionHTML(body: md, imageDir: dir, scheme: "qvinbox")
    }

    private func load() async {
        do {
            let md = try await Task.detached {
                try QvBridge.inboxQuestion(batch: item.batch, questionId: item.questionId)
            }.value
            bodyText = md
            chapter = item.chapter ?? ""
            error = nil
        } catch {
            self.error = String(describing: error)
        }
    }
}
