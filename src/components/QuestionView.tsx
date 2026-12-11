import { useEffect, useState } from "react";
import { api, type QuestionDoc, type QuestionRecord, type SimilarHit } from "../lib/api";
import { parseQuestionDoc, splitStemAnswer } from "../lib/parseDoc";
import Markdown from "./Markdown";
import ConfirmDialog from "./ConfirmDialog";
import Qid from "./Qid";
import { IconCopy, IconEdit, IconTrash, IconWand } from "./icons";

export default function QuestionView({
  id,
  embedded,
  reloadToken,
  onOpenId,
  onChanged,
  onDeleted,
  onRequestEdit,
}: {
  id: string;
  /** inbox 模式：embedded 为完整文档文本（未入库），只读预览。 */
  embedded?: string | null;
  /** v0.24.2：外部数据变更信号（如批量生成答案完成），变化时重新加载当前题 */
  reloadToken?: number;
  onOpenId?: (id: string) => void;
  onChanged?: () => void;
  onDeleted?: () => void;
  /** 点击「编辑」时把当前文档交给外层，由外层打开编辑器面板。 */
  onRequestEdit?: (doc: QuestionDoc) => void;
}) {
  const [record, setRecord] = useState<QuestionRecord | null>(null);
  const [embeddedDoc, setEmbeddedDoc] = useState<QuestionDoc | null>(null);
  const [similar, setSimilar] = useState<SimilarHit[] | null>(null);
  /** 相似题 id → 完整题目（null = 加载中或取不到），用于直接展开预览比对 */
  const [similarDocs, setSimilarDocs] = useState<Record<string, QuestionRecord | null>>({});
  const [judging, setJudging] = useState<string | null>(null);
  const [judged, setJudged] = useState<Record<string, { relation: string; confidence: number } | { error: string }>>({});
  /** 删除需经应用内确认（window.confirm 在 Tauri WKWebView 不弹窗） */
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [generatingAnswer, setGeneratingAnswer] = useState(false);
  const [answerError, setAnswerError] = useState<string | null>(null);

  useEffect(() => {
    setRecord(null);
    setEmbeddedDoc(null);
    setSimilar(null);
    setSimilarDocs({});
    if (embedded != null) {
      // 轻量解析 frontmatter（共享解析器，足够预览用）
      setEmbeddedDoc(parseQuestionDoc(embedded));
      return;
    }
    api.getQuestion(id).then(setRecord).catch(() => setRecord(null));
  }, [id, embedded, reloadToken]);

  const doc = record?.doc ?? embeddedDoc;

  const findSimilar = async () => {
    setSimilar([]);
    setSimilarDocs({});
    setJudged({});
    const hits = await api.similarQuestions(id, 8);
    setSimilar(hits);
    // 逐题取回完整正文，直接在下方展开预览，便于逐条比对
    await Promise.all(
      hits.map(async (h) => {
        const rec = await api.getQuestion(h.id).catch(() => null);
        setSimilarDocs((d) => ({ ...d, [h.id]: rec }));
      }),
    );
  };

  if (!doc) {
    return (
      <div className="flex-1 flex items-center justify-center text-stone-400 text-sm">
        {embedded == null ? "选择题库中的题目" : ""}
      </div>
    );
  }
  const m = doc.meta;

  // 把正文切成「题干」与「答案」两段：`## 答案` 标题之前的全部留在题干区，
  // 答案（及其后的解析/备注）独立滚屏——滚答案不再带动题干。
  const { stem, answer } = splitStemAnswer(doc.body);

  /** 相似题推荐块（题干区 / 答案区共用的渲染函数）。 */
  const similarBlock = similar !== null && (
    <div className="mt-8">
      <div className="flex items-center gap-3 mb-3">
        <span className="text-[11px] font-medium tracking-widest text-stone-400 uppercase">相似题推荐</span>
        <span className="h-px flex-1 bg-stone-200" />
      </div>
      {similar.length === 0 ? (
        <div className="text-xs text-stone-400">
          暂无相似题（需先在题库管理中运行「相似题索引」，且本题已完成 embedding）
        </div>
      ) : (
        <div className="space-y-3">
          {similar.map((h) => {
            const rec = similarDocs[h.id];
            const pct = h.score * 100;
            const verdict = judged[h.id];
            return (
              <div key={h.id} className="rounded-xl border border-stone-200/80 bg-white overflow-hidden shadow-sm">
                <button
                  onClick={() => onOpenId?.(h.id)}
                  className="w-full flex items-center gap-2 px-3 py-2 bg-stone-50/80 hover:bg-stone-100 text-left"
                  title="点击打开该题"
                >
                  <span
                    className={`text-xs font-medium shrink-0 ${
                      h.score >= 0.8 ? "text-red-500" : h.score >= 0.6 ? "text-amber-500" : "text-stone-400"
                    }`}
                  >
                    {pct.toFixed(1)}%
                  </span>
                  <span className="text-[10px] px-1.5 py-0.5 rounded bg-stone-100 text-stone-500 shrink-0">
                    {{ same: "相同", variant: "变体", partial: "部分重合", related: "相关", different: "不同" }[h.relation ?? "related"]}
                  </span>
                  {rec ? (
                    <>
                      {rec.doc.meta.chapter && (
                        <span className="text-xs text-blue-600 truncate max-w-56">{rec.doc.meta.chapter}</span>
                      )}
                      {rec.doc.meta.type && (
                        <span className="text-xs px-1.5 py-0.5 rounded bg-stone-100 text-stone-600 shrink-0">
                          {rec.doc.meta.type}
                        </span>
                      )}
                      {rec.doc.meta.difficulty != null && (
                        <span className="text-xs text-amber-500 shrink-0">
                          {"★".repeat(rec.doc.meta.difficulty)}
                        </span>
                      )}
                    </>
                  ) : (
                    <span className="text-xs text-stone-300">加载预览…</span>
                  )}
                  <Qid id={h.id} className="text-[10px] text-stone-300 ml-auto shrink-0" />
                </button>
                <div className="px-3 py-1.5 border-t border-stone-100 flex items-center gap-2 text-[11px] text-stone-400">
                  <button
                    className="px-2 py-1 rounded border border-stone-200 hover:bg-stone-50 disabled:opacity-50"
                    disabled={judging !== null}
                    onClick={async () => {
                      setJudging(h.id);
                      try {
                        const result = await api.judgeSimilarity(id, h.id);
                        setJudged((d) => ({ ...d, [h.id]: result }));
                      }
                      catch (e) { setJudged((d) => ({ ...d, [h.id]: { error: String(e) } })); }
                      finally { setJudging(null); }
                    }}
                  >
                    {judging === h.id ? "终审中…" : "LLM 终审"}
                  </button>
                  {verdict && ("error" in verdict
                    ? <span className="text-red-500">{verdict.error}</span>
                    : <span>终审：{{ same: "同题", variant: "变体", partial: "部分重合", related: "相关", different: "不同" }[verdict.relation] ?? verdict.relation}（置信度 {Math.round(verdict.confidence * 100)}%）</span>)}
                </div>
                {rec && (
                  <div className="px-3 py-2 text-sm qv-md-lite max-h-72 overflow-y-auto [mask-image:linear-gradient(to_bottom,black_92%,transparent)]">
                    <Markdown body={rec.doc.body} lite questionId={rec.doc.meta.id ?? null} />
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );

  /** 元信息徽章栏（题干区顶部）：固定两排网格——属性各就各位，不再依次往下排。
      第一排：编号 | 题型 | 章节 | 难度 | 分值 | 来源 | AI 答案 | 收录日期
      第二排：知识点标签；第三排：题目操作按钮 */
  const metaBar = (
    <div className="mb-5 text-xs space-y-1.5">
      <div className="flex flex-wrap items-center gap-2">
        {/* v0.38.9：编号点击复制完整 id（短暂显示「已复制」） */}
        <Qid id={m.id ?? ""} className="px-2 py-1 rounded-lg bg-stone-800 text-white text-xs shadow-sm hover:text-white hover:bg-stone-700" />
        {m.type && <span className="px-2 py-1 rounded-lg bg-stone-200/80 text-stone-700">{m.type}</span>}
        {m.chapter && (
          <span className="px-2 py-1 rounded-lg bg-blue-50 text-blue-700 border border-blue-100 max-w-72 truncate" title={m.chapter}>
            {m.chapter}
          </span>
        )}
        {/* v0.38.9：难度用星级显示（悬停看 N/5） */}
        {m.difficulty != null && (
          <span className="px-2 py-1 rounded-lg bg-amber-50 text-amber-700 border border-amber-100" title={`难度 ${m.difficulty}/5`}>
            难度{" "}
            <span className="text-amber-500">
              {"★".repeat(m.difficulty)}
              <span className="text-amber-200">{"★".repeat(5 - m.difficulty)}</span>
            </span>
          </span>
        )}
        {m.score != null && (
          <span className="px-2 py-1 rounded-lg bg-emerald-50 text-emerald-700 border border-emerald-100">{m.score} 分</span>
        )}
        {(m.source || m.source_detail) && (
          <span
            className="px-2 py-1 rounded-lg bg-sky-50 text-sky-700 border border-sky-100 max-w-64 truncate"
            title={m.source_detail ? `来源：${m.source ?? ""} · ${m.source_detail}` : `来源：${m.source}`}
          >
            {m.source && <span className="font-medium">{m.source}</span>}
            {m.source && m.source_detail && <span className="text-sky-400 mx-1">·</span>}
            {m.source_detail && <span className="text-sky-600">{m.source_detail}</span>}
          </span>
        )}
        {m.answer_ai_generated && (
          <span
            className="px-2 py-1 rounded-lg bg-purple-50 text-purple-700 border border-purple-100"
            title="参考答案由 AI 生成，请人工核验"
          >
            AI 答案
          </span>
        )}
        {m.created && <span className="text-stone-400">收录 {m.created}</span>}
      </div>
      <div className="flex flex-wrap items-center gap-2">
        {(m.knowledge ?? []).length > 0 && (
          <>
            <span className="text-stone-400 shrink-0">知识点</span>
            {(m.knowledge ?? []).map((k) => (
              <span key={k} className="px-2 py-1 rounded-lg border border-stone-200 text-stone-500 bg-white" title={k}>
                {k}
              </span>
            ))}
          </>
        )}
      </div>
      {!embedded && (
        <div className="flex flex-wrap items-center gap-1.5">
          <button
            onClick={findSimilar}
            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg border border-stone-200 bg-white hover:bg-stone-50 shadow-sm"
          >
            <IconCopy className="w-3.5 h-3.5" />
            相似题
          </button>
          <button
            onClick={() => record && onRequestEdit?.(record.doc)}
            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg border border-stone-200 bg-white hover:bg-stone-50 shadow-sm"
          >
            <IconEdit className="w-3.5 h-3.5" />
            编辑
          </button>
          <button
            onClick={async () => {
              setAnswerError(null);
              setGeneratingAnswer(true);
              try {
                await api.generateAnswersStart([id]);
              } catch (e) {
                setAnswerError(String(e));
              } finally {
                setGeneratingAnswer(false);
              }
            }}
            disabled={generatingAnswer}
            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg border border-emerald-200 text-emerald-700 bg-white hover:bg-emerald-50 shadow-sm disabled:opacity-50"
            title="用大语言模型为本题生成参考答案（已有答案时跳过）"
          >
            <IconWand className="w-3.5 h-3.5" />
            {generatingAnswer ? "生成中…" : "生成答案"}
          </button>
          {answerError && <span className="text-red-500">{answerError}</span>}
          <button
            onClick={() => setConfirmingDelete(true)}
            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg border border-red-200 text-red-500 bg-white hover:bg-red-50 shadow-sm"
          >
            <IconTrash className="w-3.5 h-3.5" />
            删除
          </button>
        </div>
      )}
    </div>
  );

  if (answer === null) {
    // 没有「## 答案」分段：保持单滚动区，相似题跟在正文后
    return (
      <div className="flex-1 overflow-y-auto h-full">
        <div className="qv-detail-content max-w-3xl mx-auto px-7 py-6">
          {metaBar}
          <Markdown body={doc.body} questionId={embedded != null ? null : id} />
          {similarBlock}
        </div>
        {confirmingDelete && (
          <ConfirmDialog
            title="删除题目"
            message={`确定删除该题（${id.slice(0, 8)}…）？\n题目文件夹将一并移除，此操作无法撤销。`}
            confirmText="删除"
            danger
            onCancel={() => setConfirmingDelete(false)}
            onConfirm={async () => {
              setConfirmingDelete(false);
              await api.deleteQuestion(id);
              onDeleted?.();
            }}
          />
        )}
      </div>
    );
  }

  return (
    <div className="flex-1 flex flex-col h-full min-w-0">
      {/* 题干区：不随答案滚动（自身超高时独立滚） */}
      <div className="flex-none max-h-[55%] overflow-y-auto">
        <div className="qv-detail-content max-w-3xl mx-auto px-7 pt-6 pb-5">
          {metaBar}
          <Markdown body={stem} questionId={embedded != null ? null : id} />
        </div>
      </div>

      {/* 发丝分割线：带「答案」锚点标签 */}
      <div className="qv-detail-divider flex-none flex items-center gap-4 px-7">
        <span className="h-px flex-1 bg-stone-200/90" />
        <span className="text-[11px] font-medium tracking-[0.2em] text-stone-400 select-none">答 案</span>
        <span className="h-px flex-1 bg-stone-200/90" />
      </div>

      {/* 答案区：独立滚屏 */}
      <div className="flex-1 overflow-y-auto">
        <div className="qv-detail-content max-w-3xl mx-auto px-7 pt-4 pb-8">
          <Markdown body={answer} questionId={embedded != null ? null : id} />
          {similarBlock}
        </div>
      </div>

      {confirmingDelete && (
        <ConfirmDialog
          title="删除题目"
          message={`确定删除该题（${id.slice(0, 8)}…）？\n题目文件夹将一并移除，此操作无法撤销。`}
          confirmText="删除"
          danger
          onCancel={() => setConfirmingDelete(false)}
          onConfirm={async () => {
            setConfirmingDelete(false);
            await api.deleteQuestion(id);
            onDeleted?.();
          }}
        />
      )}
    </div>
  );
}
