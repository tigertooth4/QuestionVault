import SwiftUI

@main
struct QuestionVaultApp: App {

    @StateObject private var vaultStore = VaultStore()
    @StateObject private var syncStore = SyncStore()

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(vaultStore)
                .environmentObject(syncStore)
                .tint(QVColors.accent)
                .onAppear {
                    syncStore.attachSink()
                    vaultStore.openLastOnLaunch()
                }
        }
    }
}

struct RootView: View {
    @EnvironmentObject private var vaultStore: VaultStore

    var body: some View {
        switch vaultStore.phase {
        case .opened:
            HomeView()
        case .starting:
            ProgressView("正在打开题库…")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        default:
            WelcomeView()
        }
    }
}
