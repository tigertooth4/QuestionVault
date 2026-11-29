import { useEffect, useState } from "react";
import { api, type ExamSpec } from "../lib/api";
import { examTotal } from "../lib/parseDoc";
import { ExamQuestionList } from "./ExamQuestions";
import { IconTrash } from "./icons";

/**
 * v0.21.0 智能组卷栏目（内嵌面板）：试卷列表直接内嵌，每道题完整预览，
 * 可排序 / 更换 / 移出 / 设分值 / 临时改题，改动即保存。
 * v0.30.6：「继续加题」改为跳回组卷工作台继续编辑本卷（摒弃旧的组卷弹窗加题）；
 * 「导出」收进独立的「导出」标签页（是否含答案 / 目录 / 模版在那里设置，
 * 并可查看生成的 PDF 与 LaTeX 文件），本页不再显示任何模版相关入口。
 * v0.31.0：移除「智能组卷」按钮与旧组卷弹窗（组卷统一走组卷工作台）、选题托盘——
 * 勾选题目现在只服务于题库管理的批量修改。
 */
export default function ExamBoard({
  refreshToken,
  onChanged,
  onContinueAdd,
  onGoExport,
}: {
  /** v0.24.2：外部变更信号（工作台保存了试卷等），变化时重新拉取试卷列表 */
  refreshToken?: number;
  onChanged: () => void;
  /** v0.30.6：继续加题——跳回组卷工作台，把本卷题目列表载入右栏试卷面板继续编辑 */
  onContinueAdd: (exam: ExamSpec) => void;
  /** v0.30.6：去「导出」标签页导出本卷（答案/目录/模版在那里设置） */
  onGoExport: (exam: ExamSpec) => void;
}) {
  const [exams, setExams] = useState<ExamSpec[]>([]);
  /** v0.29.1：点「保存列表」后的确认提示 */
  const [savedTip, setSavedTip] = useState<string | null>(null);
  /** v0.30.0：试卷重命名编辑态 */
  const [renaming, setRenaming] = useState<{ id: string; draft: string } | null>(null);

  const refresh = () => {
    api.listExams().then(setExams).catch(() => {});
  };
  useEffect(refresh, [refreshToken]);

  /** v0.30.6 全量更新一份卷（目前仅重命名用；out_dir/overrides/template 原样回写保持不动） */
  const patchExam = async (exam: ExamSpec, patch: { name?: string }) => {
    await api.updateExam(
      exam.id,
      patch.name ?? exam.name,
      exam.question_ids,
      exam.scores ?? [],
      exam.out_dir ?? null,
      exam.overrides ?? null,
      exam.template ?? null,
    );
    refresh();
    onChanged();
  };

  const saveList = async (exam: ExamSpec) => {
    try {
      // v0.42.5 先回读最新试卷再回写——「继续加题」刚保存完就点「保存列表」时，
      // 本地 exam 可能还是旧副本，直接回写会把新加的题/分值覆盖掉
      const latest = await api.listExams().then((l) => l.find((e) => e.id === exam.id));
      await patchExam(latest ?? exam, {});
      setSavedTip(`「${exam.name}」已保存到题库 .qb/index.db，关闭应用不会丢失`);
      window.setTimeout(() => setSavedTip(null), 3000);
    } catch (e) {
      alert(`保存失败：${e}`);
    }
  };

  // v0.27.2：与题库管理统一的圆角卡片（外栏背景 + 3px 留白）
  return (
    <div className="flex-1 min-w-0 min-h-0 bg-stone-50 p-[3px] flex flex-col">
      <div className="flex-1 flex flex-col min-h-0 rounded-2xl border border-stone-200/80 bg-white shadow-sm overflow-hidden">
        {/* v0.31.0：栏目标题（「智能组卷」按钮已移除，组卷统一走组卷工作台） */}
        <div className="flex items-center gap-3 mb-3 px-4 pt-3 shrink-0">
          <div className="text-sm font-medium text-stone-700">
            试卷（{exams.length} 份）
          </div>
        </div>

        {/* v0.29.1：保存提示（点「保存列表」后出现） */}
        {savedTip && (
          <div className="text-xs bg-emerald-50 text-emerald-700 rounded p-2 mx-4 mb-2">{savedTip}</div>
        )}

        <div className="flex-1 overflow-y-auto space-y-3 min-h-0 px-4 pb-3">
          {exams.length === 0 && (
            <div className="text-sm text-stone-400 text-center py-10">
              还没有试卷——到「组卷工作台」圈范围抽题组卷，组好保存后出现在这里
            </div>
          )}
          {exams.map((exam) => {
            const total = examTotal(exam.scores);
            return (
              <div key={exam.id} className="border border-stone-200 rounded-lg p-3 bg-white">
                <div className="flex items-center">
                  <div className="flex-1 min-w-0">
                    {/* v0.30.2：名称与题量分数同一基线（items-baseline）；名称大号、题量分数稍小；
                        text-stone-900 已入 .dark 映射（此前暗色下黑字看不清） */}
                    <div className="flex items-baseline flex-wrap gap-x-2 gap-y-0.5">
                      {renaming?.id === exam.id ? (
                        <input
                          autoFocus
                          value={renaming.draft}
                          onChange={(e) => setRenaming({ id: exam.id, draft: e.target.value })}
                          onBlur={() => {
                            const name = renaming.draft.trim();
                            if (name && name !== exam.name) void patchExam(exam, { name });
                            setRenaming(null);
                          }}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                            if (e.key === "Escape") setRenaming(null);
                          }}
                          className="text-lg font-bold px-1 border border-blue-300 rounded outline-none w-full max-w-96"
                        />
                      ) : (
                        <button
                          onClick={() => setRenaming({ id: exam.id, draft: exam.name })}
                          title="点击重命名"
                          className="text-left text-lg font-bold text-stone-900 hover:text-blue-600 truncate max-w-full"
                        >
                          {exam.name}
                        </button>
                      )}
                      <span className="text-sm font-bold text-stone-900">
                        {exam.question_ids.length} 题{total != null && ` · 共 ${total} 分`}
                      </span>
                    </div>
                    <div className="text-xs text-stone-400">
                      {exam.created} · 列表已存至题库 .qb/index.db
                      {exam.overrides && Object.keys(exam.overrides).length > 0 && (
                        <>
                          {" "}· <span className="text-amber-600">本卷有 {Object.keys(exam.overrides).length} 处修改未回写题库</span>
                        </>
                      )}
                    </div>
                  </div>
                  <div className="flex gap-1.5 shrink-0 flex-wrap justify-end">
                    {/* v0.30.6：继续加题跳回组卷工作台（右栏载入本卷题目），摒弃旧的组卷弹窗加题 */}
                    <button
                      onClick={() => onContinueAdd(exam)}
                      title="跳到组卷工作台继续编辑这份试卷：加题 / 换题 / 排序后「保存修改」"
                      className="px-2.5 py-1.5 rounded bg-blue-600 text-white text-xs hover:bg-blue-500"
                    >
                      继续加题
                    </button>
                    <button
                      onClick={() => void saveList(exam)}
                      title="试卷列表实时保存在题库目录的 .qb/index.db（本地 SQLite），此按钮再确认写一次"
                      className="px-2.5 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50"
                    >
                      保存列表
                    </button>
                    {/* v0.30.6：导出收进「导出」标签页（答案/目录/模版在那里设置，可看 PDF 与 tex） */}
                    <button
                      onClick={() => onGoExport(exam)}
                      title="去「导出」页设置答案/目录/模版并导出，可查看生成的 PDF 与 LaTeX"
                      className="px-2.5 py-1.5 rounded bg-emerald-600 text-white text-xs hover:bg-emerald-500"
                    >
                      导出…
                    </button>
                    <button
                      onClick={async () => {
                        await api.deleteExam(exam.id);
                        refresh();
                        onChanged();
                      }}
                      title="删除这份试卷（题目仍保留在题库里）"
                      className="px-2 py-1.5 rounded border border-red-200 text-red-500 text-xs hover:bg-red-50"
                    >
                      <IconTrash className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>
                {/* 题目直接内嵌预览，可排序 / 更换 / 移出 / 设分值，改动即保存 */}
                <ExamQuestionList exam={exam} onChanged={() => { refresh(); onChanged(); }} />
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
