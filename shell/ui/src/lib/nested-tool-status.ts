/**
 * 嵌套调用（codemode 脚本里的 tool 调用）那一行该显示什么状态。
 *
 * 落盘记录只出现在父工具的**结果**里（`ToolResultMessage.nestedCalls`）：
 * 记录存在 = 父工具已经结束，它的子调用不可能还在跑。实时流里残留的 `running`
 * （漏了 `tool_execution_end`：重连、宿主重启、页面刷新、事件被丢弃）不能把这一行
 * 永远挂在「执行中」。
 *
 * 反过来，实时流给出的结算状态（ok / error）可能比落盘的 `unfinished` 更新
 * （pi 截断过 nestedCalls 时会这样），照常用。
 */
export type NestedToolStatus = "ok" | "error" | "unfinished" | "running";

export function resolveNestedToolStatus(
  persisted: NestedToolStatus,
  live?: NestedToolStatus,
): NestedToolStatus {
  if (!live) return persisted;
  if (live === "running") return persisted;
  return live;
}