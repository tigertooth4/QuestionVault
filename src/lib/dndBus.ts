// 共享拖拽总线：基于鼠标事件（WKWebView 的 HTML5 拖放不可靠），
// 题目列表与章节树共用同一套拖拽会话。
// 流程：mousedown → 位移超过 5px 视为开始 → mousemove（qv-dragmove）→ mouseup（qv-dragfinish）
// 任何时候 ESC / 失焦可取消（qv-dragcancel）。结束后一帧内 click 被抑制，避免 macOS 幽灵点击。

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

/** 在源元素的 mousedown 上调用 */
export function beginDrag(e: React.MouseEvent, p: DragPayload) {
  if (e.button !== 0) return;
  downPos = { x: e.clientX, y: e.clientY };
  payload = p;
}

/** v0.41.1：拖动期间全局禁选字（跨卡片/UI 的拖选），结束时恢复 */
function setDraggingUI(on: boolean) {
  document.body.classList.toggle("qv-dragging", on);
  if (on) window.getSelection()?.removeAllRanges();
}

function onMove(e: MouseEvent) {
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
  window.addEventListener("mousemove", onMove, true);
  window.addEventListener("mouseup", onUp, true);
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
