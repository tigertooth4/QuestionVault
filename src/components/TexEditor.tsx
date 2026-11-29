import { useEffect, useMemo, useRef, useState } from "react";

/**
 * v0.27.0 带 LaTeX/Markdown 语法高亮的正文编辑器。
 * 实现：透明文字的 textarea 叠在同尺寸的高亮 <pre> 之上（经典 overlay 技巧），
 * 滚动时同步偏移。textarea 负责输入/光标/选区/粘贴，pre 只负责显色。
 * 两处字体、字号、行高、padding、边框必须完全一致，否则文字错位。
 *
 * 高亮规则（轻量，不做完整 Markdown 解析）：
 * - $$...$$ 独立公式 / $...$ 行内公式：绿色底调，内部 \command 标红；
 * - 未闭合的 $...（含反斜杠、到行尾）：按"输入中的公式"同样高亮；
 * - # 标题行：紫色加粗；
 * - ![..](..) 图片：琥珀色。
 *
 * v0.31.3 内建查找/替换栏（v0.31.3 导出页可编辑源码需要）：
 * - ⌘/Ctrl+F 查找、⌘/Ctrl+H 替换（focus 在编辑器内时）；
 * - Enter / Shift+Enter 下一个 / 上一个，Esc 关闭；
 * - 命中全部以琥珀色底标出，当前命中加深；支持区分大小写开关、逐个替换与全部替换。
 */

type Tok = { text: string; cls?: string };
type Range = [number, number];

/** 公式内部二次切分：\command 单独染色，其余用公式底色 */
function mathToks(text: string, base: string): Tok[] {
  const out: Tok[] = [];
  const re = /\\[a-zA-Z]+|\\./gs;
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    if (m.index > last) out.push({ text: text.slice(last, m.index), cls: base });
    out.push({ text: m[0], cls: `${base} text-rose-600 font-semibold` });
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push({ text: text.slice(last), cls: base });
  return out;
}

const PATTERN = new RegExp(
  [
    String.raw`(\$\$[\s\S]*?(?:\$\$)|\$\$[\s\S]*)`, // 1) $$...$$（未闭合则吞到结尾，输入中状态）
    String.raw`(\$[^$\n]*\$)`, //                      2) $...$ 行内公式
    String.raw`(\$[^$\n]*\\[^$\n]*$)`, //              3) 未闭合但含 \command 的 $（输入中）
    String.raw`(^\s*#{1,6}[^\n]*$)`, //                 4) 标题行
    String.raw`(!\[[^\]]*\]\([^)\n]*\))`, //            5) 图片
  ].join("|"),
  "gm",
);

export function tokenizeTex(src: string): Tok[] {
  const toks: Tok[] = [];
  let last = 0;
  let m: RegExpExecArray | null;
  PATTERN.lastIndex = 0;
  while ((m = PATTERN.exec(src)) !== null) {
    if (m.index > last) toks.push({ text: src.slice(last, m.index) });
    const t = m[0];
    if (m[1] != null) {
      const closed = t.endsWith("$$") && t.length > 4;
      const body = closed ? t.slice(2, -2) : t.slice(2);
      toks.push({ text: t.slice(0, 2), cls: "text-blue-500 font-semibold" });
      toks.push(...mathToks(body, "text-emerald-800"));
      if (closed) toks.push({ text: "$$", cls: "text-blue-500 font-semibold" });
    } else if (m[2] != null || m[3] != null) {
      const closed = m[2] != null;
      const body = closed ? t.slice(1, -1) : t.slice(1);
      toks.push({ text: "$", cls: "text-blue-500 font-semibold" });
      toks.push(...mathToks(body, "text-emerald-700"));
      if (closed) toks.push({ text: "$", cls: "text-blue-500 font-semibold" });
    } else if (m[4] != null) {
      toks.push({ text: t, cls: "text-purple-700 font-semibold" });
    } else if (m[5] != null) {
      toks.push({ text: t, cls: "text-amber-700" });
    }
    last = m.index + t.length;
    if (t.length === 0) PATTERN.lastIndex++; // 零宽匹配保险，防死循环
  }
  if (last < src.length) toks.push({ text: src.slice(last) });
  return toks;
}

