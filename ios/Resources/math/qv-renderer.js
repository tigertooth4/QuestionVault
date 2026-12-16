/*
 * QuestionVault iPhone 版题目正文渲染管线。
 *
 * 从桌面端以下文件平移，行为保持一致（改渲染规则时两边要一起改）：
 * - src/lib/qvMath.ts：定界符归一化、环境映射、行距注入、OCR 符号纠偏、公式修复
 * - src/lib/remarkQvMathNormalize.ts：$ 兜底抢救（含 \command 判定）
 * - src/lib/katexMacros.ts：宏表
 * - src/components/Markdown.tsx：≠ 复合结构折叠、display-only 环境强制行间渲染
 * - src/index.css：分数线 transform 修复（与 loosenArrayRows 配套）
 *
 * 与桌面端的差异：markdown 解析用 marked（无 react-markdown/remark），
 * 数学段在 markdown 渲染前抽出（避免公式被 markdown 吃掉下划线/星号），
 * 文本段内再做 $ 兜底抢救。
 */
(function () {
  "use strict";

  // ---------- KaTeX 宏表（katexMacros.ts，新增宏必须先探针验证）----------
  var MACROS = {
    "\\diver": "\\operatorname{div}",
    "\\rot": "\\operatorname{rot}",
    "\\grad": "\\operatorname{grad}",
    "\\bm": "\\boldsymbol"
  };

  // ---------- 试渲染探针（qvMath.ts bareTexRenders/texRenders）----------
  function renders(tex, strictIgnore) {
    for (var i = 0; i < 2; i++) {
      var displayMode = i === 1;
      try {
        katex.renderToString(tex, {
          displayMode: displayMode,
          throwOnError: true,
          strict: strictIgnore ? "ignore" : "warn",
          macros: MACROS
        });
        return true;
      } catch (e) { /* 尝试下一模式 */ }
    }
    return false;
  }
  function texRenders(tex) { return renders(tex, false); }
  function bareTexRenders(tex) { return renders(tex, true); }

  // ---------- 环境映射（qvMath.ts mapTexEnvironments）----------
  var TEX_ENV_ALIASES = {
    "flalign": "aligned", "flalign*": "aligned",
    "eqnarray": "aligned", "eqnarray*": "aligned",
    "multline": "gathered", "multline*": "gathered"
  };
  function mapTexEnvironments(tex) {
    return tex.replace(/\\(begin|end)\{([a-zA-Z*]+)\}/g, function (all, cmd, env) {
      var alias = TEX_ENV_ALIASES[env];
      return alias ? "\\" + cmd + "{" + alias + "}" : all;
    });
  }

  // 只能在 display 模式渲染的环境（被解析成行内时强制按行间渲染）
  var DISPLAY_ONLY_ENV_RE = /\\begin\{(align|align\*|alignat|alignat\*|gather|gather\*|flalign|flalign\*|eqnarray|eqnarray\*|multline|multline\*)\}/;

  // ---------- 多行环境行距注入（qvMath.ts loosenArrayRows，与 CSS 分数线平移配套）----------
  var ARRAY_ENV = "cases|align|aligned|alignat|gathered|array|matrix|pmatrix|bmatrix|vmatrix|Vmatrix|Bmatrix";
  var ARRAY_RE = new RegExp("\\\\begin\\{(" + ARRAY_ENV + ")\\}([\\s\\S]*?)\\\\end\\{\\1\\}", "g");
  function loosenArrayRows(tex) {
    return tex.replace(ARRAY_RE, function (all, env, inner) {
      var loosened = inner.replace(/\\\\(?!\[)/g, "\\\\[0.7em]");
      return "\\begin{" + env + "}" + loosened + "\\end{" + env + "}";
    });
  }

  // ---------- OCR 符号纠偏（qvMath.ts fixOcrMathOps）----------
  function fixOcrMathOps(tex) {
    return tex
      .replace(/\\neq\b|\\ne\b|\\not\s*=(?!=)/g, "≠")
      .replace(/(?:^|(?<=[\s)\]}]))\/=(?=[\s([{0-9]|$)/g, "≠")
      .replace(/<=/g, "\\le ")
      .replace(/>=/g, "\\ge ");
  }

  // ---------- 公式内容修复（qvMath.ts fixMathNodeValue）----------
  function fixMathNodeValue(v) {
    if (texRenders(v)) return v;
    // 1) 段内 $ 切成多个公式
    if (v.indexOf("$") >= 0) {
      var parts = v.split("$").map(function (p) { return p.trim(); }).filter(Boolean);
      if (parts.length > 1 && parts.every(bareTexRenders)) return parts.join(" $ ");
    }
    // 2) 裸 \command 段：合并连续命令段后整体包裹
    if (/\\[a-zA-Z]/.test(v)) {
      var cmdGroupRe = /(?:\\[a-zA-Z]+(?:\{[^{}]*\})?|\\.)/g;
      var groups = [];
      var m;
      while ((m = cmdGroupRe.exec(v)) !== null) groups.push([m.index, m.index + m[0].length]);
      if (groups.length > 0) {
        var merged = [];
        var cur = groups[0].slice();
        for (var i = 1; i < groups.length; i++) {
          if (groups[i][0] - cur[1] <= 1) cur[1] = groups[i][1];
          else { merged.push(cur); cur = groups[i].slice(); }
        }
        merged.push(cur);
        var result = "";
        var pos = 0;
        var changed = false;
        for (var k = 0; k < merged.length; k++) {
          var s = merged[k][0], e = merged[k][1];
          var prefix = v.slice(pos, s);
          var seg = v.slice(s, e);
          var cand = prefix.trim() ? prefix + "$" + seg + "$" : "$" + seg + "$";
          if (texRenders(cand)) { result += cand; changed = true; }
          else { result += prefix + seg; }
          pos = e;
        }
        result += v.slice(pos);
        if (changed && texRenders(result)) return result;
      }
    }
    return v;
  }

  // 提升/抢救公式的内容修复管线（remarkQvMathNormalize normalizeMathValue）
  function normalizeMathValue(inner) {
    return fixOcrMathOps(loosenArrayRows(fixMathNodeValue(mapTexEnvironments(inner)))).trim();
  }

  // ---------- 定界符归一化（qvMath.ts convertParen/BracketDelimiters）----------
  function pairParenSegment(seg) {
    var out = "";
    var rest = seg;
    for (;;) {
      var open = rest.indexOf("\\(");
      if (open < 0) { out += rest; break; }
      var close = rest.indexOf("\\)", open + 2);
      if (close < 0) { out += rest; break; }
      out += rest.slice(0, open) + "$" + rest.slice(open + 2, close) + "$";
      rest = rest.slice(close + 2);
    }
    return out;
  }
  function convertParenDelimiters(body) {
    return body.split("\n").map(function (line) {
      if (!line.includes("|")) return pairParenSegment(line);
      return line.split(/(\|)/).map(function (seg) {
        return seg === "|" ? seg : pairParenSegment(seg);
      }).join("");
    }).join("\n");
  }
  function pairBracketBlock(block) {
    var out = "";
    var rest = block;
    for (;;) {
      var open = rest.indexOf("\\[");
      if (open < 0) { out += rest; break; }
      var close = rest.indexOf("\\]", open + 2);
      if (close < 0) { out += rest; break; }
      out += rest.slice(0, open) + "\n$$\n" + rest.slice(open + 2, close).trim() + "\n$$\n";
      rest = rest.slice(close + 2);
    }
    return out;
  }
  function convertBracketDelimiters(body) {
    var lines = body.split("\n");
    var out = [];
    var i = 0;
    while (i < lines.length) {
      if (lines[i].trim() === "") { out.push(lines[i]); i++; continue; }
      var j = i;
      while (j < lines.length && lines[j].trim() !== "") j++;
      out.push(pairBracketBlock(lines.slice(i, j).join("\n")));
      i = j;
    }
    return out.join("\n");
  }

  function countSingleDollars(line) {
    var n = 0;
    for (var i = 0; i < line.length; i++) {
      if (line[i] === "$" && line[i - 1] !== "\\") {
        if (line[i + 1] === "$") i++;
        else n++;
      }
    }
    return n;
  }

  // normalizeTexDelimiters 主体（Markdown.tsx）：\( \) \[ \] 转换、
  // 同行 $$...$$ 摊成块级、相邻行落单 $ 拼回。
  function normalizeTex(body) {
    var s0 = convertBracketDelimiters(convertParenDelimiters(body))
      .replace(/\$\$([^\n$]+?)\$\$/g, function (_, inner) {
        return "\n$$\n" + inner.trim() + "\n$$\n";
      });
    var lines0 = s0.split("\n");
    var joined = [];
    for (var i = 0; i < lines0.length; i++) {
      var cur = lines0[i];
      while (
        cur.indexOf("$$") < 0 &&
        countSingleDollars(cur) % 2 === 1 &&
        i + 1 < lines0.length &&
        lines0[i + 1].trim() !== "" &&
        lines0[i + 1].indexOf("$$") < 0 &&
        lines0[i + 1].indexOf("$") >= 0
      ) {
        cur = cur.trimEnd() + " " + lines0[i + 1].trim();
        i++;
      }
      joined.push(cur);
    }
    return joined.join("\n");
  }

  // ---------- $ 兜底抢救（remarkQvMathNormalize rescueDollar）----------
  function escapeHtml(s) {
    return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
  }
  // v0.48.4：抢救出的公式经 pushMath 占位符嵌回原文（保持行内位置），
  // 不再在段内单独 marked.parse（那个会把行内公式顶成独占一行）。
  function rescueDollarToTokens(text, pushMath) {
    var re = /\$([^$\n]+?)\$/g;
    var out = "";
    var last = 0;
    var m;
    var found = false;
    while ((m = re.exec(text)) !== null) {
      var inner = m[1];
      if (!/\\[a-zA-Z]/.test(inner)) continue; // 无 LaTeX 命令：疑似金额，跳过
      out += text.slice(last, m.index);
      var disp = DISPLAY_ONLY_ENV_RE.test(inner);
      out += pushMath(renderMathOrRaw(normalizeMathValue(inner), disp), disp);
      last = m.index + m[0].length;
      found = true;
    }
    if (!found) return null;
    out += text.slice(last);
    return out;
  }

  // ---------- 数学段切分 ----------
  // 先把 $$...$$（跨行）与单行 $...$ 抽成 math 段，其余为 text 段。
  function splitSegments(md) {
    var segs = [];
    var buf = "";
    var i = 0;
    function flushText() {
      if (buf) { segs.push({ type: "text", value: buf }); buf = ""; }
    }
    while (i < md.length) {
      var ch = md[i];
      if (ch === "\\" && (md[i + 1] === "$")) { buf += "$"; i += 2; continue; }
      if (ch === "$" && md[i + 1] === "$") {
        var close = md.indexOf("$$", i + 2);
        if (close >= 0) {
          flushText();
          segs.push({ type: "math", value: md.slice(i + 2, close), display: true });
          i = close + 2;
          continue;
        }
        buf += "$$"; i += 2; continue;
      }
      if (ch === "$") {
        var lineEnd = md.indexOf("\n", i);
        if (lineEnd < 0) lineEnd = md.length;
        var close2 = md.indexOf("$", i + 1);
        // remark-math/TeX 约定：开 $ 后不能是空格；闭 $ 前不能是空格、后不能紧跟数字（价格保护）
        var ok = close2 >= 0 && close2 < lineEnd;
        if (ok && /\s/.test(md[i + 1] || "")) ok = false;
        if (ok && /\s/.test(md[close2 - 1] || "")) ok = false;
        if (ok && /[0-9]/.test(md[close2 + 1] || "")) ok = false;
        if (ok) {
          flushText();
          segs.push({ type: "math", value: md.slice(i + 1, close2), display: false });
          i = close2 + 1;
          continue;
        }
        buf += "$"; i += 1; continue;
      }
      buf += ch; i += 1;
    }
    flushText();
    return segs;
  }

  // ---------- ≠ 复合结构折叠（Markdown.tsx collapseNeqComposite）----------
  var NEQ_COMPOSITE_RE =
    /<span class="mrel"><span class="mrel"><span class="mord katex-vbox"><span class="katex-thinbox"><span class="rlap">[\s\S]*?<\/span><\/span><\/span><\/span><span class="mspace nobreak"><\/span><span class="mrel">=<\/span><\/span>/g;
  function collapseNeqComposite(html) {
    return html.replace(NEQ_COMPOSITE_RE, '<span class="mrel">≠</span>');
  }

  // ---------- 渲染单条公式（含降级红字）----------
  function renderMathOrRaw(tex, display) {
    var value = mapTexEnvironments(tex);
    if (!display && DISPLAY_ONLY_ENV_RE.test(value)) display = true;
    try {
      var out = katex.renderToString(value, {
        displayMode: display,
        throwOnError: true,
        strict: "ignore",
        macros: MACROS
      });
      return collapseNeqComposite(out);
    } catch (e) {
      // 红字降级（Markdown.tsx 同款：不抛异常，回显源码）
      var cls = display ? "katex-display katex-error" : "katex-error";
      return '<span class="' + cls + '" style="color:#d32f2f">' + escapeHtml(tex) + "</span>";
    }
  }

  // ---------- 图片地址重写 → <scheme>:///（Swift 侧 WKURLSchemeHandler 服务；
  //            scheme 由调用方传入：题目图片 qvimg，待入库图片 qvvinbox 之 qvinbox）
  // 三段式 //' 的原因：自定义 scheme 下 qvimg://dir/x.png 的 dir 会被 URL 解析当 host、
  // path 只剩 /x.png，handler 按 path 取文件必然 404（v0.48.3 修复）。----------
  function rewriteImages(html, imageDir, scheme) {
    var proto = scheme || "qvimg";
    return html.replace(/<img([^>]+?)src="([^"]+)"/g, function (m, pre, src) {
      if (/^(qvimg:|qvinbox:|qvres:|https?:|data:)/i.test(src)) return m;
      var clean = src.split(/[?#]/)[0];
      if (!imageDir) return m;
      return "<img" + pre + 'src="' + proto + ":///" + imageDir + "/" + encodeURI(clean) + '"';
    });
  }

  // ---------- 简易 HTML 清洗（挡 script/iframe/on*）----------
  var BLOCKLIST_RE = /<\/?(script|iframe|object|embed|form|meta|link)[^>]*>/gi;
  function sanitize(html) {
    return html
      .replace(BLOCKLIST_RE, "")
      .replace(/\son\w+="[^"]*"/gi, "")
      .replace(/\son\w+='[^']*'/gi, "")
      .replace(/(href|src)\s*=\s*(["'])\s*javascript:[^"']*\2/gi, "$1=$2#$2");
  }

  // ---------- 入口 ----------
  window.QV = {
    // 渲染题目正文 markdown → HTML。imageDir = 题目目录相对 questions/ 的路径（URL 编码后）。
    renderBody: function (markdown, imageDir, scheme) {
      var md = normalizeTex(markdown || "");
      var segs = splitSegments(md);
      // v0.48.4 占位符方案：整篇只调一次 marked.parse。旧做法是每个 text 段单独
      // marked.parse——每段被包成独立 <p>，行内公式掉在两块 <p> 之间被顶成
      // 独占一行。现在公式渲染成 HTML 先存数组，markdown 里只留纯文本占位符
      // （无任何 markdown 特殊字符，marked 不会改写），解析完再原位换回。
      var maths = [];
      function pushMath(html, display) {
        var tok = "qxvvzzmath" + maths.length + "zzvvxq";
        maths.push(html);
        return display ? "\n\n" + tok + "\n\n" : tok;
      }
      var parts = [];
      for (var i = 0; i < segs.length; i++) {
        var seg = segs[i];
        if (seg.type === "math") {
          parts.push(pushMath(renderMathOrRaw(normalizeMathValue(seg.value), seg.display), seg.display));
        } else {
          // 兜底抢救出的 $...$ 同样走占位符，保持行内位置
          var rescued = rescueDollarToTokens(seg.value, pushMath);
          parts.push(rescued !== null ? rescued : seg.value);
        }
      }
      var html = marked.parse(parts.join(""));
      for (var j = 0; j < maths.length; j++) {
        html = html.split("qxvvzzmath" + j + "zzvvxq").join(maths[j]);
      }
      html = rewriteImages(html, imageDir || "", scheme);
      return sanitize(html);
    }
  };
})();
