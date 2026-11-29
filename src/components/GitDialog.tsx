import { useCallback, useEffect, useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, onGitCommit, type CommitInfo, type MergeOutcome, type RegisteredVault } from "../lib/api";
import DraggableModal from "./DraggableModal";

const ROW_H = 44;
const LANE_W = 18;

/** 布局：给每个提交分配轨道（lane），并算出穿行动线与父子连线。 */
function layoutGraph(commits: CommitInfo[]) {
  // waiting[lane] = 该轨道正在等待的提交（null = 空轨道）
  const waiting: (string | null)[] = [];
  const idxOf = new Map(commits.map((c, i) => [c.oid, i]));
  const rows = commits.map((c) => {
    // 进入本行时各轨道是否有线穿过
    const pass: boolean[] = waiting.map((w) => w !== null);
    let lane = waiting.findIndex((w) => w === c.oid);
    if (lane === -1) {
      lane = waiting.findIndex((w) => w === null);
      if (lane === -1) {
        waiting.push(null);
        lane = waiting.length - 1;
      }
    }
    waiting[lane] = null;
    const edges: { to: number; fromLane: number; toLane: number }[] = [];
    c.parents.forEach((p, pi) => {
      let pl = lane;
      if (pi > 0) {
        // 合并的第二个父提交：占用一条（尽量复用的）轨道
        pl = waiting.findIndex((w) => w === p);
        if (pl === -1) {
          pl = waiting.findIndex((w) => w === null);
          if (pl === -1) {
            waiting.push(null);
            pl = waiting.length - 1;
          }
        }
      }
      waiting[pl] = p;
      edges.push({ to: idxOf.get(p) ?? -1, fromLane: lane, toLane: pl });
    });
    return { commit: c, lane, pass, edges };
  });
  return { rows, lanes: Math.max(1, waiting.length) };
}

