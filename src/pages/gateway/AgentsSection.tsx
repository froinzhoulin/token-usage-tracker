import { useMemo, useState } from 'react'
import {
  Bot,
  Check,
  Copy,
  RotateCcw,
  Search,
  Terminal,
  Upload,
  X,
} from 'lucide-react'

import {
  agentApplyConfig,
  agentRollbackConfig,
  agentSetModel,
  gatewayCreateVirtualKey,
} from '../../api/client'
import { useGateway } from './GatewayContext'
import type { AgentTarget } from './types'

const AGENT_CHIPS: { id: AgentTarget; label: string }[] = [
  { id: 'claude_code', label: 'Claude Code' },
  { id: 'codex', label: 'Codex CLI' },
  { id: 'opencode', label: 'OpenCode / MiMo' },
  { id: 'cursor_cline', label: 'Cursor / Cline / Roo' },
  { id: 'hermes', label: 'Hermes Agent' },
  { id: 'python', label: 'Python SDK' },
  { id: 'mcp', label: '只读 MCP (/mcp)' },
]

/** 这几个 Agent 的配置文件可以由网关直接写入（其余只给配置片段） */
const AUTO_WRITE_AGENTS: AgentTarget[] = ['claude_code', 'codex', 'opencode', 'hermes']

const AGENT_LABELS: Record<string, string> = {
  claude_code: 'Claude Code',
  codex: 'Codex CLI',
  opencode: 'OpenCode',
  hermes: 'Hermes Agent',
}

