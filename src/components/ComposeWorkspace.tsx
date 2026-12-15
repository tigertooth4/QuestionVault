import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode, type UIEvent } from "react";
import {
  api,
  type ComposedQuestion,
  type ExamSpec,
  type KnowledgeTag,
  type QuestionDoc,
  type QuestionSummary,
  type VaultStats,
} from "../lib/api";
import { buildChapterTree, collectSubtreePaths, type ChapterNode } from "../lib/chapterTree";
import { beginDrag, dragClickSuppressed, ensureDragListeners, getDragPayload, onDragEvent } from "../lib/dndBus";
import Markdown from "./Markdown";
import DraggableModal from "./DraggableModal";
import QuestionEditor from "./QuestionEditor";
import { FolderIcon } from "./Sidebar";
import { IconEdit, IconExpandAll, IconCollapseAll, IconRefresh, IconSparkles, IconTrash } from "./icons";
import Qid from "./Qid";

/** 候选池每批渲染的行数：滚动到底部再追加，避免一次挂载上千行 KaTeX（v0.28.1 切模块卡顿修复）。 */
const POOL_PAGE = 60;

/** 难度星标（v0.28.2，与题库列表同款：实心 ★ + 灰色补齐）。 */
function DifficultyStars({ d }: { d: number }) {
  return (
    <span className="text-xs text-amber-500 shrink-0" title={`难度 ${d}`}>
      {"★".repeat(d)}
      <span className="text-stone-200">{"★".repeat(5 - d)}</span>
    </span>
  );
}

/**
 * 组卷工作台（v0.28.0）：先按章节目录圈定范围，再在范围内随机抽题 / 单题挑选，
 * 右栏试卷面板支持拖动排序、换一题、编辑、保存为试卷。
 * 三栏布局与题库管理一致：左 = 范围树 + 过滤条，中 = 候选题池，右 = 已选试卷。
 */
