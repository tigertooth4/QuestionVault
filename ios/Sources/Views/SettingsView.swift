import SwiftUI

/// 设置：WebDAV 同步（与桌面端同步设置页对齐）、题库信息、关于。
struct SettingsView: View {
    @EnvironmentObject private var vaultStore: VaultStore
    @EnvironmentObject private var syncStore: SyncStore

    var body: some View {
        Form {
            syncSection
            vaultSection
            aboutSection
        }
        .navigationTitle("设置")
        .onAppear {
            syncStore.loadSettings()
            syncStore.refreshStatus()
        }
        .onDisappear {
            syncStore.saveSettings()
        }
    }

    // MARK: 同步

    private var syncSection: some View {
        Section {
            TextField("服务器地址（如 https://dav.jianguoyun.com/dav）", text: $syncStore.serverUrl)
                .keyboardType(.URL)
                .autocapitalization(.none)
                .disableAutocorrection(true)
            TextField("用户名", text: $syncStore.username)
                .autocapitalization(.none)
                .disableAutocorrection(true)
            SecureField("密码（坚果云为应用密码）", text: $syncStore.password)
            TextField("远程目录（如 /QuestionVault，可留空）", text: $syncStore.remoteDir)
                .autocapitalization(.none)
                .disableAutocorrection(true)
            Toggle("同步前全量校验远端", isOn: $syncStore.fullCheck)

            HStack(spacing: 12) {
                Button("测试连接") {
                    syncStore.saveSettings()
                    syncStore.testConnection()
                }
                .disabled(syncStore.running)

                Spacer()

                if syncStore.running {
                    Button("取消", role: .destructive) {
                        syncStore.cancelSync()
                    }
                } else {
                    Button("立即同步") {
                        syncStore.startSync()
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(!syncStore.configured)
                }
            }
            .padding(.top, 4)

            if syncStore.running {
                VStack(alignment: .leading, spacing: 6) {
                    ProgressView(value: syncStore.total > 0 ? Double(syncStore.done) / Double(syncStore.total) : 0)
                    HStack {
                        Text(syncStore.phase)
                        if syncStore.total > 0 {
                            Text("\(syncStore.done)/\(syncStore.total)")
                        }
                    }
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    if !syncStore.notice.isEmpty {
                        Text(syncStore.notice)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                }
            }

            if let banner = syncStore.banner {
                Text(banner)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }

            HStack {
                StatusDot(state: syncStore.statusState)
                Text(syncStore.statusMessage.isEmpty ? "未检查" : syncStore.statusMessage)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        } header: {
            Text("WebDAV 同步")
        } footer: {
            Text("与桌面端同一同步引擎：mtime 新者胜、两端都改动双份保留、删除不传播。大题库首次同步请插电并保持在应用内。")
        }
    }

    // MARK: 题库信息

    private var vaultSection: some View {
        Section("题库") {
            LabeledContent("名称", value: vaultStore.vaultName)
            LabeledContent("路径") {
                Text(vaultStore.vaultPath)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
            }
            if let stats = vaultStore.stats {
                LabeledContent("题目", value: "\(stats.questionCount)")
                LabeledContent("章节", value: "\(stats.chapters.count)")
            }
        }
    }

    // MARK: 关于

    private var aboutSection: some View {
        Section("关于") {
            LabeledContent("版本", value: QVVersion.string)
            LabeledContent("公式渲染", value: "KaTeX 0.19（离线）")
        }
    }
}

private struct StatusDot: View {
    let state: QvSyncState
    var color: Color {
        switch state {
        case .synced: return QVColors.synced
        case .pending: return QVColors.pending
        case .error: return QVColors.error
        case .unconfigured, .unknown: return .gray
        }
    }
    var body: some View {
        Circle()
            .fill(color)
            .frame(width: 8, height: 8)
    }
}
