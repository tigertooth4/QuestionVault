import { useState } from "react";
import { api, type MirrorPreview, type SyncDirection } from "../lib/api";
import { startSync } from "../lib/syncJob";
import DraggableModal from "./DraggableModal";

const OPTIONS: { id: SyncDirection; label: string; desc: string }[] = [
  {
    id: "merge",
    label: "双向合并",
    desc: "按修改时间新者胜；两端都改过的文件双份保留；删除不传播（默认）。",
  },
  {
    id: "push",
    label: "以本地为准",
    desc: "上传本地新增/改动，并删除远端多余文件（本地删掉的题目会在云端消失）。",
  },
  {
    id: "pull",
    label: "以远端为准",
    desc: "下载远端新增/改动，并删除本地多余文件（移入 .qb/trash/ 可恢复）。",
  },
];

export default function SyncDialog({ onClose }: { onClose: () => void }) {
  const [direction, setDirection] = useState<SyncDirection>("merge");
  const [preview, setPreview] = useState<MirrorPreview | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = async () => {
    setError(null);
    setBusy(true);
    try {
      await startSync(false, direction);
      onClose();
    } catch (e) {
      setError(`同步启动失败：${e}`);
      setBusy(false);
    }
  };

  const choose = async () => {
    setError(null);
    if (direction === "merge") {
      await run();
      return;
    }
    setBusy(true);
    try {
      setPreview(await api.syncPreview(direction));
    } catch (e) {
      setError(`预览失败：${e}`);
    } finally {
      setBusy(false);
    }
  };

  const push = direction === "push";

  return (
    <DraggableModal
      title="同步"
      subtitle={preview ? "确认本次同步" : "选择同步方向"}
      width={520}
      onClose={busy ? () => {} : onClose}
    >
      <div className="p-5 space-y-4">
        {!preview ? (
          <>
            <div className="space-y-2">
              {OPTIONS.map((o) => (
                <button
                  key={o.id}
                  onClick={() => setDirection(o.id)}
                  disabled={busy}
                  className={`w-full text-left px-3 py-2.5 rounded-lg border transition-colors disabled:opacity-50 ${
                    direction === o.id
                      ? "border-blue-500 bg-blue-50"
                      : "border-stone-200 hover:bg-stone-50"
                  }`}
                >
                  <span className={`block text-sm font-medium ${direction === o.id ? "text-blue-700" : "text-stone-700"}`}>
                    {o.label}
                  </span>
                  <span className="block mt-0.5 text-xs text-stone-500 leading-relaxed">{o.desc}</span>
                </button>
              ))}
            </div>
            {direction !== "merge" && (
              <p className="text-xs text-stone-400">
                镜像方向会先预览传输与删除数量；删除超过对侧文件总数 50% 时自动中止。
              </p>
            )}
          </>
        ) : (
          <div className="space-y-3">
            <p className="text-sm text-stone-700">
              {push ? "以本地为准（镜像上传）" : "以远端为准（镜像拉取）"}：
              {push
                ? `上传 ${preview.uploads} 个 · 删除远端 ${preview.deletes_remote} 个（远端共 ${preview.remote_count} 个）· 无变化 ${preview.unchanged} 个`
                : `下载 ${preview.downloads} 个 · 删除本地 ${preview.deletes_local} 个（本地共 ${preview.local_count} 个）· 无变化 ${preview.unchanged} 个`}
            </p>
            <p className="text-xs text-stone-500 leading-relaxed">
              {push
                ? "远端多出的文件会被删除，本地不受影响。"
                : "本地多出的文件会移入 .qb/trash/（可手动恢复）；未同步的本地改动会被远端内容覆盖。"}
            </p>
            {preview.blocked && (
              <p className="text-xs text-red-600 bg-red-50 border border-red-200 rounded p-2">
                防误删保护：本次删除数超过对侧文件总数 50%，已阻止。请返回改用双向合并，或先到设置页核对两侧内容。
              </p>
            )}
          </div>
        )}
        {error && <p className="text-xs text-red-600 bg-red-50 rounded p-2">{error}</p>}
        <div className="flex justify-end gap-2 pt-1">
          {preview && (
            <button
              onClick={() => { setPreview(null); setError(null); }}
              disabled={busy}
              className="px-3 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50 disabled:opacity-50"
            >
              返回
            </button>
          )}
          <button
            onClick={onClose}
            disabled={busy}
            className="px-3 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50 disabled:opacity-50"
          >
            {preview ? "取消" : "关闭"}
          </button>
          {(!preview || !preview.blocked) && (
            <button
              onClick={preview ? run : choose}
              disabled={busy}
              className="px-3 py-1.5 rounded bg-blue-600 text-white text-xs hover:bg-blue-500 disabled:opacity-50"
            >
              {busy ? "处理中…" : preview ? "确认同步" : "开始同步"}
            </button>
          )}
        </div>
      </div>
    </DraggableModal>
  );
}
