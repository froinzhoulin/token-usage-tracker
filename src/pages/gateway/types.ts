/**
 * 网关模块的子视图。由侧边栏驱动（页内不再有 seg-bar）。
 *
 * `routing` 是「路由规则 + 路由组」的合并视图：两者都决定一个模型名最终落到
 * 哪个供应商，只是入口不同 —— 路由组是给 Agent 的具名入口（group/<slug>），
 * 路由规则是按模型名/路径做的通配匹配。
 */
export type GatewaySection =
  | 'overview'
  | 'agents'
  | 'channels'
  | 'routing'
  | 'keys'
  | 'traffic'

export type AgentTarget =
  | 'claude_code'
  | 'codex'
  | 'opencode'
  | 'cursor_cline'
  | 'hermes'
  | 'python'
  | 'mcp'

export interface ChannelPreset {
  label: string
  name: string
  slug: string
  protocol: 'openai' | 'anthropic' | 'gemini'
  base_url: string
  provider_code: string
  default_models?: string[]
}

/** 路由规则表单的预填内容（例如从供应商的模型列表 Shift+点击带过来） */
export interface RouteDraft {
  name: string
  matchType: 'model_glob' | 'model_exact' | 'prefix'
  pattern: string
  targetId: number
  rewriteModel?: string
  priority?: string
}
