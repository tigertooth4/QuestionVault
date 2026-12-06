// WebDAV 同步任务的全局状态（v0.44.3）：顶栏同步按钮、设置页同步区、事件源三方共享。
// 事件只注册一次（initSyncJob 由 App 启动时调用），运行状态/进度/结果都走这里的订阅。
import { api, type SyncDirection, type SyncDone, type SyncProgress } from "./api";

export interface SyncJobState {
  /** 同步是否正在进行 */
  running: boolean;
  /** 最近一次进度事件 */
  progress: SyncProgress | null;
  /** 最近一次完成/失败结果（运行新同步时清空） */
  last: SyncDone | null;
}

let state: SyncJobState = { running: false, progress: null, last: null };
const subs = new Set<(s: SyncJobState) => void>();
let inited = false;

function patch(p: Partial<SyncJobState>) {
  state = { ...state, ...p };
  subs.forEach((f) => f(state));
}

export function getSyncState(): SyncJobState {
  return state;
}

/** 订阅同步状态变化；返回取消订阅函数 */
export function subscribeSync(fn: (s: SyncJobState) => void): () => void {
  subs.add(fn);
  return () => subs.delete(fn);
}

/** 注册 sync-progress / sync-done 监听（幂等，只注册一次） */
export function initSyncJob(): void {
  if (inited) return;
  inited = true;
  api.onSyncProgress((p) => patch({ progress: p }));
  api.onSyncDone((d) => patch({ running: false, last: d }));
}

/** 启动同步（后台任务）；配置未填等错误直接抛给调用方展示 */
export async function startSync(
  fullCheck = false,
  direction: SyncDirection = "merge",
): Promise<void> {
  patch({ running: true, progress: null, last: null });
  try {
    await api.syncStart(fullCheck, direction);
  } catch (e) {
    patch({ running: false });
    throw e;
  }
}

/** 请求取消（文件粒度响应，事件到来后 running 自然变 false） */
export function cancelSync(): void {
  api.syncCancel();
}
