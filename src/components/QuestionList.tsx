import { memo, useEffect, useRef, useState, type ReactElement, type RefObject } from "react";
import type { QuestionSummary } from "../lib/api";
import type { FilterState } from "./Sidebar";
import { beginDrag, dragClickSuppressed, ensureDragListeners } from "../lib/dndBus";
import { IconCalendarAsc, IconCalendarDesc, IconClockAsc, IconClockDesc, IconSourceAsc, IconSourceDesc, IconStarAsc, IconStarDesc } from "./icons";
import Markdown from "./Markdown";
import Qid from "./Qid";

/** 每批渲染的行数：滚动到底部再追加，避免一次挂载几百行 KaTeX。 */
const PAGE = 60;

function QuestionRow({
  q,
  isSelected,
  isChecked,
  checked,
  onSelect,
  onToggleCheck,
}: {
  q: QuestionSummary;
  isSelected: boolean;
  isChecked: boolean;
  /** 勾选集合：拖未勾选的行只拖这一道，拖已勾选的行则拖全部勾选项 */
  checked: Set<string>;
  onSelect: (id: string) => void;
  onToggleCheck: (id: string) => void;
}) {
  return (
    <div
      onClick={() => {
        if (dragClickSuppressed()) return; // 拖拽结束补发的幽灵点击
        onSelect(q.id);
      }}
      onPointerDown={(e) => {
        // v0.45.0：Pointer 事件（鼠标/触屏通用，dndBus 已全面切换）
        if (e.button !== 0) return;
        if ((e.target as HTMLElement).closest("input, button, a")) return;
        ensureDragListeners();
        beginDrag(e, {
          kind: "question",
          ids: isChecked ? [...checked] : [q.id],
          // v0.41.1 拖动悬浮卡预览：被抓取这道题的正文片段
          preview: q.body.replace(/\s+/g, " ").slice(0, 140),
        });
      }}
      title="按住拖动到左侧章节树：放入目录或插到两个条目之间"
      className={`qv-nosel relative mx-2 my-1.5 px-3 py-2.5 rounded-xl border cursor-pointer transition-shadow ${
        isSelected
          ? "border-blue-200 bg-blue-50/70 shadow-sm ring-1 ring-blue-100 dark:border-blue-800 dark:bg-blue-950/50 dark:ring-blue-900"
          : "border-stone-200/80 bg-white shadow-sm hover:shadow-md"
      }`}
    >
      <div className="flex items-center gap-2">
        <input
          type="checkbox"
          checked={isChecked}
          onClick={(e) => e.stopPropagation()}
          onChange={() => onToggleCheck(q.id)}
          title="选中题目（组卷 / 批量修改共用）"
        />
        <span className="text-xs px-1.5 py-0.5 rounded bg-stone-100 text-stone-600 shrink-0">
          {q.qtype ?? "未分类"}
        </span>
        {q.difficulty != null && (
          <span className="text-xs text-amber-500 shrink-0">
            {"★".repeat(q.difficulty)}
            <span className="text-stone-200">{"★".repeat(5 - q.difficulty)}</span>
          </span>
        )}
        {q.score != null && (
          <span className="text-xs text-stone-400 shrink-0">{q.score} 分</span>
        )}
        {q.source && (
          <span
            className="text-xs px-1.5 py-0.5 rounded bg-sky-50 text-sky-500 shrink-0 max-w-44 truncate"
            title={q.source_detail ? `题目来源：${q.source} · ${q.source_detail}` : `题目来源：${q.source}`}
          >
            {q.source}
            {q.source_detail ? ` · ${q.source_detail}` : ""}
          </span>
        )}
        <span
          className="text-xs text-stone-500 bg-stone-100 rounded px-1.5 py-0.5 truncate ml-auto"
          title={q.chapter ?? ""}
        >
          {q.chapter ?? ""}
        </span>
      </div>
      {/* 固定高度 ≈ 5 行正文（13px × 1.375 行距 ≈ 89px），条目等高；底部渐隐提示截断 */}
      <div className="mt-1 h-[5.6rem] overflow-hidden [mask-image:linear-gradient(to_bottom,black_86%,transparent)]">
        <Markdown body={q.body} lite />
      </div>
      {/* v0.42.3 题目编号：右下角「#<id 前 8 位>」深底浅字胶囊（stone-500 底），点击复制完整编号 */}
      <Qid
        id={q.id}
        label="#"
        chip
        className="absolute bottom-1 right-2 text-[10px]"
      />
    </div>
  );
}

