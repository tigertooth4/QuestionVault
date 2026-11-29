import DraggableModal from "./DraggableModal";

/**
 * 应用内确认对话框。Tauri 的 WKWebView 里 window.confirm 不可靠（不弹窗直接放行），
 * 破坏性操作统一用它。可拖动标题栏移动，点击外部不消失。
 */
export default function ConfirmDialog({
  title,
  message,
  confirmText = "确认",
  danger = false,
  onConfirm,
  onCancel,
}: {
  title: string;
  message: string;
  confirmText?: string;
  /** 危险操作：确认键用红色 */
  danger?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  return (
    <DraggableModal title={title} onClose={onCancel} width={320} zClass="z-[60]">
      <div className="p-4">
        <p className="text-sm text-stone-600 whitespace-pre-line">{message}</p>
        <div className="mt-4 flex justify-end gap-2">
          <button
            onClick={onCancel}
            className="px-3 py-1.5 rounded border border-stone-300 text-xs text-stone-600 hover:bg-stone-100"
          >
            取消
          </button>
          <button
            onClick={onConfirm}
            autoFocus
            className={`px-3 py-1.5 rounded text-xs text-white ${
              danger ? "bg-red-500 hover:bg-red-400" : "bg-stone-800 hover:bg-stone-700"
            }`}
          >
            {confirmText}
          </button>
        </div>
      </div>
    </DraggableModal>
  );
}
