import SwiftUI

/// 主界面（v0.48.6）：题库 / 智能组卷 / 导入 / 题库助手（抽屉）/ 设置。
/// 「搜索」标签页取消——搜索框并入各级题目列表（下拉到头出现，QuestionListView.searchable）；
/// 「助手」标签不占页面，选中即向上弹出对话抽屉（.sheet + 底部停靠高度）。
struct HomeView: View {
    @State private var selection = 0
    @State private var lastSelection = 0
    @State private var showAssistant = false

    var body: some View {
        TabView(selection: $selection) {
            NavigationStack {
                BrowseView()
            }
            .tabItem { Label("题库", systemImage: "books.vertical") }
            .tag(0)
            NavigationStack {
                ComposeView()
            }
            .tabItem { Label("组卷", systemImage: "rectangle.and.pencil.and.ellipsis") }
            .tag(1)
            NavigationStack {
                ImportView()
            }
            .tabItem { Label("导入", systemImage: "tray.and.arrow.down") }
            .tag(2)
            NavigationStack {
                SettingsView()
            }
            .tabItem { Label("设置", systemImage: "gearshape") }
            .tag(3)
            // 助手：占位页（Color.clear），选中不切换页面，改弹抽屉；选择态立即回退到上次标签
            Color.clear
                .tabItem { Label("助手", systemImage: "bubble.left.and.text.bubble.right") }
                .tag(4)
        }
        .onChange(of: selection) { newValue in
            if newValue == 4 {
                showAssistant = true
                selection = lastSelection
            } else {
                lastSelection = newValue
            }
        }
        .sheet(isPresented: $showAssistant) {
            AssistantDrawerView()
                .presentationDetents([.medium, .large])
        }
    }
}

/// 题库助手抽屉：从底部向上弹出（medium 高度可上拉到 large），
/// 内容与审批流程与助手页完全一致（复用 AssistantView），加「完成」关闭。
struct AssistantDrawerView: View {
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            AssistantView()
                .toolbar {
                    ToolbarItem(placement: .navigationBarTrailing) {
                        Button("完成") { dismiss() }
                    }
                }
        }
    }
}