function fmtTime(t: number): string {
  return new Date(t * 1000).toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** 版本历史对话框：横向分支图 + 恢复 / 手动提交 / fork / 合并。 */
export default function GitDialog({
  currentPath,
  onClose,
  onVaultChanged,
}: {
  currentPath: string | null;
  onClose: () => void;
  onVaultChanged: () => void;
}) {
  const [commits, setCommits] = useState<CommitInfo[]>([]);
  const [loading, setLoading] = useState(true);
  const [notice, setNotice] = useState<string | null>(null);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  // fork 表单
  const [forkDest, setForkDest] = useState("");
  const [forkName, setForkName] = useState("");
  // 合并表单
  const [vaults, setVaults] = useState<RegisteredVault[]>([]);
  const [mergeTarget, setMergeTarget] = useState("");
  const [mergeFavor, setMergeFavor] = useState<"auto" | "ours" | "theirs">("auto");
  const [mergeResult, setMergeResult] = useState<MergeOutcome | null>(null);

  const refresh = useCallback(() => {
    setLoading(true);
    api
      .gitHistory(300)
      .then(setCommits)
      .catch((e) => setNotice(`读取历史失败：${e}`))
      .finally(() => setLoading(false));
  }, []);

  useEffect(() => {
    refresh();
    api.listVaults().then(setVaults).catch(() => {});
    let off: (() => void) | undefined;
    void onGitCommit(() => refresh()).then((fn) => {
      off = fn;
    });
    return () => off?.();
  }, [refresh]);

  const { rows, lanes } = useMemo(() => layoutGraph(commits), [commits]);
  /** 当前 HEAD 在列表中的行号（回溯后「未来」提交排在它前面，不再默认第 0 行） */
  const headIdx = commits.findIndex((c) => c.on_head);
  const graphW = lanes * LANE_W + 10;
  const cx = (lane: number) => lane * LANE_W + LANE_W / 2;
  const cy = (i: number) => i * ROW_H + ROW_H / 2;

  const doCommit = async () => {
    setBusy(true);
    try {
      const short = await api.gitCommit(message);
      setNotice(short ? `已记录提交 ${short}` : "没有改动需要记录");
      setMessage("");
      refresh();
    } catch (e) {
      setNotice(`提交失败：${e}`);
    } finally {
      setBusy(false);
    }
  };

  const doReset = async (c: CommitInfo) => {
    if (!window.confirm(`恢复到 ${c.short}「${c.message}」？\n当前未记录的文件改动会被覆盖；之后的提交仍保留在历史中。`)) return;
    setBusy(true);
    try {
      await api.gitReset(c.oid);
      setNotice(`已恢复到 ${c.short}`);
      refresh();
      onVaultChanged();
    } catch (e) {
      setNotice(`恢复失败：${e}`);
    } finally {
      setBusy(false);
    }
  };

  const pickForkDir = async () => {
    const d = await open({ title: "选择 fork 存放位置（选父目录，会在其中新建子目录）", directory: true });
    if (!d) return;
    const parent = String(d);
    setForkDest(parent);
    if (!forkName) {
      const base = currentPath?.split("/").filter(Boolean).pop() ?? "题库";
      setForkName(`${base}-fork`);
    }
  };

  const doFork = async () => {
    if (!forkDest.trim()) {
      setNotice("请先选择 fork 的存放目录");
      return;
    }
    if (!forkName.trim()) {
      setNotice("请填写 fork 的名称");
      return;
    }
    const dest = `${forkDest.replace(/\/+$/, "")}/${forkName.trim()}`;
    if (!window.confirm(`把当前题库 fork 到\n${dest}\n？\n新仓库会注册进题库切换列表。`)) return;
    setBusy(true);
    try {
      await api.gitFork(dest, forkName.trim());
      setNotice(`已 fork 到 ${dest}（可在题库切换中选择）`);
      setForkDest("");
      setForkName("");
      api.listVaults().then(setVaults).catch(() => {});
    } catch (e) {
      setNotice(`fork 失败：${e}`);
    } finally {
      setBusy(false);
    }
  };

  const doMerge = async () => {
    if (!mergeTarget) {
      setNotice("请选择要合并的题库");
      return;
    }
    setBusy(true);
    setMergeResult(null);
    try {
      const outcome = await api.gitMerge(mergeTarget, mergeFavor);
      setMergeResult(outcome);
      if (outcome.merged) {
        setNotice(outcome.commit ? `合并完成（提交 ${outcome.commit}）` : "合并完成");
        refresh();
        onVaultChanged();
      } else if (outcome.conflicts.length === 0) {
        setNotice("两个仓库内容一致，无需合并");
      } else {
        setNotice(`有 ${outcome.conflicts.length} 个文件冲突，未做任何改动`);
      }
    } catch (e) {
      setNotice(`合并失败：${e}`);
    } finally {
      setBusy(false);
    }
  };

  const mergeCandidates = vaults.filter((v) => v.path !== currentPath);

  return (
    <DraggableModal
      title="版本历史"
      subtitle="本地 git 记录：题目确认入库时自动提交，可随时恢复"
      onClose={onClose}
      width={860}
      maxHeight="90vh"
      className="h-[620px]"
    >
      {notice && (
          <div className="px-4 py-1.5 text-xs bg-amber-50 text-amber-700 border-b border-amber-100 shrink-0 flex items-center gap-2">
            <span className="flex-1">{notice}</span>
            <button onClick={() => setNotice(null)} className="text-amber-400 hover:text-amber-600">✕</button>
          </div>
        )}

        {/* 手动提交 */}
        <div className="flex items-center gap-2 px-4 py-2 border-b border-stone-100 shrink-0">
          <input
            value={message}
            onChange={(e) => setMessage(e.target.value)}
            placeholder="记录当前状态（可选填写说明，留空自动命名）"
            className="flex-1 px-2.5 py-1.5 border border-stone-300 rounded text-sm"
            onKeyDown={(e) => {
              if (e.key === "Enter") void doCommit();
            }}
          />
          <button
            onClick={doCommit}
            disabled={busy}
            className="px-3 py-1.5 rounded bg-stone-800 text-white text-sm hover:bg-stone-700 disabled:opacity-40"
          >
            记录当前状态
          </button>
        </div>

        <div className="flex flex-1 min-h-0">
          {/* 左侧：分支图 + 历史列表 */}
          <div className="flex-1 min-w-0 overflow-y-auto">
            {loading && <div className="p-6 text-sm text-stone-400 text-center">读取提交历史…</div>}
            {!loading && commits.length === 0 && (
              <div className="p-6 text-sm text-stone-400 text-center">还没有提交记录</div>
            )}
            {!loading && commits.length > 0 && (
              <div className="relative">
                <svg className="absolute top-0 left-0 pointer-events-none" width={graphW} height={commits.length * ROW_H}>
                  {/* 穿行动线 */}
                  {rows.map((r, i) =>
                    r.pass.map((busy, j) =>
                      busy && i > 0 ? (
                        <line key={`p${i}-${j}`} x1={cx(j)} y1={cy(i - 1)} x2={cx(j)} y2={cy(i)} stroke="#d6d3d1" strokeWidth="2" />
                      ) : null,
                    ),
                  )}
                  {/* 父子连线 */}
                  {rows.map((r, i) =>
                    r.edges.map((e, k) =>
                      e.to >= 0 ? (
                        <path
                          key={`e${i}-${k}`}
                          d={`M ${cx(e.fromLane)} ${cy(i)} C ${cx(e.fromLane)} ${(cy(i) + cy(e.to)) / 2}, ${cx(e.toLane)} ${(cy(i) + cy(e.to)) / 2}, ${cx(e.toLane)} ${cy(e.to)}`}
                          fill="none"
                          stroke="#d6d3d1"
                          strokeWidth="2"
                        />
                      ) : (
                        <line key={`e${i}-${k}`} x1={cx(e.fromLane)} y1={cy(i)} x2={cx(e.fromLane)} y2={cy(i) + 16} stroke="#d6d3d1" strokeWidth="2" strokeLinecap="round" />
                      ),
                    ),
                  )}
                  {/* 提交点 */}
                  {rows.map((r, i) => (
                    <circle
                      key={`d${r.commit.oid}`}
                      cx={cx(r.lane)}
                      cy={cy(i)}
                      r={r.commit.parents.length > 1 ? 6 : 5}
                      fill={i === headIdx ? "#2563eb" : r.commit.parents.length > 1 ? "#78716c" : "#ffffff"}
                      stroke={i === headIdx ? "#2563eb" : "#a8a29e"}
                      strokeWidth="2"
                    />
                  ))}
                </svg>
                {rows.map((r, i) => (
                  <div
                    key={r.commit.oid}
                    className={`flex items-center gap-2 border-b border-stone-50 hover:bg-stone-50 ${r.commit.on_head ? "" : "opacity-45"}`}
                    style={{ height: ROW_H, paddingLeft: graphW + 10 }}
                    title={`${r.commit.message}\n${fmtTime(r.commit.time)} · ${r.commit.oid}${r.commit.on_head ? "" : "\n（已回溯到更早节点，此提交为「未来」记录，仍可恢复）"}${r.commit.parents.length > 1 ? "\n（合并提交）" : ""}`}
                  >
                    <span className="text-sm truncate flex-1">{r.commit.message}</span>
                    {i === headIdx && (
                      <span className="px-1.5 py-0.5 rounded bg-blue-50 text-blue-600 text-[10px] shrink-0">当前</span>
                    )}
                    {!r.commit.on_head && (
                      <span className="px-1.5 py-0.5 rounded bg-stone-100 text-stone-400 text-[10px] shrink-0">回溯前</span>
                    )}
                    <span className="text-[11px] text-stone-400 shrink-0">{fmtTime(r.commit.time)}</span>
                    <span className="font-mono text-[10px] text-stone-300 shrink-0">{r.commit.short}</span>
                    {i !== headIdx && (
                      <button
                        onClick={() => void doReset(r.commit)}
                        disabled={busy}
                        className="px-1.5 py-0.5 rounded border border-stone-300 text-[11px] text-stone-500 hover:bg-stone-100 disabled:opacity-40 shrink-0"
                        title="把题库文件恢复到该提交时的状态（之后的提交仍保留在历史中）"
                      >
                        恢复
                      </button>
                    )}
                  </div>
                ))}
              </div>
            )}
          </div>

          {/* 右侧：fork / 合并 */}
          <div className="w-72 border-l border-stone-200 p-3 space-y-4 overflow-y-auto shrink-0 bg-stone-50">
            <div>
              <div className="text-xs font-medium text-stone-500 mb-1.5">Fork 出题库副本</div>
              <div className="space-y-1.5">
                <div className="flex gap-1.5">
                  <input
                    value={forkDest}
                    onChange={(e) => setForkDest(e.target.value)}
                    placeholder="存放目录"
                    className="flex-1 min-w-0 px-2 py-1 border border-stone-300 rounded text-xs"
                  />
                  <button onClick={() => void pickForkDir()} className="px-2 py-1 rounded border border-stone-300 text-xs hover:bg-stone-100 shrink-0">
                    选择…
                  </button>
                </div>
                <input
                  value={forkName}
                  onChange={(e) => setForkName(e.target.value)}
                  placeholder="副本名称（子目录名）"
                  className="w-full px-2 py-1 border border-stone-300 rounded text-xs"
                />
                <button
                  onClick={() => void doFork()}
                  disabled={busy}
                  className="w-full px-2 py-1.5 rounded bg-stone-800 text-white text-xs hover:bg-stone-700 disabled:opacity-40"
                >
                  创建 fork（含完整历史）
                </button>
              </div>
            </div>

            <div>
              <div className="text-xs font-medium text-stone-500 mb-1.5">合并另一个题库</div>
              <div className="space-y-1.5">
                <select
                  value={mergeTarget}
                  onChange={(e) => setMergeTarget(e.target.value)}
                  className="w-full px-2 py-1 border border-stone-300 rounded text-xs bg-white"
                >
                  <option value="">选择题库（通常是本仓库的 fork）…</option>
                  {mergeCandidates.map((v) => (
                    <option key={v.path} value={v.path}>
                      {v.name}（{v.path}）
                    </option>
                  ))}
                </select>
                <select
                  value={mergeFavor}
                  onChange={(e) => setMergeFavor(e.target.value as "auto" | "ours" | "theirs")}
                  className="w-full px-2 py-1 border border-stone-300 rounded text-xs bg-white"
                  title="同文件冲突时的取舍：自动（报告冲突，不做改动）/ 优先当前 / 优先对方"
                >
                  <option value="auto">冲突处理：自动（报告冲突）</option>
                  <option value="ours">冲突处理：优先当前题库</option>
                  <option value="theirs">冲突处理：优先对方题库</option>
                </select>
                <button
                  onClick={() => void doMerge()}
                  disabled={busy}
                  className="w-full px-2 py-1.5 rounded bg-stone-800 text-white text-xs hover:bg-stone-700 disabled:opacity-40"
                >
                  合并到当前题库
                </button>
                {mergeResult && mergeResult.conflicts.length > 0 && (
                  <div className="text-[11px] text-red-600 bg-red-50 rounded p-2 space-y-0.5">
                    <div className="font-medium">冲突文件（未做改动）：</div>
                    {mergeResult.conflicts.map((c) => (
                      <div key={c} className="font-mono break-all">{c}</div>
                    ))}
                  </div>
                )}
                <p className="text-[11px] text-stone-400 leading-relaxed">
                  合并成功会自动生成合并提交；不同文件各改各的通常能干净合并，同一文件双方都改可用优先策略取舍。
                </p>
              </div>
            </div>
          </div>
        </div>
    </DraggableModal>
  );
}
