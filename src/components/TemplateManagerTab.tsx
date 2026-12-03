import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, onTemplateReady, type TemplateInfo } from "../lib/api";

/**
 * v0.30.4 「设置 → 模版」标签页：LaTeX 导出模版的上传 / 样张状态 / 删除。
 * 从试卷管理页迁来（原「模版管理」展开区），与设置面板的其它配置并列成标签页。
 * 上传后后台编译样张 PDF。
 * v0.37.0 每套模版在 vault 里单独一个文件夹（templates/<名>/：main.tex + 附属
 * .cls/.sty/.bst + sample.pdf + preview.png），本页为卡片网格：截图在上、名称在下。
 * v0.37.1 按用户要求只展示模版名称（样张截图 + 名称），不再显示通配符体检徽章。
 */
export default function TemplateManagerTab() {
  const [templates, setTemplates] = useState<TemplateInfo[]>([]);
  /** v0.31.2 每个模版的样张首页缩略图（data URL，按模版名缓存） */
  const [previews, setPreviews] = useState<Record<string, string>>({});
  const [tip, setTip] = useState<string | null>(null);
  /** 失败样张的完整编译日志；成功或开始新编译时清除。 */
  const [logPath, setLogPath] = useState<string | null>(null);

  const loadPreviews = (list: TemplateInfo[]) => {
    for (const t of list) {
      // v0.31.2 样张缩略图（has_preview 时才有；样张后台编译完会自动刷新列表重试）
      if (t.has_preview) {
        api
          .templatePreview(t.name)
          .then((b64) => {
            if (b64) setPreviews((prev) => ({ ...prev, [t.name]: `data:image/png;base64,${b64}` }));
          })
          .catch(() => {});
      }
    }
  };

  const refresh = () => {
    api
      .templateList()
      .then((list) => {
        setTemplates(list);
        loadPreviews(list);
      })
      .catch(() => {});
  };
  useEffect(() => {
    refresh();
    // 样张编译完成事件：刷新列表并在此页内提示（不再打扰试卷管理页）
    let off: (() => void) | undefined;
    void onTemplateReady((t) => {
      // v0.38.7 样张成功但缩略图失败（多为缺 pdftoppm）时明确提示，不再只留一句「生成中」
      const extra = t.ok && t.preview === false ? "；首页缩略图生成失败（请检查是否安装 poppler / pdftoppm），刷新本列表会自动重试" : "";
      const failedLog = !t.ok && t.log_path ? t.log_path : null;
      setLogPath(failedLog);
      setTip(`模板「${t.name}」样张${t.ok ? "已生成" : "编译失败"}${t.ok ? "" : `：${t.message}`}${extra}${failedLog ? "；完整编译日志已保存" : ""}`);
      refresh();
    }).then((f) => (off = f));
    return () => off?.();
  }, []);

  const upload = async () => {
    // v0.36.0 支持一次多选：1 个 .tex + 任意个 .cls/.sty/.bst（自定义文档类），
    // 附属文件随模板一起存进 templates/，编译样张和导出试卷时自动带到工作目录
    const p = await open({
      multiple: true,
      filters: [{ name: "LaTeX 模板与文档类", extensions: ["tex", "cls", "sty", "bst"] }],
    });
    if (!p) return;
    const paths = Array.isArray(p) ? p : [p];
    const tex = paths.filter((x) => x.toLowerCase().endsWith(".tex"));
    const aux = paths.filter((x) => !x.toLowerCase().endsWith(".tex"));
    if (tex.length !== 1) {
      alert(`请一次选中 1 个 .tex 模板文件${aux.length ? "（可附带 .cls/.sty/.bst）" : ""}，当前选了 ${tex.length} 个 .tex`);
      return;
    }
    try {
      const uploaded = await api.templateUpload(tex[0], aux);
      setLogPath(null);
      setTip(`模版「${uploaded.name}」已入库，样张正在后台编译。首次编译需下载宏包，可能持续数分钟（最多 10 分钟），请保持网络畅通；后续会使用缓存。`);
      refresh();
    } catch (e) {
      alert(`上传模板失败：${e}`);
    }
  };

  return (
    <div className="space-y-3">
      <div className="flex items-center gap-2">
        <span className="text-xs text-stone-500 leading-relaxed">
          {"每套模版在题库里单独存一个文件夹（main.tex + 附属 .cls/.sty/.bst + 样张）。上传 .tex 即入库，后台自动编译样张并截取首页缩略图，卡片可一眼看出模版长什么样："}
        </span>
        <button
          onClick={() => void upload()}
          className="shrink-0 px-2 py-1 rounded bg-blue-600 text-white text-xs hover:bg-blue-500"
        >
          上传模版…
        </button>
      </div>
      {tip && (
        <div className={`text-xs rounded p-2 ${logPath ? "bg-red-50 text-red-700" : "bg-emerald-50 text-emerald-700"}`}>
          <div>{tip}</div>
          {logPath && (
            <div className="mt-2 flex flex-wrap items-center gap-2">
              <button
                onClick={() => void api.openPath(logPath)}
                className="px-2 py-1 rounded bg-red-600 text-white hover:bg-red-500"
              >
                打开编译日志
              </button>
              <button
                onClick={() => void api.revealPath(logPath)}
                className="px-2 py-1 rounded border border-red-200 bg-white/70 hover:bg-red-100"
              >
                所在文件夹
              </button>
              <span className="break-all text-[11px] text-red-500">{logPath}</span>
            </div>
          )}
        </div>
      )}
      {templates.length === 0 ? (
        <div className="border border-dashed border-stone-300 rounded-lg px-3 py-8 text-center text-stone-400 text-xs">
          还没有模版——点上方按钮上传 .tex 文件，或在试卷导出时用内置默认模版
        </div>
      ) : (
        <div className="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-3">
          {templates.map((t) => {
            const prev = previews[t.name];
            return (
              <div
                key={t.name}
                className="group flex flex-col rounded-lg border border-stone-200 bg-white overflow-hidden hover:border-stone-300 hover:shadow-sm transition"
              >
                {/* v0.37.0 样张首页截图（缩略图未生成时占位 + 状态提示） */}
                <div className="relative h-40 bg-stone-50 flex items-center justify-center border-b border-stone-100">
                  {prev ? (
                    <img
                      src={prev}
                      alt={`模版「${t.name}」样张首页`}
                      title={`模版「${t.name}」的样张首页`}
                      className="max-h-full max-w-full object-contain"
                    />
                  ) : (
                    <div className="text-center px-3 text-stone-400 text-[11px] leading-relaxed">
                      {t.has_pdf
                        ? "缩略图生成中…（刷新本页重试；久不消失请检查是否安装 poppler / pdftoppm）"
                        : "样张未生成\n（上传后后台编译，稍后自动刷新）"}
                    </div>
                  )}
                  {/* 悬停出现的删除按钮 */}
                  <button
                    onClick={() => {
                      if (!window.confirm(`确定删除模版「${t.name}」及其附属文件？`)) return;
                      void api.templateDelete(t.name).then(() => {
                        setPreviews((prev2) => {
                          const n = { ...prev2 };
                          delete n[t.name];
                          return n;
                        });
                        refresh();
                      });
                    }}
                    className="absolute top-1.5 right-1.5 px-1.5 py-0.5 rounded bg-white/90 border border-red-200 text-red-500 text-[11px] opacity-0 group-hover:opacity-100 hover:bg-red-50 transition"
                    title="删除模版（连同附属文件一起）"
                  >
                    删除
                  </button>
                </div>
                <div className="px-2.5 py-2">
                  {/* v0.37.0 模版名称在截图下方（v0.37.1 起只显示名称，不再列通配符） */}
                  <div className="text-xs font-medium text-stone-700 truncate" title={t.name}>
                    {t.name}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}
      <div className="text-[11px] text-stone-400 leading-relaxed">
        模版存于题库 vault 的 templates/ 目录（每套一个文件夹）；首次打开本页会自动把旧版平铺存储迁入文件夹。每份试卷可在「试卷管理」的卷信息行单独选用模版或跟随全局默认。
      </div>
    </div>
  );
}
