import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

// ---------- 类型（与 Rust serde 结构对应，字段 snake_case） ----------

export interface RegisteredVault {
  name: string;
  path: string;
  last_opened: string | null;
  /** questions/ 下最新文件修改时间（list_vaults 实时计算） */
  last_updated: string | null;
}

export interface VaultStats {
  question_count: number;
  inbox_count: number;
  exam_count: number;
  /** 章节题目数统计；章节名含 "/" 表示层级（一级/二级） */
  chapters: { chapter: string; count: number }[];
  qtypes: string[];
  /** 来源聚合（左栏「来源」标签页）；不含未填来源的题 */
  /** v0.27.4 两级聚合：来源大类 + source_detail 细分（detail 空串 = 未细分） */
  sources: { source: string; count: number; details: { detail: string; count: number }[] }[];
}

export interface OpenResult {
  name: string;
  path: string;
  stats: VaultStats;
}

export interface DeleteVaultResult {
  trash_path: string | null;
}

export interface SearchFilter {
  /** 章节多选：命中任一选中章节或其下级（前缀匹配） */
  chapters?: string[];
  qtype?: string | null;
  difficulty_min?: number | null;
  difficulty_max?: number | null;
  /** 知识点多选：命中任一选中标签；空数组/不传 = 不限 */
  knowledge?: string[];
  /** v0.40.6 来源多选（并集）：每项「大类 + 可选细分」；detail null = 该大类全部；
      source 为 "" = 「未填来源」；detail 为 "" = 该大类下未细分；空数组 = 不限 */
  source_sel?: { source: string; detail: string | null }[];
  /** v0.40.6 有图/无图筛选：true = 有配图，false = 无配图，不传 = 不限 */
  has_images?: boolean | null;
  /** v0.24.3 按有无答案过滤：true=有答案，false=无答案，不传=不限 */
  has_answer?: boolean | null;
  /** 排序键："updated"（默认）| "created"（添加日期）| "difficulty"（难度） */
  sort?: string | null;
  /** 升序？默认降序 */
  sort_asc?: boolean | null;
  limit?: number | null;
}

export interface KnowledgeTag {
  tag: string;
  count: number;
}

export interface QuestionSummary {
  id: string;
  relpath: string;
  qtype: string | null;
  chapter: string | null;
  difficulty: number | null;
  score: number | null;
  source: string | null;
  /** 来源详细说明（v0.15.0）：书名 / 年代·期中·期末 / 赛事年份等 */
  source_detail: string | null;
  snippet: string;
  body: string;
  knowledge: string[];
}

export interface QuestionMeta {
  id: string;
  type?: string | null;
  source?: string | null;
  source_detail?: string | null;
  chapter?: string | null;
  knowledge?: string[];
  difficulty?: number | null;
  score?: number | null;
  keywords?: string[];
  has_images?: boolean;
  has_tikz?: boolean;
  answer_ai_generated?: boolean;
  similar_to?: string[];
  created?: string | null;
  updated?: string | null;
}

/** 批量修改操作：set_* 有值则写入，否则 clear_* 为 true 则清除，都不选保持不动。 */
export interface BatchEditOp {
  set_source?: string | null;
  clear_source?: boolean;
  set_source_detail?: string | null;
  clear_source_detail?: boolean;
  set_difficulty?: number | null;
  clear_difficulty?: boolean;
  set_qtype?: string | null;
  clear_qtype?: boolean;
  strip_score?: boolean;
}

export interface QuestionDoc {
  meta: QuestionMeta;
  body: string;
}

/** 编辑时从剪贴板粘贴的图片：name = 题目目录内文件名（imgN.png），data = 纯 base64。 */
export interface ImageUpload {
  name: string;
  data: string;
}

export interface QuestionRecord {
  relpath: string;
  doc: QuestionDoc;
}

export interface ExamSpec {
  id: string;
  name: string;
  question_ids: string[];
  created: string;
  /** v0.30.0 每题分值（与 question_ids 对齐；空串 = 未设定；可为 "6+4" 小题细分） */
  scores?: string[];
  /** v0.30.0 本卷自定义导出目录 */
  out_dir?: string | null;
  /** v0.30.2 本卷题干覆盖（题目 id → 正文）：「编辑此题 → 仅保存到本卷」产生，导出与显示优先用它 */
  overrides?: Record<string, string>;
  /** v0.30.4 本卷自定义导出模版名（null/缺省 = 跟随全局默认模版） */
  template?: string | null;
}

/** v0.30.0 用户上传的 LaTeX 导出模板 */
export interface TemplateInfo {
  name: string;
  has_pdf: boolean;
  /** v0.31.2 样张首页缩略图 templates/<name>.png 是否存在 */
  has_preview?: boolean;
  /** v0.36.0 随模板上传的附属文件（.cls/.sty/.bst，原名） */
  aux?: string[];
}