/** v0.31.3 查找命中区间（升序、不重叠）；空查询返回空数组 */
export function findRanges(value: string, query: string, caseSensitive: boolean): Range[] {
  if (!query) return [];
  const hay = caseSensitive ? value : value.toLowerCase();
  const needle = caseSensitive ? query : query.toLowerCase();
  const out: Range[] = [];
  let from = 0;
  while (out.length < 5000) {
    const i = hay.indexOf(needle, from);
    if (i < 0) break;
    out.push([i, i + needle.length]);
    from = i + Math.max(1, needle.length);
  }
  return out;
}

/**
 * v0.38.0 纯 LaTeX 词法（导出页 .tex 源码用；md 模式见 tokenizeTex）：
 * - % 注释（\% 转义除外）→ 灰斜体；
 * - \command → 蓝粗；\begin / \end → 紫粗；
 * - { } 花括号 → 琥珀；[ ] 方括号 → 淡琥珀；
 * - $$...$$ / $...$ 公式：蓝色定界符 + 公式底色，公式内 \command 标红（与 md 模式一致）。
 */
export function tokenizeLatex(src: string): Tok[] {
  const toks: Tok[] = [];
  let buf = "";
  const flush = (cls?: string) => {
    if (buf) {
      toks.push(cls ? { text: buf, cls } : { text: buf });
      buf = "";
    }
  };
  let i = 0;
  const n = src.length;
  while (i < n) {
    const ch = src[i];
    // % 注释（前一个字符不是 \ 转义）
    if (ch === "%" && src[i - 1] !== "\\") {
      flush();
      let j = src.indexOf("\n", i);
      if (j < 0) j = n;
      toks.push({ text: src.slice(i, j), cls: "text-stone-400 italic" });
      i = j;
      continue;
    }
    // 公式：$$...$$（可跨行；未闭合吞到结尾）/ $...$（不跨行）
    if (ch === "$") {
      const dbl = src[i + 1] === "$";
      const delim = dbl ? "$$" : "$";
      const bodyStart = i + delim.length;
      let end = -1;
      if (dbl) {
        const k = src.indexOf("$$", bodyStart);
        end = k < 0 ? n : k;
      } else {
        let from = bodyStart;
        while (from < n) {
          const p = src.indexOf("$", from);
          if (p < 0) break;
          if (src[p + 1] === "$") {
            from = p + 2; // 跳过 $$ 的开头，不当行内定界符
            continue;
          }
          const nl = src.indexOf("\n", from);
          if (nl >= 0 && p > nl) break; // 不跨行
          end = p;
          break;
        }
        if (end < 0) end = n; // 未闭合：吞到结尾（输入中状态）
      }
      flush();
      toks.push({ text: delim, cls: "text-blue-500 font-semibold" });
      toks.push(
        ...mathToks(src.slice(bodyStart, end), dbl ? "text-emerald-800" : "text-emerald-700"),
      );
      if (end < n) toks.push({ text: delim, cls: "text-blue-500 font-semibold" });
      i = end < n ? end + delim.length : n;
      continue;
    }
    // 命令：\begin / \end 紫色，其余蓝色
    if (ch === "\\") {
      const m = /^\\[a-zA-Z@]+|^\\[^a-zA-Z\s]/.exec(src.slice(i));
      if (m) {
        const word = m[0];
        flush();
        toks.push({
          text: word,
          cls:
            word === "\\begin" || word === "\\end"
              ? "text-purple-700 font-semibold"
              : "text-blue-700 font-semibold",
        });
        i += word.length;
        continue;
      }
      buf += ch;
      i++;
      continue;
    }
    // 花括号 / 方括号
    if (ch === "{" || ch === "}") {
      flush();
      toks.push({ text: ch, cls: "text-amber-700" });
      i++;
      continue;
    }
    if (ch === "[" || ch === "]") {
      flush();
      toks.push({ text: ch, cls: "text-amber-600/80" });
      i++;
      continue;
    }
    buf += ch;
    i++;
  }
  flush();
  return toks;
}