export default function ComposeWorkspace({
  stats,
  onChanged,
  onSaved,
  editTarget,
}: {
  stats: VaultStats;
  /** 题目等变更后通知父级刷新统计 */
  onChanged: () => void;
  /** v0.29.0 保存试卷成功后通知父级：刷新试卷列表并切到「试卷管理」 */
  onSaved?: () => void;
  /** v0.30.6 「继续加题」目标卷：token 变化时把该卷题目载入右栏试卷面板（编辑模式） */
  editTarget?: { exam: ExamSpec; token: number } | null;
}) {
  // ---------- 三栏宽度 + 左栏上下分栏（v0.29.0 均可拖拽调整，记忆在 localStorage） ----------
  const loadNum = (key: string, def: number, min: number, max: number) => {
    const v = Number(localStorage.getItem(key));
    return Number.isFinite(v) && v >= min && v <= max ? v : def;
  };
  const [leftW, setLeftW] = useState(() => loadNum("qv.composeLeftW", 240, 180, 440));
  const [rightW, setRightW] = useState(() => loadNum("qv.composeRightW", 380, 280, 680));
  /** 左栏内范围树区域高度（px）；筛选区自动占满剩余 */
  const [treeH, setTreeH] = useState(() => Number(localStorage.getItem("qv.composeTreeH")) || 280);
  const leftRef = useRef<HTMLDivElement>(null);
  /** v0.47.4：拖动期间直写 DOM，rAF 合并连续 pointermove；抬起时才提交 React 状态。 */
  const treePaneRef = useRef<HTMLDivElement | null>(null);
  const rightPaneRef = useRef<HTMLDivElement | null>(null);

  /** 竖向分隔条拖拽（左/右栏宽）：与题库管理同一交互——隐形热区，悬停出细蓝线。
      v0.47.4：拖动过程只更新对应栏的 DOM 宽度；React 状态与 localStorage 在抬起时一次提交。 */
  const startColResize = (which: "left" | "right") => (e: React.PointerEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const startW = which === "left" ? leftW : rightW;
    const [min, max] = which === "left" ? [180, 440] : [280, 680];
    const key = which === "left" ? "qv.composeLeftW" : "qv.composeRightW";
    const pane = which === "left" ? leftRef.current : rightPaneRef.current;
    let lastW = startW;
    let raf = 0;
    const paint = () => {
      raf = 0;
      if (pane) pane.style.width = `${lastW}px`;
    };
    const onMove = (ev: PointerEvent) => {
      // v0.29.1：右栏锚定右边缘，鼠标左移 = 变宽，方向与左栏相反（之前写反了）
      const delta = which === "left" ? ev.clientX - startX : startX - ev.clientX;
      lastW = Math.min(max, Math.max(min, startW + delta));
      if (!raf) raf = requestAnimationFrame(paint);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      if (raf) cancelAnimationFrame(raf);
      if (pane) pane.style.width = `${lastW}px`;
      if (which === "left") setLeftW(lastW);
      else setRightW(lastW);
      localStorage.setItem(key, String(lastW));
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  /** 横向手柄拖拽（左栏内：范围树高度 vs 筛选区）。
      v0.47.4：拖动期间直改高度，避免左栏整棵 React 树随 pointermove 重渲染。 */
  const startRowResize = (e: React.PointerEvent) => {
    e.preventDefault();
    const startY = e.clientY;
    const startH = treeH;
    let lastH = startH;
    let raf = 0;
    const paint = () => {
      raf = 0;
      if (treePaneRef.current) treePaneRef.current.style.height = `${lastH}px`;
    };
    const onMove = (ev: PointerEvent) => {
      const box = leftRef.current?.getBoundingClientRect();
      const maxH = box ? box.height - 140 : 600; // 筛选区最少留 140px
      lastH = Math.min(Math.max(120, maxH), Math.max(120, startH + (ev.clientY - startY)));
      if (!raf) raf = requestAnimationFrame(paint);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      if (raf) cancelAnimationFrame(raf);
      if (treePaneRef.current) treePaneRef.current.style.height = `${lastH}px`;
      setTreeH(lastH);
      localStorage.setItem("qv.composeTreeH", String(lastH));
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  /** 竖向拖拽条：视觉 1px 发丝线；触屏热区扩到 44pt + 可见抓手胶囊（与题库管理同风格）。 */
  const colHandle = (which: "left" | "right", title: string) => (
    <div className="w-[3px] pointer-coarse:w-2 shrink-0 relative">
      <div
        onPointerDown={startColResize(which)}
        title={title}
        style={{ touchAction: "none" }}
        className="group absolute inset-y-0 -inset-x-1 pointer-coarse:-inset-x-[18px] cursor-col-resize"
      >
        <div className="absolute inset-y-0 left-1/2 -translate-x-1/2 w-px bg-stone-200/90 group-hover:bg-blue-400/80 group-active:bg-blue-500 transition-colors" />
        <div className="hidden pointer-coarse:block absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 w-1 h-10 rounded-full bg-stone-300 group-active:bg-blue-500" />
      </div>
    </div>
  );
  // ---------- 左栏：范围（章节多选 = 该节点及其全部下级）+ 过滤条 ----------
  const [scope, setScope] = useState<string[]>([]);
  const [qtype, setQtype] = useState<string | null>(null);
  const [difficulty, setDifficulty] = useState<number | null>(null);
  const [knowledge, setKnowledge] = useState<string | null>(null);
  const [tags, setTags] = useState<KnowledgeTag[]>([]);
  useEffect(() => {
    api.knowledgeTags().then(setTags).catch(() => {});
  }, [stats?.question_count]);
  const [collapsed, setCollapsed] = useState<Set<string>>(() => {
    try {
      return new Set(JSON.parse(localStorage.getItem("qv.composeCollapsed") ?? "[]"));
    } catch {
      return new Set();
    }
  });
  const toggleCollapse = (full: string) =>
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(full)) next.delete(full);
      else next.add(full);
      localStorage.setItem("qv.composeCollapsed", JSON.stringify([...next]));
      return next;
    });
  const tree = useMemo(() => buildChapterTree(stats.chapters, true), [stats.chapters]);
  const selected = useMemo(() => new Set(scope), [scope]);
  const toggleNode = (node: ChapterNode) => {
    const subtree = collectSubtreePaths(node);
    const allIn = subtree.every((f) => selected.has(f));
    setScope(allIn ? scope.filter((f) => !subtree.includes(f)) : [...new Set([...scope, ...subtree])]);
  };

  // ---------- 左栏筛选：来源（v0.29.0 两级：大类 → 具体书/习题集）/ 有无答案 ----------
  const [filterSource, setFilterSource] = useState<string | null>(null);
  const [filterSourceDetail, setFilterSourceDetail] = useState<string | null>(null);
  const [filterHasAnswer, setFilterHasAnswer] = useState<boolean | null>(null);
  /** v0.40.6 有图/无图筛选（与题库管理的「图片」筛选同语义） */
  const [filterHasImages, setFilterHasImages] = useState<boolean | null>(null);
  /** 大类选中的来源下可选的细分（书/习题集等）；未选大类或大类无细分时为 null */
  const sourceDetails = useMemo(() => {
    if (filterSource === null || filterSource === "") return null;
    const cat = stats.sources.find((s) => s.source === filterSource);
    return cat && cat.details.length > 0 ? cat.details : null;
  }, [stats.sources, filterSource]);

  // ---------- 中栏：排序（v0.28.2） ----------
  const [sortKey, setSortKey] = useState<"updated" | "created" | "difficulty" | "source">("updated");
  const [sortDir, setSortDir] = useState<"asc" | "desc">("desc");
  /** 候选题池点击展开的题目 id（同时只展开一道） */
  const [expandedId, setExpandedId] = useState<string | null>(null);
  /** v0.29.1 试卷面板同样支持点击展开全文（同时只展开一道） */
  const [expandedPaperId, setExpandedPaperId] = useState<string | null>(null);

  // ---------- 中栏：候选题池（范围内 + 过滤条 + 全文检索，随范围变化即时刷新） ----------
  const [candidates, setCandidates] = useState<QuestionSummary[]>([]);
  /** v0.42.4 候选池真实总数（后端 COUNT，不受列表 limit: 1000 截断） */
  const [poolTotal, setPoolTotal] = useState<number | null>(null);
  const [poolLoading, setPoolLoading] = useState(false);
  /** v0.42.4 候选池全文检索（中文/公式/LaTeX/题号），250ms 防抖增量搜索（与题库管理一致） */
  const [poolQuery, setPoolQuery] = useState("");
  const [poolQueryDeb, setPoolQueryDeb] = useState("");
  const poolDebounce = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    if (poolDebounce.current) clearTimeout(poolDebounce.current);
    poolDebounce.current = setTimeout(() => setPoolQueryDeb(poolQuery), 250);
    return () => {
      if (poolDebounce.current) clearTimeout(poolDebounce.current);
    };
  }, [poolQuery]);
  const loadCandidates = useCallback(async () => {
    setPoolLoading(true);
    try {
      const base = {
        chapters: scope,
        qtype,
        difficulty_min: difficulty,
        difficulty_max: difficulty,
        knowledge: knowledge ? [knowledge] : [],
        source_sel: filterSource != null ? [{ source: filterSource, detail: filterSourceDetail }] : [],
        has_answer: filterHasAnswer,
        has_images: filterHasImages,
        sort: sortKey,
        sort_asc: sortDir === "asc",
      };
      const [list, total] = await Promise.all([
        api.search(poolQueryDeb, { ...base, limit: 1000 }),
        api.searchCount(poolQueryDeb, base),
      ]);
      setCandidates(list);
      setPoolTotal(total);
    } catch (e) {
      alert(String(e));
    } finally {
      setPoolLoading(false);
    }
  // v0.47.3：同步或助手批量写入会改变索引题数；常驻工作台也要重取候选池，
  // 否则题库管理已显示新总数，这里仍停留在此前挂载时的旧计数。
  }, [stats.question_count, scope, qtype, difficulty, knowledge, filterSource, filterSourceDetail, filterHasAnswer, filterHasImages, sortKey, sortDir, poolQueryDeb]);
  useEffect(() => {
    void loadCandidates();
  }, [loadCandidates]);

  // 候选池分批渲染：范围/过滤变化时回到第一批，滚到底部再追加
  const poolRef = useRef<HTMLDivElement>(null);
  const [poolVisible, setPoolVisible] = useState(POOL_PAGE);
  useEffect(() => setPoolVisible(POOL_PAGE), [candidates]);
  const onPoolScroll = (e: UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget;
    if (el.scrollTop + el.clientHeight >= el.scrollHeight - 40) {
      setPoolVisible((v) => Math.min(v + POOL_PAGE, candidates.length));
    }
  };

  // ---------- 右栏：已选试卷（有序） ----------
  const [paper, setPaper] = useState<ComposedQuestion[]>([]);
  const [warnings, setWarnings] = useState<string[]>([]);
  const [drawing, setDrawing] = useState(false);
  const [drawN, setDrawN] = useState(10);
  const paperIds = useMemo(() => new Set(paper.map((q) => q.summary.id)), [paper]);

  const doDraw = async (count: number) => {
    setDrawing(true);
    try {
      const r = await api.examDrawScope({
        chapters: scope,
        qtype,
        difficulty,
        knowledge,
        count,
        exclude_ids: [...paperIds],
        exclude_used: false,
        seed: Date.now() % 2147483647,
      });
      setWarnings(r.warnings);
      setPaper((prev) => [...prev, ...r.questions.filter((q) => !prev.some((p) => p.summary.id === q.summary.id))]);
    } catch (e) {
      alert(String(e));
    } finally {
      setDrawing(false);
    }
  };

  /** 换一题：同范围同过滤，排除整卷（含被换题），抽 1 道替换原位置 */
  const redrawAt = async (index: number) => {
    setDrawing(true);
    try {
      const r = await api.examDrawScope({
        chapters: scope,
        qtype,
        difficulty,
        knowledge,
        count: 1,
        exclude_ids: paper.map((q) => q.summary.id),
        exclude_used: false,
        seed: Date.now() % 2147483647,
      });
      if (r.questions.length === 0) {
        setWarnings(["范围内没有可换的题（已全部在卷上或被过滤）"]);
        return;
      }
      setWarnings([]);
      setPaper((prev) => prev.map((q, i) => (i === index ? r.questions[0] : q)));
    } catch (e) {
      alert(String(e));
    } finally {
      setDrawing(false);
    }
  };

  const addOne = (s: QuestionSummary) => {
    if (paperIds.has(s.id)) return;
    setPaper((prev) => [...prev, { summary: s, score: s.score }]);
  };

  // ---------- 相似题挑选（v0.38.9）：对试卷中某题选出相似题，可多选加入 ----------
  const [simFor, setSimFor] = useState<{ index: number; id: string } | null>(null);
  const [simCands, setSimCands] = useState<QuestionSummary[]>([]);
  const [simChecked, setSimChecked] = useState<Set<string>>(new Set());
  const [simLoading, setSimLoading] = useState(false);
  const openSim = async (index: number, id: string) => {
    setSimFor({ index, id });
    setSimCands([]);
    setSimChecked(new Set());
    setSimLoading(true);
    try {
      const hits = await api.similarQuestions(id, 8);
      const found: QuestionSummary[] = [];
      for (const h of hits) {
        if (h.id === id || paperIds.has(h.id)) continue; // 排除自身与已在卷
        const rec = await api.getQuestion(h.id);
        if (!rec) continue;
        const m = rec.doc.meta;
        const body = rec.doc.body;
        const ansIdx = body.indexOf("\n## 答案");
        found.push({
          id: h.id,
          relpath: rec.relpath,
          qtype: m.type ?? null,
          chapter: m.chapter ?? null,
          difficulty: m.difficulty ?? null,
          score: m.score ?? null,
          source: m.source ?? null,
          source_detail: m.source_detail ?? null,
          snippet: "",
          body: ansIdx >= 0 ? body.slice(0, ansIdx) : body,
          knowledge: m.knowledge ?? [],
        });
      }
      setSimCands(found);
    } catch (e) {
      alert(String(e));
    } finally {
      setSimLoading(false);
    }
  };
  const addCheckedSim = () => {
    const picked = simCands.filter((c) => simChecked.has(c.id));
    if (!simFor) return;
    setPaper((prev) => {
      const next = [...prev];
      // 插入到本题之后，保持上下文连贯
      next.splice(simFor.index + 1, 0, ...picked.map((s) => ({ summary: s, score: s.score })));
      return next;
    });
    setSimFor(null);
  };
  const removeAt = (index: number) => setPaper((prev) => prev.filter((_, i) => i !== index));
  const moveAt = (index: number, dir: -1 | 1) =>
    setPaper((prev) => {
      const j = index + dir;
      if (j < 0 || j >= prev.length) return prev;
      const next = [...prev];
      [next[index], next[j]] = [next[j], next[index]];
      return next;
    });

  // ---------- v0.41.1 试卷面板拖拽排序：弃用 HTML5 拖放（WKWebView 不可靠且拖选文字），
  // 改走 dndBus 鼠标事件：拖动整卡，插入线指示落点，悬浮卡随鼠标 ----------
  const [paperDrag, setPaperDrag] = useState<{
    x: number;
    y: number;
    from: number;
    overIndex: number | null; // 插入到该行之前；length 表示末尾
    before: boolean;
  } | null>(null);
  /** dragfinish 里读最新落点（不能用 setState 的返回值） */
  const paperDragRef = useRef<typeof paperDrag>(null);
  paperDragRef.current = paperDrag;

  const commitPaperDrop = (from: number, overIndex: number | null) => {
    if (overIndex === null || from === overIndex || from + 1 === overIndex) return;
    setPaper((prev) => {
      const next = [...prev];
      const [moved] = next.splice(from, 1);
      const insertAt = overIndex > from ? overIndex - 1 : overIndex;
      next.splice(insertAt, 0, moved);
      return next;
    });
  };

  useEffect(() => {
    const cleanup = () => setPaperDrag(null);
    const offs = [
      onDragEvent("qv-dragbegin", cleanup),
      onDragEvent("qv-dragmove", (detail) => {
        const p = getDragPayload();
        if (!p || p.kind !== "paper" || !detail) return;
        setPaperDrag((prev) => {
          const el = document.elementFromPoint(detail.x, detail.y)?.closest?.("[data-paper-idx]") as HTMLElement | null;
          const idx = el ? Number(el.dataset.paperIdx) : null;
          let overIndex: number | null = null;
          let before = true;
          if (idx !== null && Number.isInteger(idx)) {
            const r = el!.getBoundingClientRect();
            before = detail.y < r.top + r.height / 2;
            overIndex = before ? idx : idx + 1;
          }
          return { x: detail.x, y: detail.y, from: p.from, overIndex, before };
        });
      }),
      onDragEvent("qv-dragfinish", () => {
        const d = paperDragRef.current;
        setPaperDrag(null);
        if (d) commitPaperDrop(d.from, d.overIndex);
      }),
      onDragEvent("qv-dragcancel", cleanup),
    ];
    return () => offs.forEach((off) => off());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [paper]);

  // ---------- 编辑题目（复用 QuestionEditor 弹窗） ----------
  const [editing, setEditing] = useState<{ id: string; doc: QuestionDoc } | null>(null);
  const [savingEdit, setSavingEdit] = useState(false);
  const openEdit = async (id: string) => {
    try {
      const rec = await api.getQuestion(id);
      if (rec) setEditing({ id, doc: rec.doc });
    } catch (e) {
      alert(String(e));
    }
  };
  const allChapterPaths = useMemo(() => stats.chapters.map((c) => c.chapter), [stats.chapters]);

  // ---------- 保存为试卷 ----------
  const [examName, setExamName] = useState("");
  const [saving, setSaving] = useState(false);
  /** v0.30.6 编辑模式：正在编辑的已有试卷（「继续加题」载入），保存时更新而非新建 */
  const [editExam, setEditExam] = useState<ExamSpec | null>(null);
  const [editLoading, setEditLoading] = useState(false);

  // 「继续加题」：把目标卷的题目（含本卷覆盖稿）按原顺序载入右栏试卷面板
  const editToken = editTarget?.token;
  useEffect(() => {
    if (!editTarget || editToken == null) return;
    let dead = false;
    setEditLoading(true);
    (async () => {
      const list: ComposedQuestion[] = [];
      for (const id of editTarget.exam.question_ids) {
        try {
          const r = await api.getQuestion(id);
          if (!r) continue;
          const m = r.doc.meta;
          // 本卷覆盖稿优先（与试卷管理 / 导出一致）
          const body = editTarget.exam.overrides?.[id] ?? r.doc.body;
          const summary: QuestionSummary = {
            id: m.id,
            relpath: r.relpath,
            qtype: m.type ?? null,
            chapter: m.chapter ?? null,
            difficulty: m.difficulty ?? null,
            score: m.score ?? null,
            source: m.source ?? null,
            source_detail: m.source_detail ?? null,
            snippet: body.replace(/\s+/g, " ").slice(0, 120),
            body,
            knowledge: m.knowledge ?? [],
          };
          list.push({ summary, score: m.score ?? null });
        } catch {
          /* 题目可能已删除，跳过 */
        }
      }
      if (dead) return;
      setPaper(list);
      setExamName(editTarget.exam.name);
      setWarnings([]);
      setEditExam(editTarget.exam);
      setEditLoading(false);
    })();
    return () => {
      dead = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editToken]);

  const saveExam = async () => {
    const name = examName.trim();
    if (!name) return alert("请先填写试卷名称");
    if (paper.length === 0) return alert("试卷还是空的");
    setSaving(true);
    try {
      if (editExam) {
        // 编辑模式：更新原卷。分值按原卷 scores 对齐保留（新加入的题用题目自带分值）
        const scores = paper.map((q) => {
          const idx = editExam.question_ids.indexOf(q.summary.id);
          return idx >= 0 ? (editExam.scores?.[idx] ?? "") : q.summary.score != null ? String(q.summary.score) : "";
        });
        await api.updateExam(
          editExam.id,
          name,
          paper.map((q) => q.summary.id),
          scores,
          editExam.out_dir ?? null,
          null,
          editExam.template ?? null,
        );
      } else {
        await api.createExam(
          name,
          paper.map((q) => q.summary.id),
          // v0.30.0：题目自带分值预填为卷面分值（可在试卷管理里再改、支持小题细分）
          paper.map((q) => (q.summary.score != null ? String(q.summary.score) : "")),
        );
      }
      setExamName("");
      setPaper([]);
      setWarnings([]);
      setEditExam(null);
      onChanged();
      // v0.29.0：保存成功即让「试卷管理」刷新并自动切过去——之前列表不刷新，
      // 保存后试卷从左栏清空、右栏又看不到，用户以为试卷丢了
      onSaved?.();
    } catch (e) {
      alert(String(e));
    } finally {
      setSaving(false);
    }
  };

  // 题型分布小计
  const typeCount = useMemo(() => {
    const m = new Map<string, number>();
    paper.forEach((q) => {
      const t = q.summary.qtype ?? "未标题型";
      m.set(t, (m.get(t) ?? 0) + 1);
    });
    return [...m.entries()];
  }, [paper]);

  // 一键折叠/展开全部一级目录：只要还有一个展开着，就先全部折叠（与题库侧栏同逻辑）
  const topIds = useMemo(() => tree.map((n) => n.full), [tree]);
  const allTopCollapsed = topIds.length > 0 && topIds.every((f) => collapsed.has(f));
  const toggleCollapseAll = () => {
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (allTopCollapsed) topIds.forEach((f) => next.delete(f));
      else topIds.forEach((f) => next.add(f));
      localStorage.setItem("qv.composeCollapsed", JSON.stringify([...next]));
      return next;
    });
  };

  /** 递归渲染范围树（只读 + 复选框，比题库侧栏轻量）。 */
  const renderNodes = (nodes: ChapterNode[], depth: number): ReactNode =>
    nodes.map((node) => {
      const isSel = selected.has(node.full);
      const partial = !isSel && scope.some((f) => f.startsWith(`${node.full}/`));
      const isCollapsed = collapsed.has(node.full);
      return (
        <div key={node.full}>
          <div
            className={`flex items-center gap-1 rounded-lg text-sm ${isSel ? "bg-blue-50 text-blue-700 font-medium" : "hover:bg-stone-100"}`}
            style={{ paddingLeft: `${depth * 14 + 4}px` }}
          >
            {node.children.length > 0 ? (
              <button
                onClick={() => toggleCollapse(node.full)}
                className="shrink-0 leading-none"
                title={isCollapsed ? "展开" : "折叠"}
              >
                <FolderIcon
                  open={!isCollapsed}
                  className={`w-4 h-4 ${isSel ? "text-blue-400" : "text-blue-500/60"}`}
                />
              </button>
            ) : (
              <FolderIcon open={false} className={`w-4 h-4 shrink-0 ${isSel ? "text-blue-400" : "text-blue-500/50"}`} />
            )}
            <input
              type="checkbox"
              checked={isSel}
              ref={(el) => {
                if (el) el.indeterminate = partial;
              }}
              onChange={() => toggleNode(node)}
              className="shrink-0"
              title="勾选选中该目录（含全部下级）"
            />
            <button onClick={() => toggleNode(node)} className="flex-1 text-left truncate py-1" title={node.full}>
              {node.name}
            </button>
            <span className={`text-xs pr-1 shrink-0 ${isSel ? "text-blue-400" : "text-stone-400"}`}>{node.count}</span>
          </div>
          {!isCollapsed && renderNodes(node.children, depth + 1)}
        </div>
      );
    });

  /** v0.28.2 一键重置：范围/过滤/排序/试卷全部回到初始状态。 */
  const resetAll = () => {
    if (!window.confirm("重置工作台？将清空已选目录、过滤条件、排序和右侧试卷。")) return;
    setScope([]);
    setQtype(null);
    setDifficulty(null);
    setKnowledge(null);
    setFilterSource(null);
    setFilterSourceDetail(null);
    setFilterHasAnswer(null);
    setSortKey("updated");
    setSortDir("desc");
    setExpandedId(null);
    setExpandedPaperId(null);
    setPaper([]);
    setWarnings([]);
    setExamName("");
    setEditExam(null);
  };

  const qtypeBadge = (t: string | null) => (
    <span className="inline-block px-1.5 py-0.5 rounded bg-blue-50 text-blue-500 text-[11px] align-middle shrink-0">
      {t ?? "未标题型"}
    </span>
  );

  return (
    <div className="flex-1 flex gap-0 p-[3px] min-h-0 qv-nosel">
      {/* ============ 左栏：范围（上，高度可拖）+ 过滤（下，占满剩余） ============ */}
      <div
        ref={leftRef}
        style={{ width: leftW }}
        className="shrink-0 bg-white rounded-2xl border border-stone-200/80 shadow-sm flex flex-col overflow-hidden"
      >
        <div className="flex flex-col min-h-0 flex-1">
          <div ref={treePaneRef} className="p-3 pb-0 flex flex-col min-h-0" style={{ height: treeH }}>
            <div className="flex items-center mb-1.5 shrink-0">
              <div className="text-[11px] font-medium tracking-wider text-stone-400 flex-1">
                出题范围{scope.length > 0 ? ` · 已选 ${scope.length} 个目录` : " · 全库"}
              </div>
              {topIds.length > 0 && (
                <button
                  onClick={toggleCollapseAll}
                  className="p-1 rounded border border-stone-300 hover:bg-stone-100 text-stone-500"
                  title={allTopCollapsed ? "展开全部一级目录" : "折叠全部一级目录"}
                >
                  {allTopCollapsed ? <IconExpandAll className="w-4 h-4" /> : <IconCollapseAll className="w-4 h-4" />}
                </button>
              )}
            </div>
            <div className="flex-1 min-h-0 overflow-y-auto">
              {scope.length > 0 && (
                <button
                  onClick={() => setScope([])}
                  className="block w-full text-left px-2 py-1 rounded-lg text-sm hover:bg-stone-100 text-stone-500"
                >
                  清除选择（回到全库）
                </button>
              )}
              {tree.length === 0 && <div className="px-2 py-1.5 text-xs text-stone-400">题库还没有章节</div>}
              {renderNodes(tree, 0)}
            </div>
          </div>

          {/* 上下分栏手柄：拖它调整范围树与筛选区的高度（v0.29.0） */}
          <div className="relative h-3 shrink-0">
            <div
              onPointerDown={startRowResize}
              title="拖动调整范围 / 筛选区高度"
              style={{ touchAction: "none" }}
              className="group absolute inset-x-0 -inset-y-[16px] cursor-row-resize flex items-center justify-center"
            >
              <div className="w-9 h-1 rounded-full bg-stone-300 group-hover:bg-blue-300 group-active:bg-blue-400 transition-colors" />
            </div>
          </div>

          {/* 筛选区：占满左栏剩余高度，内部滚动 */}
          <div className="flex-1 min-h-0 overflow-y-auto p-3 pt-1 space-y-3">

            {stats.qtypes.length > 0 && (
              <div>
                <div className="text-[11px] font-medium tracking-wider text-stone-400 mb-1.5">题型</div>
                <div className="flex flex-wrap gap-1">
                  {stats.qtypes.map((t) => (
                    <button
                      key={t}
                      onClick={() => setQtype(qtype === t ? null : t)}
                      className={`px-2.5 py-1 rounded-full text-xs border transition-colors ${
                        qtype === t
                          ? "bg-blue-50 text-blue-700 border-blue-200 font-medium"
                          : "border-stone-200 text-stone-500 hover:bg-stone-100 hover:text-stone-700"
                      }`}
                    >
                      {t}
                    </button>
                  ))}
                </div>
              </div>
            )}

            <div>
              <div className="text-[11px] font-medium tracking-wider text-stone-400 mb-1.5">难度</div>
              <select
                value={difficulty ?? ""}
                onChange={(e) => setDifficulty(e.target.value ? Number(e.target.value) : null)}
                className="w-full border border-stone-300 rounded px-1 py-1 text-xs"
              >
                <option value="">不限</option>
                {[1, 2, 3, 4, 5].map((d) => (
                  <option key={d} value={d}>
                    {"★".repeat(d)}
                    {"☆".repeat(5 - d)}（{d}）
                  </option>
                ))}
              </select>
            </div>

            <div>
              <div className="text-[11px] font-medium tracking-wider text-stone-400 mb-1.5">来源</div>
              <select
                value={filterSource === "" ? "__none__" : (filterSource ?? "")}
                onChange={(e) => {
                  setFilterSource(e.target.value === "" ? null : e.target.value === "__none__" ? "" : e.target.value);
                  setFilterSourceDetail(null); // 换大类时细分重置
                }}
                className="w-full border border-stone-300 rounded px-1 py-1 text-xs"
              >
                <option value="">不限</option>
                {stats.sources.map((s) => (
                  <option key={s.source} value={s.source}>
                    {s.source}（{s.count}）
                  </option>
                ))}
                <option value="__none__">（未填来源）</option>
              </select>
              {/* v0.29.0：来源细分到具体书 / 习题集（两级筛选的第二级） */}
              {sourceDetails && (
                <select
                  value={filterSourceDetail ?? ""}
                  onChange={(e) => setFilterSourceDetail(e.target.value || null)}
                  className="w-full border border-stone-300 rounded px-1 py-1 text-xs mt-1"
                  title={`${filterSource} 下的具体来源`}
                >
                  <option value="">全部（不细分）</option>
                  {sourceDetails.map((d) => (
                    <option key={d.detail} value={d.detail}>
                      {d.detail || "（未细分）"}（{d.count}）
                    </option>
                  ))}
                </select>
              )}
            </div>

            <div>
              <div className="text-[11px] font-medium tracking-wider text-stone-400 mb-1.5">答案</div>
              <select
                value={filterHasAnswer == null ? "" : filterHasAnswer ? "yes" : "no"}
                onChange={(e) => setFilterHasAnswer(e.target.value === "" ? null : e.target.value === "yes")}
                className="w-full border border-stone-300 rounded px-1 py-1 text-xs"
              >
                <option value="">不限</option>
                <option value="yes">有答案</option>
                <option value="no">无答案</option>
              </select>
            </div>

            {/* v0.40.6 图片过滤：不限 / 有图 / 无图（frontmatter has_images） */}
            <div>
              <div className="text-[11px] font-medium tracking-wider text-stone-400 mb-1.5">图片</div>
              <select
                value={filterHasImages == null ? "" : filterHasImages ? "yes" : "no"}
                onChange={(e) => setFilterHasImages(e.target.value === "" ? null : e.target.value === "yes")}
                className="w-full border border-stone-300 rounded px-1 py-1 text-xs"
              >
                <option value="">不限</option>
                <option value="yes">有图</option>
                <option value="no">无图</option>
              </select>
            </div>

            <div>
              <div className="text-[11px] font-medium tracking-wider text-stone-400 mb-1.5">知识点</div>
              <select
                value={knowledge ?? ""}
                onChange={(e) => setKnowledge(e.target.value || null)}
                className="w-full border border-stone-300 rounded px-1 py-1 text-xs"
              >
                <option value="">不限</option>
                {tags.map((t) => (
                  <option key={t.tag} value={t.tag}>
                    {t.tag}（{t.count}）
                  </option>
                ))}
              </select>
            </div>

            {/* v0.29.0：重置按钮放在筛选项最底部 */}
            <button
              onClick={resetAll}
              className="w-full px-2 py-1.5 rounded-lg border border-stone-300 text-stone-500 text-xs hover:bg-stone-100"
              title="清空已选目录、过滤条件、排序和右侧试卷，回到初始状态"
            >
              重置工作台
            </button>
          </div>
        </div>
      </div>

      {colHandle("left", "拖动调整左栏宽度")}

      {/* ============ 中栏：候选题池 ============ */}
      <div className="flex-1 min-w-0 bg-white rounded-2xl border border-stone-200/80 shadow-sm flex flex-col overflow-hidden">
        <div className="px-3 py-2 border-b border-stone-100 flex items-center gap-2">
          <span className="text-sm font-medium text-stone-700 shrink-0">
            候选题池
            {poolLoading
              ? "（加载中…）"
              : ` · ${poolTotal ?? candidates.length} 道${
                  poolTotal != null && poolTotal > candidates.length
                    ? `（显示前 ${candidates.length} 道）`
                    : ""
                }`}
          </span>
          {/* v0.42.4 候选池全文检索：与题库管理同款（中文/公式/LaTeX/题号），250ms 防抖增量搜索 */}
          <input
            value={poolQuery}
            onChange={(e) => setPoolQuery(e.target.value)}
            placeholder="全文检索（中文/公式/LaTeX/题号）"
            className="flex-1 min-w-24 max-w-72 px-2.5 py-1.5 border border-stone-200 rounded-lg text-xs bg-white shadow-sm outline-none focus:border-blue-300 focus:ring-2 focus:ring-blue-100"
          />
          <select
            value={sortKey}
            onChange={(e) => setSortKey(e.target.value as typeof sortKey)}
            className="border border-stone-300 rounded px-1 py-1 text-xs"
            title="排序方式"
          >
            <option value="updated">按更新日期</option>
            <option value="created">按导入日期</option>
            <option value="difficulty">按难度</option>
            <option value="source">按来源</option>
          </select>
          <button
            onClick={() => setSortDir(sortDir === "asc" ? "desc" : "asc")}
            className="px-1.5 py-1 rounded border border-stone-300 hover:bg-stone-100 text-stone-500 text-[11px]"
            title={sortDir === "asc" ? "当前升序，点击切降序" : "当前降序，点击切升序"}
          >
            {sortDir === "asc" ? "↑ 升序" : "↓ 降序"}
          </button>
          <span className="flex-1" />
          <input
            type="number"
            min={1}
            max={200}
            value={drawN}
            onChange={(e) => setDrawN(Math.max(1, Math.min(200, Number(e.target.value) || 1)))}
            className="w-16 border border-stone-300 rounded px-1.5 py-1 text-xs"
            title="随机抽取数量"
          />
          {/* v0.38.2：按钮图标化去文字省空间，信息并入 title；抽题中图标旋转 */}
          <button
            onClick={() => void doDraw(drawN)}
            disabled={drawing || candidates.length === 0}
            className="flex items-center px-2 py-1 rounded-lg bg-blue-600 text-white hover:bg-blue-700 disabled:opacity-40"
            title={drawing ? "抽题中…" : `随机抽 ${drawN} 道加入右侧试卷（已入卷的自动排除）`}
          >
            <IconRefresh className={`w-3.5 h-3.5 ${drawing ? "animate-spin" : ""}`} />
          </button>
        </div>
        <div ref={poolRef} onScroll={onPoolScroll} className="flex-1 overflow-y-auto">
          {candidates.length === 0 && !poolLoading && (
            <div className="px-4 py-8 text-center text-sm text-stone-400">
              {poolQueryDeb.trim() !== ""
                ? `没有匹配「${poolQueryDeb.trim()}」的题目`
                : `范围内没有题目${scope.length > 0 || qtype || difficulty || knowledge ? "（试试放宽左侧条件）" : ""}`}
            </div>
          )}
          {candidates.slice(0, poolVisible).map((q) => {
            const inPaper = paperIds.has(q.id);
            const expanded = expandedId === q.id;
            return (
              <div
                key={q.id}
                onClick={() => setExpandedId(expanded ? null : q.id)}
                title="点击展开 / 收起全文"
                className={`qv-nosel-all group px-3 py-2 border-b border-stone-100 cursor-pointer ${inPaper ? "bg-amber-50/60" : "hover:bg-stone-50"}`}
              >
                <div className="flex items-start gap-2">
                  <div className="flex-1 min-w-0">
                    <div className="flex items-center gap-1.5 mb-0.5">
                      {qtypeBadge(q.qtype)}
                      {q.difficulty != null && <DifficultyStars d={q.difficulty} />}
                      {q.chapter && <span className="text-[11px] text-stone-400 truncate">{q.chapter}</span>}
                      {q.source && <span className="text-[11px] text-stone-400 truncate">来源：{q.source}</span>}
                      {/* v0.30.3：题号（id 前 8 位）放在来源之后，悬停看完整 id，方便回溯定位 */}
                      <Qid id={q.id} className="text-[10px] text-stone-400 shrink-0" />
                    </div>
                    {expanded ? (
                      /* v0.29.0：展开只增不减——正文保留三行最小高度（不足三行的题不再变矮），
                         详细信息作为底部 frontmatter 区追加，行高只会增加 */
                      <div key="full" className="qv-expand text-sm text-stone-700">
                        <div className="min-h-[60px]">
                          {/* v0.40.4 展开全文时显示真图（收起的三行预览仍用占位） */}
                          <Markdown body={q.body} lite questionId={q.id} />
                        </div>
                        <div className="mt-1 pt-1 border-t border-dashed border-stone-100 text-[11px] text-stone-400">
                          {q.source_detail && <span>来源细分：{q.source_detail}　</span>}
                          {q.knowledge.length > 0 && <span>知识点：{q.knowledge.join("、")}</span>}
                          {!q.source_detail && q.knowledge.length === 0 && <span>（无来源细分与知识点）</span>}
                        </div>
                      </div>
                    ) : (
                      <div className="text-sm text-stone-700 line-clamp-3 min-h-[60px]">
                        <Markdown body={q.body} lite />
                      </div>
                    )}
                  </div>
                  <button
                    onClick={(e) => {
                      e.stopPropagation();
                      addOne(q);
                    }}
                    disabled={inPaper}
                    className={`shrink-0 px-2 py-1 rounded-lg text-xs border ${
                      inPaper
                        ? "border-stone-200 text-stone-300 cursor-default"
                        : "border-blue-300 text-blue-600 hover:bg-blue-50"
                    }`}
                    title={inPaper ? "已在试卷中" : "加入右侧试卷"}
                  >
                    {inPaper ? "已入卷" : "＋加入"}
                  </button>
                </div>
              </div>
            );
          })}
          {poolVisible < candidates.length && (
            <div className="px-4 py-3 text-center text-xs text-stone-400">
              向下滚动加载更多（{Math.min(poolVisible, candidates.length)}/{candidates.length}）
            </div>
          )}
        </div>
      </div>

      {colHandle("right", "拖动调整右栏宽度")}

      {/* ============ 右栏：试卷面板 ============ */}
      <div
        ref={rightPaneRef}
        style={{ width: rightW }}
        className="shrink-0 bg-white rounded-2xl border border-stone-200/80 shadow-sm flex flex-col overflow-hidden"
      >
        <div className="px-3 py-2 border-b border-stone-100">
          <div className="flex items-center gap-2">
            <span className="text-sm font-medium text-stone-700">试卷 · {paper.length} 道</span>
            {/* v0.30.6 编辑模式徽标：从试卷管理「继续加题」进来时显示，保存 = 更新原卷 */}
            {editExam && (
              <span className="px-1.5 py-0.5 rounded bg-amber-50 border border-amber-200 text-amber-700 text-[11px] shrink-0">
                正在编辑「{editExam.name}」
              </span>
            )}
            <span className="flex-1" />
            {editLoading && <span className="text-[11px] text-stone-400 shrink-0">载入试卷…</span>}
            {editExam && !editLoading && (
              <button
                onClick={() => {
                  if (window.confirm("退出编辑？右栏将清空（不会改动已保存的试卷）。")) {
                    setEditExam(null);
                    setPaper([]);
                    setExamName("");
                  }
                }}
                className="px-2 py-0.5 rounded border border-stone-300 text-stone-500 text-[11px] hover:bg-stone-100"
              >
                退出编辑
              </button>
            )}
            {paper.length > 0 && (
              <button
                onClick={() => {
                  if (window.confirm("清空当前试卷的全部题目？")) setPaper([]);
                }}
                className="px-2 py-0.5 rounded border border-stone-300 text-stone-500 text-[11px] hover:bg-stone-100"
              >
                清空
              </button>
            )}
          </div>
          {typeCount.length > 0 && (
            <div className="mt-1 text-[11px] text-stone-400">
              {typeCount.map(([t, n]) => `${t}×${n}`).join(" · ")}
            </div>
          )}
        </div>

        <div className="flex-1 overflow-y-auto">
          {paper.length === 0 && (
            <div className="px-4 py-8 text-center text-sm text-stone-400">
              试卷还是空的：
              <br />
              点中间列表的「＋加入」，或顶部「随机抽 N 道」
            </div>
          )}
          {paper.map((q, i) => {
            const paperExpanded = expandedPaperId === q.summary.id;
            return (
            <div
              key={q.summary.id}
              data-paper-idx={i}
              onPointerDown={(e) => {
                // v0.45.0：Pointer 事件（鼠标/触屏通用，dndBus 已全面切换）
                if (e.button !== 0) return;
                if ((e.target as HTMLElement).closest("input, button, a")) return;
                ensureDragListeners();
                // v0.41.1：拖动排序整卡走指针事件总线（HTML5 拖放在 WKWebView 不可靠）
                beginDrag(e, {
                  kind: "paper",
                  from: i,
                  preview: q.summary.body.replace(/\s+/g, " ").slice(0, 140),
                });
              }}
              className={`group px-3 py-2 border-b border-stone-100 ${
                paperDrag && paperDrag.from === i ? "opacity-40" : "hover:bg-stone-50"
              } ${paperDrag?.overIndex === i && paperDrag.before ? "border-t-2 border-t-blue-400" : ""} ${
                paperDrag?.overIndex === i + 1 && !paperDrag.before && i + 1 < paper.length
                  ? "border-b-2 border-b-blue-400"
                  : ""
              }`}
            >
              <div className="flex items-center gap-1.5 mb-0.5">
                <span className="text-[11px] text-stone-400 shrink-0 w-6">#{i + 1}</span>
                {/* v0.30.2：题号（id 前 8 位）常显，悬停看完整 id，方便回溯定位 */}
                <Qid id={q.summary.id} className="text-[10px] text-stone-400 shrink-0" />
                {qtypeBadge(q.summary.qtype)}
                {q.summary.difficulty != null && <DifficultyStars d={q.summary.difficulty} />}
                <span className="flex-1" />
                <button onClick={() => moveAt(i, -1)} disabled={i === 0} className="text-stone-300 hover:text-stone-600 disabled:opacity-30 text-[11px]" title="上移">
                  ▲
                </button>
                <button onClick={() => moveAt(i, 1)} disabled={i === paper.length - 1} className="text-stone-300 hover:text-stone-600 disabled:opacity-30 text-[11px]" title="下移">
                  ▼
                </button>
                <button
                  onClick={() => void redrawAt(i)}
                  disabled={drawing}
                  className="text-stone-300 hover:text-blue-600 disabled:opacity-30"
                  title="换一题：同范围随机换一道"
                >
                  <IconRefresh className="w-3.5 h-3.5" />
                </button>
                {/* v0.38.9：相似题挑选——选出与本题相似的题，可多选加入试卷 */}
                <button
                  onClick={() => void openSim(i, q.summary.id)}
                  disabled={simLoading}
                  className="text-stone-300 hover:text-violet-500 disabled:opacity-30"
                  title="相似题：挑选与本题相似的题目加入试卷"
                >
                  <IconSparkles className="w-3.5 h-3.5" />
                </button>
                <button onClick={() => void openEdit(q.summary.id)} className="text-stone-300 hover:text-stone-600" title="编辑题目">
                  <IconEdit className="w-3.5 h-3.5" />
                </button>
                <button onClick={() => removeAt(i)} className="text-stone-300 hover:text-red-500" title="从试卷移除">
                  <IconTrash className="w-3.5 h-3.5" />
                </button>
              </div>
              {/* v0.29.1：与候选池一致——正文至少三行，点击展开完整题干 + 底部 frontmatter 区 */}
              {paperExpanded ? (
                <div
                  className="qv-expand text-sm text-stone-700"
                  onClick={() => {
                    if (dragClickSuppressed()) return; // v0.41.1：拖拽结束补发的幽灵点击
                    setExpandedPaperId(null);
                  }}
                  title="点击收起"
                >
                  <div className="min-h-[60px]">
                    {/* v0.40.4 展开全文时显示真图（收起的三行预览仍用占位） */}
                    <Markdown body={q.summary.body} lite questionId={q.summary.id} />
                  </div>
                  <div className="mt-1 pt-1 border-t border-dashed border-stone-100 text-[11px] text-stone-400">
                    {q.summary.source_detail && <span>来源细分：{q.summary.source_detail}　</span>}
                    {q.summary.knowledge.length > 0 && <span>知识点：{q.summary.knowledge.join("、")}</span>}
                    {!q.summary.source_detail && q.summary.knowledge.length === 0 && (
                      <span>（无来源细分与知识点）</span>
                    )}
                  </div>
                </div>
              ) : (
                <div
                  onClick={() => {
                    if (dragClickSuppressed()) return; // v0.41.1：拖拽结束补发的幽灵点击
                    setExpandedPaperId(q.summary.id);
                  }}
                  title="点击展开全文"
                  className="text-sm text-stone-700 line-clamp-3 min-h-[60px] cursor-pointer"
                >
                  <Markdown body={q.summary.body} lite />
                </div>
              )}
            </div>
            );
          })}
        </div>

        {warnings.length > 0 && (
          <div className="px-3 py-1.5 bg-amber-50 border-t border-amber-200 text-[11px] text-amber-700">
            {warnings.map((w, i) => (
              <div key={i}>{w}</div>
            ))}
          </div>
        )}

        <div className="px-3 py-2 border-t border-stone-100 flex items-center gap-2">
          <input
            value={examName}
            onChange={(e) => setExamName(e.target.value)}
            placeholder="试卷名称，如 高数期中模拟 A 卷"
            className="flex-1 min-w-0 px-2 py-1.5 border border-stone-200 rounded-lg text-xs outline-none focus:border-blue-300"
          />
          <button
            onClick={() => void saveExam()}
            disabled={saving || paper.length === 0 || editLoading}
            className="px-3 py-1.5 rounded-lg bg-stone-800 text-white text-xs hover:bg-stone-700 disabled:opacity-40"
          >
            {saving ? "保存中…" : editExam ? "保存修改" : "保存为试卷"}
          </button>
        </div>
      </div>

      {/* v0.41.1 试卷拖拽排序的悬浮卡：边框 + 内容随鼠标移动 */}
      {paperDrag && (
        <div
          className="fixed z-[60] pointer-events-none w-72 rounded-xl border border-blue-300 bg-white/95 dark:bg-stone-900/95 shadow-xl overflow-hidden"
          style={{ left: paperDrag.x + 14, top: paperDrag.y + 16 }}
        >
          <div className="px-2.5 py-1.5 bg-blue-50 dark:bg-blue-950/60 border-b border-blue-100 dark:border-blue-900 flex items-center gap-1.5">
            <span className="w-1.5 h-1.5 rounded-full bg-blue-500 shrink-0" />
            <span className="text-xs font-medium text-blue-700 dark:text-blue-300">调整顺序 · 第 {paperDrag.from + 1} 题</span>
          </div>
          {(() => {
            const dragged = paper[paperDrag.from];
            return dragged ? (
              <div className="px-2.5 py-1.5 text-[11px] leading-4 text-stone-600 dark:text-stone-300 line-clamp-2">
                {dragged.summary.body.replace(/\s+/g, " ").slice(0, 140)}
              </div>
            ) : null;
          })()}
          <div className="px-2.5 py-1 border-t border-stone-100 dark:border-stone-800 text-[10px] text-stone-400">
            {paperDrag.overIndex === null
              ? "拖到目标位置松开即插入；蓝线 = 插入点"
              : `插入到第 ${Math.min(paperDrag.overIndex + 1, paper.length)} 题${paperDrag.overIndex >= paper.length ? "（卷尾）" : "前"}`}
          </div>
        </div>
      )}

      {/* 编辑题目弹窗（与题库管理同一编辑器） */}
      {editing && (
        <DraggableModal onClose={() => setEditing(null)} width={860} maxHeight="92vh">
          <QuestionEditor
            title="编辑题目"
            initial={editing.doc}
            chapters={allChapterPaths}
            qtypes={stats.qtypes}
            saving={savingEdit}
            onClose={() => setEditing(null)}
            onSave={async (doc, images) => {
              setSavingEdit(true);
              try {
                await api.updateQuestion(editing.id, doc, images);
                setEditing(null);
                // v0.42.6 编辑保存后同步刷新右栏试卷卡片：paper 里存的是加入时的
                // summary 快照，不刷新会让卡片正文/题型/难度等 frontmatter 停留在
                // 旧值（完整题号走后端 id 前缀命中，唯一一题）
                const hits = await api.search(editing.id, { limit: 1 });
                const fresh = hits.find((h) => h.id === editing.id);
                if (fresh) {
                  setPaper((prev) => prev.map((p) => (p.summary.id === editing.id ? { ...p, summary: fresh } : p)));
                }
                await loadCandidates();
                onChanged();
              } catch (e) {
                alert(String(e));
              } finally {
                setSavingEdit(false);
              }
            }}
          />
        </DraggableModal>
      )}

      {/* v0.38.9：相似题挑选弹窗——勾选后插入到本题之后 */}
      {simFor && (
        <DraggableModal onClose={() => setSimFor(null)} width={720} maxHeight="80vh">
          <div className="p-4">
            <div className="flex items-center gap-2 mb-3">
              <IconSparkles className="w-4 h-4 text-violet-500" />
              <h3 className="text-sm font-medium text-stone-800">挑选相似题</h3>
              <span className="text-[11px] text-stone-400">已排除本题与已在卷的题目</span>
            </div>
            {simLoading ? (
              <div className="py-10 text-center text-xs text-stone-400">正在查找相似题…</div>
            ) : simCands.length === 0 ? (
              <div className="py-10 text-center text-xs text-stone-400">没有找到可用的相似题</div>
            ) : (
              <div className="max-h-[52vh] overflow-y-auto divide-y divide-stone-100 border border-stone-100 rounded-lg">
                {simCands.map((c) => (
                  <label key={c.id} className="flex items-start gap-2 px-3 py-2 hover:bg-stone-50 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={simChecked.has(c.id)}
                      onChange={(e) =>
                        setSimChecked((prev) => {
                          const next = new Set(prev);
                          if (e.target.checked) next.add(c.id);
                          else next.delete(c.id);
                          return next;
                        })
                      }
                      className="mt-1 accent-stone-700"
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5 mb-0.5">
                        <Qid id={c.id} className="text-[10px] text-stone-400" />
                        {qtypeBadge(c.qtype)}
                        {c.difficulty != null && <DifficultyStars d={c.difficulty} />}
                      </div>
                      <div className="text-sm text-stone-700 line-clamp-2">
                        <Markdown body={c.body} lite />
                      </div>
                    </div>
                  </label>
                ))}
              </div>
            )}
            <div className="flex justify-end gap-2 mt-4">
              <button
                onClick={() => setSimFor(null)}
                className="px-3 py-1.5 rounded-lg border border-stone-200 text-xs text-stone-600 hover:bg-stone-50"
              >
                取消
              </button>
              <button
                onClick={addCheckedSim}
                disabled={simChecked.size === 0}
                className="px-3 py-1.5 rounded-lg bg-stone-800 text-white text-xs hover:bg-stone-700 disabled:opacity-40"
              >
                加入选中（{simChecked.size}）
              </button>
            </div>
          </div>
        </DraggableModal>
      )}
    </div>
  );
}