/** Agent 接入：已接入列表（点一下换模型）+ 一键接入向导 */
export default function AgentsSection() {
  const {
    agentStatuses,
    channels,
    routes,
    groups,
    vkeys,
    baseUrl,
    newlyCreatedKey,
    setNewlyCreatedKey,
    loadAll,
    notify,
    copiedKey,
    copyText,
  } = useGateway()

  // 接入向导默认收起，点「接入网关」展开
  const [showWizard, setShowWizard] = useState(false)
  const [applyingAgent, setApplyingAgent] = useState(false)

  // Agent 模型选择器（点一下弹出可搜索的模型列表）
  const [pickerFor, setPickerFor] = useState<string | null>(null)
  const [pickerQuery, setPickerQuery] = useState('')
  const [switching, setSwitching] = useState<string | null>(null)

  // 向导表单
  const [wizardAgent, setWizardAgent] = useState<AgentTarget>('claude_code')
  const [wizardChannelSlug, setWizardChannelSlug] = useState<string>('') // '' = 全局智能路由
  const [wizardModel, setWizardModel] = useState<string>('')
  const [wizardKeyMode, setWizardKeyMode] = useState<string>('auto') // 'auto' | 'passthrough' | `vk:${id}`

  /** 可选模型：路由组排前面，其次是各供应商的模型与路由里的模型名 */
  const modelChoices = useMemo(() => {
    const out: { id: string; label: string; kind: 'group' | 'model'; hint: string }[] = []
    for (const g of groups.filter((x) => x.enabled && x.members.length > 0)) {
      const main = g.members[0]
      out.push({
        id: `group/${g.slug}`,
        label: g.name,
        kind: 'group',
        hint:
          g.members.length > 1
            ? `主 ${main.channel_name}/${main.model} +${g.members.length - 1} 备用`
            : `${main.channel_name}/${main.model}`,
      })
    }
    const seen = new Set<string>()
    for (const c of channels.filter((x) => x.enabled)) {
      for (const m of c.models ?? []) {
        if (seen.has(m)) continue
        seen.add(m)
        out.push({ id: m, label: m, kind: 'model', hint: c.name })
      }
    }
    for (const r of routes.filter((x) => x.enabled)) {
      for (const m of [r.match_pattern, r.rewrite_model]) {
        const t = m?.trim()
        if (!t || seen.has(t) || t.startsWith('group/')) continue
        seen.add(t)
        out.push({ id: t, label: t, kind: 'model', hint: '路由' })
      }
    }
    return out
  }, [groups, channels, routes])

  const filteredChoices = useMemo(() => {
    const q = pickerQuery.trim().toLowerCase()
    if (!q) return modelChoices
    return modelChoices.filter(
      (c) =>
        c.id.toLowerCase().includes(q) ||
        c.label.toLowerCase().includes(q) ||
        c.hint.toLowerCase().includes(q),
    )
  }, [modelChoices, pickerQuery])

  async function handleSwitchModel(target: string, model: string) {
    setSwitching(target)
    try {
      const msg = await agentSetModel(target, model)
      setPickerFor(null)
      setPickerQuery('')
      await loadAll()
      notify('ok', msg)
    } catch (e) {
      notify('err', String(e))
    } finally {
      setSwitching(null)
    }
  }

  // 所有可用模型（用于接入向导下拉推荐）
  const availableModels = useMemo(() => {
    const set = new Set<string>()
    const selectedCh = wizardChannelSlug
      ? channels.find((c) => c.slug === wizardChannelSlug)
      : null
    if (selectedCh) {
      for (const m of selectedCh.models ?? []) set.add(m)
    } else {
      for (const c of channels.filter((x) => x.enabled)) {
        for (const m of c.models ?? []) set.add(m)
      }
      for (const r of routes.filter((x) => x.enabled)) {
        if (r.match_type === 'model_exact' && r.match_pattern.trim()) {
          set.add(r.match_pattern.trim())
        }
        if (r.rewrite_model?.trim()) set.add(r.rewrite_model.trim())
      }
      // 路由组是给 Agent 用的首选入口
      for (const g of groups.filter((x) => x.enabled && x.members.length > 0)) {
        set.add(`group/${g.slug}`)
      }
    }
    return Array.from(set)
  }, [channels, routes, groups, wizardChannelSlug])

  const groupOptions = useMemo(
    () => groups.filter((g) => g.enabled && g.members.length > 0),
    [groups],
  )

  const effectiveWizardBase = wizardChannelSlug
    ? `${baseUrl}/p/${wizardChannelSlug}`
    : baseUrl
  const effectiveWizardOpenAiBase = `${effectiveWizardBase}/v1`
  const effectiveWizardModel =
    wizardModel.trim() || availableModels[0] || 'deepseek-chat'

  /**
   * 写入 Agent 配置时实际使用的 Key。
   *
   * 虚拟 Key 的明文只在签发时返回一次，之后库里只有哈希 —— 所以已有虚拟 Key
   * 的明文**不可得**，只能给占位符。占位符绝不能写进 Agent 配置（会导致
   * Claude Code 认证失败且用户看不出原因），因此这里分开表达：
   *   - `effectiveWizardKey`：用于展示的文本，可能含占位符
   *   - `wizardKeyIsPlaceholder`：占位符不能用于写入
   *   - `wizardKeyIsPassthrough`：透传模式下 Agent 需要自带上游 Key，同样不能由我们写入
   */
  const {
    effectiveWizardKey,
    wizardKeyIsPlaceholder,
    wizardKeyIsPassthrough,
  } = useMemo(() => {
    if (wizardKeyMode === 'passthrough') {
      return {
        effectiveWizardKey: 'sk-你的上游官方API-Key',
        wizardKeyIsPlaceholder: true,
        wizardKeyIsPassthrough: true,
      }
    }
    if (wizardKeyMode === 'auto') {
      if (newlyCreatedKey?.plain_key) {
        return {
          effectiveWizardKey: newlyCreatedKey.plain_key,
          wizardKeyIsPlaceholder: false,
          wizardKeyIsPassthrough: false,
        }
      }
      if (vkeys.length > 0) {
        return {
          effectiveWizardKey: `${vkeys[0].key_prefix}...(替换为你保存的完整虚拟Key)`,
          wizardKeyIsPlaceholder: true,
          wizardKeyIsPassthrough: false,
        }
      }
      return {
        effectiveWizardKey: 'sk-tut-你的本地虚拟Key或上游Key',
        wizardKeyIsPlaceholder: true,
        wizardKeyIsPassthrough: false,
      }
    }
    const id = Number(wizardKeyMode.replace('vk:', ''))
    if (newlyCreatedKey && newlyCreatedKey.key.id === id) {
      return {
        effectiveWizardKey: newlyCreatedKey.plain_key,
        wizardKeyIsPlaceholder: false,
        wizardKeyIsPassthrough: false,
      }
    }
    const found = vkeys.find((v) => v.id === id)
    return found
      ? {
          effectiveWizardKey: `${found.key_prefix}...(替换为你保存的完整虚拟Key)`,
          wizardKeyIsPlaceholder: true,
          wizardKeyIsPassthrough: false,
        }
      : {
          effectiveWizardKey: 'sk-tut-你的本地虚拟Key',
          wizardKeyIsPlaceholder: true,
          wizardKeyIsPassthrough: false,
        }
  }, [wizardKeyMode, newlyCreatedKey, vkeys])

  const wizardSnippet = useMemo(() => {
    switch (wizardAgent) {
      case 'claude_code':
        return {
          title: 'Claude Code 接入（支持直接跨协议调用 OpenAI / DeepSeek / 智谱 / 百炼）',
          tip: '若上游是 OpenAI 兼容渠道，建议在「路由与路由组」中一键添加「Claude Code → OpenAI 渠道」规则并填写目标模型名，网关会自动完成 Anthropic ↔ OpenAI 双向流式转换。',
          code: `# PowerShell (Windows)\n$env:ANTHROPIC_BASE_URL="${effectiveWizardBase}"\n$env:ANTHROPIC_AUTH_TOKEN="${effectiveWizardKey}"\nclaude\n\n# Bash / macOS / Linux\nexport ANTHROPIC_BASE_URL="${effectiveWizardBase}"\nexport ANTHROPIC_AUTH_TOKEN="${effectiveWizardKey}"\nclaude`,
        }
      case 'codex':
        return {
          title: 'Codex CLI 接入（~/.codex/config.toml）',
          tip: '先将虚拟 Key 或上游 Key 写入环境变量 TUT_GATEWAY_KEY，再把下方片段加入 ~/.codex/config.toml，即可把 Codex 流量安全路由到你的官方 API 池。',
          code: `# ~/.codex/config.toml\nmodel_provider = "tut_gateway"\nmodel = "${effectiveWizardModel}"\n\n[model_providers.tut_gateway]\nname = "Token Usage Tracker Gateway"\nbase_url = "${effectiveWizardOpenAiBase}"\nenv_key = "TUT_GATEWAY_KEY"\nwire_api = "responses"\n\n# 终端启动前设置环境变量 (PowerShell):\n# $env:TUT_GATEWAY_KEY="${effectiveWizardKey}"`,
        }
      case 'opencode':
        return {
          title: 'OpenCode / MiMo Code 接入（opencode.json）',
          tip: '网关已内置标准 GET /v1/models 聚合端点，OpenCode 接入后可自动识别你配置的模型列表并精确计量费用。',
          code: `{\n  "$schema": "https://opencode.ai/config.json",\n  "provider": {\n    "tut-gateway": {\n      "npm": "@ai-sdk/openai-compatible",\n      "name": "Local Safe API Gateway",\n      "options": {\n        "baseURL": "${effectiveWizardOpenAiBase}",\n        "apiKey": "${effectiveWizardKey}"\n      },\n      "models": {\n        "${effectiveWizardModel}": { "name": "${effectiveWizardModel}" }\n      }\n    }\n  }\n}`,
        }
      case 'cursor_cline':
        return {
          title: 'Cursor / Cline / Roo Code / Cherry Studio 通用配置',
          tip: '在客户端的 Custom OpenAI / OpenAI Compatible 设置页填入以下三项即可；点击测试/刷新模型会自动拉取网关聚合的 /v1/models。',
          code: `API Provider : OpenAI Compatible\nBase URL     : ${effectiveWizardOpenAiBase}\nAPI Key      : ${effectiveWizardKey}\nModel ID     : ${effectiveWizardModel}\n\n# 验证聚合模型列表 (PowerShell):\nInvoke-RestMethod -Uri "${effectiveWizardOpenAiBase}/models" -Headers @{ Authorization = "Bearer ${effectiveWizardKey}" }`,
        }
      case 'hermes':
        return {
          title: 'Hermes Agent 接入（~/.hermes/config.yaml）',
          tip: '把 Hermes 的 custom_provider 指向本地网关，可统一复用你托管的多个官方 API 渠道，并享受 RPM 限流、预算熔断与 429 自动 Failover。',
          code: `# ~/.hermes/config.yaml\nmodel:\n  provider: custom\n  base_url: "${effectiveWizardOpenAiBase}"\n  api_key: "${effectiveWizardKey}"\n  default: "${effectiveWizardModel}"`,
        }
      case 'mcp':
        return {
          title: '内置只读 MCP Server 接入（POST /mcp）',
          tip: '把本机 Token 用量、项目花费与渠道体检数据暴露为标准只读 MCP 工具（get_usage_overview / get_top_projects_and_models / get_gateway_channel_health / get_recent_usage），让 Claude Code / Antigravity / Cursor 直接回答“今天花了多少钱”。',
          code: `{\n  "mcpServers": {\n    "token-usage-tracker": {\n      "type": "http",\n      "url": "${baseUrl}/mcp",\n      "headers": {\n        "Authorization": "Bearer ${effectiveWizardKey}"\n      }\n    }\n  }\n}`,
        }
      case 'python':
      default:
        return {
          title: 'Python / Node.js OpenAI SDK 接入',
          tip: `只需改一行 base_url 即可接入；也支持按渠道前缀直连：${baseUrl}/p/<slug>/v1、${baseUrl}/doubao、${baseUrl}/gemini/v1beta。`,
          code: `from openai import OpenAI\n\nclient = OpenAI(\n    base_url="${effectiveWizardOpenAiBase}",\n    api_key="${effectiveWizardKey}",\n)\n\nresp = client.chat.completions.create(\n    model="${effectiveWizardModel}",\n    messages=[{"role": "user", "content": "Hello!"}],\n    stream=True,\n)\nfor chunk in resp:\n    if chunk.choices and chunk.choices[0].delta.content:\n        print(chunk.choices[0].delta.content, end="", flush=True)`,
        }
    }
  }, [
    wizardAgent,
    effectiveWizardBase,
    effectiveWizardOpenAiBase,
    effectiveWizardKey,
    effectiveWizardModel,
    baseUrl,
  ])

  const currentAgentStatus = useMemo(
    () => agentStatuses.find((a) => a.target === wizardAgent) ?? null,
    [agentStatuses, wizardAgent],
  )

  const canAutoWriteAgent = AUTO_WRITE_AGENTS.includes(wizardAgent)

  /**
   * 把网关配置写入 Agent 配置文件。
   *
   * 需要真实 Key 但手里只有占位符时，**现场签发一把新的虚拟 Key** 并把明文写进
   * Agent 配置 —— 每次写入对应一把独立 Key，将来要撤销只需禁用那把 Key，
   * 不必再改 Agent 配置。绝不允许把占位符字符串写进去。
   */
  async function handleApplyAgentConfig() {
    if (!canAutoWriteAgent) return
    setApplyingAgent(true)
    try {
      let apiKey = effectiveWizardKey
      let issuedName: string | null = null

      if (wizardKeyIsPlaceholder) {
        if (wizardKeyIsPassthrough) {
          throw new Error(
            '「透传客户端自带 Key」模式下 Agent 需要自带上游 Key，无法自动写入。请先在「虚拟 Key」页签发一把 Key，或手动复制下方配置片段。',
          )
        }
        const label = AGENT_LABELS[wizardAgent] ?? wizardAgent
        issuedName = `${label} · ${new Date().toLocaleDateString('zh-CN')}`.slice(0, 40)
        const created = await gatewayCreateVirtualKey({
          name: issuedName,
          source_tag: wizardAgent,
          enabled: true,
        })
        setNewlyCreatedKey(created)
        apiKey = created.plain_key
      }

      const res = await agentApplyConfig({
        target: wizardAgent as 'claude_code' | 'codex' | 'opencode' | 'hermes',
        base_url: effectiveWizardBase,
        api_key: apiKey,
        model: effectiveWizardModel,
      })
      await loadAll()
      notify(
        'ok',
        issuedName ? `已为「${issuedName}」签发虚拟 Key 并写入配置；撤销时禁用该 Key 即可` : res.message,
      )
    } catch (e) {
      notify('err', String(e))
    } finally {
      setApplyingAgent(false)
    }
  }

  async function handleRollbackAgentConfig(target: AgentTarget = wizardAgent) {
    if (!AUTO_WRITE_AGENTS.includes(target)) return
    setApplyingAgent(true)
    try {
      const msg = await agentRollbackConfig(target)
      await loadAll()
      notify('ok', msg)
    } catch (e) {
      notify('err', String(e))
    } finally {
      setApplyingAgent(false)
    }
  }

  return (
    <div className="gw-stack">
      {/* Agent 列表：每个 Agent 一行，当前模型点一下即可换 */}
      <div className="card">
        <div className="card-head">
          <div>
            <h3 style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
              <Bot size={16} />
              <span>Agent</span>
            </h3>
            <p className="muted" style={{ fontSize: 12, marginTop: 2 }}>
              已接入的 Agent 点一下模型即可切换 —— 只改模型那一个字段，Key 与其它配置原样保留。
              未接入的先「接入网关」，再选模型。
            </p>
          </div>
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          {agentStatuses.map((a) => {
            const busy = switching === a.target
            return (
              <div key={a.target} className="gw-item-card">
                <div className="gw-item-main">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                    <strong>{a.label || a.target}</strong>
                    {a.connected ? (
                      <span className="gw-pill gw-pill-ok">
                        <span className="gw-dot" />
                        已接入
                      </span>
                    ) : (
                      <span className="gw-pill gw-pill-warn">未接入</span>
                    )}
                  </div>
                  <div className="muted" style={{ fontSize: 11, marginTop: 3 }}>
                    <span className="mono">{a.path}</span>
                    {!a.exists && ' · 配置文件尚不存在'}
                  </div>
                </div>
                <div className="gw-item-actions">
                  {a.connected ? (
                    <button
                      className="btn-ghost"
                      disabled={busy}
                      onClick={() => {
                        setPickerFor(pickerFor === a.target ? null : a.target)
                        setPickerQuery('')
                      }}
                      title="点击选择模型"
                    >
                      <span className="mono">{a.model || '（未指定）'}</span>
                      {busy ? ' · 切换中...' : ' ▾'}
                    </button>
                  ) : (
                    <button
                      className="btn-primary"
                      onClick={() => {
                        setWizardAgent(a.target as AgentTarget)
                        setShowWizard(true)
                      }}
                    >
                      <Upload size={13} />
                      <span>接入网关</span>
                    </button>
                  )}
                  {a.has_backup && (
                    <button
                      className="btn-ghost"
                      onClick={() => handleRollbackAgentConfig(a.target as AgentTarget)}
                      title="从 .tut-backup 恢复上一次写入前的配置"
                    >
                      <RotateCcw size={13} />
                      <span>回滚</span>
                    </button>
                  )}
                </div>
              </div>
            )
          })}
        </div>

        {/* 模型选择器：展开在对应 Agent 下方 */}
        {pickerFor && (
          <div
            style={{
              marginTop: 12,
              padding: 12,
              borderRadius: 12,
              background: 'var(--bg-subtle)',
              border: '1px solid var(--border)',
            }}
          >
            <div style={{ display: 'flex', gap: 8, alignItems: 'center', marginBottom: 10 }}>
              <Search size={14} />
              <input
                autoFocus
                value={pickerQuery}
                placeholder="搜索模型、路由组或供应商..."
                style={{ flex: 1 }}
                onChange={(e) => setPickerQuery(e.target.value)}
              />
              <button className="btn-ghost" onClick={() => setPickerFor(null)}>
                <X size={14} />
              </button>
            </div>
            {filteredChoices.length === 0 ? (
              <div className="muted" style={{ fontSize: 12, padding: '6px 0' }}>
                {modelChoices.length === 0
                  ? '还没有可选模型。先在「供应商」页接入并导入模型，或建一个路由组。'
                  : '没有匹配的模型'}
              </div>
            ) : (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 2, maxHeight: 300, overflow: 'auto' }}>
                {filteredChoices.map((c) => (
                  <button
                    key={c.id}
                    className="btn-ghost"
                    style={{ justifyContent: 'space-between', textAlign: 'left' }}
                    disabled={switching === pickerFor}
                    onClick={() => handleSwitchModel(pickerFor, c.id)}
                  >
                    <span>
                      {c.kind === 'group' && (
                        <span
                          style={{
                            fontSize: 10.5,
                            padding: '1px 6px',
                            borderRadius: 6,
                            marginRight: 6,
                            background: 'var(--accent-weak)',
                            color: 'var(--accent-fg)',
                          }}
                        >
                          路由组
                        </span>
                      )}
                      <span className="mono">{c.id}</span>
                      {c.kind === 'group' && (
                        <span className="muted" style={{ fontSize: 12, marginLeft: 6 }}>
                          {c.label}
                        </span>
                      )}
                    </span>
                    <span className="muted" style={{ fontSize: 11 }}>
                      {c.hint}
                    </span>
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
      </div>

      {/* 接入向导：默认收起，点「接入网关」展开 */}
      {showWizard && (
        <div className="card">
          <div className="card-head">
            <div>
              <h3 style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <Terminal size={16} />
                <span>Agent 一键接入向导（安全官方 API 统一分发）</span>
              </h3>
              <p className="muted" style={{ fontSize: 12, marginTop: 2 }}>
                将你合法托管的官方 API 渠道通过本地网关暴露给任意 Agent，内置 <code>GET /v1/models</code> 聚合发现、跨协议互转、虚拟 Key 预算熔断与 Failover
              </p>
            </div>
            <div style={{ display: 'flex', gap: 8 }}>
              <button
                className="btn-ghost"
                onClick={() => copyText('wizard-snip', wizardSnippet.code)}
              >
                {copiedKey === 'wizard-snip' ? <Check size={14} /> : <Copy size={14} />}
                <span>{copiedKey === 'wizard-snip' ? '已复制配置' : '复制配置'}</span>
              </button>
              <button className="btn-ghost" onClick={() => setShowWizard(false)}>
                <X size={14} />
                <span>收起</span>
              </button>
            </div>
          </div>

          <div className="gw-preset-row" style={{ marginBottom: 12 }}>
            {AGENT_CHIPS.map(({ id, label }) => (
              <button
                key={id}
                className={`btn-chip ${wizardAgent === id ? 'active' : ''}`}
                style={
                  wizardAgent === id
                    ? {
                        borderColor: 'var(--accent)',
                        background: 'var(--accent-soft, rgba(99,102,241,0.16))',
                        color: 'var(--text-primary)',
                      }
                    : undefined
                }
                onClick={() => setWizardAgent(id)}
              >
                {label}
              </button>
            ))}
          </div>

          <div className="gw-form-grid" style={{ marginBottom: 12 }}>
            <label className="gw-field">
              <span>路由入口</span>
              <select
                value={wizardChannelSlug}
                onChange={(e) => setWizardChannelSlug(e.target.value)}
              >
                <option value="">全局智能路由（按模型自动匹配 + Failover）</option>
                {channels
                  .filter((c) => c.enabled)
                  .map((c) => (
                    <option key={c.id} value={c.slug}>
                      直连渠道 /p/{c.slug}（{c.name}）
                    </option>
                  ))}
              </select>
            </label>

            <label className="gw-field">
              <span>认证凭证</span>
              <select
                value={wizardKeyMode}
                onChange={(e) => setWizardKeyMode(e.target.value)}
              >
                <option value="auto">
                  {newlyCreatedKey
                    ? `刚签发: ${newlyCreatedKey.key.name} (自动代入明文)`
                    : vkeys.length > 0
                      ? `默认虚拟 Key (${vkeys[0].name})`
                      : '虚拟 Key / 上游 Key 占位'}
                </option>
                {vkeys.map((vk) => (
                  <option key={vk.id} value={`vk:${vk.id}`}>
                    虚拟 Key: {vk.name} ({vk.key_prefix})
                  </option>
                ))}
                <option value="passthrough">透传客户端自带官方 Key</option>
              </select>
            </label>

            <label className="gw-field">
              <span>目标模型名</span>
              <input
                list="gw-wizard-models"
                placeholder={availableModels[0] || 'deepseek-chat'}
                value={wizardModel}
                onChange={(e) => setWizardModel(e.target.value)}
              />
              <datalist id="gw-wizard-models">
                {groupOptions.length > 0 && (
                  <optgroup label="路由组（推荐：自带备用与故障切换）">
                    {groupOptions.map((g) => (
                      <option key={`group/${g.slug}`} value={`group/${g.slug}`}>
                        {g.name}
                      </option>
                    ))}
                  </optgroup>
                )}
                {availableModels
                  .filter((m) => !m.startsWith('group/'))
                  .map((m) => (
                    <option key={m} value={m} />
                  ))}
              </datalist>
            </label>
          </div>

          <div style={{ fontSize: 12, fontWeight: 500, marginBottom: 6 }}>
            {wizardSnippet.title}
          </div>
          <pre className="gw-code">{wizardSnippet.code}</pre>
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 10,
              flexWrap: 'wrap',
              marginTop: 8,
            }}
          >
            <div style={{ flex: 1 }}>
              <p className="muted" style={{ fontSize: 12, margin: 0 }}>
                {wizardSnippet.tip}
              </p>
              {canAutoWriteAgent && wizardKeyIsPlaceholder && !wizardKeyIsPassthrough && (
                <p className="muted" style={{ fontSize: 12, margin: '6px 0 0' }}>
                  已有虚拟 Key 的明文不可恢复（库内只存哈希）。点击写入会<strong>现场签发一把新 Key</strong>
                  给这个 Agent 用，不会把占位符写进配置。
                </p>
              )}
            </div>
            {canAutoWriteAgent && (
              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <button
                  className="btn-primary"
                  disabled={applyingAgent || wizardKeyIsPassthrough}
                  onClick={handleApplyAgentConfig}
                  title={
                    wizardKeyIsPassthrough
                      ? '透传模式需要 Agent 自带上游 Key，无法自动写入'
                      : currentAgentStatus
                        ? `写入 ${currentAgentStatus.path}（写入前自动生成 .tut-backup 备份）`
                        : '自动备份并写入配置文件'
                  }
                >
                  <Upload size={13} />
                  <span>
                    {applyingAgent
                      ? '写入中...'
                      : wizardKeyIsPassthrough
                        ? '透传模式需手动配置'
                        : wizardKeyIsPlaceholder
                          ? '签发 Key 并写入配置'
                          : '一键备份并写入配置'}
                  </span>
                </button>
                {currentAgentStatus?.has_backup && (
                  <button
                    className="btn-ghost"
                    disabled={applyingAgent}
                    onClick={() => handleRollbackAgentConfig()}
                    title="从 .tut-backup 恢复原配置"
                  >
                    <RotateCcw size={13} />
                    <span>一键回滚</span>
                  </button>
                )}
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  )
}
