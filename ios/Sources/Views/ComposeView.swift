import Foundation
import SwiftUI

/// 智能组卷（v0.48.0，lite 版）：
/// 圈范围（章节多选 + 题型/难度过滤）→ 随机抽题 → 逐题换一题 → 保存试卷。
/// 与桌面端组卷工作台同一抽题引擎（core compose.rs draw_from_scope/redraw_one）；
/// 导出 LaTeX 不在 lite 范围（需 tectonic）。
struct ComposeView: View {

    @EnvironmentObject private var vaultStore: VaultStore

    @State private var mode: Mode = .compose
    // 范围
    @State private var selectedChapters: Set<String> = []
    @State private var qtype: String? = nil
    @State private var difficulty: Int? = nil
    @State private var count = 10
    @State private var excludeUsed = true
    // 抽题结果
    @State private var picked: [ComposedQuestion] = []
    @State private var warnings: [String] = []
    @State private var totalScore = 0.0
    @State private var seed: UInt64 = 0
    @State private var banner: String?
    // 存卷
    @State private var showSave = false
    @State private var examName = ""
    @State private var exams: [ExamSpec] = []
    // 结果卡片 webview（列表模式不自适应高度，需显式撑满）
    @State private var webHeight: CGFloat = 600
    @State private var selectedId: String?
    @State private var showDetail = false

    enum Mode: String, CaseIterable { case compose = "组卷", exams = "已存试卷" }

