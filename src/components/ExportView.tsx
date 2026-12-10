import { useEffect, useRef, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { api, onExportDone, onTexCompileDone, type ExamSpec, type TemplateInfo } from "../lib/api";
import { copyTextToSystem, readTextFromSystem } from "../lib/clipboard";
import { examTotal } from "../lib/parseDoc";
import TexEditor from "./TexEditor";
import {
  IconCopy,
  IconCut,
  IconDownload,
  IconFolder,
  IconHammer,
  IconPaste,
  IconReplace,
  IconSave,
  IconSaveAs,
  IconSearch,
  IconSelectAll,
} from "./icons";

/**
 * v0.30.6 导出标签页：与「组卷工作台 / 试卷管理」并列。
 * 一份卷要不要带答案、导出到哪里、用什么 LaTeX 模版，全部在这里设置；
 * 导出完成后源码编辑器与 PDF 预览左右并排，右上角各有下载按钮（另选位置拷贝），
 * PDF 预览另有「打开所在文件夹」按钮（v0.37.2 起替代原底部文件列表）。
 */
export default function ExportView({
  target,
  refreshToken,
}: {
  /** 从试卷管理「导出…」进来时携带的目标卷（token 变化时重新选中并预填目录） */
  target?: { examId: string; token: number } | null;
  refreshToken?: number;
}) {
  const [exams, setExams] = useState<ExamSpec[]>([]);
  const [examId, setExamId] = useState<string | null>(null);
  /** 是否导出答案（## 答案 小节） */
  const [withAnswers, setWithAnswers] = useState(true);
  /** 导出根目录（其下自动建与卷名相同的子目录，PDF 进 output/）；空 = 题库 vault 的 exams/ */
  const [dir, setDir] = useState<string>(() => localStorage.getItem("qv.exportDir") ?? "");
  /** LaTeX 模版（"" = 内置默认模版；上传/管理在 设置 → 模版） */
  const [template, setTemplate] = useState<string>(() => localStorage.getItem("qv.exportTemplate") ?? "");
  const [templates, setTemplates] = useState<TemplateInfo[]>([]);
  const [exporting, setExporting] = useState(false);
  /** 最近一次导出的结果 */
  const [texPath, setTexPath] = useState<string | null>(null);
  const [pdfMsg, setPdfMsg] = useState<{ ok: boolean; message: string; pdf_path: string | null; warnings?: string[] } | null>(null);
  /** v0.31.2 选中的 LaTeX 模版的样张首页缩略图（data URL；无样张/内置模版为 null） */
  const [tplPreview, setTplPreview] = useState<string | null>(null);
  /** v0.31.3 生成的 LaTeX 源码：savedSource = 磁盘上已保存的内容，texDraft = 编辑中的内容 */
  const [savedSource, setSavedSource] = useState<string | null>(null);
  const [texDraft, setTexDraft] = useState<string | null>(null);
  /** v0.37.1 每次导出自增：texPath 相同时（同卷重复导出）靠它让源码重载 effect 重跑 */
  const [texLoadKey, setTexLoadKey] = useState(0);
  const [savingTex, setSavingTex] = useState(false);
  /** v0.38.3 「编译」按钮：写回 .tex + tectonic 重编译进行中 */
  const [compiling, setCompiling] = useState(false);
  /** 工具栏操作的小提示（已保存/已拷贝…），几秒后自动消失 */
  const [texHint, setTexHint] = useState<string | null>(null);
  const texTaRef = useRef<HTMLTextAreaElement | null>(null);
  const hintTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  /** v0.38.3 左右两列的头行（等高对齐用）与 PDF 页图区（测自然高度用） */
  const texHeadRef = useRef<HTMLDivElement | null>(null);
  const pdfHeadRef = useRef<HTMLDivElement | null>(null);
  const pdfAreaRef = useRef<HTMLDivElement | null>(null);
  /** v0.38.3 内容区（头行以下）的等高高度（px；左右并排且 PDF 有页图时生效） */
  const [areaH, setAreaH] = useState<number | null>(null);
  /** v0.38.3 两侧头行的补齐高度（较短的头行用 padding 补到与较高者一致，保证正文区顶部对齐） */
  const [headPad, setHeadPad] = useState<{ tex: number; pdf: number }>({ tex: 0, pdf: 0 });
  /** v0.38.0 页图加载完成后 +1，触发重新测量（图片加载会改变 PDF 列自然高度） */
  const [pdfLoadTick, setPdfLoadTick] = useState(0);
  const flashHint = (t: string) => {
    setTexHint(t);
    if (hintTimer.current) clearTimeout(hintTimer.current);
    hintTimer.current = setTimeout(() => setTexHint(null), 2500);
  };
  /** v0.31.2 生成 PDF 的逐页 PNG（data URL，按页序） */
  const [pdfPages, setPdfPages] = useState<string[]>([]);
  const [previewLoading, setPreviewLoading] = useState(false);
  /** v0.37.0 PDF 预览缩放（1 = 页宽 560px，按钮 −/+ 或双击图片复位） */
  const [pdfZoom, setPdfZoom] = useState(1);
  const ZOOM_MIN = 0.25;
  const ZOOM_MAX = 4;

  const exam = exams.find((e) => e.id === examId) ?? null;

  const refresh = () => {
    api.listExams().then(setExams).catch(() => {});
  };
  useEffect(refresh, [refreshToken]);

  useEffect(() => {
    api.templateList().then((list) => {
      setTemplates(list);
      // v0.36.7：qv.exportTemplate 的记忆是跨 vault 的——切到没有该模版的 vault 时，
      // 旧名字会造成静默回退内置模版；这里发现不在列表里就直接清掉，让下拉回到「内置默认模版」
      setTemplate((t) => {
        if (t && !list.some((x) => x.name === t)) {
          localStorage.removeItem("qv.exportTemplate");
          return "";
        }
        return t;
      });
    }).catch(() => {});
  }, []);

  // 从试卷管理「导出…」进来：选中该卷，并用它本卷的自定义目录预填
  const navToken = target?.token;
  useEffect(() => {
    if (!target) return;
    setExamId(target.examId);
    setPdfMsg(null);
    setSavedSource(null);
    setTexDraft(null);
    setPdfPages([]);
    void api.listExams().then((list) => {
      setExams(list);
      const ex = list.find((e) => e.id === target.examId);
      if (ex?.out_dir) setDir(ex.out_dir);
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [navToken]);

  // PDF 编译完成事件：回显结果
  useEffect(() => {
    let off: (() => void) | undefined;
    void onExportDone((d) => {
      if (examId && d.exam_id !== examId) return;
      setPdfMsg({ ok: d.ok, message: d.message, pdf_path: d.pdf_path, warnings: d.warnings });
    }).then((f) => (off = f));
    return () => off?.();
  }, [examId]);

  // v0.38.3 「编译」按钮的编译结果：结束 compiling 并刷新 pdfMsg（页图 effect 随之重载）
  useEffect(() => {
    let off: (() => void) | undefined;
    void onTexCompileDone((d) => {
      if (texPath && d.tex_path !== texPath) return;
      setCompiling(false);
      setPdfMsg({ ok: d.ok, message: d.message, pdf_path: d.pdf_path });
    }).then((f) => (off = f));
    return () => off?.();
  }, [texPath]);

  // v0.31.2 模板样张缩略图：选中模版后加载（模版列表刷新后重试——样张可能刚编译完）
  useEffect(() => {
    if (!template) {
      setTplPreview(null);
      return;
    }
    const info = templates.find((t) => t.name === template);
    if (!info?.has_preview) {
      setTplPreview(null);
      return;
    }
    let dead = false;
    api
      .templatePreview(template)
      .then((b64) => {
        if (!dead) setTplPreview(b64 ? `data:image/png;base64,${b64}` : null);
      })
      .catch(() => {});
    return () => {
      dead = true;
    };
  }, [template, templates]);

  // v0.31.3 导出后内嵌加载 LaTeX 源码（可编辑；磁盘内容 → savedSource，编辑缓冲 → texDraft）
  // v0.37.1：依赖加 texLoadKey——同卷重复导出时 texPath 字符串不变，单靠 texPath
  // effect 不会重跑，源码窗会消失只剩 PDF
  useEffect(() => {
    if (!texPath) {
      setSavedSource(null);
      setTexDraft(null);
      return;
    }
    let dead = false;
    api
      .exportTexSource(texPath)
      .then((s) => {
        if (dead) return;
        setSavedSource(s);
        setTexDraft(s);
      })
      .catch(() => {
        if (dead) return;
        setSavedSource(null);
        setTexDraft(null);
      });
    return () => {
      dead = true;
    };
  }, [texPath, texLoadKey]);

  // v0.31.2 PDF 编译成功后内嵌加载逐页预览图
  useEffect(() => {
    if (!pdfMsg?.ok || !pdfMsg.pdf_path) {
      setPdfPages([]);
      return;
    }
    let dead = false;
    setPreviewLoading(true);
    api
      .exportPdfPages(pdfMsg.pdf_path)
      .then((pages) => !dead && setPdfPages(pages.map((b) => `data:image/png;base64,${b}`)))
      .catch(() => !dead && setPdfPages([]))
      .finally(() => !dead && setPreviewLoading(false));
    return () => {
      dead = true;
    };
  }, [pdfMsg]);

  const pickDir = async () => {
    const d = await open({ directory: true, defaultPath: dir || undefined });
    if (typeof d === "string" && d) {
      setDir(d);
      localStorage.setItem("qv.exportDir", d);
    }
  };

  const doExport = async () => {
    if (!exam) return alert("请先选择试卷");
    setExporting(true);
    setPdfMsg(null);
    setSavedSource(null);
    setTexDraft(null);
    setPdfPages([]);
    try {
      const p = await api.exportExam(exam.id, withAnswers, dir || undefined, template || undefined);
      setTexPath(p);
      setTexLoadKey((k) => k + 1);
    } catch (e) {
      alert(`导出失败：${e}`);
    } finally {
      setExporting(false);
    }
  };

  // ---------- v0.31.3 源码编辑：保存 / 另存为 / 拷贝 / 剪切 / 粘贴 / 全选 / 查找替换 ----------
  const texDirty = texDraft != null && savedSource != null && texDraft !== savedSource;

  const saveTex = async (saveAs: boolean) => {
    if (texDraft == null) return;
    setSavingTex(true);
    try {
      let target = texPath;
      if (saveAs) {
        const p = await save({
          defaultPath: texPath ?? undefined,
          filters: [{ name: "LaTeX", extensions: ["tex"] }],
        });
        if (typeof p !== "string" || !p) return;
        target = p;
      }
      if (!target) return;
      await api.exportTexSave(target, texDraft);
      setSavedSource(texDraft);
      if (target !== texPath) {
        // 另存到别处：切到那个文件并强制重载（texPath effect 会从磁盘重读刚写入的内容；
        // 路径相同时靠 texLoadKey 触发重跑）
        setTexPath(target);
        setTexLoadKey((k) => k + 1);
      }
      flashHint("已保存");
    } catch (e) {
      alert(`保存失败：${e}`);
    } finally {
      setSavingTex(false);
    }
  };

  /** v0.38.3 「编译」：写回当前编辑缓冲并重新编译 PDF（结果经 tex-compile-done 事件回来） */
  const doCompile = async () => {
    if (texDraft == null || !texPath || compiling) return;
    setCompiling(true);
    try {
      await api.compileTex(texPath, texDraft);
      // 后端已把缓冲写盘：脏标记清除
      setSavedSource(texDraft);
      flashHint("已写回源码，编译中…");
    } catch (e) {
      setCompiling(false);
      alert(`编译失败：${e}`);
    }
  };

  const taSelection = () => {
    const t = texTaRef.current;
    return t ? ([t.selectionStart, t.selectionEnd] as const) : null;
  };

  /** 改缓冲并把光标放到 pos（替换选区后定位插入点） */
  const applyDraftAt = (next: string, pos: number) => {
    setTexDraft(next);
    requestAnimationFrame(() => {
      const t = texTaRef.current;
      if (!t) return;
      t.focus();
      t.setSelectionRange(pos, pos);
    });
  };

  const doCopy = async () => {
    if (texDraft == null) return;
    const sel = taSelection();
    const text = sel && sel[0] !== sel[1] ? texDraft.slice(sel[0], sel[1]) : texDraft;
    if (await copyTextToSystem(text)) flashHint(sel && sel[0] !== sel[1] ? "已拷贝选区" : "已拷贝全文");
  };

  const doCut = async () => {
    if (texDraft == null) return;
    const sel = taSelection();
    if (!sel || sel[0] === sel[1]) return;
    if (await copyTextToSystem(texDraft.slice(sel[0], sel[1]))) {
      applyDraftAt(texDraft.slice(0, sel[0]) + texDraft.slice(sel[1]), sel[0]);
      flashHint("已剪切");
    }
  };

  const doPaste = async () => {
    if (texDraft == null) return;
    const text = await readTextFromSystem();
    if (!text) return;
    const sel = taSelection();
    const [a, b] = sel ? [sel[0], sel[1]] : [0, 0];
    applyDraftAt(texDraft.slice(0, a) + text + texDraft.slice(b), a + text.length);
  };

  const doSelectAll = () => {
    const t = texTaRef.current;
    if (!t || texDraft == null) return;
    t.focus();
    t.setSelectionRange(0, texDraft.length);
  };

  /** 在编辑器上触发一次组合键（工具栏按钮 → 打开查找/替换栏） */
  const fireEditorKey = (key: "f" | "h", e?: React.KeyboardEvent) => {
    const t = texTaRef.current;
    if (!t) return;
    t.focus();
    t.dispatchEvent(
      new KeyboardEvent("keydown", {
        key,
        metaKey: e?.metaKey ?? true,
        ctrlKey: e?.ctrlKey ?? false,
        bubbles: true,
      }),
    );
  };

  /** 导出页键盘：⌘/Ctrl+S 保存、⌘⇧S 另存为；⌘F/⌘H 焦点不在编辑器里时也生效 */
  const onPanelKeyDown = (e: React.KeyboardEvent) => {
    if (!(e.metaKey || e.ctrlKey) || texDraft == null) return;
    const k = e.key.toLowerCase();
    if (k === "s") {
      e.preventDefault();
      void saveTex(e.shiftKey);
    } else if ((k === "f" || k === "h") && document.activeElement !== texTaRef.current) {
      e.preventDefault();
      fireEditorKey(k, e);
    }
  };

  // v0.38.3 左右两列「头行 + 内容区」等高对齐：
  // - 内容区高 = min(PDF 页图自然高, 72vh − 两侧头行的较高者)——列总高仍封顶 72vh；
  // - 两侧头行实际高度可能不同（标签/按钮数量不同会换行），量出较高者，
  //   较短的一侧用 padding 补齐，保证两侧正文区顶部对齐、底部也平齐。
  useEffect(() => {
    if (pdfPages.length === 0) {
      setAreaH(null);
      setHeadPad({ tex: 0, pdf: 0 });
      return;
    }
    let raf = 0;
    const measure = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        const area = pdfAreaRef.current;
        const ht = texHeadRef.current?.getBoundingClientRect().height ?? 0;
        const hp = pdfHeadRef.current?.getBoundingClientRect().height ?? 0;
        if (!area || !window.matchMedia("(min-width: 1024px)").matches) {
          setAreaH(null); // 小屏上下堆叠：恢复按 rows 的默认高度
          setHeadPad({ tex: 0, pdf: 0 });
          return;
        }
        const maxHead = Math.max(ht, hp, 1);
        const h = Math.min(area.scrollHeight, window.innerHeight * 0.72 - maxHead);
        if (h > 160) {
          setAreaH(Math.round(h));
          // 保留小数不取整：两侧各自补到 maxHead 后总高严格相等（取整会让两侧累积 1px 差）
          setHeadPad({ tex: maxHead - ht, pdf: maxHead - hp });
        } else {
          setAreaH(null);
          setHeadPad({ tex: 0, pdf: 0 });
        }
      });
    };
    measure();
    window.addEventListener("resize", measure);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("resize", measure);
    };
  }, [pdfPages, pdfZoom, pdfLoadTick]);

  // ---------- v0.37.2 下载：把已生成的产物拷贝到用户另选的位置 ----------

  /** 通用下载：弹保存对话框 → 后端拷贝（扩展名白名单 pdf/tex） */
  const downloadFile = async (src: string | null | undefined, label: string) => {
    if (!src) return;
    try {
      const p = await save({ defaultPath: src, filters: [{ name: label, extensions: [src.split(".").pop() ?? "*"] }] });
      if (typeof p !== "string" || !p) return;
      await api.copyFile(src, p);
      flashHint(`已下载到：${p}`);
    } catch (e) {
      alert(`下载失败：${e}`);
    }
  };

  // ---------- v0.37.0 源码块 / PDF 预览块（两者就绪时左右并排） ----------

  /** v0.31.3 内嵌可编辑源码：语法高亮 + 查找替换（⌘F/⌘H）+ 图标工具栏（悬停看中文提示） */
  /** 编译中锤子旋转表示忙碌 */
  const CompileIcon = ({ className }: { className?: string }) => (
    <IconHammer className={`${className ?? ""} ${compiling ? "animate-spin" : ""}`} />
  );

  const texBlock =
    texDraft != null ? (
      <div>
        <div ref={texHeadRef} className="flex flex-wrap items-center gap-1 mb-1">
          <span className="text-xs font-medium text-stone-600">LaTeX 源码（可编辑微调；重新导出会覆盖本文件）</span>
          {texDirty && (
            <span className="text-[11px] text-amber-600" title="缓冲与磁盘内容不一致">
              ● 未保存
            </span>
          )}
          {texHint && <span className="text-[11px] text-emerald-600 break-all">{texHint}</span>}
          <span className="flex-1" />
          {(
            [
              [IconSave, "保存（⌘/Ctrl+S 写回磁盘）", !texDirty || savingTex, () => void saveTex(false)],
              [IconSaveAs, "另存为（⌘/Ctrl+Shift+S 存到新文件）", savingTex, () => void saveTex(true)],
              [IconCopy, "拷贝（有选区拷选区，否则拷全文；⌘/Ctrl+C 原生也可用）", false, () => void doCopy()],
              [IconCut, "剪切（选区 → 剪贴板；⌘/Ctrl+X 原生也可用）", false, () => void doCut()],
              [IconPaste, "粘贴（剪贴板 → 光标处；⌘/Ctrl+V 原生也可用）", false, () => void doPaste()],
              [IconSelectAll, "全选（⌘/Ctrl+A 原生也可用）", false, doSelectAll],
              [IconSearch, "查找（⌘/Ctrl+F）", false, () => fireEditorKey("f")],
              [IconReplace, "替换（⌘/Ctrl+H）", false, () => fireEditorKey("h")],
              [CompileIcon, "编译（写回源码并用 tectonic 重新生成 PDF；编译中按钮旋转）", compiling, () => void doCompile()],
            ] as const
          ).map(([Icon, title, disabled, act]) => (
            <button
              key={title}
              onClick={act}
              disabled={disabled}
              title={title}
              className="p-1 rounded border border-stone-200 bg-white hover:bg-stone-50 disabled:opacity-40"
            >
              <Icon className="w-3.5 h-3.5 text-stone-600" />
            </button>
          ))}
          {/* v0.37.2 右上角：下载 .tex 到另选位置 */}
          <button
            onClick={() => void downloadFile(texPath, "LaTeX")}
            title="下载 .tex（拷贝到另选位置）"
            className="p-1 rounded border border-stone-200 bg-white hover:bg-stone-50"
          >
            <IconDownload className="w-3.5 h-3.5 text-stone-600" />
          </button>
        </div>
        {/* v0.38.3 头行补齐：两侧头行等高，正文区顶部对齐 */}
        {headPad.tex > 0 && <div style={{ height: headPad.tex }} />}
        <div className="rounded border border-stone-200 overflow-hidden">
          <TexEditor
            value={texDraft}
            onValueChange={setTexDraft}
            textareaRef={texTaRef}
            findReplace
            lineNumbers
            rows={16}
            lang="latex"
            height={areaH}
          />
        </div>
      </div>
    ) : null;

  /** v0.37.0 PDF 预览块：页图宽度随缩放系数变化，−/+/百分比/复位 控制；容器自身可滚动 */
  const pdfBlock =
    pdfMsg?.ok && pdfMsg.pdf_path ? (
      <div className="min-w-0">
        {/* v0.38.3 头行与 LaTeX 源码头行等高对齐；PDF 按钮居右 */}
        <div ref={pdfHeadRef} className="flex flex-wrap items-center gap-1 mb-1">
          <span className="text-xs font-medium text-stone-600">
            PDF 预览{pdfPages.length > 0 ? `（共 ${pdfPages.length} 页）` : ""}
          </span>
          <span className="flex-1" />
          {pdfPages.length > 0 && (
            <>
              <button
                onClick={() => setPdfZoom((z) => Math.max(ZOOM_MIN, z / 1.25))}
                className="px-1.5 py-0.5 rounded border border-stone-200 bg-white hover:bg-stone-50 text-[11px] leading-none"
                title="缩小"
              >
                −
              </button>
              <button
                onClick={() => setPdfZoom((z) => Math.min(ZOOM_MAX, z * 1.25))}
                className="px-1.5 py-0.5 rounded border border-stone-200 bg-white hover:bg-stone-50 text-[11px] leading-none"
                title="放大"
              >
                ＋
              </button>
              <button
                onClick={() => setPdfZoom(1)}
                className="px-1.5 py-0.5 rounded border border-stone-200 bg-white hover:bg-stone-50 text-[11px] font-mono"
                title="双击页图也可复位到 100%"
              >
                {Math.round(pdfZoom * 100)}%
              </button>
            </>
          )}
          {/* v0.37.2 右上角：下载 PDF 到另选位置 / 打开所在文件夹（不依赖页图渲染成功） */}
          <button
            onClick={() => void downloadFile(pdfMsg.pdf_path, "PDF")}
            title="下载 PDF（拷贝到另选位置）"
            className="p-1 rounded border border-stone-200 bg-white hover:bg-stone-50"
          >
            <IconDownload className="w-3.5 h-3.5 text-stone-600" />
          </button>
          <button
            onClick={() => void api.revealPath(pdfMsg.pdf_path ?? "").catch((e) => alert(String(e)))}
            title="在文件管理器中打开 PDF 所在文件夹"
            className="p-1 rounded border border-stone-200 bg-white hover:bg-stone-50"
          >
            <IconFolder className="w-3.5 h-3.5 text-stone-600" />
          </button>
        </div>
        {/* v0.38.3 头行补齐：与 LaTeX 头行等高，正文区顶部对齐 */}
        {headPad.pdf > 0 && <div style={{ height: headPad.pdf }} />}
        {/* v0.38.3 预览区与源码编辑区等高（areaH 由测量 effect 写入；小屏/无页图时按内容自然高度） */}
        <div
          ref={pdfAreaRef}
          className="rounded-lg border border-stone-200 bg-stone-50 p-2 overflow-auto"
          // +2 = 源码编辑框 textarea 的 height=areaH 是内容盒（被外层 rounded border
          // 包裹，外框边框盒 = areaH + 1px×2），PDF 区补上这 2px 后两边边框盒严格等高
          style={areaH != null ? { height: areaH + 2 } : undefined}
        >
          {previewLoading && <div className="text-xs text-stone-400">页面渲染中…</div>}
          {!previewLoading && pdfPages.length === 0 && (
            <div className="text-xs text-stone-400">
              未能生成页面预览（需要 pdftoppm，随 poppler 提供；导入 PDF 功能可用则此处可用）
            </div>
          )}
          <div className="space-y-2">
            {pdfPages.map((src, i) => (
              <img
                key={i}
                src={src}
                alt={`第 ${i + 1} 页`}
                onDoubleClick={() => setPdfZoom(1)}
                onLoad={() => setPdfLoadTick((t) => t + 1)}
                title="双击复位到 100%"
                className="block mx-auto max-w-none rounded border border-stone-200 shadow-sm bg-white"
                style={{ width: `${Math.round(560 * pdfZoom)}px` }}
              />
            ))}
          </div>
        </div>
      </div>
    ) : null;

  return (
    <div className="flex-1 min-w-0 min-h-0 bg-stone-50 p-[3px] flex flex-col">
      <div className="flex-1 flex flex-col min-h-0 rounded-2xl border border-stone-200/80 bg-white shadow-sm overflow-hidden">
        <div className="px-4 pt-3 pb-2 shrink-0">
          <div className="text-sm font-medium text-stone-700">导出</div>
          <div className="text-xs text-stone-400 mt-0.5">
            选择试卷与导出选项；导出后可直接在这里查看生成的 PDF 与 LaTeX 文件
          </div>
        </div>

        <div className="flex-1 overflow-y-auto px-4 pb-3 space-y-3 min-h-0">
          {/* 试卷选择 + 导出选项 */}
          <div className="border border-stone-200 rounded-lg p-3 space-y-2.5">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs text-stone-500 shrink-0">试卷：</span>
              <select
                value={examId ?? ""}
                onChange={(e) => {
                  setExamId(e.target.value || null);
                  setPdfMsg(null);
                }}
                className="flex-1 min-w-48 border border-stone-300 rounded px-2 py-1.5 text-sm"
              >
                <option value="">选择试卷…</option>
                {exams.map((e) => (
                  <option key={e.id} value={e.id}>
                    {e.name}（{e.question_ids.length} 题{examTotal(e.scores) != null ? ` · 共 ${examTotal(e.scores)} 分` : ""}）
                  </option>
                ))}
              </select>
            </div>

            <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs">
              <label className="flex items-center gap-1.5 cursor-pointer select-none">
                <input
                  type="checkbox"
                  checked={withAnswers}
                  onChange={(e) => setWithAnswers(e.target.checked)}
                />
                导出答案（含 ## 答案 小节）
              </label>
            </div>

            <div className="flex flex-wrap items-center gap-2 text-xs">
              <span className="text-stone-500 shrink-0">导出目录：</span>
              <span className="truncate max-w-96 text-stone-700" title={dir || undefined}>
                {dir || "题库 vault 的 exams/（未自定义）"}
              </span>
              <button
                onClick={() => void pickDir()}
                className="px-1.5 py-0.5 rounded border border-stone-200 hover:bg-stone-50"
                title="选择导出根目录（其下自动建与卷名相同的子目录，PDF 进 output/）"
              >
                更改…
              </button>
              {dir && (
                <button
                  onClick={() => {
                    setDir("");
                    localStorage.removeItem("qv.exportDir");
                  }}
                  className="px-1.5 py-0.5 rounded border border-stone-200 hover:bg-stone-50"
                  title="清除自定义目录，导出到题库 vault 的 exams/"
                >
                  清除
                </button>
              )}
            </div>

            <div className="flex flex-wrap items-start gap-2 text-xs">
              <span className="text-stone-500 shrink-0 pt-1">LaTeX 模版：</span>
              <div className="flex items-start gap-2 min-w-0">
                <select
                  value={template}
                  onChange={(e) => {
                    setTemplate(e.target.value);
                    if (e.target.value) localStorage.setItem("qv.exportTemplate", e.target.value);
                    else localStorage.removeItem("qv.exportTemplate");
                  }}
                  className="border border-stone-200 rounded px-1 py-0.5 text-[11px]"
                  title="导出使用的 LaTeX 模版（上传 / 管理在 设置 → 模版）"
                >
                  <option value="">内置默认模版</option>
                  {templates.map((t) => (
                    <option key={t.name} value={t.name}>
                      {t.name}
                    </option>
                  ))}
                </select>
                {/* v0.31.2 选中的模版展示样张首页缩略图（上传后后台编译样张时生成） */}
                {template && tplPreview && (
                  <img
                    src={tplPreview}
                    alt={`模版「${template}」样张`}
                    className="max-h-40 max-w-56 rounded border border-stone-200 shadow-sm"
                    title={`模版「${template}」的样张首页`}
                  />
                )}
                {template && !tplPreview && (
                  <span className="text-[11px] text-stone-400 pt-1">
                    无样张预览（上传后后台编译生成，或在 设置 → 模版 查看通配符）
                  </span>
                )}
              </div>
            </div>

            <div className="pt-1">
              <button
                onClick={() => void doExport()}
                disabled={exporting || !exam}
                className="px-4 py-1.5 rounded-lg bg-emerald-600 text-white text-sm hover:bg-emerald-500 disabled:opacity-40"
              >
                {exporting ? "导出中…" : "开始导出"}
              </button>
            </div>
          </div>

          {/* 导出结果 */}
          {texPath && (
            <div className="border border-stone-200 rounded-lg p-3" onKeyDown={onPanelKeyDown}>
              <div className="text-xs text-emerald-700 bg-emerald-50 rounded p-2 break-all">
                已导出 LaTeX：{texPath}
              </div>
              {pdfMsg && (
                <div
                  className={`text-xs rounded p-2 mt-2 break-all ${
                    pdfMsg.ok ? "bg-emerald-50 text-emerald-700" : "bg-red-50 text-red-600"
                  }`}
                >
                  {pdfMsg.ok ? `PDF 已生成：${pdfMsg.pdf_path ?? ""}` : `PDF 编译失败：${pdfMsg.message}`}
                </div>
              )}
              {/* v0.46.0 GFM 能力矩阵对账：渲染✓ 导出✗ 的 Markdown 语法警告（不静默降级；
                  同内容也写进试卷目录的 <卷名>_导出警告.txt） */}
              {pdfMsg?.warnings && pdfMsg.warnings.length > 0 && (
                <div className="text-xs rounded p-2 mt-2 bg-amber-50 text-amber-700">
                  <div className="font-medium mb-1">导出警告（{pdfMsg.warnings.length} 条，渲染预览不受影响）：</div>
                  <ul className="list-disc pl-4 space-y-0.5">
                    {pdfMsg.warnings.map((w, i) => (
                      <li key={i}>{w}</li>
                    ))}
                  </ul>
                </div>
              )}
              {!pdfMsg && <div className="text-xs text-stone-400 mt-2">PDF 编译中（tectonic 后台运行，完成后自动回显）…</div>}

              {/* v0.38.3 两者都就绪 → 左右并排（两列都是「头行 + 等高正文区」，顶部对齐）；
                  否则上下排列（小屏自动堆叠） */}
              {texBlock != null && pdfBlock != null ? (
                <div className="mt-3 flex flex-col lg:flex-row gap-3 items-start">
                  <div className="w-full lg:flex-1 min-w-0 flex flex-col">{texBlock}</div>
                  <div className="w-full lg:flex-1 min-w-0 flex flex-col">{pdfBlock}</div>
                </div>
              ) : (
                <>
                  {texBlock != null && <div className="mt-3">{texBlock}</div>}
                  {pdfBlock != null && <div className="mt-3">{pdfBlock}</div>}
                </>
              )}

            </div>
          )}

          {!texPath && (
            <div className="text-sm text-stone-400 text-center py-8">
              选好试卷后点「开始导出」；导出过的卷在这里查看 PDF 与 LaTeX 文件
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
