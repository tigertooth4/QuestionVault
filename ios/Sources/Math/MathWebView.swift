import SwiftUI
import WebKit
import Combine

/// qvres:/// = 应用包内资源（katex/marked/qv-renderer，folder reference 保持目录结构）
/// qvimg:/// = 题库题目图片（根 = <题库>/questions/，Swift 侧按 relpath 注入目录）
final class QvSchemeHandler: NSObject, WKURLSchemeHandler {

    static let shared = QvSchemeHandler()

    /// 打开的题库根目录（打开题库后由 VaultStore 设置）
    var vaultRootURL: URL?

    func webView(_ webView: WKWebView, start urlSchemeTask: WKURLSchemeTask) {
        guard let url = urlSchemeTask.request.url else {
            urlSchemeTask.didFailWithError(NSError(domain: "QvScheme", code: -1))
            return
        }
        // 关键：自定义 scheme 的 URL 里首段会被解析成 host——
        // qvres://math/marked.min.js 的 url.path 只剩 "/marked.min.js"（"math" 是 host），
        // 只按 path 取文件会 404、脚本空载、QV 未定义、整页白屏（v0.48.3 修复）。
        // 统一兼容两种写法：host 非空时拼回首段；模板与 JS 统一改写成 qvres:/// 三段式。
        let host = url.host ?? ""
        var rel = url.path
        if !host.isEmpty {
            rel = "/" + host + rel
        }
        rel = rel.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard !rel.isEmpty, !rel.split(separator: "/").contains("..") else {
            respond(urlSchemeTask, data: Data(), mime: "text/plain")
            return
        }
        if url.scheme == "qvres" {
            let file = Bundle.main.bundleURL.appendingPathComponent(rel)
            serve(file: file, task: urlSchemeTask)
        } else if url.scheme == "qvimg" {
            guard let root = vaultRootURL else {
                respond(urlSchemeTask, data: Data(), mime: "application/octet-stream")
                return
            }
            let file = root.appendingPathComponent("questions").appendingPathComponent(rel)
            serve(file: file, task: urlSchemeTask)
        } else if url.scheme == "qvinbox" {
            // 待入库题目图片：<题库>/inbox/<批次>/q_<id>/<文件名>
            guard let root = vaultRootURL else {
                respond(urlSchemeTask, data: Data(), mime: "application/octet-stream")
                return
            }
            let file = root.appendingPathComponent("inbox").appendingPathComponent(rel)
            serve(file: file, task: urlSchemeTask)
        } else {
            urlSchemeTask.didFailWithError(NSError(domain: "QvScheme", code: -2))
        }
    }

    /// WKURLSchemeHandler 要求同时实现 stop：我们的任务是同步完成的，无需取消逻辑
    func webView(_ webView: WKWebView, stop urlSchemeTask: WKURLSchemeTask) {
    }

    private func serve(file: URL, task urlSchemeTask: WKURLSchemeTask) {
        guard let data = try? Data(contentsOf: file) else {
            respond(urlSchemeTask, data: Data(), mime: "application/octet-stream")
            return
        }
        respond(urlSchemeTask, data: data, mime: Self.mime(of: file))
    }

    private func respond(_ urlSchemeTask: WKURLSchemeTask, data: Data, mime: String) {
        let resp = URLResponse(
            url: urlSchemeTask.request.url!,
            mimeType: mime,
            expectedContentLength: data.count,
            textEncodingName: nil
        )
        urlSchemeTask.didReceive(resp)
        if !data.isEmpty { urlSchemeTask.didReceive(data) }
        urlSchemeTask.didFinish()
    }

    private static func mime(of url: URL) -> String {
        switch url.pathExtension.lowercased() {
        case "css": return "text/css"
        case "js": return "application/javascript"
        case "woff2": return "font/woff2"
        case "woff": return "font/woff"
        case "ttf": return "font/ttf"
        case "png": return "image/png"
        case "jpg", "jpeg": return "image/jpeg"
        case "gif": return "image/gif"
        case "webp": return "image/webp"
        case "svg": return "image/svg+xml"
        case "html": return "text/html"
        default: return "application/octet-stream"
        }
    }
}