/** v0.31.0 模板通配符体检报告（template_wildcards） */
export interface WildcardReport {
  /** 出现的文档级通配符 */
  doc_level: string[];
  /** 出现的题目级通配符 */
  question_level: string[];
  /** 有 % ==QUESTION== 题目包裹段 */
  has_question_block: boolean;
  /** 有 % ==ANSWER== 答案包裹段 */
  has_answer_block: boolean;
  /** 骨架里有 __QUESTIONS__ 位置标记 */
  has_questions_marker: boolean;
  /** 骨架里有 __ANSWERS__ 位置标记 */
  has_answers_marker: boolean;
  /** 形如 __XXX__ 但未识别的通配符（可能写错，会原样进 PDF） */
  unknown: string[];
}

/** v0.30.0 PDF 编译完成事件载荷 */
export interface ExportDone {
  exam_id: string;
  name: string;
  ok: boolean;
  message: string;
  pdf_path: string | null;
  /** v0.46.0 GFM 能力矩阵对账的导出警告（渲染✓ 导出✗ 的 Markdown 语法，见 core/export.rs 矩阵） */
  warnings?: string[];
}

/** v0.38.3 导出页「编译」按钮完成事件载荷（手动重编译，不属于任何试卷导出） */
export interface TexCompileDone {
  tex_path: string;
  ok: boolean;
  message: string;
  pdf_path: string | null;
}

/** v0.30.6 目录条目（导出中心列出生成的 PDF / LaTeX 文件） */
export interface DirEntryInfo {
  name: string;
  path: string;
  is_dir: boolean;
}

export interface ComposedQuestion {
  summary: QuestionSummary;
  score: number | null;
}

export interface ComposeResult {
  questions: ComposedQuestion[];
  warnings: string[];
  total_score: number;
  seed: number;
}

/** v0.28.0 组卷工作台：目录圈定范围 + 过滤条件，在范围内随机抽 count 道 */
export interface ScopeDrawRequest {
  /** 选中的章节路径（多选，任一命中即入选；空 = 全库） */
  chapters: string[];
  qtype?: string | null;
  difficulty?: number | null;
  knowledge?: string | null;
  count: number;
  /** 额外排除的题目 id（已入卷的题） */
  exclude_ids: string[];
  /** 排除已出现在其他试卷中的题目 */
  exclude_used: boolean;
  /** 随机种子：相同 (种子, 题库状态) 复现；"换一批/换一题"即换新种子 */
  seed?: number | null;
}

export interface LlmConfig {
  base_url: string;
  api_key: string;
  model: string;
  vision_model: string;
  embedding_model?: string | null;
  /** embedding 独立接口地址（留空用 base_url；DeepSeek 无 embedding 接口，需另配） */
  embedding_base_url?: string | null;
  /** embedding 独立 API key（留空用 api_key） */
  embedding_api_key?: string | null;
  /** 语义查重自动丢弃阈值（默认 0.98） */
  dedup_drop_threshold?: number | null;
  /** 语义查重"疑似重复"标记阈值（默认 0.80） */
  dedup_flag_threshold?: number | null;
  /** v0.41.1 查重 LLM 终审：对疑似/丢弃带候选对做 same/variant/different 三分类（默认关） */
  dedup_judge_enabled?: boolean | null;
}

/** v0.32.0 智能助手独立配置：字段留空表示沿用「大模型」配置 */
export interface AssistantConfig {
  base_url: string;
  api_key: string;
  model: string;
  /** v0.34.0 写权限："ask"（默认，超阈值弹确认）| "yolo"（全自动）| "readonly"（退回只读） */
  write_mode?: string | null;
  /** ask 模式下免确认的影响题数上限（默认 5） */
  write_threshold?: number | null;
  /** 批量写操作后自动 git 提交（默认 false = 每次询问） */
  git_auto_commit?: boolean | null;
  /** v0.35.0 允许助手生成并执行 Python 脚本（默认 false） */
  python_enabled?: boolean | null;
}

export interface OcrConfig {
  mode: string; // "paddle_cloud" | "paddle" | "vision_llm"
  cloud_api_url?: string | null;
  cloud_token?: string | null;
  pipeline?: string | null;
  python_path?: string | null;
  server_url?: string | null;
  startup_timeout_secs?: number | null;
}