/** 与 textarea 完全一致的排版参数（pre 与 textarea 共用） */
const LAYOUT =
  "px-3 py-2 border rounded font-mono text-[13px] leading-[1.55] whitespace-pre-wrap break-words";

export default function TexEditor({
  value,
  onChange,
  onValueChange,
  onPaste,
  onKeyDown,
  textareaRef,
  rows = 18,
  placeholder,
  /** v0.31.2 只读模式：禁止编辑与粘贴，光标隐藏（仍可用查找定位） */
  readOnly = false,
  /** v0.31.3 启用内建查找/替换栏（⌘F / ⌘H） */
  findReplace = false,
  /** v0.36.3 左侧行号栏（导出页 LaTeX 源码查看用；与编辑区同步滚动） */
  lineNumbers = false,
  /** v0.38.0 词法模式："md" = 题面 Markdown+公式；"latex" = 纯 LaTeX 源码（导出页） */
  lang = "md",
  /** v0.38.0 固定像素高度（导出页与右侧 PDF 预览初始高度对齐）；设置后内部滚动、不可拖拽 */
  height = null,
}: {
  value: string;
  onChange?: (e: React.ChangeEvent<HTMLTextAreaElement>) => void;
  /** 程序化改值（查找替换/剪切粘贴按钮）：直接给新全文，比合成 ChangeEvent 可靠 */
  onValueChange?: (next: string) => void;
  onPaste?: (e: React.ClipboardEvent<HTMLTextAreaElement>) => void;
  onKeyDown?: (e: React.KeyboardEvent<HTMLTextAreaElement>) => void;
  textareaRef?: React.RefObject<HTMLTextAreaElement | null>;
  rows?: number;
  placeholder?: string;
  readOnly?: boolean;
  findReplace?: boolean;
  lineNumbers?: boolean;
  lang?: "md" | "latex";
  height?: number | null;
}) {
  const hlRef = useRef<HTMLPreElement>(null);
  const localTaRef = useRef<HTMLTextAreaElement | null>(null);
  const taRef = textareaRef ?? localTaRef;
  const toks = useMemo(
    () => (lang === "latex" ? tokenizeLatex(value) : tokenizeTex(value)),
    [value, lang],
  );

  // ---------- v0.31.3 查找 / 替换 ----------
  const [findOpen, setFindOpen] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const [replaceText, setReplaceText] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [cur, setCur] = useState(0);
  const findInputRef = useRef<HTMLInputElement>(null);
  const replaceInputRef = useRef<HTMLInputElement>(null);
  /** 值更新后要恢复的光标/选区（替换/粘贴后定位到插入点） */
  const pendingSel = useRef<Range | null>(null);

  // v0.38.1：从编辑框拖出鼠标时，浏览器会在底下的高亮 <pre> 上继续生成"文档选区"，
  // 高亮条随之溢出到 PDF 预览等其它元素。记录按下起点是否在编辑框内，一旦发现
  // 文档选区的端点跑出编辑框就清掉它（textarea 自身的选区是独立的，不受影响）。
  const wrapRef = useRef<HTMLDivElement>(null);
  const selStartIn = useRef(false);

  const ranges = useMemo(
    () => (findReplace && findOpen ? findRanges(value, findQuery, caseSensitive) : []),
    [findReplace, findOpen, value, findQuery, caseSensitive],
  );
  const curSafe = ranges.length === 0 ? 0 : Math.min(cur, ranges.length - 1);

  const gutterRef = useRef<HTMLDivElement>(null);
  const syncScroll = (e: React.UIEvent<HTMLTextAreaElement>) => {
    const pre = hlRef.current;
    if (!pre) return;
    pre.scrollTop = e.currentTarget.scrollTop;
    pre.scrollLeft = e.currentTarget.scrollLeft;
    if (gutterRef.current) gutterRef.current.scrollTop = e.currentTarget.scrollTop;
  };

  /** 程序化改值：优先 onValueChange，否则合成一个最小 ChangeEvent 给 onChange */
  const applyEdit = (next: string, sel?: Range) => {
    if (onValueChange) onValueChange(next);
    else if (onChange)
      onChange({ target: { value: next } } as React.ChangeEvent<HTMLTextAreaElement>);
    if (sel) pendingSel.current = sel;
  };

  // 值变化后恢复光标（替换/粘贴的落点）
  useEffect(() => {
    const p = pendingSel.current;
    if (!p) return;
    pendingSel.current = null;
    const ta = taRef.current;
    if (!ta) return;
    ta.focus();
    ta.setSelectionRange(p[0], p[1]);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value]);

  useEffect(() => {
    if (findOpen) (findQuery ? replaceInputRef : findInputRef).current?.focus();
  }, [findOpen, findQuery]);

  // v0.38.1 选区限制：见上方 wrapRef 注释
  useEffect(() => {
    const wrap = wrapRef.current;
    if (!wrap) return;
    const onDown = (e: MouseEvent) => {
      selStartIn.current = e.target instanceof Node && wrap.contains(e.target);
    };
    const onSel = () => {
      if (!selStartIn.current) return;
      const sel = document.getSelection();
      if (!sel || sel.isCollapsed || sel.rangeCount === 0) return;
      // 从编辑框（textarea 是表单控件）发起的拖选不可能产生"正当的"文档选区——
      // 任何此刻出现的非折叠文档选区都是浏览器在底下 <pre> 上续出来的游离选区，
      // 一律清掉。端点在编辑框内部（pre 文本）的也要清，否则高亮条会透过
      // 透明文字的 textarea 显出来。
      sel.removeAllRanges();
    };
    const onUp = () => {
      // 抬手后浏览器会把这次拖选以"折叠 range + 未归一化文本"的形式残留在
      // 文档选区里（isCollapsed=true 但 toString() 有内容、0 个 rect、不绘制），
      // 普通清除逻辑因 isCollapsed 跳过；且 selectionchange 可能根本不派发。
      // 在抬手后一小段时间内无条件清除若干次，最后才复位标志——之后若在新
      // 起点按下，mousedown 会立即改写标志。
      let n = 0;
      const sweep = () => {
        const sel = document.getSelection();
        // 只清"残留选区"（折叠 range 但 toString 非空的 Blink 怪象）；普通折叠
        // 光标不动。removeAllRanges 会连带清掉 textarea 的原生选区，先快照再恢复。
        if (sel && sel.toString() !== "") {
          const ta = taRef.current;
          const ss = ta?.selectionStart ?? null;
          const se = ta?.selectionEnd ?? null;
          sel.removeAllRanges();
          if (ta && ss != null && se != null) ta.setSelectionRange(ss, se);
        }
        if (++n < 5) window.setTimeout(sweep, 50);
        else selStartIn.current = false;
      };
      sweep();
    };
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("mouseup", onUp, true);
    document.addEventListener("selectionchange", onSel);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      document.removeEventListener("mouseup", onUp, true);
      document.removeEventListener("selectionchange", onSel);
    };
  }, []);

  const jumpTo = (i: number) => {
    if (ranges.length === 0) return;
    const idx = ((i % ranges.length) + ranges.length) % ranges.length;
    setCur(idx);
    const ta = taRef.current;
    if (!ta) return;
    ta.focus();
    ta.setSelectionRange(ranges[idx][0], ranges[idx][1]);
  };

  const openFind = (toReplace: boolean) => {
    if (!findReplace) return;
    setFindOpen(true);
    setCur(0);
    // 有选区时把选区内容带进查找框
    const ta = taRef.current;
    if (ta && ta.selectionStart !== ta.selectionEnd && !findQuery) {
      setFindQuery(value.slice(ta.selectionStart, ta.selectionEnd).slice(0, 200));
    }
    setTimeout(() => (toReplace ? replaceInputRef : findInputRef).current?.select(), 30);
  };

  const doReplace = () => {
    const [ms, me] = ranges[curSafe] ?? [];
    if (ms == null) return;
    applyEdit(value.slice(0, ms) + replaceText + value.slice(me), [
      ms + replaceText.length,
      ms + replaceText.length,
    ]);
  };

  const doReplaceAll = () => {
    if (ranges.length === 0) return;
    const next = value.split(findQuery).join(replaceText);
    applyEdit(next, [0, 0]);
    setCur(0);
  };

  const onTaKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    const mod = e.metaKey || e.ctrlKey;
    if (mod && !e.shiftKey && (e.key === "f" || e.key === "F")) {
      e.preventDefault();
      openFind(false);
      return;
    }
    if (mod && (e.key === "h" || e.key === "H")) {
      e.preventDefault();
      openFind(true);
      return;
    }
    onKeyDown?.(e);
  };

  // 把查找命中区间叠进高亮 token 流（全部琥珀底，当前命中加深）
  const renderToks = () => {
    if (ranges.length === 0) {
      return toks.map((t, i) =>
        t.cls ? (
          <span key={i} className={t.cls}>
            {t.text}
          </span>
        ) : (
          t.text
        ),
      );
    }
    const nodes: React.ReactNode[] = [];
    let pos = 0;
    let ri = 0;
    toks.forEach((t, i) => {
      const start = pos;
      const end = pos + t.text.length;
      pos = end;
      while (ri < ranges.length && ranges[ri][1] <= start) ri++;
      const parts: React.ReactNode[] = [];
      let s = start;
      let rj = ri;
      while (rj < ranges.length && ranges[rj][0] < end) {
        const [rs, re] = ranges[rj];
        if (rs > s) parts.push(spanTok(t.text.slice(s - start, rs - start), t.cls));
        const ms = Math.max(rs, s);
        const me = Math.min(re, end);
        parts.push(
          spanTok(
            t.text.slice(ms - start, me - start),
            t.cls,
            rj === curSafe ? "bg-amber-400/70" : "bg-amber-200/60 rounded-[2px]",
          ),
        );
        s = me;
        rj++;
      }
      if (s < end) parts.push(spanTok(t.text.slice(s - start, end - start), t.cls));
      nodes.push(<span key={i}>{parts}</span>);
    });
    return nodes;
  };

  return (
    // v0.38.1：select-none 包住整个编辑区，底下高亮的 <pre> 不再成为拖选目标；
    // textarea 是表单控件，内部选词/选码不受影响（再补 select-text 双保险）
    <div ref={wrapRef} className="relative select-none">
      {findReplace && findOpen && (
        <div className="flex flex-wrap items-center gap-1.5 px-2 py-1.5 border-b border-stone-200 bg-stone-50 text-[11px]">
          <input
            ref={findInputRef}
            value={findQuery}
            onChange={(e) => {
              setFindQuery(e.target.value);
              setCur(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                jumpTo(curSafe + (e.shiftKey ? -1 : 1));
              } else if (e.key === "Escape") {
                setFindOpen(false);
                taRef.current?.focus();
              }
            }}
            placeholder="查找…"
            className="w-36 px-1.5 py-0.5 border border-stone-300 rounded bg-white focus:border-blue-400 focus:outline-none"
          />
          <span className="text-stone-400 tabular-nums shrink-0">
            {ranges.length === 0 ? (findQuery ? "0/0" : "") : `${curSafe + 1}/${ranges.length}`}
          </span>
          <button
            onClick={() => jumpTo(curSafe - 1)}
            disabled={ranges.length === 0}
            className="px-1.5 py-0.5 rounded border border-stone-200 bg-white hover:bg-stone-100 disabled:opacity-40"
            title="上一个（Shift+Enter）"
          >
            ↑
          </button>
          <button
            onClick={() => jumpTo(curSafe + 1)}
            disabled={ranges.length === 0}
            className="px-1.5 py-0.5 rounded border border-stone-200 bg-white hover:bg-stone-100 disabled:opacity-40"
            title="下一个（Enter）"
          >
            ↓
          </button>
          <button
            onClick={() => setCaseSensitive((v) => !v)}
            className={`px-1.5 py-0.5 rounded border ${
              caseSensitive
                ? "border-blue-400 bg-blue-50 text-blue-600"
                : "border-stone-200 bg-white hover:bg-stone-100"
            }`}
            title="区分大小写"
          >
            Aa
          </button>
          {!readOnly && (
            <>
              <span className="text-stone-300">|</span>
              <input
                ref={replaceInputRef}
                value={replaceText}
                onChange={(e) => setReplaceText(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    doReplace();
                  } else if (e.key === "Escape") {
                    setFindOpen(false);
                    taRef.current?.focus();
                  }
                }}
                placeholder="替换为…"
                className="w-36 px-1.5 py-0.5 border border-stone-300 rounded bg-white focus:border-blue-400 focus:outline-none"
              />
              <button
                onClick={doReplace}
                disabled={ranges.length === 0}
                className="px-1.5 py-0.5 rounded border border-stone-200 bg-white hover:bg-stone-100 disabled:opacity-40"
                title="替换当前命中（Enter）"
              >
                替换
              </button>
              <button
                onClick={doReplaceAll}
                disabled={ranges.length === 0}
                className="px-1.5 py-0.5 rounded border border-stone-200 bg-white hover:bg-stone-100 disabled:opacity-40"
                title="替换全部命中"
              >
                全部替换
              </button>
            </>
          )}
          <button
            onClick={() => {
              setFindOpen(false);
              taRef.current?.focus();
            }}
            className="px-1.5 py-0.5 rounded border border-stone-200 bg-white hover:bg-stone-100 ml-auto"
            title="关闭（Esc）"
          >
            ✕
          </button>
        </div>
      )}
      {/* v0.36.5：行号槽改为绝对定位锚定到 textarea 高度。原先它作为 flex
          子项撑满全文高度，把外层容器撑高，pre（absolute inset-0）随之超出
          textarea 底边，把文件后面的行画到编辑框外；流内保留等宽 spacer
          占位，布局几何不变。 */}
      <div className="relative">
        {lineNumbers && (
          <div
            ref={gutterRef}
            aria-hidden
            className="absolute left-0 top-0 bottom-0 overflow-hidden select-none border-y border-l border-stone-300 rounded-l bg-stone-50 py-2 pl-1.5 pr-2 text-right font-mono text-[13px] leading-[1.55] text-stone-400"
            style={{ width: `${String(value.split("\n").length).length + 2.5}ch` }}
          >
            {value.split("\n").map((_, i) => (
              <div key={i}>{i + 1}</div>
            ))}
            {/* 与底层 pre 末尾的 {"\\n"} 对齐，保持等高 */}
            <div>{" "}</div>
          </div>
        )}
        <div className="flex">
          {lineNumbers && (
            <div
              aria-hidden
              className="shrink-0"
              style={{ width: `${String(value.split("\n").length).length + 2.5}ch` }}
            />
          )}
          <div className={`relative min-w-0 flex-1 ${lineNumbers ? "-ml-px" : ""}`}>
        <pre
          ref={hlRef}
          aria-hidden
          className={`absolute inset-0 m-0 ${LAYOUT} border-transparent pointer-events-none overflow-hidden select-none`}
        >
          {renderToks()}
          {"\n"}
        </pre>
        <textarea
          ref={taRef}
          value={value}
          // v0.38.0：导出页只传 onValueChange——手写输入也要能改值（此前导出页键盘输入静默丢失）
          onChange={onChange ?? ((e) => onValueChange?.(e.target.value))}
          onPaste={onPaste}
          onScroll={syncScroll}
          onKeyDown={onTaKeyDown}
          rows={height ? 1 : rows}
          placeholder={placeholder}
          spellCheck={false}
          readOnly={readOnly}
          className={`qv-tex-input select-text relative block w-full ${LAYOUT} ${
            height ? "resize-none overflow-y-auto" : "resize-y"
          } border-stone-300 bg-transparent focus:border-blue-400 focus:outline-none placeholder:text-stone-300 ${
            lineNumbers ? "rounded-l-none" : ""
          }`}
          style={{
            // 文字透明，由底下的 pre 显色；光标与选区保持可见（只读时藏光标）
            color: "transparent",
            WebkitTextFillColor: "transparent",
            caretColor: readOnly ? "transparent" : "#44403c",
            ...(height ? { height } : {}),
          }}
        />
          </div>
        </div>
      </div>
    </div>
  );
}

function spanTok(text: string, cls?: string, extra?: string) {
  if (!text) return null;
  return <span className={`${cls ?? ""} ${extra ?? ""}`}>{text}</span>;
}