/// 题目正文渲染视图：内嵌 WKWebView 跑 qv-renderer.js 管线
/// （KaTeX + marked + 桌面端全部数学修复）。
/// 默认高度自适应内容（详情页）；scrollEnabled=true 时自带滚动、撑满父视图（列表页）。
struct MathWebView: UIViewRepresentable {

    let html: String
    @Binding var height: CGFloat
    /// 列表模式：webview 自己滚动，不做高度自适应。
    var scrollEnabled = false
    /// 题目列表页：接收 JS 侧 qvnav 消息（点击行 → 题目 id）。
    var onNavigate: ((String) -> Void)? = nil
    /// 卡片行内动作按钮（如组卷「换一题」）：接收 qvact 消息（题目 id）。
    var onAction: ((String) -> Void)? = nil

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.setURLSchemeHandler(QvSchemeHandler.shared, forURLScheme: "qvres")
        config.setURLSchemeHandler(QvSchemeHandler.shared, forURLScheme: "qvimg")
        config.setURLSchemeHandler(QvSchemeHandler.shared, forURLScheme: "qvinbox")
        config.userContentController.add(context.coordinator, name: "qvnav")
        config.userContentController.add(context.coordinator, name: "qvact")
        let wv = WKWebView(frame: .zero, configuration: config)
        wv.isOpaque = false
        wv.backgroundColor = .clear
        wv.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        wv.scrollView.isScrollEnabled = scrollEnabled
        wv.scrollView.backgroundColor = .clear
        wv.navigationDelegate = context.coordinator
        if !scrollEnabled {
            wv.scrollView.addObserver(
                context.coordinator,
                forKeyPath: #keyPath(UIScrollView.contentSize),
                options: [.new],
                context: nil
            )
        }
        return wv
    }

    func updateUIView(_ wv: WKWebView, context: Context) {
        if wv.accessibilityIdentifier != html.hashValue.description {
            wv.accessibilityIdentifier = html.hashValue.description
            wv.loadHTMLString(html, baseURL: nil)
        }
    }

    static func dismantleUIView(_ wv: WKWebView, coordinator: Coordinator) {
        if !wv.scrollView.isScrollEnabled {
            wv.scrollView.removeObserver(coordinator, forKeyPath: #keyPath(UIScrollView.contentSize))
        }
    }

    final class Coordinator: NSObject, WKNavigationDelegate, WKScriptMessageHandler {
        var parent: MathWebView
        init(_ parent: MathWebView) { self.parent = parent }

        /// 题目列表页：点击行时 JS postMessage 题目 id。
        func userContentController(
            _ userContentController: WKUserContentController,
            didReceive message: WKScriptMessage
        ) {
            guard let qid = message.body as? String else { return }
            if message.name == "qvact" {
                DispatchQueue.main.async { self.parent.onAction?(qid) }
            } else if message.name == "qvnav" {
                DispatchQueue.main.async { self.parent.onNavigate?(qid) }
            }
        }

        override func observeValue(
            forKeyPath keyPath: String?,
            of object: Any?,
            change: [NSKeyValueChangeKey: Any]?,
            context: UnsafeMutableRawPointer?
        ) {
            guard keyPath == #keyPath(UIScrollView.contentSize),
                  let size = change?[.newKey] as? CGSize
            else { return }
            DispatchQueue.main.async {
                if size.height > 0 && abs(self.parent.height - size.height) > 1 {
                    self.parent.height = size.height
                }
            }
        }

        /// 只允许 qvres/qvimg/qvinbox/about；http(s) 外链交给系统浏览器，其余拦截。
        func webView(
            _ webView: WKWebView,
            decidePolicyFor navigationAction: WKNavigationAction,
            decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
        ) {
            guard let url = navigationAction.request.url else {
                decisionHandler(.cancel)
                return
            }
            let s = url.scheme ?? ""
            if s == "qvres" || s == "qvimg" || s == "qvinbox" || s == "about" {
                decisionHandler(.allow)
            } else if s == "http" || s == "https" {
                UIApplication.shared.open(url)
                decisionHandler(.cancel)
            } else {
                decisionHandler(.cancel)
            }
        }
    }
}

enum QvHTML {

