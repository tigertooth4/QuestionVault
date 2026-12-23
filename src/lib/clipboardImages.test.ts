/**
 * 导入页粘贴截图回归测试：
 * 1. 只从 clipboardData.items 取 image/* 文件，纯文本粘贴不拦截；
 * 2. MIME → 后端接受的扩展名映射，未知格式（tiff）返回 null 以走 PNG 兜底；
 * 3. WKWebView 焦点承接器：判断哪些元素自己就能接住 paste，别的控件要把焦点还回去。
 */
import { describe, it, expect } from "vitest";
import { imageExtFromMime, imageFilesFromClipboard, isTextEditable } from "./clipboardImages";

type ClipboardDataLike = Pick<DataTransfer, "items" | "files">;

function item(kind: string, type: string, file: File | null) {
  return { kind, type, getAsFile: () => file };
}

describe("imageFilesFromClipboard", () => {
  it("只保留 image/* 文件（忽略 text/plain、text/html 与空文件）", () => {
    const png = new File(["x"], "a.png", { type: "image/png" });
    const txt = new File(["hi"], "a.txt", { type: "text/plain" });
    const data = {
      items: [
        item("string", "text/plain", null),
        item("string", "text/html", null),
        item("file", "text/plain", txt),
        item("file", "image/png", png),
        item("file", "image/png", null),
      ],
    } as unknown as ClipboardDataLike;
    expect(imageFilesFromClipboard(data)).toEqual([png]);
  });

  it("剪贴板为空 / 只有文本时返回空数组", () => {
    expect(imageFilesFromClipboard(null)).toEqual([]);
    expect(imageFilesFromClipboard({ items: [], files: [] } as unknown as ClipboardDataLike)).toEqual([]);
  });

  it("items 里没有图片文件时，回退读 clipboardData.files（部分应用只给这一份）", () => {
    const png = new File(["x"], "shot.png", { type: "image/png" });
    const txt = new File(["hi"], "notes.txt", { type: "text/plain" });
    const data = { items: [], files: [png, txt] } as unknown as ClipboardDataLike;
    expect(imageFilesFromClipboard(data)).toEqual([png]);
  });

  it("一次粘贴多张截图保持顺序", () => {
    const a = new File(["1"], "1.png", { type: "image/png" });
    const b = new File(["2"], "2.jpeg", { type: "image/jpeg" });
    const data = {
      items: [item("file", "image/png", a), item("file", "image/jpeg", b)],
    } as unknown as ClipboardDataLike;
    expect(imageFilesFromClipboard(data)).toEqual([a, b]);
  });
});

describe("imageExtFromMime", () => {
  it("映射到后端 import_paste 接受的扩展名", () => {
    expect(imageExtFromMime("image/png")).toBe("png");
    expect(imageExtFromMime("image/jpeg")).toBe("jpeg");
    expect(imageExtFromMime("image/JPG")).toBe("jpeg");
    expect(imageExtFromMime("image/webp")).toBe("webp");
    expect(imageExtFromMime("image/gif")).toBe("gif");
  });

  it("不认识的格式（macOS 的 image/tiff 等）返回 null", () => {
    expect(imageExtFromMime("image/tiff")).toBeNull();
    expect(imageExtFromMime("")).toBeNull();
    expect(imageExtFromMime(undefined)).toBeNull();
  });
});

describe("isTextEditable", () => {
  it("textarea / 文本类 input / contenteditable 算可编辑", () => {
    expect(isTextEditable({ tagName: "TEXTAREA" })).toBe(true);
    expect(isTextEditable({ tagName: "INPUT", type: "text" })).toBe(true);
    expect(isTextEditable({ tagName: "INPUT", type: "search" })).toBe(true);
    expect(isTextEditable({ tagName: "INPUT", type: "email" })).toBe(true);
    expect(isTextEditable({ tagName: "DIV", isContentEditable: true })).toBe(true);
  });

  it("复选框 / 按钮 / 普通元素 / body / null 不算（焦点应还给粘贴承接器）", () => {
    expect(isTextEditable({ tagName: "INPUT", type: "checkbox" })).toBe(false);
    expect(isTextEditable({ tagName: "INPUT", type: "radio" })).toBe(false);
    expect(isTextEditable({ tagName: "BUTTON" })).toBe(false);
    expect(isTextEditable({ tagName: "DIV" })).toBe(false);
    expect(isTextEditable(null)).toBe(false);
    expect(isTextEditable(undefined)).toBe(false);
  });
});
