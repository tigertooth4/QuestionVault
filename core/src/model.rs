use serde::{Deserialize, Serialize};

fn is_false(b: &bool) -> bool {
    !b
}

/// 题目 frontmatter。字段顺序即序列化顺序，`id` 永远排在第一。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QuestionMeta {
    pub id: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub qtype: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// 来源详细说明（v0.15.0）：如 教科书→书名、试卷→年代/期中/期末、竞赛→赛事年份
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapter: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knowledge: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub difficulty: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_images: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_tikz: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub answer_ai_generated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub similar_to: Vec<String>,
    /// 导入语义查重：与题库中某题相似度 ≥ 0.80 时记录疑似重复（≥0.98 的直接不导入）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate_similarity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
}

/// 一道题的完整文档 = frontmatter + Markdown 正文。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuestionDoc {
    pub meta: QuestionMeta,
    pub body: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuestionSummary {
    pub id: String,
    pub relpath: String,
    pub qtype: Option<String>,
    pub chapter: Option<String>,
    pub difficulty: Option<i32>,
    pub score: Option<f64>,
    pub source: Option<String>,
    pub source_detail: Option<String>,
    /// 正文开头截断的纯文本片段，用于纯文本场景（inbox 等）。
    pub snippet: String,
    /// 正文前 2000 字符（保留公式完整性），供列表页渲染数学公式。
    pub body: String,
    /// 知识点标签（frontmatter knowledge，JSON 数组）。
    pub knowledge: Vec<String>,
}

/// 从数据库行重建的完整题目（含正文）。
#[derive(Debug, Clone, Serialize)]
pub struct QuestionRecord {
    pub relpath: String,
    pub doc: QuestionDoc,
}

/// 批量修改操作：每个字段独立开关。set_* 为 Some 时写入该值，
/// 对应 clear_* 为 true 时清除；两者都不选则保持原值不动。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BatchEditOp {
    /// 设置题目来源
    pub set_source: Option<String>,
    /// 清除题目来源
    #[serde(default)]
    pub clear_source: bool,
    /// 设置来源详细说明（与 set_source 搭配使用）
    pub set_source_detail: Option<String>,
    /// 清除来源详细说明
    #[serde(default)]
    pub clear_source_detail: bool,
    /// 设置难度（1-5）
    pub set_difficulty: Option<i32>,
    /// 清除难度
    #[serde(default)]
    pub clear_difficulty: bool,
    /// 设置题型
    pub set_qtype: Option<String>,
    /// 清除题型
    #[serde(default)]
    pub clear_qtype: bool,
    /// 去除分值信息：清掉 frontmatter 的 score，并剥掉正文开头的「(xx 分)」等标记
    #[serde(default)]
    pub strip_score: bool,
}