export interface AppSettings {
  llm?: LlmConfig | null;
  ocr?: OcrConfig | null;
  /** v0.32.0 智能助手独立模型配置（留空字段沿用 llm） */
  assistant?: AssistantConfig | null;
  /** 「其它」里自填过的来源（新→旧），导入时自动记住 */
  custom_sources?: string[];
  /** v0.44.0 WebDAV 同步配置（None = 未配置） */
  webdav?: WebDavConfig | null;
}

/** 设置页显式拉取/上传 settings.json 的结果（与题库同步完全分开） */
export interface AppSettingsSyncOutcome {
  settings: AppSettings;
  action: "downloaded" | "uploaded";
  remote_path: string;
  updated_at: number;
  /** embedding 配置变化、旧相似索引已清空 */
  emb_reset: boolean;
}

/** v0.44.0 WebDAV 同步（密码 = 服务商「应用密码」，与 API key 一样存本机 settings.json） */
export interface WebDavConfig {
  server_url: string;
  username: string;
  password: string;
  remote_dir?: string;
  sync_git_dir?: boolean | null;
}

export interface OcrStatus {
  url: string | null;
  ready: boolean;
  pipeline: string | null;
  error: string | null;
}

export interface InboxItem {
  batch: string;
  question_id: string;
  qtype: string | null;
  chapter: string | null;
  difficulty: number | null;
  source: string | null;
  source_detail: string | null;
  has_images: boolean;
  /** 导入语义查重：与题库已有题的相似度（≥0.80 才有值） */
  similarity: number | null;
  /** 疑似重复时题库中匹配题的 id */
  duplicate_of: string | null;
  snippet: string;
}

export interface SimilarHit {
  id: string;
  score: number;
  cosine?: number;
  relation?: "same" | "variant" | "partial" | "related" | "different";
}

export interface ImportProgress {
  job_id: string;
  phase: string;
  current: number;
  total: number;
  message: string;
  /** v0.24.1 本事件对应的页码（结构化时=正在处理题目所在页） */
  page?: number | null;
  /** 转写阶段：刚完成页的缩略图（data URL） */
  page_image?: string | null;
  /** 结构化阶段：正在处理的分段文本开头 */
  snippet?: string | null;
  /** v0.26.0 筛选阶段：被判定为非习题页跳过的页码（1 起），预览条 blackout 用 */
  screened_out_pages?: number[] | null;
  /** v0.26.0 转写阶段：刚完成页的 OCR Markdown（截断），与页图并列预览用 */
  ocr_text?: string | null;
}

export interface ImportReport {
  job_id: string;
  pages: number;
  questions: number;
  /** 因与已有题目语义重复而被自动丢弃的数量 */
  duplicates: number;
  batch_dir: string;
  errors: string[];
}

// ---------- 命令 ----------

