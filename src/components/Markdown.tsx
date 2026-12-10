import { useEffect, useMemo, useState } from "react";
import ReactMarkdown from "react-markdown";
import rehypeRaw from "rehype-raw";
import katex from "katex";
import { fromHtmlIsomorphic } from "hast-util-from-html-isomorphic";
import { toText } from "hast-util-to-text";
import { SKIP, visitParents } from "unist-util-visit-parents";
import { visit } from "unist-util-visit";
import "katex/dist/katex.min.css";
import { api } from "../lib/api";
import { QV_REMARK_PLUGINS } from "../lib/qvMarkdown";
import { QV_KATEX_MACROS } from "../lib/katexMacros";
import {
  bareTexRenders,
  convertBracketDelimiters,
  convertParenDelimiters,
  DISPLAY_ONLY_ENV_RE,
  mapTexEnvironments,
} from "../lib/qvMath";

/** 图片作用域：题库题按 id 读（read_question_asset），待入库题按 batch+题目目录读。 */
export interface ImageScope {
  questionId?: string | null;
  inbox?: { batch: string; questionId: string } | null;
}

/** 将正文里的相对图片路径替换为 data URL（经后端读取 vault 内文件）。 */
function useResolvedImages(body: string, scope: ImageScope | null): string {
  const [urls, setUrls] = useState<Record<string, string>>({});
  const qid = scope?.questionId ?? null;
  const inbox = scope?.inbox ?? null;
  const inboxKey = inbox ? `${inbox.batch}/${inbox.questionId}` : "";

  useEffect(() => {
    if (!qid && !inbox) return;
    let cancelled = false;
    const re = /!\[[^\]]*\]\(([^)\s]+)[^)]*\)/g;
    const srcs = new Set<string>();
    let m;
    while ((m = re.exec(body)) !== null) srcs.add(m[1]);
    srcs.forEach((src) => {
      const fname = src.split("/").pop();
      if (!fname) return;
      const req = qid
        ? api.readAsset(qid, fname)
        : api.readInboxAsset(inbox!.batch, inbox!.questionId, fname);
      req
        .then((b64) => {
          if (cancelled) return;
          const ext = fname.split(".").pop()?.toLowerCase() ?? "png";
          const mime = ext === "svg" ? "image/svg+xml" : ext === "jpg" || ext === "jpeg" ? "image/jpeg" : `image/${ext}`;
          setUrls((prev) => ({ ...prev, [src]: `data:${mime};base64,${b64}` }));
        })
        .catch(() => {});
    });
    return () => {
      cancelled = true;
    };
  }, [body, qid, inboxKey]);

  return useMemo(() => {
    if (!qid && !inbox) return body;
    return body.replace(/!\[([^\]]*)\]\(([^)\s]+)([^)]*)\)/g, (all, alt, src) => {
      const url = urls[src];
      return url ? `![${alt}](${url})` : all;
    });
  }, [body, urls, qid, inboxKey]);
}

/** 单个 TikZ 图：调后端编译并缓存，显示 SVG；失败降级显示源码。 */
function TikzBlock({ source, lite }: { source: string; lite: boolean }) {
  const [svg, setSvg] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    if (lite) return; // 列表模式不编译，省开销
    let cancelled = false;
    setSvg(null);
    setFailed(false);
    api
      .renderTikz(source)
      .then((r) => {
        if (cancelled) return;
        if (r) setSvg(r);
        else setFailed(true);
      })
      .catch(() => !cancelled && setFailed(true));
    return () => {
      cancelled = true;
    };
  }, [source, lite]);

  if (lite) {
    return (
      <span className="inline-block px-2 py-0.5 mx-0.5 rounded bg-blue-50 text-blue-500 text-xs align-middle">
        [TikZ 图]
      </span>
    );
  }
  if (svg) {
    return (
      <div
        className="my-2 p-2 bg-white rounded border border-stone-200 overflow-x-auto"
        dangerouslySetInnerHTML={{ __html: svg }}
      />
    );
  }
  if (failed) {
    return (
      <div className="my-2">
        <div className="text-xs text-amber-600 mb-1">TikZ 编译失败（检查本机 tectonic），显示源码：</div>
        <pre className="bg-stone-800 text-stone-100 rounded p-3 overflow-x-auto text-[13px]">{source}</pre>
      </div>
    );
  }
  return <div className="my-2 text-xs text-stone-400">TikZ 渲染中…</div>;
}