    var body: some View {
        VStack(spacing: 0) {
            Picker("模式", selection: $mode) {
                ForEach(Mode.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)

            if mode == .compose {
                composePane
            } else {
                examListPane
            }
        }
        .navigationTitle("智能组卷")
        .onAppear {
            loadExams()
        }
        .onReceive(VaultStoreRefresh.shared.$token) { _ in
            if mode == .exams { loadExams() }
        }
        .alert("保存试卷", isPresented: $showSave) {
            TextField("试卷名称", text: $examName)
            Button("保存") { saveExam() }
            Button("取消", role: .cancel) {}
        } message: {
            Text("共 \(picked.count) 题，总分 \(String(format: "%g", totalScore))")
        }
    }

    // MARK: 组卷面板

    private var composePane: some View {
        VStack(spacing: 0) {
            List {
                Section {
                    NavigationLink {
                        ChapterPickView(selected: $selectedChapters)
                            .environmentObject(vaultStore)
                    } label: {
                        HStack {
                            Text("章节范围")
                            Spacer()
                            Text(selectedChapters.isEmpty ? "全库" : "已选 \(selectedChapters.count) 章")
                                .foregroundStyle(.secondary)
                        }
                    }
                    Picker("题型", selection: $qtype) {
                        Text("不限").tag(nil as String?)
                        ForEach(vaultStore.stats?.qtypes ?? [], id: \.self) { Text($0).tag($0 as String?) }
                    }
                    Picker("难度", selection: $difficulty) {
                        Text("不限").tag(nil as Int?)
                        ForEach(1...5, id: \.self) { Text("\($0)").tag($0 as Int?) }
                    }
                    Stepper("抽 \(count) 题", value: $count, in: 1...100)
                    Toggle("排除已用过的题", isOn: $excludeUsed)
                    Button("开始抽题") { draw() }
                        .buttonStyle(.borderedProminent)
                        .frame(maxWidth: .infinity, alignment: .center)
                } header: {
                    Text("范围")
                } footer: {
                    Text("在圈定范围内随机抽取；相同种子可复现同一套卷")
                }

                if !warnings.isEmpty {
                    Section {
                        ForEach(warnings, id: \.self) { Text($0).font(.footnote) }
                    }
                }

                if !picked.isEmpty {
                    Section {
                        HStack {
                            Text("共 \(picked.count) 题 · 总分 \(String(format: "%g", totalScore))")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                            Spacer()
                            Button("保存试卷") {
                                examName = "试卷 \(Date().formatted(date: .abbreviated, time: .omitted))"
                                showSave = true
                            }
                            .buttonStyle(.bordered)
                        }
                    } header: {
                        Text("已抽题目")
                    } footer: {
                        Text("卡片与题库列表同款（含公式渲染）；点卡片看详情，点「换一题」替换该题")
                    }
                }

                if let banner {
                    Section {
                        Text(banner).font(.footnote).foregroundStyle(.secondary)
                    }
                }
            }
            .listStyle(.insetGrouped)
            .frame(maxHeight: picked.isEmpty ? .infinity : 320)

            // 抽题结果：复用题库列表的卡片渲染管线（整页 webview + KaTeX），仅多「换一题」按钮
            if !picked.isEmpty {
                MathWebView(
                    html: QvHTML.questionListHTML(picked.map { $0.summary }, rowAction: "换一题"),
                    height: $webHeight,
                    scrollEnabled: true,
                    onNavigate: { qid in
                        selectedId = qid
                        showDetail = true
                    },
                    onAction: { qid in
                        if let idx = picked.firstIndex(where: { $0.id == qid }) {
                            redraw(picked[idx], at: idx)
                        }
                    }
                )
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .navigationDestination(isPresented: $showDetail) {
            if let selectedId {
                QuestionDetailView(questionId: selectedId)
            }
        }
    }

    // MARK: 已存试卷

    private var examListPane: some View {
        Group {
            if exams.isEmpty {
                ContentUnavailableLabel(text: "还没有保存的试卷")
            } else {
                List {
                    ForEach(exams) { e in
                        NavigationLink {
                            ExamDetailView(exam: e)
                        } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                Text(e.name).font(.headline)
                                Text("\(e.questionIds.count) 题 · \(e.created)")
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                            }
                            .padding(.vertical, 2)
                        }
                    }
                    .onDelete(perform: deleteExams)
                }
                .listStyle(.insetGrouped)
            }
        }
    }

    // MARK: 动作

    private func draw() {
        banner = nil
        seed = UInt64(Date().timeIntervalSince1970 * 1000) &+ UInt64.random(in: 0...UInt64.max)
        var req = makeRequest()
        req.seed = seed
        Task.detached {
            do {
                let r = try QvBridge.drawScope(req)
                await MainActor.run {
                    picked = r.questions
                    warnings = r.warnings
                    totalScore = r.totalScore
                }
            } catch {
                await MainActor.run { banner = String(describing: error) }
            }
        }
    }

    private func redraw(_ q: ComposedQuestion, at idx: Int) {
        var req = makeRequest()
        req.count = 1
        req.excludeIds = picked.map { $0.id }
        req.seed = UInt64.random(in: 0...UInt64.max)
        Task.detached {
            do {
                if let one = try QvBridge.redrawOne(req) {
                    await MainActor.run {
                        guard idx < picked.count else { return }
                        picked[idx] = one
                        totalScore = picked.reduce(0) { $0 + ($1.score ?? 0) }
                    }
                } else {
                    await MainActor.run { banner = "范围内没有可替换的题了" }
                }
            } catch {
                await MainActor.run { banner = String(describing: error) }
            }
        }
    }

    private func makeRequest() -> ScopeDrawRequest {
        ScopeDrawRequest(
            chapters: selectedChapters.sorted(),
            qtype: qtype,
            difficulty: difficulty,
            knowledge: nil,
            count: count,
            excludeIds: [],
            excludeUsed: excludeUsed,
            seed: nil
        )
    }

    private func saveExam() {
        let name = examName.trimmingCharacters(in: .whitespaces)
        guard !name.isEmpty else { return }
        let ids = picked.map { $0.id }
        Task.detached {
            do {
                _ = try QvBridge.examCreate(name: name, questionIds: ids)
                await MainActor.run {
                    showSave = false
                    loadExams()
                    mode = .exams
                }
            } catch {
                await MainActor.run { banner = String(describing: error) }
            }
        }
    }

    private func loadExams() {
        Task.detached {
            do {
                let list = try QvBridge.examList()
                await MainActor.run { exams = list }
            } catch {
                await MainActor.run { banner = String(describing: error) }
            }
        }
    }

    private func deleteExams(at offsets: IndexSet) {
        let ids = offsets.map { exams[$0].id }
        Task.detached {
            for id in ids {
                try? QvBridge.examDelete(id: id)
            }
            await MainActor.run { loadExams() }
        }
    }
}

/// 章节多选（圈范围用）：与桌面端组卷工作台的目录勾选同一语义
/// （选中章节命中自身及全部下级——前缀匹配在 Rust 查询层完成）。
private struct ChapterPickView: View {
    @EnvironmentObject private var vaultStore: VaultStore
    @Binding var selected: Set<String>
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        List {
            if !selected.isEmpty {
                Section {
                    Button("清除全部选择（\(selected.count)）") {
                        selected.removeAll()
                    }
                }
            }
            Section {
                ForEach(vaultStore.chapterTree) { node in
                    ChapterRow(node: node, depth: 0, selected: $selected)
                }
            }
        }
        .navigationTitle("选择章节")
        .toolbar {
            ToolbarItem(placement: .navigationBarTrailing) {
                Button("完成") { dismiss() }
            }
        }
    }
}