export const api = {
  setQuestionsChapter: (ids: string[], chapter: string | null) =>
    invoke<VaultStats>("questions_set_chapter", { ids, chapter }),
  listVaults: () => invoke<RegisteredVault[]>("list_vaults"),
  unregisterVault: (path: string) => invoke<void>("unregister_vault", { path }),
  deleteVault: (path: string) => invoke<DeleteVaultResult>("delete_vault", { path }),
  currentVault: () => invoke<string | null>("current_vault"),
  createVault: (path: string, name: string) => invoke<OpenResult>("create_vault", { path, name }),
  openVault: (path: string) => invoke<OpenResult>("open_vault", { path }),
  /** v0.45.0 iPad 版专属：打开/创建应用容器默认题库（桌面无此命令，仅 iOS 调用） */
  openDefaultVault: () => invoke<OpenResult>("open_default_vault_cmd"),
  /** iPad：按名称在应用文档目录创建题库 */
  createVaultInDocuments: (name: string) =>
    invoke<OpenResult>("create_vault_in_documents_cmd", { name }),
  /** iPad：打开最近使用的题库；无题库返回 null */
  openLastVault: () => invoke<OpenResult | null>("open_last_vault_cmd"),
  closeVault: () => invoke<void>("close_vault"),
  rescan: () => invoke<VaultStats>("rescan"),
  vaultStats: () => invoke<VaultStats>("vault_stats"),
  chapterCreate: (name: string) => invoke<VaultStats>("chapter_create", { name }),
  chapterRename: (from: string, to: string) =>
    invoke<VaultStats>("chapter_rename", { from, to }),
  chapterMerge: (sources: string[], target: string) =>
    invoke<VaultStats>("chapter_merge", { sources, target }),
  chapterDelete: (name: string) => invoke<VaultStats>("chapter_delete", { name }),
  search: (query: string, filter: SearchFilter) =>
    invoke<QuestionSummary[]>("search_questions", { query, filter }),
  /** v0.42.4 命中总数（不受 filter.limit 截断；与 search 同一套 WHERE）——候选题池显示真实数量 */
  searchCount: (query: string, filter: SearchFilter) =>
    invoke<number>("search_questions_count", { query, filter }),
  knowledgeTags: () => invoke<KnowledgeTag[]>("knowledge_tags"),
  /** v0.38.7 题库级自定义来源大类（存 .qb/vault.json，跟随题库） */
  vaultSourceCategories: () => invoke<string[]>("vault_source_categories"),
  /** 新增自定义来源大类；重名/与固定大类重复时不新增，返回最新完整列表 */
  vaultSourceCategoryAdd: (name: string) => invoke<string[]>("vault_source_category_add", { name }),
  getQuestion: (id: string) => invoke<QuestionRecord | null>("get_question", { id }),
  questionImages: (id: string) => invoke<string[]>("question_images", { id }),
  readAsset: (id: string, filename: string) =>
    invoke<string>("read_question_asset", { id, filename }),
  /** v0.40.4 待入库题目图片：inbox 未进索引，按 batch + 题目目录读 */
  readInboxAsset: (batch: string, questionId: string, filename: string) =>
    invoke<string>("read_inbox_asset", { batch, questionId, filename }),
  createQuestion: (doc: QuestionDoc, images?: ImageUpload[]) =>
    invoke<string>("question_create", { doc, images: images ?? null }),
  updateQuestion: (id: string, doc: QuestionDoc, images?: ImageUpload[]) =>
    invoke<void>("update_question", { id, doc, images: images ?? null }),
  batchEditQuestions: (ids: string[], op: BatchEditOp) =>
    invoke<number>("batch_edit_questions", { ids, op }),
  deleteQuestion: (id: string) => invoke<void>("delete_question", { id }),
  importStart: (path: string, pageRanges?: string, screenExercises?: boolean, chapters?: string[], source?: string, sourceDetail?: string, byStructure?: boolean, byVaultChapters?: boolean, skipExamples?: boolean) =>
    invoke<string>("import_start", { path, pageRanges, screenExercises, chapters, source, sourceDetail, byStructure, byVaultChapters, skipExamples }),
  importPaste: (images: { b64: string; ext: string }[], screenExercises?: boolean, chapters?: string[], source?: string, sourceDetail?: string, skipExamples?: boolean) =>
    invoke<string>("import_paste", { images, screenExercises, chapters, source, sourceDetail, skipExamples }),
  /** 拖拽图片到导入页：按文件路径读出 base64（只接受 png / jpeg / webp / gif，单张 ≤30MB） */
  readImageFile: (path: string) => invoke<{ b64: string; ext: string; name: string }>("read_image_file", { path }),
  importCancel: () => invoke<void>("import_cancel"),
  importPause: () => invoke<void>("import_pause"),
  importResume: () => invoke<void>("import_resume"),
  listInbox: () => invoke<InboxItem[]>("list_inbox"),
  acceptInbox: (batch: string, questionId: string, chapter?: string | null) =>
    invoke<void>("accept_inbox", { batch, questionId, chapter }),
  discardInbox: (batch: string, questionId: string) =>
    invoke<void>("discard_inbox", { batch, questionId }),
  /** 批量收入所选题目进题库，返回实际收入题数 */
  acceptInboxBatch: (refs: { batch: string; question_id: string }[]) =>
    invoke<number>("inbox_accept_batch", { refs }),
  /** 批量删除所选题目（原始转写一并删除），返回实际删除题数 */
  discardInboxBatch: (refs: { batch: string; question_id: string }[]) =>
    invoke<number>("inbox_discard_batch", { refs }),
  readInboxQuestion: (batch: string, questionId: string) =>
    invoke<string>("read_inbox_question", { batch, questionId }),
  /** 待入库题目目录内的图片名列表（编辑器粘贴图片顺延 imgN 编号用） */
  inboxImages: (batch: string, questionId: string) =>
    invoke<string[]>("inbox_images", { batch, questionId }),
  /** v0.40.9 待入库预览栏编辑后回写：与题库编辑器同逻辑，传 QuestionDoc + 粘贴的图片 */
  updateInboxQuestion: (batch: string, questionId: string, doc: QuestionDoc, images?: ImageUpload[]) =>
    invoke<void>("update_inbox_question", { batch, questionId, doc, images: images ?? null }),
  /** PDF 总页数（pdfinfo）；非 PDF 或 poppler 缺失时抛错 */
  pdfPageCount: (path: string) => invoke<number>("pdf_page_count", { path }),
  createExam: (name: string, questionIds: string[], scores?: string[]) =>
    invoke<ExamSpec>("create_exam", { name, questionIds, scores: scores ?? null }),
  /** v0.28.0 组卷工作台范围抽题 */
  examDrawScope: (req: ScopeDrawRequest) => invoke<ComposeResult>("exam_draw_scope", { req }),
  listExams: () => invoke<ExamSpec[]>("list_exams"),
  deleteExam: (id: string) => invoke<void>("delete_exam", { id }),
  /** v0.30.0：scores 与 questionIds 对齐；outDir 传 null 表示清除本卷自定义目录。
   *  v0.30.2：overrides 传 null 表示保持本卷已有覆盖不动 */
  updateExam: (examId: string, name: string, questionIds: string[], scores?: string[], outDir?: string | null, overrides?: Record<string, string> | null, template?: string | null) =>
    invoke<void>("update_exam_cmd", { examId, name, questionIds, scores: scores ?? null, outDir: outDir ?? null, overrides: overrides ?? null, template: template ?? null }),
  /** v0.29.0：outDir 可指定导出落盘目录；v0.30.0：template 为用户模板名（undefined = 内置模版） */
  exportExam: (examId: string, withAnswers: boolean, outDir?: string, template?: string) =>
    invoke<string>("export_exam_cmd", { examId, withAnswers, outDir: outDir ?? null, template: template ?? null }),
  /** v0.30.0 模板列表 / 上传（后台编译样张）/ 删除 */
  templateList: () => invoke<TemplateInfo[]>("template_list"),
  templateWildcards: (name: string) => invoke<WildcardReport>("template_wildcards", { name }),
  /** v0.31.2 模板样张首页缩略图（base64 PNG；无则 null） */
  templatePreview: (name: string) => invoke<string | null>("template_preview", { name }),
  /** v0.31.2 导出页内嵌预览：.tex 源码 */
  exportTexSource: (path: string) => invoke<string>("export_tex_source", { path }),
  /** v0.31.3 导出页编辑 .tex 后保存（覆盖写回；另存为传新路径） */
  exportTexSave: (path: string, content: string) => invoke<void>("export_tex_save", { path, content }),
  /** v0.31.2 导出页内嵌预览：PDF 逐页 PNG（base64，按页序） */
  exportPdfPages: (path: string) => invoke<string[]>("export_pdf_pages", { path }),
  /** v0.38.3 导出页「编译」：写回 .tex 并后台重编译 PDF（结果走 tex-compile-done 事件） */
  compileTex: (path: string, content: string) => invoke<string>("compile_tex_cmd", { path, content }),
  /** v0.36.0 上传模板；aux = 同时选中的附属文件（.cls/.sty/.bst）路径 */
  templateUpload: (path: string, aux: string[] = []) => invoke<TemplateInfo>("template_upload", { path, aux }),
  templateDelete: (name: string) => invoke<void>("template_delete", { name }),
  renderTikz: (source: string) => invoke<string | null>("render_tikz_cmd", { source }),
  /** v0.30.6 导出中心：列目录（查看导出产物）/ 系统默认应用打开 / 文件管理器中定位 */
  listDir: (path: string) => invoke<DirEntryInfo[]>("list_dir_cmd", { path }),
  openPath: (path: string) => invoke<void>("open_path_cmd", { path }),
  revealPath: (path: string) => invoke<void>("reveal_path_cmd", { path }),
  /** v0.37.2 下载（把已生成的 .tex/.pdf 拷贝到用户另选的位置） */
  copyFile: (src: string, dest: string) => invoke<void>("copy_file_cmd", { src, dest }),
  embedStart: () => invoke<void>("embed_start_cmd"),
  /** 清空旧向量并全量重算（嵌入文本规则变更后用一次） */
  embedReset: () => invoke<void>("embed_reset_cmd"),
  /** 批量生成答案（后台任务）：只处理答案为空的题 */
  generateAnswersStart: (ids: string[]) => invoke<void>("generate_answers_start_cmd", { ids }),
  // v0.44.0 WebDAV 同步
  syncStart: (fullCheck?: boolean, direction?: SyncDirection) =>
    invoke<void>("sync_start_cmd", { fullCheck, direction }),
  syncCancel: () => invoke<void>("sync_cancel_cmd"),
  syncTest: (cfg: WebDavConfig) => invoke<DavTestResult>("sync_test_cmd", { cfg }),
  syncStatus: () => invoke<SyncStatusResult>("sync_status_cmd"),
  syncPreview: (direction: SyncDirection) =>
    invoke<MirrorPreview>("sync_preview_cmd", { direction }),
  /** 从 WebDAV 显式拉取设置并覆盖本机（不传题库文件） */
  appSettingsPull: (cfg: WebDavConfig) =>
    invoke<AppSettingsSyncOutcome>("app_settings_pull_cmd", { cfg }),
  /** 把设置页当前设置上传覆盖 WebDAV 远端文件（不传题库文件） */
  appSettingsPush: (settings: AppSettings) =>
    invoke<AppSettingsSyncOutcome>("app_settings_push_cmd", { settings }),
  onSyncProgress: (cb: (p: SyncProgress) => void) => onSyncProgress(cb),
  onSyncDone: (cb: (d: SyncDone) => void) => onSyncDone(cb),
  /** 编辑时：粘贴的答案代码/文本 → Markdown 答案（无状态） */
  transcribeAnswerText: (text: string) => invoke<string>("transcribe_answer_text_cmd", { text }),
  /** 编辑时：答案截图（data URL）→ Markdown 答案（无状态） */
  transcribeAnswerImage: (image: string) => invoke<string>("transcribe_answer_image_cmd", { image }),
  inboxSimilarityStart: () => invoke<void>("inbox_similarity_start_cmd"),
  similarQuestions: (id: string, n: number) =>
    invoke<SimilarHit[]>("similar_questions_cmd", { id, n }),
  judgeSimilarity: (idA: string, idB: string) =>
    invoke<{ relation: string; confidence: number }>("similarity_judge_cmd", { idA, idB }),
  /** 待入库题 vs 题库题的 LLM 终审（对比面板手动按钮） */
  judgeInboxSimilarity: (batch: string, questionId: string, idB: string) =>
    invoke<{ relation: string; confidence: number }>("inbox_similarity_judge_cmd", {
      batch,
      questionId,
      idB,
    }),
  /** 待确认队列单题的 Top-N 相似题（对比面板用，现场做 embedding） */
  inboxSimilarList: (batch: string, questionId: string, n: number) =>
    invoke<SimilarHit[]>("inbox_similar_list_cmd", { batch, questionId, n }),
  gitHistory: (limit?: number) => invoke<CommitInfo[]>("git_history_cmd", { limit }),
  gitCommit: (message: string) => invoke<string | null>("git_commit_cmd", { message }),
  gitReset: (oid: string) => invoke<void>("git_reset_cmd", { oid }),
  gitFork: (dest: string, name: string) => invoke<void>("git_fork_cmd", { dest, name }),
  gitMerge: (otherPath: string, favor: "auto" | "ours" | "theirs") =>
    invoke<MergeOutcome>("git_merge_cmd", { otherPath, favor }),
  getSettings: () => invoke<AppSettings>("get_settings"),
  /** 返回 true = embedding 配置变化、旧相似索引已自动清空（v0.41.0） */
  saveSettings: (settings: AppSettings) => invoke<boolean>("save_settings", { settings }),
  testLlm: (cfg: LlmConfig) => invoke<string>("test_llm", { cfg }),
  ocrStatus: () => invoke<OcrStatus>("ocr_status"),
  ocrStart: () => invoke<OcrStatus>("ocr_start"),
  ocrStop: () => invoke<void>("ocr_stop"),
  ocrTest: (imagePath: string) => invoke<string>("ocr_test", { imagePath }),
  /** v0.32.0 智能助手：发送消息（后台跑 agent 循环，事件经 onAssistantEvent 推送） */
  /** v0.39.2 selected = 题库管理界面当前勾选的题目 id（发送时快照，助手可见） */
  /** v0.41.2 inboxSelected = 待入库列表当前勾选的 "batch/question_id" 键 */
  assistantSend: (text: string, selected: string[], inboxSelected: string[]) =>
    invoke<void>("assistant_send_cmd", { text, selected, inboxSelected }),
  assistantClear: () => invoke<void>("assistant_clear_cmd"),
  assistantCancel: () => invoke<void>("assistant_cancel_cmd"),
  /** v0.34.0 答复写操作审批 / git 提交询问（id 来自 approval 事件） */
  assistantApprove: (id: number, allow: boolean) =>
    invoke<void>("assistant_approve_cmd", { id, allow }),
};

