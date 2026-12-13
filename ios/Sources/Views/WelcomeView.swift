import SwiftUI

/// 无题库时的欢迎页：一键创建默认题库（Documents/QuestionVault，文件 App 可见）。
struct WelcomeView: View {
    @EnvironmentObject private var vaultStore: VaultStore

    var body: some View {
        VStack(spacing: 20) {
            Spacer()
            if let icon = UIImage(named: "AppIcon") {
                Image(uiImage: icon)
                    .resizable()
                    .frame(width: 88, height: 88)
                    .cornerRadius(20)
            }
            Text("集题 QuestionVault")
                .font(.title2)
                .fontWeight(.semibold)
            Text("题库保存在本应用的「文件」文件夹中，\n可通过 WebDAV 与桌面端同步。")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            if case .busy(let msg) = vaultStore.phase {
                ProgressView(msg)
                    .padding(.top, 8)
            } else {
                Button("创建题库") {
                    vaultStore.createDefaultVault()
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .padding(.top, 8)
            }
            if let err = vaultStore.errorMessage {
                Text(err)
                    .font(.footnote)
                    .foregroundStyle(.red)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal)
            }
            Spacer()
        }
        .padding()
    }
}
