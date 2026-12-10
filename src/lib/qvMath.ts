/**
 * 题库公式文本的纯函数修复层（v0.46.0 从 Markdown.tsx 抽出）。
 *
 * 这里只放「不依赖 React / 不依赖 mdast」的纯文本修复函数，
 * 供三处共用：
 * - Markdown.tsx 渲染前兜底（normalizeTexDelimiters 内部）
 * - remarkQvMathNormalize（mdast 插件，公式节点修复）
 * - QuestionEditor「矫正公式」（fixTexFormula）
 *
 * 新增修复函数时遵循两条纪律：
 * 1. 先用 bareTexRenders / render 探针验证「修完确实能渲染」再改；
 * 2. 改不动就原样返回，绝不丢内容。
 */
import katex from "katex";

/** KaTeX 宽松模式试渲染（strict:ignore 容忍中文等 unicode；只要求结构完整）。
 *  align、gathered 等环境只在 display 模式可用，所以同时开 displayMode 试一次。 */
export function bareTexRenders(tex: string): boolean {
  for (const displayMode of [false, true]) {
    try {
      katex.renderToString(tex, { strict: "ignore", displayMode, throwOnError: true });
      return true;
    } catch {
      // 继续尝试下一模式
    }
  }
  return false;
}

/** 试渲染（throwOnError）：inline / display 两种模式任一通过即算可渲染。 */
export function texRenders(tex: string): boolean {
  for (const displayMode of [false, true]) {
    try {
      katex.renderToString(tex, { throwOnError: true, displayMode });
      return true;
    } catch {
      // 尝试下一模式
    }
  }
  return false;
}

/**
 * v0.26.12 对解析后的 math/inlineMath 节点做内容修复：
 * 1) 节点值含 $：OCR 把两个公式写进一对定界符（"设 $A$ 在 $B$"），切成两个公式；
 * 2) 节点值含裸 \command：把连续命令段合并包 $...$（对 69.4% "$yu_x+xu_y=\frac{x}{y} u$" 这类
 *    公式内部混入第二段命令的修复）。
 */
export function fixMathNodeValue(v: string): string {
  // align/gather 等显示环境只能在 display 模式渲染；只试 inline 会把本可渲染的
  // 公式误判为"坏公式"进入下面的修复分支，反而改坏内容。
  const render = texRenders;
  if (render(v)) return v;

  // 1) 段内 $ 切成多个公式
  if (v.includes("$")) {
    const parts = v.split("$").map((p) => p.trim()).filter(Boolean);
    if (parts.length > 1 && parts.every((p) => bareTexRenders(p))) return parts.join(" $ ");
  }

  // 2) 裸 \command 段：合并连续命令段后整体包裹
  if (/\\[a-zA-Z]/.test(v)) {
    const cmdGroupRe = /(?:\\[a-zA-Z]+(?:\{[^{}]*\})?|\\.)/g;
    const groups: [number, number][] = [];
    let m: RegExpExecArray | null;
    while ((m = cmdGroupRe.exec(v)) !== null) groups.push([m.index, m.index + m[0].length]);
    if (groups.length > 0) {
      const merged: [number, number][] = [];
      let cur: [number, number] = [...groups[0]];
      for (let i = 1; i < groups.length; i++) {
        if (groups[i][0] - cur[1] <= 1) cur[1] = groups[i][1];
        else {
          merged.push(cur);
          cur = [...groups[i]];
        }
      }
      merged.push(cur);
      let result = "";
      let pos = 0;
      for (const [s, e] of merged) {
        result += v.slice(pos, s);
        const seg = v.slice(s, e);
        result += bareTexRenders(seg) ? `$${seg}$` : seg;
        pos = e;
      }
      result += v.slice(pos);
      if (render(result)) return result;
    }
  }
  return v;
}

/**
 * 多行公式环境行距加宽：KaTeX 的 cases/aligned 等环境行距只按内容高度排，
 * 分数（尤其 \dfrac）较高的行在 13-15px 字号下会与下一行相触（像素取整吃掉
 * 间隙）；下方 .mfrac transform 修复又向下逃逸 3px。CSS 改不了 KaTeX 内部
 * 行偏移（JS 算好的固定值），但可以在源码里给裸 `\\` 行分隔符注入可选间距
 * `\\[0.7em]`（KaTeX 支持），这是真正的布局间距，能被 vlist 行偏移吸收。
 * 已带间距的 `\\[6pt]` 与下一行以 `[` 开头的情况不碰。
 */
const ARRAY_ENV =
  "cases|align|aligned|alignat|gathered|array|matrix|pmatrix|bmatrix|vmatrix|Vmatrix|Bmatrix";
const ARRAY_RE = new RegExp(`\\\\begin\\{(${ARRAY_ENV})\\}([\\s\\S]*?)\\\\end\\{\\1\\}`, "g");

