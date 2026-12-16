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
        .toolbar {
            // v0.48.5：章节树排序切换（名称 / 题目数）
            ToolbarItem(placement: .navigationBarTrailing) {
                Menu {
                    Button(vaultStore.chapterSortByCount ? "按名称" : "✓ 按名称") {
                        vaultStore.setChapterSort(byCount: false)
                    }
                    Button(vaultStore.chapterSortByCount ? "✓ 按题目数" : "按题目数") {
                        vaultStore.setChapterSort(byCount: true)
                    }
                } label: {
                    Image(systemName: "arrow.up.arrow.down")
                }
            }
        }
        .refreshable {
            vaultStore.rescan()
        }
    }
}
