// 共享拖拽总线：v0.45.0 起基于 Pointer 事件（鼠标/触屏通用；WKWebView 的 HTML5 拖放不可靠），
// 题目列表与章节树共用同一套拖拽会话。
// 流程：pointerdown → 位移超过 5px 视为开始 → pointermove（qv-dragmove）→ pointerup（qv-dragfinish）
// 任何时候 ESC / 失焦 / pointercancel（触屏滚动接管）可取消（qv-dragcancel）。
// 结束后一帧内 click 被抑制，避免 macOS 幽灵点击。

export type DragPayload =
  | { kind: "chapter"; full: string; name: string }
  | { kind: "question"; ids: string[]; /** 被抓取那道题的正文片段（纯文本，供拖动悬浮卡预览） */
      preview?: string }
  | { kind: "paper"; from: number; /** 被抓取题目的正文片段（拖动悬浮卡预览） */
      preview?: string };

let payload: DragPayload | null = null;
let started = false;
let downPos: { x: number; y: number } | null = null;
let suppressClick = false;

const MOVE_EVENTS = ["qv-dragbegin", "qv-dragmove", "qv-dragfinish", "qv-dragcancel"] as const;

export function isDragging(): boolean {
  return started;
}

export function getDragPayload(): DragPayload | null {
  return started ? payload : null;
}

/** 拖拽刚结束时为 true（一帧内），用于抑制源元素上的幽灵点击 */
export function dragClickSuppressed(): boolean {
  return suppressClick;
}

function emit(name: string, detail?: unknown) {
  window.dispatchEvent(new CustomEvent(name, { detail }));
}

function finish(suppress: boolean) {
  if (started) {
    started = false;
    setDraggingUI(false);
    if (suppress) {
      suppressClick = true;
      requestAnimationFrame(() => requestAnimationFrame(() => (suppressClick = false)));
    }
    emit("qv-dragfinish");
  }
  payload = null;
  downPos = null;
}

function cancel() {
  if (started) {
    setDraggingUI(false);
    emit("qv-dragcancel");
  }
  started = false;
  payload = null;
  downPos = null;
}

/** 在源元素的 pointerdown（原 mousedown）上调用 */
export function beginDrag(e: { button: number; clientX: number; clientY: number }, p: DragPayload) {
  if (e.button !== 0) return; // 触屏 pointerdown 的 button 也是 0
  downPos = { x: e.clientX, y: e.clientY };
  payload = p;
}

/** v0.41.1：拖动期间全局禁选字（跨卡片/UI 的拖选），结束时恢复 */
function setDraggingUI(on: boolean) {
  document.body.classList.toggle("qv-dragging", on);
  if (on) window.getSelection()?.removeAllRanges();
}

function onMove(e: PointerEvent) {
  if (!downPos || !payload) return;
  if (!started) {
    const dx = e.clientX - downPos.x;
    const dy = e.clientY - downPos.y;
    if (dx * dx + dy * dy < 25) return; // 5px 阈值
    started = true;
    setDraggingUI(true);
    emit("qv-dragbegin");
  }
  emit("qv-dragmove", { x: e.clientX, y: e.clientY });
}

function onUp() {
  // 只有真正开始过才算一次拖拽（需抑制点击）；未过阈值则视为普通点击
  const wasStarted = started;
  finish(wasStarted);
}

let installed = false;
export function ensureDragListeners() {
  if (installed) return;
  installed = true;
  // v0.45.0：Pointer 事件覆盖鼠标与触屏（iPad）。capture 阶段监听：
  // 触屏指针按下后会被浏览器隐式捕获到源元素，capture 阶段 window 仍能收到 move/up。
  window.addEventListener("pointermove", onMove, true);
  window.addEventListener("pointerup", onUp, true);
  // 触屏滚动接管手势（垂直滚动列表）→ 取消拖拽而不是误触 drop
  window.addEventListener("pointercancel", cancel, true);
  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") cancel();
  });
  window.addEventListener("blur", cancel);
}

export function onDragEvent(
  name: (typeof MOVE_EVENTS)[number],
  handler: (detail?: { x: number; y: number }) => void
): () => void {
  const fn = (e: Event) => handler((e as CustomEvent).detail);
  window.addEventListener(name, fn);
  return () => window.removeEventListener(name, fn);
}