// ---------- 导入进度事件 ----------

export async function onImportProgress(cb: (p: ImportProgress) => void): Promise<UnlistenFn> {
  return listen<ImportProgress>("import-progress", (e) => cb(e.payload));
}

// ---------- 相似题索引（embedding）进度事件 ----------

export interface EmbedProgress {
  done: number;
  total: number;
}

export async function onEmbedProgress(cb: (p: EmbedProgress) => void): Promise<UnlistenFn> {
  return listen<EmbedProgress>("embed-progress", (e) => cb(e.payload));
}

export interface EmbedDone {
  ok: boolean;
  count?: number;
  error?: string;
}

export async function onEmbedDone(cb: (d: EmbedDone) => void): Promise<UnlistenFn> {
  return listen<EmbedDone>("embed-done", (e) => cb(e.payload));
}

// ---------- 导出 / 模板事件（v0.30.0） ----------

/** PDF 编译完成（成功给 pdf_path，失败给原因——tectonic 缺失/编译错误/超时） */
export async function onExportDone(cb: (d: ExportDone) => void): Promise<UnlistenFn> {
  return listen<ExportDone>("exam-export-done", (e) => cb(e.payload));
}

/** v0.38.3 导出页「编译」按钮的编译结果（后台编译完成后推送） */
export async function onTexCompileDone(cb: (d: TexCompileDone) => void): Promise<UnlistenFn> {
  return listen<TexCompileDone>("tex-compile-done", (e) => cb(e.payload));
}

