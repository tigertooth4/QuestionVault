import { useMemo, useRef, useState } from "react";
import { api, type ImageUpload, type QuestionDoc } from "../lib/api";
import { copyTextToSystem, readTextFromSystem } from "../lib/clipboard";
import Markdown, { fixTexFormula, normalizeTexDelimiters } from "./Markdown";
import { IconCopy, IconCut, IconEdit, IconEye, IconPaste, IconSelectAll, IconWand } from "./icons";
import TexEditor from "./TexEditor";

/** 把「逗号/中文逗号分隔」的输入拆成标签数组（去空白、去重、至多 max 个）。 */
function parseTags(raw: string, max: number): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const s of raw.split(/[，,]/)) {
    const t = s.trim();
    if (t && !seen.has(t)) {
      seen.add(t);
      out.push(t);
      if (out.length >= max) break;
    }
  }
  return out;
}

function tagsToText(tags: string[] | undefined): string {
  return (tags ?? []).join("，");
}

/**
 * 题目编辑器：新建 / 编辑共用。
 * - 正文 textarea 手写 Markdown + LaTeX（$...$ / $$...$$），可一键切换渲染预览
 * - 章节只能从既有章节里选（后端同样校验，不允许新增章节）
 * - 题型可用题库已有题型，也可手填
 */
