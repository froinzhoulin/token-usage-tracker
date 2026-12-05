import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  Activity,
  AlertTriangle,
  ArrowRight,
  Check,
  CheckCircle2,
  Copy,
  KeyRound,
  Layers,
  Network,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Route,
  Server,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Square,
  Terminal,
  Trash2,
  Upload,
  Wallet,
  Wifi,
  X,
  Zap,
} from 'lucide-react'

import {
  agentApplyConfig,
  agentConfigStatus,
  agentRollbackConfig,
  gatewayChannelHealth,
  gatewayCheckBalance,
  gatewayClearLogs,
  gatewayCreateVirtualKey,
  gatewayDeleteChannel,
  gatewayDeleteRoute,
  gatewayDeleteVirtualKey,
  gatewayGetConfig,
  gatewayGetLogDetail,
  gatewayListChannels,
  gatewayListLogs,
  gatewayListRoutes,
  gatewayListVirtualKeys,
  gatewayMetrics,
  gatewayPingChannel,
  gatewayReload,
  gatewaySaveConfig,
  gatewayStatus,
  gatewayUpdateVirtualKey,
  gatewayUpsertChannel,
  gatewayUpsertRoute,
  type AgentConfigStatus,
  type ChannelBalanceResult,
  type ChannelHealthStat,
  type ChannelPingResult,
  type CreatedVirtualKey,
  type GatewayConfigView,
  type GatewayMetricsInfo,
  type GatewayStatusInfo,
  type ProxyChannel,
  type ProxyRequestLog,
  type ProxyRoute,
  type ProxyVirtualKey,
} from '../api/client'
import { fmtTokens } from '../utils/format'

type SubTab = 'overview' | 'channels' | 'routes' | 'keys' | 'traffic'
type AgentTarget =
  | 'claude_code'
  | 'codex'
  | 'opencode'
  | 'cursor_cline'
  | 'hermes'
  | 'python'
  | 'mcp'

interface ChannelPreset {
  label: string
  name: string
  slug: string
  protocol: 'openai' | 'anthropic' | 'gemini'
  base_url: string
  provider_code: string
  default_models?: string[]
}

const CHANNEL_PRESETS: ChannelPreset[] = [
  {
    label: 'DeepSeek',
    name: 'DeepSeek 官方',
    slug: 'deepseek',
    protocol: 'openai',
    base_url: 'https://api.deepseek.com',
    provider_code: 'deepseek',
    default_models: ['deepseek-chat', 'deepseek-reasoner'],
  },
  {
    label: 'Anthropic',
    name: 'Anthropic 官方',
    slug: 'anthropic',
    protocol: 'anthropic',
    base_url: 'https://api.anthropic.com',
    provider_code: 'anthropic',
    default_models: ['claude-sonnet-4-5', 'claude-opus-4-1', 'claude-haiku-4-5'],
  },
  {
    label: 'OpenAI',
    name: 'OpenAI 官方',
    slug: 'openai',
    protocol: 'openai',
    base_url: 'https://api.openai.com',
    provider_code: 'openai',
    default_models: ['gpt-5', 'gpt-4.1', 'o4-mini'],
  },
  {
    label: 'Gemini',
    name: 'Google Gemini',
    slug: 'gemini',
    protocol: 'gemini',
    base_url: 'https://generativelanguage.googleapis.com',
    provider_code: 'google',
    default_models: ['gemini-2.5-pro', 'gemini-2.5-flash'],
  },
  {
    label: '豆包 · 火山方舟',
    name: '火山方舟 (豆包)',
    slug: 'doubao',
    protocol: 'openai',
    base_url: 'https://ark.cn-beijing.volces.com/api/v3',
    provider_code: 'doubao',
    default_models: ['doubao-seed-2-0-pro', 'doubao-seed-1-6'],
  },
  {
    label: '智谱 GLM',
    name: '智谱 BigModel',
    slug: 'zhipu',
    protocol: 'openai',
    base_url: 'https://open.bigmodel.cn/api/paas/v4',
    provider_code: 'zhipu',
    default_models: ['glm-4.5', 'glm-4.5-air'],
  },
  {
    label: 'Kimi',
    name: 'Moonshot Kimi',
    slug: 'kimi',
    protocol: 'openai',
    base_url: 'https://api.moonshot.cn/v1',
    provider_code: 'kimi',
    default_models: ['kimi-k2-0905-preview', 'moonshot-v1-auto'],
  },
  {
    label: '小米 MiMo',
    name: 'Xiaomi MiMo',
    slug: 'mimo',
    protocol: 'openai',
    base_url: 'https://api.xiaomimimo.com/v1',
    provider_code: 'mimo',
    default_models: ['mimo-v2-flash'],
  },
  {
    label: 'OpenRouter',
    name: 'OpenRouter 官方聚合',
    slug: 'openrouter',
    protocol: 'openai',
    base_url: 'https://openrouter.ai/api/v1',
    provider_code: 'openrouter',
    default_models: ['anthropic/claude-sonnet-4', 'openai/gpt-5', 'deepseek/deepseek-chat-v3'],
  },
  {
    label: '阿里云百炼',
    name: '阿里云百炼 (Qwen)',
    slug: 'dashscope',
    protocol: 'openai',
    base_url: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
    provider_code: 'qwen',
    default_models: ['qwen3-coder-plus', 'qwen-plus', 'qwen-max'],
  },
  {
    label: '硅基流动',
    name: 'SiliconFlow 硅基流动',
    slug: 'siliconflow',
    protocol: 'openai',
    base_url: 'https://api.siliconflow.cn/v1',
    provider_code: 'siliconflow',
    default_models: ['deepseek-ai/DeepSeek-V3', 'deepseek-ai/DeepSeek-R1', 'Qwen/Qwen3-Coder-480B-A35B-Instruct'],
  },
  {
    label: '腾讯云混元',
    name: '腾讯云混元 API',
    slug: 'hunyuan',
    protocol: 'openai',
    base_url: 'https://api.hunyuan.cloud.tencent.com/v1',
    provider_code: 'tencent',
    default_models: ['hunyuan-turbos-latest', 'hunyuan-t1-latest'],
  },
  {
    label: 'Groq',
    name: 'Groq 官方高速推理',
    slug: 'groq',
    protocol: 'openai',
    base_url: 'https://api.groq.com/openai/v1',
    provider_code: 'groq',
    default_models: ['llama-3.3-70b-versatile', 'qwen/qwen3-32b'],
  },
  {
    label: 'Ollama 本地',
    name: 'Ollama 本地模型',
    slug: 'ollama',
    protocol: 'openai',
    base_url: 'http://127.0.0.1:11434/v1',
    provider_code: 'ollama',
    default_models: ['qwen3:14b', 'deepseek-r1:14b'],
  },
]

function parseModelsInput(raw: string): string[] {
  const seen = new Set<string>()
  for (const part of raw.split(/[\n,，]+/)) {
    const s = part.trim()
    if (s) seen.add(s)
  }
  return Array.from(seen)
}

