import SwiftUI
import WebKit
import Combine

/// qvres://  = 应用包内资源（katex/marked/qv-renderer，folder reference 保持目录结构）
/// qvimg://  = 题库题目图片（根 = <题库>/questions/，Swift 侧按 relpath 注入目录）
final class QvSchemeHandler: NSObject, WKURLSchemeHandler {

    static let shared = QvSchemeHandler()

    /// 打开的题库根目录（打开题库后由 VaultStore 设置）
    var vaultRootURL: URL?

    func webView(_ webView: WKWebView, start urlSchemeTask: WKURLSchemeTask) {
        guard let url = urlSchemeTask.request.url else {
            urlSchemeTask.didFailWithError(NSError(domain: "QvScheme", code: -1))
            return
        }
        let rel = url.path.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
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
/// （KaTeX + marked + 桌面端全部数学修复），高度自适应内容。
struct MathWebView: UIViewRepresentable {

    let html: String
    @Binding var height: CGFloat

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.setURLSchemeHandler(QvSchemeHandler.shared, forURLScheme: "qvres")
        config.setURLSchemeHandler(QvSchemeHandler.shared, forURLScheme: "qvimg")
        config.setURLSchemeHandler(QvSchemeHandler.shared, forURLScheme: "qvinbox")
        let wv = WKWebView(frame: .zero, configuration: config)
        wv.isOpaque = false
        wv.backgroundColor = .clear
        wv.scrollView.isScrollEnabled = false
        wv.scrollView.backgroundColor = .clear
        wv.navigationDelegate = context.coordinator
        wv.scrollView.addObserver(
            context.coordinator,
            forKeyPath: #keyPath(UIScrollView.contentSize),
            options: [.new],
            context: nil
        )
        return wv
    }

    func updateUIView(_ wv: WKWebView, context: Context) {
        if wv.accessibilityIdentifier != html.hashValue.description {
            wv.accessibilityIdentifier = html.hashValue.description
            wv.loadHTMLString(html, baseURL: nil)
        }
    }

    static func dismantleUIView(_ wv: WKWebView, coordinator: Coordinator) {
        wv.scrollView.removeObserver(coordinator, forKeyPath: #keyPath(UIScrollView.contentSize))
    }

    final class Coordinator: NSObject, WKNavigationDelegate {
        var parent: MathWebView
        init(_ parent: MathWebView) { self.parent = parent }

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
    static func questionHTML(body: String, imageDir: String, scheme: String = "qvimg") -> String {
        let bodyJson = json(body)
        let dirJson = json(imageDir)
        let schemeJson = json(scheme)
        return """
        <!DOCTYPE html>
        <html>
        <head>
        <meta name="viewport" content="width=device-width, initial-scale=1">
        <link rel="stylesheet" href="qvres://katex/katex.min.css">
        <style>\(css)</style>
        <script src="qvres://math/marked.min.js"></script>
        <script src="qvres://katex/katex.min.js"></script>
        <script src="qvres://math/qv-renderer.js"></script>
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

    /// 字符串 → JS 字面量（JSON 转义即可）。
    private static func json(_ s: String) -> String {
        guard let data = try? JSONSerialization.data(withJSONObject: s) else { return "\"\"" }
        return String(decoding: data, as: UTF8.self)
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
