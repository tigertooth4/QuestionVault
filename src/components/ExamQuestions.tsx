import { useEffect, useRef, useState } from "react";
import { api, type ExamSpec, type ImageUpload, type QuestionDoc, type QuestionSummary } from "../lib/api";
import { scoreTotal, splitStemAnswer } from "../lib/parseDoc";
import DraggableModal from "./DraggableModal";
import Markdown from "./Markdown";
import QuestionEditor from "./QuestionEditor";
import Qid from "./Qid";
import { IconChevronDown, IconChevronUp, IconEdit, IconRefresh, IconTrash } from "./icons";

/** v0.20.0 试卷题目编辑器：展开显示每题题干，支持 ↑↓ 排序 / 更换 / 移出 / 分值设定，改动即保存。 */
export function ExamQuestionList({ exam, onChanged }: { exam: ExamSpec; onChanged: () => void }) {
  const [docs, setDocs] = useState<Map<string, QuestionDoc>>(new Map());
  const [replIdx, setReplIdx] = useState<number | null>(null);
  const [cands, setCands] = useState<QuestionSummary[]>([]);
  /** v0.30.0 分值编辑草稿（下标 → 输入值），失焦 / 回车才落盘 */
  const [drafts, setDrafts] = useState<Record<number, string>>({});
  /** v0.30.0 题目列表高度可拖拽调整（记忆在 localStorage） */
  const [listH, setListH] = useState(() => {
    const v = Number(localStorage.getItem("qv.examListH"));
    return Number.isFinite(v) && v >= 140 && v <= 900 ? v : 320;
  });
  /** v0.30.2 编辑此题（QuestionEditor 弹窗）与保存方式选择 */
  const [editing, setEditing] = useState<{ id: string; doc: QuestionDoc } | null>(null);
  const [pending, setPending] = useState<{ doc: QuestionDoc; images: ImageUpload[] } | null>(null);
  const [editorMeta, setEditorMeta] = useState<{ chapters: string[]; qtypes: string[] }>({ chapters: [], qtypes: [] });
  const [savingEdit, setSavingEdit] = useState(false);

  const scores = exam.scores ?? [];
  const overrides = exam.overrides ?? {};

  // v0.38.0：exam.question_ids / overrides 渲染期可能是新数组、新对象字面量
  // （exam.overrides ?? {} 每次渲染都是新 {}），直接作 effect 依赖会形成
  // 「渲染 → setDocs 新 Map → 再渲染 → 依赖又变」的死循环（CPU 持续 100%、
  // 每题 KaTeX 反复重渲染）。改为键值依赖，effect 内还原。
  const idsKey = exam.question_ids.join(" ");
  const overridesKey = JSON.stringify(overrides);
  useEffect(() => {
    let dead = false;
    (async () => {
      const ids = idsKey ? idsKey.split(" ") : [];
      const ov: Record<string, string> = overridesKey ? JSON.parse(overridesKey) : {};
      const m = new Map<string, QuestionDoc>();
      for (const id of ids) {
        try {
          const r = await api.getQuestion(id);
          if (!r) continue;
          // v0.30.2 本卷覆盖优先：「仅保存到本卷」的修改不回写题库，只在这里与导出时生效
          const body = ov[id] ?? r.doc.body;
          m.set(id, { ...r.doc, body });
        } catch {
          /* 题目可能已删除，忽略 */
        }
      }
      if (!dead) setDocs(m);
    })();
    return () => {
      dead = true;
    };
  }, [idsKey, overridesKey]);

  /** 统一落盘：题目顺序 + 分值 + 本卷输出目录一起写（后端 UPSERT 整体替换）。
   *  overrides 传 null = 保持本卷已有覆盖不动（后端语义） */
  const persist = async (ids: string[], newScores?: string[], newOverrides?: Record<string, string> | null) => {
    try {
      await api.updateExam(exam.id, exam.name, ids, newScores ?? scores, exam.out_dir ?? null, newOverrides ?? null);
      onChanged();
    } catch (e) {
      alert(`保存试卷失败：${e}`);
    }
  };

  const move = (i: number, d: -1 | 1) => {
    const ids = [...exam.question_ids];
    const j = i + d;
    if (j < 0 || j >= ids.length) return;
    [ids[i], ids[j]] = [ids[j], ids[i]];
    const sc = [...scores];
    [sc[i], sc[j]] = [sc[j] ?? "", sc[i] ?? ""];
    persist(ids, sc);
  };

  const removeAt = (i: number) => {
    const sc = scores.filter((_, k) => k !== i);
    persist(
      exam.question_ids.filter((_, k) => k !== i),
      sc,
    );
  };

  /** v0.30.0 提交某题分值（失焦 / 回车）：支持 "6+4" 小题细分，空 = 清除 */
  const commitScore = (i: number) => {
    const raw = (drafts[i] ?? "").trim();
    const cur = (scores[i] ?? "").trim();
    if (raw === cur) {
      setDrafts((d) => {
        const n = { ...d };
        delete n[i];
        return n;
      });
      return;
    }
    const sc = exam.question_ids.map((_, k) => (k === i ? raw : scores[k] ?? ""));
    persist(exam.question_ids, sc);
    setDrafts((d) => {
      const n = { ...d };
      delete n[i];
      return n;
    });
  };

  const openPicker = async (i: number) => {
    const cur = docs.get(exam.question_ids[i]);
    try {
      const all = await api.search("", cur?.meta.chapter ? { chapters: [cur.meta.chapter] } : {});
      setCands(all.filter((s) => !exam.question_ids.includes(s.id)).slice(0, 50));
      setReplIdx(replIdx === i ? null : i);
    } catch (e) {
      alert(`加载候选题目失败：${e}`);
    }
  };

  const doReplace = (i: number, newId: string) => {
    const ids = [...exam.question_ids];
    ids[i] = newId;
    persist(ids, scores);
    setReplIdx(null);
  };

  // ---------- v0.30.2 编辑此题：可选择「更新题库源文件」或「仅保存到本卷」 ----------
  const openEdit = async (id: string) => {
    try {
      const [rec, stats] = await Promise.all([api.getQuestion(id), api.vaultStats()]);
      if (!rec) return alert("未找到该题（可能已删除）");
      setEditorMeta({ chapters: stats.chapters.map((c) => c.chapter), qtypes: stats.qtypes });
      // 若本题已有本卷覆盖，编辑的是覆盖内容
      setEditing({ id, doc: { ...rec.doc, body: overrides[id] ?? rec.doc.body } });
    } catch (e) {
      alert(String(e));
    }
  };

  /** 方式一：回写题库源文件（所有引用这道题的地方都同步），并清掉本卷旧的覆盖 */
  const saveToSource = async (doc: QuestionDoc, images: ImageUpload[]) => {
    if (!editing) return;
    setSavingEdit(true);
    try {
      await api.updateQuestion(editing.id, doc, images);
      const ov = { ...overrides };
      delete ov[editing.id];
      await persist(exam.question_ids, scores, ov);
      setPending(null);
      setEditing(null);
      onChanged();
    } catch (e) {
      alert(String(e));
    } finally {
      setSavingEdit(false);
    }
  };

  /** 方式二：只改本卷——覆盖存进试卷记录，导出/显示用覆盖稿，题库源文件不动 */
  const saveLocalOnly = async (doc: QuestionDoc, images: ImageUpload[]) => {
    if (!editing) return;
    if (images.length > 0) {
      if (!window.confirm("「仅保存到本卷」不会保存粘贴的图片（图片要落盘只能更新题库源文件）。继续吗？")) return;
    }
    setSavingEdit(true);
    try {
      await persist(exam.question_ids, scores, { ...overrides, [editing.id]: doc.body });
      setPending(null);
      setEditing(null);
      onChanged();
    } catch (e) {
      alert(String(e));
    } finally {
      setSavingEdit(false);
    }
  };

  const iconBtn =
    "px-1.5 py-1 rounded border border-stone-300 text-xs text-stone-500 hover:bg-stone-50 disabled:opacity-30";

  /** 列表底部拖拽手柄：调整题目列表高度 */
  const listRef = useRef<HTMLDivElement>(null);
  const startListResize = (e: React.MouseEvent) => {
    e.preventDefault();
    const startY = e.clientY;
    const startH = listH;
    let lastH = startH;
    const onMove = (ev: MouseEvent) => {
      lastH = Math.min(900, Math.max(140, startH + (ev.clientY - startY)));
      setListH(lastH);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      localStorage.setItem("qv.examListH", String(lastH));
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  return (
    <div className="mt-2 border-t border-stone-100">
      <div ref={listRef} className="divide-y divide-stone-100 overflow-y-auto" style={{ height: listH }}>
        {exam.question_ids.map((qid, i) => {
          const doc = docs.get(qid);
          const meta = doc?.meta;
          const stem = doc ? splitStemAnswer(doc.body).stem : "";
          const d = meta?.difficulty ?? null;
          const scoreVal = drafts[i] ?? scores[i] ?? "";
          const total = scoreTotal(scoreVal);
          return (
            <div key={qid} className="flex gap-2 px-1 py-2">
              {/* v0.30.0：题号 + 分值（显示在「第 x 题」正下方，显眼位置） */}
              <div className="w-16 shrink-0 pt-0.5">
                {/* v0.30.4：题号凸显（用户反馈此前太浅）——加粗加深，深浅主题都醒目 */}
                <div className="text-xs font-bold text-stone-800">第 {i + 1} 题</div>
                {/* v0.38.9：题号可点击复制完整编号 */}
                <Qid id={qid} className="text-[10px] text-stone-400 block truncate" />
                {/* v0.38.5：「分」字常驻框内作视觉后缀（不进入输入值，解析不受影响） */}
                <div className="relative mt-0.5">
                  <input
                    value={scoreVal}
                    onChange={(e) => setDrafts((dr) => ({ ...dr, [i]: e.target.value }))}
                    onBlur={() => commitScore(i)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                    }}
                    placeholder="分值"
                    title='本题分值，支持小题细分，如 "6+4"；留空则不设'
                    className={`w-full pl-1 pr-4 py-0.5 border rounded text-[11px] outline-none focus:border-blue-300 ${
                      scoreVal.trim()
                        ? total != null
                          ? "border-amber-300 text-amber-600 font-medium bg-amber-50/60"
                          : "border-red-300 text-red-500"
                        : "border-stone-200 text-stone-400"
                    }`}
                  />
                  <span
                    className={`absolute right-1 top-1/2 -translate-y-1/2 text-[10px] pointer-events-none select-none ${
                      scoreVal.trim() ? (total != null ? "text-amber-500/80" : "text-red-400") : "text-stone-300"
                    }`}
                  >
                    分
                  </span>
                </div>
                {/* v0.38.6：纯数字时下方合计与框内内容完全重复，隐藏；
                    仅算式（如 6+4）显示算出的总分，非法输入显示「无法解析」 */}
                {scoreVal.trim() && !/^\d+(\.\d+)?$/.test(scoreVal.trim()) && (
                  <div className={`mt-0.5 text-[11px] font-medium ${total != null ? "text-amber-600" : "text-red-500"}`}>
                    {total != null ? `= ${total} 分` : "无法解析"}
                  </div>
                )}
              </div>
              <div className="flex-1 min-w-0">
                {meta && (
                  <div className="flex flex-wrap items-center gap-1 text-[11px] text-stone-500 mb-0.5">
                    {meta.type && <span className="px-1.5 rounded bg-stone-100">{meta.type}</span>}
                    {meta.chapter && <span className="px-1.5 rounded bg-stone-100">{meta.chapter}</span>}
                    {d != null && (
                      <span className="text-amber-500">
                        {"★".repeat(d)}
                        <span className="text-amber-200">{"★".repeat(5 - d)}</span>
                      </span>
                    )}
                    {meta.score != null && <span className="text-blue-600">{meta.score} 分</span>}
                    {overrides[qid] && (
                      <span className="text-amber-600" title="本题在试卷管理里被改过，且未回写题库源文件；导出以本卷修改为准">
                        本卷已改
                      </span>
                    )}
                  </div>
                )}
                {doc ? (
                  /* v0.40.4 试卷题目预览显示真图（按题 id 读题目目录） */
                  <Markdown body={stem} lite questionId={qid} />
                ) : (
                  <span className="text-xs text-stone-400">{docs.size === 0 ? "加载中…" : "未找到该题（可能已删除）"}</span>
                )}
                {replIdx === i && (
                  <div className="mt-1 flex items-center gap-1.5">
                    <select
                      autoFocus
                      defaultValue=""
                      onChange={(e) => e.target.value && doReplace(i, e.target.value)}
                      className="flex-1 px-2 py-1.5 border border-blue-300 rounded text-sm bg-white"
                    >
                      <option value="" disabled>
                        {cands.length > 0 ? `选择替换题目（${cands.length} 道候选）` : "该章节暂无可替换题目"}
                      </option>
                      {cands.map((c) => (
                        <option key={c.id} value={c.id}>
                          [{c.qtype ?? "?"}] {c.snippet.replace(/\s+/g, " ").slice(0, 60)}
                        </option>
                      ))}
                    </select>
                    <button onClick={() => setReplIdx(null)} className={iconBtn}>取消</button>
                  </div>
                )}
              </div>
              {/* v0.37.3：单字中文按钮图标化（换/改/删 + 上移/下移），悬停看中文提示 */}
              <div className="flex flex-col gap-0.5 shrink-0">
                <button onClick={() => move(i, -1)} disabled={i === 0} title="上移" className={iconBtn}>
                  <IconChevronUp className="w-3.5 h-3.5" />
                </button>
                <button onClick={() => move(i, 1)} disabled={i === exam.question_ids.length - 1} title="下移" className={iconBtn}>
                  <IconChevronDown className="w-3.5 h-3.5" />
                </button>
                <button onClick={() => openPicker(i)} title="更换此题" className={iconBtn}>
                  <IconRefresh className="w-3.5 h-3.5" />
                </button>
                {/* v0.30.2：临时改题，可选择「更新题库源文件」或「仅保存到本卷」 */}
                <button onClick={() => void openEdit(qid)} title="编辑此题（可选择是否更新题库源文件）" className={iconBtn}>
                  <IconEdit className="w-3.5 h-3.5" />
                </button>
                <button onClick={() => removeAt(i)} title="从试卷中移出" className={`${iconBtn} border-red-200 text-red-500 hover:bg-red-50`}>
                  <IconTrash className="w-3.5 h-3.5" />
                </button>
              </div>
            </div>
          );
        })}
      </div>
      {/* v0.30.0：拖这里调整题目列表高度 */}
      <div
        onMouseDown={startListResize}
        title="拖动调整题目列表高度"
        className="h-2 cursor-row-resize group flex items-center justify-center"
      >
        <div className="w-10 h-1 rounded-full bg-stone-200/80 group-hover:bg-blue-300 group-active:bg-blue-400 transition-colors" />
      </div>

      {/* v0.30.2 编辑此题弹窗（与题库管理同一编辑器） */}
      {editing && (
        <DraggableModal onClose={() => { setEditing(null); setPending(null); }} width={860} maxHeight="92vh">
          <QuestionEditor
            title="编辑此题"
            initial={editing.doc}
            chapters={editorMeta.chapters}
            qtypes={editorMeta.qtypes}
            saving={savingEdit}
            onClose={() => { setEditing(null); setPending(null); }}
            onSave={(doc, images) => setPending({ doc, images })}
          />
        </DraggableModal>
      )}

      {/* 保存方式选择：回写题库源文件 / 仅本卷 */}
      {pending && editing && (
        <div
          className="fixed inset-0 z-[60] flex items-center justify-center bg-black/30"
          onClick={() => !savingEdit && setPending(null)}
        >
          <div className="bg-white rounded-xl shadow-xl p-4 w-80 text-stone-800" onClick={(e) => e.stopPropagation()}>
            <div className="text-sm font-medium mb-1">保存修改的方式</div>
            <div className="text-xs text-stone-500 mb-3 leading-relaxed">
              「仅保存到本卷」只影响这份试卷的显示与导出，题库源文件保持原样；
              「更新题库源文件」则所有用到这道题的地方都跟着变。
            </div>
            <div className="flex flex-col gap-2">
              <button
                onClick={() => void saveToSource(pending.doc, pending.images)}
                disabled={savingEdit}
                className="px-3 py-2 rounded-lg bg-stone-800 text-white text-xs hover:bg-stone-700 disabled:opacity-40"
              >
                {savingEdit ? "保存中…" : "更新题库源文件"}
              </button>
              <button
                onClick={() => void saveLocalOnly(pending.doc, pending.images)}
                disabled={savingEdit}
                className="px-3 py-2 rounded-lg border border-amber-300 text-amber-700 text-xs hover:bg-amber-50 disabled:opacity-40"
              >
                仅保存到本卷
              </button>
              <button
                onClick={() => setPending(null)}
                disabled={savingEdit}
                className="px-3 py-2 rounded-lg border border-stone-300 text-stone-500 text-xs hover:bg-stone-50 disabled:opacity-40"
              >
                返回继续编辑
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
