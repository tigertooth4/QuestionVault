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

    static func syncStart(fullCheck: Bool) throws {
        try qvSyncStart(fullCheck: fullCheck)
    }

    static func syncCancel() {
        qvSyncCancel()
    }

    static func syncRunning() -> Bool {
        qvSyncRunning()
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
