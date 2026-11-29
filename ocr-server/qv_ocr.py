#!/usr/bin/env python3
"""QuestionVault OCR sidecar server.

加载一次 PaddleOCR 流水线，通过本地 HTTP 为 Rust 端提供逐页转写：
    GET  /health          -> {"ok": true, "ready": true, "pipeline": "..."}
    POST /ocr             -> {"markdown": "...", "has_figure": bool}
         body: {"image": "<base64>", "pipeline": "PP-StructureV3" | "PaddleOCR-VL"}

设计要点：
- 纯标准库 HTTP，除 paddle 外零额外依赖；
- PP-StructureV3 输出含公式的 Markdown，图片位置替换为 [FIGURE] 占位（便于
  下游 LLM 判断 has_figure，并由 Rust 端把原页图片附到题目文件夹）；
- 模型文件首次运行自动下载到 ~/.paddlex，之后离线可用。
"""

import argparse
import base64
import json
import re
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

PIPELINE = None          # PaddleOCR 实例
PIPELINE_NAME = ""       # 实际加载的流水线名
LOAD_ERROR = None


def load_pipeline(name: str) -> None:
    global PIPELINE, PIPELINE_NAME, LOAD_ERROR
    try:
        from paddleocr import PaddleOCR
        common = dict(
            use_doc_orientation_classify=False,
            use_doc_unwarping=False,
            use_textline_orientation=False,
        )
        if name in ("PP-StructureV3", "PP-StructureV2"):
            # 版面分析 + 文本 + 公式(PP-FormulaNet) + 表格 → Markdown
            PIPELINE = PaddleOCR(pipeline=name, **common)
        elif name == "PaddleOCR-VL":
            # 多模态大模型，转写质量更高、模型更大（~2GB+）
            try:
                PIPELINE = PaddleOCR(pipeline="PaddleOCR-VL", **common)
            except TypeError:
                # 旧版 paddleocr 参数名不同，退回 VL 专属接口
                from paddleocr import PaddleOCRVL
                PIPELINE = PaddleOCRVL()
        else:
            # 纯文本 OCR（无公式/版面，最快、最轻）
            PIPELINE = PaddleOCR(**common)
        PIPELINE_NAME = name
    except Exception as e:  # noqa: BLE001 - 启动期错误透传给 /health
        LOAD_ERROR = f"{type(e).__name__}: {e}"


IMG_LINK_RE = re.compile(r"!\[[^\]]*\]\([^)]*\)")


def postprocess(markdown: str) -> tuple[str, bool]:
    """图片链接 → [FIGURE] 占位；返回 (正文, 是否含图)。"""
    has_figure = bool(IMG_LINK_RE.search(markdown)) or "[FIGURE]" in markdown
    markdown = IMG_LINK_RE.sub("[FIGURE]", markdown)
    return markdown.strip(), has_figure


def run_ocr(image_b64: str) -> dict:
    if PIPELINE is None:
        return {"error": LOAD_ERROR or "pipeline not loaded"}
    raw = base64.b64decode(image_b64)
    with tempfile.NamedTemporaryFile(suffix=".png", delete=False) as f:
        f.write(raw)
        tmp = Path(f.name)
    try:
        results = PIPELINE.predict(str(tmp))
        md_parts: list[str] = []
        for res in results:
            text = extract_markdown(res)
            if text:
                md_parts.append(text)
        markdown, has_figure = postprocess("\n\n".join(md_parts))
        return {"markdown": markdown, "has_figure": has_figure}
    finally:
        tmp.unlink(missing_ok=True)


def extract_markdown(res) -> str:
    """从 PP-StructureV3 / PP-OCR / VL 的结果对象中尽量取出 Markdown。"""
    try:
        data = res.json if hasattr(res, "json") else res
        if isinstance(data, dict):
            md = data.get("markdown")
            if isinstance(md, str):
                return md
            if isinstance(md, dict):
                for key in ("markdown_texts", "text"):
                    if key in md:
                        return str(md[key])
            for key in ("rec_texts", "text"):
                if key in data:
                    val = data[key]
                    return "\n".join(val) if isinstance(val, list) else str(val)
    except Exception:  # noqa: BLE001
        pass
    return str(res)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):  # 静音访问日志
        pass

    def _reply(self, code: int, obj: dict):
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path.startswith("/health"):
            self._reply(200, {
                "ok": True,
                "ready": PIPELINE is not None,
                "pipeline": PIPELINE_NAME,
                "error": LOAD_ERROR,
            })
        else:
            self._reply(404, {"error": "not found"})

    def do_POST(self):
        if not self.path.startswith("/ocr"):
            self._reply(404, {"error": "not found"})
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
            req = json.loads(self.rfile.read(length))
            out = run_ocr(req["image"])
            self._reply(200 if "error" not in out else 500, out)
        except Exception as e:  # noqa: BLE001
            self._reply(500, {"error": f"{type(e).__name__}: {e}"})


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=0, help="监听端口（0=自动分配，打印到 stdout）")
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--pipeline", default="PP-StructureV3",
                    choices=["PP-StructureV3", "PaddleOCR-VL", "PP-OCRv5"])
    args = ap.parse_args()

    print(f"[qv-ocr] loading {args.pipeline} ...", flush=True)
    load_pipeline(args.pipeline)
    if PIPELINE is None:
        print(f"[qv-ocr] LOAD FAILED: {LOAD_ERROR}", flush=True)
        # 仍启动服务：/health 会报告失败原因，便于 Rust 端拿到具体错误
    else:
        print(f"[qv-ocr] {args.pipeline} ready", flush=True)

    server = ThreadingHTTPServer((args.host, args.port), Handler)
    port = server.server_address[1]
    print(f"[qv-ocr] listening http://{args.host}:{port}", flush=True)

    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
