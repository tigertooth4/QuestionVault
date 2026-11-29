import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";

/**
 * 与外部应用互通的系统剪贴板（Tauri WKWebView 里 navigator.clipboard 不可靠，
 * 优先走 clipboard-manager 插件；不可用时回退浏览器 API / execCommand）。
 * 只处理纯文本；图片粘贴走编辑器 onPaste 的 clipboardData（见 QuestionEditor）。
 */

export async function copyTextToSystem(text: string): Promise<boolean> {
  if (!text) return false;
  try {
    await writeText(text);
    return true;
  } catch {
    /* 插件不可用则走下方回退 */
  }
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    /* ignore */
  }
  // 最后手段：临时 textarea + execCommand（WKWebView 支持）
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    ta.remove();
    return ok;
  } catch {
    return false;
  }
}

/** 读取系统剪贴板纯文本；不可用返回 null。 */
export async function readTextFromSystem(): Promise<string | null> {
  try {
    const t = await readText();
    if (t) return t;
  } catch {
    /* 插件不可用则走下方回退 */
  }
  try {
    return await navigator.clipboard.readText();
  } catch {
    return null;
  }
}