    /// 组装题目正文 HTML（注入 JSON 转义后的正文与图片目录）。
    /// scheme 默认 qvimg（题库题目图片）；待入库图片传 qvinbox。
    /// hideImages：列表页行内不显示图片（避免一次性加载成百上千张图）。
    static func questionHTML(body: String, imageDir: String, scheme: String = "qvimg", hideImages: Bool = false) -> String {
        let bodyJson = json(body)
        let dirJson = json(imageDir)
        let schemeJson = json(scheme)
        let extra = hideImages ? "\n.qv-md img { display: none !important; }" : ""
        return """
        <!DOCTYPE html>
        <html>
        <head>
        <meta name="viewport" content="width=device-width, initial-scale=1">
        <link rel="stylesheet" href="qvres:///katex/katex.min.css">
        <style>\(css)\(extra)</style>
        <script src="qvres:///math/marked.min.js"></script>
        <script src="qvres:///katex/katex.min.js"></script>
        <script src="qvres:///math/qv-renderer.js"></script>
        </head>
        <body>
        <div class="qv-md" id="c"></div>
        <script>
          document.getElementById('c').innerHTML = QV.renderBody(\(bodyJson), \(dirJson), \(schemeJson));
        </script>
        </body>
        </html>
        """
    }

    /// 题目列表页 HTML：整页一个 webview，每行渲染数学（与桌面端列表一致）。
    /// 行内图片直接移除（几百行不加载图）；点击行 postMessage 题目 id 给 Swift。
    static func questionListHTML(_ questions: [QuestionSummary], rowAction: String? = nil) -> String {
        struct Row: Encodable {
            let num: Int      // 列表序号（编号泡泡）
            let id: String
            let code: String  // 试题唯一代码（右下角浅色泡泡）
            let body: String
            let qtype: String?
            let stars: Int?   // 难度 1...5（null = 未评）
            let book: String? // 来源：大类 + 细分（如 「习题集：数学分析习题集」）
            let action: String? // 行内动作按钮文案（组卷「换一题」；nil = 无）
        }
        let rows: [Row] = questions.enumerated().map { idx, q in
            let book: String? = {
                guard let s = q.source, !s.isEmpty else { return nil }
                guard let d = q.sourceDetail, !d.isEmpty else { return s }
                return "\(s)：\(d)"
            }()
            return Row(
                num: idx + 1,
                id: q.id,
                code: q.id,
                // body 已含公式（core 截 2000 字符）；行内再截 1000 字符，Character 级截断不断 UTF-8
                body: String(q.body.prefix(1000)),
                qtype: (q.qtype?.isEmpty == false) ? q.qtype : nil,
                stars: q.difficulty,
                book: book,
                action: rowAction
            )
        }
        let rowsJson = (try? JSONEncoder().encode(rows))
            .map { String(decoding: $0, as: UTF8.self) }?
            .replacingOccurrences(of: "<", with: "\\u003c") ?? "[]"
        return """
        <!DOCTYPE html>
        <html>
        <head>
        <meta name="viewport" content="width=device-width, initial-scale=1">
        <link rel="stylesheet" href="qvres:///katex/katex.min.css">
        <style>\(css)
        /* v0.48.4 卡片式题目列表：整页留白 + 卡片底/圆角/阴影，深色自动切换 */
        #list { padding: 12px 12px 24px; }
        #list .q-row {
          background: #ffffff;
          border: 1px solid rgba(60,60,67,.08);
          border-radius: 14px;
          padding: 12px 14px 12px;
          margin: 0 0 12px;
          box-shadow: 0 1px 4px rgba(0,0,0,.06);
          -webkit-tap-highlight-color: rgba(120,113,108,.15);
        }
        #list .q-row:active { background: rgba(120,113,108,.08); }
        @media (prefers-color-scheme: dark) {
          #list .q-row { background: #1c1c1e; border-color: rgba(255,255,255,.09); box-shadow: none; }
          #list .q-row:active { background: #2c2c2e; }
        }
        #list .q-top { display: flex; align-items: center; gap: 8px; margin-bottom: 6px; }
        #list .q-num {
          min-width: 22px; height: 22px; padding: 0 6px; box-sizing: border-box;
          display: inline-flex; align-items: center; justify-content: center;
          background: #0a84fe; color: #fff; border-radius: 999px;
          font-size: 12px; font-weight: 600; font-style: normal;
        }
        #list .q-type {
          font-size: 12px; color: #0a84fe; background: rgba(10,132,254,.12);
          padding: 2px 8px; border-radius: 999px;
        }
        #list .q-stars { margin-left: auto; color: #ff9500; font-size: 13px; letter-spacing: 1px; }
        /* 行内动作按钮（组卷「换一题」）：顶行最右，胶囊样式与题型标签同族 */
        #list .q-act {
          margin-left: 8px; border: none; cursor: pointer;
          font-size: 12px; color: #0a84fe; background: rgba(10,132,254,.12);
          padding: 3px 10px; border-radius: 999px;
        }
        #list .q-act:active { background: rgba(10,132,254,.25); }
        /* 底部行：来源居左，试题代码泡泡居右（浅色，v0.48.5） */
        #list .q-bot { display: flex; align-items: center; gap: 8px; margin-top: 8px; }
        #list .q-book { flex: 1; min-width: 0; font-size: 12px; color: #8a8a8e; }
        #list .q-code {
          font-size: 11px; color: #98989d; background: rgba(120,113,108,.13);
          padding: 2px 8px; border-radius: 999px;
          font-family: ui-monospace, "SF Mono", Menlo, monospace;
          max-width: 45%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
          margin-left: auto;
        }
        #list .qv-md p:first-child { margin-top: 0; }
        #list .qv-md p:last-child { margin-bottom: 0; }
        #list .q-foot { padding: 14px 2px; font-size: 12px; color: #8a8a8e; text-align: center; }
        </style>
        <script src="qvres:///math/marked.min.js"></script>
        <script src="qvres:///katex/katex.min.js"></script>
        <script src="qvres:///math/qv-renderer.js"></script>
        <script>
          // 全局错误浮层：任何 JS 异常直接画在页面上，真机截图即可诊断（v0.48.2）。
          window.onerror = function (msg, src, line) {
            var d = document.createElement('div');
            d.style.cssText = 'background:#c0392b;color:#fff;padding:8px 10px;font-size:12px;position:sticky;top:0;z-index:9;';
            d.textContent = 'JS错误: ' + msg + ' @' + line;
            document.body.insertBefore(d, document.body.firstChild);
            return false;
          };
        </script>
        </head>
        <body>
        <div id="list"></div>
        <script>
          var rows = \(rowsJson);
          var list = document.getElementById('list');
          var failed = 0;
          function stars(n) {
            n = Math.max(0, Math.min(5, n || 0));
            return '★★★★★'.slice(0, n) + '☆☆☆☆☆'.slice(0, 5 - n);
          }
          function renderRow(r) {
            var div = document.createElement('div');
            div.className = 'q-row';
            div.dataset.qid = r.id;
            // 顶行：编号泡泡 + 题型 + 难度星级
            var top = document.createElement('div');
            top.className = 'q-top';
            var num = document.createElement('span');
            num.className = 'q-num';
            num.textContent = r.num;
            top.appendChild(num);
            if (r.qtype) {
              var t = document.createElement('span');
              t.className = 'q-type';
              t.textContent = r.qtype;
              top.appendChild(t);
            }
            if (r.stars) {
              var st = document.createElement('span');
              st.className = 'q-stars';
              st.textContent = stars(r.stars);
              top.appendChild(st);
            }
            if (r.action) {
              var act = document.createElement('button');
              act.className = 'q-act';
              act.type = 'button';
              act.textContent = r.action;
              top.appendChild(act);
            }
            div.appendChild(top);
            // 正文（行内公式保持在段落内）
            var md = document.createElement('div');
            md.className = 'qv-md';
            try {
              md.innerHTML = QV.renderBody(r.body, '', 'qvimg');
            } catch (e) {
              // 单行渲染异常不得拖垮整页：降级为原始文本（v0.48.2）
              failed++;
              md.textContent = r.body;
            }
            var imgs = md.querySelectorAll('img');
            for (var j = 0; j < imgs.length; j++) imgs[j].remove();
            div.appendChild(md);
            // 底部行：来源居左 + 试题代码泡泡居右（无来源时代码仍靠右）
            var bot = document.createElement('div');
            bot.className = 'q-bot';
            if (r.book) {
              var b = document.createElement('div');
              b.className = 'q-book';
              b.textContent = r.book;
              bot.appendChild(b);
            }
            var code = document.createElement('span');
            code.className = 'q-code';
            code.textContent = r.code;
            bot.appendChild(code);
            div.appendChild(bot);
            list.appendChild(div);
          }
          // 分批渲染：每批让出一次主线程，1000+ 行首屏秒出、可滚动（v0.48.2）
          var BATCH = 50, i = 0;
          function pump() {
            var end = Math.min(i + BATCH, rows.length);
            for (; i < end; i++) renderRow(rows[i]);
            if (i < rows.length) {
              setTimeout(pump, 0);
            } else {
              var foot = document.createElement('div');
              foot.className = 'q-foot';
              foot.textContent = '共 ' + rows.length + ' 题' + (failed ? '，' + failed + ' 题渲染降级' : '');
              list.appendChild(foot);
            }
          }
          pump();
          document.addEventListener('click', function (e) {
            var act = e.target && e.target.closest ? e.target.closest('.q-act') : null;
            if (act) {
              e.preventDefault();
              e.stopPropagation();
              var ar = act.closest('.q-row');
              if (ar) window.webkit.messageHandlers.qvact.postMessage(ar.dataset.qid);
              return;
            }
            var row = e.target && e.target.closest ? e.target.closest('.q-row') : null;
            if (row) {
              e.preventDefault();
              window.webkit.messageHandlers.qvnav.postMessage(row.dataset.qid);
            }
          }, true);
        </script>
        </body>
        </html>
        """
    }


