import SwiftUI

/// 题库标签页：全部题目 + 章节树。
struct BrowseView: View {
    @EnvironmentObject private var vaultStore: VaultStore

    var body: some View {
        List {
            Section {
                NavigationLink {
                    QuestionListView(chapter: nil, title: "全部题目")
                } label: {
                    HStack {
                        Label("全部题目", systemImage: "tray.full")
                        Spacer()
                        if let total = vaultStore.stats?.questionCount {
                            Text("\(total)")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }
            if !vaultStore.chapterTree.isEmpty {
                Section("章节") {
                    OutlineGroup(vaultStore.chapterTree, children: \.children) { node in
                        NavigationLink {
                            QuestionListView(chapter: node.id, title: node.name)
                        } label: {
                            HStack {
                                Text(node.name)
                                Spacer()
                                Text("\(node.count)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .padding(.horizontal, 7)
                                    .padding(.vertical, 2)
                                    .background(Color.qvBadge, in: Capsule())
                            }
                        }
                    }
                }
            }
        }
        .navigationTitle(vaultStore.vaultName.isEmpty ? "题库" : vaultStore.vaultName)
        .refreshable {
            vaultStore.rescan()
        }
    }
}