const MemoQuestionRow = memo(QuestionRow);

export default function QuestionList({
  items,
  total,
  selectedId,
  checked,
  filter,
  onChange,
  onSelect,
  onToggleCheck,
  onCheckAll,
  onCheckNone,
  onBatchEdit,
  answerProg,
  onGenerateAnswers,
  width = 380,
  paneRef,
}: {
  items: QuestionSummary[];
  /** v0.42.8 真实命中总数（后端 COUNT，不受渲染条数上限影响）；null = 未取回 */
  total?: number | null;
  selectedId: string | null;
  checked: Set<string>;
  /** 检索词与排序（全文搜索框在本栏头部） */
  filter: FilterState;
  onChange: (f: FilterState) => void;
  onSelect: (id: string) => void;
  onToggleCheck: (id: string) => void;
  /** 勾选当前全部结果 / 清空勾选（批量修改、组卷共用选择集） */
  onCheckAll: () => void;
  onCheckNone: () => void;
  /** 打开批量修改对话框（作用于当前勾选题） */
  onBatchEdit: () => void;
  /** 批量生成答案进度（null = 未在生成） */
  answerProg: { done: number; total: number; message: string } | null;
  /** 对勾选题中答案为空的题批量生成答案（LLM，后台任务） */
  onGenerateAnswers: () => void;
  /** 栏宽（px，由父级拖拽分隔条控制） */
  width?: number;
  /** v0.47.4：父级拖拽期间直改根节点宽度，避免每次 pointermove 都触发 React 重渲染 */
  paneRef?: RefObject<HTMLDivElement | null>;
}) {
  const [visible, setVisible] = useState(PAGE);
  const sentinelRef = useRef<HTMLDivElement>(null);

  // 结果集变化（检索/筛选）时重置分批渲染
  useEffect(() => setVisible(PAGE), [items]);

  // 滚动到底部自动追加下一批
  useEffect(() => {
    const el = sentinelRef.current;
    if (!el) return;
    const ob = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) {
        setVisible((v) => Math.min(v + PAGE, items.length));
      }
    });
    ob.observe(el);
    return () => ob.disconnect();
  }, [items.length]);

  /** 排序键按钮：点激活项切换方向，点其他项换键（方向沿用）。 */
  const sortBtn = (
    key: FilterState["sortKey"],
    IconAsc: (p: { className?: string }) => ReactElement,
    IconDesc: (p: { className?: string }) => ReactElement,
    label: string,
  ) => {
    const active = filter.sortKey === key;
    const asc = filter.sortDir === "asc";
    const Icon = active ? (asc ? IconAsc : IconDesc) : IconDesc;
    return (
      <button
        onClick={() =>
          onChange(
            active
              ? { ...filter, sortDir: asc ? "desc" : "asc" }
              : { ...filter, sortKey: key },
          )
        }
        className={`p-1 rounded-lg border transition-colors ${
          active
            ? "bg-blue-500 text-white border-blue-500"
            : "border-stone-200 text-stone-500 hover:bg-stone-100"
        }`}
        title={
          active
            ? `${label}排序·${asc ? "升序" : "降序"}（点击切换方向）`
            : `按${label}排序`
        }
      >
        <Icon className="w-4 h-4" />
      </button>
    );
  };

  return (
    <div ref={paneRef} className="overflow-y-auto h-full bg-white rounded-2xl border border-stone-200/80 shadow-sm" style={{ width, minWidth: 200 }}>
      {/* 栏头：全文检索 + 排序（吸顶，滚动不丢） */}
      <div className="sticky top-0 z-10 bg-stone-50/80 backdrop-blur border-b border-stone-200/80 p-2 space-y-1.5">
        <input
          value={filter.query}
          onChange={(e) => onChange({ ...filter, query: e.target.value })}
          placeholder="全文检索（中文/公式/LaTeX/题号）"
          className="w-full px-2.5 py-1.5 border border-stone-200 rounded-lg text-sm bg-white shadow-sm outline-none focus:border-blue-300 focus:ring-2 focus:ring-blue-100"
        />
        <div className="flex items-center gap-1">
          <span className="text-[11px] text-stone-400 flex-1 pl-0.5">
            {/* v0.42.8 total = 后端 COUNT 真实命中数；items 最多 500 条，超出标注截断 */}
            {total != null && total > items.length
              ? `${total} 题（显示前 ${items.length} 道）`
              : `${total ?? items.length} 题`}
            {checked.size > 0 && ` · 已选 ${checked.size}`}
          </span>
          {checked.size === 0 ? (
            <button
              onClick={onCheckAll}
              className="px-1.5 py-1 rounded border border-stone-300 text-[11px] text-stone-500 hover:bg-stone-100"
              title="勾选当前全部结果"
            >
              全选
            </button>
          ) : (
            <>
              <button
                onClick={onBatchEdit}
                className="px-2 py-1 rounded-lg border border-blue-500 bg-blue-500 text-[11px] text-white font-medium hover:bg-blue-600"
                title="统一修改勾选题的 frontmatter（来源/难度/题型/分值）"
              >
                批量修改
              </button>
              <button
                onClick={onGenerateAnswers}
                disabled={answerProg !== null}
                className="px-2 py-1 rounded-lg border border-emerald-600 bg-emerald-600 text-[11px] text-white font-medium hover:bg-emerald-500 disabled:opacity-50"
                title="用大语言模型为勾选题中「没有答案」的题目生成参考答案（已有答案的跳过）"
              >
                {answerProg ? "生成中…" : "生成答案"}
              </button>
              <button
                onClick={onCheckNone}
                className="px-1.5 py-1 rounded border border-stone-300 text-[11px] text-stone-500 hover:bg-stone-100"
                title="清空勾选"
              >
                清除
              </button>
            </>
          )}
          {sortBtn("updated", IconClockAsc, IconClockDesc, "更新日期")}
          {sortBtn("created", IconCalendarAsc, IconCalendarDesc, "添加日期")}
          {sortBtn("difficulty", IconStarAsc, IconStarDesc, "难度")}
          {sortBtn("source", IconSourceAsc, IconSourceDesc, "来源")}
        </div>
        {answerProg && (
          <div className="space-y-0.5">
            <div className="flex justify-between text-[11px] text-emerald-600">
              <span>{answerProg.message}</span>
              <span>
                {answerProg.done}/{answerProg.total}
              </span>
            </div>
            <div className="h-1.5 rounded-full bg-stone-200 overflow-hidden">
              <div
                className="h-full bg-emerald-500 transition-all"
                style={{ width: `${answerProg.total ? Math.round((answerProg.done / answerProg.total) * 100) : 0}%` }}
              />
            </div>
          </div>
        )}
      </div>
      {items.length === 0 && (
        <div className="p-6 text-sm text-stone-400 text-center">没有匹配的题目</div>
      )}
      {items.slice(0, visible).map((q) => (
        <MemoQuestionRow
          key={q.id}
          q={q}
          isSelected={selectedId === q.id}
          isChecked={checked.has(q.id)}
          checked={checked}
          onSelect={onSelect}
          onToggleCheck={onToggleCheck}
        />
      ))}
      {visible < items.length && (
        <div ref={sentinelRef} className="p-3 text-center text-xs text-stone-400">
          向下滚动加载更多（{Math.min(visible, items.length)}/{items.length}）
        </div>
      )}
    </div>
  );
}
