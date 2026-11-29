---
id: 018f0002bbbb0002
type: 证明题
source: 示例题库
chapter: 微分中值定理
knowledge: [罗尔定理, 闭区间连续]
difficulty: 4
score: 12
keywords: [中值定理, 证明]
has_tikz: false
answer_ai_generated: true
created: 2026-10-15
updated: 2026-10-15
---

设 $f$ 在 $[a,b]$ 上连续，在 $(a,b)$ 内可导，且 $f(a)=f(b)=0$。
证明：存在 $\xi\in(a,b)$，使 $f'(\xi)=f(\xi)$。

## 答案

构造辅助函数 $F(x)=e^{-x}f(x)$，则 $F(a)=F(b)=0$，
由罗尔定理存在 $\xi\in(a,b)$ 使 $F'(\xi)=e^{-\xi}(f'(\xi)-f(\xi))=0$，
即 $f'(\xi)=f(\xi)$。
