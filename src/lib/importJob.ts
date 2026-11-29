// 导入任务的全局 store：进度事件在这里汇聚，导入界面关闭（后台导入）后状态不丢，
// 随时可重新打开；App 底部的迷你进度条也订阅它。
import { onImportDone, onImportProgress, type ImportProgress, type ImportReport } from "./api";

export interface ImportJob {
  running: boolean;
  jobId: string | null;
  phase: string;
  current: number;
  total: number;
  message: string;
  /** 转写阶段最近完成页的缩略图（data URL） */
  pageImage: string | null;
  /** v0.24.1 当前事件对应的页码（结构化时=正在处理题目所在页），截图条高亮用 */
  page: number | null;
  /** v0.23.0 已见页面缩略图（拆页/转写事件累积，页码 → data URL），横向截图条用 */
  pageImages: Record<number, string>;
  /** v0.26.0 智能筛选判为「非习题页」的页码，截图条 blackout 标注 */
  screenedPages: number[];
  /** v0.26.0 每页 OCR 转写文本（页码 → Markdown 截断），与页图并列预览 */
  ocrByPage: Record<number, string>;
  /** 结构化阶段正在处理的分段文本开头 */
  snippet: string | null;
  log: string[];
  done: boolean;
  /** 用户点了暂停：管线停在当前页/题，恢复后继续 */
  paused: boolean;
  /** 用户主动中断（区别于失败） */
  cancelled: boolean;
  error: string | null;
  report: ImportReport | null;
  /** 本任务开始时间（首个进度事件到达时记录），用于耗时预估 */
  startedAt: number | null;
}

const initial: ImportJob = {
  running: false,
  jobId: null,
  phase: "",
  current: 0,
  total: 0,
  message: "",
  pageImage: null,
  page: null,
  pageImages: {},
  screenedPages: [],
  ocrByPage: {},
  snippet: null,
  log: [],
  done: false,
  paused: false,
  cancelled: false,
  error: null,
  report: null,
  startedAt: null,
};

let state: ImportJob = { ...initial };
const subs = new Set<(s: ImportJob) => void>();
let listenerStarted = false;

function emit() {
  subs.forEach((cb) => cb(state));
}

/** 启动全局监听（幂等，App 挂载时调用一次）。 */
export function ensureImportJobListener() {
  if (listenerStarted) return;
  listenerStarted = true;
  void onImportProgress((p: ImportProgress) => {
    state = {
      ...state,
      running: true,
      jobId: p.job_id,
      phase: p.phase,
      current: p.current,
      total: p.total,
      message: p.message,
      pageImage: p.page_image ?? state.pageImage,
      // v0.24.1 页码显式给出时用页码；旧事件缺 page 但有图时退回 current
      page: p.page ?? (p.page_image != null ? p.current : state.page),
      // v0.23.0 累积页面缩略图（键=页码；结构化阶段同页重复覆盖，保持最新）
      pageImages:
        p.page_image != null
          ? { ...state.pageImages, [p.page ?? p.current]: p.page_image }
          : state.pageImages,
      snippet: p.snippet ?? null,
      // v0.26.0 筛选跳页清单（一次筛选事件带全量；缺省沿用旧值）
      screenedPages: p.screened_out_pages ?? state.screenedPages,
      // v0.26.0 累积每页 OCR 文本（键=页码；截断文本由后端给出）
      ocrByPage:
        p.ocr_text != null && p.page != null
          ? { ...state.ocrByPage, [p.page]: p.ocr_text }
          : state.ocrByPage,
      // 同一任务的后续事件沿用首次记录的启动时间；新任务重新计时
      startedAt:
        state.running && state.jobId === p.job_id
          ? (state.startedAt ?? Date.now())
          : Date.now(),
      log: [...state.log, `[${p.phase}] ${p.message}`].slice(-200),
    };
    emit();
  });
  void onImportDone((r) => {
    const line = r.ok
      ? `完成：${r.report!.pages} 页 → ${r.report!.questions} 题` +
        (r.report!.duplicates > 0 ? `（自动去重 ${r.report!.duplicates} 题）` : "")
      : r.cancelled
        ? "已中断（中断前的成果保留在待确认队列）"
        : `失败：${r.error}`;
    state = {
      ...state,
      running: false,
      done: true,
      paused: false,
      cancelled: !!r.cancelled,
      error: r.ok ? null : (r.error ?? null),
      report: r.report ?? null,
      log: [...state.log, line].slice(-200),
    };
    pausedAt = null;
    emit();
  });
}

// ---------- 耗时预估 ----------

/** 导入各阶段的先后顺序（「完成」不在内，出现时任务已结束）。 */
const PHASE_ORDER = ["拆页", "筛选", "转写", "分段", "结构化", "查重"];

