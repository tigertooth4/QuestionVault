---
id: 018f0003cccc0003
type: 计算题
source: 示例题库
chapter: 积分
knowledge: [定积分, 换元法]
difficulty: 3
score: 10
keywords: [定积分, 换元]
has_tikz: true
answer_ai_generated: false
created: 2026-10-15
updated: 2026-10-15
---

求由曲线 $y=\sqrt{x}$ 与 $y=x^2$ 所围图形的面积。

```tikz
\begin{tikzpicture}[scale=3]
  \draw[->] (-0.1,0) -- (1.2,0) node[right] {$x$};
  \draw[->] (0,-0.1) -- (0,1.2) node[above] {$y$};
  \draw[blue,thick,domain=0:1,samples=50] plot (\x,{sqrt(\x)});
  \draw[red,thick,domain=0:1,samples=50] plot (\x,{\x*\x});
  \fill[blue!20,opacity=0.5] (0,0) plot[domain=0:1,samples=50] (\x,{sqrt(\x)}) -- plot[domain=1:0,samples=50] (\x,{\x*\x}) -- cycle;
  \node at (0.55,0.45) {$S$};
\end{tikzpicture}
```

## 答案

交点 $(0,0)$ 与 $(1,1)$，
$$S=\int_0^1\left(\sqrt{x}-x^2\right)\,dx=\left[\frac23x^{3/2}-\frac13x^3\right]_0^1=\frac13.$$