/**
 * 定界符归一化（v0.46.0 起瘦身）：只保留 remark-math 解析「前」必须完成的
 * 结构性修复——\(...\)/\[...\] 定界符转换（行级/段落块级配平，见 qvMath.ts）、
 * 同行 $$...$$ 摊平、跨行 $ 拼回、行尾 $$ 补齐、落单 $ 闭合、裸 \command 段
 * KaTeX 探针包裹。这些无法后移到 mdast 层：remark-parse 会把 \( \[ 当字符转义
 * 吞掉反斜杠，且解析后文本节点被切碎、跨行语义不复存在。
 * $ 兜底抢救（原 remarkRescueDollarMath）已并入 remarkQvMathNormalize（mdast 层）。
 */
/** 行内单个 $（排除 $$ 定界符）的个数。 */
function countSingleDollars(line: string): number {
  let c = 0;
  for (let i = 0; i < line.length; i++) {
    if (line[i] === "$" && line[i - 1] !== "$" && line[i + 1] !== "$") c++;
  }
  return c;
}

export function normalizeTexDelimiters(body: string): string {
  const s0 = convertBracketDelimiters(convertParenDelimiters(body))
    // OCR 常把 $$...$$ 写在同一行（定界符与内容同行）。remark-math 会把这种
    // $$...$$ 解析成行内数学，align/gather 等显示环境在行内模式直接报错；
    // 摊成块级形式（$$ 独占一行）保证按行间公式解析与渲染。
    .replace(/\$\$([^\n$]+?)\$\$/g, (_, inner: string) => `\n$$\n${inner.trim()}\n$$\n`);

  // v0.26.9 OCR/AI 转写常把同一行内公式拆到相邻两行（remark-math 对跨行 $ 配对
  // 直接失败，整段退回原始文本），这里按行拼回。v0.27.0 重写为行级逻辑：旧正则
  // `\$[^$\n]*\n+[^$\n]*\$` 有两个致命问题——① \n+ 会跨过空行，把 (1)(2)(3) 等
  // 本属不同段落的文字粘成一段（详情页题目详情连成一片）；② 首 $ 不校验是否
  // 已是闭合定界符，`$a$ 文字\n$b$` 这类合法两行会被吞掉两个 $ 揉成一团。
  // 现规则：仅当本行 $ 落单（奇数个）且下一行非空、含 $、双方都不在 $$ 块内才拼。
  const lines0 = s0.split("\n");
  const joined: string[] = [];
  for (let i = 0; i < lines0.length; i++) {
    let cur = lines0[i];
    while (
      !cur.includes("$$") &&
      countSingleDollars(cur) % 2 === 1 &&
      i + 1 < lines0.length &&
      lines0[i + 1].trim() !== "" &&
      !lines0[i + 1].includes("$$") &&
      lines0[i + 1].includes("$")
    ) {
      cur = `${cur.trimEnd()} ${lines0[i + 1].trim()}`;
      i++;
    }
    joined.push(cur);
  }
  const s = joined.join("\n");

  // v0.26.12 落单 $ 处理 + 裸 LaTeX 命令段包裹：
  // 1) 奇数个 $：最后一个是真落单。只有在它前面紧邻 $（即 "$…$" 后跟一个 $）
  //    时才把两个 $ 配成一对（如 "变换 $…$ $ 下的表达式"）；否则一律在行尾补 $
  //    闭合。v0.26.11 的"同句内找前一个落单 $"配对过松：会把后面紧接 \command
  //    的落单 $ 错配（如 "u=y\phi…$" 的尾 $ 与"设 $…$ \phi"的 $ 错配）。
  // 2) 裸 \command 段（前后无 $ 包裹）：用 KaTeX 宽松模式验证整段可渲染后
  //    才包成 $...$——修复 OCR 转写漏掉定界符的公式（"\int_a^b … 则"这类）。
  const lines = s.split("\n");
  const out: string[] = [];
  // v0.26.13 跨行追踪 $$ 围栏状态：$$ 块内容行（含命令）一律不碰——
  // v0.26.12 的 wrapBareTexSegments 会把块内 \command 包成 $...$，
  // 在 display 公式里嵌入定界符导致 KaTeX 整段渲染失败（独行公式全挂）。
  let inDisplay = false;
  for (const line of lines) {
    const fenceCount = (line.match(/\$\$/g) ?? []).length;
    if (inDisplay) {
      // $$ 块内容行：原样输出
      out.push(line);
      if (fenceCount % 2 === 1) inDisplay = false;
      continue;
    }
    if (fenceCount > 0) {
      out.push(fixTrailingDollarDisplay(line));
      if (fenceCount % 2 === 1) inDisplay = true;
      continue;
    }
    const dollars: number[] = [];
    for (let i = 0; i < line.length; i++) {
      if (line[i] === "$" && line[i - 1] !== "$" && line[i + 1] !== "$") dollars.push(i);
    }
    let cur = line;
    if (dollars.length % 2 === 1) {
      const last = dollars[dollars.length - 1];
      // dollars[last-1] 是前一个 $（保证单个）；只有当两者位置相邻（last - prev == 1）
      // 时才是 OCR 把 "$…$" 写成 "$…$ $" 的形态，把 prev 那个 $ 去掉即可配成一对。
      const prev = dollars.length >= 2 ? dollars[dollars.length - 2] : -1;
      if (prev >= 0 && last - prev === 1) {
        cur = line.slice(0, prev) + line.slice(prev + 1);
      } else {
        cur = line.replace(/\s+$/, "") + "$";
      }
    }
    out.push(wrapBareTexSegments(cur));
  }
  return out.join("\n");
}