/** 模板样张 PDF 编译完成；失败时 log_path 指向完整 compile.log（含超时前输出）。 */
export async function onTemplateReady(cb: (d: { name: string; ok: boolean; message: string; preview?: boolean; log_path?: string | null }) => Promise<void> | void): Promise<UnlistenFn> {
  return listen<{ name: string; ok: boolean; message: string; preview?: boolean; log_path?: string | null }>("template-ready", (e) => cb(e.payload));
}

// ---------- 批量生成答案 / 答案转写（v0.24.0） ----------

export interface AnswerProgress {
  done: number;
  total: number;
  message: string;
}

export async function onAnswerProgress(cb: (p: AnswerProgress) => void): Promise<UnlistenFn> {
  return listen<AnswerProgress>("answer-progress", (e) => cb(e.payload));
}

export interface AnswerDone {
  ok: boolean;
  generated?: number;
  skipped?: number;
  errors?: string[];
  error?: string;
}

export async function onAnswerDone(cb: (d: AnswerDone) => void): Promise<UnlistenFn> {
  return listen<AnswerDone>("answer-done", (e) => cb(e.payload));
}

/** 批量生成答案（后台任务）：只处理答案为空的题，已有答案的跳过 */
export async function generateAnswersStart(ids: string[]): Promise<void> {
  await invoke("generate_answers_start_cmd", { ids });
}