private struct ChapterRow: View {
    let node: ChapterNode
    let depth: Int
    @Binding var selected: Set<String>

    var body: some View {
        Group {
            if let children = node.children, !children.isEmpty {
                DisclosureGroup {
                    ForEach(children) { child in
                        ChapterRow(node: child, depth: depth + 1, selected: $selected)
                    }
                } label: {
                    rowLabel
                }
            } else {
                rowLabel
            }
        }
    }

    private var rowLabel: some View {
        HStack {
            Text(node.name)
                .padding(.leading, CGFloat(depth) * 14)
            Spacer()
            Text("\(node.count)")
                .font(.footnote)
                .foregroundStyle(.secondary)
            Image(systemName: selected.contains(node.id) ? "checkmark.circle.fill" : "circle")
                .foregroundStyle(selected.contains(node.id) ? QVColors.accent : .secondary)
        }
        .contentShape(Rectangle())
        .onTapGesture {
            if selected.contains(node.id) {
                selected.remove(node.id)
            } else {
                selected.insert(node.id)
            }
        }
    }
}

/// 已存试卷详情（v0.48.7）：按保存时的题目顺序渲染同款卡片（含公式），点卡片进详情。
private struct ExamDetailView: View {
    let exam: ExamSpec

    @State private var questions: [QuestionSummary] = []
    @State private var loading = false
    @State private var error: String?
    @State private var webHeight: CGFloat = 600
    @State private var selectedId: String?
    @State private var showDetail = false

    var body: some View {
        Group {
            if let error {
                ContentUnavailableLabel(text: error)
            } else if loading && questions.isEmpty {
                ProgressView("加载中…")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if questions.isEmpty {
                ContentUnavailableLabel(text: "试卷里没有可显示的题目（可能已被删除）")
            } else {
                MathWebView(
                    html: QvHTML.questionListHTML(questions),
                    height: $webHeight,
                    scrollEnabled: true,
                    onNavigate: { qid in
                        selectedId = qid
                        showDetail = true
                    }
                )
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .navigationTitle(exam.name)
        .toolbar {
            ToolbarItem(placement: .navigationBarTrailing) {
                Text("\(questions.count) 题 · \(String(format: "%g", totalScore)) 分")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
        .navigationDestination(isPresented: $showDetail) {
            if let selectedId {
                QuestionDetailView(questionId: selectedId)
            }
        }
        .task { await load() }
    }

    private var totalScore: Double {
        questions.reduce(0) { $0 + ($1.score ?? 0) }
    }

    private func load() async {
        loading = true
        defer { loading = false }
        do {
            questions = try await Task.detached {
                try QvBridge.questionsByIds(exam.questionIds)
            }.value
            error = nil
        } catch {
            self.error = String(describing: error)
        }
    }
}