/// v0.40.6 来源筛选的一项：大类 + 可选细分（并集语义的成员）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceSel {
    /// 来源大类；"" = 未填来源
    pub source: String,
    /// 细分；None = 该大类全部；Some("") = 该大类下未细分
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchFilter {
    /// 章节多选：命中任一选中章节或其下级（章节用 "一级/二级" 分层，前缀匹配）
    #[serde(default)]
    pub chapters: Vec<String>,
    pub qtype: Option<String>,
    pub difficulty_min: Option<i32>,
    pub difficulty_max: Option<i32>,
    /// 知识点多选：题目 knowledge 命中任一选中标签即可；空 = 不限
    #[serde(default)]
    pub knowledge: Vec<String>,
    /// v0.40.6 来源多选（并集）：每项为「大类 + 可选细分」；细分 None = 该大类全部。
    /// 大类空串 = 「未填来源」（IS NULL）；细分 Some("") = 该大类下未细分
    #[serde(default)]
    pub source_sel: Vec<SourceSel>,
    /// v0.40.6 按有无配图筛选（frontmatter has_images）：Some(true)=有图，Some(false)=无图
    #[serde(default)]
    pub has_images: Option<bool>,
    /// v0.24.3 按有无答案过滤：Some(true)=有答案（## 答案 小节非空），Some(false)=无答案，None=不限
    #[serde(default)]
    pub has_answer: Option<bool>,
    /// 排序键："updated"（默认，最近更新）| "created"（添加日期）| "difficulty"（难度）
    #[serde(default)]
    pub sort: Option<String>,
    /// 升序？默认降序
    #[serde(default)]
    pub sort_asc: Option<bool>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    /// OpenAI 兼容接口地址，如 https://api.openai.com/v1
    pub base_url: String,
    pub api_key: String,
    /// 结构化/分段模型
    pub model: String,
    /// 视觉转写模型（可与 model 相同）
    pub vision_model: String,
    pub embedding_model: Option<String>,
    /// embedding 独立接口地址（留空则用 base_url；DeepSeek 等无 embedding 接口的服务商需另行指定）
    pub embedding_base_url: Option<String>,
    /// embedding 独立 API key（留空则用 api_key）
    pub embedding_api_key: Option<String>,
    /// 导入语义查重：相似度 ≥ 该值自动判定重复并丢弃（默认 0.98；合法范围 0.5~1.0）
    #[serde(default)]
    pub dedup_drop_threshold: Option<f64>,
    /// 导入语义查重：相似度 ≥ 该值标"疑似重复"进队列人工确认（默认 0.80，须小于 drop 阈值）
    #[serde(default)]
    pub dedup_flag_threshold: Option<f64>,
    /// v0.41.1 导入语义查重 LLM 终审：对进入 flag/drop 带的候选对做
    /// same/variant/different 三分类——same 高置信 → 自动去重；different 高置信 → 摘除疑似标记；
    /// 其余照旧留人工。关闭或调用失败时维持原 embedding 阈值行为。
    #[serde(default)]
    pub dedup_judge_enabled: Option<bool>,
}

/// v0.32.0 题库智能助手（对话式 agent）的独立模型配置：与导入流水线分开，
/// 批量改写等场景可配更强的模型；留空表示沿用导入流水线的「大模型」配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssistantConfig {
    /// OpenAI 兼容接口地址；空串 = 沿用大模型配置的 base_url
    #[serde(default)]
    pub base_url: String,
    /// API key；空串 = 沿用大模型配置的 api_key
    #[serde(default)]
    pub api_key: String,
    /// 助手专用对话模型名；空串 = 沿用大模型配置的 model
    #[serde(default)]
    pub model: String,
    /// v0.34.0 写权限模式："ask"（默认）= 影响题数超过阈值时逐次弹窗确认；
    /// "yolo" = 写操作全部自动执行；readonly = 退回只读（写工具不可用）
    #[serde(default)]
    pub write_mode: Option<String>,
    /// ask 模式下免确认的影响题数上限（默认 5）
    #[serde(default)]
    pub write_threshold: Option<u32>,
    /// 批量写操作完成后自动 git 提交（默认 false = 每次询问）
    #[serde(default)]
    pub git_auto_commit: Option<bool>,
    /// v0.35.0 允许助手生成并执行 Python 脚本（默认 false；ask 模式下执行前永远要确认）
    #[serde(default)]
    pub python_enabled: Option<bool>,
}

