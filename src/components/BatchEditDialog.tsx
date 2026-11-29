import { useEffect, useState } from "react";
import { api, type BatchEditOp } from "../lib/api";
import DraggableModal from "./DraggableModal";

const FIXED_SOURCES = ["教科书", "习题集", "网络资源", "试卷", "竞赛", "考研真题", "自拟题目", "其它"];

/**
 * 批量修改对话框：对勾选的题目统一修改 frontmatter。
 * 每项操作独立勾选——勾上才生效；「设置为」与「清空」二选一。
 */
export default function BatchEditDialog({
  ids,
  qtypes,
  onClose,
  onDone,
}: {
  ids: string[];
  qtypes: string[];
  onClose: () => void;
  /** 应用成功后由父级刷新列表/统计 */
  onDone: () => void;
}) {
  const [customSources, setCustomSources] = useState<string[]>([]);
  /** v0.38.7 题库级自定义大类（.qb/vault.json） */
  const [vaultCats, setVaultCats] = useState<string[]>([]);
  // 来源
  const [srcOn, setSrcOn] = useState(false);
  const [srcMode, setSrcMode] = useState<"set" | "clear">("set");
  const [srcValue, setSrcValue] = useState("");
  const [srcDetailValue, setSrcDetailValue] = useState("");
  // 难度
  const [diffOn, setDiffOn] = useState(false);
  const [diffMode, setDiffMode] = useState<"set" | "clear">("set");
  const [diffValue, setDiffValue] = useState(3);
  // 题型
  const [typeOn, setTypeOn] = useState(false);
  const [typeMode, setTypeMode] = useState<"set" | "clear">("set");
  const [typeValue, setTypeValue] = useState("");
  // 分值
  const [stripScore, setStripScore] = useState(false);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<string | null>(null);

  useEffect(() => {
    api
      .getSettings()
      .then((s) => setCustomSources(s.custom_sources ?? []))
      .catch(() => {});
    api.vaultSourceCategories().then(setVaultCats).catch(() => {});
  }, []);

  // ESC 关闭（与全局对话框一致）
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, [onClose]);

  const anyOp = srcOn || diffOn || typeOn || stripScore;

  const apply = async () => {
    if (!anyOp || busy) return;
    if (srcOn && srcMode === "set" && !srcValue.trim()) {
      setError("请填写要设置的来源，或改用「清空来源」");
      return;
    }
    if (typeOn && typeMode === "set" && !typeValue.trim()) {
      setError("请填写要设置的题型，或改用「清空题型」");
      return;
    }
    const op: BatchEditOp = {};
    if (srcOn) {
      if (srcMode === "set") {
        op.set_source = srcValue.trim();
        if (srcDetailValue.trim()) op.set_source_detail = srcDetailValue.trim();
      } else {
        op.clear_source = true;
        op.clear_source_detail = true;
      }
    }
    if (diffOn) {
      if (diffMode === "set") op.set_difficulty = diffValue;
      else op.clear_difficulty = true;
    }
    if (typeOn) {
      if (typeMode === "set") op.set_qtype = typeValue.trim();
      else op.clear_qtype = true;
    }
    if (stripScore) op.strip_score = true;
    setBusy(true);
    setError(null);
    try {
      const n = await api.batchEditQuestions(ids, op);
      setResult(`已修改 ${n} 题（无变化的题目未计入）`);
      onDone();
      setTimeout(onClose, 900);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  /** 模式切换按钮组：设置为 / 清空 */
  const modeBtns = (
    mode: "set" | "clear",
    setMode: (m: "set" | "clear") => void,
  ) => (
    <span className="inline-flex rounded border border-stone-300 overflow-hidden text-xs shrink-0">
      <button
        onClick={() => setMode("set")}
        className={`px-2 py-1 ${mode === "set" ? "bg-stone-800 text-white" : "text-stone-500 hover:bg-stone-100"}`}
      >
        设置为
      </button>
      <button
        onClick={() => setMode("clear")}
        className={`px-2 py-1 border-l border-stone-300 ${mode === "clear" ? "bg-stone-800 text-white" : "text-stone-500 hover:bg-stone-100"}`}
      >
        清空
      </button>
    </span>
  );

  return (
    <DraggableModal
      title={`批量修改（已选 ${ids.length} 题）`}
      onClose={onClose}
      width={480}
      maxHeight="85vh"
    >
        <div className="p-4 space-y-3.5 overflow-y-auto text-sm">
          {/* 来源 */}
          <label className="flex items-start gap-2.5">
            <input
              type="checkbox"
              checked={srcOn}
              onChange={(e) => setSrcOn(e.target.checked)}
              className="mt-1.5"
            />
            <span className="flex-1 space-y-1.5">
              <span className="block text-xs font-medium text-stone-600">题目来源</span>
              <span className="flex items-center gap-2 flex-wrap">
                {modeBtns(srcMode, setSrcMode)}
                {srcMode === "set" && (
                  <>
                    <input
                      value={srcValue}
                      onChange={(e) => setSrcValue(e.target.value)}
                      placeholder="选择或输入来源"
                      list="qv-batch-sources"
                      className="flex-1 min-w-40 px-2 py-1 border border-stone-300 rounded text-xs"
                    />
                    <datalist id="qv-batch-sources">
                      {[...FIXED_SOURCES.filter((s) => s !== "其它"), ...vaultCats, ...customSources].map(
                        (s) => (
                          <option key={s} value={s} />
                        ),
                      )}
                    </datalist>
                    <input
                      value={srcDetailValue}
                      onChange={(e) => setSrcDetailValue(e.target.value)}
                      placeholder="来源详细说明（书名/年代/赛事，可留空）"
                      className="w-full px-2 py-1 border border-stone-300 rounded text-xs"
                    />
                  </>
                )}
              </span>
            </span>
          </label>

          {/* 难度 */}
          <label className="flex items-start gap-2.5">
            <input
              type="checkbox"
              checked={diffOn}
              onChange={(e) => setDiffOn(e.target.checked)}
              className="mt-1.5"
            />
            <span className="flex-1 space-y-1.5">
              <span className="block text-xs font-medium text-stone-600">难度</span>
              <span className="flex items-center gap-2">
                {modeBtns(diffMode, setDiffMode)}
                {diffMode === "set" && (
                  <select
                    value={diffValue}
                    onChange={(e) => setDiffValue(Number(e.target.value))}
                    className="px-2 py-1 border border-stone-300 rounded text-xs"
                  >
                    {[1, 2, 3, 4, 5].map((d) => (
                      <option key={d} value={d}>
                        {"★".repeat(d)}
                        {"☆".repeat(5 - d)}（{d}）
                      </option>
                    ))}
                  </select>
                )}
              </span>
            </span>
          </label>

          {/* 题型 */}
          <label className="flex items-start gap-2.5">
            <input
              type="checkbox"
              checked={typeOn}
              onChange={(e) => setTypeOn(e.target.checked)}
              className="mt-1.5"
            />
            <span className="flex-1 space-y-1.5">
              <span className="block text-xs font-medium text-stone-600">题型</span>
              <span className="flex items-center gap-2">
                {modeBtns(typeMode, setTypeMode)}
                {typeMode === "set" && (
                  <>
                    <input
                      value={typeValue}
                      onChange={(e) => setTypeValue(e.target.value)}
                      placeholder="如：计算题 / 证明题"
                      list="qv-batch-qtypes"
                      className="flex-1 min-w-40 px-2 py-1 border border-stone-300 rounded text-xs"
                    />
                    <datalist id="qv-batch-qtypes">
                      {qtypes.map((t) => (
                        <option key={t} value={t} />
                      ))}
                    </datalist>
                  </>
                )}
              </span>
            </span>
          </label>

          {/* 分值 */}
          <label className="flex items-start gap-2.5">
            <input
              type="checkbox"
              checked={stripScore}
              onChange={(e) => setStripScore(e.target.checked)}
              className="mt-1.5"
            />
            <span className="flex-1">
              <span className="block text-xs font-medium text-stone-600">去除分值信息</span>
              <span className="block text-[11px] text-stone-400 mt-0.5">
                清掉 frontmatter 里的 score 字段，并剥掉正文开头的「（本题 5 分）」「(5
                points)」等标记
              </span>
            </span>
          </label>
        </div>

        <div className="px-4 py-3 border-t border-stone-200 space-y-2">
          {error && <div className="text-xs text-red-500">{error}</div>}
          {result && <div className="text-xs text-emerald-600">{result}</div>}
          <div className="flex items-center justify-end gap-2">
            <button
              onClick={onClose}
              className="px-3 py-1.5 rounded border border-stone-300 text-xs text-stone-600 hover:bg-stone-100"
            >
              关闭
            </button>
            <button
              onClick={apply}
              disabled={!anyOp || busy}
              className={`px-3 py-1.5 rounded text-xs text-white ${
                anyOp && !busy ? "bg-stone-800 hover:bg-stone-700" : "bg-stone-300"
              }`}
            >
              {busy ? "修改中…" : "应用修改"}
            </button>
          </div>
        </div>
    </DraggableModal>
  );
}