// ---------- WebDAV 同步（v0.44.0） ----------

export interface SyncProgress {
  /** 扫描远端 / 上传 / 下载 / 冲突处理 / 同步 */
  phase: string;
  done: number;
  total: number;
  path: string;
}

export async function onSyncProgress(cb: (p: SyncProgress) => void): Promise<UnlistenFn> {
  return listen<SyncProgress>("sync-progress", (e) => cb(e.payload));
}

export interface SyncDone {
  ok: boolean;
  cancelled?: boolean;
  /** v0.44.11：本结果包含每日自动全量校验（快速同步后的自检第二轮） */
  auto_check?: boolean;
  uploaded?: number;
  downloaded?: number;
  unchanged?: number;
  /** 镜像方向删除的文件数（push 删远端 / pull 删本地，本地删除移入 .qb/trash/） */
  deleted_remote?: number;
  deleted_local?: number;
  conflicts?: string[];
  errors?: string[];
  error?: string;
  /** v0.44.17：本次待传中「此前标记已传却在远端缺失」的数量（>0 = 历史遗留异常） */
  trusted_reuploaded?: number;
  /** v0.44.17：每日自动校验补传达上限（100/次），剩余需手动继续 */
  heal_capped?: boolean;
  heal_remaining?: number;
  /** v0.47.3：同步后的增量索引重建失败（同步本身可能已成功） */
  index_error?: string;
}

export async function onSyncDone(cb: (d: SyncDone) => void): Promise<UnlistenFn> {
  return listen<SyncDone>("sync-done", (e) => cb(e.payload));
}

/** 立即同步（后台任务）；配置未填时后端报错。fullCheck = 全量校验远端（慢，按需）
 *  direction = 同步方向：merge 双向合并（默认，删除不传播）/ push 以本地为准 / pull 以远端为准 */
export async function syncStart(
  fullCheck?: boolean,
  direction?: SyncDirection,
): Promise<void> {
  await invoke("sync_start_cmd", { fullCheck, direction });
}

export async function syncCancel(): Promise<void> {
  await invoke("sync_cancel_cmd");
}

export interface DavTestResult {
  ok: boolean;
  message: string;
}

/** 测试 WebDAV 连接（入参为当前表单值，不保存、不改远端数据） */
export async function syncTest(cfg: WebDavConfig): Promise<DavTestResult> {
  return invoke<DavTestResult>("sync_test_cmd", { cfg });
}