    /// 用 JSONEncoder 而非 JSONSerialization：后者写顶层 String 片段会直接
    /// raise NSInvalidArgumentException（ObjC 异常，Swift 的 try? 接不住→闪退，v0.48.1 修复）。
    /// 再把 < 转成 \u003c 形式：正文若含 "</script>" 会提前终止内联 <script> 块（JSON 语义不变）。
    private static func json(_ s: String) -> String {
        guard let data = try? JSONEncoder().encode(s) else { return "\"\"" }
        return String(decoding: data, as: UTF8.self).replacingOccurrences(of: "<", with: "\\u003c")
    }

    /// 正文样式（index.css 的 .qv-md 精华 + 分数线 transform 修复平移；深浅色随系统）。
    private static let css = """
    * { -webkit-text-size-adjust: none; }
    html { background: transparent; }
    body { margin: 4px 2px; font-size: 16px; line-height: 1.6; color: #1a1a1a; word-break: break-word; }
    @media (prefers-color-scheme: dark) { body { color: #e9e9eb; } a { color: #0a84fe; } }
    .qv-md p { margin: 6px 0; }
    .qv-md img { max-width: 100%; height: auto; border-radius: 6px; }
    .qv-md pre { background: rgba(120,113,108,.14); border-radius: 8px; padding: 8px 10px; overflow-x: auto; font-size: 13px; margin: 8px 0; }
    .qv-md code { background: rgba(120,113,108,.14); border-radius: 4px; padding: 1px 4px; font-size: 13px; }
    .qv-md pre code { background: none; padding: 0; }
    .qv-md table { border-collapse: collapse; margin: 8px 0; font-size: 14px; display: block; overflow-x: auto; }
    .qv-md th, .qv-md td { border: 1px solid rgba(120,113,108,.35); padding: 4px 8px; }
    .qv-md blockquote { margin: 8px 0; padding: 2px 10px; border-left: 3px solid rgba(120,113,108,.4); color: inherit; opacity: .85; }
    .qv-md h1, .qv-md h2, .qv-md h3, .qv-md h4 { margin: 14px 0 6px; font-weight: 600; }
    .qv-md h2 { font-size: 17px; } .qv-md h3 { font-size: 16px; } .qv-md h4 { font-size: 15px; }
    .qv-md ul, .qv-md ol { margin: 6px 0; padding-left: 22px; }
    .qv-md .katex { font-size: 1.05em; }
    .qv-md .katex-display { margin: 10px 0; overflow-x: auto; overflow-y: hidden; padding: 2px 0; }
    /* 分数线 transform 修复（index.css 平移，与 qv-renderer.js 的行距注入配套） */
    .qv-md .katex .mfrac .frac-line { transform: translateY(1.5px); }
    .qv-md .katex .mfrac > .vlist-t > .vlist-r > .vlist > span:nth-child(1) { transform: translateY(3px); }
    .qv-md .katex .sizing.size3.mtight { font-size: 0.62em; }
    .qv-md .katex-error { color: #d32f2f; font-size: 13px; }
    """
}