export function loosenArrayRows(tex: string): string {
  return tex.replace(ARRAY_RE, (_all, env: string, inner: string) => {
    const loosened = inner.replace(/\\\\(?!\[)/g, "\\\\[0.7em]");
    return `\\begin{${env}}${loosened}\\end{${env}}`;
  });
}

/**
 * KaTeX 0.19 不支持的 amsmath 显示环境映射到等效环境（否则整段红字报
 * "No such environment"）：flalign、eqnarray → aligned；multline → gathered。
 * align、alignat、gather 系列本身受支持，仅在行内模式受限（见 rehypeKatexQv）。
 */
const TEX_ENV_ALIASES: Record<string, string> = {
  flalign: "aligned",
  "flalign*": "aligned",
  eqnarray: "aligned",
  "eqnarray*": "aligned",
  multline: "gathered",
  "multline*": "gathered",
};

/** begin/end 成对改名，保持环境参数（如 alignat 的 {列数}）原样。 */
export function mapTexEnvironments(tex: string): string {
  return tex.replace(/\\(begin|end)\{([a-zA-Z*]+)\}/g, (all, cmd: string, env: string) => {
    const alias = TEX_ENV_ALIASES[env];
    return alias ? `\\${cmd}{${alias}}` : all;
  });
}

/** 只能在 display 模式渲染的环境：被解析成行内数学时须强制按行间公式渲染。 */
export const DISPLAY_ONLY_ENV_RE =
  /\\begin\{(align|align\*|alignat|alignat\*|gather|gather\*|flalign|flalign\*|eqnarray|eqnarray\*|multline|multline\*)\}/;

/**
 * 数学符号渲染纠偏：
 * 1. KaTeX 0.19 的 \neq/\ne 在 HTML 分支是 \html@mathml{\not=}{…} 组合式实现
 *    （零宽 rlap 盒叠斜杠），该定位在 macOS WKWebView 上会失效、斜杠独立占宽
 *    把等号挤开——统一换成字面 ≠（KaTeX_Main 单字形，无叠加定位）。
 * 2. OCR/LLM 常把 ≠ 识别成字面 "/="、≤ ≥ 识别成 "<=" ">="。字面 "/=" 只在
 *    "独立成符"上下文里才是 ≠ 残骸——前面是空白/右括号、后面是空白/左括号/数字；
 *    前面是字母的 a/b=c（除法接等号）不动。
 */
export function fixOcrMathOps(tex: string): string {
  return tex
    .replace(/\\neq\b|\\ne\b|\\not\s*=(?!=)/g, "≠")
    .replace(/(?:^|(?<=[\s)\]}]))\/=(?=[\s([{0-9]|$)/g, "≠")
    .replace(/<=/g, "\\le ")
    .replace(/>=/g, "\\ge ");
}

/**
 * \(...\) 定界符转换（解析前必须做：remark-parse 会把 \ ( 当字符转义吞掉反斜杠，
 * mdast 文本节点里永远看不到 `\(`，AFFiNE 式节点级判定在此不可行）。
 * 配对规则 = 「行级 + 表格单元格边界感知」（改进方案 P0 的跨单元格安全要求的
 * 等价实现）：同一行内配对；含 `|` 的表格行按单元格分段，`\(` 与 `\)` 分属
 * 不同单元格时不粘合，各按落单原样保留。
 */
export function convertParenDelimiters(body: string): string {
  return body
    .split("\n")
    .map((line) =>
      line.includes("|")
        ? line
            .split(/(\|)/)
            .map((seg) => (seg === "|" ? seg : pairParenSegment(seg)))
            .join("")
        : pairParenSegment(line),
    )
    .join("\n");
}

function pairParenSegment(seg: string): string {
  let out = "";
  let rest = seg;
  for (;;) {
    const open = rest.indexOf("\\(");
    if (open < 0) {
      out += rest;
      break;
    }
    const close = rest.indexOf("\\)", open + 2);
    if (close < 0) {
      out += rest; // 落单 \(：原样保留（markdown 转义后显示为字面括号）
      break;
    }
    out += `${rest.slice(0, open)}$${rest.slice(open + 2, close)}$`;
    rest = rest.slice(close + 2);
  }
  return out;
}

/**
 * \[...\] 定界符转换（解析前必须做，理由同上）。配对范围 = 「连续非空行块」
 * （段落内）：\[ 与 \] 之间隔了空行（另一个段落）时不粘合；不配对原样保留。
 */
export function convertBracketDelimiters(body: string): string {
  const lines = body.split("\n");
  const out: string[] = [];
  let i = 0;
  while (i < lines.length) {
    if (lines[i].trim() === "") {
      out.push(lines[i]);
      i++;
      continue;
    }
    let j = i;
    while (j < lines.length && lines[j].trim() !== "") j++;
    out.push(pairBracketBlock(lines.slice(i, j).join("\n")));
    i = j;
  }
  return out.join("\n");
}

function pairBracketBlock(block: string): string {
  let out = "";
  let rest = block;
  for (;;) {
    const open = rest.indexOf("\\[");
    if (open < 0) {
      out += rest;
      break;
    }
    const close = rest.indexOf("\\]", open + 2);
    if (close < 0) {
      out += rest; // 落单 \[：原样保留
      break;
    }
    out += `${rest.slice(0, open)}\n$$\n${rest.slice(open + 2, close).trim()}\n$$\n`;
    rest = rest.slice(close + 2);
  }
  return out;
}
