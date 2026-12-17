import { useEffect, useRef, useState, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent, type ReactNode, type RefObject } from "react";
import { api, type KnowledgeTag, type VaultStats } from "../lib/api";
import { beginDrag, dragClickSuppressed, ensureDragListeners, getDragPayload, onDragEvent, type DragPayload } from "../lib/dndBus";
import { buildChapterTree, collectSubtreePaths, type ChapterNode } from "../lib/chapterTree";
import { IconCollapseAll, IconExpandAll, IconFolderPlus, IconSortNameAsc, IconSortNameDesc } from "./icons";
import DraggableModal from "./DraggableModal";

export interface FilterState {
  query: string;
  /** 选中的章节节点（完整路径）集合；命中节点本身 + 其全部下级 */
  chapters: string[];
  qtype: string | null;
  difficultyMin: number | null;
  difficultyMax: number | null;
  /** v0.24.3 答案过滤：null=不限；true=有答案；false=无答案 */
  hasAnswer: boolean | null;
  /** 选中的知识点标签（并集：命中任一即列出） */
  knowledge: string[];
  /** v0.40.6 来源多选（并集）：每项为「大类 + 可选细分」，checkbox 驱动；
      detail null = 该大类全部；source 为 "" = 未知来源（未填来源） */
  sourceSel: { source: string; detail: string | null }[];
  /** v0.40.6 有图/无图筛选：null = 不限 */
  hasImages: boolean | null;
  /** 题目列表排序键：更新日期（默认）| 添加日期 | 难度 */
  sortKey: "updated" | "created" | "difficulty" | "source";
  sortDir: "asc" | "desc";
}

export const defaultFilter: FilterState = {
  query: "",
  chapters: [],
  qtype: null,
  difficultyMin: null,
  difficultyMax: null,
  hasAnswer: null,
  knowledge: [],
  sourceSel: [],
  hasImages: null,
  sortKey: "updated",
  sortDir: "desc",
};

/** 从 localStorage 读取折叠集合。 */
function loadCollapsed(): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem("qv.chaptersCollapsed") ?? "[]"));
  } catch {
    return new Set();
  }
}

/** 文件夹图标：open 时开口朝上（目录展开），否则闭合（目录折叠/无下级）。
 *  v0.28.1 起导出（组卷工作台范围树与题库侧栏用同一图标）。
 *  v0.37.5/0.37.6/0.37.7 几经更换后，v0.37.8 定为与 TinyTalk 文件树一致的
 *  lucide-react 同款 folder / folder-open（ISC 许可，路径取自 lucide-static），
 *  stroke="currentColor" 跟随主题与选中态变色。 */
export function FolderIcon({ open, className }: { open: boolean; className?: string }) {
  return (
    <svg
      className={className}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      {open ? (
        // lucide: folder-open
        <path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2" />
      ) : (
        // lucide: folder
        <path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" />
      )}
    </svg>
  );
}

