import SwiftUI

/// 题库助手聊天页（v0.48.0）：消息气泡（Markdown + KaTeX 渲染）、
/// 流式输出、停止、清会话、写操作审批弹窗。
struct AssistantView: View {

    @StateObject private var store = AssistantStore.shared
    @State private var input = ""
    @State private var scrollTo: UUID?
    @FocusState private var inputFocused: Bool

    var body: some View {
        VStack(spacing: 0) {
            if store.messages.isEmpty {
                emptyState
            } else {
                messageList
            }
            inputBar
        }
        .navigationTitle("题库助手")
        .toolbar {
            ToolbarItem(placement: .navigationBarTrailing) {
                if !store.messages.isEmpty {
                    Button("清空") { store.clearSession() }
                        .disabled(store.running)
                }
            }
        }
        .confirmationDialog(
            "助手请求写操作",
            isPresented: Binding(
                get: { store.pendingApproval != nil },
                set: { if !$0 { store.approve(allow: false) } }
            ),
            titleVisibility: .visible
        ) {
            Button("允许") { store.approve(allow: true) }
            Button("拒绝", role: .cancel) { store.approve(allow: false) }
        } message: {
            if let p = store.pendingApproval {
                Text(approvalText(p))
            }
        }
    }

    private var emptyState: some View {
        VStack(spacing: 12) {
            Spacer()
            Image(systemName: "bubble.left.and.text.bubble.right")
                .font(.system(size: 40))
                .foregroundStyle(.secondary)
            Text("向题库提问、让它帮你找题、改题\n需要先在「设置 → 大模型」里配置模型")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            Spacer()
        }
    }

    private var messageList: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 10) {
                    ForEach(store.messages) { m in
                        MessageBubble(message: m)
                            .id(m.id)
                    }
                    if store.running {
                        HStack {
                            ProgressView()
                                .scaleEffect(0.8)
                            Text("助手正在回复…")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                            Spacer()
                        }
                        .id("typing")
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
            }
            .onChange(of: store.messages.count) { _ in
                if let last = store.messages.last?.id {
                    proxy.scrollTo(last, anchor: .bottom)
                }
            }
            .onChange(of: store.messages.last?.text.count) { _ in
                if let last = store.messages.last?.id {
                    proxy.scrollTo(last, anchor: .bottom)
                }
            }
        }
    }

    private var inputBar: some View {
        VStack(spacing: 0) {
            if let banner = store.banner {
                Text(banner)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 4)
            }
            HStack(alignment: .bottom, spacing: 8) {
                TextField("提问…", text: $input, axis: .vertical)
                    .lineLimit(1...5)
                    .focused($inputFocused)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .background(Color(.secondarySystemBackground))
                    .clipShape(RoundedRectangle(cornerRadius: 18))

                if store.running {
                    Button { store.stop() } label: {
                        Image(systemName: "stop.circle.fill")
                            .font(.system(size: 28))
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(.red)
                } else {
                    Button {
                        store.send(input)
                        input = ""
                    } label: {
                        Image(systemName: "arrow.up.circle.fill")
                            .font(.system(size: 28))
                    }
                    .buttonStyle(.plain)
                    .disabled(input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
        }
        .background(.bar)
    }

    private func approvalText(_ p: PendingApproval) -> String {
        var s = p.summary
        if p.affected > 0 { s += "\n影响 \(p.affected) 题" }
        if let d = p.detail, !d.isEmpty { s += "\n\(d)" }
        return s
    }
}

/// 单条消息：用户右对齐纯文本；助手左对齐 Markdown + KaTeX（复用题目渲染管线）。
private struct MessageBubble: View {
    let message: AssistantMessage
    @State private var height: CGFloat = 40

    var body: some View {
        HStack(alignment: .top) {
            if message.role == "user" { Spacer(minLength: 40) }
            VStack(alignment: message.role == "user" ? .trailing : .leading, spacing: 4) {
                if message.role == "user" {
                    Text(message.text)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .background(QVColors.accent.opacity(0.18), in: RoundedRectangle(cornerRadius: 14))
                } else {
                    MathWebView(
                        html: QvHTML.questionHTML(body: message.text, imageDir: ""),
                        height: $height
                    )
                    .frame(height: max(height, 24))
                    if !message.tools.isEmpty {
                        Text(message.tools.map { "[\($0)]" }.joined(separator: " "))
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            if message.role != "user" { Spacer(minLength: 40) }
        }
        .foregroundStyle(message.isError ? Color.red : Color.primary)
    }
}
