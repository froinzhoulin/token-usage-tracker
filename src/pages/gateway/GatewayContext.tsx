import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react'

import {
  agentConfigStatus,
  gatewayChannelHealth,
  gatewayGetConfig,
  gatewayListChannels,
  gatewayListGroups,
  gatewayListRoutes,
  gatewayListVirtualKeys,
  gatewayMetrics,
  gatewayReload,
  gatewaySaveConfig,
  gatewayStatus,
  type AgentConfigStatus,
  type ChannelHealthStat,
  type CreatedVirtualKey,
  type GatewayConfigView,
  type GatewayMetricsInfo,
  type GatewayStatusInfo,
  type ProxyChannel,
  type ProxyGroup,
  type ProxyRoute,
  type ProxyVirtualKey,
} from '../../api/client'
import type { GatewaySection, RouteDraft } from './types'

export type ToastKind = 'ok' | 'err'

export interface GatewayContextValue {
  /** 当前子视图（由侧边栏驱动） */
  section: GatewaySection
  /** 页内跳转（例如从供应商的模型列表直接去新建路由） */
  navigate: (next: GatewaySection) => void

  status: GatewayStatusInfo | null
  config: GatewayConfigView | null
  setConfig: (cfg: GatewayConfigView | null) => void
  metrics: GatewayMetricsInfo | null
  setMetrics: (m: GatewayMetricsInfo | null) => void
  channels: ProxyChannel[]
  routes: ProxyRoute[]
  vkeys: ProxyVirtualKey[]
  groups: ProxyGroup[]
  healthStats: ChannelHealthStat[]
  setHealthStats: (rows: ChannelHealthStat[]) => void
  agentStatuses: AgentConfigStatus[]
  channelNameById: Map<number, ProxyChannel>

  baseUrl: string
  savingCfg: boolean
  saveConfig: (next?: GatewayConfigView) => Promise<void>
  reload: () => Promise<void>
  loadAll: () => Promise<void>

  toast: { kind: ToastKind; text: string } | null
  notify: (kind: ToastKind, text: string) => void
  copiedKey: string | null
  copyText: (key: string, text: string) => Promise<void>

  /** 刚签发的虚拟 Key：明文只在签发时返回一次，跨子视图共享 */
  newlyCreatedKey: CreatedVirtualKey | null
  setNewlyCreatedKey: (k: CreatedVirtualKey | null) => void

  /** 跨视图带过来的路由草稿（供应商页 Shift+点击模型名时写入，路由页消费） */
  routeDraft: RouteDraft | null
  setRouteDraft: (draft: RouteDraft | null) => void
}

const GatewayContext = createContext<GatewayContextValue | null>(null)

export function useGateway(): GatewayContextValue {
  const ctx = useContext(GatewayContext)
  if (!ctx) throw new Error('useGateway 必须在 <GatewayProvider> 内使用')
  return ctx
}

export function GatewayProvider({
  section,
  onNavigate,
  children,
}: {
  section: GatewaySection
  onNavigate?: (next: GatewaySection) => void
  children: ReactNode
}) {
  const [status, setStatus] = useState<GatewayStatusInfo | null>(null)
  const [config, setConfig] = useState<GatewayConfigView | null>(null)
  const [metrics, setMetrics] = useState<GatewayMetricsInfo | null>(null)
  const [channels, setChannels] = useState<ProxyChannel[]>([])
  const [routes, setRoutes] = useState<ProxyRoute[]>([])
  const [vkeys, setVkeys] = useState<ProxyVirtualKey[]>([])
  const [groups, setGroups] = useState<ProxyGroup[]>([])
  const [healthStats, setHealthStats] = useState<ChannelHealthStat[]>([])
  const [agentStatuses, setAgentStatuses] = useState<AgentConfigStatus[]>([])

  const [toast, setToast] = useState<{ kind: ToastKind; text: string } | null>(null)
  const [copiedKey, setCopiedKey] = useState<string | null>(null)
  const [savingCfg, setSavingCfg] = useState(false)
  const [newlyCreatedKey, setNewlyCreatedKey] = useState<CreatedVirtualKey | null>(null)
  const [routeDraft, setRouteDraft] = useState<RouteDraft | null>(null)

  const notify = useCallback((kind: ToastKind, text: string) => {
    setToast({ kind, text })
    window.setTimeout(() => {
      setToast((cur) => (cur?.text === text ? null : cur))
    }, 3200)
  }, [])

  const loadAll = useCallback(async () => {
    const [st, cfg, met, chs, rts, vks, hst, ast, gps] = await Promise.all([
      gatewayStatus().catch(() => null),
      gatewayGetConfig().catch(() => null),
      gatewayMetrics().catch(() => null),
      gatewayListChannels().catch(() => []),
      gatewayListRoutes().catch(() => []),
      gatewayListVirtualKeys().catch(() => []),
      gatewayChannelHealth(24).catch(() => []),
      agentConfigStatus().catch(() => []),
      gatewayListGroups().catch(() => []),
    ])
    if (st) setStatus(st)
    if (cfg) setConfig(cfg)
    if (met) setMetrics(met)
    setChannels(chs)
    setRoutes(rts)
    setVkeys(vks)
    setHealthStats(hst)
    setAgentStatuses(ast)
    setGroups(gps)
  }, [])

  useEffect(() => {
    loadAll()
  }, [loadAll])

  const baseUrl = status?.base_url || `http://127.0.0.1:${config?.port ?? 8765}`

  const copyText = useCallback(
    async (key: string, text: string) => {
      try {
        await navigator.clipboard.writeText(text)
        setCopiedKey(key)
        window.setTimeout(() => setCopiedKey((c) => (c === key ? null : c)), 1800)
      } catch {
        notify('err', '复制失败，请手动选中复制')
      }
    },
    [notify],
  )

  const saveConfig = useCallback(
    async (nextCfg?: GatewayConfigView) => {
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
    },
    [config, notify],
  )

  const reload = useCallback(async () => {
    try {
      const st = await gatewayReload()
      setStatus(st)
      notify('ok', `网关已重载 (${st.bind_addr}:${st.port})`)
    } catch (e) {
      notify('err', String(e))
    }
  }, [notify])

  const channelNameById = useMemo(() => {
    const m = new Map<number, ProxyChannel>()
    for (const c of channels) m.set(c.id, c)
    return m
  }, [channels])

  const navigate = useCallback(
    (next: GatewaySection) => {
      onNavigate?.(next)
    },
    [onNavigate],
  )

  const value = useMemo<GatewayContextValue>(
    () => ({
      section,
      navigate,
      status,
      config,
      setConfig,
      metrics,
      setMetrics,
      channels,
      routes,
      vkeys,
      groups,
      healthStats,
      setHealthStats,
      agentStatuses,
      channelNameById,
      baseUrl,
      savingCfg,
      saveConfig,
      reload,
      loadAll,
      toast,
      notify,
      copiedKey,
      copyText,
      newlyCreatedKey,
      setNewlyCreatedKey,
      routeDraft,
      setRouteDraft,
    }),
    [
      section,
      navigate,
      status,
      config,
      metrics,
      channels,
      routes,
      vkeys,
      groups,
      healthStats,
      agentStatuses,
      channelNameById,
      baseUrl,
      savingCfg,
      saveConfig,
      reload,
      loadAll,
      toast,
      notify,
      copiedKey,
      copyText,
      newlyCreatedKey,
      routeDraft,
    ],
  )

  return <GatewayContext.Provider value={value}>{children}</GatewayContext.Provider>
}
