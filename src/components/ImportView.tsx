import { useCallback, useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api } from "../lib/api";
import { describeJob, estimateImport, formatDuration, getImportJob, resetImportJob, setImportJobPaused, subscribeImportJob, type ImportJob } from "../lib/importJob";
import { IconBackground, IconPause, IconPlay, IconStop } from "./icons";
import { imageExtFromMime, imageFilesFromClipboard, isTextEditable } from "../lib/clipboardImages";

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

/** 剪贴板图片格式后端不收时（如 macOS 的 image/tiff）用 canvas 统一转 PNG。 */
function fileToPngBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(file);
    const img = new window.Image();
    img.onload = () => {
      try {
        const canvas = document.createElement("canvas");
        canvas.width = img.naturalWidth;
        canvas.height = img.naturalHeight;
        const ctx = canvas.getContext("2d");
        if (!ctx) throw new Error("canvas 不可用");
        ctx.drawImage(img, 0, 0);
        const dataUrl = canvas.toDataURL("image/png");
        resolve(dataUrl.slice(dataUrl.indexOf(",") + 1));
      } catch (err) {
        reject(err);
      } finally {
        URL.revokeObjectURL(url);
      }
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      reject(new Error("无法解码剪贴板图片"));
    };
    img.src = url;
  });
}

/** 导入页暂存的一张待导入图片（b64=null 表示缩略图还在准备）。 */
type StagedImage = {
  id: string;
  name: string;
  b64: string | null;
  ext: string | null;
  mime: string;
};

/** 规范化扩展名 → 预览用 MIME。 */
const MIME_BY_EXT: Record<string, string> = {
  png: "image/png",
  jpeg: "image/jpeg",
  webp: "image/webp",
  gif: "image/gif",
};

const MAX_STAGED_IMAGES = 64;
/** 拖入时可读取的图片扩展名（与后端 read_image_file 的接受范围一致）。 */
const DROPPED_IMAGE_EXT = /\.(png|jpe?g|webp|gif)$/i;