/**
 * v0.26.12 处理"行尾 $$ 但起始定界符缺失"的行（OCR 常见："...dx $$"）：
 * 按 $ 分段，只把含 \command 且 KaTeX 宽松模式可渲染的段包成 $$...$$；
 * 已有 $...$ 的段原样保留。整行无可包段则不动。
 */
function fixTrailingDollarDisplay(line: string): string {
  const idx = line.lastIndexOf("$$");
  if (idx < 0) return line;
  const after = line.slice(idx + 2).trim();
  if (after !== "") return line;
  const before = line.slice(0, idx);
  const segs = before.split("$").map((t) => t.trim()).filter(Boolean);
  let changed = false;
  const out = segs.map((seg) => {
    if (/\\[a-zA-Z]/.test(seg) && bareTexRenders(seg)) {
      changed = true;
      return "$$" + seg + "$$";
    }
    return seg;
  });
  if (!changed) return line;
  return out.join(" ");
}

/**
 * v0.26.12 把行内"裸" LaTeX 命令段（前后没有 $ 定界）包进 $...$。
 * 只处理整段能通过 KaTeX 宽松模式渲染的情形，避免误伤普通文本里的反斜杠。
 */
function wrapBareTexSegments(line: string): string {
  const cmdRe = /\\[a-zA-Z]+|\\[()[\]{}|=<>,'";:!+*\/\\-]/g;
  const starts: number[] = [];
  let m: RegExpExecArray | null;
  while ((m = cmdRe.exec(line)) !== null) starts.push(m.index);
  if (starts.length === 0) return line;

  // 扩展每个命令起始位置到"段"边界：读到 {} 平衡结束或中文标点/空白处
  const segments: [number, number][] = [];
  for (const start of starts) {
    let i = start;
    let depth = 0;
    while (i < line.length) {
      const ch = line[i];
      if (ch === "\\") {
        i += 2;
        continue;
      }
      if (ch === "{") depth++;
      if (ch === "}") {
        if (depth === 0) break;
        depth--;
      }
      if (depth === 0 && i > start && /[\s，。；：、！？]/.test(ch)) break;
      i++;
    }
    segments.push([start, i]);
  }
  segments.sort((a, b) => a[0] - b[0]);
  const merged: [number, number][] = [];
  for (const seg of segments) {
    const last = merged[merged.length - 1];
    if (last && seg[0] <= last[1]) last[1] = Math.max(last[1], seg[1]);
    else merged.push([...seg]);
  }

  // 重建行：每段先单独验证可渲染，通过才外包 $...$
  // v0.26.12 记录行内所有 $ 位置（排除 $$ 定界符）；段若完整落在某对 $...$ 内则跳过，
  // 避免二次包裹破坏已有合法公式
  const dollarPos: number[] = [];
  for (let i = 0; i < line.length; i++) {
    if (line[i] === "$" && line[i - 1] !== "$" && line[i + 1] !== "$") dollarPos.push(i);
  }
  const inPair = (idx: number) => {
    for (let k = 0; k + 1 < dollarPos.length; k += 2) {
      if (idx > dollarPos[k] && idx < dollarPos[k + 1]) return true;
    }
    return false;
  };

  let result = "";
  let pos = 0;
  for (const [st, en] of merged) {
    result += line.slice(pos, st);
    const seg = line.slice(st, en);
    if (!inPair(st) && bareTexRenders(seg)) result += `$${seg}$`;
    else result += seg;
    pos = en;
  }
  result += line.slice(pos);
  return result;
}

/**
 * v0.26.11 公式矫正器（编辑器「矫正公式」按钮用，也可渲染前兜底调用）：
 * 修 OCR/LLM 转写造成的常见 LaTeX 结构性错误——
 * 1. 用 katex 试渲染，失败时对"渲染错误"做启发式修复后重试；
 * 2. 无法精确修复时，按顺序回退：left→(、right→)、mathop→\operatorname{...} 包一层
 *    （保留语义而不是丢成空）、\left/\right 配对补齐、多余 } 丢弃。
 * 全部失败才返回 null（调用方降级显示原样）。
 */
export function fixTexFormula(tex: string): string | null {
  const render = (s: string) => {
    for (const displayMode of [false, true]) {
      try {
        katex.renderToString(s, { throwOnError: true, displayMode });
        return true;
      } catch {
        // 尝试下一模式
      }
    }
    return false;
  };
  if (render(tex)) return tex;

  // 从 KaTeX 错误消息里解析出"第几列出错"，给出更窄的修复候选（[from,to]）。
  let errCol: number | null = null;
  try {
    katex.renderToString(tex, { throwOnError: true });
  } catch (e) {
    const m = String(e).match(/(\d+)\s*(?:-|–|through)/);
    if (m) errCol = Math.min(parseInt(m[1], 10), tex.length - 1);
  }
  const candidates: [number, number][] = errCol != null ? [[errCol, errCol], [Math.max(0, errCol - 3), Math.min(tex.length, errCol + 3)]] : [];

  const fixSegment = (seg: string): string => {
    let s = seg;
    // 1) \mathop{...} 拼写错位（截图里的 \mathop{u=x^{2}- y^{2}}）：包 \operatorname{}，语义保留
    s = s.replace(/\\mathop\{/g, "\\operatorname{");
    // 2) \left→(  \right→)（括号内容已由 {..} 界定，语义基本等价）
    s = s.replace(/\\left(?![a-zA-Z])/g, "(").replace(/\\right(?![a-zA-z])/g, ")");
    // 3) 裸 \mathop → \phi（字形残差）
    s = s.replace(/\\mathop(?![a-zA-Z])/g, "\\phi");
    // 4) 清空 align 分隔符错误摆位：\nonumber 类命令后没有有效行 → 去掉 \\ 换行符
    //    （更通用的处理：如果段内 \\ 多于1但无 &，说明是非阵列环境误用，逐处剥掉）
    return s;
  };

  const tryFixed = (s: string): string | null => {
    const f = fixSegment(s);
    if (render(f)) return f;
    // 4) 配对修复：\left/\right 数量不一致时在末尾补对应侧
    const lefts = (f.match(/\\left(?![a-zA-Z])/g) ?? []).length;
    const rights = (f.match(/\\right(?![a-zA-Z])/g) ?? []).length;
    if (lefts > rights) {
      const g = f + " \\right)".slice(0, "\\right".length) + ")";
      if (render(g)) return g;
      const h = f + "\\right.";
      if (render(h)) return h;
    }
    if (rights > lefts) {
      const g = "\\left(" + f;
      if (render(g)) return g;
    }
    // 5) 多余 }：去掉末尾的 } 重试
    let g2 = f;
    while (g2.endsWith("}") && g2.length > 1) {
      g2 = g2.slice(0, -1);
      if (render(g2)) return g2;
    }
    return null;
  };

  // 整体修复
  const whole = tryFixed(tex);
  if (whole) return whole;
  // 窄列修复：把 [from,to] 段换掉后拼回
  for (const [from, to] of candidates) {
    const seg = tex.slice(from, to + 1);
    const fixed = tryFixed(seg);
    if (fixed) {
      const joined = tex.slice(0, from) + fixed + tex.slice(to + 1);
      if (render(joined)) return joined;
    }
  }
  return null;
}

/**
 * v0.27.1 rehype 清理：题库正文可能来自 AI 转写/外部导入，其中内嵌原始 HTML
 * （table/span/sub 等，rehype-raw 放行后正常排版）。这里把真正危险的部分剥掉：
 * script/iframe/object/embed/form 等可执行/可外联的标签直接删除，所有 on* 事件
 * 属性与 javascript: 链接剔除。样式 style 保留（AI 转写的表格靠它居中/边框）。
 */
const RAW_HTML_BLOCKLIST = new Set(["script", "iframe", "object", "embed", "form", "meta", "link", "base"]);

export function rehypeQvSanitize() {
  return (tree: Parameters<typeof visit>[0]) => {
    visit(tree, "element", (node, index, parent) => {
      const el = node as { tagName?: string; properties?: Record<string, unknown> };
      const p = parent as { children?: unknown[] } | undefined;
      if (el.tagName && RAW_HTML_BLOCKLIST.has(el.tagName)) {
        if (p?.children && index != null) {
          p.children.splice(index, 1);
          return index; // 重扫被前移的兄弟节点
        }
        return;
      }
      const props = el.properties;
      if (!props) return;
      for (const key of Object.keys(props)) {
        if (/^on/i.test(key)) delete props[key];
        const v = props[key];
        if (typeof v === "string" && /^\s*javascript\s*:/i.test(v)) delete props[key];
      }
    });
  };
}

/**
 * KaTeX 0.19 把 ≠（\neq、\ne 乃至字面 ≠ 全走同一条 \html@mathml 路径）在
 * HTML 分支渲染成"斜杠 rlap 叠等号"的复合结构：斜杠是绝对定位的私有区
 * 字形 U+E020，叠加在后面的等号上。该叠加定位在 macOS WKWebView 上失效
 * （斜杠被挤到等号左边，用户看到 "/ ="），在 Chromium 上斜杠则完全不可见。
 * 这里在渲染产物里把这个确定性的复合结构折叠回单字形 ≠（KaTeX_Main
 * 字体本身带 ≠ 字形，普通文本节点即可）。
 */
const NEQ_COMPOSITE_RE =
  /<span class="mrel"><span class="mrel"><span class="mord katex-vbox"><span class="katex-thinbox"><span class="rlap">[\s\S]*?<\/span><\/span><\/span><\/span><span class="mspace nobreak"><\/span><span class="mrel">=<\/span><\/span>/g;

function collapseNeqComposite(html: string): string {
  return html.replace(NEQ_COMPOSITE_RE, '<span class="mrel">≠</span>');
}

/**
 * rehype 插件：行为同 rehype-katex（渲染 language-math / math-inline /
 * math-display 元素），但渲染后对 ≠ 复合结构做折叠（见上）。
 * 出错时降级渲染（红色原文），不抛异常。
 */
export function rehypeKatexQv(options?: Record<string, unknown>) {
  return (tree: any, file: any) => {
    visitParents(tree, "element", (element: any, parents: any[]) => {
      const classes: string[] = Array.isArray(element.properties?.className)
        ? element.properties.className
        : [];
      const languageMath = classes.includes("language-math");
      const mathDisplay = classes.includes("math-display");
      const mathInline = classes.includes("math-inline");
      if (!languageMath && !mathDisplay && !mathInline) return;

      let displayMode = mathDisplay;
      let parent = parents[parents.length - 1];
      let scope = element;
      if (
        element.tagName === "code" &&
        languageMath &&
        parent?.type === "element" &&
        parent.tagName === "pre"
      ) {
        scope = parent;
        parent = parents[parents.length - 2];
        displayMode = true;
      }
      if (!parent) return;

      const raw = toText(scope, { whitespace: "pre" });
      const value = mapTexEnvironments(raw);
      // 同一行内的 $$...$$ 会被 remark-math 解析成行内数学；含 align/gather 等
      // 只能在 display 模式渲染的环境时，强制按行间公式渲染，避免红字报错。
      if (!displayMode && DISPLAY_ONLY_ENV_RE.test(value)) displayMode = true;
      let result: string;
      try {
        result = katex.renderToString(value, {
          ...options,
          displayMode,
          throwOnError: true,
        } as katex.KatexOptions);
      } catch (error) {
        file.message("Could not render math with KaTeX", { cause: error });
        try {
          result = katex.renderToString(value, {
            ...options,
            displayMode,
            strict: "ignore",
            throwOnError: false,
          } as katex.KatexOptions);
        } catch {
          const index = parent.children.indexOf(scope);
          parent.children.splice(index, 1, {
            type: "element",
            tagName: "span",
            properties: {
              className: ["katex-error"],
              style: "color:#cc0000",
              title: String(error),
            },
            children: [{ type: "text", value }],
          });
          return;
        }
      }

      result = collapseNeqComposite(result);
      const root = fromHtmlIsomorphic(result, { fragment: true });
      const index = parent.children.indexOf(scope);
      parent.children.splice(index, 1, ...(root.children as never[]));
      return SKIP;
    });
  };
}

/**
 * Markdown 渲染（题库正文专用）：
 * - KaTeX 渲染 $...$ / $$...$$ 数学公式（出错时显示红色原文，不抛异常）；
 * - 兼容 \(...\) / \[...\] 定界符（入口先归一化为 $ 定界）；
 * - ```tikz 代码块编译为 SVG（lite 模式只显示占位，供列表用）；
 * - 相对路径图片经后端转 data URL 显示。v0.40.4：只要传了图片作用域
 *  （questionId / inboxRef）就解析——lite 模式的密集列表不传作用域、仍显示
 *  [图] 占位；单题预览（题目详情/待入库预览/试卷题目/编辑器预览）传作用域，
 *  lite 下解析成功也显示真图（限高），失败才回落占位。
 */
export default function Markdown({
  body,
  questionId,
  inboxRef,
  lite = false,
}: {
  body: string;
  questionId?: string | null;
  /** v0.40.4 待入库题目的图片作用域（inbox 未进索引，按 batch+题目目录读图） */
  inboxRef?: { batch: string; questionId: string } | null;
  lite?: boolean;
}) {
  const scope = useMemo<ImageScope | null>(
    () => (questionId ? { questionId } : inboxRef ? { inbox: inboxRef } : null),
    [questionId, inboxRef?.batch, inboxRef?.questionId],
  );
  const resolved = useResolvedImages(body, scope);
  const texed = useMemo(() => normalizeTexDelimiters(resolved), [resolved]);

  return (
    <div className={lite ? "qv-md-lite" : "qv-md"}>
      <ReactMarkdown
        // v0.40.4 react-markdown v10 的 defaultUrlTransform 会把 data: URL 一律抹成
        // 空串（图片解析成 data URL 后仍不显示的真正原因）；题库的 img src 只可能
        // 来自自家解析（data URL）或 vault 内相对路径，javascript: 链接已由
        // rehypeQvSanitize 剔除，这里放行全部 URL
        urlTransform={(url) => url}
        // v0.46.0 固定插件清单集中在 src/lib/qvMarkdown.ts（GFM 与 Rust 导出侧对账用）
        remarkPlugins={QV_REMARK_PLUGINS}
        rehypePlugins={[
          // v0.27.1 AI 转写常把题目里的表格/上下标写成原始 HTML（<table>/<sub>…），
          // react-markdown 默认转义成纯文本；rehype-raw 放行后排版正常，
          // 紧跟白名单清理挡掉 script/iframe/on* 等危险内容
          rehypeRaw,
          rehypeQvSanitize,
          [
            rehypeKatexQv,
            {
              throwOnError: false,
              strict: false,
              trust: false,
              // v0.24.4 KaTeX 未内置的常用算子宏（教材常用 \diver/\rot/\bm 等，
              // 缺了会整段渲染成红色错误源码）：映射到等效内置命令。
              // v0.46.0 宏表外置到 src/lib/katexMacros.ts（新增宏先跑探针再合入）
              macros: QV_KATEX_MACROS,
            },
          ],
        ]}
        components={{
          code({ className, children }) {
            const text = String(children).replace(/\n$/, "");
            if (className?.includes("language-tikz")) {
              return <TikzBlock source={text} lite={lite} />;
            }
            return <code className={className}>{children}</code>;
          },
          // 图片：已解析成 data URL 就显示真图（lite 下限高，避免撑破列表行）；
          // 未解析（无作用域或读取失败）时 lite 显示占位、非 lite 显示原始相对路径
          img({ src, alt }) {
            const isData = typeof src === "string" && src.startsWith("data:");
            if (isData) {
              return lite ? (
                <img src={src} alt={alt} className="block max-w-full max-h-48 w-auto rounded border border-stone-200 my-1" />
              ) : (
                <img src={src} alt={alt} />
              );
            }
            if (lite) {
              return (
                <span className="inline-block px-2 py-0.5 mx-0.5 rounded bg-stone-100 text-stone-400 text-xs align-middle">
                  [图{alt ? `：${alt}` : ""}]
                </span>
              );
            }
            return <img src={src} alt={alt} />;
          },
        }}
      >
        {texed}
      </ReactMarkdown>
    </div>
  );
}
