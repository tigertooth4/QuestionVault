import Foundation

/// qv-ffi（UniFFI）生成的底层接口的 Swift 封装：
/// JSON 编解码、设置对象的保真往返（未知字段不丢）、后台线程约定注释。
enum QvBridge {

    private static let decoder = JSONDecoder()
    private static let encoder = JSONEncoder()

    static func decode<T: Decodable>(_ type: T.Type, from json: String) throws -> T {
        try decoder.decode(T.self, from: Data(json.utf8))
    }

    static func encodeString<T: Encodable>(_ value: T) throws -> String {
        String(decoding: try encoder.encode(value), as: UTF8.self)
    }

    // MARK: 题库

    /// 打开最近使用的题库；无可用题库返回 nil（停在欢迎页）。
    static func openLastVault() throws -> OpenResult? {
        try qvOpenLastVault().map { try decode(OpenResult.self, from: $0) }
    }

    /// 打开（必要时创建）容器默认题库 Documents/QuestionVault。
    static func openDefaultVault() throws -> OpenResult {
        try decode(OpenResult.self, from: qvOpenDefaultVault())
    }

    /// 已注册题库列表（切换题库用）。
    static func listVaults() throws -> [VaultEntry] {
        try decode([VaultEntry].self, from: qvListVaults())
    }

    /// 切换到指定路径的题库。
    static func openVault(path: String) throws -> OpenResult {
        try decode(OpenResult.self, from: qvOpenVault(path: path))
    }

    /// 新建 named 题库并打开。
    static func createVault(name: String) throws -> OpenResult {
        try decode(OpenResult.self, from: qvCreateVault(name: name))
    }

    /// 重命名当前题库目录并重开。
    static func renameVault(name: String) throws -> OpenResult {
        try decode(OpenResult.self, from: qvRenameVault(newName: name))
    }

    /// 远端一级题库目录名（选取要同步的题库）。
    static func syncRemoteVaults() throws -> [String] {
        try decode([String].self, from: qvSyncRemoteVaults())
    }

    /// 按 id 列表取题目摘要（保持顺序），已存试卷详情用。
    static func questionsByIds(_ ids: [String]) throws -> [QuestionSummary] {
        try decode([QuestionSummary].self, from: qvQuestionsByIds(idsJson: try encodeString(ids)))
    }

    /// 设置远端题库名覆盖（空串 = 跟随本地目录名）。
    static func setSyncVaultOverride(_ name: String) {
        qvSetSyncVaultOverride(name: name)
    }

    static func vaultStats() throws -> VaultStats {
        try decode(VaultStats.self, from: qvVaultStats())
    }

    // MARK: 浏览 / 搜索 / 详情

    static func search(_ query: String, filter: SearchFilter) throws -> [QuestionSummary] {
        let filterJson = try encodeString(filter)
        return try decode([QuestionSummary].self, from: qvSearch(query: query, filterJson: filterJson))
    }

    static func question(id: String) throws -> QuestionRecord? {
        try decode(QuestionRecord?.self, from: qvQuestion(id: id))
    }

    static func knowledgeTags() throws -> [KnowledgeTag] {
        try decode([KnowledgeTag].self, from: qvKnowledgeTags())
    }

    // MARK: 设置（raw object 往返：桌面端新增字段不会被 iPhone 版丢掉）