export default function Sidebar({
  stats,
  filter,
  onChange,
  onStats,
  onQuestionsChanged,
  onQuestionsDropped,
  width = 240,
  paneRef,
}: {
  stats: VaultStats;
  filter: FilterState;
  onChange: (f: FilterState) => void;
  /** 章节目录操作后由后端返回的最新统计 */
  onStats: (s: VaultStats) => void;
  /** 题目章节归属变化后刷新题目列表 */
  onQuestionsChanged: () => void;
  /** v0.41.1：拖放题目入目录成功后通知父级（选择器计数归零） */
  onQuestionsDropped?: () => void;
  /** 栏宽（px，由父级拖拽分隔条控制） */
  width?: number;
  /** v0.47.4：父级拖拽期间直改根节点宽度，避免每次 pointermove 都触发 React 重渲染 */
  paneRef?: RefObject<HTMLDivElement | null>;
}) {
  // v0.19.0：知识点改为纯标签云点选（回车输入填空已移除）
  const set = (patch: Partial<FilterState>) => onChange({ ...filter, ...patch });
  // 左栏顶部标签页：目录树 / 按来源分类
  const [sideTab, setSideTab] = useState<"chapter" | "source">("chapter");
  /** v0.40.6 来源 checkbox 多选（并集）。每项 {source, detail|null}：
      detail null = 该大类全部；source "" = 未知来源。 */
  const sel = filter.sourceSel;
  const hasFull = (s: string) => sel.some((e) => e.source === s && e.detail == null);
  const hasChild = (s: string, d: string) => sel.some((e) => e.source === s && e.detail === d);
  /** 勾整大类：已勾则移除该项；未勾则清掉该大类下已勾细分、并入「全部」 */
  const toggleSource = (s: string) => {
    if (hasFull(s)) set({ sourceSel: sel.filter((e) => !(e.source === s && e.detail == null)) });
    else set({ sourceSel: [...sel.filter((e) => e.source !== s), { source: s, detail: null }] });
  };
  /** 勾细分：已勾（含被整大类覆盖）则收窄/移除；未勾则在该大类内追加（去掉整大类项避免冗余） */
  const toggleSourceDetail = (source: string, detail: string) => {
    if (hasFull(source)) {
      // 整大类 → 只留这一个细分
      set({ sourceSel: [...sel.filter((e) => e.source !== source), { source, detail }] });
    } else if (hasChild(source, detail)) {
      set({ sourceSel: sel.filter((e) => !(e.source === source && e.detail === detail)) });
    } else {
      set({ sourceSel: [...sel, { source, detail }] });
    }
    setSrcCollapsed((prev) => {
      if (!prev.has(source)) return prev;
      const n = new Set(prev);
      n.delete(source);
      return n;
    });
  };
  /** 当前选中的来源项数（v0.40.7：勾整大类按其子分类个数计，子项各算 1）；
      驱动标签页角标 */
  const srcSelCount = sel.reduce((n, e) => {
    if (e.detail != null) return n + 1;
    const kids = stats.sources.find((x) => x.source === e.source)?.details
      .filter((d) => d.detail !== "").length ?? 0;
    return n + (kids > 0 ? kids : 1);
  }, 0);
  /** 来源树的折叠状态（存被折叠的大类名，默认展开） */
  const [srcCollapsed, setSrcCollapsed] = useState<Set<string>>(new Set());
  // 未填来源的题数 = 总数 − 已知来源合计
  const knownSources = stats.sources.reduce((n, s) => n + s.count, 0);
  const noSourceCount = Math.max(0, stats.question_count - knownSources);
  // 知识点标签云：全库 frontmatter knowledge 聚合，题目数变化时刷新
  const [tags, setTags] = useState<KnowledgeTag[]>([]);
  useEffect(() => {
    api.knowledgeTags().then(setTags).catch(() => {});
  }, [stats?.question_count]);
  const toggleKnowledge = (tag: string) =>
    set({
      knowledge: filter.knowledge.includes(tag)
        ? filter.knowledge.filter((x) => x !== tag)
        : [...filter.knowledge, tag],
    });

  // 章节列表高度可拖拽调整（~600px），记忆在 localStorage；
  // 最小高度：桌面 40px、iPad 触屏再减半 20px
  const chMinH =
    typeof window !== "undefined" && window.matchMedia?.("(pointer: coarse)").matches ? 20 : 40;
  const [chHeight, setChHeight] = useState(() => {
    const v = Number(localStorage.getItem("qv.chapterListHeight"));
    return v >= chMinH && v <= 600 ? v : 192;
  });
  // 章节树折叠状态（存"被折叠的节点"，新章节默认展开）
  const [collapsed, setCollapsed] = useState<Set<string>>(loadCollapsed);
  // 章节名称排序方向（记忆在 localStorage，默认升序）
  const [sortAsc, setSortAsc] = useState(() => localStorage.getItem("qv.chapterSortAsc") !== "desc");
  const toggleSort = () => {
    setSortAsc((prev) => {
      localStorage.setItem("qv.chapterSortAsc", prev ? "desc" : "asc");
      return !prev;
    });
  };
  const toggleCollapse = (full: string) => {
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(full)) next.delete(full);
      else next.add(full);
      localStorage.setItem("qv.chaptersCollapsed", JSON.stringify([...next]));
      return next;
    });
  };
  const chapterTree = buildChapterTree(stats.chapters, sortAsc);

  // 章节树增量过滤：输入即过滤——命中节点保留整棵子树，其祖先保留（自动展开露出命中项）
  const [chQuery, setChQuery] = useState("");
  const cq = chQuery.trim().toLowerCase();
  const filterChapterTree = (nodes: ChapterNode[]): ChapterNode[] => {
    if (!cq) return nodes;
    const out: ChapterNode[] = [];
    for (const n of nodes) {
      const sub = filterChapterTree(n.children);
      const selfMatch = n.name.toLowerCase().includes(cq) || n.full.toLowerCase().includes(cq);
      // 自身命中 → 整棵子树都显示；否则只显示命中的下级分支
      if (selfMatch || sub.length > 0) out.push(selfMatch ? n : { ...n, children: sub });
    }
    return out;
  };
  const visibleTree = filterChapterTree(chapterTree);

  /** 名称里的命中片段高亮（配合章节树过滤输入）。 */
  const highlight = (text: string): ReactNode => {
    if (!cq) return text;
    const i = text.toLowerCase().indexOf(cq);
    if (i < 0) return text;
    return (
      <>
        {text.slice(0, i)}
        <mark className="bg-amber-200 text-inherit rounded-sm px-0">{text.slice(i, i + cq.length)}</mark>
        {text.slice(i + cq.length)}
      </>
    );
  };

  /** 在完整树里按路径找节点（⌘/Ctrl+点选时取子树用）。 */
  const findNode = (full: string, nodes: ChapterNode[] = chapterTree): ChapterNode | null => {
    for (const n of nodes) {
      if (n.full === full) return n;
      const r = findNode(full, n.children);
      if (r) return r;
    }
    return null;
  };

  // 一键折叠/展开全部一级目录：只要还有一个展开着，就先全部折叠
  const topIds = chapterTree.map((n) => n.full);
  const allTopCollapsed = topIds.length > 0 && topIds.every((f) => collapsed.has(f));
  const toggleCollapseAll = () => {
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (allTopCollapsed) topIds.forEach((f) => next.delete(f));
      else topIds.forEach((f) => next.add(f));
      localStorage.setItem("qv.chaptersCollapsed", JSON.stringify([...next]));
      return next;
    });
  };
  const selected = new Set(filter.chapters);

  // ---------- 章节目录管理（新建 / 重命名 / 合并 / 删除空目录） ----------
  type ChapterDlg =
    | { mode: "create" }
    | { mode: "rename"; node: ChapterNode }
    | { mode: "merge"; sources: string[] };
  const [dlg, setDlg] = useState<ChapterDlg | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; node: ChapterNode } | null>(null);
  const [nameInput, setNameInput] = useState("");
  const [opBusy, setOpBusy] = useState(false);
  // 右键菜单：任意 mousedown 关闭（contextmenu 先于 click，不会误关刚打开的菜单）
  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [menu]);

  /** 收集树里全部目录路径（合并目标候选）。 */
  const allChapterPaths: string[] = [];
  const collectPaths = (nodes: ChapterNode[]) => {
    for (const n of nodes) {
      allChapterPaths.push(n.full);
      collectPaths(n.children);
    }
  };
  collectPaths(chapterTree);

  const runChapterOp = async (fn: () => Promise<VaultStats>) => {
    setOpBusy(true);
    try {
      const s = await fn();
      onStats(s);
      set({ chapters: [] }); // 目录已变化，清空章节筛选避免引用旧目录名
      setDlg(null);
    } catch (e) {
      alert(String(e));
    } finally {
      setOpBusy(false);
    }
  };

  const openRename = (node: ChapterNode) => {
    setNameInput(node.full);
    setDlg({ mode: "rename", node });
  };
  const openMerge = (sources: string[]) => {
    if (sources.length === 0) return;
    // 多个源同在一级目录下时，预填该一级目录名，其余留空让用户输入
    const firstSeg = sources[0].split("/")[0];
    const common = sources.every((s) => s.split("/")[0] === firstSeg) ? firstSeg : "";
    setNameInput(sources.length > 1 ? common : "");
    setDlg({ mode: "merge", sources });
  };
  const deleteChapter = (node: ChapterNode) => {
    if (!window.confirm(`删除空目录「${node.full}」？（名下有题目的目录不能删除）`)) return;
    void runChapterOp(() => api.chapterDelete(node.full));
  };
  const submitDlg = () => {
    const name = nameInput.trim();
    if (!name || !dlg) return;
    if (dlg.mode === "create") void runChapterOp(() => api.chapterCreate(name));
    else if (dlg.mode === "rename") void runChapterOp(() => api.chapterRename(dlg.node.full, name));
    else void runChapterOp(() => api.chapterMerge(dlg.sources, name));
  };
  const dlgTitle =
    dlg?.mode === "create"
      ? "新建目录"
      : dlg?.mode === "rename"
        ? "重命名目录"
        : dlg?.mode === "merge"
          ? `合并目录（${dlg.sources.length} 个源）`
          : "";

  // ---------- 目录/题目拖拽（共享拖拽总线，鼠标事件实现） ----------
  // macOS WKWebView 的 HTML5 拖放不可靠，用 mousedown/mousemove/mouseup 自实现（见 lib/dndBus）。
  // 落点三种：停在目录行中部 = 放到该目录上；停在上 1/3 = 插到它前面（横线在行上方）；
  // 停在下 1/3 = 插到它后面（横线在行下方）。悬停 2 秒后执行。
  // 目录放到目录上：同级 → 合并（名随目标），异级 → 移动为其子目录；
  // 目录插到条目前/后 → 移到该条目所在的父级（即"同一级目录"）；
  // 题目放到目录上 → 存入该章节；题目插到条目前/后 → 存入该条目所在父级（顶层 → 未分类）。
  // v0.41.1：用户反馈 2 秒太久，确定时间缩减 40% → 1.2 秒
  const DWELL_MS = 1200;
  const DWELL_SEC = (DWELL_MS / 1000).toFixed(1);
  type DropPos = "on" | "before" | "after";
  type DdAction = "merge" | "move" | "reparent" | "assign" | "assignParent" | "noop";
  interface DragState {
    tgt: string; // 当前悬停目标行（"" = 无）
    pos: DropPos;
    action: DdAction;
    progress: number; // 0..1
    timer: number | null;
  }
  const dragRef = useRef<DragState | null>(null);
  const [dragUi, setDragUi] = useState<{ x: number; y: number; label: string; preview?: string } | null>(null);
  const [dropHint, setDropHint] = useState<{ tgt: string; pos: DropPos; action: DdAction; progress: number } | null>(null);

  const pathDepth = (p: string) => p.split("/").length;
  const parentOf = (p: string) => p.split("/").slice(0, -1).join("/");

  const computeAction = (p: DragPayload, tgt: string, pos: DropPos): DdAction => {
    if (!tgt) return "noop";
    if (p.kind === "chapter") {
      if (pos === "on") {
        if (tgt === p.full || tgt.startsWith(`${p.full}/`)) return "noop"; // 不能放进自己（的下级）
        if (pathDepth(p.full) === pathDepth(tgt)) return "merge";
        if (`${tgt}/${p.name}` === p.full) return "noop"; // 本来就在目标之下
        return "move";
      }
      // before/after：移动到目标条目所在的父级（同一级）
      const parent = parentOf(tgt);
      const newFull = parent ? `${parent}/${p.name}` : p.name;
      return newFull === p.full ? "noop" : "reparent";
    }
    return pos === "on" ? "assign" : "assignParent";
  };

  const actionLabel = (a: DdAction) =>
    a === "merge"
      ? "合并到"
      : a === "move"
        ? "移入"
        : a === "reparent"
          ? "移到同级"
          : a === "assign"
            ? "存入"
            : a === "assignParent"
              ? "存入同级"
              : "";

  const cleanupDrag = () => {
    const d = dragRef.current;
    if (d?.timer !== null && d?.timer !== undefined) window.clearInterval(d.timer);
    dragRef.current = null;
    setDragUi(null);
    setDropHint(null);
  };

  /** 题目批量改章节（不新增章节，目标不存在会被后端拒绝）。 */
  const assignQuestions = async (ids: string[], chapter: string | null) => {
    if (ids.length === 0) return;
    setOpBusy(true);
    try {
      const s = await api.setQuestionsChapter(ids, chapter);
      onStats(s);
      onQuestionsChanged();
      onQuestionsDropped?.(); // v0.41.1：拖放成功后选择器计数归零
    } catch (e) {
      alert(String(e));
    } finally {
      setOpBusy(false);
    }
  };

  const executeDrop = (d: DragState) => {
    const p = getDragPayload();
    if (!p || d.action === "noop" || !d.tgt) return;
    // 目标被折叠则先展开，让结果立刻可见
    if (collapsed.has(d.tgt)) toggleCollapse(d.tgt);
    if (p.kind === "chapter") {
      if (d.action === "merge") void runChapterOp(() => api.chapterMerge([p.full], d.tgt));
      else if (d.action === "move") void runChapterOp(() => api.chapterRename(p.full, `${d.tgt}/${p.name}`));
      else {
        const parent = parentOf(d.tgt);
        void runChapterOp(() => api.chapterRename(p.full, parent ? `${parent}/${p.name}` : p.name));
      }
    } else if (p.kind === "question") {
      // v0.41.1：paper 排序拖拽在组卷面板内部消化，到不了这里
      if (d.action === "assign") void assignQuestions(p.ids, d.tgt);
      else {
        const parent = parentOf(d.tgt);
        void assignQuestions(p.ids, parent || null);
      }
    }
  };

  /** 拖拽移动：命中目标行，按纵向位置分前/中/后，变化时重置 2 秒计时。 */
  const onBusMove = (detail?: { x: number; y: number }) => {
    if (!detail) return;
    const d = dragRef.current;
    if (!d) return;
    const p = getDragPayload();
    if (!p) return;
    const label = p.kind === "chapter" ? p.full : p.kind === "question" ? `${p.ids.length} 道题` : "调整顺序";
    // v0.41.1 拖动悬浮卡：带上被抓取题目的正文片段（边框+内容随鼠标移动）
    const preview = p.kind === "chapter" ? undefined : p.preview;
    setDragUi({ x: detail.x, y: detail.y, label, preview });
    const el = document.elementFromPoint(detail.x, detail.y)?.closest?.("[data-chapter]") as HTMLElement | null;
    const tgt = el?.dataset.chapter ?? "";
    let pos: DropPos = "on";
    if (el) {
      const r = el.getBoundingClientRect();
      const ratio = (detail.y - r.top) / Math.max(1, r.height);
      pos = ratio < 0.35 ? "before" : ratio > 0.65 ? "after" : "on";
    }
    if (tgt === d.tgt && pos === d.pos) return;
    if (d.timer !== null) {
      window.clearInterval(d.timer);
      d.timer = null;
    }
    d.tgt = tgt;
    d.pos = pos;
    d.progress = 0;
    const action = computeAction(p, tgt, pos);
    d.action = action;
    if (!tgt || action === "noop") {
      setDropHint(null);
      return;
    }
    setDropHint({ tgt, pos, action, progress: 0 });
    d.timer = window.setInterval(() => {
      const cur = dragRef.current;
      if (!cur || cur.tgt !== tgt || cur.pos !== pos) return;
      cur.progress += 100 / DWELL_MS; // 每 100ms 推进一步，12 步 = 1.2 秒（v0.41.1：原 2 秒缩减 40%）
      if (cur.progress >= 1) {
        const dd = cur;
        if (dd.timer !== null) window.clearInterval(dd.timer);
        dd.timer = null;
        executeDrop(dd);
        cleanupDrag();
        return;
      }
      setDropHint({ tgt, pos, action, progress: cur.progress });
    }, 100);
  };

  // 订阅拖拽总线（每次渲染重新订阅，闭包总是最新状态）
  useEffect(() => {
    const offs = [
      onDragEvent("qv-dragbegin", () => {
        dragRef.current = { tgt: "", pos: "on", action: "noop", progress: 0, timer: null };
      }),
      onDragEvent("qv-dragmove", onBusMove),
      onDragEvent("qv-dragfinish", cleanupDrag),
      onDragEvent("qv-dragcancel", cleanupDrag),
    ];
    return () => offs.forEach((off) => off());
  });

  /** 行内按下：登记潜在拖拽（复选框/箭头/按钮除外，它们照常工作）。v0.45.0 改用 Pointer 事件。 */
  const onRowMouseDown = (node: ChapterNode) => (e: ReactPointerEvent) => {
    if (e.button !== 0 || opBusy) return;
    if ((e.target as HTMLElement).closest("input, button:not([data-chapter-label])")) return;
    ensureDragListeners();
    beginDrag(e, { kind: "chapter", full: node.full, name: node.name });
  };

  /** 复选框勾选某节点：加入/移出其子树（本身 + 全部下级）。 */
  const toggleChapterCheck = (node: ChapterNode) => {
    const subtree = collectSubtreePaths(node);
    const allIn = subtree.every((f) => selected.has(f));
    set({ chapters: allIn ? filter.chapters.filter((f) => !subtree.includes(f)) : [...new Set([...filter.chapters, ...subtree])] });
  };

  /** 单击节点名：单选该目录（再点一次取消）；⌘/Ctrl+单击 = 加入/移出多选（同复选框规则）。拖拽结束补发的 click 会被挡掉。 */
  const clickChapter = (e: ReactMouseEvent, full: string) => {
    if (dragClickSuppressed()) return;
    if (e.metaKey || e.ctrlKey) {
      const node = findNode(full);
      if (node) toggleChapterCheck(node);
      return;
    }
    if (filter.chapters.length === 1 && filter.chapters[0] === full) {
      set({ chapters: [] });
    } else {
      set({ chapters: [full] });
    }
  };

  /** 递归渲染章节树。 */
  const renderChapterNodes = (nodes: ChapterNode[], depth: number): ReactNode =>
    nodes.map((node) => {
      const isCollapsed = !cq && collapsed.has(node.full);
      const isSelected = selected.has(node.full);
      // 子孙中有选中但自身未选 → 复选框半选
      const partial = !isSelected && filter.chapters.some((f) => f.startsWith(`${node.full}/`));
      const isDropTarget = dropHint?.tgt === node.full;
      const dropPos = dropHint?.pos;
      const dragPayload = getDragPayload();
      const isDragSource =
        dragUi !== null && dragPayload?.kind === "chapter" && dragPayload.full === node.full;
      return (
        <div key={node.full}>
          <div
            data-chapter={node.full}
            className={`relative flex items-center gap-1 rounded-lg text-sm ${
              isSelected ? "bg-blue-50 text-blue-700 font-medium" : "hover:bg-stone-100"
            } ${isDropTarget && dropPos === "on" ? "bg-amber-100 ring-1 ring-amber-400" : ""} ${isDragSource ? "opacity-40" : ""}`}
            style={{ paddingLeft: `${depth * 14 + 4}px` }}
            onContextMenu={(e) => {
              e.preventDefault();
              setMenu({ x: e.clientX, y: e.clientY, node });
            }}
            title={`拖动：停在行中部 ${DWELL_SEC} 秒放入该目录；停在行上/下边缘出现横线，${DWELL_SEC} 秒后插到该位置`}
            onPointerDown={onRowMouseDown(node)}
          >
            {isDropTarget && dropPos !== "on" && (
              <>
                {/* 插入位置横线：宽度随 2 秒进度增长 */}
                <div
                  className={`absolute ${dropPos === "before" ? "-top-px" : "-bottom-px"} left-1 right-1 h-0.5 bg-amber-500 rounded-full`}
                  style={{ width: `${dropHint.progress * 100}%` }}
                />
                <span className="absolute right-1 -top-2.5 px-1 rounded bg-amber-500 text-white text-[10px] leading-4">
                  {actionLabel(dropHint.action)}
                </span>
              </>
            )}
            {isDropTarget && dropPos === "on" && (
              <>
                <div
                  className="absolute bottom-0 left-0 h-0.5 bg-amber-500 rounded-full"
                  style={{ width: `${dropHint.progress * 100}%` }}
                />
                <span className="absolute right-1 -top-2.5 px-1 rounded bg-amber-500 text-white text-[10px] leading-4">
                  {actionLabel(dropHint.action)}
                </span>
              </>
            )}
            {node.children.length > 0 ? (
              <button
                onClick={() => toggleCollapse(node.full)}
                className="shrink-0 leading-none"
                title={isCollapsed ? "展开" : "折叠"}
              >
                <FolderIcon
                  open={!isCollapsed}
                  className={`w-4 h-4 ${isSelected ? "text-blue-400" : "text-blue-500/60"}`}
                />
              </button>
            ) : (
              <FolderIcon
                open={false}
                className={`w-4 h-4 shrink-0 ${isSelected ? "text-blue-400" : "text-blue-500/50"}`}
              />
            )}
            <input
              type="checkbox"
              checked={isSelected}
              ref={(el) => {
                if (el) el.indeterminate = partial;
              }}
              onChange={() => toggleChapterCheck(node)}
              className="shrink-0"
              title="勾选选中该主题（含全部下级）"
            />
            <button
              data-chapter-label
              onClick={(e) => clickChapter(e, node.full)}
              className="flex-1 text-left truncate py-1"
              title={node.full}
            >
              {highlight(node.name)}
            </button>
            <span className={`text-xs pr-1 shrink-0 ${isSelected ? "text-blue-400" : "text-stone-400"}`}>
              {node.count}
            </span>
          </div>
          {!isCollapsed && renderChapterNodes(node.children, depth + 1)}
        </div>
      );
    });
  const startChapterResize = (e: ReactPointerEvent) => {
    e.preventDefault();
    const startY = e.clientY;
    const startH = chHeight;
    const onMove = (ev: PointerEvent) => {
      setChHeight(Math.min(600, Math.max(chMinH, startH + ev.clientY - startY)));
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      setChHeight((h) => {
        localStorage.setItem("qv.chapterListHeight", String(h));
        return h;
      });
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  return (
    <div
      ref={paneRef}
      className="bg-white rounded-2xl border border-stone-200/80 shadow-sm flex flex-col h-full overflow-y-auto qv-nosel"
      style={{ width, minWidth: 150 }}
    >
      <div className="p-3 space-y-3 flex flex-col flex-1 min-h-0">
        <div>
          {/* 标签页：章节目录 / 按来源分类（分段控件） */}
          <div className="flex items-center gap-1 mb-2">
            <div className="flex bg-stone-100 rounded-lg p-0.5 gap-0.5">
              {(
                [
                  { id: "chapter", label: "章节" },
                  { id: "source", label: "来源" },
                ] as const
              ).map((t) => (
                <button
                  key={t.id}
                  onClick={() => setSideTab(t.id)}
                  className={`px-3 py-1 rounded-md text-xs transition-all ${
                    sideTab === t.id
                      ? "bg-white shadow-sm text-stone-800 font-medium"
                      : "text-stone-500 hover:text-stone-700"
                  }`}
                >
                  {t.label}
                  {/* v0.40.5 来源筛选中（≥1 个大类）时显示个数角标——切到章节标签也能看到
                      当前正处在来源子集里，继续挑章节/知识点是在缩小这个子集 */}
                  {t.id === "source" && srcSelCount > 0 && (
                    <span className="ml-1 px-1 rounded-full bg-blue-500 text-white text-[10px] leading-3 align-middle">
                      {srcSelCount}
                    </span>
                  )}
                </button>
              ))}
            </div>
            <span className="flex-1" />
            {sideTab === "chapter" && (
              <>
                <button
                  onClick={toggleSort}
                  className="p-1 rounded border border-stone-300 hover:bg-stone-100 text-stone-500"
                  title={sortAsc ? "当前按名称升序（A→Z），点击切换降序" : "当前按名称降序（Z→A），点击切换升序"}
                >
                  {sortAsc ? <IconSortNameAsc className="w-4 h-4" /> : <IconSortNameDesc className="w-4 h-4" />}
                </button>
                {topIds.length > 0 && (
                  <button
                    onClick={toggleCollapseAll}
                    className="p-1 rounded border border-stone-300 hover:bg-stone-100 text-stone-500"
                    title={allTopCollapsed ? "展开全部一级目录" : "折叠全部一级目录"}
                  >
                    {allTopCollapsed ? <IconExpandAll className="w-4 h-4" /> : <IconCollapseAll className="w-4 h-4" />}
                  </button>
                )}
                <button
                  onClick={() => {
                    setNameInput("");
                    setDlg({ mode: "create" });
                  }}
                  className="p-1 rounded border border-stone-300 hover:bg-stone-100 text-stone-500"
                  title="新建空目录（可用 / 分层，如 多元函数微分学/偏导数）"
                >
                  <IconFolderPlus className="w-4 h-4" />
                </button>
              </>
            )}
            {sideTab === "source" && srcSelCount > 0 && (
              <button
                onClick={() => set({ sourceSel: [] })}
                className="px-1.5 py-0.5 rounded border border-stone-300 hover:bg-stone-100 text-stone-500 text-[11px]"
                title="撤销来源选择（含细分）"
              >
                清除
              </button>
            )}
          </div>
          {sideTab === "chapter" ? (
            <>
              <input
                value={chQuery}
                onChange={(e) => setChQuery(e.target.value)}
                placeholder="过滤目录…（输入即筛选，命中高亮）"
                className="w-full px-2 py-1 mb-1 border border-stone-200 rounded-lg text-xs bg-white shadow-sm outline-none focus:border-blue-300"
              />
              <div className={`overflow-y-auto ${dragUi ? "select-none" : ""}`} style={{ height: chHeight }}>
                <button
                  onClick={() => set({ chapters: [] })}
                  className={`block w-full text-left px-2 py-1 rounded-lg text-sm ${
                    selected.size === 0 ? "bg-blue-50 text-blue-700 font-medium" : "hover:bg-stone-100"
                  }`}
                >
                  全部（{stats.question_count}）
                </button>
                {cq && visibleTree.length === 0 && (
                  <div className="px-2 py-1.5 text-xs text-stone-400">没有目录匹配「{chQuery.trim()}」</div>
                )}
                {renderChapterNodes(visibleTree, 0)}
              </div>
            </>
          ) : (
            <div className="overflow-y-auto" style={{ height: chHeight }}>
              <button
                onClick={() => set({ sourceSel: [] })}
                className={`block w-full text-left px-2 py-1 rounded-lg text-sm ${
                  srcSelCount === 0 ? "bg-blue-50 text-blue-700 font-medium" : "hover:bg-stone-100"
                }`}
                title="不限来源"
              >
                全部（{stats.question_count}）
              </button>
              {/* v0.27.4 来源两级树：大类（source）→ 细分（source_detail，如 习题集 → 数分1作业） */}
              {stats.sources.map((s) => {
                const hasDetails = s.details.some((d) => d.detail !== "");
                const full = hasFull(s.source);
                // 大类有细分被勾、但整大类没勾 → 半选（indeterminate）
                const partial = !full && sel.some((e) => e.source === s.source);
                const groupActive = full;
                // 细分被选中时强制展开该组，避免"选中了却看不见"
                const isCollapsed =
                  srcCollapsed.has(s.source) && !sel.some((e) => e.source === s.source && e.detail != null);
                return (
                  <div key={s.source}>
                    {/* v0.40.7 缩进与章节目录一致：父层 paddingLeft 4px（章节树 depth*14+4） */}
                    <div
                      className={`flex items-center w-full gap-1 rounded-lg text-sm pl-1 pr-2 py-1 ${
                        groupActive ? "bg-blue-50 text-blue-700 font-medium" : "hover:bg-stone-100"
                      }`}
                    >
                      {/* v0.40.7 文件夹图标，样式与章节目录一致；点开合切换 */}
                      {hasDetails ? (
                        <button
                          onClick={() =>
                            setSrcCollapsed((prev) => {
                              const n = new Set(prev);
                              if (n.has(s.source)) n.delete(s.source);
                              else n.add(s.source);
                              return n;
                            })
                          }
                          className="shrink-0 leading-none"
                          title={isCollapsed ? "展开细分" : "折叠细分"}
                        >
                          <FolderIcon
                            open={!isCollapsed}
                            className={`w-4 h-4 ${groupActive ? "text-blue-400" : "text-blue-500/60"}`}
                          />
                        </button>
                      ) : (
                        <FolderIcon
                          open={false}
                          className={`w-4 h-4 shrink-0 ${groupActive ? "text-blue-400" : "text-blue-500/50"}`}
                        />
                      )}
                      {/* v0.40.6 checkbox 多选：整大类 */}
                      <input
                        type="checkbox"
                        checked={full}
                        ref={(el) => {
                          if (el) el.indeterminate = partial;
                        }}
                        onChange={() => toggleSource(s.source)}
                        title={`勾选来源「${s.source}」（${s.count} 道题）；可与其他来源并集多选`}
                        className="shrink-0 accent-blue-600"
                      />
                      <button
                        onClick={() => toggleSource(s.source)}
                        title={`来源「${s.source}」：${s.count} 道题；再点一次取消`}
                        className="flex-1 text-left truncate py-0.5"
                      >
                        {s.source}
                      </button>
                      <span
                        className={`text-xs pr-1 shrink-0 ${
                          groupActive ? "text-blue-400" : "text-stone-400"
                        }`}
                      >
                        {s.count}
                      </span>
                    </div>
                    {hasDetails &&
                      !isCollapsed &&
                      s.details.map((d) => {
                        const covered = full || hasChild(s.source, d.detail);
                        return (
                          <div
                            key={d.detail || "（未细分）"}
                            className={`flex items-center w-full gap-1 rounded-lg text-sm py-1 pr-2 pl-[18px] ${
                              covered ? "bg-blue-50 text-blue-700 font-medium" : "hover:bg-stone-100"
                            }`}
                          >
                            {/* v0.40.7 子项缩进与章节目录子层一致（18px），前挂闭合文件夹图标对齐父行 */}
                            <FolderIcon
                              open={false}
                              className={`w-4 h-4 shrink-0 ${covered ? "text-blue-400" : "text-blue-500/50"}`}
                            />
                            {/* v0.40.6 checkbox 多选：细分（与整大类并集） */}
                            <input
                              type="checkbox"
                              checked={covered}
                              onChange={() => toggleSourceDetail(s.source, d.detail)}
                              title={`勾选 ${s.source} · ${d.detail || "未细分"}（${d.count} 道题）；可跨大类并集多选`}
                              className="shrink-0 accent-blue-600"
                            />
                            <button
                              onClick={() => toggleSourceDetail(s.source, d.detail)}
                              title={`${s.source} · ${d.detail || "未细分"}：${d.count} 道题；再点一次取消勾选`}
                              className={`flex-1 text-left truncate ${covered ? "" : "text-stone-500"}`}
                            >
                              {d.detail || "（未细分）"}
                            </button>
                            <span
                              className={`text-xs pr-1 shrink-0 ${
                                covered ? "text-blue-400" : "text-stone-300"
                              }`}
                            >
                              {d.count}
                            </span>
                          </div>
                        );
                      })}
                  </div>
                );
              })}
              {/* v0.40.6 「未知来源」常驻兜底项（排在最后）：未填 frontmatter source 的题，
                  数量为 0 时也保留入口，方便勾选它与其他来源并集 */}
              <div
                className={`flex items-center w-full gap-1 rounded-lg text-sm pl-1 pr-2 py-1 ${
                  hasFull("") ? "bg-blue-50 text-blue-700 font-medium" : "hover:bg-stone-100"
                }`}
              >
                {/* v0.40.7 兜底行同样挂闭合文件夹图标，与来源大类行对齐 */}
                <FolderIcon
                  open={false}
                  className={`w-4 h-4 shrink-0 ${hasFull("") ? "text-blue-400" : "text-blue-500/50"}`}
                />
                <input
                  type="checkbox"
                  checked={hasFull("")}
                  onChange={() => toggleSource("")}
                  title={`勾选未知来源（未填来源的题，${noSourceCount} 道）`}
                  className="shrink-0 accent-blue-600"
                />
                <button
                  onClick={() => toggleSource("")}
                  title={`未填来源的题：${noSourceCount} 道；再点一次取消`}
                  className="flex-1 text-left truncate text-stone-400"
                >
                  （未知来源）
                </button>
                <span className="text-xs pr-1 shrink-0 text-stone-300">{noSourceCount}</span>
              </div>
              {stats.sources.length === 0 && stats.question_count === 0 && (
                <div className="px-2 py-1.5 text-xs text-stone-400">题库还没有题目</div>
              )}
            </div>
          )}
          <div className="relative h-3 -mx-1 mt-1">
            <div
              onPointerDown={startChapterResize}
              title="拖拽调整列表高度"
              style={{ touchAction: "none" }}
              className="group absolute inset-x-0 -inset-y-[16px] cursor-row-resize flex items-center justify-center"
            >
              <div className="w-9 h-1 rounded-full bg-stone-300 group-hover:bg-blue-300 group-active:bg-blue-400" />
            </div>
          </div>
        </div>

        {stats.qtypes.length > 0 && (
          <div>
            <div className="text-[11px] font-medium tracking-wider text-stone-400 mb-1.5">题型</div>
            <div className="flex flex-wrap gap-1">
              {stats.qtypes.map((t) => (
                <button
                  key={t}
                  onClick={() => set({ qtype: filter.qtype === t ? null : t })}
                  className={`px-2.5 py-1 rounded-full text-xs border transition-colors ${
                    filter.qtype === t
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
          <div className="flex items-center gap-1 text-xs">
            <select
              value={filter.difficultyMin ?? ""}
              onChange={(e) => set({ difficultyMin: e.target.value ? Number(e.target.value) : null })}
              className="border border-stone-300 rounded px-1 py-1"
            >
              <option value="">不限</option>
              {[1, 2, 3, 4, 5].map((d) => (
                <option key={d} value={d}>≥{d}</option>
              ))}
            </select>
            <span className="text-stone-400">至</span>
            <select
              value={filter.difficultyMax ?? ""}
              onChange={(e) => set({ difficultyMax: e.target.value ? Number(e.target.value) : null })}
              className="border border-stone-300 rounded px-1 py-1"
            >
              <option value="">不限</option>
              {[1, 2, 3, 4, 5].map((d) => (
                <option key={d} value={d}>≤{d}</option>
              ))}
            </select>
          </div>
        </div>

        {/* v0.40.6 图片过滤：不限 / 有图 / 无图（frontmatter has_images），与难度并列 */}
        <div>
          <div className="text-[11px] font-medium tracking-wider text-stone-400 mb-1.5">图片</div>
          <select
            value={filter.hasImages == null ? "" : filter.hasImages ? "yes" : "no"}
            onChange={(e) =>
              set({ hasImages: e.target.value === "" ? null : e.target.value === "yes" })
            }
            className="w-full border border-stone-300 rounded px-1 py-1 text-xs"
          >
            <option value="">不限</option>
            <option value="yes">有图</option>
            <option value="no">无图</option>
          </select>
        </div>

        {/* v0.24.3 答案过滤：不限 / 有答案 / 无答案（按 ## 答案 小节是否非空） */}
        <div>
          <div className="text-[11px] font-medium tracking-wider text-stone-400 mb-1.5">答案</div>
          <select
            value={filter.hasAnswer == null ? "" : filter.hasAnswer ? "yes" : "no"}
            onChange={(e) =>
              set({ hasAnswer: e.target.value === "" ? null : e.target.value === "yes" })
            }
            className="w-full border border-stone-300 rounded px-1 py-1 text-xs"
          >
            <option value="">不限</option>
            <option value="yes">有答案</option>
            <option value="no">无答案</option>
          </select>
        </div>

        {/* 知识点标签云：全库 frontmatter knowledge 汇总，点选多选过滤，可一键清除。
            flex-1 + min-h-0：只占剩余空间、内部滚屏——不再顶占整栏下部，上方分割线可继续下拖 */}
        <div className="flex flex-col flex-1 min-h-0">
          <div className="text-xs text-stone-400 mb-1 flex items-center gap-1">
            <span className="flex-1">
              知识点标签{tags.length > 0 && <span className="text-stone-300"> · {tags.length} 个</span>}
            </span>
            {filter.knowledge.length > 0 && (
              <button
                onClick={() => set({ knowledge: [] })}
                className="px-1.5 py-0.5 rounded border border-stone-300 hover:bg-stone-100 text-stone-500 text-[11px]"
                title="撤销全部知识点选择"
              >
                清除 ×{filter.knowledge.length}
              </button>
            )}
          </div>
          {tags.length === 0 ? (
            <div className="text-[11px] text-stone-300">还没有知识点标签（题目 frontmatter 带 knowledge 后自动汇总）</div>
          ) : (
            <div className="flex-1 min-h-0 max-h-64 overflow-y-auto flex flex-wrap gap-1 pr-1 content-start">
              {tags.map((t) => {
                const on = filter.knowledge.includes(t.tag);
                return (
                  <button
                    key={t.tag}
                    onClick={() => toggleKnowledge(t.tag)}
                    title={`${t.count} 道题${on ? "，点击取消选择" : "，点击加入筛选"}`}
                    className={`px-2 py-0.5 rounded-full text-[11px] border transition-colors ${
                      on
                        ? "bg-blue-50 text-blue-700 border-blue-200 font-medium"
                        : "border-stone-200 text-stone-500 hover:bg-stone-100 hover:text-stone-700"
                    }`}
                  >
                    {t.tag}
                    <span className={on ? "text-blue-400" : "text-stone-400"}> {t.count}</span>
                  </button>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {/* v0.41.1 拖拽悬浮卡：边框 + 被抓取题的内容随鼠标移动（不再只是小黑条） */}
      {dragUi && (
        <div
          className="fixed z-[60] pointer-events-none w-72 rounded-xl border border-blue-300 bg-white/95 dark:bg-stone-900/95 shadow-xl overflow-hidden"
          style={{ left: dragUi.x + 14, top: dragUi.y + 16 }}
        >
          <div className="px-2.5 py-1.5 bg-blue-50 dark:bg-blue-950/60 border-b border-blue-100 dark:border-blue-900 flex items-center gap-1.5">
            <span className="w-1.5 h-1.5 rounded-full bg-blue-500 shrink-0" />
            <span className="text-xs font-medium text-blue-700 dark:text-blue-300 truncate">{dragUi.label}</span>
          </div>
          {dragUi.preview && (
            <div className="px-2.5 py-1.5 text-[11px] leading-4 text-stone-600 dark:text-stone-300 line-clamp-2">
              {dragUi.preview}
            </div>
          )}
          <div className="px-2.5 py-1 border-t border-stone-100 dark:border-stone-800 text-[10px] text-stone-400">
            {dropHint
              ? dropHint.pos === "on"
                ? `${actionLabel(dropHint.action)}「${dropHint.tgt}」… ${Math.round(dropHint.progress * 100)}%`
                : `${actionLabel(dropHint.action)}「${dropHint.tgt}」${dropHint.pos === "before" ? "前" : "后"}… ${Math.round(dropHint.progress * 100)}%`
              : `行中部=放入目录；上/下边缘=插到该处；停留 ${DWELL_SEC} 秒执行`}
          </div>
          {/* 目标确定的进度条（与目标行上的横线同进度） */}
          {dropHint && (
            <div className="h-0.5 bg-stone-100 dark:bg-stone-800">
              <div className="h-full bg-amber-500 transition-all" style={{ width: `${dropHint.progress * 100}%` }} />
            </div>
          )}
        </div>
      )}

      {/* 章节右键菜单 */}
      {menu && (
        <div
          className="fixed z-50 bg-white border border-stone-200 shadow-lg rounded py-1 text-sm w-36"
          style={{ left: menu.x, top: menu.y }}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <button
            onClick={() => {
              setMenu(null);
              openRename(menu.node);
            }}
            className="block w-full text-left px-3 py-1.5 hover:bg-stone-100"
          >
            重命名…
          </button>
          {selected.size < 2 && (
            <button
              onClick={() => {
                setMenu(null);
                openMerge([menu.node.full]);
              }}
              className="block w-full text-left px-3 py-1.5 hover:bg-stone-100"
            >
              合并到…
            </button>
          )}
          {menu.node.count === 0 && (
            <button
              onClick={() => {
                setMenu(null);
                deleteChapter(menu.node);
              }}
              className="block w-full text-left px-3 py-1.5 hover:bg-red-50 text-red-600"
            >
              删除空目录
            </button>
          )}
        </div>
      )}

      {/* 新建 / 重命名 / 合并对话框（可拖拽，点击外部不消失） */}
      {dlg && (
        <DraggableModal title={dlgTitle} onClose={() => !opBusy && setDlg(null)} width={384}>
          <div className="p-4 space-y-3">
            {dlg.mode === "rename" && (
              <div className="text-xs text-stone-400 break-all">原目录：{dlg.node.full}</div>
            )}
            {dlg.mode === "merge" && (
              <div className="space-y-1.5">
                <div className="flex flex-wrap gap-1">
                  {dlg.sources.map((s) => (
                    <span key={s} className="px-1.5 py-0.5 rounded bg-stone-100 border border-stone-200 text-xs break-all">
                      {s}
                    </span>
                  ))}
                </div>
                <div className="text-xs text-stone-400 leading-relaxed">
                  名下题目（含全部下级）将并入目标目录；比目标多级的目录会保留末级主题名：
                  <br />
                  <code>A/x</code> 并入 <code>综合</code> → <code>综合/x</code>；<code>A</code> 并入 <code>综合</code> →{" "}
                  <code>综合</code>
                </div>
              </div>
            )}
            <input
              autoFocus
              value={nameInput}
              onChange={(e) => setNameInput(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && submitDlg()}
              placeholder={
                dlg.mode === "merge"
                  ? "目标目录名（可选已有目录，也可输入新名字）"
                  : "目录名，可用 / 分层：多元函数微分学/偏导数"
              }
              list={dlg.mode === "merge" ? "chapter-targets" : undefined}
              className="w-full px-2 py-1.5 border border-stone-300 rounded text-sm"
            />
            {dlg.mode === "merge" && (
              <datalist id="chapter-targets">
                {allChapterPaths.map((p) => (
                  <option key={p} value={p} />
                ))}
              </datalist>
            )}
            <div className="flex justify-end gap-2 pt-1">
              <button
                onClick={() => !opBusy && setDlg(null)}
                className="px-3 py-1.5 rounded border border-stone-300 text-sm hover:bg-stone-50"
              >
                取消
              </button>
              <button
                onClick={submitDlg}
                disabled={opBusy || !nameInput.trim()}
                className="px-3 py-1.5 rounded bg-blue-600 text-white text-sm hover:bg-blue-500 disabled:opacity-50"
              >
                {opBusy ? "处理中…" : "确定"}
              </button>
            </div>
          </div>
        </DraggableModal>
      )}
    </div>
  );
}