/** 导入题目模块：选 PDF/图片 → AI 管线。导入在后台线程运行，切到其他模块不中断，底部迷你进度条可随时调回。 */
export default function ImportView({
  onVaultChanged,
  active = true,
}: {
  onVaultChanged: () => void;
  /** 本页当前是否可见（导入 tab 激活）。App 里未激活的视图只是 hidden 但仍挂载。 */
  active?: boolean;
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
  /** 粘贴 / 拖入的图片：先显示缩略图并允许继续添加，准备好后点「开始导入」才提交 */
  const [staged, setStaged] = useState<StagedImage[]>([]);
  const [dragActive, setDragActive] = useState(false);
  const stagedSeq = useRef(0);
  const stagedPending = staged.some((s) => !s.b64);
  /** 最近一次 Tauri 原生拖放落下的时间：防止同一次拖放在 DOM drop 里被再处理一遍 */
  const lastNativeDropAt = useRef(0);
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
    if (!sourceReady) {
      setStartError(sourceHint());
      return;
    }
    // 有暂存图片：等缩略图全部就绪后，一次提交所有图片
    if (staged.length > 0) {
      if (stagedPending) return;
      if (staged.length > MAX_STAGED_IMAGES) {
        setStartError(`一次最多导入 ${MAX_STAGED_IMAGES} 张图片`);
        return;
      }
      resetImportJob();
      setStartError(null);
      try {
        await api.importPaste(
          staged.map((s) => ({ b64: s.b64!, ext: s.ext! })),
          screenExercises,
          buildChapters(),
          resolvedSource,
          resolvedDetail || undefined,
          skipExamples,
        );
        setStaged([]); // 已交给后台导入任务，清空缩略图
      } catch (e) {
        setStartError(`粘贴导入启动失败：${e}`);
      }
      return;
    }
    if (!path) return;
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

  /** 追加到暂存队列（最多 MAX_STAGED_IMAGES 张）；返回实际被接受的那部分。 */
  const appendStaged = (items: Omit<StagedImage, "id">[]): StagedImage[] => {
    const room = Math.max(0, MAX_STAGED_IMAGES - staged.length);
    const accepted = items.slice(0, room).map((it) => ({ ...it, id: `staged-${stagedSeq.current++}` }));
    if (accepted.length === 0) {
      setStartError(`一次最多导入 ${MAX_STAGED_IMAGES} 张图片（可先移除一部分再加）`);
      return accepted;
    }
    if (accepted.length < items.length) {
      setStartError(`一次最多导入 ${MAX_STAGED_IMAGES} 张图片，已忽略多出的 ${items.length - accepted.length} 张`);
    } else {
      setStartError(null);
    }
    setStaged((prev) => [...prev, ...accepted]);
    return accepted;
  };

  /** 准备一张图片的缩略图数据：可直传的格式读 base64，其它（如 macOS 的 image/tiff）用 canvas 转 PNG。 */
  const prepareStaged = async (file: File, id: string) => {
    try {
      const ext = imageExtFromMime(file.type);
      let b64: string;
      let normalized: string;
      if (ext) {
        b64 = await fileToBase64(file);
        normalized = ext;
      } else {
        b64 = await fileToPngBase64(file);
        normalized = "png";
      }
      setStaged((prev) => prev.map((s) => (s.id === id ? { ...s, b64, ext: normalized, mime: MIME_BY_EXT[normalized] } : s)));
    } catch (err) {
      setStaged((prev) => prev.filter((s) => s.id !== id));
      setStartError(`有一张图片无法读取，已忽略：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  /** 粘贴 / HTML5 拖放拿到的图片文件：先插入占位缩略图，再异步准备 base64。 */
  const addImageFiles = (files: File[]) => {
    const accepted = appendStaged(
      files.map((f) => ({ name: f.name || "剪贴板图片", b64: null, ext: null, mime: "image/png" })),
    );
    accepted.forEach((s, i) => void prepareStaged(files[i], s.id));
  };

  /** 拖入的图片文件路径 → 后端读成 base64 → 直接加入暂存队列（不再绕回 File）。 */
  const addDroppedPaths = async (paths: string[]) => {
    const imagePaths = paths.filter((p) => DROPPED_IMAGE_EXT.test(p));
    const skipped = paths.length - imagePaths.length;
    const results = await Promise.all(
      imagePaths.map(async (p) => {
        try {
          return { ok: true as const, ...(await api.readImageFile(p)) };
        } catch (err) {
          return { ok: false as const, error: String(err) };
        }
      }),
    );
    const good: { b64: string; ext: string; name: string }[] = [];
    const errors: string[] = [];
    for (const r of results) {
      if (r.ok) good.push({ b64: r.b64, ext: r.ext, name: r.name });
      else errors.push(r.error);
    }
    if (good.length > 0) {
      appendStaged(good.map((g) => ({ name: g.name, b64: g.b64, ext: g.ext, mime: MIME_BY_EXT[g.ext] ?? "image/png" })));
    }
    const notes: string[] = [];
    if (errors.length > 0) notes.push(`有 ${errors.length} 张图片读取失败：${errors[0]}`);
    if (skipped > 0) notes.push(`已忽略 ${skipped} 个不是图片的文件`);
    if (notes.length > 0) {
      const note = notes.join("；");
      setStartError((prev) => (prev ? `${prev}；${note}` : note));
    }
  };

  /** 粘贴截图：剪贴板里有图片时拦下（纯文本粘贴不受影响），只暂存成缩略图，点「开始导入」才真正导入。 */
  const onPasteImages = (e: React.ClipboardEvent) => {
    const files = imageFilesFromClipboard(e.clipboardData);
    if (files.length === 0) return;
    e.preventDefault();
    addImageFiles(files);
  };

  /** Tauri 事件回调里总是调用最新一次渲染的 addDroppedPaths（避免闭包拿到旧的 staged 长度）。 */
  const addDroppedPathsRef = useRef(addDroppedPaths);
  addDroppedPathsRef.current = addDroppedPaths;

  // 文件从 Finder 拖入：macOS 上由 Tauri 的原生拖放事件接管（不走 DOM drop），导入页激活时注册
  useEffect(() => {
    if (!active) return;
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void (async () => {
      try {
        const { getCurrentWebview } = await import("@tauri-apps/api/webview");
        const stop = await getCurrentWebview().onDragDropEvent((event) => {
          const p = event.payload;
          if (p.type === "enter" || p.type === "over") {
            setDragActive(true);
          } else if (p.type === "leave") {
            setDragActive(false);
          } else if (p.type === "drop") {
            setDragActive(false);
            lastNativeDropAt.current = Date.now();
            if (p.paths.length > 0) void addDroppedPathsRef.current(p.paths);
          }
        });
        if (disposed) stop();
        else unlisten = stop;
      } catch {
        /* 非 Tauri 环境（浏览器预览）没有原生拖放事件 */
      }
    })();
    return () => {
      disposed = true;
      unlisten?.();
      setDragActive(false);
    };
  }, [active]);

  /** 浏览器 / HTML5 拖放的兜底（Tauri 原生拖放接管时不会走到这里）。 */
  const onDomDragOver = (e: React.DragEvent) => {
    if (!Array.from(e.dataTransfer.types).includes("Files")) return;
    e.preventDefault();
    setDragActive(true);
  };
  const onDomDragLeave = (e: React.DragEvent) => {
    const next = e.relatedTarget;
    if (next instanceof Node && e.currentTarget.contains(next)) return;
    setDragActive(false);
  };
  const onDomDrop = (e: React.DragEvent) => {
    if (e.dataTransfer.files.length === 0) return;
    e.preventDefault();
    setDragActive(false);
    if (Date.now() - lastNativeDropAt.current < 1000) return; // 原生事件刚处理过同一次拖放
    const files = Array.from(e.dataTransfer.files).filter((f) => f.type.startsWith("image/"));
    if (files.length > 0) addImageFiles(files);
  };

  /**
   * WKWebView（Safari 同源）只在**可编辑元素聚焦**时才派发 paste 事件：
   * 之前 onPaste 挂在普通 div 上，用户没点进输入框时按 ⌘V 根本没反应。
   * 这里放一个不可见的 textarea 当“粘贴承接器”，导入页激活时持有焦点；
   * 用户点进输入框/下拉框时焦点照常归它们，点空白处后由 onMouseUp 把焦点还回来。
   */
  const sinkRef = useRef<HTMLTextAreaElement>(null);
  const coarsePointer =
    typeof window !== "undefined" && window.matchMedia?.("(pointer: coarse)").matches === true;
  useEffect(() => {
    if (!active || coarsePointer) return; // iPad 触屏：聚焦可编辑元素会弹软键盘，维持原行为
    const sink = sinkRef.current;
    if (!sink) return;
    if (!isTextEditable(document.activeElement)) sink.focus({ preventScroll: true });
    return () => {
      if (document.activeElement === sink) sink.blur();
    };
  }, [active, coarsePointer]);

  /** Safari 点空白处/按钮会把焦点掉到 body，导致后续 ⌘V 没反应：mouseup 后把焦点还给承接器。 */
  const refocusSink = (e: React.MouseEvent) => {
    if (!active || coarsePointer) return;
    if (e.button !== 0) return; // 右键菜单/中键不抢焦点
    const el = e.target instanceof Element ? e.target : null;
    if (!el) return;
    const editable = el.closest("input, textarea, [contenteditable='true']");
    if (editable && isTextEditable(editable as HTMLElement)) return; // 焦点留在用户正在编辑的框里
    if (el.closest("select, a[href]")) return; // 下拉/链接别抢
    const sel = window.getSelection();
    if (sel && !sel.isCollapsed) return; // 正在选文字
    sinkRef.current?.focus({ preventScroll: true });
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
    <div
      className="flex-1 min-w-0 h-full bg-stone-50 p-[3px] flex flex-col"
      onPaste={onPasteImages}
      onMouseUp={refocusSink}
      onDragOver={onDomDragOver}
      onDragLeave={onDomDragLeave}
      onDrop={onDomDrop}
    >
      {/* 粘贴承接器：不可见、不可点、不参与 tab 序，只负责让 WKWebView 派发 ⌘V 的 paste 事件 */}
      <textarea
        ref={sinkRef}
        aria-hidden="true"
        tabIndex={-1}
        onInput={(e) => {
          e.currentTarget.value = "";
        }}
        onKeyDown={(e) => {
          // 焦点在这个隐藏框里时，页面滚动键（空格/方向键/PageUp/Down/Home/End）被它吃掉；
          // 这里自己把导入页卡片滚动起来，页面其余键盘行为不受影响。
          if (e.metaKey || e.ctrlKey || e.altKey) return;
          const card = e.currentTarget.nextElementSibling;
          if (!(card instanceof HTMLElement)) return;
          const page = Math.max(80, card.clientHeight * 0.85);
          let delta = 0;
          switch (e.key) {
            case "ArrowDown":
              delta = 40;
              break;
            case "ArrowUp":
              delta = -40;
              break;
            case "PageDown":
              delta = page;
              break;
            case "PageUp":
              delta = -page;
              break;
            case " ":
              delta = e.shiftKey ? -page : page;
              break;
            case "Home":
              e.preventDefault();
              card.scrollTop = 0;
              return;
            case "End":
              e.preventDefault();
              card.scrollTop = card.scrollHeight;
              return;
            default:
              return;
          }
          e.preventDefault();
          card.scrollBy({ top: delta });
        }}
        className="fixed top-0 left-0 h-px w-px opacity-0 pointer-events-none"
      />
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
            disabled={job.running || !sourceReady || stagedPending || (staged.length === 0 && !path)}
            title={
              !sourceReady
                ? sourceHint()
                : stagedPending
                  ? "图片缩略图还在准备中，请稍候…"
                  : staged.length > 0
                    ? `导入暂存的 ${staged.length} 张图片`
                    : undefined
            }
            className="px-4 py-2 rounded bg-blue-600 text-white text-sm hover:bg-blue-500 disabled:opacity-50"
          >
            {job.running ? "导入中…" : "开始导入"}
          </button>
        </div>
        <div
          className={`rounded-lg border-2 border-dashed px-3 py-2.5 text-xs select-none transition-colors ${
            dragActive ? "border-blue-400 bg-blue-50 text-blue-600" : "border-stone-200 text-stone-400"
          }`}
        >
          {staged.length === 0 ? (
            <div className="text-center">
              {dragActive
                ? "松开鼠标，把图片加入待导入列表"
                : "也可以直接粘贴截图或把图片拖到这里：⌘V / Ctrl+V 可多次添加，缩略图都准备好后点「开始导入」（来源选项同上）"}
            </div>
          ) : (
            <div className="space-y-2">
              <div className="flex items-center gap-2 flex-wrap">
                <span className="text-stone-500">
                  已暂存 <b className="text-stone-700">{staged.length}</b> 张图片
                  {stagedPending ? "，缩略图准备中…" : "，可继续粘贴或拖入，确认后点「开始导入」"}
                </span>
                <button
                  onClick={() => setStaged([])}
                  className="ml-auto px-1.5 py-0.5 rounded border border-stone-300 text-stone-500 hover:bg-stone-100 text-[11px]"
                >
                  清空
                </button>
              </div>
              <div className="grid grid-cols-[repeat(auto-fill,minmax(84px,1fr))] gap-2 max-h-60 overflow-y-auto">
                {staged.map((s, i) => (
                  <div
                    key={s.id}
                    title={s.name}
                    className="relative rounded-md border border-stone-200 bg-stone-50 overflow-hidden"
                  >
                    <div className="h-20 flex items-center justify-center">
                      {s.b64 ? (
                        <img
                          src={`data:${s.mime};base64,${s.b64}`}
                          alt={s.name}
                          className="max-h-full max-w-full object-contain"
                        />
                      ) : (
                        <span className="inline-block w-5 h-5 border-2 border-blue-400 border-t-transparent rounded-full animate-spin" />
                      )}
                    </div>
                    <span className="absolute left-1 top-1 rounded bg-stone-800/70 text-white text-[10px] px-1">
                      {i + 1}
                    </span>
                    <button
                      onClick={() => setStaged((prev) => prev.filter((x) => x.id !== s.id))}
                      title="移除这张图片"
                      className="absolute right-1 top-1 w-5 h-5 leading-5 rounded-full bg-stone-800/70 text-white text-xs hover:bg-red-500"
                    >
                      ×
                    </button>
                    <div className="truncate px-1 pb-0.5 text-[10px] text-stone-400 text-center">{s.name}</div>
                  </div>
                ))}
              </div>
            </div>
          )}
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
