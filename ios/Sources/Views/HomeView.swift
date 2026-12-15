import SwiftUI

/// 主界面：题库浏览 / 搜索 / 智能组卷 / 导入 / 题库助手 / 设置。
struct HomeView: View {
    var body: some View {
        TabView {
            NavigationStack {
                BrowseView()
            }
            .tabItem { Label("题库", systemImage: "books.vertical") }
            NavigationStack {
                SearchView()
            }
            .tabItem { Label("搜索", systemImage: "magnifyingglass") }
            NavigationStack {
                ComposeView()
            }
            .tabItem { Label("组卷", systemImage: "rectangle.and.pencil.and.ellipsis") }
            NavigationStack {
                ImportView()
            }
            .tabItem { Label("导入", systemImage: "tray.and.arrow.down") }
            NavigationStack {
                AssistantView()
            }
            .tabItem { Label("助手", systemImage: "bubble.left.and.text.bubble.right") }
            NavigationStack {
                SettingsView()
            }
            .tabItem { Label("设置", systemImage: "gearshape") }
        }
    }
}
