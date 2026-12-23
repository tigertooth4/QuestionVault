/**
 * 导入页“粘贴截图”的小工具（纯函数，便于单测）。
 *
 * 背景：macOS 的 WKWebView（以及 Safari）只在**可编辑元素获得焦点**时才派发 paste
 * 事件；把 onPaste 挂在普通 div 上时，用户点空白处后按 ⌘V 浏览器根本不会产生
 * 事件。导入页因此放了一个不可见的 textarea 承接焦点/粘贴事件（见 ImportView）。
 */

/** 从 clipboardData 里挑出图片文件（保持原顺序）；text/plain、text/html 等一律忽略。 */
export function imageFilesFromClipboard(
  data: Pick<DataTransfer, "items" | "files"> | null | undefined,
): File[] {
  const files: File[] = [];
  for (const item of Array.from(data?.items ?? [])) {
    if (item.kind === "file" && item.type.startsWith("image/")) {
      const f = item.getAsFile?.();
      if (f) files.push(f);
    }
  }
  // 个别来源（如某些应用复制出的图片）items 里拿不到，只出现在 files 里
  if (files.length === 0) {
    for (const f of Array.from(data?.files ?? [])) {
      if (f.type.startsWith("image/")) files.push(f);
    }
  }
  return files;
}

/**
 * MIME → 后端 import_paste 接受的扩展名（png / jpeg / webp / gif）。
 * 不认识的（如 macOS 剪贴板的 image/tiff）返回 null，由调用方用 canvas 转 PNG。
 */
export function imageExtFromMime(mime: string | null | undefined): string | null {
  const m = (mime ?? "").trim().toLowerCase();
  switch (m) {
    case "image/png":
      return "png";
    case "image/jpeg":
    case "image/jpg":
      return "jpeg";
    case "image/webp":
      return "webp";
    case "image/gif":
      return "gif";
    default:
      return null;
  }
}

const TEXT_INPUT_TYPES = new Set([
  "text",
  "search",
  "url",
  "tel",
  "email",
  "password",
  "number",
]);

/**
 * 是否是“能正常接收粘贴”的文本可编辑元素。
 * 单选框/复选框/下拉框不算：焦点停在那里时 WKWebView 同样不派发 paste，
 * 导入页应把焦点还给粘贴承接器。
 */
export function isTextEditable(
  el: { tagName?: string; type?: string; isContentEditable?: boolean } | null | undefined,
): boolean {
  if (!el) return false;
  if (el.isContentEditable) return true;
  const tag = (el.tagName ?? "").toUpperCase();
  if (tag === "TEXTAREA") return true;
  if (tag === "INPUT") return TEXT_INPUT_TYPES.has((el.type ?? "text").toLowerCase());
  return false;
}
