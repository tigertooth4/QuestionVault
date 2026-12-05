import { useEffect, useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, type OpenResult, type RegisteredVault } from "../lib/api";
import { isIOS } from "../lib/platform";

export default function VaultPicker({ onOpen }: { onOpen: (r: OpenResult) => void }) {
  const ios = isIOS();
  const [vaults, setVaults] = useState<RegisteredVault[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [iosCreating, setIosCreating] = useState(false);
  const [iosShowAll, setIosShowAll] = useState(false);
  const [newName, setNewName] = useState("");
  const [busy, setBusy] = useState(false);

  /** iPad：按最近访问排序，同一题库名只保留一条。 */
  const iosVaults = useMemo(() => {
    const seen = new Set<string>();
    return [...vaults]
      .sort((a, b) => {
        const ka = `${a.last_opened ?? ""} ${a.last_updated ?? ""}`;
        const kb = `${b.last_opened ?? ""} ${b.last_updated ?? ""}`;
        return kb.localeCompare(ka);
      })
      .filter((v) => {
        const key = (v.name || v.path).trim().toLowerCase();
        if (seen.has(key)) return false;
        seen.add(key);
        return true;
      });
  }, [vaults]);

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

  const createIOSVault = async () => {
    const name = newName.trim();
    if (!name) return;
    setBusy(true);
    setError(null);
    try {
      onOpen(await api.createVaultInDocuments(name));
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
          // iPad 与桌面版类似：两个主入口；创建表单按需展开。
          <div className="mb-4">
            <div className="flex gap-2">
              <button
                onClick={() => {
                  setIosCreating(false);
                  setIosShowAll((v) => !v);
                  setError(iosVaults.length === 0 ? "暂无已保存题库，请先创建新题库" : null);
                }}
                disabled={busy}
                className="px-3 py-2 rounded-lg bg-blue-500 text-white text-sm font-medium hover:bg-blue-600 disabled:opacity-50 shadow-sm"
              >
                打开已有题库
              </button>
              <button
                onClick={() => {
                  setIosShowAll(false);
                  setIosCreating((v) => !v);
                }}
                disabled={busy}
                className="px-3 py-2 rounded border border-stone-300 text-sm hover:bg-stone-50"
              >
                {iosCreating ? "收起" : "创建新题库"}
              </button>
            </div>

            {iosCreating && (
              <div className="mt-3">
                <input
                  value={newName}
                  onChange={(e) => setNewName(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !busy && newName.trim()) void createIOSVault();
                  }}
                  placeholder="题库名称（必填）"
                  className="w-full px-3 py-2.5 mb-2 border border-stone-300 rounded-lg text-base bg-white"
                />
                <button
                  onClick={createIOSVault}
                  disabled={busy || !newName.trim()}
                  className="px-4 py-2.5 rounded-lg bg-blue-600 text-white text-base font-medium hover:bg-blue-500 disabled:opacity-50 shadow-sm"
                >
                  {busy ? "正在创建…" : "创建题库"}
                </button>
                <p className="text-xs text-stone-400 mt-2">
                  每个题库必须有一个名称；题库将建在应用文档目录（「文件」App → QuestionVault 中可见）
                </p>
              </div>
            )}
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
            <div className="text-xs text-stone-400 mb-2">
              {ios && iosShowAll ? "全部题库" : "最近使用的题库"}
            </div>
            <div className="space-y-1">
              {(ios ? (iosShowAll ? iosVaults : iosVaults.slice(0, 3)) : vaults).map((v) => (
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
                    {ios ? (
                      <div className="text-xs text-stone-400">
                        {v.last_updated ? `最近更新：${v.last_updated}` : "尚无题目"}
                      </div>
                    ) : (
                      <div className="text-xs text-stone-400 truncate">{v.path}</div>
                    )}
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
