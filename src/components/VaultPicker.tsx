import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, type OpenResult, type RegisteredVault } from "../lib/api";
import { isIOS } from "../lib/platform";

export default function VaultPicker({ onOpen }: { onOpen: (r: OpenResult) => void }) {
  const ios = isIOS();
  const [vaults, setVaults] = useState<RegisteredVault[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [newName, setNewName] = useState("");
  const [busy, setBusy] = useState(false);

  const refresh = () => {
    api.listVaults().then(setVaults).catch((e) => setError(String(e)));
  };
  useEffect(refresh, []);

  const handleOpen = async (path: string) => {
    setBusy(true);
    setError(null);
    try {
      onOpen(await api.openVault(path));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const pickAndOpen = async () => {
    const dir = await open({ directory: true, title: "选择题库目录" });
    if (dir) handleOpen(String(dir));
  };

  const createVault = async () => {
    if (!newName.trim()) return;
    const dir = await open({ directory: true, title: "选择父目录（在其中创建新题库）" });
    if (!dir) return;
    setBusy(true);
    setError(null);
    try {
      const full = `${String(dir)}/${newName.trim()}`;
      onOpen(await api.createVault(full, newName.trim()));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="min-h-full flex items-center justify-center p-8">
      <div className="w-[560px] bg-white rounded-xl shadow p-8">
        <h1 className="text-2xl font-bold mb-1">
          QuestionVault <span className="text-stone-400 text-lg">集题</span>
        </h1>
        <p className="text-sm text-stone-500 mb-6">
          本地优先的课程题库 · 每门课一个题库（vault），随时切换
        </p>

        {ios ? (
          // v0.45.6 iPad 版：iOS 没有目录浏览 UI，「选择位置并创建」无意义——
          // 一键打开应用容器默认题库（Documents/QuestionVault，已存在则直接打开）。
          <div className="mb-4">
            <button
              onClick={async () => {
                setBusy(true);
                setError(null);
                try {
                  onOpen(await api.openDefaultVault());
                } catch (e) {
                  setError(String(e));
                } finally {
                  setBusy(false);
                }
              }}
              disabled={busy}
              className="px-4 py-2.5 rounded-lg bg-blue-600 text-white text-base font-medium hover:bg-blue-500 disabled:opacity-50 shadow-sm"
            >
              {busy ? "正在打开…" : "创建题库"}
            </button>
            <p className="text-xs text-stone-400 mt-2">
              题库将建在应用文档目录（「文件」App → QuestionVault 中可见）
            </p>
          </div>
        ) : (
          <>
            <div className="flex gap-2 mb-4">
              <button
                onClick={pickAndOpen}
                disabled={busy}
                className="px-3 py-2 rounded-lg bg-blue-500 text-white text-sm font-medium hover:bg-blue-600 disabled:opacity-50 shadow-sm"
              >
                打开已有题库…
              </button>
              <button
                onClick={() => setCreating(!creating)}
                className="px-3 py-2 rounded border border-stone-300 text-sm hover:bg-stone-50"
              >
                {creating ? "收起" : "新建题库…"}
              </button>
            </div>

            {creating && (
              <div className="flex gap-2 mb-4">
                <input
                  value={newName}
                  onChange={(e) => setNewName(e.target.value)}
                  placeholder="题库名（如：高等数学-2026）"
                  className="flex-1 px-3 py-2 border border-stone-300 rounded text-sm"
                />
                <button
                  onClick={createVault}
                  disabled={busy || !newName.trim()}
                  className="px-3 py-2 rounded bg-blue-600 text-white text-sm hover:bg-blue-500 disabled:opacity-50"
                >
                  选择位置并创建
                </button>
              </div>
            )}
          </>
        )}

        {error && <div className="text-sm text-red-600 bg-red-50 rounded p-3 mb-4">{error}</div>}

        {vaults.length > 0 && (
          <div>
            <div className="text-xs text-stone-400 mb-2">最近使用的题库</div>
            <div className="space-y-1">
              {vaults.map((v) => (
                <div
                  key={v.path}
                  className="flex items-center gap-2 px-3 py-2 rounded hover:bg-stone-50 group"
                >
                  <button
                    onClick={() => handleOpen(v.path)}
                    disabled={busy}
                    className="flex-1 text-left disabled:opacity-50"
                  >
                    <div className="text-sm font-medium">{v.name}</div>
                    <div className="text-xs text-stone-400 truncate">{v.path}</div>
                  </button>
                  <button
                    onClick={() => api.unregisterVault(v.path).then(refresh)}
                    className="text-xs text-stone-300 hover:text-red-500 opacity-0 group-hover:opacity-100"
                    title="从列表移除（不删除数据）"
                  >
                    移除
                  </button>
                </div>
              ))}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