export default function ProxyGatewayPage() {
  const [subTab, setSubTab] = useState<SubTab>('overview')
  const [status, setStatus] = useState<GatewayStatusInfo | null>(null)
  const [config, setConfig] = useState<GatewayConfigView | null>(null)
  const [metrics, setMetrics] = useState<GatewayMetricsInfo | null>(null)
  const [channels, setChannels] = useState<ProxyChannel[]>([])
  const [routes, setRoutes] = useState<ProxyRoute[]>([])
  const [vkeys, setVkeys] = useState<ProxyVirtualKey[]>([])
  const [logs, setLogs] = useState<ProxyRequestLog[]>([])

  const [toast, setToast] = useState<{ kind: 'ok' | 'err'; text: string } | null>(null)
  const [copiedKey, setCopiedKey] = useState<string | null>(null)
  const [savingCfg, setSavingCfg] = useState(false)

  // 渠道表单
  const [showChannelForm, setShowChannelForm] = useState(false)
  const [chEditId, setChEditId] = useState<number | null>(null)
  const [chName, setChName] = useState('')
  const [chSlug, setChSlug] = useState('')
  const [chProto, setChProto] = useState<'openai' | 'anthropic' | 'gemini'>('openai')
  const [chBaseUrl, setChBaseUrl] = useState('')
  const [chApiKey, setChApiKey] = useState('')
  const [chClearKey, setChClearKey] = useState(false)
  const [chProvider, setChProvider] = useState('')
  const [chPriority, setChPriority] = useState('100')
  const [chWeight, setChWeight] = useState('1')
  const [chTimeout, setChTimeout] = useState('120')
  const [chModelsText, setChModelsText] = useState('')
  const [pingMap, setPingMap] = useState<Record<number, ChannelPingResult | 'loading'>>({})
  const [balanceMap, setBalanceMap] = useState<Record<number, ChannelBalanceResult | 'loading'>>({})
  const [confirmDelCh, setConfirmDelCh] = useState<number | null>(null)
  const [healthStats, setHealthStats] = useState<ChannelHealthStat[]>([])
  const [agentStatuses, setAgentStatuses] = useState<AgentConfigStatus[]>([])
  const [applyingAgent, setApplyingAgent] = useState(false)

  // Agent 一键接入向导状态
  const [wizardAgent, setWizardAgent] = useState<AgentTarget>('claude_code')
  const [wizardChannelSlug, setWizardChannelSlug] = useState<string>('') // '' = 全局智能路由
  const [wizardModel, setWizardModel] = useState<string>('')
  const [wizardKeyMode, setWizardKeyMode] = useState<string>('auto') // 'auto' | 'passthrough' | `vk:${id}`

  // 路由表单
  const [showRouteForm, setShowRouteForm] = useState(false)
  const [rtEditId, setRtEditId] = useState<number | null>(null)
  const [rtName, setRtName] = useState('')
  const [rtMatchType, setRtMatchType] = useState<'model_glob' | 'model_exact' | 'prefix'>('model_glob')
  const [rtPattern, setRtPattern] = useState('claude-*')
  const [rtTargetId, setRtTargetId] = useState<number>(0)
  const [rtFallbacks, setRtFallbacks] = useState<number[]>([])
  const [rtRewriteModel, setRtRewriteModel] = useState('')
  const [rtPriority, setRtPriority] = useState('100')
  const [rtLbStrategy, setRtLbStrategy] = useState<'failover' | 'weighted'>('failover')

  // 虚拟 Key 表单
  const [showKeyForm, setShowKeyForm] = useState(false)
  const [vkEditId, setVkEditId] = useState<number | null>(null)
  const [vkName, setVkName] = useState('')
  const [vkSource, setVkSource] = useState('proxy')
  const [vkProject, setVkProject] = useState('')
  const [vkRpm, setVkRpm] = useState('')
  const [vkDaily, setVkDaily] = useState('')
  const [vkMonthly, setVkMonthly] = useState('')
  const [vkAction, setVkAction] = useState<'warn' | 'block'>('warn')
  const [vkAllowedModels, setVkAllowedModels] = useState('')
  const [vkAllowedChannels, setVkAllowedChannels] = useState<number[]>([])
  const [newlyCreatedKey, setNewlyCreatedKey] = useState<CreatedVirtualKey | null>(null)

  // 实时流量
  const [logStatusFilter, setLogStatusFilter] = useState<string>('')
  const [logChannelFilter, setLogChannelFilter] = useState<string>('')
  const [autoRefreshLogs, setAutoRefreshLogs] = useState(true)
  const [selectedLog, setSelectedLog] = useState<ProxyRequestLog | null>(null)

  const notify = useCallback((kind: 'ok' | 'err', text: string) => {
    setToast({ kind, text })
    window.setTimeout(() => {
      setToast((cur) => (cur?.text === text ? null : cur))
    }, 3200)
  }, [])

  const loadAll = useCallback(async () => {
    const [st, cfg, met, chs, rts, vks, hst, ast] = await Promise.all([
      gatewayStatus().catch(() => null),
      gatewayGetConfig().catch(() => null),
      gatewayMetrics().catch(() => null),
      gatewayListChannels().catch(() => []),
      gatewayListRoutes().catch(() => []),
      gatewayListVirtualKeys().catch(() => []),
      gatewayChannelHealth(24).catch(() => []),
      agentConfigStatus().catch(() => []),
    ])
    if (st) setStatus(st)
    if (cfg) setConfig(cfg)
    if (met) setMetrics(met)
    setChannels(chs)
    setRoutes(rts)
    setVkeys(vks)
    setHealthStats(hst)
    setAgentStatuses(ast)
  }, [])

  const loadLogs = useCallback(async () => {
    const rows = await gatewayListLogs({
      limit: 120,
      statusFilter: logStatusFilter || undefined,
      channelId: logChannelFilter ? Number(logChannelFilter) : undefined,
    }).catch(() => [])
    setLogs(rows)
  }, [logStatusFilter, logChannelFilter])

  useEffect(() => {
    loadAll()
  }, [loadAll])

  useEffect(() => {
    loadLogs()
  }, [loadLogs])

  useEffect(() => {
    if (!autoRefreshLogs || (subTab !== 'traffic' && subTab !== 'overview')) return
    const timer = window.setInterval(() => {
      loadLogs()
      gatewayMetrics().then(setMetrics).catch(() => {})
    }, 3000)
  return () => window.clearInterval(timer)
  }, [autoRefreshLogs, subTab, loadLogs])

  const baseUrl = status?.base_url || `http://127.0.0.1:${config?.port ?? 8765}`

  async function copyText(key: string, text: string) {
    try {
      await navigator.clipboard.writeText(text)
      setCopiedKey(key)
      window.setTimeout(() => setCopiedKey((c) => (c === key ? null : c)), 1800)
    } catch {
      notify('err', '复制失败，请手动选中复制')
    }
  }

  async function handleSaveConfig(nextCfg?: GatewayConfigView) {
    const target = nextCfg ?? config
    if (!target) return
    setSavingCfg(true)
    try {
      const st = await gatewaySaveConfig(target)
      setStatus(st)
      setConfig(target)
      notify('ok', st.running ? `网关已热重载 (${st.bind_addr}:${st.port})` : '网关配置已保存（已暂停）')
    } catch (e) {
      notify('err', `保存失败: ${String(e)}`)
    } finally {
      setSavingCfg(false)
    }
  }

  async function handleReload() {
    try {
      const st = await gatewayReload()
      setStatus(st)
      notify('ok', `网关已重载 (${st.bind_addr}:${st.port})`)
    } catch (e) {
      notify('err', String(e))
    }
  }

  // --- 渠道操作 ---
  function openNewChannel(preset?: ChannelPreset) {
    setChEditId(null)
    setChName(preset?.name ?? '')
    setChSlug(preset?.slug ?? '')
    setChProto(preset?.protocol ?? 'openai')
    setChBaseUrl(preset?.base_url ?? '')
    setChApiKey('')
    setChClearKey(false)
    setChProvider(preset?.provider_code ?? '')
    setChPriority('100')
    setChWeight('1')
    setChTimeout('120')
    setChModelsText(preset?.default_models?.join(', ') ?? '')
    setShowChannelForm(true)
  }

  function openEditChannel(ch: ProxyChannel) {
    setChEditId(ch.id)
    setChName(ch.name)
    setChSlug(ch.slug)
    setChProto((ch.protocol as 'openai' | 'anthropic' | 'gemini') || 'openai')
    setChBaseUrl(ch.base_url)
    setChApiKey('')
    setChClearKey(false)
    setChProvider(ch.provider_code ?? '')
    setChPriority(String(ch.priority))
    setChWeight(String(ch.weight ?? 1))
    setChTimeout(String(ch.timeout_secs))
    setChModelsText((ch.models ?? []).join(', '))
    setShowChannelForm(true)
  }

  async function handleSaveChannel() {
    try {
      const apiKeyPayload =
        chEditId !== null
          ? chClearKey
            ? ''
            : chApiKey.trim()
              ? chApiKey.trim()
              : null
          : chApiKey.trim() || null
      const parsedModels = parseModelsInput(chModelsText)
      await gatewayUpsertChannel({
        id: chEditId,
        name: chName,
        slug: chSlug,
        protocol: chProto,
        base_url: chBaseUrl,
        api_key: apiKeyPayload,
        provider_code: chProvider || null,
        priority: Number(chPriority) || 100,
        weight: Math.max(1, Number(chWeight) || 1),
        timeout_secs: Number(chTimeout) || 120,
        enabled: true,
        models: parsedModels,
      })
      setShowChannelForm(false)
      await loadAll()
      notify('ok', chEditId ? '渠道已更新' : '上游渠道已添加')
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handlePingChannel(id: number) {
    setPingMap((m) => ({ ...m, [id]: 'loading' }))
    try {
      const res = await gatewayPingChannel(id)
      setPingMap((m) => ({ ...m, [id]: res }))
      if (res.ok && res.models && res.models.length > 0) {
        await loadAll()
      }
    } catch (e) {
      setPingMap((m) => ({
        ...m,
        [id]: { ok: false, status_code: null, latency_ms: 0, message: String(e), models: [] },
      }))
    }
  }

  function supportsOfficialBalance(ch: ProxyChannel): boolean {
    const low = `${ch.base_url} ${ch.provider_code ?? ''} ${ch.slug}`.toLowerCase()
  return (
      low.includes('deepseek') ||
      low.includes('openrouter') ||
      low.includes('siliconflow') ||
      low.includes('moonshot') ||
      low.includes('kimi')
    )
  }

  async function handleCheckBalance(id: number) {
    setBalanceMap((m) => ({ ...m, [id]: 'loading' }))
    try {
      const res = await gatewayCheckBalance(id)
      setBalanceMap((m) => ({ ...m, [id]: res }))
    } catch (e) {
      setBalanceMap((m) => ({
        ...m,
        [id]: {
          ok: false,
          supported: true,
          balance_text: null,
          currency: null,
          message: String(e),
        },
      }))
    }
  }

  function quickCreateRouteFromModel(ch: ProxyChannel, modelId: string) {
    setSubTab('routes')
    setRtEditId(null)
    setRtName(`${ch.name} · ${modelId}`)
    setRtMatchType('model_exact')
    setRtPattern(modelId)
    setRtTargetId(ch.id)
    setRtFallbacks([])
    setRtRewriteModel('')
    setRtPriority('100')
    setShowRouteForm(true)
  }

  function applyRouteTemplate(kind: 'claude_to_openai' | 'to_gemini' | 'catch_all') {
    if (kind === 'to_gemini') {
      const gemCh = channels.find((c) => c.enabled && c.protocol === 'gemini')
      if (!gemCh) {
        notify('err', '请先在「上游渠道」中添加并启用 Google Gemini 渠道')
        return
      }
      setRtEditId(null)
      setRtName(`通用 Agent → ${gemCh.name}`)
      setRtMatchType('model_glob')
      setRtPattern('gemini-*')
      setRtTargetId(gemCh.id)
      setRtFallbacks([])
      setRtRewriteModel(gemCh.models?.[0] || 'gemini-2.5-flash')
      setRtPriority('40')
      setRtLbStrategy('failover')
      setShowRouteForm(true)
      return
    }
    const firstOpenAi = channels.find((c) => c.enabled && c.protocol === 'openai') ?? channels[0]
    if (!firstOpenAi) {
      notify('err', '请先在「上游渠道」中添加至少一个渠道')
      return
    }
    setRtEditId(null)
    if (kind === 'claude_to_openai') {
      const defaultModel = firstOpenAi.models?.[0] || 'deepseek-chat'
      setRtName(`Claude Code → ${firstOpenAi.name}`)
      setRtMatchType('model_glob')
      setRtPattern('claude-*')
      setRtTargetId(firstOpenAi.id)
      setRtFallbacks([])
      setRtRewriteModel(defaultModel)
      setRtPriority('50')
      setRtLbStrategy('failover')
    } else {
      setRtName(`默认兜底 → ${firstOpenAi.name}`)
      setRtMatchType('model_glob')
      setRtPattern('*')
      setRtTargetId(firstOpenAi.id)
      setRtFallbacks([])
      setRtRewriteModel('')
      setRtPriority('999')
      setRtLbStrategy('failover')
    }
    setShowRouteForm(true)
  }

  async function handleToggleChannel(ch: ProxyChannel) {
    try {
      await gatewayUpsertChannel({
        id: ch.id,
        name: ch.name,
        slug: ch.slug,
        protocol: ch.protocol,
        base_url: ch.base_url,
        api_key: null,
        provider_code: ch.provider_code,
        priority: ch.priority,
        timeout_secs: ch.timeout_secs,
        enabled: !ch.enabled,
      })
      await loadAll()
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handleDeleteChannel(id: number) {
    try {
      await gatewayDeleteChannel(id)
      setConfirmDelCh(null)
      await loadAll()
      notify('ok', '渠道已删除')
    } catch (e) {
      notify('err', String(e))
    }
  }

  // --- 路由操作 ---
  function openNewRoute() {
    setRtEditId(null)
    setRtName('')
    setRtMatchType('model_glob')
    setRtPattern('claude-*')
    setRtTargetId(channels[0]?.id ?? 0)
    setRtFallbacks([])
    setRtRewriteModel('')
    setRtPriority('100')
    setRtLbStrategy('failover')
    setShowRouteForm(true)
  }

  function openEditRoute(r: ProxyRoute) {
    setRtEditId(r.id)
    setRtName(r.name)
    setRtMatchType((r.match_type as 'model_glob' | 'model_exact' | 'prefix') || 'model_glob')
    setRtPattern(r.match_pattern)
    setRtTargetId(r.target_channel_id)
    setRtFallbacks(r.fallback_channel_ids)
    setRtRewriteModel(r.rewrite_model ?? '')
    setRtPriority(String(r.priority))
    setRtLbStrategy(r.lb_strategy === 'weighted' ? 'weighted' : 'failover')
    setShowRouteForm(true)
  }

  async function handleSaveRoute() {
    if (!rtTargetId) {
      notify('err', '请先创建并选择一个目标上游渠道')
      return
    }
    try {
      await gatewayUpsertRoute({
        id: rtEditId,
        name: rtName,
        match_type: rtMatchType,
        match_pattern: rtPattern,
        target_channel_id: rtTargetId,
        fallback_channel_ids: rtFallbacks.filter((id) => id !== rtTargetId),
        rewrite_model: rtRewriteModel.trim() || null,
        priority: Number(rtPriority) || 100,
        enabled: true,
        lb_strategy: rtLbStrategy,
      })
      setShowRouteForm(false)
      await loadAll()
      notify('ok', rtEditId ? '路由规则已更新' : '路由规则已添加')
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handleDeleteRoute(id: number) {
    try {
      await gatewayDeleteRoute(id)
      await loadAll()
      notify('ok', '路由规则已删除')
    } catch (e) {
      notify('err', String(e))
    }
  }

  // --- 虚拟 Key 操作 ---
  function openNewVKey() {
    setVkEditId(null)
    setVkName('')
    setVkSource('proxy')
    setVkProject('')
    setVkRpm('')
    setVkDaily('')
    setVkMonthly('')
    setVkAction('warn')
    setVkAllowedModels('')
    setVkAllowedChannels([])
    setShowKeyForm(true)
  }

  function openEditVKey(vk: ProxyVirtualKey) {
    setVkEditId(vk.id)
    setVkName(vk.name)
    setVkSource(vk.source_tag || 'proxy')
    setVkProject(vk.project ?? '')
    setVkRpm(vk.rpm_limit != null ? String(vk.rpm_limit) : '')
    setVkDaily(vk.daily_budget_usd != null ? String(vk.daily_budget_usd) : '')
    setVkMonthly(vk.monthly_budget_usd != null ? String(vk.monthly_budget_usd) : '')
    setVkAction((vk.budget_action === 'block' ? 'block' : 'warn') as 'warn' | 'block')
    setVkAllowedModels((vk.allowed_models ?? []).join(', '))
    setVkAllowedChannels(vk.allowed_channel_ids ?? [])
    setShowKeyForm(true)
  }

  async function handleSaveVKey() {
    try {
      const allowedList = parseModelsInput(vkAllowedModels)
      if (vkEditId !== null) {
        const existing = vkeys.find((v) => v.id === vkEditId)
        await gatewayUpdateVirtualKey({
          id: vkEditId,
          name: vkName,
          source_tag: vkSource || 'proxy',
          project: vkProject.trim() || null,
          enabled: existing ? existing.enabled : true,
          rpm_limit: vkRpm ? Number(vkRpm) : null,
          daily_budget_usd: vkDaily ? Number(vkDaily) : null,
          monthly_budget_usd: vkMonthly ? Number(vkMonthly) : null,
          budget_action: vkAction,
          allowed_models: allowedList,
          allowed_channel_ids: vkAllowedChannels,
        })
        setShowKeyForm(false)
        setVkEditId(null)
        await loadAll()
        notify('ok', '虚拟 Key 策略已更新')
      } else {
        const created = await gatewayCreateVirtualKey({
          name: vkName,
          source_tag: vkSource || 'proxy',
          project: vkProject.trim() || null,
          enabled: true,
          rpm_limit: vkRpm ? Number(vkRpm) : null,
          daily_budget_usd: vkDaily ? Number(vkDaily) : null,
          monthly_budget_usd: vkMonthly ? Number(vkMonthly) : null,
          budget_action: vkAction,
          allowed_models: allowedList,
          allowed_channel_ids: vkAllowedChannels,
        })
        setNewlyCreatedKey(created)
        setShowKeyForm(false)
        setVkName('')
        setVkProject('')
        setVkRpm('')
        setVkDaily('')
        setVkMonthly('')
        setVkAllowedModels('')
        setVkAllowedChannels([])
        await loadAll()
        notify('ok', '虚拟 Key 已签发，请立即复制保存')
      }
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handleToggleVKey(vk: ProxyVirtualKey) {
    try {
      await gatewayUpdateVirtualKey({
        id: vk.id,
        name: vk.name,
        source_tag: vk.source_tag,
        project: vk.project,
        enabled: !vk.enabled,
        rpm_limit: vk.rpm_limit,
        daily_budget_usd: vk.daily_budget_usd,
        monthly_budget_usd: vk.monthly_budget_usd,
        budget_action: vk.budget_action,
      })
      await loadAll()
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handleDeleteVKey(id: number) {
    try {
      await gatewayDeleteVirtualKey(id)
      await loadAll()
      notify('ok', '虚拟 Key 已吊销')
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function openLogDetail(row: ProxyRequestLog) {
    const detail = await gatewayGetLogDetail(row.id).catch(() => row)
    setSelectedLog(detail ?? row)
  }

  const channelNameById = useMemo(() => {
    const m = new Map<number, ProxyChannel>()
    for (const c of channels) m.set(c.id, c)
    return m
  }, [channels])

  const successRate = useMemo(() => {
    if (!metrics || metrics.total_requests_24h === 0) return '—'
    return `${((metrics.success_requests_24h / metrics.total_requests_24h) * 100).toFixed(1)}%`
  }, [metrics])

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
    }
    return Array.from(set)
  }, [channels, routes, wizardChannelSlug])

  const effectiveWizardBase = wizardChannelSlug
    ? `${baseUrl}/p/${wizardChannelSlug}`
    : baseUrl
  const effectiveWizardOpenAiBase = `${effectiveWizardBase}/v1`
  const effectiveWizardModel =
    wizardModel.trim() || availableModels[0] || 'deepseek-chat'
  const effectiveWizardKey = useMemo(() => {
    if (wizardKeyMode === 'passthrough') {
      return 'sk-你的上游官方API-Key'
    }
    if (wizardKeyMode === 'auto') {
      if (newlyCreatedKey?.plain_key) return newlyCreatedKey.plain_key
      if (vkeys.length > 0) return `${vkeys[0].key_prefix}...(替换为你保存的完整虚拟Key)`
      return 'sk-tut-你的本地虚拟Key或上游Key'
    }
    const id = Number(wizardKeyMode.replace('vk:', ''))
    if (newlyCreatedKey && newlyCreatedKey.key.id === id) {
      return newlyCreatedKey.plain_key
    }
    const found = vkeys.find((v) => v.id === id)
    return found
      ? `${found.key_prefix}...(替换为你保存的完整虚拟Key)`
      : 'sk-tut-你的本地虚拟Key'
  }, [wizardKeyMode, newlyCreatedKey, vkeys])

  const wizardSnippet = useMemo(() => {
    switch (wizardAgent) {
      case 'claude_code':
        return {
          title: 'Claude Code 接入（支持直接跨协议调用 OpenAI / DeepSeek / 智谱 / 百炼）',
          tip: '若上游是 OpenAI 兼容渠道，建议在「路由与互转」中一键添加「Claude Code → OpenAI 渠道」规则并填写目标模型名，网关会自动完成 Anthropic ↔ OpenAI 双向流式转换。',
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

  const canAutoWriteAgent =
    wizardAgent === 'claude_code' ||
    wizardAgent === 'codex' ||
    wizardAgent === 'opencode' ||
    wizardAgent === 'hermes'

  async function handleApplyAgentConfig() {
    if (!canAutoWriteAgent) return
    setApplyingAgent(true)
    try {
      const res = await agentApplyConfig({
        target: wizardAgent,
        base_url: effectiveWizardBase,
        api_key: effectiveWizardKey,
        model: effectiveWizardModel,
      })
      await loadAll()
      notify('ok', res.message)
    } catch (e) {
      notify('err', String(e))
    } finally {
      setApplyingAgent(false)
    }
  }

  async function handleRollbackAgentConfig() {
    if (!canAutoWriteAgent) return
    setApplyingAgent(true)
    try {
      const msg = await agentRollbackConfig(wizardAgent)
      await loadAll()
      notify('ok', msg)
    } catch (e) {
      notify('err', String(e))
    } finally {
      setApplyingAgent(false)
    }
  }

  return (
    <div className="page-wrap">
      {toast && (
        <div className={`toast-float ${toast.kind === 'err' ? 'toast-err' : 'toast-ok'}`}>
          {toast.kind === 'ok' ? <CheckCircle2 size={15} /> : <AlertTriangle size={15} />}
          <span>{toast.text}</span>
        </div>
      )}

      {/* 顶部标题与状态横幅 */}
      <div className="page-head">
        <div>
          <h1 className="page-title" style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <Network size={22} strokeWidth={2} />
            <span>反向代理网关</span>
            <span className={`gw-pill ${status?.running ? 'gw-pill-ok' : 'gw-pill-warn'}`}>
              <span className="gw-dot" />
              {status?.running ? `运行中 · ${status.bind_addr}:${status.port}` : '已暂停'}
            </span>
          </h1>
          <p className="muted" style={{ marginTop: 4, fontSize: 13 }}>
            多渠道统一入口 · OpenAI / Anthropic / Gemini 原生采集 · OpenAI ↔ Anthropic 双向互转 · 故障切换与预算风控
          </p>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <button
            className="btn-ghost"
            onClick={() => copyText('gw-url', baseUrl)}
            title="复制网关基础地址"
          >
            {copiedKey === 'gw-url' ? <Check size={14} /> : <Copy size={14} />}
            <span className="mono">{baseUrl}</span>
          </button>
          <button className="btn-ghost" onClick={handleReload} title="热重载网关">
            <RefreshCw size={14} />
            <span>重载</span>
          </button>
          {config && (
            <button
              className={config.enabled ? 'btn-ghost' : 'btn-primary'}
              disabled={savingCfg}
              onClick={() => handleSaveConfig({ ...config, enabled: !config.enabled })}
            >
              {config.enabled ? <Square size={14} /> : <Play size={14} />}
              <span>{config.enabled ? '暂停网关' : '启动网关'}</span>
            </button>
          )}
        </div>
      </div>

      {/* 子标签页 */}
      <div className="seg-bar" style={{ marginBottom: 16 }}>
        {(
          [
            ['overview', '网关总览', <Zap size={14} key="o" />],
            ['channels', `上游渠道 (${channels.length})`, <Server size={14} key="c" />],
            ['routes', `路由与互转 (${routes.length})`, <Route size={14} key="r" />],
            ['keys', `虚拟 Key (${vkeys.length})`, <KeyRound size={14} key="k" />],
            ['traffic', `实时流量 (${logs.length})`, <Activity size={14} key="t" />],
          ] as const
        ).map(([k, label, ico]) => (
          <button
            key={k}
            className={`seg-btn ${subTab === k ? 'active' : ''}`}
            onClick={() => setSubTab(k)}
          >
            {ico}
            <span>{label}</span>
          </button>
        ))}
      </div>

      {/* ============================================================
          TAB 1: 网关总览
         ============================================================ */}
      {subTab === 'overview' && (
        <div className="gw-stack">
          {/* 24h KPI */}
          <div className="gw-kpi-grid">
            <div className="card gw-kpi">
              <div className="muted" style={{ fontSize: 12 }}>近 24 小时请求 / 成功率</div>
              <div className="gw-kpi-val tabular-nums">
                {fmtTokens(metrics?.total_requests_24h ?? 0)}
                <span className="gw-kpi-sub">{successRate}</span>
              </div>
              <div className="muted" style={{ fontSize: 12 }}>
                成功 {metrics?.success_requests_24h ?? 0} · 异常 {metrics?.error_requests_24h ?? 0}
              </div>
            </div>
            <div className="card gw-kpi">
              <div className="muted" style={{ fontSize: 12 }}>平均首字延迟 (TTFT)</div>
              <div className="gw-kpi-val tabular-nums">
                {metrics?.avg_ttft_ms_24h != null ? `${Math.round(metrics.avg_ttft_ms_24h)} ms` : '—'}
              </div>
              <div className="muted" style={{ fontSize: 12 }}>
                平均总耗时 {metrics?.avg_total_ms_24h != null ? `${Math.round(metrics.avg_total_ms_24h)} ms` : '—'}
              </div>
            </div>
            <div className="card gw-kpi">
              <div className="muted" style={{ fontSize: 12 }}>24h 代理 Token 吞吐</div>
              <div className="gw-kpi-val tabular-nums">
                {fmtTokens(metrics?.total_tokens_24h ?? 0)}
              </div>
              <div className="muted" style={{ fontSize: 12 }}>已自动写入主账本与看板</div>
            </div>
            <div className="card gw-kpi">
              <div className="muted" style={{ fontSize: 12 }}>24h 代理估算费用</div>
              <div className="gw-kpi-val tabular-nums">
                ${(metrics?.total_cost_usd_24h ?? 0).toFixed(4)}
              </div>
              <div className="muted" style={{ fontSize: 12 }}>按本地价格库实时估算</div>
            </div>
          </div>

          {/* 网关运行配置 */}
          {config && (
            <div className="card">
              <div className="card-head">
                <div>
                  <h3>监听与风控设置</h3>
                  <p className="muted" style={{ fontSize: 12 }}>
                    修改端口或绑定地址后点击「保存并热重载」立即生效，无需重启应用
                  </p>
                </div>
                <button
                  className="btn-primary"
                  disabled={savingCfg}
                  onClick={() => handleSaveConfig()}
                >
                  {savingCfg ? '保存中...' : '保存并热重载'}
                </button>
              </div>

              <div className="gw-form-grid">
                <label className="gw-field">
                  <span>监听端口</span>
                  <input
                    type="number"
                    min={1024}
                    max={65535}
                    value={config.port}
                    onChange={(e) => setConfig({ ...config, port: Number(e.target.value) || 8765 })}
                  />
                </label>

                <label className="gw-field">
                  <span>监听范围（网络边界）</span>
                  <select
                    value={config.bind_addr}
                    onChange={(e) => setConfig({ ...config, bind_addr: e.target.value })}
                  >
                    <option value="127.0.0.1">仅本机回环 (127.0.0.1 · 支持免 Key 透传)</option>
                    <option value="0.0.0.0">局域网共享 (0.0.0.0 · 强制虚拟 Key 鉴权)</option>
                  </select>
                </label>

                <label className="gw-field">
                  <span>全局 RPM 限流 (0 = 不限)</span>
                  <input
                    type="number"
                    min={0}
                    value={config.global_rpm}
                    onChange={(e) =>
                      setConfig({ ...config, global_rpm: Math.max(0, Number(e.target.value) || 0) })
                    }
                  />
                </label>

                <label className="gw-field">
                  <span>全局超预算动作</span>
                  <select
                    value={config.budget_action}
                    onChange={(e) => setConfig({ ...config, budget_action: e.target.value })}
                  >
                    <option value="warn">仅告警放行 (warn)</option>
                    <option value="block">触发熔断拦截返回 429 (block)</option>
                  </select>
                </label>

                <label className="gw-field">
                  <span>日志保留天数</span>
                  <input
                    type="number"
                    min={1}
                    max={365}
                    value={config.log_retention_days}
                    onChange={(e) =>
                      setConfig({
                        ...config,
                        log_retention_days: Math.max(1, Number(e.target.value) || 7),
                      })
                    }
                  />
                </label>

                <label className="gw-field gw-checkbox-field">
                  <input
                    type="checkbox"
                    checked={config.capture_payload}
                    onChange={(e) => setConfig({ ...config, capture_payload: e.target.checked })}
                  />
                  <div>
                    <div style={{ fontWeight: 500 }}>开启请求/响应正文抓包（可选调试）</div>
                    <div className="muted" style={{ fontSize: 12 }}>
                      默认关闭仅存元数据；开启后自动脱敏请求头并按保留天数清理
                    </div>
                  </div>
                </label>
              </div>

              {config.bind_addr === '0.0.0.0' && (
                <div className="gw-alert-banner">
                  <ShieldAlert size={16} />
                  <span>
                    已启用局域网共享（0.0.0.0）：所有外部请求均<strong>必须</strong>携带在「虚拟 Key」页签发的
                    <code>sk-tut-...</code> 令牌，匿名或原始上游 Key 请求将被自动拦截 (HTTP 401)。
                  </span>
                </div>
              )}
            </div>
          )}

          {/* Agent 一键接入向导 */}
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
              <button
                className="btn-primary"
                onClick={() => copyText('wizard-snip', wizardSnippet.code)}
              >
                {copiedKey === 'wizard-snip' ? <Check size={14} /> : <Copy size={14} />}
                <span>{copiedKey === 'wizard-snip' ? '已复制配置' : '复制配置'}</span>
              </button>
            </div>

            <div className="gw-preset-row" style={{ marginBottom: 12 }}>
              {(
                [
                  ['claude_code', 'Claude Code'],
                  ['codex', 'Codex CLI'],
                  ['opencode', 'OpenCode / MiMo'],
                  ['cursor_cline', 'Cursor / Cline / Roo'],
                  ['hermes', 'Hermes Agent'],
                  ['python', 'Python SDK'],
                  ['mcp', '只读 MCP (/mcp)'],
                ] as const
              ).map(([id, label]) => (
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
                  {availableModels.map((m) => (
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
              <p className="muted" style={{ fontSize: 12, margin: 0, flex: 1 }}>
                {wizardSnippet.tip}
              </p>
              {canAutoWriteAgent && (
                <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <button
                    className="btn-primary"
                    disabled={applyingAgent}
                    onClick={handleApplyAgentConfig}
                    title={
                      currentAgentStatus
                        ? `写入 ${currentAgentStatus.path}（写入前自动生成 .tut-backup 备份）`
                        : '自动备份并写入配置文件'
                    }
                  >
                    <Upload size={13} />
                    <span>{applyingAgent ? '写入中...' : '一键备份并写入配置'}</span>
                  </button>
                  {currentAgentStatus?.has_backup && (
                    <button
                      className="btn-ghost"
                      disabled={applyingAgent}
                      onClick={handleRollbackAgentConfig}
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

          {/* 渠道性能体检面板（速度 × 稳定性 × 价格） */}
          <div className="card">
            <div className="card-head">
              <div>
                <h3>渠道性能体检（近 24h · 速度 × 稳定性 × 价格）</h3>
                <p className="muted" style={{ fontSize: 12 }}>
                  横向对比各上游渠道的首字延迟 (TTFT)、成功率、Failover 次数与百万 Token 均价，辅助优化路由与权重
                </p>
              </div>
              <button
                className="btn-ghost"
                onClick={() => gatewayChannelHealth(24).then(setHealthStats).catch(() => {})}
              >
                <RefreshCw size={13} />
                <span>刷新体检</span>
              </button>
            </div>
            {healthStats.length === 0 ? (
              <div className="muted" style={{ fontSize: 12, padding: '8px 0' }}>
                近 24 小时暂无代理流量；通过网关发起几次调用后这里将自动生成各渠道性能对比。
              </div>
            ) : (
              <div style={{ overflowX: 'auto' }}>
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>上游渠道</th>
                      <th>请求数</th>
                      <th>成功率</th>
                      <th>平均 TTFT</th>
                      <th>平均总耗时</th>
                      <th>Failover</th>
                      <th>吞吐 Token</th>
                      <th>估算费用</th>
                      <th>均价 / 1M</th>
                    </tr>
                  </thead>
                  <tbody>
                    {healthStats.map((row) => (
                      <tr key={`${row.channel_id ?? 'x'}-${row.channel_name}`}>
                        <td><strong>{row.channel_name}</strong></td>
                        <td className="mono tabular-nums">{row.total_requests}</td>
                        <td
                          className="mono tabular-nums"
                          style={{
                            color:
                              row.success_rate >= 98
                                ? 'var(--ok, #10b981)'
                                : row.success_rate >= 90
                                  ? 'var(--warn, #f59e0b)'
                                  : 'var(--danger, #ef4444)',
                          }}
                        >
                          {row.success_rate.toFixed(1)}%
                        </td>
                        <td className="mono tabular-nums">
                          {row.avg_ttft_ms != null ? `${Math.round(row.avg_ttft_ms)} ms` : '—'}
                        </td>
                        <td className="mono tabular-nums">
                          {row.avg_total_ms != null ? `${Math.round(row.avg_total_ms)} ms` : '—'}
                        </td>
                        <td className="mono tabular-nums">{row.failover_count}</td>
                        <td className="mono tabular-nums">{fmtTokens(row.total_tokens)}</td>
                        <td className="mono tabular-nums">${row.total_cost_usd.toFixed(4)}</td>
                        <td className="mono tabular-nums">
                          {row.cost_per_mtok_usd != null ? `$${row.cost_per_mtok_usd.toFixed(3)}` : '—'}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        </div>
      )}

      {/* ============================================================
          TAB 2: 上游渠道
         ============================================================ */}
      {subTab === 'channels' && (
        <div className="gw-stack">
          <div className="card">
            <div className="card-head">
              <div>
                <h3>上游渠道池</h3>
                <p className="muted" style={{ fontSize: 12 }}>
                  支持加密托管 API Key（AES-256-GCM 本地加密），也可留空 Key 作为纯透明透传渠道
                </p>
              </div>
              <button className="btn-primary" onClick={() => openNewChannel()}>
                <Plus size={14} />
                <span>新建渠道</span>
              </button>
            </div>

            <div className="gw-preset-row">
              <span className="muted" style={{ fontSize: 12 }}>一键套用预设：</span>
              {CHANNEL_PRESETS.map((p) => (
                <button
                  key={p.slug}
                  className="btn-chip"
                  onClick={() => openNewChannel(p)}
                >
                  + {p.label}
                </button>
              ))}
            </div>

            {showChannelForm && (
              <div className="gw-inline-panel">
                <div className="card-head" style={{ marginBottom: 12 }}>
                  <h4>{chEditId ? '编辑上游渠道' : '添加上游渠道'}</h4>
                  <button className="btn-ghost" onClick={() => setShowChannelForm(false)}>
                    <X size={14} />
                  </button>
                </div>
                <div className="gw-form-grid">
                  <label className="gw-field">
                    <span>渠道名称 *</span>
                    <input
                      placeholder="例如 DeepSeek 官方"
                      value={chName}
                      onChange={(e) => setChName(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>路径前缀 Slug *（用于 /p/&lt;slug&gt;）</span>
                    <input
                      placeholder="例如 deepseek"
                      value={chSlug}
                      onChange={(e) => setChSlug(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>上游协议</span>
                    <select
                      value={chProto}
                      onChange={(e) =>
                        setChProto(e.target.value as 'openai' | 'anthropic' | 'gemini')
                      }
                    >
                      <option value="openai">OpenAI 兼容 (/v1/chat/completions)</option>
                      <option value="anthropic">Anthropic 原生 (/v1/messages)</option>
                      <option value="gemini">Google Gemini (/v1beta/models)</option>
                    </select>
                  </label>
                  <label className="gw-field">
                    <span>Base URL *</span>
                    <input
                      placeholder="https://api.deepseek.com"
                      value={chBaseUrl}
                      onChange={(e) => setChBaseUrl(e.target.value)}
                    />
                  </label>
                  <label className="gw-field" style={{ gridColumn: '1 / -1' }}>
                    <span>
                      上游 API Key 池（可选；留空 = 透传客户端 Key；支持<strong>每行一把 Key</strong> 自动轮询 &amp; 429 自动换 Key）
                    </span>
                    <textarea
                      rows={2}
                      placeholder={
                        chEditId
                          ? '留空保持原 Key 不变；输入一把或多把 Key（每行一把）将覆盖原密钥池'
                          : 'sk-key1\nsk-key2（可填多行，遇 429 自动轮换下一把 Key）'
                      }
                      value={chApiKey}
                      onChange={(e) => {
                        setChApiKey(e.target.value)
                        if (e.target.value) setChClearKey(false)
                      }}
                      style={{ fontFamily: 'var(--font-mono)', fontSize: 12 }}
                    />
                  </label>
                  <label className="gw-field">
                    <span>归因厂商代码（可选）</span>
                    <input
                      placeholder="deepseek / anthropic / openai / doubao"
                      value={chProvider}
                      onChange={(e) => setChProvider(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>优先级（越小越优先）</span>
                    <input
                      type="number"
                      value={chPriority}
                      onChange={(e) => setChPriority(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>负载权重（加权分流用，默认 1）</span>
                    <input
                      type="number"
                      min={1}
                      max={100}
                      value={chWeight}
                      onChange={(e) => setChWeight(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>超时时间（秒）</span>
                    <input
                      type="number"
                      min={5}
                      max={600}
                      value={chTimeout}
                      onChange={(e) => setChTimeout(e.target.value)}
                    />
                  </label>
                  <label className="gw-field" style={{ gridColumn: '1 / -1' }}>
                    <span>
                      对外暴露的模型列表（可选，逗号分隔；点击「测速」时也会自动从上游 /models 拉取更新）
                    </span>
                    <input
                      placeholder="例如 deepseek-chat, deepseek-reasoner"
                      value={chModelsText}
                      onChange={(e) => setChModelsText(e.target.value)}
                    />
                  </label>
                </div>
                {chEditId && (
                  <label style={{ display: 'inline-flex', alignItems: 'center', gap: 6, marginTop: 10, fontSize: 12 }}>
                    <input
                      type="checkbox"
                      checked={chClearKey}
                      onChange={(e) => setChClearKey(e.target.checked)}
                    />
                    <span>清空已托管的上游 API Key（改回透传客户端自带 Key）</span>
                  </label>
                )}
                <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 14 }}>
                  <button className="btn-ghost" onClick={() => setShowChannelForm(false)}>
                    取消
                  </button>
                  <button className="btn-primary" onClick={handleSaveChannel}>
                    保存渠道
                  </button>
                </div>
              </div>
            )}

            {channels.length === 0 ? (
              <div className="gw-empty">
                <Server size={28} strokeWidth={1.5} />
                <p>暂未配置自定义上游渠道（当前自动回退至设置页的全局默认上游）</p>
                <p className="muted" style={{ fontSize: 12 }}>
                  点击上方预设即可 1 秒添加 DeepSeek / Anthropic / OpenAI / Gemini / 豆包等渠道
                </p>
              </div>
            ) : (
              <div className="gw-card-list">
                {channels.map((ch) => {
                  const ping = pingMap[ch.id]
                  const bal = balanceMap[ch.id]
                  const canBalance = ch.has_api_key && supportsOfficialBalance(ch)
  return (
                    <div key={ch.id} className={`gw-item-card ${!ch.enabled ? 'is-disabled' : ''}`}>
                      <div className="gw-item-main">
                        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                          <strong>{ch.name}</strong>
                          <span className={`gw-proto-badge proto-${ch.protocol}`}>
                            {ch.protocol.toUpperCase()}
                          </span>
                          <code className="gw-slug">/p/{ch.slug}</code>
                          {ch.has_api_key ? (
                            <span className="gw-key-badge hosted">
                              <ShieldCheck size={12} /> 加密托管 {ch.key_hint}
                            </span>
                          ) : (
                            <span className="gw-key-badge passthrough">透传模式</span>
                          )}
                        </div>
                        <div className="muted mono" style={{ fontSize: 12, marginTop: 4 }}>
                          {ch.base_url} · 超时 {ch.timeout_secs}s · 优先级 {ch.priority} · 权重 {ch.weight ?? 1}
                        </div>
                        {ping && ping !== 'loading' && (
                          <div
                            style={{
                              fontSize: 12,
                              marginTop: 6,
                              color: ping.ok ? 'var(--ok, #10b981)' : 'var(--danger, #ef4444)',
                            }}
                          >
                            {ping.ok ? '● 连通正常' : '● 连通异常'} ({ping.latency_ms} ms) — {ping.message}
                          </div>
                        )}
                        {bal && bal !== 'loading' && (
                          <div
                            style={{
                              fontSize: 12,
                              marginTop: 4,
                              color: bal.ok ? 'var(--accent-fg, #6366f1)' : 'var(--danger, #ef4444)',
                            }}
                          >
                            {bal.ok ? `💰 ${bal.message}` : `⚠ ${bal.message}`}
                          </div>
                        )}
                        {ch.models && ch.models.length > 0 && (
                          <div
                            style={{
                              display: 'flex',
                              alignItems: 'center',
                              gap: 6,
                              flexWrap: 'wrap',
                              marginTop: 8,
                            }}
                          >
                            <span className="muted" style={{ fontSize: 11 }}>
                              模型 ({ch.models.length})：
                            </span>
                            {ch.models.slice(0, 8).map((m) => (
                              <button
                                key={m}
                                className="btn-chip"
                                style={{ fontSize: 11, padding: '2px 7px' }}
                                title="点击复制模型名；Shift+点击快速为其新建路由"
                                onClick={(e) => {
                                  if (e.shiftKey) {
                                    quickCreateRouteFromModel(ch, m)
                                  } else {
                                    copyText(`m-${ch.id}-${m}`, m)
                                    notify('ok', `已复制模型名: ${m}（Shift+点击可快速建路由）`)
                                  }
                                }}
                              >
                                <span className="mono">{m}</span>
                              </button>
                            ))}
                            {ch.models.length > 8 && (
                              <span className="muted" style={{ fontSize: 11 }}>
                                +{ch.models.length - 8} 个已聚合至 /v1/models
                              </span>
                            )}
                          </div>
                        )}
                      </div>

                      <div className="gw-item-actions">
                        <button
                          className="btn-ghost"
                          disabled={ping === 'loading'}
                          onClick={() => handlePingChannel(ch.id)}
                          title="测试上游连通性并自动拉取 /models 列表"
                        >
                          <Wifi size={13} />
                          <span>{ping === 'loading' ? '检测中...' : '测速 / 拉模型'}</span>
                        </button>
                        {canBalance && (
                          <button
                            className="btn-ghost"
                            disabled={bal === 'loading'}
                            onClick={() => handleCheckBalance(ch.id)}
                            title="查询该上游官方账户剩余余额"
                          >
                            <Wallet size={13} />
                            <span>{bal === 'loading' ? '查询中...' : '查余额'}</span>
                          </button>
                        )}
                        <button className="btn-ghost" onClick={() => handleToggleChannel(ch)}>
                          {ch.enabled ? '禁用' : '启用'}
                        </button>
                        <button className="btn-ghost" onClick={() => openEditChannel(ch)}>
                          编辑
                        </button>
                        {confirmDelCh === ch.id ? (
                          <button
                            className="btn-danger"
                            onClick={() => handleDeleteChannel(ch.id)}
                          >
                            确认删除
                          </button>
                        ) : (
                          <button
                            className="btn-ghost"
                            onClick={() => setConfirmDelCh(ch.id)}
                            title="删除渠道"
                          >
                            <Trash2 size={13} />
                          </button>
                        )}
                      </div>
                    </div>
                  )
                })}
              </div>
            )}
          </div>
        </div>
      )}

      {/* ============================================================
          TAB 3: 路由与协议互转
         ============================================================ */}
      {subTab === 'routes' && (
        <div className="gw-stack">
          <div className="card">
            <div className="card-head">
              <div>
                <h3>路由规则、模型映射与主备 Failover</h3>
                <p className="muted" style={{ fontSize: 12 }}>
                  按优先级顺序匹配；当客户端协议与目标渠道协议不同（OpenAI ↔ Anthropic）时自动触发无感双向转换
                </p>
              </div>
              <button className="btn-primary" onClick={openNewRoute}>
                <Plus size={14} />
                <span>新建路由</span>
              </button>
            </div>

            <div className="gw-preset-row">
              <span className="muted" style={{ fontSize: 12, display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                <Sparkles size={12} /> 常用场景模板：
              </span>
              <button
                className="btn-chip"
                onClick={() => applyRouteTemplate('claude_to_openai')}
              >
                + Claude Code → OpenAI/国产渠道（自动跨协议）
              </button>
              <button
                className="btn-chip"
                onClick={() => applyRouteTemplate('to_gemini')}
              >
                + 通用 Agent → Gemini 渠道（OpenAI/Anthropic 自动转 Gemini）
              </button>
              <button
                className="btn-chip"
                onClick={() => applyRouteTemplate('catch_all')}
              >
                + 全模型默认兜底路由 (*)
              </button>
            </div>

            {showRouteForm && (
              <div className="gw-inline-panel">
                <div className="card-head" style={{ marginBottom: 12 }}>
                  <h4>{rtEditId ? '编辑路由规则' : '新建路由规则'}</h4>
                  <button className="btn-ghost" onClick={() => setShowRouteForm(false)}>
                    <X size={14} />
                  </button>
                </div>
                <div className="gw-form-grid">
                  <label className="gw-field">
                    <span>规则名称 *</span>
                    <input
                      placeholder="例如 Claude Code 转 DeepSeek"
                      value={rtName}
                      onChange={(e) => setRtName(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>匹配方式</span>
                    <select
                      value={rtMatchType}
                      onChange={(e) =>
                        setRtMatchType(e.target.value as 'model_glob' | 'model_exact' | 'prefix')
                      }
                    >
                      <option value="model_glob">模型通配符 (如 claude-* / deepseek-*)</option>
                      <option value="model_exact">模型精确匹配</option>
                      <option value="prefix">路径前缀匹配 (如 /fast)</option>
                    </select>
                  </label>
                  <label className="gw-field">
                    <span>匹配表达式 *</span>
                    <input
                      placeholder="claude-*"
                      value={rtPattern}
                      onChange={(e) => setRtPattern(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>主目标渠道 *</span>
                    <select
                      value={rtTargetId}
                      onChange={(e) => setRtTargetId(Number(e.target.value))}
                    >
                      <option value={0}>-- 请选择渠道 --</option>
                      {channels.map((c) => (
                        <option key={c.id} value={c.id}>
                          {c.name} ({c.protocol.toUpperCase()})
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="gw-field">
                    <span>模型名重写（可选，留空原样透传）</span>
                    <input
                      placeholder="例如 deepseek-chat"
                      value={rtRewriteModel}
                      onChange={(e) => setRtRewriteModel(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>优先级（越小越先匹配）</span>
                    <input
                      type="number"
                      value={rtPriority}
                      onChange={(e) => setRtPriority(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>多渠道调度策略</span>
                    <select
                      value={rtLbStrategy}
                      onChange={(e) =>
                        setRtLbStrategy(e.target.value as 'failover' | 'weighted')
                      }
                    >
                      <option value="failover">主备故障切换 (Failover)</option>
                      <option value="weighted">按渠道权重加权负载均衡 (Weighted)</option>
                    </select>
                  </label>
                </div>

                {channels.length > 1 && (
                  <div style={{ marginTop: 12 }}>
                    <div className="muted" style={{ fontSize: 12, marginBottom: 6 }}>
                      备用 Failover 渠道（主渠道遇到 429 / 5xx / 超时时按顺序自动切换）：
                    </div>
                    <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                      {channels
                        .filter((c) => c.id !== rtTargetId)
                        .map((c) => {
                          const checked = rtFallbacks.includes(c.id)
  return (
                            <label key={c.id} className="btn-chip" style={{ cursor: 'pointer' }}>
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={(e) => {
                                  if (e.target.checked) {
                                    setRtFallbacks([...rtFallbacks, c.id])
                                  } else {
                                    setRtFallbacks(rtFallbacks.filter((x) => x !== c.id))
                                  }
                                }}
                              />
                              <span>{c.name}</span>
                            </label>
                          )
                        })}
                    </div>
                  </div>
                )}

                <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 14 }}>
                  <button className="btn-ghost" onClick={() => setShowRouteForm(false)}>
                    取消
                  </button>
                  <button className="btn-primary" onClick={handleSaveRoute}>
                    保存路由
                  </button>
                </div>
              </div>
            )}

            {routes.length === 0 ? (
              <div className="gw-empty">
                <Route size={28} strokeWidth={1.5} />
                <p>尚未添加路由规则</p>
                <p className="muted" style={{ fontSize: 12 }}>
                  例如：把 <code>claude-*</code> 路由到 DeepSeek 渠道并重写为 <code>deepseek-chat</code>，即可让 Claude Code 无缝跑在 DeepSeek 上
                </p>
              </div>
            ) : (
              <div className="gw-card-list">
                {routes.map((r) => {
                  const target = channelNameById.get(r.target_channel_id)
  return (
                    <div key={r.id} className="gw-item-card">
                      <div className="gw-item-main">
                        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                          <strong>{r.name}</strong>
                          <code className="gw-slug">
                            {r.match_type}: {r.match_pattern}
                          </code>
                          <ArrowRight size={13} className="muted" />
                          <span className="gw-key-badge hosted">
                            {target ? `${target.name} (${target.protocol.toUpperCase()})` : `#${r.target_channel_id}`}
                          </span>
                          {r.rewrite_model && (
                            <span className="gw-key-badge passthrough">
                              重写模型 → {r.rewrite_model}
                            </span>
                          )}
                          {r.lb_strategy === 'weighted' && (
                            <span className="gw-key-badge warn">加权负载均衡</span>
                          )}
                        </div>
                        {r.fallback_channel_ids.length > 0 && (
                          <div className="muted" style={{ fontSize: 12, marginTop: 4 }}>
                            Failover 备选：
                            {r.fallback_channel_ids
                              .map((id) => channelNameById.get(id)?.name ?? `#${id}`)
                              .join(' → ')}
                          </div>
                        )}
                      </div>
                      <div className="gw-item-actions">
                        <button className="btn-ghost" onClick={() => openEditRoute(r)}>
                          编辑
                        </button>
                        <button className="btn-ghost" onClick={() => handleDeleteRoute(r.id)}>
                          <Trash2 size={13} />
                        </button>
                      </div>
                    </div>
                  )
                })}
              </div>
            )}
          </div>
        </div>
      )}

      {/* ============================================================
          TAB 4: 虚拟 Key 与风控
         ============================================================ */}
      {subTab === 'keys' && (
        <div className="gw-stack">
          {newlyCreatedKey && (
            <div className="card gw-secret-reveal">
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                <strong style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                  <KeyRound size={15} /> 新签发的虚拟 Key（明文仅展示这一次，请立即复制）
                </strong>
                <button className="btn-ghost" onClick={() => setNewlyCreatedKey(null)}>
                  <X size={14} />
                </button>
              </div>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginTop: 8 }}>
                <code className="gw-code" style={{ flex: 1, margin: 0 }}>
                  {newlyCreatedKey.plain_key}
                </code>
                <button
                  className="btn-primary"
                  onClick={() => copyText('new-vk', newlyCreatedKey.plain_key)}
                >
                  {copiedKey === 'new-vk' ? <Check size={14} /> : <Copy size={14} />}
                  <span>复制 Key</span>
                </button>
              </div>
            </div>
          )}

          <div className="card">
            <div className="card-head">
              <div>
                <h3>本地虚拟 Key（客户端归因 & 独立限流/预算）</h3>
                <p className="muted" style={{ fontSize: 12 }}>
                  为不同工具或项目签发独立 <code>sk-tut-...</code> 令牌，自动归因项目并控制 RPM 与日/月预算
                </p>
              </div>
              <button className="btn-primary" onClick={openNewVKey}>
                <Plus size={14} />
                <span>签发虚拟 Key</span>
              </button>
            </div>

            {showKeyForm && (
              <div className="gw-inline-panel">
                <div className="card-head" style={{ marginBottom: 12 }}>
                  <h4>{vkEditId ? '编辑虚拟 Key 策略' : '签发新的本地虚拟 Key'}</h4>
                  <button
                    className="btn-ghost"
                    onClick={() => {
                      setShowKeyForm(false)
                      setVkEditId(null)
                    }}
                  >
                    <X size={14} />
                  </button>
                </div>
                <div className="gw-form-grid">
                  <label className="gw-field">
                    <span>名称 *</span>
                    <input
                      placeholder="例如 Claude Code 日常 / 自动化脚本"
                      value={vkName}
                      onChange={(e) => setVkName(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>归因来源标签</span>
                    <input
                      placeholder="proxy / claude_code / cursor"
                      value={vkSource}
                      onChange={(e) => setVkSource(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>归因项目名（可选）</span>
                    <input
                      placeholder="例如 my-saas-backend"
                      value={vkProject}
                      onChange={(e) => setVkProject(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>RPM 限流（留空不限）</span>
                    <input
                      type="number"
                      placeholder="60"
                      value={vkRpm}
                      onChange={(e) => setVkRpm(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>日预算上限 USD（留空不限）</span>
                    <input
                      type="number"
                      step="0.1"
                      placeholder="5.0"
                      value={vkDaily}
                      onChange={(e) => setVkDaily(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>月预算上限 USD（留空不限）</span>
                    <input
                      type="number"
                      step="1"
                      placeholder="50.0"
                      value={vkMonthly}
                      onChange={(e) => setVkMonthly(e.target.value)}
                    />
                  </label>
                  <label className="gw-field">
                    <span>超预算动作</span>
                    <select
                      value={vkAction}
                      onChange={(e) => setVkAction(e.target.value as 'warn' | 'block')}
                    >
                      <option value="warn">仅告警放行 (warn)</option>
                      <option value="block">触发熔断拦截返回 429 (block)</option>
                    </select>
                  </label>
                  <label className="gw-field" style={{ gridColumn: '1 / -1' }}>
                    <span>
                      允许的模型白名单（可选，逗号分隔，支持 * 通配符，如 deepseek-*, qwen-*；留空 = 不限制）
                    </span>
                    <input
                      placeholder="留空不限；例如 deepseek-chat, deepseek-reasoner, qwen-*"
                      value={vkAllowedModels}
                      onChange={(e) => setVkAllowedModels(e.target.value)}
                    />
                  </label>
                </div>
                {channels.length > 0 && (
                  <div style={{ marginTop: 12 }}>
                    <div className="muted" style={{ fontSize: 12, marginBottom: 6 }}>
                      允许访问的渠道白名单（不勾选 = 允许全部渠道）：
                    </div>
                    <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                      {channels.map((c) => {
                        const checked = vkAllowedChannels.includes(c.id)
                        return (
                          <label key={c.id} className="btn-chip" style={{ cursor: 'pointer' }}>
                            <input
                              type="checkbox"
                              checked={checked}
                              onChange={(e) => {
                                if (e.target.checked) {
                                  setVkAllowedChannels([...vkAllowedChannels, c.id])
                                } else {
                                  setVkAllowedChannels(vkAllowedChannels.filter((x) => x !== c.id))
                                }
                              }}
                            />
                            <span>{c.name}</span>
                          </label>
                        )
                      })}
                    </div>
                  </div>
                )}
                <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 14 }}>
                  <button
                    className="btn-ghost"
                    onClick={() => {
                      setShowKeyForm(false)
                      setVkEditId(null)
                    }}
                  >
                    取消
                  </button>
                  <button className="btn-primary" onClick={handleSaveVKey}>
                    {vkEditId ? '保存修改' : '立即签发'}
                  </button>
                </div>
              </div>
            )}

            {vkeys.length === 0 ? (
              <div className="gw-empty">
                <KeyRound size={28} strokeWidth={1.5} />
                <p>暂未签发本地虚拟 Key</p>
                <p className="muted" style={{ fontSize: 12 }}>
                  本机回环模式下可直接使用透明透传；若需多项目归因、预算熔断或局域网共享，建议签发虚拟 Key
                </p>
              </div>
            ) : (
              <div className="gw-card-list">
                {vkeys.map((vk) => (
                  <div key={vk.id} className={`gw-item-card ${!vk.enabled ? 'is-disabled' : ''}`}>
                    <div className="gw-item-main">
                      <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                        <strong>{vk.name}</strong>
                        <code className="gw-slug">{vk.key_prefix}</code>
                        <span className="gw-key-badge passthrough">来源: {vk.source_tag}</span>
                        {vk.project && (
                          <span className="gw-key-badge hosted">项目: {vk.project}</span>
                        )}
                        {vk.allowed_models && vk.allowed_models.length > 0 && (
                          <span className="gw-key-badge warn">
                            模型白名单: {vk.allowed_models.join(', ')}
                          </span>
                        )}
                        {vk.allowed_channel_ids && vk.allowed_channel_ids.length > 0 && (
                          <span className="gw-key-badge warn">
                            限渠道:{' '}
                            {vk.allowed_channel_ids
                              .map((id) => channelNameById.get(id)?.name ?? `#${id}`)
                              .join(', ')}
                          </span>
                        )}
                      </div>
                      <div className="muted" style={{ fontSize: 12, marginTop: 4 }}>
                        RPM: {vk.rpm_limit ?? '不限'} · 日预算:{' '}
                        {vk.daily_budget_usd != null ? `$${vk.daily_budget_usd}` : '不限'} · 月预算:{' '}
                        {vk.monthly_budget_usd != null ? `$${vk.monthly_budget_usd}` : '不限'} · 策略:{' '}
                        {vk.budget_action === 'block' ? '超限熔断' : '仅告警'}
                        {vk.last_used_at ? ` · 最近使用 ${vk.last_used_at}` : ''}
                      </div>
                    </div>
                    <div className="gw-item-actions">
                      <button className="btn-ghost" onClick={() => openEditVKey(vk)} title="编辑限流与预算策略">
                        <Pencil size={13} />
                        <span>编辑</span>
                      </button>
                      <button className="btn-ghost" onClick={() => handleToggleVKey(vk)}>
                        {vk.enabled ? '禁用' : '启用'}
                      </button>
                      <button className="btn-ghost" onClick={() => handleDeleteVKey(vk.id)}>
                        <Trash2 size={13} />
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      )}

      {/* ============================================================
          TAB 5: 实时流量与抓包
         ============================================================ */}
      {subTab === 'traffic' && (
        <div className="gw-stack">
          <div className="card">
            <div className="card-head">
              <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
                <h3>实时请求流</h3>
                <select
                  value={logStatusFilter}
                  onChange={(e) => setLogStatusFilter(e.target.value)}
                  style={{ width: 'auto' }}
                >
                  <option value="">全部状态</option>
                  <option value="ok">成功 (2xx/3xx)</option>
                  <option value="error">异常 (4xx/5xx)</option>
                </select>
                <select
                  value={logChannelFilter}
                  onChange={(e) => setLogChannelFilter(e.target.value)}
                  style={{ width: 'auto' }}
                >
                  <option value="">全部渠道</option>
                  {channels.map((c) => (
                    <option key={c.id} value={String(c.id)}>
                      {c.name}
                    </option>
                  ))}
                </select>
                <label style={{ display: 'inline-flex', alignItems: 'center', gap: 5, fontSize: 12 }}>
                  <input
                    type="checkbox"
                    checked={autoRefreshLogs}
                    onChange={(e) => setAutoRefreshLogs(e.target.checked)}
                  />
                  <span>3 秒自动刷新</span>
                </label>
              </div>
              <div style={{ display: 'flex', gap: 8 }}>
                <button className="btn-ghost" onClick={loadLogs}>
                  <RefreshCw size={13} /> 刷新
                </button>
                <button
                  className="btn-ghost"
                  onClick={async () => {
                    await gatewayClearLogs()
                    await loadLogs()
                    notify('ok', '代理日志已清空')
                  }}
                >
                  <Trash2 size={13} /> 清空
                </button>
              </div>
            </div>

            {logs.length === 0 ? (
              <div className="gw-empty">
                <Activity size={28} strokeWidth={1.5} />
                <p>暂无代理请求记录</p>
                <p className="muted" style={{ fontSize: 12 }}>
                  将任意客户端指向 <code>{baseUrl}</code> 发起一次对话，这里会实时呈现状态、首字延迟与 Token 消耗
                </p>
              </div>
            ) : (
              <div style={{ overflowX: 'auto' }}>
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>时间</th>
                      <th>状态</th>
                      <th>协议</th>
                      <th>模型</th>
                      <th>上游渠道</th>
                      <th>TTFT / 总耗时</th>
                      <th>Token</th>
                      <th>费用</th>
                    </tr>
                  </thead>
                  <tbody>
                    {logs.map((row) => (
                      <tr
                        key={row.id}
                        style={{ cursor: 'pointer' }}
                        onClick={() => openLogDetail(row)}
                      >
                        <td className="mono tabular-nums" style={{ fontSize: 12 }}>
                          {row.recorded_at.slice(11, 19)}
                        </td>
                        <td>
                          <span
                            className={`gw-status-code ${
                              row.status_code >= 200 && row.status_code < 400 ? 'ok' : 'err'
                            }`}
                          >
                            {row.status_code}
                          </span>
                        </td>
                        <td style={{ fontSize: 12 }}>
                          {row.translated ? (
                            <span className="gw-key-badge hosted">
                              {row.client_protocol} → {row.upstream_protocol}
                            </span>
                          ) : (
                            <span className="muted">{row.client_protocol}</span>
                          )}
                        </td>
                        <td className="mono" style={{ fontSize: 12 }}>
                          {row.actual_model || row.requested_model || '—'}
                          {row.requested_model &&
                            row.actual_model &&
                            row.requested_model !== row.actual_model && (
                              <span className="muted" style={{ marginLeft: 4 }}>
                                (原 {row.requested_model})
                              </span>
                            )}
                        </td>
                        <td style={{ fontSize: 12 }}>
                          {row.channel_name || '—'}
                          {row.failover_trace.length > 0 && (
                            <span className="gw-key-badge warn" style={{ marginLeft: 6 }}>
                              Failover
                            </span>
                          )}
                        </td>
                        <td className="mono tabular-nums" style={{ fontSize: 12 }}>
                          {row.ttft_ms != null ? `${row.ttft_ms}ms` : '—'} / {row.total_ms}ms
                        </td>
                        <td className="mono tabular-nums" style={{ fontSize: 12 }}>
                          {row.prompt_tokens != null || row.completion_tokens != null
                            ? `${fmtTokens(row.prompt_tokens ?? 0)} / ${fmtTokens(row.completion_tokens ?? 0)}`
                            : '—'}
                        </td>
                        <td className="mono tabular-nums" style={{ fontSize: 12 }}>
                          {row.cost_usd != null ? `$${row.cost_usd.toFixed(5)}` : '—'}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        </div>
      )}

      {/* 流量详情侧滑抽屉 */}
      {selectedLog && (
        <div className="drawer-mask" onClick={() => setSelectedLog(null)}>
          <div className="drawer-panel" onClick={(e) => e.stopPropagation()}>
            <div className="drawer-head">
              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <Layers size={16} />
                <strong>请求详情 · {selectedLog.request_id}</strong>
              </div>
              <button className="btn-ghost" onClick={() => setSelectedLog(null)}>
                <X size={15} />
              </button>
            </div>
            <div className="drawer-body">
              <div className="gw-detail-grid">
                <div>
                  <span className="muted">状态码：</span>
                  <strong>{selectedLog.status_code}</strong>
                </div>
                <div>
                  <span className="muted">流式：</span>
                  <strong>{selectedLog.is_stream ? 'SSE 流式' : '非流式'}</strong>
                </div>
                <div>
                  <span className="muted">协议链路：</span>
                  <strong>
                    {selectedLog.client_protocol} → {selectedLog.upstream_protocol}
                    {selectedLog.translated ? '（已自动互转）' : ''}
                  </strong>
                </div>
                <div>
                  <span className="muted">上游渠道：</span>
                  <strong>{selectedLog.channel_name || '—'}</strong>
                </div>
                <div>
                  <span className="muted">虚拟 Key：</span>
                  <strong>{selectedLog.virtual_key_name || '本地透传'}</strong>
                </div>
                <div>
                  <span className="muted">延迟：</span>
                  <strong>
                    TTFT {selectedLog.ttft_ms ?? '—'} ms · 总耗时 {selectedLog.total_ms} ms
                  </strong>
                </div>
              </div>

              {selectedLog.failover_trace.length > 0 && (
                <div style={{ marginTop: 14 }}>
                  <div className="muted" style={{ fontSize: 12, marginBottom: 4 }}>
                    Failover 故障切换轨迹：
                  </div>
                  <pre className="gw-code">{selectedLog.failover_trace.join('\n')}</pre>
                </div>
              )}

              {selectedLog.error_message && (
                <div style={{ marginTop: 14 }}>
                  <div className="muted" style={{ fontSize: 12, marginBottom: 4 }}>
                    错误 / 告警信息：
                  </div>
                  <pre className="gw-code">{selectedLog.error_message}</pre>
                </div>
              )}

              {selectedLog.req_body || selectedLog.resp_body ? (
                <>
                  {selectedLog.req_body && (
                    <div style={{ marginTop: 14 }}>
                      <div className="muted" style={{ fontSize: 12, marginBottom: 4 }}>
                        请求正文（抓包）：
                      </div>
                      <pre className="gw-code" style={{ maxHeight: 220, overflow: 'auto' }}>
                        {selectedLog.req_body}
                      </pre>
                    </div>
                  )}
                  {selectedLog.resp_body && (
                    <div style={{ marginTop: 14 }}>
                      <div className="muted" style={{ fontSize: 12, marginBottom: 4 }}>
                        响应正文（抓包）：
                      </div>
                      <pre className="gw-code" style={{ maxHeight: 260, overflow: 'auto' }}>
                        {selectedLog.resp_body}
                      </pre>
                    </div>
                  )}
                </>
              ) : (
                <p className="muted" style={{ fontSize: 12, marginTop: 16 }}>
                  当前未捕获正文内容（如需调试对话内容，可在「网关总览」开启“请求/响应正文抓包”开关）。
                </p>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
