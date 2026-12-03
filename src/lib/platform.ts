/** v0.45.6 iPad 版：共享平台判定（App.tsx 与 VaultPicker 等共用）。
 *  本地 @tauri-apps/api 版本无 platform()；Tauri iOS 的 WKWebView UA 含
 *  iPad/iPhone/iPod（桌面浏览器 UA 不含，自动走桌面分支）。 */
export function isIOS(): boolean {
  if (typeof navigator === "undefined") return false;
  if (/iP(hone|ad|od)/.test(navigator.userAgent)) return true;
  // iPadOS 默认请求桌面站点，WKWebView UA 为 Macintosh；触屏 Mac 特征可识别 iPad。
  return navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1;
}