    static func settingsObject() throws -> [String: Any] {
        let s = try qvSettings()
        return try (JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String: Any]) ?? [:]
    }

    @discardableResult
    static func saveSettingsObject(_ obj: [String: Any]) throws -> [String: Any] {
        let data = try JSONSerialization.data(withJSONObject: obj)
        let saved = try qvSaveSettings(settingsJson: String(decoding: data, as: UTF8.self))
        return try (JSONSerialization.jsonObject(with: Data(saved.utf8)) as? [String: Any]) ?? [:]
    }

    /// 读取 WebDAV 配置段（未配置返回 nil）。
    static func webdavSettings() throws -> [String: Any]? {
        try settingsObject()["webdav"] as? [String: Any]
    }

    /// 只改 WebDAV 配置段，其余设置原样写回。
    static func saveWebdavSettings(_ webdav: [String: Any]?) throws {
        var obj = try settingsObject()
        if let webdav {
            obj["webdav"] = webdav
        } else {
            obj.removeValue(forKey: "webdav")
        }
        try saveSettingsObject(obj)
    }

    // MARK: 同步（会联网：test/status 请放在后台线程调用；start 内部自起后台线程）

    static func syncTest() throws -> DavTestResult {
        try decode(DavTestResult.self, from: qvSyncTest())
    }

    static func syncStatus() throws -> SyncStatusResult {
        try decode(SyncStatusResult.self, from: qvSyncStatus())
    }

    static func syncStart(fullCheck: Bool, direction: QvSyncDirection = .merge) throws {
        try qvSyncStart(fullCheck: fullCheck, direction: direction.rawValue)
    }

    static func syncPreview(direction: QvSyncDirection) throws -> MirrorPreview {
        try decode(MirrorPreview.self, from: qvSyncPreview(direction: direction.rawValue))
    }

    static func syncCancel() {
        qvSyncCancel()
    }

    static func syncRunning() -> Bool {
        qvSyncRunning()
    }

    /// 从 WebDAV 拉取应用设置（覆盖本机，设备专属字段保留）。会联网，后台线程调用。
    static func settingsPull() throws -> SettingsSyncOutcome {
        try decode(SettingsSyncOutcome.self, from: qvSettingsPull())
    }

    /// 把当前本机设置上传覆盖 WebDAV。会联网，后台线程调用。
    static func settingsPush() throws -> SettingsSyncOutcome {
        try decode(SettingsSyncOutcome.self, from: qvSettingsPush())
    }

    // MARK: 题库助手（后台线程约定同桌面端：send 内部自起线程）

    static func assistantSend(text: String, selected: [String] = []) throws {
        let ids = try encodeString(selected)
        try qvAssistantSend(text: text, selectedJson: ids)
    }

    static func assistantStop() { qvAssistantStop() }

    static func assistantApprove(id: UInt64, allow: Bool) { qvAssistantApprove(approvalId: id, allow: allow) }

    static func assistantClearSession() { qvAssistantClearSession() }

    static func assistantRunning() -> Bool { qvAssistantRunning() }

    // MARK: 智能组卷

    static func examList() throws -> [ExamSpec] {
        try decode([ExamSpec].self, from: qvExamList())
    }

    static func examCreate(name: String, questionIds: [String]) throws -> ExamSpec {
        let ids = try encodeString(questionIds)
        return try decode(ExamSpec.self, from: qvExamCreate(name: name, questionIdsJson: ids))
    }

    static func examDelete(id: String) throws {
        try qvExamDelete(id: id)
    }

    static func drawScope(_ req: ScopeDrawRequest) throws -> ComposeResult {
        let json = try encodeString(req)
        return try decode(ComposeResult.self, from: qvDrawScope(reqJson: json))
    }

    static func redrawOne(_ req: ScopeDrawRequest) throws -> ComposedQuestion? {
        let json = try encodeString(req)
        guard let s = try qvRedrawOne(reqJson: json) else { return nil }
        return try decode(ComposedQuestion.self, from: s)
    }

    // MARK: 导入 / 待入库（start 内部自起后台线程）

    static func importStart(
        jobId: String,
        images: [String],
        source: String,
        sourceDetail: String,
        screenExercises: Bool,
        skipExamples: Bool
    ) throws {
        let paths = try encodeString(images)
        try qvImportStart(
            jobId: jobId,
            imagesJson: paths,
            source: source,
            sourceDetail: sourceDetail,
            screenExercises: screenExercises,
            skipExamples: skipExamples
        )
    }

    static func importCancel() { qvImportCancel() }

    static func importRunning() -> Bool { qvImportRunning() }

    static func inboxList() throws -> [InboxItem] {
        try decode([InboxItem].self, from: qvInboxList())
    }

    static func inboxAccept(batch: String, questionId: String, chapter: String = "") throws {
        try qvInboxAccept(batch: batch, questionId: questionId, chapter: chapter)
    }

    static func inboxAcceptAll() throws -> Int {
        Int(try qvInboxAcceptAll())
    }

    static func inboxDiscard(batch: String, questionId: String) throws {
        try qvInboxDiscard(batch: batch, questionId: questionId)
    }

    /// 待入库题目的 Markdown 原文
    static func inboxQuestion(batch: String, questionId: String) throws -> String {
        try qvInboxQuestion(batch: batch, questionId: questionId)
    }
}

/// Rust → Swift 事件出口。Rust 持有它（Box），Swift 用闭包接到 SyncStore。
final class QvEventSinkImpl: QvEventSink {
    var handler: (String) -> Void
    init(handler: @escaping (String) -> Void) {
        self.handler = handler
    }
    func onEvent(eventJson: String) {
        handler(eventJson)
    }
}