impl Default for AssistantConfig {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            write_mode: None,
            write_threshold: None,
            git_auto_commit: None,
            python_enabled: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrConfig {
    /// "paddle_cloud" = PaddleOCR 官方云服务（aistudio，默认，按页计费/限时免费）；
    /// "paddle" = 本地 PaddleOCR sidecar（约 3GB 磁盘、纯 CPU、数据不出机）；"vision_llm" = 视觉大模型
    pub mode: String,
    /// 云服务：任务制 API 端点（形如 …/api/v2/ocr/jobs）。留空或仍是旧同步端点时
    /// 自动使用官方默认端点；TOKEN 在 aistudio.baidu.com/paddleocr/task 获取
    pub cloud_api_url: Option<String>,
    /// 云服务：access token
    pub cloud_token: Option<String>,
    /// 本地服务：PP-StructureV3（版面+公式+表格）/ PaddleOCR-VL（多模态大模型）/ PP-OCRv5（纯文本）
    pub pipeline: Option<String>,
    /// 本地服务：Python 解释器路径（默认 "python3"）
    pub python_path: Option<String>,
    /// 本地服务：手动启动的服务地址（可选；不填则由应用自动拉起 sidecar）
    pub server_url: Option<String>,
    /// 本地服务首次启动超时（模型下载可能很久），默认 600 秒
    pub startup_timeout_secs: Option<u64>,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            mode: "paddle_cloud".into(),
            cloud_api_url: None,
            cloud_token: None,
            pipeline: Some("PP-StructureV3".into()),
            python_path: None,
            server_url: None,
            startup_timeout_secs: Some(600),
        }
    }
}

/// v0.44.0 WebDAV 同步配置（两端内置同步引擎的服务器侧凭据）。
/// 密码用服务商的「应用密码」（如坚果云：网页版 → 账号 → 安全选项 → 应用密码），
/// 与 LLM API key 一样明文存于本机配置目录的 settings.json。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDavConfig {
    /// 服务器地址，如 https://dav.jianguoyun.com/dav
    pub server_url: String,
    pub username: String,
    pub password: String,
    /// 题库在服务器上的根目录（如 /QuestionVault），留空 = 服务器根目录
    #[serde(default)]
    pub remote_dir: String,
    /// 是否同步 .git 目录（默认 false：git 历史体积大且 iPad 版无版本历史）
    #[serde(default)]
    pub sync_git_dir: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExamSpec {
    pub id: String,
    pub name: String,
    pub question_ids: Vec<String>,
    pub created: String,
    /// v0.30.0 每题分值，与 question_ids 对齐；空串 = 未设定；可写小题细分如 "6+4"
    #[serde(default)]
    pub scores: Vec<String>,
    /// v0.30.0 本卷自定义导出目录（None = 跟随全局默认 / vault 的 exams/）
    #[serde(default)]
    pub out_dir: Option<String>,
    /// v0.30.2 仅改本卷的题干覆盖（题目 id → 正文 Markdown）：试卷管理里「编辑此题」
    /// 选了「仅保存到本卷」时写这里；导出与界面显示优先用覆盖内容，不回写题库源文件
    #[serde(default)]
    pub overrides: std::collections::BTreeMap<String, String>,
    /// v0.30.4 本卷自定义导出模版名（None = 跟随全局默认模版）
    #[serde(default)]
    pub template: Option<String>,
}

/// v0.30.0 用户上传的 LaTeX 导出模板（vault templates/ 目录下的 .tex，样张 PDF 同名）。
/// v0.31.2 新增 has_preview：样张 PDF 首页的 PNG 缩略图（同名 .png，选模板时展示）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateInfo {
    pub name: String,
    /// 是否已生成样张 PDF（上传后后台 tectonic 尽力编译）
    pub has_pdf: bool,
    /// 是否有样张首页缩略图 templates/<name>.png
    #[serde(default)]
    pub has_preview: bool,
    /// v0.36.0 随模板上传的附属文件（.cls/.sty/.bst，原名列表）
    #[serde(default)]
    pub aux: Vec<String>,
}

