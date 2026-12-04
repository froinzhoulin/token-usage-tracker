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
  Play,
  Plus,
  RefreshCw,
  Route,
  Server,
  ShieldAlert,
  ShieldCheck,
  Square,
  Trash2,
  Wifi,
  X,
  Zap,
} from 'lucide-react'

import {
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

interface ChannelPreset {
  label: string
  name: string
  slug: string
  protocol: 'openai' | 'anthropic' | 'gemini'
  base_url: string
  provider_code: string
}

const CHANNEL_PRESETS: ChannelPreset[] = [
  {
    label: 'DeepSeek',
    name: 'DeepSeek 官方',
    slug: 'deepseek',
    protocol: 'openai',
    base_url: 'https://api.deepseek.com',
    provider_code: 'deepseek',
  },
  {
    label: 'Anthropic',
    name: 'Anthropic 官方',
    slug: 'anthropic',
    protocol: 'anthropic',
    base_url: 'https://api.anthropic.com',
    provider_code: 'anthropic',
  },
  {
    label: 'OpenAI',
    name: 'OpenAI 官方',
    slug: 'openai',
    protocol: 'openai',
    base_url: 'https://api.openai.com',
    provider_code: 'openai',
  },
  {
    label: 'Gemini',
    name: 'Google Gemini',
    slug: 'gemini',
    protocol: 'gemini',
    base_url: 'https://generativelanguage.googleapis.com',
    provider_code: 'google',
  },
  {
    label: '豆包 · 火山方舟',
    name: '火山方舟 (豆包)',
    slug: 'doubao',
    protocol: 'openai',
    base_url: 'https://ark.cn-beijing.volces.com/api/v3',
    provider_code: 'doubao',
  },
  {
    label: '智谱 GLM',
    name: '智谱 BigModel',
    slug: 'zhipu',
    protocol: 'openai',
    base_url: 'https://open.bigmodel.cn/api/paas/v4',
    provider_code: 'zhipu',
  },
  {
    label: 'Kimi',
    name: 'Moonshot Kimi',
    slug: 'kimi',
    protocol: 'openai',
    base_url: 'https://api.moonshot.cn/v1',
    provider_code: 'kimi',
  },
  {
    label: '小米 MiMo',
    name: 'Xiaomi MiMo',
    slug: 'mimo',
    protocol: 'openai',
    base_url: 'https://api.xiaomimimo.com/v1',
    provider_code: 'mimo',
  },
]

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
  const [chTimeout, setChTimeout] = useState('120')
  const [pingMap, setPingMap] = useState<Record<number, ChannelPingResult | 'loading'>>({})
  const [confirmDelCh, setConfirmDelCh] = useState<number | null>(null)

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

  // 虚拟 Key 表单
  const [showKeyForm, setShowKeyForm] = useState(false)
  const [vkName, setVkName] = useState('')
  const [vkSource, setVkSource] = useState('proxy')
  const [vkProject, setVkProject] = useState('')
  const [vkRpm, setVkRpm] = useState('')
  const [vkDaily, setVkDaily] = useState('')
  const [vkMonthly, setVkMonthly] = useState('')
  const [vkAction, setVkAction] = useState<'warn' | 'block'>('warn')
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
    const [st, cfg, met, chs, rts, vks] = await Promise.all([
      gatewayStatus().catch(() => null),
      gatewayGetConfig().catch(() => null),
      gatewayMetrics().catch(() => null),
      gatewayListChannels().catch(() => []),
      gatewayListRoutes().catch(() => []),
      gatewayListVirtualKeys().catch(() => []),
    ])
    if (st) setStatus(st)
    if (cfg) setConfig(cfg)
    if (met) setMetrics(met)
    setChannels(chs)
    setRoutes(rts)
    setVkeys(vks)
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
    setChTimeout('120')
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
    setChTimeout(String(ch.timeout_secs))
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
      await gatewayUpsertChannel({
        id: chEditId,
        name: chName,
        slug: chSlug,
        protocol: chProto,
        base_url: chBaseUrl,
        api_key: apiKeyPayload,
        provider_code: chProvider || null,
        priority: Number(chPriority) || 100,
        timeout_secs: Number(chTimeout) || 120,
        enabled: true,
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
    } catch (e) {
      setPingMap((m) => ({
        ...m,
        [id]: { ok: false, status_code: null, latency_ms: 0, message: String(e) },
      }))
    }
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
  async function handleCreateVKey() {
    try {
      const created = await gatewayCreateVirtualKey({
        name: vkName,
        source_tag: vkSource || 'proxy',
        project: vkProject.trim() || null,
        enabled: true,
        rpm_limit: vkRpm ? Number(vkRpm) : null,
        daily_budget_usd: vkDaily ? Number(vkDaily) : null,
        monthly_budget_usd: vkMonthly ? Number(vkMonthly) : null,
        budget_action: vkAction,
      })
      setNewlyCreatedKey(created)
      setShowKeyForm(false)
      setVkName('')
      setVkProject('')
      setVkRpm('')
      setVkDaily('')
      setVkMonthly('')
      await loadAll()
      notify('ok', '虚拟 Key 已签发，请立即复制保存')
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

  const claudeCodeSnippet = `# 让 Claude Code 通过本地反向代理调用 DeepSeek / GLM / OpenAI 等任意模型\nexport ANTHROPIC_BASE_URL="${baseUrl}"\nexport ANTHROPIC_AUTH_TOKEN="${newlyCreatedKey?.plain_key || 'sk-tut-你的本地虚拟Key或上游Key'}"`

  const openaiSnippet = `from openai import OpenAI\n\nclient = OpenAI(\n    base_url="${baseUrl}/v1",\n    api_key="${newlyCreatedKey?.plain_key || 'sk-tut-你的本地虚拟Key或上游Key'}",\n)`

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

          {/* 快速接入示例 */}
          <div className="gw-two-col">
            <div className="card">
              <div className="card-head">
                <h3>Claude Code 跨协议接入（Anthropic → 任意上游）</h3>
                <button
                  className="btn-ghost"
                  onClick={() => copyText('snip-cc', claudeCodeSnippet)}
                >
                  {copiedKey === 'snip-cc' ? <Check size={13} /> : <Copy size={13} />}
                  <span>复制</span>
                </button>
              </div>
              <pre className="gw-code">{claudeCodeSnippet}</pre>
              <p className="muted" style={{ fontSize: 12, marginTop: 8 }}>
                在「路由与互转」中将 <code>claude-*</code> 指向 DeepSeek / 智谱 / OpenAI 渠道并填写重写模型名，即可零改动让 Claude Code 调用国产模型。
              </p>
            </div>

            <div className="card">
              <div className="card-head">
                <h3>OpenAI / Cursor / 通用 SDK 接入</h3>
                <button
                  className="btn-ghost"
                  onClick={() => copyText('snip-oai', openaiSnippet)}
                >
                  {copiedKey === 'snip-oai' ? <Check size={13} /> : <Copy size={13} />}
                  <span>复制</span>
                </button>
              </div>
              <pre className="gw-code">{openaiSnippet}</pre>
              <p className="muted" style={{ fontSize: 12, marginTop: 8 }}>
                也支持直接指定渠道前缀：<code>{baseUrl}/p/&lt;slug&gt;/v1</code>、<code>{baseUrl}/doubao</code>、<code>{baseUrl}/gemini/v1beta</code>。
              </p>
            </div>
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
                  <label className="gw-field">
                    <span>
                      上游 API Key（可选；留空 = 透传客户端 Key）
                    </span>
                    <input
                      type="password"
                      placeholder={
                        chEditId ? '留空保持原 Key 不变，输入新 Key 覆盖' : 'sk-... (留空即透传)'
                      }
                      value={chApiKey}
                      onChange={(e) => {
                        setChApiKey(e.target.value)
                        if (e.target.value) setChClearKey(false)
                      }}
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
                    <span>超时时间（秒）</span>
                    <input
                      type="number"
                      min={5}
                      max={600}
                      value={chTimeout}
                      onChange={(e) => setChTimeout(e.target.value)}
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
                          {ch.base_url} · 超时 {ch.timeout_secs}s · 优先级 {ch.priority}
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
                      </div>

                      <div className="gw-item-actions">
                        <button
                          className="btn-ghost"
                          disabled={ping === 'loading'}
                          onClick={() => handlePingChannel(ch.id)}
                          title="测试上游连通性"
                        >
                          <Wifi size={13} />
                          <span>{ping === 'loading' ? '测试中...' : '测速'}</span>
                        </button>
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
              <button className="btn-primary" onClick={() => setShowKeyForm(true)}>
                <Plus size={14} />
                <span>签发虚拟 Key</span>
              </button>
            </div>

            {showKeyForm && (
              <div className="gw-inline-panel">
                <div className="card-head" style={{ marginBottom: 12 }}>
                  <h4>签发新的本地虚拟 Key</h4>
                  <button className="btn-ghost" onClick={() => setShowKeyForm(false)}>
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
                </div>
                <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 14 }}>
                  <button className="btn-ghost" onClick={() => setShowKeyForm(false)}>
                    取消
                  </button>
                  <button className="btn-primary" onClick={handleCreateVKey}>
                    立即签发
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