/** v0.44.5 当前题库与远端的同步状态（打开题库时检查；顶栏同步按钮据此换图标） */
export interface SyncStatusResult {
  state: "synced" | "pending" | "unconfigured" | "error";
  uploads: number;
  downloads: number;
  message: string;
  /** v0.44.10 依据构成：远端清单文件总数 / 其中凭本地信任指纹判为已上传的数量 */
  remote_count?: number;
  trusted?: number;
}

export async function syncStatus(): Promise<SyncStatusResult> {
  return invoke<SyncStatusResult>("sync_status_cmd");
}

/** 同步方向：merge 双向合并（删除不传播）/ push 以本地为准镜像上传 / pull 以远端为准镜像拉取 */
export type SyncDirection = "merge" | "push" | "pull";

/** 镜像方向执行前预览（只读，不传输不删除） */
export interface MirrorPreview {
  uploads: number;
  downloads: number;
  deletes_remote: number;
  deletes_local: number;
  unchanged: number;
  local_count: number;
  remote_count: number;
  /** 删除数超过对侧总数一半 → 执行时会被防误删阈值中止 */
  blocked: boolean;
}

export async function syncPreview(direction: SyncDirection): Promise<MirrorPreview> {
  return invoke<MirrorPreview>("sync_preview_cmd", { direction });
}

/** 编辑时：粘贴的答案代码/文本 → Markdown 答案（无状态，不读写题库） */
export async function transcribeAnswerText(text: string): Promise<string> {
  return invoke<string>("transcribe_answer_text_cmd", { text });
}

/** 编辑时：答案截图（data URL）→ Markdown 答案（无状态，不读写题库） */
export async function transcribeAnswerImage(image: string): Promise<string> {
  return invoke<string>("transcribe_answer_image_cmd", { image });
}

// ---------- 智能助手事件（v0.32.0） ----------

/** 助手事件：delta=增量正文 tool=调用了工具 done=本轮完成 error=出错 */
export interface AssistantEvent {
  kind: string;
  text?: string | null;
  tool?: string | null;
  tool_args?: string | null;
  error?: string | null;
  /** v0.34.0 kind="approval" 时的审批请求 id（assistantApprove 回传） */
  approval_id?: number | null;
  /** kind="approval"|"git-ask" 时的人类可读摘要 */
  summary?: string | null;
  /** kind="approval"|"git-ask" 时的受影响题数 */
  affected?: number | null;
  /** kind="approval" 时的受影响题目 id 示例 */
  sample_ids?: string[] | null;
  /** v0.35.0 kind="approval" 时的附加详情（如待执行 Python 脚本） */
  detail?: string | null;
}

export async function onAssistantEvent(cb: (e: AssistantEvent) => void): Promise<UnlistenFn> {
  return listen<AssistantEvent>("assistant-event", (e) => cb(e.payload));
}

/** v0.34.0 助手写操作完成：题库文件有变动，各视图应刷新 */
export async function onAssistantVaultChanged(cb: () => void): Promise<UnlistenFn> {
  return listen("assistant-vault-changed", () => cb());
}

// ---------- 待确认队列相似度检测事件 ----------

// ---------- 本地 git 版本记录 ----------

export interface CommitInfo {
  oid: string;
  short: string;
  message: string;
  /** Unix 秒 */
  time: number;
  parents: string[];
  /** 是否在当前 HEAD 历史上；false 表示回溯后「未来」的提交（reflog 找回），前端暗色呈现 */
  on_head: boolean;
}

export interface MergeOutcome {
  merged: boolean;
  commit?: string | null;
  conflicts: string[];
}

export async function onGitCommit(cb: (c: { short: string; message: string }) => void): Promise<UnlistenFn> {
  return listen<{ short: string; message: string }>("git-commit", (e) => cb(e.payload));
}

export interface InboxSimResult {
  batch: string;
  question_id: string;
  score?: number | null;
  match_id?: string | null;
  match_chapter?: string | null;
  match_excerpt?: string | null;
}

export async function onInboxSimProgress(
  cb: (p: { done: number; total: number }) => void,
): Promise<UnlistenFn> {
  return listen<{ done: number; total: number }>("inbox-sim-progress", (e) => cb(e.payload));
}

export async function onInboxSimDone(
  cb: (r: { ok: boolean; results?: InboxSimResult[]; error?: string }) => void,
): Promise<UnlistenFn> {
  return listen<{ ok: boolean; results?: InboxSimResult[]; error?: string }>(
    "inbox-sim-done",
    (e) => cb(e.payload),
  );
}

export async function onImportDone(
  cb: (r: { ok: boolean; report?: ImportReport; error?: string; cancelled?: boolean }) => void,
): Promise<UnlistenFn> {
  return listen<{ ok: boolean; report?: ImportReport; error?: string; cancelled?: boolean }>(
    "import-done",
    (e) => cb(e.payload),
  );
}
