import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, onInboxSimDone, onInboxSimProgress, type ImageUpload, type InboxItem, type InboxSimResult, type QuestionDoc, type QuestionRecord, type SimilarHit } from "../lib/api";
import { parseQuestionDoc, splitStemAnswer } from "../lib/parseDoc";
import { getImportJob, subscribeImportJob, type ImportJob } from "../lib/importJob";
import ConfirmDialog from "./ConfirmDialog";
import QuestionEditor from "./QuestionEditor";
import Qid from "./Qid";
import { IconCheck, IconEdit, IconEye, IconTrash, IconX } from "./icons";
import Markdown from "./Markdown";

/** 取题干（`## 答案` 之前的内容；对比列表按需求不显示答案）。 */
function stemOf(body: string): string {
  const i = body.search(/^##\s*答案\s*$/m);
  return i >= 0 ? body.slice(0, i) : body;
}

/** 待确认队列单行（memo：接受/丢弃一题不整表重渲染）。 */
const InboxRow = memo(function InboxRow({
  item,
  sim,
  checked,
  onToggle,
  onAccept,
  onDiscard,
  onPreview,
}: {
  item: InboxItem;
  /** 入库前与题库现有题目的最佳相似度（点「检测相似度」后填入） */
  sim?: InboxSimResult;
  /** 批量勾选状态（v0.16.0） */
  checked: boolean;
  onToggle: (item: InboxItem) => void;
  onAccept: (item: InboxItem) => void;
  onDiscard: (item: InboxItem) => void;
  onPreview: (item: InboxItem) => void;
}) {
  return (
    <div className={`px-4 py-3 rounded-lg border bg-white hover:border-stone-300 ${checked ? "border-blue-300 ring-1 ring-blue-200" : "border-stone-200"}`}>
      <div className="flex items-center gap-2 text-xs">
        <input
          type="checkbox"
          checked={checked}
          onChange={() => onToggle(item)}
          title="勾选后可批量收入/删除"
          className="shrink-0 accent-blue-600"
        />
        <span className="px-1.5 py-0.5 rounded bg-stone-100">{item.qtype ?? "?"}</span>
        <span className="px-1.5 py-0.5 rounded bg-blue-50 text-blue-600">{item.chapter ?? "未分类"}</span>
        {item.source && (
          <span
            className="px-1.5 py-0.5 rounded bg-stone-100 text-stone-500 max-w-56 truncate"
            title={item.source_detail ? `来源：${item.source} · ${item.source_detail}` : `来源：${item.source}`}
          >
            {item.source}
            {item.source_detail ? ` · ${item.source_detail}` : ""}
          </span>
        )}
        {item.difficulty != null && <span className="text-amber-500">{"★".repeat(item.difficulty)}</span>}
        {item.has_images && <span className="text-stone-400">🖼</span>}
        {item.similarity != null && (
          <button
            onClick={() => onPreview(item)}
            className="px-1.5 py-0.5 rounded bg-amber-50 text-amber-600 hover:bg-amber-100 cursor-pointer"
            title="导入时检测到与题库中某题语义相近，点击并排比对确认是否重复"
          >
            疑似重复 {Math.round(item.similarity * 100)}% · 点击对比
          </button>
        )}
        {sim?.score != null && (
          <button
            onClick={() => onPreview(item)}
            className={`px-1.5 py-0.5 rounded cursor-pointer ${
              sim.score >= 0.8
                ? "bg-red-50 text-red-600 hover:bg-red-100"
                : sim.score >= 0.6
                  ? "bg-amber-50 text-amber-600 hover:bg-amber-100"
                  : "bg-stone-100 text-stone-500 hover:bg-stone-200"
            }`}
            title={
              (sim.score >= 0.5
                ? "点击并排查看与题库中最相似的题"
                : sim.match_excerpt
                  ? `与题库中最相似的题（${sim.match_chapter ?? "未分类"}）：\n${sim.match_excerpt}`
                  : "与题库中所有题目的最佳相似度")
            }
          >
            与题库相似 {Math.round(sim.score * 100)}%{sim.score >= 0.5 ? " · 点击对比" : ""}
          </button>
        )}
        <span className="text-stone-300 ml-auto">{item.batch}</span>
      </div>
      {/* v0.23.0 固定三行高度：内容不足留白，超出截断（行内不再跳动） */}
      <div className="text-sm mt-1.5 mb-1 line-clamp-3 min-h-[3.9rem] overflow-hidden qv-md-lite">
        <Markdown body={item.snippet} lite />
      </div>
      <div className="flex gap-2 mt-1.5">
        <button
          onClick={() => onAccept(item)}
          title="收入题库"
          className="w-7 h-7 grid place-items-center rounded bg-emerald-600 text-white hover:bg-emerald-500"
        >
          <IconCheck className="w-4 h-4" />
        </button>
        <button
          onClick={() => onPreview(item)}
          title="预览（右侧并排比对）"
          className="w-7 h-7 grid place-items-center rounded border border-stone-300 text-stone-500 hover:bg-stone-100"
        >
          <IconEye className="w-4 h-4" />
        </button>
        <button
          onClick={() => onDiscard(item)}
          title="丢弃（弹窗确认后才删除）"
          className="w-7 h-7 grid place-items-center rounded border border-red-200 text-red-500 hover:bg-red-50"
        >
          <IconTrash className="w-4 h-4" />
        </button>
      </div>
    </div>
  );
});

/** 待入库模块：新导入的题目在此逐题确认收入题库或丢弃。 */
export default function InboxView({
  chapters,
  qtypes,
  onVaultChanged,
  onSelectionChange,
  assistantToken,
}: {
  /** 既有章节（编辑器章节下拉，与题库编辑器同源） */
  chapters: string[];
  /** 题库已有题型（编辑器题型 datalist 补全） */
  qtypes: string[];
  onVaultChanged: () => void;
  /** v0.41.2 勾选变化时上报（App 传给题库助手抽屉，发送时快照可见） */
  onSelectionChange?: (keys: string[]) => void;
  /** v0.41.3 助手写操作完成令牌：变化即刷新待入库队列（助手可改写待入库题） */
  assistantToken?: number;
}) {
  const [inbox, setInbox] = useState<InboxItem[]>([]);
  const [job] = useState<ImportJob>(() => getImportJob());
  const [preview, setPreview] = useState<{
    item: InboxItem;
    /** 本题的完整 question.md 原文（加载中显示提示语） */
    text: string;
    /** 解析后的文档（frontmatter → 徽章栏 + 题干/答案分段渲染）；null = 尚未拿到文本 */
    doc: QuestionDoc | null;
    /** Top-N 相似题（题干不含答案）；null = 加载中 */
    similar: { hit: SimilarHit; rec: QuestionRecord | null }[] | null;
    /** 相似题计算失败（如 embedding 接口不可用）时的提示 */
    similarError: string | null;
  } | null>(null);
  // v0.40.9 预览栏编辑：与题库管理单个题目编辑器同一 UI/逻辑（表单式 frontmatter +
  // 语法高亮正文编辑框），保存传解析后的 QuestionDoc + 粘贴图片，后端渲染回写
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [editErr, setEditErr] = useState<string | null>(null);
  // 整批相似度检测：key 为 `${batch}/${question_id}`；检测在后台线程进行，结果经事件回填
  const [sims, setSims] = useState<Record<string, InboxSimResult>>({});
  const [simRunning, setSimRunning] = useState(false);
  const [simProg, setSimProg] = useState<{ done: number; total: number } | null>(null);
  const [simError, setSimError] = useState<string | null>(null);
  // 对比面板手动 LLM 终审：key 为库题 id，切换预览题时清空
  const [judging, setJudging] = useState<string | null>(null);
  const [judged, setJudged] = useState<Record<string, { relation: string; confidence: number } | { error: string }>>({});
  // 按相似度排序：none = 队列原顺序；desc = 最相似的在前；asc = 反过来
  /** v0.23.0 排序：导入时间（原队列序）/ 相似度 / 来源，方向可切。 */
  const [sortKey, setSortKey] = useState<"time" | "similarity" | "source">("time");
  const [sortDir, setSortDir] = useState<1 | -1>(1);
  // 批量勾选（v0.16.0）：key = `${batch}/${question_id}`；删除确认走应用内 ConfirmDialog
  const [checked, setChecked] = useState<Set<string>>(new Set());
  const [confirmDel, setConfirmDel] = useState<{ refs: { batch: string; question_id: string }[]; label: string } | null>(null);
  // v0.41.2：勾选集变化即上报 App（题库助手抽屉的发送快照用）
  useEffect(() => {
    onSelectionChange?.([...checked]);
  }, [checked, onSelectionChange]);
  const doneHandled = useRef(false);

  const refreshInbox = useCallback(
    () => api.listInbox().then(setInbox).catch(() => {}),
    [],
  );

  useEffect(() => {
    refreshInbox();
  }, [refreshInbox]);

  // v0.41.3 助手改写了待入库题（assistant-vault-changed 事件）：队列与打开的预览一并刷新
  useEffect(() => {
    if (!assistantToken) return;
    refreshInbox();
    setPreview((p) => {
      if (!p) return p;
      // 回读磁盘上的 question.md，保持预览与助手改写后的内容一致
      api.readInboxQuestion(p.item.batch, p.item.question_id)
        .then((text) =>
          setPreview((q) =>
            q && q.item.question_id === p.item.question_id
              ? { ...q, text, doc: parseQuestionDoc(text) }
              : q,
          ),
        )
        .catch(() => {});
      return p;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [assistantToken]);

  // 导入任务结束（可能在别的模块里跑的）：队列与统计刷新
  useEffect(
    () =>
      subscribeImportJob((s) => {
        if (s.done && !doneHandled.current) {
          doneHandled.current = true;
          refreshInbox();
          onVaultChanged();
        }
        if (!s.done) doneHandled.current = false;
      }),
    [refreshInbox, onVaultChanged],
  );

  // 相似度检测事件：进度实时显示，结束后一次性回填全部结果
  useEffect(() => {
    let offP: (() => void) | undefined;
    let offD: (() => void) | undefined;
    void onInboxSimProgress((p) => setSimProg(p)).then((fn) => {
      offP = fn;
    });
    void onInboxSimDone((r) => {
      setSimRunning(false);
      setSimProg(null);
      if (r.ok && r.results) {
        setSimError(null);
        const map: Record<string, InboxSimResult> = {};
        for (const s of r.results) map[`${s.batch}/${s.question_id}`] = s;
        setSims(map);
      } else {
        setSimError(r.error ?? "检测失败");
      }
    }).then((fn) => {
      offD = fn;
    });
    return () => {
      offP?.();
      offD?.();
    };
  }, []);

  const startSimCheck = async () => {
    if (simRunning) return;
    setSimError(null);
    setSimRunning(true);
    setSimProg({ done: 0, total: inbox.length });
    try {
      await api.inboxSimilarityStart(); // 立即返回，检测在后台进行
    } catch (e) {
      setSimRunning(false);
      setSimProg(null);
      setSimError(`启动失败：${e}`);
    }
  };

  /** 按相似度排序后的队列；未检测出分数的题排在最后（保持原相对顺序）。 */
  const visibleInbox = useMemo(() => {
    if (sortKey === "time") return inbox;
    const idx = new Map<string, number>(inbox.map((it, i) => [`${it.batch}/${it.question_id}`, i]));
    const keyOf = (it: InboxItem) => `${it.batch}/${it.question_id}`;
    const simOf = (it: InboxItem) => sims[keyOf(it)]?.score ?? it.similarity ?? null;
    return [...inbox].sort((a, b) => {
      let c = 0;
      if (sortKey === "similarity") {
        const sa = simOf(a);
        const sb = simOf(b);
        if (sa == null && sb == null) c = 0;
        else if (sa == null) c = 1;
        else if (sb == null) c = -1;
        else c = sa - sb;
      } else {
        c = (a.source ?? "").localeCompare(b.source ?? "", "zh") || (idx.get(keyOf(a))! - idx.get(keyOf(b))!);
      }
      return c * sortDir || (idx.get(keyOf(a))! - idx.get(keyOf(b))!);
    });
  }, [inbox, sims, sortKey, sortDir]);

  // v0.33.2 增量渲染：每行都跑 Markdown/KaTeX，队列几百条时全量渲染会让滚动卡顿、
  // 切到本标签时整棵子树重新布局（停顿 ~1s）。首屏只渲染前 RENDER_STEP 条，底部哨兵
  // 接近视口（提前 400px）再追加一批，滚动始终丝滑。
  const RENDER_STEP = 80;
  const [renderLimit, setRenderLimit] = useState(RENDER_STEP);
  const sentinelRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = sentinelRef.current;
    if (!el) return;
    const ob = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          setRenderLimit((n) => n + RENDER_STEP);
        }
      },
      { rootMargin: "400px" }
    );
    ob.observe(el);
    return () => ob.disconnect();
  }, [visibleInbox.length]);

  /** 勾选项的引用列表（批量收入/删除用）。 */
  const checkedRefs = useMemo(
    () =>
      inbox
        .filter((it) => checked.has(`${it.batch}/${it.question_id}`))
        .map((it) => ({ batch: it.batch, question_id: it.question_id })),
    [inbox, checked],
  );

  const toggle = useCallback((item: InboxItem) => {
    const key = `${item.batch}/${item.question_id}`;
    setChecked((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }, []);

  const allChecked = inbox.length > 0 && checkedRefs.length === inbox.length;

  const toggleAll = useCallback(() => {
    setChecked((prev) =>
      prev.size === inbox.length ? new Set() : new Set(inbox.map((it) => `${it.batch}/${it.question_id}`)),
    );
  }, [inbox]);

  // v0.42.0：一键清除当前勾选（不影响队列内容本身）
  const clearChecked = useCallback(() => setChecked(new Set()), []);

  const uncheck = useCallback((keys: string[]) => {
    setChecked((prev) => {
      const next = new Set(prev);
      for (const k of keys) next.delete(k);
      return next;
    });
  }, []);

  const accept = useCallback(async (item: InboxItem) => {
    await api.acceptInbox(item.batch, item.question_id);
    setSims((m) => {
      const next = { ...m };
      delete next[`${item.batch}/${item.question_id}`];
      return next;
    });
    uncheck([`${item.batch}/${item.question_id}`]);
    refreshInbox();
    onVaultChanged();
  }, [refreshInbox, onVaultChanged, uncheck]);

  const discard = useCallback(async (item: InboxItem) => {
    // WKWebView 里 window.confirm 不弹窗，走应用内 ConfirmDialog
    setConfirmDel({ refs: [{ batch: item.batch, question_id: item.question_id }], label: "该题" });
  }, []);

  const acceptChecked = useCallback(async () => {
    if (checkedRefs.length === 0) return;
    const n = await api.acceptInboxBatch(checkedRefs);
    const keys = checkedRefs.map((r) => `${r.batch}/${r.question_id}`);
    setSims((m) => {
      const next = { ...m };
      for (const k of keys) delete next[k];
      return next;
    });
    uncheck(keys);
    refreshInbox();
    onVaultChanged();
    setNotice(`已收入 ${n} 题`);
  }, [checkedRefs, refreshInbox, onVaultChanged, uncheck]);

  const requestDiscardChecked = useCallback(() => {
    if (checkedRefs.length === 0) return;
    setConfirmDel({ refs: checkedRefs, label: `选中的 ${checkedRefs.length} 题` });
  }, [checkedRefs]);

  const doConfirmedDiscard = useCallback(async () => {
    if (!confirmDel) return;
    const refs = confirmDel.refs;
    const keys = refs.map((r) => `${r.batch}/${r.question_id}`);
    // 先关对话框、标记「消失中」并播放收起动画；真正调后端删除在动画结束后，
    // 保证「点丢弃 → 弹窗 → 点确认 → 行收起 → 列表前移」的时序可感知
    setConfirmDel(null);
    setLeaving((s) => {
      const next = new Set(s);
      for (const k of keys) next.add(k);
      return next;
    });
    await new Promise((r) => setTimeout(r, 320));
    try {
      const n = await api.discardInboxBatch(refs);
      setSims((m) => {
        const next = { ...m };
        for (const k of keys) delete next[k];
        return next;
      });
      uncheck(keys);
      await refreshInbox();
      onVaultChanged();
      setNotice(`已删除 ${n} 题`);
    } catch (e) {
      // 删除失败：把行放回来
      setLeaving((s) => {
        const next = new Set(s);
        for (const k of keys) next.delete(k);
        return next;
      });
      setNotice(`删除失败：${e}`);
    }
  }, [confirmDel, refreshInbox, uncheck, onVaultChanged]);

  const [notice, setNotice] = useState<string | null>(null);
  /** 正在「消失动画」中的题目 key（确认删除后先收起，动画结束才调后端真删）。 */
  const [leaving, setLeaving] = useState<Set<string>>(new Set());

  /** 下栏「与题库相似的题」的高度（px，记忆在 qv.inboxSimH）。 */
  const [simH, setSimH] = useState(() => {
    const v = Number(localStorage.getItem("qv.inboxSimH"));
    return Number.isFinite(v) && v >= 120 ? v : 250;
  });

  /** v0.22.0 右侧预览栏宽度（px，记忆在 qv.inboxPw）。 */
  const [pw, setPw] = useState(() => {
    const v = Number(localStorage.getItem("qv.inboxPw"));
    return Number.isFinite(v) && v >= 320 ? v : 560;
  });

  /** 按下纵向分割线开始调节预览栏宽度：左右拖动，320px ~ 容器宽-260px。 */
  const startPwResize = useCallback((e: React.MouseEvent) => {
    e.preventDefault();
    const row = (e.currentTarget as HTMLElement).parentElement;
    if (!row) return;
    const rowW = row.clientWidth;
    const startX = e.clientX;
    const startW = row.querySelector<HTMLElement>("[data-preview-pane]")?.clientWidth ?? 560;
    let last = startW;
    const onMove = (ev: MouseEvent) => {
      last = Math.min(Math.max(startW + (startX - ev.clientX), 320), rowW - 260);
      setPw(last);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      localStorage.setItem("qv.inboxPw", String(Math.round(last)));
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }, []);

  /** 按下拖拽条开始调节：上下面板夹缝处上下拖动，范围 120px ~ 面板高-200px。 */
  const startSimResize = useCallback((e: React.MouseEvent) => {
    e.preventDefault();
    const panel = (e.currentTarget as HTMLElement).parentElement;
    if (!panel) return;
    const panelH = panel.clientHeight;
    const startY = e.clientY;
    const startH = panel.querySelector<HTMLElement>("[data-sim-pane]")?.clientHeight ?? 250;
    let last = startH;
    const onMove = (ev: MouseEvent) => {
      last = Math.min(Math.max(startH + (startY - ev.clientY), 120), panelH - 200);
      setSimH(last);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      localStorage.setItem("qv.inboxSimH", String(Math.round(last)));
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }, []);

  const previewItem = useCallback(async (item: InboxItem) => {
    setPreview({ item, text: "加载中…", doc: null, similar: null, similarError: null });
    setEditing(false);
    setEditErr(null);
    setJudging(null);
    setJudged({});
    const key = item.question_id;
    // 读取 inbox 中的完整 question.md 并解析 frontmatter——预览渲染与题目详情一致：
    // 徽章栏（题型/章节/难度/来源/知识点）+ 题干/答案分段，不再整段原始 YAML
    const text = await api.readInboxQuestion(item.batch, item.question_id).catch(() => item.snippet);
    setPreview((p) =>
      p && p.item.question_id === key ? { ...p, text, doc: parseQuestionDoc(text) } : p,
    );
    // Top-N 相似题：现场对本题做 embedding 与题库全量比对，多道全部列出
    try {
      const hits = await api.inboxSimilarList(item.batch, item.question_id, 8);
      const similar = await Promise.all(
        hits.map(async (hit) => {
          const rec = await api.getQuestion(hit.id).catch(() => null);
          return { hit, rec };
        }),
      );
      setPreview((p) => (p && p.item.question_id === key ? { ...p, similar } : p));
    } catch (e) {
      setPreview((p) =>
        p && p.item.question_id === key ? { ...p, similar: [], similarError: String(e) } : p,
      );
    }
  }, []);

  /** 进入编辑：表单直接绑定已解析的 preview.doc。 */
  const startEdit = useCallback(() => {
    if (!preview?.doc) return;
    setEditErr(null);
    setEditing(true);
  }, [preview]);

  /** 保存编辑（编辑器 onSave 回调）：后端渲染回写 question.md，成功后回读刷新。 */
  const saveEdit = useCallback(
    async (doc: QuestionDoc, images: ImageUpload[]) => {
      if (!preview) return;
      setSaving(true);
      setEditErr(null);
      try {
        await api.updateInboxQuestion(preview.item.batch, preview.item.question_id, doc, images);
        const key = preview.item.question_id;
        // 回读后端渲染结果，保持预览与磁盘一致（时间戳等由后端规范化）
        const text = await api.readInboxQuestion(preview.item.batch, preview.item.question_id);
        setPreview((p) =>
          p && p.item.question_id === key ? { ...p, text, doc: parseQuestionDoc(text) } : p,
        );
        setEditing(false);
        refreshInbox();
        setNotice("已保存修改");
      } catch (e) {
        setEditErr(String(e));
      } finally {
        setSaving(false);
      }
    },
    [preview, refreshInbox],
  );

  // 导入进行中给出提示（成果先进队列，导入结束后确认）
  const importBusy = job.running;

  // v0.27.2：与题库管理统一的圆角卡片（外栏背景 + 3px 留白）
  return (
    <div className="flex-1 min-w-0 h-full bg-stone-50 p-[3px] flex flex-col">
      <div className="flex-1 min-h-0 rounded-2xl border border-stone-200/80 bg-white shadow-sm overflow-hidden flex flex-col">
        <div className="flex items-center gap-2 px-3 pt-2.5 pb-2 border-b border-stone-100 shrink-0 flex-wrap">
          <span className="text-sm font-medium">待确认队列（{inbox.length}）</span>
          <input
            type="checkbox"
            checked={allChecked}
            onChange={toggleAll}
            disabled={inbox.length === 0}
            title="全选 / 取消全选（仅当前队列中的题目）"
            className="accent-blue-600"
          />
          <button
            onClick={clearChecked}
            disabled={checkedRefs.length === 0}
            title="清除当前所有勾选（只清选择，不动队列）"
            className="px-2 py-1 rounded border border-stone-300 text-xs text-stone-600 hover:bg-stone-100 disabled:opacity-40 disabled:hover:bg-transparent"
          >
            清除
          </button>
          <button
            onClick={acceptChecked}
            disabled={checkedRefs.length === 0}
            title="把勾选的所有题目批量收入题库"
            className="px-2.5 py-1 rounded bg-blue-600 text-white text-xs hover:bg-blue-700 disabled:opacity-40 disabled:hover:bg-blue-600"
          >
            ✓ 收入所选（{checkedRefs.length}）
          </button>
          <button
            onClick={requestDiscardChecked}
            disabled={checkedRefs.length === 0}
            title="把勾选的所有题目批量删除（不可恢复）"
            className="px-2.5 py-1 rounded border border-red-300 text-red-600 text-xs hover:bg-red-50 disabled:opacity-40"
          >
            删除所选（{checkedRefs.length}）
          </button>
          {notice && <span className="text-xs text-emerald-600">{notice}</span>}
          <button
            onClick={startSimCheck}
            disabled={simRunning || inbox.length === 0}
            title="为队列中每道题计算与题库现有题目的相似度（调用 embedding 接口，后台运行不影响其他操作）"
            className="px-2.5 py-1 rounded border border-stone-300 text-xs text-stone-600 hover:bg-stone-100 disabled:opacity-40"
          >
            {simRunning ? "检测中…" : "检测相似度"}
          </button>
          {simRunning && simProg && (
            <span className="text-xs text-stone-400">
              {simProg.done}/{simProg.total}
            </span>
          )}
          {/* v0.23.0 排序：按导入时间 / 相似度 / 来源，方向一键切换 */}
          <label className="flex items-center gap-1 text-xs text-stone-500 shrink-0">
            排序
            <select
              value={sortKey}
              onChange={(e) => setSortKey(e.target.value as "time" | "similarity" | "source")}
              className="px-1.5 py-1 border border-stone-300 rounded text-xs bg-white"
            >
              <option value="time">导入时间</option>
              <option value="similarity">相似度</option>
              <option value="source">来源</option>
            </select>
            <button
              onClick={() => setSortDir((d) => (d === 1 ? -1 : 1))}
              title={sortDir === 1 ? "当前升序，点击切降序" : "当前降序，点击切升序"}
              className="px-1.5 py-1 rounded border border-stone-300 text-xs text-stone-600 hover:bg-stone-100"
            >
              {sortDir === 1 ? "↑" : "↓"}
            </button>
          </label>
          {simError && <span className="text-xs text-red-500">{simError}</span>}
          {importBusy && (
            <span className="text-xs text-blue-500">导入进行中：新题目完成后自动进入本队列</span>
          )}
          {Object.keys(sims).length > 0 && !simRunning && (
            <span className="text-[11px] text-stone-400 ml-auto">
              红色 ≥80% 疑似重复，琥珀 ≥60% 可能相关
            </span>
          )}
        </div>
        <div className="flex flex-1 min-h-0 overflow-hidden">
          <div className="flex-1 overflow-y-auto pb-3">
            {inbox.length === 0 && (
              <div className="p-8 text-sm text-stone-400 text-center">
                队列为空：到左栏「导入题目」模块导入新题目
              </div>
            )}
            {visibleInbox.slice(0, renderLimit).map((item) => {
              const key = `${item.batch}/${item.question_id}`;
              const lv = leaving.has(key);
              return (
                <div
                  key={key}
                  className="mx-3 mt-2.5 first:mt-3 overflow-hidden transition-all duration-300 ease-in-out"
                  style={{
                    maxHeight: lv ? 0 : 420,
                    opacity: lv ? 0 : 1,
                    marginTop: lv ? 0 : undefined,
                    pointerEvents: lv ? "none" : undefined,
                    transform: lv ? "translateX(32px)" : "none",
                  }}
                >
                  <InboxRow
                    item={item}
                    sim={sims[key]}
                    checked={checked.has(key)}
                    onToggle={toggle}
                    onAccept={accept}
                    onDiscard={discard}
                    onPreview={previewItem}
                  />
                </div>
              );
            })}
            {/* 增量渲染哨兵：进入视口前 400px 就触发追加（renderLimit < 总数时才渲染） */}
            {renderLimit < visibleInbox.length && (
              <div ref={sentinelRef} className="h-px mx-3" />
            )}
          </div>
          {/* v0.22.0 纵向分割线：左右拖动调节队列 / 预览栏宽度（记忆在 qv.inboxPw） */}
          {preview && (
            <div
              onMouseDown={startPwResize}
              title="左右拖动：调节预览栏宽度"
              className="w-1.5 shrink-0 cursor-col-resize group flex items-center justify-center hover:bg-blue-50 active:bg-blue-100"
            >
              <div className="h-12 w-1 rounded-full bg-stone-300 group-hover:bg-blue-400" />
            </div>
          )}
          {preview && (
            <div data-preview-pane style={{ width: pw }} className="border-l border-stone-200 bg-stone-50 flex flex-col shrink-0">
              {/* 上栏：新导入的题（栏内滚动） */}
              <div className="px-3 pt-2 pb-1.5 border-b border-stone-100 flex items-center gap-2 shrink-0">
                <span className="text-xs font-medium text-stone-500">新导入的题</span>
                {preview.item.source && (
                  <span className="text-[11px] text-stone-400 truncate">
                    {preview.item.source}
                    {preview.item.source_detail ? ` · ${preview.item.source_detail}` : ""}
                  </span>
                )}
                {/* v0.40.9 预览栏编辑：与题库编辑器同一组件（表单 frontmatter + 高亮正文），
                    保存/取消在编辑器底部按钮 */}
                {preview.doc && !editing && (
                  <button
                    onClick={startEdit}
                    title="编辑本题（与题库单个题目编辑相同的界面）"
                    className="px-2 py-0.5 rounded border border-stone-300 text-xs text-stone-600 hover:bg-stone-100 flex items-center gap-1"
                  >
                    <IconEdit className="w-3.5 h-3.5" />
                    编辑
                  </button>
                )}
                <button
                  onClick={() => setPreview(null)}
                  title="关闭预览"
                  className="ml-auto w-6 h-6 grid place-items-center rounded text-stone-400 hover:text-stone-600 hover:bg-stone-200/70 shrink-0"
                >
                  <IconX className="w-3.5 h-3.5" />
                </button>
              </div>
              {/* 题目本体：与题库详情一致——徽章栏 + 题干/答案分段（不再是原始 frontmatter 文本）；
                  编辑态换成与题库管理同一套 QuestionEditor（表单 frontmatter + 高亮正文） */}
              {editing && preview.doc ? (
                <div className="flex-1 min-h-0 flex flex-col min-w-0">
                  <QuestionEditor
                    title="编辑题目"
                    initial={preview.doc}
                    chapters={chapters}
                    qtypes={qtypes}
                    saving={saving}
                    inboxRef={{ batch: preview.item.batch, questionId: preview.item.question_id }}
                    onSave={(doc, images) => void saveEdit(doc, images)}
                    onClose={() => {
                      setEditing(false);
                      setEditErr(null);
                    }}
                  />
                  {editErr && (
                    <div className="flex-none px-3 py-2 border-t border-red-100 bg-red-50 text-xs text-red-500 whitespace-pre-wrap">
                      保存失败：{editErr}
                    </div>
                  )}
                </div>
              ) : preview.doc ? (
                (() => {
                  const m = preview.doc!.meta;
                  const { stem, answer } = splitStemAnswer(preview.doc!.body);
                  return (
                    <>
                      <div className="flex-none px-3 pt-2 pb-1.5 flex flex-wrap items-center gap-1.5 text-[11px] border-b border-stone-100">
                        {m.type && (
                          <span className="px-1.5 py-0.5 rounded bg-stone-200/80 text-stone-700">{m.type}</span>
                        )}
                        {m.chapter && (
                          <span className="px-1.5 py-0.5 rounded bg-blue-50 text-blue-700 border border-blue-100">
                            {m.chapter}
                          </span>
                        )}
                        {m.difficulty != null && (
                          <span
                            className="px-1.5 py-0.5 rounded bg-amber-50 text-amber-500 border border-amber-100"
                            title={`难度 ${m.difficulty}/5`}
                          >
                            {"★".repeat(m.difficulty)}
                            <span className="text-amber-200">{"★".repeat(5 - m.difficulty)}</span>
                          </span>
                        )}
                        {m.score != null && (
                          <span className="px-1.5 py-0.5 rounded bg-emerald-50 text-emerald-700 border border-emerald-100">
                            {m.score} 分
                          </span>
                        )}
                        {m.source && (
                          <span
                            className="px-1.5 py-0.5 rounded bg-stone-100 text-stone-600 max-w-48 truncate"
                            title={m.source_detail ? `${m.source} · ${m.source_detail}` : m.source}
                          >
                            {m.source}
                            {m.source_detail ? ` · ${m.source_detail}` : ""}
                          </span>
                        )}
                        {m.answer_ai_generated && (
                          <span
                            className="px-1.5 py-0.5 rounded bg-purple-50 text-purple-700 border border-purple-100"
                            title="参考答案由 AI 生成，请人工核验"
                          >
                            AI 答案
                          </span>
                        )}
                        {(m.knowledge ?? []).map((k) => (
                          <span key={k} className="px-1.5 py-0.5 rounded border border-stone-200 text-stone-500 bg-white">
                            {k}
                          </span>
                        ))}
                      </div>
                      {answer === null ? (
                        <div className="flex-1 min-h-0 overflow-y-auto px-3 py-2 text-sm qv-md-lite">
                          {/* v0.40.4 待入库预览显示真图（按 batch+题目目录读） */}
                          <Markdown
                            body={preview.doc!.body}
                            lite
                            inboxRef={{ batch: preview.item.batch, questionId: preview.item.question_id }}
                          />
                        </div>
                      ) : (
                        <>
                          {/* 题干区（超高时自身滚动） */}
                          <div className="flex-none max-h-[42%] overflow-y-auto px-3 pt-2 pb-1.5 text-sm qv-md-lite">
                            <Markdown
                              body={stem}
                              lite
                              inboxRef={{ batch: preview.item.batch, questionId: preview.item.question_id }}
                            />
                          </div>
                          {/* 发丝分割线 +「答 案」锚点（与题目详情同款） */}
                          <div className="flex-none flex items-center gap-3 px-3">
                            <span className="h-px flex-1 bg-stone-200/90" />
                            <span className="text-[11px] font-medium tracking-[0.2em] text-stone-400 select-none">
                              答 案
                            </span>
                            <span className="h-px flex-1 bg-stone-200/90" />
                          </div>
                          {/* 答案区：独立滚屏（内容与题目详情一致） */}
                          <div className="flex-1 min-h-0 overflow-y-auto px-3 py-2 text-sm qv-md-lite">
                            <Markdown
                              body={answer.replace(/^##\s*答案\s*$/m, "")}
                              lite
                              inboxRef={{ batch: preview.item.batch, questionId: preview.item.question_id }}
                            />
                          </div>
                        </>
                      )}
                    </>
                  );
                })()
              ) : (
                <div className="flex-1 min-h-0 overflow-y-auto px-3 py-2 text-sm text-stone-400">{preview.text}</div>
              )}
              {/* 高度拖拽条：上下拖动调节下栏相似题列表高度（记忆在 qv.inboxSimH） */}
              <div
                onMouseDown={startSimResize}
                title="上下拖动：调节相似题列表高度"
                className="h-2 shrink-0 cursor-row-resize group flex items-center justify-center hover:bg-blue-50 active:bg-blue-100"
              >
                <div className="w-10 h-1 rounded-full bg-stone-300 group-hover:bg-blue-400" />
              </div>
              {/* 下栏：与题库相似的题（一一列出，只显示题干，栏内滚轮翻页，高度可调） */}
              <div data-sim-pane className="shrink-0 flex flex-col overflow-hidden" style={{ height: simH }}>
                <div className="px-3 pt-2 pb-1.5 text-xs font-medium text-amber-600 border-b border-stone-100 shrink-0">
                  与题库相似的题
                  {preview.similar ? `（${preview.similar.length} 道，按相似度排序）` : "（计算中…）"}
                </div>
                <div className="flex-1 min-h-0 overflow-y-auto px-3 py-2 space-y-2.5">
                  {preview.similar === null && (
                    <div className="text-xs text-stone-400">正在计算相似题（调用 embedding 接口）…</div>
                  )}
                  {preview.similarError && (
                    <div className="text-xs text-amber-600">相似题计算不可用：{preview.similarError}</div>
                  )}
                  {preview.similar && preview.similar.length === 0 && !preview.similarError && (
                    <div className="text-xs text-stone-400">未发现明显相似的题目</div>
                  )}
                  {preview.similar?.map(({ hit, rec }) => {
                    const verdict = judged[hit.id];
                    return (
                    <div key={hit.id} className="rounded-lg border border-stone-200 bg-white p-2.5">
                      <div className="flex items-center gap-2 text-xs mb-1">
                        <span
                          className={`font-medium shrink-0 ${
                            hit.score >= 0.8
                              ? "text-red-500"
                              : hit.score >= 0.6
                                ? "text-amber-500"
                                : "text-stone-400"
                          }`}
                        >
                          {(hit.score * 100).toFixed(1)}%
                        </span>
                        <span className="px-1.5 py-0.5 rounded bg-stone-100 text-stone-500 shrink-0">
                          {{ same: "相同", variant: "变体", partial: "部分重合", related: "相关", different: "不同" }[hit.relation ?? "related"]}
                        </span>
                        {rec?.doc.meta.chapter && (
                          <span className="text-blue-600 truncate max-w-52">{rec.doc.meta.chapter}</span>
                        )}
                        {rec?.doc.meta.type && (
                          <span className="px-1.5 py-0.5 rounded bg-stone-100 text-stone-600 shrink-0">
                            {rec.doc.meta.type}
                          </span>
                        )}
                        {/* v0.38.8 每行列出唯一编号（悬停看完整 id，便于回溯定位源文件）与难度 */}
                        {rec && (
                          <Qid id={hit.id} className="text-[10px] text-stone-400 shrink-0" />
                        )}
                        {rec?.doc.meta.difficulty != null && (
                          <span className="text-amber-500 shrink-0" title={`难度 ${rec.doc.meta.difficulty}/5`}>
                            {"★".repeat(rec.doc.meta.difficulty)}
                            <span className="text-amber-200">{"★".repeat(5 - rec.doc.meta.difficulty)}</span>
                          </span>
                        )}
                        {!rec && <span className="text-stone-400">（该题已不存在或加载失败）</span>}
                      </div>
                      <div className="flex items-center gap-2 text-[11px] text-stone-400 mb-1">
                        <button
                          className="px-2 py-1 rounded border border-stone-200 hover:bg-stone-50 disabled:opacity-50"
                          disabled={judging !== null}
                          onClick={async () => {
                            setJudging(hit.id);
                            try {
                              const result = await api.judgeInboxSimilarity(
                                preview.item.batch,
                                preview.item.question_id,
                                hit.id,
                              );
                              setJudged((d) => ({ ...d, [hit.id]: result }));
                            } catch (e) {
                              setJudged((d) => ({ ...d, [hit.id]: { error: String(e) } }));
                            } finally {
                              setJudging(null);
                            }
                          }}
                        >
                          {judging === hit.id ? "终审中…" : "LLM 终审"}
                        </button>
                        {verdict && ("error" in verdict
                          ? <span className="text-red-500">{verdict.error}</span>
                          : <span>终审：{{ same: "同题", variant: "变体", partial: "部分重合", related: "相关", different: "不同" }[verdict.relation] ?? verdict.relation}（置信度 {Math.round(verdict.confidence * 100)}%）</span>)}
                      </div>
                      {rec && (
                        <div className="text-sm qv-md-lite">
                          <Markdown body={stemOf(rec.doc.body)} lite questionId={rec.doc.meta.id ?? null} />
                        </div>
                      )}
                    </div>
                    );
                  })}
                </div>
              </div>
            </div>
          )}
        </div>
      </div>
      {confirmDel && (
        <ConfirmDialog
          title="删除确认"
          message={`将删除${confirmDel.label}，原始转写不可恢复。`}
          confirmText="删除"
          danger
          onConfirm={doConfirmedDiscard}
          onCancel={() => setConfirmDel(null)}
        />
      )}
    </div>
  );
}
