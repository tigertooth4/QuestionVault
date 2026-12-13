import Foundation

// MARK: - 题库

struct OpenResult: Codable {
    let name: String
    let path: String
    let stats: VaultStats
}

struct VaultStats: Codable {
    let questionCount: Int
    let inboxCount: Int
    let examCount: Int
    let chapters: [ChapterStat]
    let qtypes: [String]
    let sources: [SourceStat]?

    enum CodingKeys: String, CodingKey {
        case questionCount = "question_count"
        case inboxCount = "inbox_count"
        case examCount = "exam_count"
        case chapters, qtypes, sources
    }
}

struct ChapterStat: Codable {
    let chapter: String
    let count: Int
}

struct SourceStat: Codable {
    let source: String
    let count: Int
    let details: [SourceDetailStat]?
}

struct SourceDetailStat: Codable {
    let detail: String
    let count: Int
}

// MARK: - 题目

struct QuestionSummary: Codable, Identifiable {
    let id: String
    let relpath: String
    let qtype: String?
    let chapter: String?
    let difficulty: Int?
    let score: Double?
    let source: String?
    let sourceDetail: String?
    /// 纯文本片段（列表行用，与桌面端纯文本场景一致）
    let snippet: String
    /// 前 2000 字符（保留公式），列表渲染数学用；iPhone 版列表暂用 snippet
    let body: String
    let knowledge: [String]

    enum CodingKeys: String, CodingKey {
        case id, relpath, qtype, chapter, difficulty, score, source, snippet, body, knowledge
        case sourceDetail = "source_detail"
    }
}

struct QuestionRecord: Codable {
    let relpath: String
    let doc: QuestionDoc
}

struct QuestionDoc: Codable {
    let meta: QuestionMeta
    let body: String
}

struct QuestionMeta: Codable {
    let id: String
    let qtype: String?
    let source: String?
    let sourceDetail: String?
    let chapter: String?
    let knowledge: [String]
    let difficulty: Int?
    let score: Double?
    let hasImages: Bool

    enum CodingKeys: String, CodingKey {
        case id, source, chapter, knowledge, difficulty, score
        case qtype = "type"
        case sourceDetail = "source_detail"
        case hasImages = "has_images"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        qtype = try c.decodeIfPresent(String.self, forKey: .qtype)
        source = try c.decodeIfPresent(String.self, forKey: .source)
        sourceDetail = try c.decodeIfPresent(String.self, forKey: .sourceDetail)
        chapter = try c.decodeIfPresent(String.self, forKey: .chapter)
        knowledge = try c.decodeIfPresent([String].self, forKey: .knowledge) ?? []
        difficulty = try c.decodeIfPresent(Int.self, forKey: .difficulty)
        score = try c.decodeIfPresent(Double.self, forKey: .score)
        hasImages = try c.decodeIfPresent(Bool.self, forKey: .hasImages) ?? false
    }
}

struct KnowledgeTag: Codable {
    let tag: String
    let count: Int
}

// MARK: - 搜索

struct SearchFilter: Codable {
    var chapters: [String] = []
    var qtype: String? = nil
    var difficultyMin: Int? = nil
    var difficultyMax: Int? = nil
    var knowledge: [String] = []
    var hasAnswer: Bool? = nil
    var sort: String? = "updated"
    var sortAsc: Bool? = false
    var limit: Int? = 300

    enum CodingKeys: String, CodingKey {
        case chapters, qtype, knowledge
        case difficultyMin = "difficulty_min"
        case difficultyMax = "difficulty_max"
        case hasAnswer = "has_answer"
        case sort
        case sortAsc = "sort_asc"
        case limit
    }
}

// MARK: - 同步

struct DavTestResult: Codable {
    let ok: Bool
    let message: String
}

struct SyncStatusResult: Codable {
    let state: String
    let uploads: Int
    let downloads: Int
    let message: String
}

struct SyncReport: Codable {
    let uploaded: Int
    let downloaded: Int
    let unchanged: Int
    let conflicts: [String]
    let errors: [String]
    let trustedRewuploaded: Int
    let healCapped: Bool
    let healRemaining: Int

    enum CodingKeys: String, CodingKey {
        case uploaded, downloaded, unchanged, conflicts, errors
        case trustedRewuploaded = "trusted_reuploaded"
        case healCapped = "heal_capped"
        case healRemaining = "heal_remaining"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        uploaded = try c.decodeIfPresent(Int.self, forKey: .uploaded) ?? 0
        downloaded = try c.decodeIfPresent(Int.self, forKey: .downloaded) ?? 0
        unchanged = try c.decodeIfPresent(Int.self, forKey: .unchanged) ?? 0
        conflicts = try c.decodeIfPresent([String].self, forKey: .conflicts) ?? []
        errors = try c.decodeIfPresent([String].self, forKey: .errors) ?? []
        trustedRewuploaded = try c.decodeIfPresent(Int.self, forKey: .trustedRewuploaded) ?? 0
        healCapped = try c.decodeIfPresent(Bool.self, forKey: .healCapped) ?? false
        healRemaining = try c.decodeIfPresent(Int.self, forKey: .healRemaining) ?? 0
    }
}

/// 同步事件（Rust 侧 serde_json::json! 推送的扁平结构）
struct QvEvent: Codable {
    let kind: String
    let phase: String?
    let done: Int?
    let total: Int?
    let path: String?
    let message: String?
    let autoCheck: Bool?
    let report: SyncReport?

    enum CodingKeys: String, CodingKey {
        case kind, phase, done, total, path, message, report
        case autoCheck = "autoCheck"
    }
}

enum QvSyncState: String {
    case synced = "Synced"
    case pending = "Pending"
    case unconfigured = "Unconfigured"
    case error = "Error"
    case unknown
}
