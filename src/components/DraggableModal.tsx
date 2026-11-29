import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";

/**
 * 可拖拽的应用内弹窗（版本历史 / 设置 / 批量编辑 / 组卷 / 确认框共用）。
 * - 抓住标题栏拖动即可移动（移动范围限制在窗口内，至少露出一截标题栏）；
 * - 点击遮罩 / 弹窗外区域不关闭（失去焦点不消失，只有 ✕ / ESC / 取消按钮能关）；
 * - ESC 关闭（调用方可传 closeOnEsc=false 禁用，如确认框由按钮驱动）。
 */
export default function DraggableModal({
  title,
  subtitle,
  headerExtra,
  onClose,
  width = 560,
  maxHeight = "85vh",
  className = "",
  zClass = "z-50",
  closeOnEsc = true,
  children,
}: {
  title?: ReactNode;
  subtitle?: ReactNode;
  /** 标题栏右侧（✕ 之前）的附加内容 */
  headerExtra?: ReactNode;
  onClose: () => void;
  /** 窗口宽度（px） */
  width?: number;
  maxHeight?: string;
  className?: string;
  zClass?: string;
  closeOnEsc?: boolean;
  children: ReactNode;
}) {
  const winRef = useRef<HTMLDivElement>(null);
  // 相对屏幕中心的位移；null = 尚未拖动，由 CSS 居中
  const [offset, setOffset] = useState<{ dx: number; dy: number } | null>(null);
  const drag = useRef<{ px: number; py: number; baseDx: number; baseDy: number } | null>(null);

  useEffect(() => {
    if (!closeOnEsc) return;
    const h = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, [onClose, closeOnEsc]);

  const onHeaderPointerDown = useCallback(
    (e: React.PointerEvent) => {
      // 点在按钮/输入控件上时不启动拖动
      if ((e.target as HTMLElement).closest("button, input, select, a")) return;
      const win = winRef.current;
      if (!win) return;
      const rect = win.getBoundingClientRect();
      const base = offset ?? { dx: 0, dy: 0 };
      // 把 CSS translate(-50%,-50%) 的居中换算成显式位移，拖动过程中保持位置不跳
      const centerDx = rect.left + rect.width / 2 - window.innerWidth / 2;
      const centerDy = rect.top + rect.height / 2 - window.innerHeight / 2;
      drag.current = { px: e.clientX, py: e.clientY, baseDx: centerDx, baseDy: centerDy };
      if (!offset) setOffset({ dx: centerDx, dy: centerDy });
      (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    },
    [offset],
  );

  const onHeaderPointerMove = useCallback(
    (e: React.PointerEvent) => {
      const d = drag.current;
      const win = winRef.current;
      if (!d || !win) return;
      const rect = win.getBoundingClientRect();
      let dx = d.baseDx + (e.clientX - d.px);
      let dy = d.baseDy + (e.clientY - d.py);
      // 限制：窗口不能整个拖出可视区（至少保留 40px 宽的一条 + 完整标题栏高度）
      const halfW = rect.width / 2;
      const limitX = halfW + window.innerWidth / 2 - 40;
      dx = Math.max(-limitX, Math.min(limitX, dx));
      const maxDyUp = window.innerHeight / 2 - rect.height / 2 - 4; // 顶边最多贴到 4px
      const maxDyDown = window.innerHeight / 2 + rect.height / 2 - 32; // 底边至少露出 32px
      dy = Math.max(-maxDyUp, Math.min(maxDyDown, dy));
      setOffset({ dx, dy });
    },
    [],
  );

  const onHeaderPointerUp = useCallback(() => {
    drag.current = null;
  }, []);

  return (
    <div className={`fixed inset-0 ${zClass} flex items-center justify-center`}>
      {/* 遮罩：只做视觉压暗，点击不关闭（失去焦点不消失） */}
      <div className="absolute inset-0 bg-stone-900/30" />
      <div
        ref={winRef}
        className={`relative flex flex-col bg-white rounded-xl shadow-2xl border border-stone-200/60 ${className}`}
        style={{
          width,
          maxWidth: "94vw",
          maxHeight,
          // 容器 flex 已居中：transform 只承载拖动产生的位移（dx/dy 以屏幕中心为原点）
          transform: offset ? `translate(${offset.dx}px, ${offset.dy}px)` : undefined,
        }}
      >
        {(title || headerExtra) && (
          <div
            className="flex items-center gap-2 px-4 py-3 border-b border-stone-200/80 shrink-0 cursor-grab active:cursor-grabbing select-none touch-none"
            onPointerDown={onHeaderPointerDown}
            onPointerMove={onHeaderPointerMove}
            onPointerUp={onHeaderPointerUp}
            onPointerCancel={onHeaderPointerUp}
            title="拖动标题栏移动窗口"
          >
            {title && <span className="font-medium text-sm">{title}</span>}
            {subtitle && <span className="text-xs text-stone-400 truncate">{subtitle}</span>}
            {headerExtra}
            <button
              onClick={onClose}
              onPointerDown={(e) => e.stopPropagation()}
              className="ml-auto px-2 py-1 rounded text-sm text-stone-400 hover:text-stone-600 hover:bg-stone-100 shrink-0"
              title="关闭（ESC）"
            >
              ✕
            </button>
          </div>
        )}
        <div className="flex-1 min-h-0 flex flex-col overflow-hidden">{children}</div>
      </div>
    </div>
  );
}
