import { useCallback, useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api } from "../lib/api";
import { describeJob, estimateImport, formatDuration, getImportJob, resetImportJob, setImportJobPaused, subscribeImportJob, type ImportJob } from "../lib/importJob";
import { IconBackground, IconPause, IconPlay, IconStop } from "./icons";

/** File（剪贴板图片）→ base64（去掉 DataURL 前缀）。 */
function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const url = String(reader.result);
      resolve(url.slice(url.indexOf(",") + 1));
    };
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

/** 导入题目模块：选 PDF/图片 → AI 管线。导入在后台线程运行，切到其他模块不中断，底部迷你进度条可随时调回。 */
export default function ImportView({
  onVaultChanged,
}: {
  onVaultChanged: () => void;
}) {
  const [path, setPath] = useState("");
  const [pageRanges, setPageRanges] = useState("");
  const [toc, setToc] = useState("");
  const [screenExercises, setScreenExercises] = useState(true);
  /** 按文件夹结构归纳章节（v0.16.0）：子文件夹名 = 章节，仅文件夹导入有效 */
  const [byStructure, setByStructure] = useState(false);
  /** 按题库现有章节分类（v0.19.0）：白名单 = 题库全部既有章节，AI 不新建章节 */
  const [byVaultChapters, setByVaultChapters] = useState(false);
  /** v0.23.0 不导入例题（分段阶段排除讲解性例题） */
  const [skipExamples, setSkipExamples] = useState(false);
  /** 所选 PDF 的总页数（pdfinfo；非 PDF / 查询失败为 null），用于页码范围提示与校验 */
  const [pdfPages, setPdfPages] = useState<number | null>(null);
  const [pageErr, setPageErr] = useState<string | null>(null);
  // 题目来源（必填）：固定选项 + 「其它」自定义文本；整批导入的题目统一打上。
  // 除「其它」外，每个分类都必须再填一条详细说明（书名/年代/赛事等）。
  const SOURCES = ["教科书", "习题集", "网络资源", "试卷", "竞赛", "考研真题", "自拟题目", "其它"];
  /** 各分类的详细说明提示（label = 输入框前的引导词）；自定义大类用兜底提示 */
  const SOURCE_DETAILS: Record<string, { label: string; placeholder: string }> = {
    教科书: { label: "书名", placeholder: "如：数学分析（陈纪修，下册）" },
    习题集: { label: "书名", placeholder: "如：数学分析习题集（伍胜健）" },
    网络资源: { label: "出处", placeholder: "如：学校题库网站 / 知乎 / B 站专栏" },
    试卷: { label: "考试信息", placeholder: "如：2024 秋季期中 / 2023 期末 A 卷" },
    竞赛: { label: "赛事信息", placeholder: "如：2024 全国大学生数学竞赛（数学类）" },
    考研真题: { label: "考试信息", placeholder: "如：2025 数学一 / 2023 某校考研真题" },
    自拟题目: { label: "备注", placeholder: "如：课堂练习自命题" },
  };
  const [source, setSource] = useState("");
  const [sourceCustom, setSourceCustom] = useState("");
  const [sourceDetail, setSourceDetail] = useState("");
  const resolvedSource = source === "其它" ? sourceCustom.trim() : source;
  const needsDetail = source !== "" && source !== "其它";
  const resolvedDetail = needsDetail ? sourceDetail.trim() : "";
  /** 来源是否已完整填写（分类 + 除「其它」外的详细说明） */
  const sourceReady = !!resolvedSource && (!needsDetail || !!resolvedDetail);
  const sourceHint = () => {
    if (!source) return "请选择题目来源（必填）";
    if (source === "其它") return "请填写「其它」来源的具体内容";
    return `请填写「${source}」的详细说明（${SOURCE_DETAILS[source]?.label ?? "详细说明"}）`;
  };
  // 自填来源记忆：导入时后端自动记住，这里负责展示与选择
  const [customSources, setCustomSources] = useState<string[]>([]);
  const refreshCustomSources = useCallback(
    () => api.getSettings().then((s) => setCustomSources(s.custom_sources ?? [])).catch(() => {}),
    [],
  );
  // v0.38.7 题库级自定义大类（存 .qb/vault.json）：导入页可自加，跟随题库
  const [vaultCats, setVaultCats] = useState<string[]>([]);
  const refreshVaultCats = useCallback(
    () => api.vaultSourceCategories().then(setVaultCats).catch(() => {}),
    [],
  );
  /** 「+ 新增大类」展开态与输入草稿 */
  const [addingCat, setAddingCat] = useState(false);
  const [newCat, setNewCat] = useState("");
  const [catError, setCatError] = useState<string | null>(null);
  const submitNewCat = async () => {
    const name = newCat.trim();
    if (!name) return;
    try {
      const list = await api.vaultSourceCategoryAdd(name);
      setVaultCats(list);
      setNewCat("");
      setAddingCat(false);
      setCatError(null);
      // 新增即选中，接着填详细说明就能用
      setSource(name);
      setSourceDetail("");
    } catch (e) {
      setCatError(String(e));
    }
  };
  // 导入任务状态来自全局 store：切走模块再切回来，进度/日志都在
  const [job, setJob] = useState<ImportJob>(() => getImportJob());
  const [startError, setStartError] = useState<string | null>(null);
  const logRef = useRef<HTMLDivElement>(null);
  const doneHandled = useRef(false);

  useEffect(() => subscribeImportJob(setJob), []);
  // 导入中每秒走一次表：已用时/预计剩余为实时值（store 只在进度事件时触发）
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!job.running || job.paused) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [job.running, job.paused]);
  const eta = estimateImport(job, now);

  useEffect(() => {
    refreshCustomSources();
    refreshVaultCats();
  }, [refreshCustomSources, refreshVaultCats]);
  // 任务结束：刷新题库统计与来源记忆（只处理一次）；待确认队列在「待入库」模块自行刷新
  useEffect(() => {
    if (job.done && !doneHandled.current) {
      doneHandled.current = true;
      refreshCustomSources();
      onVaultChanged();
    }
    if (!job.done) doneHandled.current = false;
  }, [job.done, onVaultChanged, refreshCustomSources]);

  useEffect(() => {
    logRef.current?.scrollTo(0, logRef.current.scrollHeight);
  }, [job.log]);

  const pick = async () => {
    const f = await open({
      title: "选择导入来源（PDF / .tex / 图片文件夹）",
      filters: [{ name: "PDF", extensions: ["pdf"] }, { name: "LaTeX", extensions: ["tex"] }],
    });
    if (!f) return;
    const p = String(f);
    setPath(p);
    setPdfPages(null);
    setPageErr(null);
    if (p.toLowerCase().endsWith(".pdf")) {
      api.pdfPageCount(p).then(setPdfPages).catch(() => setPdfPages(null));
    }
  };

  /** 客户端预检页码范围（与后端 parse_page_ranges 同规则）：格式 + PDF 页数越界。 */
  const checkPageRanges = (): string | null => {
    const s = pageRanges.trim();
    if (!s || pdfPages == null) return null;
    for (const part of s.split(",")) {
      const t = part.trim();
      if (!t) continue;
      const m = t.match(/^(\d+)(?:\s*-\s*(\d+))?$/);
      if (!m) return `页码格式看不懂：「${t}」（示例：128-141, 215-228）`;
      const a = Number(m[1]);
      const b = m[2] != null ? Number(m[2]) : a;
      if (a < 1 || a > pdfPages || b < 1 || b > pdfPages) {
        return `页码 ${t} 超出范围（该 PDF 共 ${pdfPages} 页）`;
      }
      if (b < a) return `页码区间反了：「${t}」`;
    }
    return null;
  };

  const start = async () => {
    if (!path) return;
    if (!sourceReady) {
      setStartError(sourceHint());
      return;
    }
    const pe = checkPageRanges();
    setPageErr(pe);
    if (pe) return;
    resetImportJob();
    setStartError(null);
    try {
      await api.importStart(path, pageRanges.trim() || undefined, screenExercises, buildChapters(), resolvedSource, resolvedDetail || undefined, byStructure, byVaultChapters, skipExamples);
    } catch (e) {
      setStartError(`启动失败：${e}`);
    }
  };

  // 本书目录：每行一个章节路径；提供后 AI 只把题目归入这些既有章节
  const buildChapters = (): string[] | undefined => {
    const chapters = toc
      .split(/\n+/)
      .map((s) => s.trim())
      .filter(Boolean);
    return chapters.length ? chapters : undefined;
  };

  /** v0.22.0 扫描页预览高度（px，记忆在 qv.scanH）：拖下方拖拽条调大，方便看清页面。 */
  const [scanH, setScanH] = useState(() => {
    const v = Number(localStorage.getItem("qv.scanH"));
    return Number.isFinite(v) && v >= 140 ? v : 176;
  });

  /** 粘贴截图导入：剪贴板里有图片时拦截粘贴事件（纯文本粘贴不受影响）。 */
  const onPasteImages = async (e: React.ClipboardEvent) => {
    const files: File[] = [];
    for (const item of Array.from(e.clipboardData?.items ?? [])) {
      if (item.kind === "file" && item.type.startsWith("image/")) {
        const f = item.getAsFile();
        if (f) files.push(f);
      }
    }
    if (files.length === 0) return;
    e.preventDefault();
    if (job.running) {
      setStartError("已有导入任务进行中，请等它结束（或中断）后再粘贴");
      return;
    }
    if (!sourceReady) {
      setStartError(sourceHint());
      return;
    }
    setStartError(null);
    try {
      const images = await Promise.all(
        files.map(async (f) => ({ b64: await fileToBase64(f), ext: f.type.split("/")[1] ?? "png" })),
      );
      resetImportJob();
      await api.importPaste(images, screenExercises, buildChapters(), resolvedSource, resolvedDetail || undefined, skipExamples);
    } catch (err) {
      setStartError(`粘贴导入启动失败：${err}`);
    }
  };

  /** 把题库现有章节路径填入目录框（作为本书目录的起点，再按需增删）。 */
  const fillTocFromVault = async () => {
    try {
      const s = await api.vaultStats();
      const names = s.chapters.map((c) => c.chapter).filter(Boolean);
      if (names.length) setToc(names.join("\n"));
    } catch {
      /* 忽略：未打开题库等 */
    }
  };

  /** 中断导入：后端在页/题粒度上停下，中断前的成果保留在待确认队列。 */
  const cancel = () => {
    if (!window.confirm("中断导入？已转写/结构化的题目会保留在待确认队列。")) return;
    void api.importCancel().catch(() => {});
  };

  /** 暂停/恢复：暂停时管线停在当前页/题，可随时恢复继续导入。 */
  const togglePause = () => {
    if (job.paused) {
      void api.importResume().catch(() => {});
      setImportJobPaused(false);
    } else {
      void api.importPause().catch(() => {});
      setImportJobPaused(true);
    }
  };

  // v0.27.2：外栏背景 + 3px 留白，内容区圆角卡片与题库管理统一
  return (
    <div className="flex-1 min-w-0 h-full bg-stone-50 p-[3px] flex flex-col" onPaste={onPasteImages}>
      <div className="flex-1 min-h-0 rounded-2xl border border-stone-200/80 bg-white shadow-sm overflow-y-auto p-4 space-y-3">
        {(job.running || job.done) && (
          <div
            className={`flex items-center gap-2 text-sm rounded px-3 py-2 ${
              job.cancelled
                ? "bg-amber-50 text-amber-700"
                : job.done && job.error
                  ? "bg-red-50 text-red-600"
                  : "bg-blue-50 text-blue-700"
            }`}
          >
            {job.running && !job.paused && (
              <span className="inline-block w-3 h-3 border-2 border-blue-500 border-t-transparent rounded-full animate-spin" />
            )}
            {job.running && job.paused && <IconPause className="w-3.5 h-3.5 text-blue-500 shrink-0" />}
            <span className="flex-1">{describeJob(job)}</span>
            {job.running && (
              <>
                <button
                  onClick={togglePause}
                  className="p-1 rounded border border-blue-300 text-blue-600 hover:bg-blue-100 shrink-0"
                  title={job.paused ? "恢复导入" : "暂停导入（可随时恢复）"}
                >
                  {job.paused ? <IconPlay className="w-4 h-4" /> : <IconPause className="w-4 h-4" />}
                </button>
                <button
                  onClick={cancel}
                  className="p-1 rounded border border-red-300 text-red-500 hover:bg-red-50 shrink-0"
                  title="中断导入（已转写/结构化的题目保留在待确认队列）"
                >
                  <IconStop className="w-4 h-4" />
                </button>
                <span className="text-[11px] text-blue-400 shrink-0 flex items-center gap-1" title="导入在后台继续：切到其他模块不受影响的，底部进度条可随时点回本页">
                  <IconBackground className="w-3.5 h-3.5" />
                  可切走
                </span>
              </>
            )}
          </div>
        )}
        {startError && <div className="text-sm bg-red-50 text-red-600 rounded px-3 py-2">{startError}</div>}
        {/* v0.23.0 拆页进度：横向页面截图条；v0.24.1 全程可见，高亮页跟随"正在处理哪页/哪题" */}
        {job.running && Object.keys(job.pageImages).length > 0 && (
          <PageStrip pages={job.pageImages} active={job.page ?? job.current} screened={job.screenedPages} />
        )}
        {job.running && (
          <div className="rounded-lg border border-stone-200 overflow-hidden bg-white">
            <div
              className="relative bg-stone-100 flex items-stretch justify-center overflow-hidden"
              style={{ height: scanH }}
            >
              {(() => {
                // v0.26.0 转写后：左图右文并列（OCR 小字体），扫描动画保留在页图上
                const ocrNow = job.page != null ? job.ocrByPage[job.page] : undefined;
                const band = (
                  <div
                    className="absolute left-0 right-0 h-12 pointer-events-none"
                    style={{
                      background:
                        "linear-gradient(to bottom, transparent, rgba(59,130,246,.30), transparent)",
                      borderTop: "1px solid rgba(59,130,246,.55)",
                      borderBottom: "1px solid rgba(59,130,246,.55)",
                      animation: "qv-scan-band 2.4s linear infinite",
                      animationPlayState: job.paused ? "paused" : "running",
                    }}
                  />
                );
                if (ocrNow != null) {
                  return (
                    <>
                      <div className="relative flex-1 min-w-0 flex items-center justify-center overflow-hidden">
                        {job.pageImage ? (
                          <img src={job.pageImage} alt="当前处理的页面" className="max-h-full object-contain" />
                        ) : (
                          <span className="text-xs text-stone-400">正在读取页面图像…</span>
                        )}
                        {job.pageImage && band}
                      </div>
                      <div className="w-1/2 shrink-0 overflow-y-auto border-l border-stone-200 bg-white px-2.5 py-1.5 text-[11px] leading-snug font-mono text-stone-600 whitespace-pre-wrap">
                        {ocrNow}
                      </div>
                    </>
                  );
                }
                return (
                  <>
                    {job.pageImage ? (
                      <img src={job.pageImage} alt="当前处理的页面" className="max-h-full object-contain" />
                    ) : (
                      <span className="text-xs text-stone-400">
                        {job.phase === "转写" ? "正在读取页面图像…" : "本阶段无页面图像"}
                      </span>
                    )}
                    {job.pageImage && band}
                  </>
                );
              })()}
              <span className="absolute left-2 top-1.5 px-1.5 py-0.5 rounded bg-stone-800/70 text-white text-[11px]">
                {job.paused ? "已暂停" : job.phase}
                {!job.paused && job.total > 0 ? ` ${job.current}/${job.total}` : ""}
              </span>
              {job.running && !job.paused && (
                <span
                  className="absolute right-2 top-1.5 px-1.5 py-0.5 rounded bg-stone-800/70 text-white text-[11px]"
                  title="已用时间为实际计时；预计剩余按当前速度与各阶段经验占比估算，仅供参考"
                >
                  已用时 {formatDuration(eta.elapsedSec)}
                  {eta.remainingSec != null && (
                    <> · 预计还需 {formatDuration(eta.remainingSec)}</>
                  )}
                </span>
              )}
            </div>
            {/* v0.22.0 高度拖拽条：上下拖动调大扫描页预览，方便看清题目（记忆在 qv.scanH） */}
            <div
              onMouseDown={(e) => {
                e.preventDefault();
                const startY = e.clientY;
                const startH = scanH;
                let last = startH;
                const onMove = (ev: MouseEvent) => {
                  last = Math.min(Math.max(startH + (ev.clientY - startY), 140), 720);
                  setScanH(last);
                };
                const onUp = () => {
                  window.removeEventListener("mousemove", onMove);
                  window.removeEventListener("mouseup", onUp);
                  localStorage.setItem("qv.scanH", String(Math.round(last)));
                };
                window.addEventListener("mousemove", onMove);
                window.addEventListener("mouseup", onUp);
              }}
              title="上下拖动：调大扫描页预览"
              className="h-2.5 cursor-row-resize group flex items-center justify-center border-t border-stone-100 hover:bg-blue-50 active:bg-blue-100"
            >
              <div className="w-10 h-1 rounded-full bg-stone-300 group-hover:bg-blue-400" />
            </div>
            {job.snippet && (
              <div className="px-3 py-1.5 text-xs text-stone-500 border-t border-stone-100 truncate">
                正在处理：{job.snippet}
              </div>
            )}
            <div className="h-1 bg-stone-100">
              <div
                className="h-1 bg-blue-500 transition-all duration-300"
                style={{
                  width: `${job.total > 0 ? Math.min(100, Math.round((job.current / job.total) * 100)) : 0}%`,
                }}
              />
            </div>
          </div>
        )}
        <div className="flex gap-2">
          <input
            value={path}
            onChange={(e) => setPath(e.target.value)}
            placeholder="PDF / .tex 文件路径，或图片 / .tex 文件夹路径"
            className="flex-1 px-3 py-2 border border-stone-300 rounded text-sm font-mono"
          />
          <button onClick={pick} className="px-3 py-2 rounded border border-stone-300 text-sm hover:bg-stone-50">
            选择…
          </button>
          <button
            onClick={start}
            disabled={job.running || !path || !sourceReady}
            title={!sourceReady ? sourceHint() : undefined}
            className="px-4 py-2 rounded bg-blue-600 text-white text-sm hover:bg-blue-500 disabled:opacity-50"
          >
            {job.running ? "导入中…" : "开始导入"}
          </button>
        </div>
        <div className="rounded-lg border-2 border-dashed border-stone-200 px-3 py-2.5 text-xs text-stone-400 text-center select-none">
          也可以直接粘贴截图导入：复制屏幕截图后，在本页任意位置按 ⌘V / Ctrl+V（支持一次粘贴多页，来源选项同上）
        </div>
        <div className="flex items-center gap-1.5 flex-wrap">
          <span className="text-sm text-stone-500 shrink-0">
            题目来源<span className="text-red-500">*</span>
          </span>
          {SOURCES.map((s) => (
            <button
              key={s}
              onClick={() => {
                setSource(s);
                setSourceDetail("");
              }}
              className={`px-2.5 py-1 rounded-full text-xs border ${
                source === s
                  ? "bg-stone-800 text-white border-stone-800"
                  : "border-stone-300 text-stone-600 hover:bg-stone-100"
              }`}
            >
              {s}
            </button>
          ))}
          {/* v0.38.7 题库级自定义大类（存 .qb/vault.json，跟随题库） */}
          {vaultCats.map((s) => (
            <button
              key={s}
              onClick={() => {
                setSource(s);
                setSourceDetail("");
              }}
              title="题库自定义大类"
              className={`px-2.5 py-1 rounded-full text-xs border ${
                source === s
                  ? "bg-stone-800 text-white border-stone-800"
                  : "border-blue-300 text-blue-600 hover:bg-blue-50"
              }`}
            >
              {s}
            </button>
          ))}
          {/* 新增自定义大类：展开输入框，确认后存进题库 .qb/vault.json */}
          {addingCat ? (
            <span className="flex items-center gap-1">
              <input
                autoFocus
                value={newCat}
                onChange={(e) => {
                  setNewCat(e.target.value);
                  setCatError(null);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void submitNewCat();
                  if (e.key === "Escape") {
                    setAddingCat(false);
                    setNewCat("");
                    setCatError(null);
                  }
                }}
                placeholder="新大类名称"
                className="w-32 px-2 py-1 border border-blue-300 rounded text-xs outline-none"
              />
              <button
                onClick={() => void submitNewCat()}
                disabled={!newCat.trim()}
                title="确认新增（存入题库）"
                className="px-2 py-1 rounded-full text-xs bg-blue-600 text-white hover:bg-blue-500 disabled:opacity-40"
              >
                添加
              </button>
              <button
                onClick={() => {
                  setAddingCat(false);
                  setNewCat("");
                  setCatError(null);
                }}
                title="取消"
                className="px-2 py-1 rounded-full text-xs border border-stone-300 text-stone-500 hover:bg-stone-100"
              >
                ✕
              </button>
            </span>
          ) : (
            <button
              onClick={() => setAddingCat(true)}
              title="新增自定义来源大类（存入题库，各机器共享）"
              className="px-2 py-1 rounded-full text-xs border border-dashed border-stone-300 text-stone-400 hover:border-blue-300 hover:text-blue-500"
            >
              ＋ 新增大类
            </button>
          )}
          {catError && <span className="text-[11px] text-red-500">{catError}</span>}
          {source === "其它" && (
            <input
              value={sourceCustom}
              onChange={(e) => setSourceCustom(e.target.value)}
              placeholder="填写来源，如：2024 秋季期中试卷"
              list="qv-custom-sources"
              className="flex-1 min-w-48 px-2 py-1 border border-stone-300 rounded text-sm"
            />
          )}
          <datalist id="qv-custom-sources">
            {customSources.map((s) => (
              <option key={s} value={s} />
            ))}
          </datalist>
        </div>
        {needsDetail && (
          <div className="flex items-center gap-1.5">
            <span className="text-xs text-stone-500 shrink-0 pl-1">
              {SOURCE_DETAILS[source]?.label ?? "详细说明"}
              <span className="text-red-500">*</span>
            </span>
            <input
              value={sourceDetail}
              onChange={(e) => setSourceDetail(e.target.value)}
              placeholder={SOURCE_DETAILS[source]?.placeholder ?? "如：年份 / 出处 / 备注"}
              className={`flex-1 min-w-48 px-2 py-1 border rounded text-sm ${
                sourceDetail.trim() ? "border-stone-300" : "border-amber-300"
              }`}
            />
            <span className="text-[11px] text-stone-400 shrink-0">随题目一起写入题库，可随时在编辑器中修改</span>
          </div>
        )}
        {source === "其它" && customSources.length > 0 && (
          <div className="flex items-center gap-1.5 flex-wrap px-0.5">
            <span className="text-[11px] text-stone-400 shrink-0">用过的来源：</span>
            {customSources.slice(0, 8).map((s) => (
              <button
                key={s}
                onClick={() => setSourceCustom(s)}
                title={`点击填入「${s}」`}
                className={`px-2 py-0.5 rounded-full text-[11px] border max-w-48 truncate ${
                  sourceCustom === s
                    ? "bg-stone-800 text-white border-stone-800"
                    : "border-stone-300 text-stone-500 hover:bg-stone-100"
                }`}
              >
                {s}
              </button>
            ))}
          </div>
        )}
        <div className="flex items-center gap-3">
          <div className="flex-1 relative">
            <input
              value={pageRanges}
              onChange={(e) => {
                setPageRanges(e.target.value);
                setPageErr(null);
              }}
              placeholder="页码范围，如 128-141, 215-228（留空 = 全部页；整本书建议看目录填习题所在段）"
              className={`w-full px-3 py-1.5 border rounded text-sm font-mono pr-24 ${
                pageErr ? "border-red-400" : "border-stone-300"
              }`}
            />
            {pdfPages != null && (
              <span
                className="absolute right-2 top-1/2 -translate-y-1/2 text-[11px] text-stone-400 bg-stone-100 rounded px-1.5 py-0.5"
                title="pdfinfo 读取的总页数"
              >
                共 {pdfPages} 页
              </span>
            )}
          </div>
          <label className="flex items-center gap-1.5 text-xs text-stone-500 shrink-0" title="先用视觉模型快速判别每页是否含习题，非习题页跳过昂贵的精转写；判不准的页保守保留">
            <input
              type="checkbox"
              checked={screenExercises}
              onChange={(e) => setScreenExercises(e.target.checked)}
            />
            智能筛选习题页
          </label>
          <label
            className="flex items-center gap-1.5 text-xs text-stone-500 shrink-0"
            title="仅对文件夹导入有效：按所选文件夹内的子文件夹归纳章节，子文件夹名即章节名（如 images/第三章/…）；PDF / 单个 .tex 没有目录结构"
          >
            <input
              type="checkbox"
              checked={byStructure}
              onChange={(e) => setByStructure(e.target.checked)}
            />
            按文件夹结构归纳章节
          </label>
          <label
            className="flex items-center gap-1.5 text-xs text-stone-500 shrink-0"
            title="把题库现有的全部章节作为白名单：AI 只能把新题归入这些既有章节（与下方「本书目录」合并），不会新建章节"
          >
            <input
              type="checkbox"
              checked={byVaultChapters}
              onChange={(e) => setByVaultChapters(e.target.checked)}
            />
            按题库现有章节分类
          </label>
          <label
            className="flex items-center gap-1.5 text-xs text-stone-500 shrink-0"
            title="不导入例题：以「例 3.1」「例2、」等题号开头的讲解性例题在分段时被排除（LLM 识别 + 题号规则兜底），只保留习题"
          >
            <input
              type="checkbox"
              checked={skipExamples}
              onChange={(e) => setSkipExamples(e.target.checked)}
            />
            不导入例题
          </label>
        </div>
        {pageErr && <div className="text-xs text-red-500 -mt-1">{pageErr}</div>}
        <div>
          <div className="flex items-center gap-2 mb-1">
            <span className="text-xs text-stone-500">本书目录（可选）：填入后 AI 只把题目归入这些章节，导入完成即自动分好类</span>
            <button
              onClick={fillTocFromVault}
              className="px-1.5 py-0.5 rounded border border-stone-300 text-stone-500 text-[11px] hover:bg-stone-100"
              title="把题库现有章节路径填入下方（可在基础上按本书增删）"
            >
              从题库填入
            </button>
          </div>
          <textarea
            value={toc}
            onChange={(e) => setToc(e.target.value)}
            rows={4}
            placeholder={"每行一个章节路径（多级用 / 分隔），按书中目录抄录，例如：\n一、多元函数微分学\n一、多元函数微分学/泰勒公式\n二、重积分/三重积分"}
            className="w-full px-3 py-1.5 border border-stone-300 rounded text-sm font-mono resize-y"
          />
        </div>
        <div ref={logRef} className="h-64 overflow-y-auto bg-stone-900 text-stone-200 rounded p-3 text-xs font-mono space-y-0.5">
          {job.log.length === 0 && <div className="text-stone-500">日志输出…（首次运行 tectonic/LLM 可能较慢）</div>}
          {job.log.map((l, i) => (
            <div key={i}>{l}</div>
          ))}
          {job.report && job.report.errors.length > 0 && (
            /* v0.26.2 逐条一行，不再用「；」挤成一行 */
            <div className="text-amber-400 mt-2 space-y-0.5">
              <div>警告 {job.report.errors.length} 条：</div>
              {job.report.errors.map((w, i) => (
                <div key={i}>· {w}</div>
              ))}
            </div>
          )}
        </div>
        <p className="text-xs text-stone-400">
          扫描件/PDF/图片管线：拆页 → OCR 转写（设置中选择云服务/本地/视觉模型）→ LLM 分段 →
          LLM 结构化 → 待确认队列。LaTeX 源码：直接 LLM 分段与结构化（公式保留 LaTeX，
          tikzpicture 转为 ```tikz 块）。整本书建议按章节分批导入。
        </p>
      </div>
    </div>
  );
}


/** v0.23.0 拆页截图条：按页序横向排列缩略图，当前页高亮并平滑滚动到居中。
 *  v0.24.1 事件可能成批到达（拆页/转写一瞬间发完全部页）： displayed 序号逐帧向目标步进，
 *  无论事件多快都能看到"逐页推进"的动画，而不是直接跳到最后一页。 */
function PageStrip({ pages, active, screened = [] }: { pages: Record<number, string>; active: number; screened?: number[] }) {
  const nums = Object.keys(pages)
    .map(Number)
    .sort((a, b) => a - b);
  const targetIdx = Math.max(0, nums.indexOf(active));
  const [shownIdx, setShownIdx] = useState(targetIdx);
  useEffect(() => {
    // 目标倒退（新一轮/重新拆页）直接跳；前进则每 ~70ms 走一格，形成逐页滚动动画
    setShownIdx((cur) => {
      if (targetIdx <= cur) return targetIdx;
      const t = setInterval(() => {
        setShownIdx((c) => {
          if (c >= targetIdx) {
            clearInterval(t);
            return c;
          }
          return c + 1;
        });
      }, 70);
      return cur;
    });
  }, [targetIdx]);
  if (nums.length === 0) return null;
  const THUMB = 72; // 缩略图宽（px），含 gap 的步距在 style 里统一算
  const activeIdx = shownIdx;
  return (
    <div className="rounded-lg border border-stone-200 bg-white overflow-hidden">
      <div className="relative h-[104px] overflow-hidden">
        <div
          className="absolute top-2 flex gap-2 transition-transform duration-500 ease-in-out"
          style={{
            left: "50%",
            transform: `translateX(calc(-${(activeIdx + 0.5) * (THUMB + 8)}px))`,
          }}
        >
          {nums.map((n, i) => (
            <div
              key={n}
              className={`relative shrink-0 rounded overflow-hidden border-2 transition-colors ${
                n === nums[activeIdx] ? "border-blue-500 shadow-md" : "border-stone-200 opacity-75"
              }`}
              style={{ width: THUMB, height: 96 }}
            >
              {/* v0.26.10 角标一律显示相对页码（本次导入的第 i+1 页，与进度文案"第 N/共 M 页"一致）；原始页码放悬停提示 */}
              <img src={pages[n]} alt={`第 ${i + 1} 页`} title={`原始第 ${n} 页`} className="w-full h-full object-cover" />
              {/* v0.26.0 被智能筛选判为非习题页的：暗色前景 blackout + 居中标注 */}
              {screened.includes(n) && (
                <div className="absolute inset-0 bg-stone-900/60 flex items-center justify-center">
                  <span className="px-1 py-0.5 rounded bg-stone-900/80 text-white text-[10px] leading-tight text-center">
                    非习题页
                  </span>
                </div>
              )}
              <span
                title={`原始第 ${n} 页`}
                className={`absolute bottom-0 inset-x-0 text-center text-[10px] py-0.5 ${
                  n === nums[activeIdx] ? "bg-blue-600/80 text-white" : "bg-stone-800/60 text-white"
                }`}
              >
                {i + 1}
              </span>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
