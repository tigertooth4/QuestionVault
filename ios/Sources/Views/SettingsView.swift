import SwiftUI

/// 设置：WebDAV 同步（与桌面端同步设置页对齐）、题库信息、关于。
struct SettingsView: View {
    @EnvironmentObject private var vaultStore: VaultStore
    @EnvironmentObject private var syncStore: SyncStore

    var body: some View {
        Form {
            syncSection
            settingsSyncSection
            llmSection
            assistantSection
            ocrSection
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
        .confirmationDialog(
            "确认同步",
            isPresented: Binding(
                get: { syncStore.pendingPreview != nil },
                set: { if !$0 { syncStore.pendingPreview = nil } }
            ),
            titleVisibility: .visible
        ) {
            Button("继续同步", role: .destructive) { syncStore.confirmMirrorSync() }
            Button("取消", role: .cancel) { syncStore.pendingPreview = nil }
        } message: {
            if let p = syncStore.pendingPreview {
                Text(syncStore.previewText(p.preview, direction: p.direction))
            }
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

            Picker("同步方式", selection: $syncStore.direction) {
                ForEach(QvSyncDirection.allCases) { Text($0.label).tag($0) }
            }
            Text(syncStore.direction.help)
                .font(.footnote)
                .foregroundStyle(.secondary)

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
                    Button(syncStore.direction == .merge ? "立即同步" : "预览并同步") {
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
            Text("三种方式与桌面端一致：双向合并按修改时间新者胜、不传播删除；两种镜像方式会先显示预览，删除数超过对侧一半会被防误删保护阻止。")
        }
    }

    // MARK: 设置同步（独立于题库同步）

    private var settingsSyncSection: some View {
        Section {
            HStack(spacing: 12) {
                Button(syncStore.settingsSyncBusy ? "拉取中…" : "从 WebDAV 拉取设置") {
                    syncStore.pullSettings()
                }
                .disabled(syncStore.settingsSyncBusy || !syncStore.configured)
                Spacer()
                Button(syncStore.settingsSyncBusy ? "上传中…" : "上传设置到 WebDAV") {
                    syncStore.pushSettings()
                }
                .disabled(syncStore.settingsSyncBusy || !syncStore.configured)
            }
        } header: {
            Text("设置同步")
        } footer: {
            Text("同步大模型、助手、OCR 与自定义来源配置；WebDAV 凭据等设备专属设置保留在本机")
        }
    }

    // MARK: 大模型（助手与导入的前提）

    private var llmSection: some View {
        Section {
            TextField("接口地址（如 https://api.deepseek.com/v1）", text: $syncStore.llmBaseUrl)
                .keyboardType(.URL)
                .autocapitalization(.none)
                .disableAutocorrection(true)
            SecureField("API Key", text: $syncStore.llmApiKey)
            TextField("模型名（结构化/分段用）", text: $syncStore.llmModel)
                .autocapitalization(.none)
                .disableAutocorrection(true)
            TextField("视觉模型（转写图片/PDF 页）", text: $syncStore.llmVisionModel)
                .autocapitalization(.none)
                .disableAutocorrection(true)
        } header: {
            Text("大模型")
        } footer: {
            Text("OpenAI 兼容接口。题库助手与拍照/PDF 导入共用这套配置")
        }
    }

    // MARK: 助手

    private var assistantSection: some View {
        Section {
            TextField("助手专用模型（留空用上面的模型）", text: $syncStore.assistantModel)
                .autocapitalization(.none)
                .disableAutocorrection(true)
            Picker("写权限模式", selection: $syncStore.assistantWriteMode) {
                Text("每次询问").tag("ask")
                Text("自动执行").tag("yolo")
                Text("只读").tag("readonly")
            }
            if syncStore.assistantWriteMode == "ask" {
                Stepper("免确认上限：\(syncStore.assistantWriteThreshold) 题",
                        value: $syncStore.assistantWriteThreshold, in: 1...50)
            }
        } header: {
            Text("题库助手")
        } footer: {
            Text("询问模式：影响超过上限的写操作会弹窗确认；只读模式不开放写工具")
        }
    }

    // MARK: OCR

    private var ocrSection: some View {
        Section {
            Picker("转写方式", selection: $syncStore.ocrMode) {
                Text("PaddleOCR 云服务（默认）").tag("paddle_cloud")
                Text("视觉大模型").tag("vision_llm")
            }
            if syncStore.ocrMode == "paddle_cloud" {
                SecureField("Access Token（aistudio.baidu.com/paddleocr/task）", text: $syncStore.ocrCloudToken)
                TextField("API 端点（留空用官方默认）", text: $syncStore.ocrCloudApiUrl)
                    .keyboardType(.URL)
                    .autocapitalization(.none)
                    .disableAutocorrection(true)
            }
        } header: {
            Text("OCR")
        } footer: {
            Text("iPhone 版不支持桌面端的本地 PaddleOCR 服务（需 Python 环境）")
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