/** 各阶段占整次导入耗时的经验权重（视觉转写与习题页筛选是大头），用于整体进度折算。 */
const PHASE_WEIGHTS: Record<string, number> = {
  拆页: 0.03,
  筛选: 0.12,
  转写: 0.45,
  分段: 0.05,
  结构化: 0.25,
  查重: 0.1,
};

/** 预估结果：已用时始终可得；remainingSec 为 null 表示样本不足暂不出数。 */
export interface ImportEta {
  elapsedSec: number;
  remainingSec: number | null;
}

/** 把秒数格式化成「N 秒 / N 分钟 / N 小时 N 分钟」。 */
export function formatDuration(sec: number): string {
  const s = Math.max(0, Math.round(sec));
  if (s < 90) return `${s} 秒`;
  const m = Math.round(s / 60);
  if (m < 90) return `${m} 分钟`;
  return `${Math.floor(m / 60)} 小时 ${m % 60} 分钟`;
}

/**
 * 预估导入剩余时间：把当前阶段进度按经验权重折算成整体进度分数，
 * 用「已用时 ÷ 进度分数」外推总时长。运行满 15 秒且进度 ≥3% 才出数，
 * 避免起步瞬间的极端值；暂停/未运行返回 null。
 */
export function estimateImport(job: ImportJob, now: number = Date.now()): ImportEta {
  const elapsedSec = job.startedAt != null ? Math.max(0, (now - job.startedAt) / 1000) : 0;
  if (!job.running || job.paused || job.total <= 0 || elapsedSec < 15) {
    return { elapsedSec, remainingSec: null };
  }
  const idx = PHASE_ORDER.indexOf(job.phase);
  if (idx < 0) return { elapsedSec, remainingSec: null };
  let frac = 0;
  for (let i = 0; i < idx; i++) frac += PHASE_WEIGHTS[PHASE_ORDER[i]];
  frac += (PHASE_WEIGHTS[job.phase] ?? 0) * Math.min(1, job.current / job.total);
  if (frac < 0.03) return { elapsedSec, remainingSec: null };
  const remainingSec = Math.max(0, elapsedSec / frac - elapsedSec);
  return { elapsedSec, remainingSec };
}

export function getImportJob(): ImportJob {
  return state;
}

export function subscribeImportJob(cb: (s: ImportJob) => void): () => void {
  subs.add(cb);
  return () => {
    subs.delete(cb);
  };
}

/** 开始新任务前重置（页图/日志清空）。 */
export function resetImportJob(): void {
  state = { ...initial };
  pausedAt = null;
  emit();
}

/** 暂停时刻：恢复时把暂停时长折进 startedAt，暂停期间不计入耗时预估。 */
let pausedAt: number | null = null;

/** 把任务状态翻译成用户看得懂的状态文字（导入视图与迷你进度条共用）。 */
export function describeJob(j: ImportJob): string {
  if (j.cancelled) return "导入已中断：中断前的成果保留在待确认队列";
  if (j.done) {
    if (j.report) {
      const dur =
        j.startedAt != null ? `，用时 ${formatDuration((Date.now() - j.startedAt) / 1000)}` : "";
      return `导入完成：${j.report.pages} 页 → ${j.report.questions} 题${dur}，请到左栏「待入库」逐题确认`;
    }
    return `导入失败：${j.error}`;
  }
  if (j.paused) return "导入已暂停（点 ▶ 恢复继续导入）";
  switch (j.phase) {
    case "拆页":
      return "正在进行拆页…";
    case "筛选":
      return j.message || "正在筛选习题页…";
    case "转写":
      return j.total > 0 ? `正在 OCR 转写（第 ${j.current}/${j.total} 页）…` : "正在 OCR 转写…";
    case "分段":
      return "正在切分题目…";
    case "结构化":
      return j.total > 0
        ? `正在 AI 结构化：知识点 / 难度 / 答案（第 ${j.current}/${j.total} 题）…`
        : "正在 AI 结构化…";
    case "查重":
      return j.message || "正在语义查重…";
    case "完成":
      return "导入完成";
    default:
      return j.message || "准备中…";
  }
}

/** 标记暂停/恢复（由调用方先发 import_pause/import_resume 命令，这里同步 UI 状态）。 */
export function setImportJobPaused(paused: boolean): void {
  if (state.paused === paused) return;
  if (paused) {
    pausedAt = Date.now();
  } else if (pausedAt != null && state.startedAt != null) {
    state = { ...state, startedAt: state.startedAt + (Date.now() - pausedAt) };
    pausedAt = null;
  }
  state = {
    ...state,
    paused,
    log: [...state.log, paused ? "已暂停（点继续恢复导入）" : "已恢复"].slice(-200),
  };
  emit();
}
