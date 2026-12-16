// qv-renderer.js 管线沙盒验证（node）
const fs = require("fs");
const vm = require("vm");

const ctx = { window: {}, console };
vm.createContext(ctx);
vm.runInContext(fs.readFileSync("./marked.min.js", "utf8"), ctx);
vm.runInContext(fs.readFileSync("../katex/katex.min.js", "utf8"), ctx);
vm.runInContext(fs.readFileSync("./qv-renderer.js", "utf8"), ctx);

const QV = ctx.window.QV;
const katex = ctx.katex || ctx.window.katex;

let pass = 0, fail = 0;
function check(name, cond, extra) {
  if (cond) { pass++; console.log("PASS  " + name); }
  else { fail++; console.log("FAIL  " + name + (extra ? "\n      " + extra : "")); }
}

// 1. 普通行内公式
let h = QV.renderBody("求 $\\lim_{x \\to 0} \\frac{\\sin x}{x}$。", "");
check("inline math renders", h.includes("katex") && !h.includes("katex-error"), h.slice(0, 200));

// 2. \(...\) 定界符
h = QV.renderBody("设 \\( \\frac{a}{b} \\) 成立", "");
check("paren delimiters", h.includes("katex") && !h.includes("katex-error"));

// 3. 同行 $$...$$ + \neq 折叠
h = QV.renderBody("$$x^2 \\neq y^2$$", "");
check("same-line display $$", h.includes("katex-display"));
check("neq composite folded", !h.includes("rlap"), h.match(/rlap[^>]*>/g)?.slice(0, 3).join(" | "));
check("neq literal glyph", h.includes("≠"));

// 4. 行内 aligned 渲染（aligned 属行内合法环境，与桌面端一致不强转 display）
h = QV.renderBody("$\\begin{aligned} a&=b \\\\ c&=d \\end{aligned}$", "");
check("inline aligned renders", h.includes("katex") && !h.includes("katex-error"));

// 4b. 行内 align*（display-only）强制行间
h = QV.renderBody("$\\begin{align*} a&=b \\end{align*}$", "");
check("inline align* forced display", h.includes("katex-display") && !h.includes("katex-error"));

// 5. 宏表 \\diver
h = QV.renderBody("$\\diver \\bm{F} = 0$", "");
check("macro \\diver \\bm", h.includes("katex") && !h.includes("katex-error"));

// 6. OCR 符号 <= /=（独立上下文）
h = QV.renderBody("$a <= b$、$/= c$", "");
check("ocr ops fixed", !h.includes("katex-error"), h.match(/katex-error[^<]*</g)?.join(""));

// 7. 价格类 $5到$10 不当公式
h = QV.renderBody("价格 $5到$10 元", "");
check("price untouched", h.includes("$5到$10") && !h.includes("katex"));

// 8. 图片重写
h = QV.renderBody("![图](img1.png)\n\n文字", "%E7%AC%AC%E4%B8%80%E7%AB%A0/q_1");
check("image rewrite", h.includes('src="qvimg:///%E7%AC%AC%E4%B8%80%E7%AB%A0/q_1/img1.png"'), h.match(/<img[^>]*>/)?.[0]);

// 9. GFM 表格
h = QV.renderBody("| a | b |\n|---|---|\n| 1 | 2 |", "");
check("table renders", h.includes("<table") || h.includes("<thead"));

// 10. 答案小节标题
h = QV.renderBody("## 答案\n\n1。", "");
check("heading renders", h.includes("答案") && /<\s*h2/.test(h));

// 11. 跨行 rescue：落单 $ 行拼回
h = QV.renderBody("已知 $a+b\n=c$ 成立", "");
check("split-line rescue", h.includes("katex") && !h.includes("katex-error"));

// 12. 多行 align 块（$$ 跨行）
h = QV.renderBody("$$\n\\begin{aligned} x&=1 \\\\ y&=2 \\end{aligned}\n$$", "");
check("multiline align", h.includes("katex-display") && !h.includes("katex-error"));

// 13. eqnarray 环境映射（不支持→aligned）
h = QV.renderBody("$$\\begin{eqnarray} a&=&b \\end{eqnarray}$$", "");
check("eqnarray aliased", !h.includes("katex-error"));

// 14. 转义 \$ 不当定界符
h = QV.renderBody("价格 \\$100", "");
check("escaped dollar literal", !h.includes("katex-error") && h.includes("$100"), h.slice(0, 120));

// 15. sanitize：script 被剥
h = QV.renderBody('<script>alert(1)</script>\n\n$a$', "");
check("script stripped", !h.toLowerCase().includes("<script"), h.slice(0, 120));

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