/// 范围抽题请求（组卷工作台）：先用目录圈定范围，再在范围内随机抽取。
/// chapters 为选中的章节路径，命中自身及其全部下级（前缀匹配，与题库搜索一致）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScopeDrawRequest {
    /// 选中的章节路径（多选，任一命中即入选；空 = 全库）
    pub chapters: Vec<String>,
    /// 题型过滤，None = 不限
    pub qtype: Option<String>,
    /// 难度过滤，None = 不限
    pub difficulty: Option<i32>,
    /// 知识点过滤（包含该标签即可），None = 不限
    pub knowledge: Option<String>,
    /// 抽取数量
    pub count: u32,
    /// 额外排除的题目 id（已入卷的题，避免重复）
    pub exclude_ids: Vec<String>,
    /// 排除已出现在其他试卷中的题目
    pub exclude_used: bool,
    /// 随机种子：相同 (种子, 题库状态) 复现；"换一批/换一题"即换新种子
    pub seed: Option<u64>,
}

/// 抽中的题目及其在本试卷中的有效分值。
#[derive(Debug, Clone, Serialize)]
pub struct ComposedQuestion {
    pub summary: QuestionSummary,
    pub score: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComposeResult {
    pub questions: Vec<ComposedQuestion>,
    /// 每条警告对应一条规则（候选不足等）
    pub warnings: Vec<String>,
    pub total_score: f64,
    pub seed: u64,
}

/// 章节的题目数统计（章节名含 "/" 表示层级，如 多元函数微分学/偏导数）。
#[derive(Debug, Clone, Serialize)]
pub struct ChapterStat {
    pub chapter: String,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct VaultStats {
    pub question_count: u32,
    pub inbox_count: u32,
    pub exam_count: u32,
    pub chapters: Vec<ChapterStat>,
    pub qtypes: Vec<String>,
    /// 题目来源聚合（左栏「来源」标签页）：非空来源按持题数降序
    pub sources: Vec<SourceStat>,
}

/// 来源的题目数统计（左栏按来源分类用）。v0.27.4 起带二级细分（source_detail）。
#[derive(Debug, Clone, Serialize)]
pub struct SourceStat {
    pub source: String,
    pub count: u32,
    /// 二级细分：来源详细说明（书名/作业册名…）各自的题目数；detail 为空串 = 未细分
    pub details: Vec<SourceDetailStat>,
}

/// 来源二级细分的题目数统计。
#[derive(Debug, Clone, Serialize)]
pub struct SourceDetailStat {
    /// source_detail 值；空串 = 该来源下未填详细说明的题
    pub detail: String,
    pub count: u32,
}

/// 知识点标签聚合（左栏标签云用）：标签名 + 持题数，按持题数降序。
#[derive(Debug, Clone, Serialize)]
pub struct KnowledgeTag {
    pub tag: String,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SimilarityRelation {
    Same,
    Variant,
    Partial,
    Related,
    Different,
}

#[derive(Debug, Clone, Serialize)]
pub struct SimilarHit {
    pub id: String,
    pub score: f32,
    pub cosine: f32,
    pub relation: SimilarityRelation,
}

/// git 提交历史条目（前端画分支图用：parents 决定连线的父子关系）。
#[derive(Debug, Clone, Serialize)]
pub struct CommitInfo {
    pub oid: String,
    pub short: String,
    pub message: String,
    /// Unix 秒
    pub time: i64,
    pub parents: Vec<String>,
    /// 是否在当前 HEAD 历史上。回溯到旧节点后，比 HEAD 新的提交经由 reflog 仍可列出，
    /// 但 on_head=false，前端以暗色呈现（历史标记已不在那里）
    pub on_head: bool,
}

/// 合并两个题库仓库的结果。
#[derive(Debug, Clone, Serialize)]
pub struct MergeOutcome {
    /// 是否已自动生成合并提交
    pub merged: bool,
    /// 合并提交短哈希（merged 时给出）
    pub commit: Option<String>,
    /// 冲突文件列表（未合并时给出，用户可改用优先策略或手动处理）
    pub conflicts: Vec<String>,
}

/// 生成新的题目 ID（UUIDv7，时间有序，文件名安全）。
pub fn new_question_id() -> String {
    uuid::Uuid::now_v7().simple().to_string()
}

pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}
