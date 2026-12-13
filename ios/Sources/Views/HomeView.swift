import SwiftUI

/// 主界面：题库浏览 / 搜索 / 设置 三个标签页。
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
                SettingsView()
            }
            .tabItem { Label("设置", systemImage: "gearshape") }
        }
    }
}
