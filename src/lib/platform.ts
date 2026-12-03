/** v0.45.6 iPad 版：共享平台判定（App.tsx 与 VaultPicker 等共用）。
 *  本地 @tauri-apps/api 版本无 platform()；Tauri iOS 的 WKWebView UA 含
 *  iPad/iPhone/iPod（桌面浏览器 UA 不含，自动走桌面分支）。 */
export function isIOS(): boolean {
  return typeof navigator !== "undefined" && /iP(hone|ad|od)/.test(navigator.userAgent);
}