export default function QuestionEditor({
  title,
  initial,
  chapters,
  qtypes,
  saving,
  inboxRef,
  onSave,
  onClose,
}: {
  title: string;
  /** 编辑模式传入现有文档；新建模式传 null（或只带默认章节的骨架） */
  initial: QuestionDoc | null;
  chapters: string[];
  qtypes: string[];
  saving: boolean;
  /** v0.40.9 待入库编辑：题目目录在 inbox 而非题库，预览与图片编号按 batch+题目目录走 */
  inboxRef?: { batch: string; questionId: string } | null;
  /** images = 编辑期间从剪贴板粘贴进来的图片，保存时随题目写入题目目录 */
  onSave: (doc: QuestionDoc, images: ImageUpload[]) => void;
  onClose: () => void;
}) {
  const m = initial?.meta;
  const [body, setBody] = useState(initial?.body ?? "");
  const [fixMsg, setFixMsg] = useState<string | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  // 剪贴板粘贴进来的图片（保存时随题目写盘），及已有图片名（编辑模式，懒加载）
  const [staged, setStaged] = useState<ImageUpload[]>([]);
  const existingRef = useRef<string[] | null>(null);
  const [clipMsg, setClipMsg] = useState<string | null>(null);
  const [chapter, setChapter] = useState(m?.chapter ?? "");
  const [qtype, setQtype] = useState(m?.type ?? "");
  const [difficulty, setDifficulty] = useState(m?.difficulty != null ? String(m.difficulty) : "");
  const [score, setScore] = useState(m?.score != null ? String(m.score) : "");
  const [knowledge, setKnowledge] = useState(tagsToText(m?.knowledge));
  const [keywords, setKeywords] = useState(tagsToText(m?.keywords));
  const [source, setSource] = useState(m?.source ?? "");
  const [sourceDetail, setSourceDetail] = useState(m?.source_detail ?? "");
  const [preview, setPreview] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const knowledgeList = useMemo(() => parseTags(knowledge, 5), [knowledge]);
  const keywordsList = useMemo(() => parseTags(keywords, 5), [keywords]);

  const buildDoc = (): QuestionDoc => {
    const meta = {
      ...(m ?? { id: "" }),
      type: qtype.trim() || null,
      chapter: chapter || null,
      difficulty: difficulty.trim() ? Math.min(5, Math.max(1, Number(difficulty.trim()))) : null,
      score: score.trim() ? Number(score.trim()) : null,
      knowledge: knowledgeList,
      keywords: keywordsList,
      source: source.trim() || null,
      source_detail: sourceDetail.trim() || null,
      updated: new Date().toISOString().slice(0, 10),
      answer_ai_generated: answerFromAi || (m?.answer_ai_generated ?? false),
    };
    return { meta, body: body.trimEnd() };
  };

  // v0.26.11 一键矫正公式：扫描正文里所有 $...$ / $$...$$ 片段，逐段用 KaTeX
  // 试渲染；失败的做启发式修复（\mathop{ → \operatorname{、落单 \left/\right 补配、
  // 多余 } 丢弃等），修不了的在结果里原样保留。落单 $ 由 normalizeTexDelimiters
  // 就地配对。报告修了几处、几处失败。
  const doFixFormulas = () => {
    const normalized = normalizeTexDelimiters(body);
    let fixed = 0;
    let failed = 0;
    const out = normalized.replace(/\$\$([\s\S]*?)\$\$|\$([^$\n]+?)\$/g, (whole, disp: string, inl: string) => {
      const isDisp = disp != null;
      const inner = isDisp ? disp : inl;
      const f = fixTexFormula(inner);
      if (f === null) {
        failed++;
        return whole;
      }
      if (f !== inner) fixed++;
      return isDisp ? `$$${f}$$` : `$${f}$`;
    });
    setBody(out);
    setFixMsg(
      failed > 0
        ? `矫正完成：修复 ${fixed} 处，${failed} 处无法自动修复（保留原样）`
        : `矫正完成：修复 ${fixed} 处公式`
    );
    setTimeout(() => setFixMsg(null), 5000);
  };

  const handleSave = () => {
    if (!body.trim()) {
      setError("正文不能为空");
      return;
    }
    if (score.trim() && Number.isNaN(Number(score.trim()))) {
      setError("分值必须是数字");
      return;
    }
    setError(null);
    onSave(buildDoc(), staged);
  };

  // ---------- 导入答案（v0.24.0）：文本/截图 → LLM 转写 Markdown ----------
  const [ansImportOpen, setAnsImportOpen] = useState(false);
  const [ansText, setAnsText] = useState("");
  const [ansImg, setAnsImg] = useState<{ dataUrl: string; name: string } | null>(null);
  const [ansBusy, setAnsBusy] = useState<null | "text" | "image">(null);
  const [ansErr, setAnsErr] = useState<string | null>(null);
  /** 答案由 AI 转写而来：保存时标记 answer_ai_generated */
  const [answerFromAi, setAnswerFromAi] = useState(false);

  /** 替换/追加 body 的 ## 答案 小节（与后端 set_answer_section 同规则）。 */
  const setAnswerSection = (b: string, answer: string): string => {
    for (const marker of ["## 答案", "## 参考答案", "# 答案"]) {
      const pos = b.indexOf(marker);
      if (pos >= 0) return `${b.slice(0, pos).trimEnd()}\n\n## 答案\n\n${answer.trim()}`;
    }
    return `${b.trimEnd()}\n\n## 答案\n\n${answer.trim()}`;
  };

  const doTranscribeText = async () => {
    if (!ansText.trim() || ansBusy) return;
    setAnsBusy("text");
    setAnsErr(null);
    try {
      const md = await api.transcribeAnswerText(ansText);
      setBody((b) => setAnswerSection(b, md));
      setAnswerFromAi(true);
      setAnsText("");
      flash("已转写并填入 ## 答案 小节，保存后生效");
    } catch (e) {
      setAnsErr(String(e));
    } finally {
      setAnsBusy(null);
    }
  };

  const doTranscribeImage = async () => {
    if (!ansImg || ansBusy) return;
    setAnsBusy("image");
    setAnsErr(null);
    try {
      const md = await api.transcribeAnswerImage(ansImg.dataUrl);
      setBody((b) => setAnswerSection(b, md));
      setAnswerFromAi(true);
      setAnsImg(null);
      flash("已转写并填入 ## 答案 小节，保存后生效");
    } catch (e) {
      setAnsErr(String(e));
    } finally {
      setAnsBusy(null);
    }
  };

  const pickAnswerImage = (file: File | undefined) => {
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => setAnsImg({ dataUrl: String(reader.result ?? ""), name: file.name });
    reader.readAsDataURL(file);
  };

  // ---------- 与外部应用互通的剪贴板操作 ----------
  const flash = (msg: string) => {
    setClipMsg(msg);
    window.setTimeout(() => setClipMsg((cur) => (cur === msg ? null : cur)), 1500);
  };

  const selectionRange = (): [number, number] => {
    const ta = textareaRef.current;
    const start = ta?.selectionStart ?? body.length;
    const end = ta?.selectionEnd ?? start;
    return [start, Math.max(start, end)];
  };

  /** 在光标处插入文本（替换选中部分），并恢复光标到插入内容之后。 */
  const insertAtCursor = (text: string) => {
    const ta = textareaRef.current;
    const [start, end] = selectionRange();
    const next = body.slice(0, start) + text + body.slice(end);
    setBody(next);
    const pos = start + text.length;
    requestAnimationFrame(() => {
      ta?.focus();
      ta?.setSelectionRange(pos, pos);
    });
  };

  const doCopy = async () => {
    const [start, end] = selectionRange();
    const text = start === end ? body : body.slice(start, end);
    flash((await copyTextToSystem(text)) ? "已复制到系统剪贴板" : "复制失败");
  };

  const doCut = async () => {
    const [start, end] = selectionRange();
    if (start === end) {
      flash("请先选中要剪切的内容");
      return;
    }
    if (await copyTextToSystem(body.slice(start, end))) {
      setBody(body.slice(0, start) + body.slice(end));
      flash("已剪切");
    } else {
      flash("剪切失败");
    }
  };

  const doPaste = async () => {
    const text = await readTextFromSystem();
    if (text == null) {
      flash("无法读取剪贴板，请直接用 Cmd+V 粘贴");
      return;
    }
    if (!text) {
      flash("剪贴板里没有文本");
      return;
    }
    insertAtCursor(text);
  };

  const doSelectAll = () => {
    textareaRef.current?.focus();
    textareaRef.current?.select();
  };

  /** 下一个可用图片名：在既有 imgN 与本次已粘贴的 imgN 之上顺延。 */
  const nextImageName = async (ext: string): Promise<string> => {
    if (existingRef.current === null) {
      existingRef.current = inboxRef
        ? await api.inboxImages(inboxRef.batch, inboxRef.questionId).catch(() => [])
        : m?.id
          ? await api.questionImages(m.id).catch(() => [])
          : [];
    }
    const maxN = (names: string[]) =>
      names.reduce((acc, n) => {
        const match = /^img(\d+)\./.exec(n);
        return match ? Math.max(acc, Number(match[1])) : acc;
      }, 0);
    const n = Math.max(maxN(existingRef.current), maxN(staged.map((s) => s.name))) + 1;
    return `img${n}.${ext}`;
  };

  /** 粘贴板里有图片（如截图）时：存入暂存区并在光标处插入 ![](imgN.png)。 */
  const handlePaste = (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const items = Array.from(e.clipboardData?.items ?? []).filter(
      (it) => it.kind === "file" && it.type.startsWith("image/"),
    );
    if (items.length === 0) return; // 纯文本走浏览器原生粘贴
    const hasText = e.clipboardData?.getData("text").trim();
    for (const it of items) {
      const file = it.getAsFile();
      if (!file) continue;
      const ext = it.type === "image/png" ? "png" : it.type === "image/jpeg" ? "jpg" : it.type.split("/")[1] ?? "png";
      const reader = new FileReader();
      reader.onload = async () => {
        const dataUrl = String(reader.result ?? "");
        const data = dataUrl.split(",")[1] ?? "";
        if (!data) return;
        const name = await nextImageName(ext);
        setStaged((s) => [...s, { name, data }]);
        insertAtCursor(`![](${name})`);
        flash("图片已粘贴，保存题目后写入");
      };
      reader.readAsDataURL(file);
    }
    if (!hasText) e.preventDefault(); // 只有图片时阻止默认（否则可能把文件路径等粘进正文）
  };

  const clipBtn =
    "px-2 py-0.5 rounded text-xs border border-stone-300 text-stone-500 hover:bg-stone-100 hover:text-stone-800";

  const inputCls =
    "w-full px-2 py-1.5 border border-stone-300 rounded text-sm focus:border-blue-400 focus:outline-none";
  const labelCls = "block";
  const capCls = "text-xs text-stone-400 mb-0.5 block";

  return (
    <div className="flex-1 overflow-y-auto h-full bg-white">
      <div className="max-w-3xl mx-auto p-6">
        <div className="flex items-center gap-3 mb-4">
          <h2 className="text-base font-semibold">{title}</h2>
          <span className="text-xs text-stone-400">
            支持 Markdown 与 LaTeX（$…$ 行内、$$…$$ 独立公式）
          </span>
        </div>

        {/* 元信息 */}
        <div className="grid grid-cols-2 gap-2 mb-3">
          <label className={labelCls}>
            <span className={capCls}>章节（仅既有章节）</span>
            <select value={chapter} onChange={(e) => setChapter(e.target.value)} className={inputCls}>
              <option value="">未分类</option>
              {chapters.map((c) => (
                <option key={c} value={c}>
                  {c}
                </option>
              ))}
            </select>
          </label>
          <label className={labelCls}>
            <span className={capCls}>题型</span>
            <input
              value={qtype}
              onChange={(e) => setQtype(e.target.value)}
              list="qv-qtypes"
              placeholder="计算 / 证明 / 选择 / 填空…"
              className={inputCls}
            />
            <datalist id="qv-qtypes">
              {qtypes.map((t) => (
                <option key={t} value={t} />
              ))}
            </datalist>
          </label>
          <label className={labelCls}>
            <span className={capCls}>难度（1–5）</span>
            <select value={difficulty} onChange={(e) => setDifficulty(e.target.value)} className={inputCls}>
              <option value="">未设置</option>
              {[1, 2, 3, 4, 5].map((d) => (
                <option key={d} value={d}>
                  {d}
                </option>
              ))}
            </select>
          </label>
          <label className={labelCls}>
            <span className={capCls}>分值</span>
            <input
              value={score}
              onChange={(e) => setScore(e.target.value)}
              placeholder="如 5"
              inputMode="decimal"
              className={inputCls}
            />
          </label>
          <label className={labelCls}>
            <span className={capCls}>知识点（逗号分隔，至多 5 个）</span>
            <input value={knowledge} onChange={(e) => setKnowledge(e.target.value)} className={inputCls} />
          </label>
          <label className={labelCls}>
            <span className={capCls}>关键词（逗号分隔，至多 5 个）</span>
            <input value={keywords} onChange={(e) => setKeywords(e.target.value)} className={inputCls} />
          </label>
          <label className={labelCls}>
            <span className={capCls}>来源（教科书/习题集/试卷/竞赛…）</span>
            <input value={source} onChange={(e) => setSource(e.target.value)} className={inputCls} />
          </label>
          <label className={labelCls}>
            <span className={capCls}>来源详细说明（书名/年代·期中·期末/赛事，可留空）</span>
            <input value={sourceDetail} onChange={(e) => setSourceDetail(e.target.value)} className={inputCls} />
          </label>
        </div>

        {/* 正文编辑 / 预览切换 */}
        <div className="flex items-center gap-2 mb-1.5">
          <span className="text-xs text-stone-400">正文（题目与答案都写在这里，答案用 ## 答案 小节）</span>
          {clipMsg && <span className="text-xs text-blue-500 shrink-0">{clipMsg}</span>}
          <span className="ml-auto flex items-center gap-1" title="与外部应用互通的系统剪贴板">
            {/* v0.37.4：剪贴板与功能按钮图标化，悬停看中文提示 */}
            <button onClick={() => void doCopy()} title="复制（写入系统剪贴板）" className={clipBtn}>
              <IconCopy className="w-3.5 h-3.5" />
            </button>
            <button onClick={() => void doCut()} title="剪切" className={clipBtn}>
              <IconCut className="w-3.5 h-3.5" />
            </button>
            <button onClick={() => void doPaste()} title="粘贴" className={clipBtn}>
              <IconPaste className="w-3.5 h-3.5" />
            </button>
            <button onClick={doSelectAll} title="全选" className={clipBtn}>
              <IconSelectAll className="w-3.5 h-3.5" />
            </button>
          </span>
          <button
            onClick={() => setPreview((p) => !p)}
            title={preview ? "返回编辑" : "预览渲染"}
            className={`px-2 py-0.5 rounded text-xs border ${
              preview
                ? "bg-blue-50 border-blue-300 text-blue-600"
                : "border-stone-300 text-stone-500 hover:bg-stone-100"
            }`}
          >
            {preview ? <IconEdit className="w-3.5 h-3.5" /> : <IconEye className="w-3.5 h-3.5" />}
          </button>
          {/* v0.26.11 一键矫正公式：修复 OCR/LLM 转写留下的 \mathop{ 拼写、落单 \left/\right、多余 } 等 */}
          <button
            onClick={doFixFormulas}
            title="矫正公式：修复公式中的常见结构性错误（不改变正常公式）"
            className="px-2 py-0.5 rounded text-xs border border-amber-300 text-amber-600 hover:bg-amber-50"
          >
            <IconWand className="w-3.5 h-3.5" />
          </button>
          {fixMsg && <span className="text-xs text-stone-400">{fixMsg}</span>}
        </div>
        {preview ? (
          <div className="border border-stone-200 rounded px-4 py-3 min-h-[18rem] bg-stone-50 qv-md">
            {body.trim() ? (
              /* v0.40.4 编辑已有题时预览显示真图（新题尚未落盘，图片保存后才可见）；
                 v0.40.9 待入库编辑按 batch+题目目录读图 */
              <Markdown
                body={body}
                questionId={inboxRef ? null : m?.id || null}
                inboxRef={inboxRef ?? null}
              />
            ) : (
              <span className="text-stone-300 text-sm">（空）</span>
            )}
          </div>
        ) : (
          <TexEditor
            textareaRef={textareaRef}
            value={body}
            onChange={(e) => setBody(e.target.value)}
            onPaste={handlePaste}
            rows={18}
            placeholder={"例如：\n求级数 $\\sum_{n=1}^{\\infty} \\frac{1}{n^2}$ 的和。\n\n## 答案\n\n$\\frac{\\pi^2}{6}$\n\n支持从其他应用直接粘贴文本；截图等图片直接 Cmd+V 即可插入。"}
          />
        )}

        {/* 导入答案：文本代码 / 截图 → LLM 转写 Markdown，填入 ## 答案 小节 */}
        <div className="mt-3 border border-stone-200 rounded-lg overflow-hidden">
          <button
            onClick={() => setAnsImportOpen((o) => !o)}
            className="w-full px-3 py-1.5 text-left text-xs text-stone-500 hover:bg-stone-50 flex items-center gap-1"
          >
            <span className={`inline-block transition-transform ${ansImportOpen ? "rotate-90" : ""}`}>▸</span>
            导入答案（粘贴答案代码 / 答案截图，转写为 Markdown 填入 ## 答案 小节）
          </button>
          {ansImportOpen && (
            <div className="px-3 pb-3 space-y-2 border-t border-stone-100 pt-2">
              <textarea
                value={ansText}
                onChange={(e) => setAnsText(e.target.value)}
                rows={3}
                placeholder={"粘贴答案代码（LaTeX / Markdown / 混排），转写为干净 Markdown 后填入答案小节"}
                spellCheck={false}
                className="w-full px-2 py-1.5 border border-stone-300 rounded font-mono text-xs focus:border-blue-400 focus:outline-none"
              />
              <div className="flex items-center gap-2">
                <button
                  onClick={() => void doTranscribeText()}
                  disabled={!ansText.trim() || ansBusy !== null}
                  className="px-2.5 py-1 rounded bg-blue-600 text-white text-xs hover:bg-blue-500 disabled:opacity-50"
                >
                  {ansBusy === "text" ? "转写中…" : "转写文本答案"}
                </button>
                <span className="text-stone-300 text-xs">或</span>
                <label className="px-2.5 py-1 rounded border border-stone-300 text-xs text-stone-600 hover:bg-stone-100 cursor-pointer">
                  {ansImg ? `已选：${ansImg.name}` : "选择答案截图…"}
                  <input
                    type="file"
                    accept="image/*"
                    className="hidden"
                    onChange={(e) => {
                      pickAnswerImage(e.target.files?.[0]);
                      e.target.value = "";
                    }}
                  />
                </label>
                <button
                  onClick={() => void doTranscribeImage()}
                  disabled={!ansImg || ansBusy !== null}
                  className="px-2.5 py-1 rounded bg-blue-600 text-white text-xs hover:bg-blue-500 disabled:opacity-50"
                >
                  {ansBusy === "image" ? "转写中…" : "转写截图"}
                </button>
              </div>
              {ansErr && <div className="text-xs text-red-500">转写失败：{ansErr}</div>}
            </div>
          )}
        </div>

        {error && <div className="mt-2 text-xs text-red-500">{error}</div>}
        {staged.length > 0 && (
          <div className="mt-2 text-xs text-stone-400">
            已粘贴 {staged.length} 张图片（{staged.map((s) => s.name).join("、")}），保存题目时写入
          </div>
        )}

        <div className="flex gap-2 mt-4">
          <button
            onClick={handleSave}
            disabled={saving}
            className="px-4 py-1.5 rounded bg-blue-600 text-white text-sm hover:bg-blue-500 disabled:opacity-50"
          >
            {saving ? "保存中…" : "保存"}
          </button>
          <button onClick={onClose} className="px-4 py-1.5 rounded border border-stone-300 text-sm hover:bg-stone-100">
            取消
          </button>
        </div>
      </div>
    </div>
  );
}
