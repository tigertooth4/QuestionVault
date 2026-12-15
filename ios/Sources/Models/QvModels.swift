import Foundation

// MARK: - 题库

struct OpenResult: Codable {
    let name: String
    let path: String
    let stats: VaultStats
}

/// 已注册题库条目（设置页切换题库用）
struct VaultEntry: Codable, Identifiable {
    let name: String
    let path: String
    let lastOpened: String?
    var id: String { path }

    enum CodingKeys: String, CodingKey {
        case name, path
        case lastOpened = "last_opened"
    }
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

// MARK: - 同步扩展（v0.48.0）

enum QvSyncDirection: String, CaseIterable, Identifiable {
    case merge = "merge"
    case push = "push"
    case pull = "pull"
    var id: String { rawValue }
    var label: String {
        switch self {
        case .merge: return "双向合并"
        case .push: return "以本地为准"
        case .pull: return "以远端为准"
        }
    }
    var help: String {
        switch self {
        case .merge: return "按修改时间新者胜，两端都改过的文件双份保留，不传播删除"
        case .push: return "上传并使远端与本地一致（会删除远端多余文件）"
        case .pull: return "下载并使本地与远端一致（本地多余文件移入 .qb/trash/ 可恢复）"
        }
    }
}

/// 镜像方向执行前预览（对应 core sync.rs MirrorPreview）
struct MirrorPreview: Codable {
    let uploads: Int
    let downloads: Int
    let deletesRemote: Int
    let deletesLocal: Int
    let unchanged: Int
    let localCount: Int
    let remoteCount: Int
    /// 删除数超过对侧一半 → 执行时会被防误删阈值中止
    let blocked: Bool

    enum CodingKeys: String, CodingKey {
        case uploads, downloads, unchanged, blocked
        case deletesRemote = "deletes_remote"
        case deletesLocal = "deletes_local"
        case localCount = "local_count"
        case remoteCount = "remote_count"
    }
}

/// 设置拉取/上传结果
struct SettingsSyncOutcome: Codable {
    let action: String
    let remotePath: String
    let updatedAt: Int
    let embReset: Bool

    enum CodingKeys: String, CodingKey {
        case action
        case remotePath = "remote_path"
        case updatedAt = "updated_at"
        case embReset = "emb_reset"
    }
}

// MARK: - 智能组卷（v0.48.0）

struct ExamSpec: Codable, Identifiable {
    let id: String
    let name: String
    let questionIds: [String]
    let created: String
    let scores: [String]

    enum CodingKeys: String, CodingKey {
        case id, name, created, scores
        case questionIds = "question_ids"
    }
}

struct ComposedQuestion: Codable, Identifiable {
    let summary: QuestionSummary
    let score: Double?
    var id: String { summary.id }
}

struct ComposeResult: Codable {
    let questions: [ComposedQuestion]
    let warnings: [String]
    let totalScore: Double
    let seed: UInt64

    enum CodingKeys: String, CodingKey {
        case questions, warnings, seed
        case totalScore = "total_score"
    }
}

struct ScopeDrawRequest: Encodable {
    var chapters: [String] = []
    var qtype: String? = nil
    var difficulty: Int? = nil
    var knowledge: String? = nil
    var count: Int = 10
    var excludeIds: [String] = []
    var excludeUsed = false
    var seed: UInt64? = nil

    enum CodingKeys: String, CodingKey {
        case chapters, qtype, difficulty, knowledge, count, seed
        case excludeIds = "exclude_ids"
        case excludeUsed = "exclude_used"
    }
}

// MARK: - 导入 / 待入库（v0.48.0）

struct ImportReport: Codable {
    let jobId: String
    let pages: Int
    let questions: Int
    let duplicates: Int
    let batchDir: String
    let errors: [String]

    enum CodingKeys: String, CodingKey {
        case pages, questions, duplicates, errors
        case jobId = "job_id"
        case batchDir = "batch_dir"
    }
}

/// 导入进度事件（core pipeline.rs ImportProgress；page_image 等大字段不取）
struct ImportProgress: Codable {
    let jobId: String
    let phase: String
    let current: Int
    let total: Int
    let message: String

    enum CodingKeys: String, CodingKey {
        case phase, current, total, message
        case jobId = "job_id"
    }
}

struct InboxItem: Codable, Identifiable {
    let batch: String
    let questionId: String
    let qtype: String?
    let chapter: String?
    let difficulty: Int?
    let source: String?
    let sourceDetail: String?
    let hasImages: Bool
    let similarity: Double?
    let duplicateOf: String?
    let snippet: String

    var id: String { "\(batch)/\(questionId)" }

    enum CodingKeys: String, CodingKey {
        case batch, qtype, chapter, difficulty, source, snippet, similarity
        case questionId = "question_id"
        case sourceDetail = "source_detail"
        case hasImages = "has_images"
        case duplicateOf = "duplicate_of"
    }
}

// MARK: - 题库助手（v0.48.0）

/// AgentEvent（core agent.rs）：kind = text|tool|approval|done|error
struct AssistantEvent: Codable {
    let kind: String
    let text: String?
    let tool: String?
    let toolArgs: String?
    let error: String?
    let approvalId: UInt64?
    let summary: String?
    let affected: Int?
    let detail: String?

    enum CodingKeys: String, CodingKey {
        case kind, text, tool, error, summary, detail, affected
        case toolArgs = "tool_args"
        case approvalId = "approval_id"
    }
}

/// 一条聊天消息（text 为累积全文；delta 事件往里追加）
struct AssistantMessage: Identifiable {
    let id: UUID
    var role: String   // "user" | "assistant"
    var text: String
    /// 本回合使用的工具名（展示用）
    var tools: [String]
    var isError: Bool
}

/// 挂起的写操作审批
struct PendingApproval {
    let id: UInt64
    let summary: String
    let affected: Int
    let detail: String?
}
