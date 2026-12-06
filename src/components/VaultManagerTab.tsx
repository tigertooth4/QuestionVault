import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, type OpenResult, type RegisteredVault } from "../lib/api";
import { isIOS } from "../lib/platform";
import { IconFolderPlus, IconTrash } from "./icons";

export default function VaultManagerTab({
  currentPath,
  onOpenVault,
}: {
  currentPath: string | null;
  onOpenVault: (result: OpenResult) => void;
}) {
  const ios = isIOS();
  const [vaults, setVaults] = useState<RegisteredVault[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [newName, setNewName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [success, setSuccess] = useState<string | null>(null);

  const refresh = async () => {
    setLoading(true);
    try {
      setVaults(await api.listVaults());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void refresh();
  }, []);

  const openRegistered = async (path: string) => {
    setBusy(`open:${path}`);
    setError(null);
    setSuccess(null);
    try {
      onOpenVault(await api.openVault(path));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  const pickAndOpen = async () => {
    const dir = await open({ directory: true, title: "选择题库目录" });
    if (dir) await openRegistered(String(dir));
  };

  const create = async () => {
    const name = newName.trim();
    if (!name) return;
    let path = "";
    if (!ios) {
      const parent = await open({ directory: true, title: "选择新题库的父目录" });
      if (!parent) return;
      path = `${String(parent).replace(/[\\/]+$/, "")}/${name}`;
    }
    setBusy("create");
    setError(null);
    setSuccess(null);
    try {
      const result = ios
        ? await api.createVaultInDocuments(name)
        : await api.createVault(path, name);
      setNewName("");
      setCreating(false);
      onOpenVault(result);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  const remove = async (vault: RegisteredVault) => {
    if (!window.confirm(`将「${vault.name}」移出列表，但保留磁盘上的题库文件。继续？`)) return;
    setBusy(`remove:${vault.path}`);
    setError(null);
    setSuccess(null);
    try {
      await api.unregisterVault(vault.path);
      await refresh();
      setSuccess(`已将「${vault.name}」移出列表，磁盘文件未删除。`);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  const removeFiles = async (vault: RegisteredVault) => {
    if (
      !window.confirm(
        `删除「${vault.name}」？\n\n题库文件会移到同目录下的隐藏回收站 .QuestionVault-trash，可手动恢复；注册信息会被移除。`,
      )
    ) {
      return;
    }
    setBusy(`delete:${vault.path}`);
    setError(null);
    setSuccess(null);
    try {
      const result = await api.deleteVault(vault.path);
      await refresh();
      setSuccess(
        result.trash_path
          ? `已删除「${vault.name}」。回收站位置：${result.trash_path}`
          : `「${vault.name}」的目录已不存在，已清除注册信息。`,
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  const disabled = busy !== null;

  return (
    <div className="space-y-4">
      <section className="space-y-3">
        <div className="flex flex-wrap gap-2">
          <button
            onClick={() => setCreating((value) => !value)}
            disabled={disabled}
            className="inline-flex items-center gap-1.5 px-3 py-2 rounded-lg bg-blue-600 text-white text-sm font-medium hover:bg-blue-500 disabled:opacity-50"
          >
            <IconFolderPlus className="w-4 h-4" />
            {creating ? "收起新建表单" : "新建题库"}
          </button>
          {!ios && (
            <button
              onClick={pickAndOpen}
              disabled={disabled}
              className="px-3 py-2 rounded-lg border border-stone-300 text-sm hover:bg-stone-50 disabled:opacity-50"
            >
              打开已有题库…
            </button>
          )}
          <button
            onClick={refresh}
            disabled={disabled || loading}
            className="px-3 py-2 rounded-lg border border-stone-300 text-sm hover:bg-stone-50 disabled:opacity-50"
          >
            {loading ? "刷新中…" : "刷新列表"}
          </button>
        </div>

        {creating && (
          <div className="rounded-lg border border-stone-200 bg-stone-50/70 p-3 space-y-2">
            <input
              value={newName}
              onChange={(event) => setNewName(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !disabled && newName.trim()) void create();
              }}
              placeholder="题库名称，如：高等数学-2026"
              className="w-full px-3 py-2 border border-stone-300 rounded text-sm bg-white"
            />
            <div className="flex items-center gap-2">
              <button
                onClick={create}
                disabled={disabled || !newName.trim()}
                className="px-3 py-2 rounded bg-blue-600 text-white text-sm hover:bg-blue-500 disabled:opacity-50"
              >
                {busy === "create" ? "正在创建…" : ios ? "创建并打开" : "选择位置并创建"}
              </button>
              <span className="text-xs text-stone-400">
                {ios ? "将创建在「文件」App 的 QuestionVault 目录中" : "创建后会切换到新题库"}
              </span>
            </div>
          </div>
        )}
      </section>

      {error && <div className="text-sm text-red-600 bg-red-50 rounded-lg p-3">{error}</div>}
      {success && <div className="text-sm text-emerald-700 bg-emerald-50 rounded-lg p-3">{success}</div>}

      <section className="space-y-2">
        <div className="flex items-center justify-between">
          <h3 className="text-sm font-medium text-stone-600">已注册题库</h3>
          <span className="text-xs text-stone-400">{vaults.length} 个</span>
        </div>
        {loading && vaults.length === 0 ? (
          <p className="text-sm text-stone-400 py-6 text-center">正在读取题库列表…</p>
        ) : vaults.length === 0 ? (
          <p className="text-sm text-stone-400 bg-stone-50 rounded-lg p-6 text-center">暂无题库，请先新建或打开已有题库。</p>
        ) : (
          <div className="space-y-2">
            {vaults.map((vault) => {
              const current = vault.path === currentPath;
              return (
                <div key={vault.path} className="rounded-lg border border-stone-200 p-3">
                  <div className="flex items-start gap-2">
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span className="text-sm font-medium text-stone-800 truncate">{vault.name}</span>
                        {current && (
                          <span className="shrink-0 rounded bg-blue-50 px-1.5 py-0.5 text-[10px] font-medium text-blue-600">
                            当前
                          </span>
                        )}
                      </div>
                      <div className="mt-0.5 text-xs text-stone-400 truncate">
                        {ios
                          ? vault.last_updated
                            ? `最近更新：${vault.last_updated}`
                            : "尚无题目"
                          : vault.path}
                      </div>
                    </div>
                    {!current && (
                      <button
                        onClick={() => openRegistered(vault.path)}
                        disabled={disabled}
                        className="shrink-0 px-2.5 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50 disabled:opacity-50"
                      >
                        {busy === `open:${vault.path}` ? "打开中…" : "打开"}
                      </button>
                    )}
                  </div>
                  <div className="mt-2 flex flex-wrap items-center gap-3 border-t border-stone-100 pt-2">
                    <button
                      onClick={() => remove(vault)}
                      disabled={disabled || current}
                      title={current ? "请先切换到其他题库" : "只移出列表，不删除文件"}
                      className="text-xs text-stone-400 hover:text-stone-700 disabled:opacity-40"
                    >
                      {busy === `remove:${vault.path}` ? "正在移除…" : "移出列表"}
                    </button>
                    <button
                      onClick={() => removeFiles(vault)}
                      disabled={disabled || current}
                      title={current ? "请先切换到其他题库" : "删除文件并移出列表"}
                      className="inline-flex items-center gap-1 text-xs text-red-500 hover:text-red-600 disabled:opacity-40"
                    >
                      <IconTrash className="w-3.5 h-3.5" />
                      {busy === `delete:${vault.path}` ? "正在删除…" : "删除题库"}
                    </button>
                    {current && <span className="text-[11px] text-stone-300">当前题库需先切换才能移除或删除</span>}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </section>

      <section className="rounded-lg border border-dashed border-stone-300 bg-stone-50/60 p-3">
        <div className="flex items-center justify-between gap-3">
          <div>
            <h3 className="text-sm font-medium text-stone-600">合并题库</h3>
            <p className="mt-0.5 text-xs text-stone-400">将多个题库的题目、章节和附件合并到一个题库。</p>
          </div>
          <button
            disabled
            className="shrink-0 px-3 py-1.5 rounded border border-stone-300 text-xs text-stone-400"
            title="即将推出"
          >
            即将推出
          </button>
        </div>
      </section>
    </div>
  );
}
