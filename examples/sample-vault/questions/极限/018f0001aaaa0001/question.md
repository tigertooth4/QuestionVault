---
id: 018f0001aaaa0001
type: 计算题
source: 示例题库
chapter: 极限
knowledge: [数列极限, 夹逼定理]
difficulty: 2
score: 8
keywords: [极限, 数列]
has_tikz: false
answer_ai_generated: false
created: 2026-10-15
updated: 2026-10-15
---

求极限
$$\lim_{n\to\infty}\left(\frac{1}{n^2+1}+\frac{2}{n^2+2}+\cdots+\frac{n}{n^2+n}\right).$$

## 答案

由夹逼定理，
$$\frac{1+2+\cdots+n}{n^2+n}\le S_n\le\frac{1+2+\cdots+n}{n^2+1},$$
两端极限均为 $\frac12$，故原式 $=\frac12$。
