import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { EChartsOption } from 'echarts'

import {
  antigravityStatus,
  claudeCodeStatus,
  codexStatus,
  collectorStatus,
  cursorStatus,
  doubaoStatus,
  getDailyTrend,
  getDashboard,
  getHourlyTrend,
  getSettings,
  hermesStatus,
  listRecords,
  mimoStatus,
  qoderStatus,
  traeStatus,
  workbuddyStatus,
  zcodeStatus,
  type AntigravityWatcherInfo,
  type ClaudeCodeWatcherInfo,
  type CodexWatcherInfo,
  type CollectorStatusInfo,
  type DashboardData,
  type DistBucket,
  type DoubaoWatcherInfo,
  type HermesWatcherInfo,
  type HourTrendPoint,
  type IdeWatcherInfo,
  type MimoWatcherInfo,
  type RecordFilter,
  type TrendPoint,
  type UsageRecord,
  type WorkBuddyWatcherInfo,
  type ZcodeWatcherInfo,
} from '../api/client'
import type { SettingsView } from '../api/client'
import CalendarHeatmap from '../components/CalendarHeatmap'
import Chart from '../components/Chart'
import WeekdayHourHeatmap from '../components/WeekdayHourHeatmap'
import {
  costNumber,
  daysAgoLocal,
  displayCost,
  fmtClock,
  fmtCostNumber,
  fmtTokens,
  sourceLabel,
  sourceShort,
  todayLocal,
} from '../utils/format'

/** 轮询间隔(ms) */
const POLL_MS = 5000

const RANGES = [
  { key: 'today', label: '今日' },
  { key: '7', label: '近7天' },
  { key: '30', label: '近30天' },
  { key: '', label: '全部' },
]

type TrendMode = 'overview' | 'breakdown' | 'calls'
type DimKey = 'model' | 'source' | 'provider' | 'project'
type MetricKey = 'tokens' | 'cost' | 'calls'

const DIM_OPTIONS: { key: DimKey; label: string }[] = [
  { key: 'model', label: '模型' },
  { key: 'source', label: '软件' },
  { key: 'provider', label: '厂商' },
  { key: 'project', label: '项目' },
]

const METRIC_OPTIONS: { key: MetricKey; label: string }[] = [
  { key: 'tokens', label: 'Token' },
  { key: 'cost', label: '费用' },
  { key: 'calls', label: '次数' },
]

const PALETTE = ['#2563eb', '#10b981', '#f59e0b', '#8b5cf6', '#ec4899', '#06b6d4', '#94a3b8']

interface ViewData {
  dash: DashboardData
  /** 全量(不限日期)按日趋势, 供日历点状图展示全年/近12个月 */
  dailyAll: TrendPoint[]
  hourly: HourTrendPoint[]
  recent: UsageRecord[]
  status: CollectorStatusInfo | null
  ccStatus: ClaudeCodeWatcherInfo | null
  cxStatus: CodexWatcherInfo | null
  wbStatus: WorkBuddyWatcherInfo | null
  hmStatus: HermesWatcherInfo | null
  miStatus: MimoWatcherInfo | null
  zcStatus: ZcodeWatcherInfo | null
  dbStatus: DoubaoWatcherInfo | null
  agStatus: AntigravityWatcherInfo | null
  qdStatus: IdeWatcherInfo | null
  trStatus: IdeWatcherInfo | null
  cuStatus: IdeWatcherInfo | null
  /** 各来源(软件)用量; 后端忽略 source 自身筛选, 便于标签栏始终显示各家对比 */
  sources: DistBucket[]
}

export default function Dashboard() {
  const [vd, setVd] = useState<ViewData | null>(null)
  const [settings, setSettings] = useState<SettingsView>({
    display_currency: 'CNY',
    usd_cny_rate: 7.1,
    collector_upstream: 'https://api.deepseek.com',
    hermes_home: '',
  })
  const [range, setRange] = useState('today')
  /** 采集来源筛选: '' = 全部软件 */
  const [source, setSource] = useState('')
  const [trendMode, setTrendMode] = useState<TrendMode>('overview')
  const [distDim, setDistDim] = useState<DimKey>('model')
  const [distMetric, setDistMetric] = useState<MetricKey>('tokens')
  const [rankDim, setRankDim] = useState<DimKey>('model')
  const [rankMetric, setRankMetric] = useState<MetricKey>('tokens')
  const [error, setError] = useState<string | null>(null)
  const [lastUpdated, setLastUpdated] = useState<Date | null>(null)
  const rangeRef = useRef(range)
  rangeRef.current = range
  const sourceRef = useRef(source)
  sourceRef.current = source

  const isDark =
    typeof window !== 'undefined' &&
    window.matchMedia?.('(prefers-color-scheme: dark)').matches
  const chartTextColor = isDark ? '#9ca3af' : '#6b7280'
  const chartSplitColor = isDark ? '#2b2f38' : '#e5e7eb'

  useEffect(() => {
    getSettings().then(setSettings).catch(() => {})
  }, [])

  const buildFilter = useCallback((r: string, src: string): RecordFilter => {
    const f: RecordFilter = {}
    if (r === 'today') {
      f.from = todayLocal()
      f.to = todayLocal()
    } else if (r === '7' || r === '30') {
      f.from = daysAgoLocal(Number(r) - 1)
      f.to = todayLocal()
    }
    if (src) f.source = src
    return f
  }, [])

  const refresh = useCallback(async () => {
    const f = buildFilter(rangeRef.current, sourceRef.current)
    // "最近检测到" 是活动流: 只按来源过滤, 不受日期范围限制(保留原行为)
    const recentFilter: RecordFilter = sourceRef.current ? { source: sourceRef.current } : {}
    try {
      const [dash, dailyAll, hourly, rc, st, ccSt, cxSt, wbSt, hmSt, miSt, zcSt, dbSt, agSt, qdSt, trSt, cuSt] =
        await Promise.all([
          getDashboard(f),
          getDailyTrend(recentFilter),
          getHourlyTrend(f),
          listRecords(recentFilter, 0, 15),
          collectorStatus(),
          claudeCodeStatus(),
          codexStatus(),
          workbuddyStatus(),
          hermesStatus(),
          mimoStatus(),
          zcodeStatus(),
          doubaoStatus(),
          antigravityStatus(),
          qoderStatus(),
          traeStatus(),
          cursorStatus(),
        ])
      setVd({
        dash,
        dailyAll,
        hourly,
        recent: rc.rows,
        status: st,
        ccStatus: ccSt,
        cxStatus: cxSt,
        wbStatus: wbSt,
        hmStatus: hmSt,
        miStatus: miSt,
        zcStatus: zcSt,
        dbStatus: dbSt,
        agStatus: agSt,
        qdStatus: qdSt,
        trStatus: trSt,
        cuStatus: cuSt,
        sources: dash.by_source ?? [],
      })
      setError(null)
      setLastUpdated(new Date())
    } catch (e) {
      setError(String(e))
    }
  }, [buildFilter])

  useEffect(() => {
    refresh()
  }, [refresh, range, source])

  useEffect(() => {
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') refresh()
    }, POLL_MS)
    return () => window.clearInterval(timer)
  }, [refresh])

  const cc = useMemo(
    () => ({
      display: (settings.display_currency as 'CNY' | 'USD') || 'CNY',
      usdCnyRate: settings.usd_cny_rate,
    }),
    [settings],
  )

  const rangeLabel = RANGES.find((r) => r.key === range)?.label ?? '全部'
  const o = vd?.dash.overview
  const monitoring = vd?.status?.started
  const isToday = range === 'today'

  // 今日视图没有按小时的输入/输出分列, 切回今日时自动回落到 overview
  const effectiveTrendMode: TrendMode = isToday && trendMode === 'breakdown' ? 'overview' : trendMode

  // ── 效率衍生指标 ──
  const metrics = useMemo(() => {
    const prompt = o?.prompt_tokens ?? 0
    const completion = o?.completion_tokens ?? 0
    const cached = Math.min(o?.cached_tokens ?? 0, prompt)
    const uncached = Math.max(0, prompt - cached)
    const total = o?.total_tokens ?? 0
    const calls = o?.record_count ?? 0
    const days = o?.day_count ?? 0
    const cacheRate = prompt > 0 ? (cached / prompt) * 100 : null
    const avgPerCall = calls > 0 ? Math.round(total / calls) : null
    const avgPerDay = days > 0 ? Math.round(total / days) : null
    const avgCostPerDay =
      days > 0 && o?.cost_usd !== null && o?.cost_usd !== undefined ? o.cost_usd / days : null
    const ioRatio = completion > 0 ? prompt / completion : null
    return {
      prompt,
      completion,
      cached,
      uncached,
      total,
      calls,
      days,
      cacheRate,
      avgPerCall,
      avgPerDay,
      avgCostPerDay,
      ioRatio,
    }
  }, [o])

  // ── 1) 主趋势图（支持 Token+费用 / 构成堆叠 / 调用次数） ──
  const trendOption = useMemo<EChartsOption>(() => {
    const axisCommon = {
      axisLabel: { color: chartTextColor },
      splitLine: { lineStyle: { color: chartSplitColor } },
    }
    if (isToday) {
      const points = vd?.hourly ?? []
      const labels = points.map((p) => `${Number(p.hour.slice(11))}:00`)
      if (effectiveTrendMode === 'calls') {
        return {
          tooltip: {
            trigger: 'axis',
            valueFormatter: (v) => `${Number(v)} 次`,
          },
          grid: { left: 56, right: 24, top: 24, bottom: 26 },
          xAxis: {
            type: 'category',
            data: labels,
            axisLabel: { interval: 3, color: chartTextColor },
          },
          yAxis: [{ type: 'value', name: '次数', minInterval: 1, ...axisCommon }],
          series: [
            {
              name: '调用次数',
              type: 'line',
              smooth: true,
              data: points.map((p) => p.record_count),
              itemStyle: { color: '#8b5cf6' },
              areaStyle: { color: 'rgba(139, 92, 246, 0.16)' },
            },
          ],
        }
      }
      return {
        tooltip: { trigger: 'axis' },
        legend: { data: ['Token', '费用'], textStyle: { color: chartTextColor } },
        grid: { left: 64, right: 64, top: 32, bottom: 26 },
        xAxis: {
          type: 'category',
          data: labels,
          axisLabel: { interval: 3, color: chartTextColor },
        },
        yAxis: [
          { type: 'value', name: 'Tokens', ...axisCommon },
          { type: 'value', name: '费用', splitLine: { show: false }, axisLabel: { color: chartTextColor } },
        ],
        series: [
          {
            name: 'Token',
            type: 'bar',
            data: points.map((p) => p.total_tokens),
            itemStyle: { color: '#2563eb', borderRadius: [3, 3, 0, 0] },
            barMaxWidth: 14,
            tooltip: { valueFormatter: (v) => fmtTokens(Number(v)) },
          },
          {
            name: '费用',
            type: 'line',
            yAxisIndex: 1,
            smooth: true,
            data: points.map((p) => costNumber(p.cost_usd, cc)),
            itemStyle: { color: '#f59e0b' },
            tooltip: { valueFormatter: (v) => fmtCostNumber(Number(v), cc) },
          },
        ],
      }
    }

    const points = vd?.dash.trend ?? []
    const days = points.map((p) => p.day.slice(5))

    if (effectiveTrendMode === 'breakdown') {
      return {
        tooltip: {
          trigger: 'axis',
          axisPointer: { type: 'shadow' },
          valueFormatter: (v) => fmtTokens(Number(v)),
        },
        legend: { data: ['未缓存输入', '缓存命中', '输出'], textStyle: { color: chartTextColor } },
        grid: { left: 64, right: 24, top: 32, bottom: 26 },
        xAxis: { type: 'category', data: days, axisLabel: { color: chartTextColor } },
        yAxis: [{ type: 'value', name: 'Tokens', ...axisCommon }],
        series: [
          {
            name: '未缓存输入',
            type: 'bar',
            stack: 'tok',
            data: points.map((p) => Math.max(0, p.prompt_tokens - Math.min(p.cached_tokens, p.prompt_tokens))),
            itemStyle: { color: '#2563eb' },
          },
          {
            name: '缓存命中',
            type: 'bar',
            stack: 'tok',
            data: points.map((p) => Math.min(p.cached_tokens, p.prompt_tokens)),
            itemStyle: { color: '#10b981' },
          },
          {
            name: '输出',
            type: 'bar',
            stack: 'tok',
            data: points.map((p) => p.completion_tokens),
            itemStyle: { color: '#f59e0b', borderRadius: [3, 3, 0, 0] },
          },
        ],
      }
    }

    if (effectiveTrendMode === 'calls') {
      return {
        tooltip: {
          trigger: 'axis',
          valueFormatter: (v) => `${Number(v)} 次`,
        },
        grid: { left: 56, right: 24, top: 24, bottom: 26 },
        xAxis: { type: 'category', data: days, axisLabel: { color: chartTextColor } },
        yAxis: [{ type: 'value', name: '次数', minInterval: 1, ...axisCommon }],
        series: [
          {
            name: '调用次数',
            type: 'line',
            smooth: true,
            data: points.map((p) => p.record_count),
            itemStyle: { color: '#8b5cf6' },
            areaStyle: { color: 'rgba(139, 92, 246, 0.16)' },
          },
        ],
      }
    }

    return {
      tooltip: { trigger: 'axis' },
      legend: { data: ['总Token', '费用'], textStyle: { color: chartTextColor } },
      grid: { left: 64, right: 64, top: 32, bottom: 26 },
      xAxis: { type: 'category', data: days, axisLabel: { color: chartTextColor } },
      yAxis: [
        { type: 'value', name: 'Tokens', ...axisCommon },
        { type: 'value', name: '费用', splitLine: { show: false }, axisLabel: { color: chartTextColor } },
      ],
      series: [
        {
          name: '总Token',
          type: 'bar',
          data: points.map((p) => p.total_tokens),
          itemStyle: { color: '#2563eb', borderRadius: [3, 3, 0, 0] },
          tooltip: { valueFormatter: (v) => fmtTokens(Number(v)) },
        },
        {
          name: '费用',
          type: 'line',
          yAxisIndex: 1,
          smooth: true,
          data: points.map((p) => costNumber(p.cost_usd, cc)),
          itemStyle: { color: '#f59e0b' },
          tooltip: { valueFormatter: (v) => fmtCostNumber(Number(v), cc) },
        },
      ],
    }
  }, [vd, isToday, effectiveTrendMode, cc, chartTextColor, chartSplitColor])

  // ── 2) Token 构成环形图 ──
  const compositionOption = useMemo<EChartsOption>(() => {
    const items = [
      { name: '未缓存输入', value: metrics.uncached, itemStyle: { color: '#2563eb' } },
      { name: '缓存命中', value: metrics.cached, itemStyle: { color: '#10b981' } },
      { name: '输出', value: metrics.completion, itemStyle: { color: '#f59e0b' } },
    ].filter((x) => x.value > 0)

    return {
      tooltip: {
        trigger: 'item',
        formatter: (p: unknown) => {
          const item = p as { name?: string; value?: number; percent?: number }
          return `${item.name ?? ''}<br/>${fmtTokens(item.value ?? 0)} (${item.percent ?? 0}%)`
        },
      },
      legend: {
        bottom: 0,
        textStyle: { color: chartTextColor, fontSize: 12 },
      },
      series: [
        {
          name: 'Token 构成',
          type: 'pie',
          radius: ['48%', '72%'],
          center: ['50%', '44%'],
          avoidLabelOverlap: true,
          label: { show: false },
          data: items,
        },
      ],
    }
  }, [metrics, chartTextColor])

  // ── 按维度取桶 ──
  const allSources = vd?.sources ?? []
  const panelSources = source ? allSources.filter((s) => s.key === source) : allSources

  const bucketsFor = useCallback(
    (dim: DimKey): DistBucket[] => {
      if (!vd) return []
      switch (dim) {
        case 'model':
          return vd.dash.by_model ?? []
        case 'provider':
          return vd.dash.by_provider ?? []
        case 'project':
          return vd.dash.by_project ?? []
        case 'source':
          return panelSources
      }
    },
    [vd, panelSources],
  )

  const bucketDisplayName = useCallback((dim: DimKey, key: string): string => {
    if (dim === 'source') return sourceLabel(key)
    if (dim === 'project') return shortProjectName(key)
    return key
  }, [])

  const metricVal = useCallback(
    (b: DistBucket, metric: MetricKey): number => {
      if (metric === 'cost') return costNumber(b.cost_usd, cc)
      if (metric === 'calls') return b.record_count
      return b.total_tokens
    },
    [cc],
  )

  // ── 3) 多维占比环形图（模型 / 软件 / 厂商 / 项目 × Token / 费用 / 次数） ──
  const distPieData = useMemo(() => {
    const raw = bucketsFor(distDim)
      .map((b) => ({
        rawKey: b.key,
        name: bucketDisplayName(distDim, b.key),
        value: metricVal(b, distMetric),
      }))
      .filter((x) => x.value > 0)
      .sort((a, b) => b.value - a.value)

    if (raw.length <= 6) return raw
    const top = raw.slice(0, 6)
    const restVal = raw.slice(6).reduce((acc, x) => acc + x.value, 0)
    return [...top, { rawKey: '__other__', name: `其他 (${raw.length - 6})`, value: restVal }]
  }, [bucketsFor, bucketDisplayName, metricVal, distDim, distMetric])

  const distPieOption = useMemo<EChartsOption>(() => {
    return {
      color: PALETTE,
      tooltip: {
        trigger: 'item',
        formatter: (p: unknown) => {
          const item = p as { name?: string; value?: number; percent?: number; data?: { rawKey?: string } }
          const full =
            distDim === 'project' && item.data?.rawKey && item.data.rawKey !== '__other__'
              ? item.data.rawKey
              : item.name ?? ''
          const formatted =
            distMetric === 'cost'
              ? fmtCostNumber(item.value ?? 0, cc)
              : distMetric === 'calls'
                ? `${item.value ?? 0} 次`
                : fmtTokens(item.value ?? 0)
          return `${full}<br/>${formatted} (${item.percent ?? 0}%)`
        },
      },
      legend: {
        type: 'scroll',
        orient: 'vertical',
        right: 4,
        top: 'middle',
        textStyle: { color: chartTextColor, fontSize: 12 },
        formatter: (name: string) => (name.length > 18 ? `${name.slice(0, 17)}…` : name),
      },
      series: [
        {
          name: '多维占比',
          type: 'pie',
          radius: ['46%', '72%'],
          center: ['33%', '50%'],
          avoidLabelOverlap: true,
          label: { show: false },
          data: distPieData,
        },
      ],
    }
  }, [distPieData, distDim, distMetric, cc, chartTextColor])

  const handleDistPieClick = useCallback(
    (params: unknown) => {
      if (distDim !== 'source') return
      const key = (params as { data?: { rawKey?: string } })?.data?.rawKey
      if (!key || key === '__other__') return
      setSource((prev) => (prev === key ? '' : key))
    },
    [distDim],
  )

  // ── 4) 多维排行列表 ──
  const rankRows = useMemo(() => {
    const list = bucketsFor(rankDim)
    return [...list].sort((a, b) => metricVal(b, rankMetric) - metricVal(a, rankMetric))
  }, [bucketsFor, metricVal, rankDim, rankMetric])

  const rankTotal = useMemo(
    () => rankRows.reduce((acc, b) => acc + metricVal(b, rankMetric), 0),
    [rankRows, metricVal, rankMetric],
  )
  const rankMax = useMemo(
    () => Math.max(1e-9, ...rankRows.map((b) => metricVal(b, rankMetric))),
    [rankRows, metricVal, rankMetric],
  )

  /**
   * 标签栏键: 历史全部来源 ∪ 当前时间段有数据的来源。
   * 必须用全量列表 —— 否则跨天/换时间段后, 没数据的软件连标签一起消失,
   * 用户会以为数据丢了(实际只是不在当前时间段)。
   */
  const chipKeys = (() => {
    const inRange = allSources.map((s) => s.key)
    const known = vd?.dash.sources_all ?? []
    const extra = known.filter((k) => !inRange.includes(k)).sort()
    return [...inRange, ...extra]
  })()

  /** 正在运行的自动检测通道(可叠加) */
  const hmReady = !!(vd?.hmStatus?.started && !vd?.hmStatus?.error)
  const miReady = !!(vd?.miStatus?.started && !vd?.miStatus?.error)
  const zcReady = !!(vd?.zcStatus?.started && !vd?.zcStatus?.error)
  const dbAgentReady = !!(vd?.dbStatus?.started && vd?.dbStatus?.mode === 'agent' && !vd?.dbStatus?.error)
  const dbLocalReady = !!(vd?.dbStatus?.started && vd?.dbStatus?.mode === 'local' && !vd?.dbStatus?.error)
  const dbProxyReady = !!(monitoring && vd?.dbStatus?.started && !vd?.dbStatus?.error)
  const agReady = !!(vd?.agStatus?.started && !vd?.agStatus?.error)
  const qdReady = !!(vd?.qdStatus?.started && !vd?.qdStatus?.error)
  const trReady = !!(vd?.trStatus?.started && !vd?.trStatus?.error)
  const cuReady = !!(vd?.cuStatus?.started && !vd?.cuStatus?.error)
  const activeChannels = [
    monitoring ? 'DSH' : null,
    vd?.ccStatus?.started ? 'Claude Code' : null,
    vd?.cxStatus?.started ? 'Codex' : null,
    vd?.wbStatus?.started ? 'WorkBuddy' : null,
    hmReady ? 'Hermes Agent' : null,
    miReady ? 'MiMo Code' : null,
    zcReady ? 'ZCode' : null,
    dbAgentReady || dbLocalReady ? '豆包' : null,
    agReady ? 'Antigravity' : null,
    qdReady ? 'Qoder' : null,
    trReady ? 'Trae' : null,
    cuReady ? 'Cursor' : null,
  ].filter((x): x is string => x !== null)

  return (
    <div className="page dash-page">
      {/* ── 检测状态横幅 ── */}
      <div className={`monitor-bar ${activeChannels.length > 0 ? 'on' : 'off'}`}>
        <span className="dot" />
        <div className="monitor-hover-wrap" tabIndex={0}>
          <div className="monitor-summary">
            <strong className="monitor-channels">
              {activeChannels.length
                ? `${activeChannels.join(' + ')} 自动检测中`
                : '检测服务未运行'}
            </strong>
            {lastUpdated && (
              <span className="monitor-refresh">
                {POLL_MS / 1000}s 刷新 · {fmtClock(lastUpdated)}
              </span>
            )}
            {!monitoring && vd?.status?.error && (
              <span className="monitor-warn-pill">⚠ 本地代理未启动</span>
            )}
          </div>
          <div className="monitor-popover" role="tooltip">
            <div className="monitor-popover-head">
              <strong>
                {activeChannels.length
                  ? `自动检测中（${activeChannels.length} 个通道）`
                  : '检测服务未运行'}
              </strong>
              {lastUpdated && (
                <span className="muted">
                  每 {POLL_MS / 1000}s 自动刷新 · 更新于 {fmtClock(lastUpdated)}
                </span>
              )}
            </div>
            {activeChannels.length > 0 && (
              <div className="monitor-popover-chips">
                {activeChannels.map((ch) => (
                  <span key={ch} className="monitor-popover-chip">
                    {ch}
                  </span>
                ))}
              </div>
            )}
            {!monitoring && vd?.status?.error && (
              <div className="monitor-popover-warn">
                本地代理/上报未启动：{vd.status.error}
              </div>
            )}
          </div>
        </div>
        <div className="seg">
          {RANGES.map((r) => (
            <button
              key={r.key}
              className={`seg-btn ${range === r.key ? 'active' : ''}`}
              onClick={() => setRange(r.key)}
            >
              {r.label}
            </button>
          ))}
        </div>
      </div>

      {/* ── 采集来源(软件)筛选标签 ── */}
      <div className="src-bar">
        <span className="src-label">采集来源</span>
        <button
          className={`src-chip ${source === '' ? 'active' : ''}`}
          onClick={() => setSource('')}
        >
          全部
        </button>
        {chipKeys.map((k) => {
          const bucket = allSources.find((s) => s.key === k)
          const tokens = bucket?.total_tokens ?? 0
          const isEmpty = tokens === 0
          return (
            <button
              key={k}
              className={`src-chip ${source === k ? 'active' : ''} ${isEmpty ? 'empty' : ''}`}
              onClick={() => setSource(k)}
              title={
                isEmpty
                  ? `${sourceLabel(k)}：${rangeLabel}无数据（历史有记录，可切换到「全部」查看）`
                  : `${bucket?.record_count ?? 0} 条记录 · ${rangeLabel}`
              }
            >
              {sourceLabel(k)}
              <em>{fmtTokens(tokens)}</em>
            </button>
          )
        })}
        {vd && chipKeys.length === 0 && (
          <span className="muted">暂无来源数据</span>
        )}
      </div>

      {error && (
        <div className="error-box">
          加载失败: {error}
          {vd && <span className="muted">（下方为上次成功加载的数据）</span>}
        </div>
      )}

      {vd && (
        <>
          {/* ── 核心大数字区 ── */}
          <div className="hero-grid">
            <div className="hero-card hero-main">
              <div className="hero-label">{rangeLabel}总Token</div>
              <div className="hero-value">{fmtTokens(o?.total_tokens)}</div>
              <div className="hero-sub">
                输入 {fmtTokens(o?.prompt_tokens)} · 输出 {fmtTokens(o?.completion_tokens)}
                {o && o.cached_tokens > 0 && ` · 缓存 ${fmtTokens(o.cached_tokens)}`}
              </div>
            </div>
            <div className="hero-card">
              <div className="hero-label">{rangeLabel}估算费用</div>
              <div className="hero-value accent-value">{displayCost(o?.cost_usd, cc)}</div>
              <div className="hero-sub">
                {o && o.cost_usd === null
                  ? '单价缺失→仅按官方费用计'
                  : !isToday && metrics.avgCostPerDay !== null
                    ? `日均 ${displayCost(metrics.avgCostPerDay, cc)} · ${cc.display}`
                    : `成本口径: ${cc.display}`}
              </div>
            </div>
            <div className="hero-card">
              <div className="hero-label">上报次数</div>
              <div className="hero-value">{o?.record_count ?? 0}</div>
              <div className="hero-sub">
                覆盖 {o?.day_count ?? 0} 天
                {metrics.avgPerCall !== null && ` · 均 ${fmtTokens(metrics.avgPerCall)}/次`}
              </div>
            </div>
            <div className="hero-card">
              <div className="hero-label">使用模型</div>
              <div className="hero-value">{o?.model_count ?? 0}</div>
              <div className="hero-sub">
                {o?.provider_count ?? 0} 家厂商
                {metrics.cacheRate !== null && ` · 缓存 ${metrics.cacheRate.toFixed(1)}%`}
              </div>
            </div>
          </div>

          {/* ── 主趋势图（多视角切换） ── */}
          <div className="panel">
            <div className="panel-head">
              <h3>{isToday ? '今日 24 小时用量' : `${rangeLabel}用量趋势`}</h3>
              <div className="seg seg-sm">
                <button
                  className={`seg-btn ${effectiveTrendMode === 'overview' ? 'active' : ''}`}
                  onClick={() => setTrendMode('overview')}
                >
                  Token + 费用
                </button>
                {!isToday && (
                  <button
                    className={`seg-btn ${effectiveTrendMode === 'breakdown' ? 'active' : ''}`}
                    onClick={() => setTrendMode('breakdown')}
                  >
                    构成堆叠
                  </button>
                )}
                <button
                  className={`seg-btn ${effectiveTrendMode === 'calls' ? 'active' : ''}`}
                  onClick={() => setTrendMode('calls')}
                >
                  调用次数
                </button>
              </div>
            </div>
            {isToday && vd.hourly.length === 0 && (
              <p className="muted">今日暂无上报——把程序里的调用 POST 到收集地址即可自动点亮此图</p>
            )}
            <Chart option={trendOption} height={260} />
          </div>

          {/* ── 结构与多维分布分析（双栏） ── */}
          <div className="dash-analytics-grid">
            {/* 左：Token 构成环形图 + 效率指标 */}
            <div className="panel">
              <div className="panel-head">
                <h3>Token 结构与效率</h3>
                <span className="muted" style={{ fontSize: 12 }}>
                  {rangeLabel}
                </span>
              </div>
              {metrics.total === 0 ? (
                <p className="muted">暂无数据</p>
              ) : (
                <Chart option={compositionOption} height={210} />
              )}
              <div className="kpi-strip">
                <div className="kpi-pill">
                  <span className="kpi-pill-label">缓存命中率</span>
                  <span className="kpi-pill-val">
                    {metrics.cacheRate !== null ? `${metrics.cacheRate.toFixed(1)}%` : '-'}
                  </span>
                  <span className="kpi-pill-sub">缓存 / 输入</span>
                </div>
                <div className="kpi-pill">
                  <span className="kpi-pill-label">单次均耗</span>
                  <span className="kpi-pill-val">{fmtTokens(metrics.avgPerCall)}</span>
                  <span className="kpi-pill-sub">Tokens / 次</span>
                </div>
                <div className="kpi-pill">
                  <span className="kpi-pill-label">日均消耗</span>
                  <span className="kpi-pill-val">{fmtTokens(metrics.avgPerDay)}</span>
                  <span className="kpi-pill-sub">
                    {metrics.avgCostPerDay !== null ? displayCost(metrics.avgCostPerDay, cc) : 'Tokens / 天'}
                  </span>
                </div>
                <div className="kpi-pill">
                  <span className="kpi-pill-label">输入 / 输出比</span>
                  <span className="kpi-pill-val">
                    {metrics.ioRatio !== null ? `${metrics.ioRatio.toFixed(1)} : 1` : '-'}
                  </span>
                  <span className="kpi-pill-sub">Prompt : Out</span>
                </div>
              </div>
            </div>

            {/* 右：多维占比环形图（模型 / 软件 / 厂商 / 项目 × Token / 费用 / 次数） */}
            <div className="panel">
              <div className="panel-head">
                <h3>多维占比分布</h3>
                <div className="panel-tools">
                  <div className="seg seg-sm">
                    {DIM_OPTIONS.map((d) => (
                      <button
                        key={d.key}
                        className={`seg-btn ${distDim === d.key ? 'active' : ''}`}
                        onClick={() => setDistDim(d.key)}
                      >
                        {d.label}
                      </button>
                    ))}
                  </div>
                  <div className="seg seg-sm">
                    {METRIC_OPTIONS.map((m) => (
                      <button
                        key={m.key}
                        className={`seg-btn ${distMetric === m.key ? 'active' : ''}`}
                        onClick={() => setDistMetric(m.key)}
                      >
                        {m.label}
                      </button>
                    ))}
                  </div>
                </div>
              </div>
              {distPieData.length === 0 ? (
                <p className="muted">当前筛选下该维度暂无数据</p>
              ) : (
                <Chart
                  option={distPieOption}
                  height={280}
                  onEvents={distDim === 'source' ? { click: handleDistPieClick } : undefined}
                />
              )}
            </div>
          </div>

          {/* ── 使用日历点状图（按月查看每天使用强度） ── */}
          <CalendarHeatmap
            data={vd.dailyAll}
            cc={cc}
            sourceTitle={source ? sourceLabel(source) : ''}
          />

          {/* ── 按时段 7×24 热力图（周一~周日 × 0~23 时） ── */}
          <WeekdayHourHeatmap data={vd.hourly} cc={cc} rangeLabel={rangeLabel} />

          {/* ── 多维用量排行（模型 / 软件 / 厂商 / 项目） ── */}
          <div className="panel">
            <div className="panel-head">
              <h3>
                {rankDim === 'source' && source
                  ? `${sourceLabel(source)} 用量`
                  : `按${DIM_OPTIONS.find((d) => d.key === rankDim)?.label ?? ''}排行`}
                <span className="rank-head-meta">（{rangeLabel}）</span>
              </h3>
              <div className="panel-tools">
                <div className="seg seg-sm">
                  {DIM_OPTIONS.map((d) => (
                    <button
                      key={d.key}
                      className={`seg-btn ${rankDim === d.key ? 'active' : ''}`}
                      onClick={() => setRankDim(d.key)}
                    >
                      {d.label}
                    </button>
                  ))}
                </div>
                <div className="seg seg-sm">
                  {METRIC_OPTIONS.map((m) => (
                    <button
                      key={m.key}
                      className={`seg-btn ${rankMetric === m.key ? 'active' : ''}`}
                      onClick={() => setRankMetric(m.key)}
                    >
                      按{m.label}
                    </button>
                  ))}
                </div>
              </div>
            </div>
            {rankRows.length === 0 ? (
              <p className="muted">
                {rankDim === 'source' && source
                  ? `${sourceLabel(source)} 在「${rangeLabel}」范围内没有记录 —— 数据可能仍在，试试切换到「全部」时间段。`
                  : '暂无数据'}
              </p>
            ) : (
              <div className="rank-list">
                {rankRows.map((item) => {
                  const val = metricVal(item, rankMetric)
                  const pct = rankTotal > 0 ? (val / rankTotal) * 100 : 0
                  const barPct = (val / rankMax) * 100
                  const clickable = rankDim === 'source'
                  return (
                    <div
                      className="rank-row"
                      key={item.key}
                      onClick={
                        clickable ? () => setSource(source === item.key ? '' : item.key) : undefined
                      }
                      style={clickable ? { cursor: 'pointer' } : undefined}
                      title={
                        clickable
                          ? '点击筛选该来源'
                          : rankDim === 'project'
                            ? item.key
                            : undefined
                      }
                    >
                      <div className="rank-head">
                        <span className="rank-name">
                          {bucketDisplayName(rankDim, item.key)}
                          {clickable && source === item.key && <span className="tag">筛选中</span>}
                        </span>
                        <span className="rank-num">
                          {rankMetric === 'cost'
                            ? displayCost(item.cost_usd, cc)
                            : rankMetric === 'calls'
                              ? `${item.record_count} 次`
                              : fmtTokens(item.total_tokens)}
                          <em>
                            {pct.toFixed(1)}%
                            {rankMetric !== 'cost' && ` · ${displayCost(item.cost_usd, cc)}`}
                            {rankMetric === 'cost' && ` · ${fmtTokens(item.total_tokens)}`}
                          </em>
                        </span>
                      </div>
                      <div className="rank-bar-bg">
                        <div className="rank-bar" style={{ width: `${Math.max(barPct, 0.5)}%` }} />
                      </div>
                      <div className="rank-foot">
                        {item.record_count} 次记录
                        {item.record_count > 0 &&
                          ` · 均 ${fmtTokens(Math.round(item.total_tokens / item.record_count))} Token/次`}
                      </div>
                    </div>
                  )
                })}
              </div>
            )}
          </div>

          {/* ── 最近检测实时流 ── */}
          <div className="panel">
            <h3>最近检测到（自动刷新）</h3>
            {vd.recent.length === 0 ? (
              <p className="muted">还没有记录。到「上报」页测试，或在本机程序调用后把用量 POST 到收集地址。</p>
            ) : (
              <table className="data-table recent-table">
                <tbody>
                  {vd.recent.map((r, idx) => (
                    <tr key={r.id} className={idx === 0 ? 'fresh' : ''}>
                      <td className="num time">{fmtDateCol(r.recorded_at)}</td>
                      <td className="recent-model">
                        {r.provider_code && (
                          <>
                            <span className="provider">{r.provider_code}</span>{' '}
                          </>
                        )}
                        {r.model_name}
                      </td>
                      <td className="num recent-tokens">
                        ↑{fmtTokens(r.prompt_tokens)} ↓{fmtTokens(r.completion_tokens)}
                      </td>
                      <td className="num">{displayCost(r.cost_usd, cc)}</td>
                      <td>
                        <span className={`tag ${r.source === 'dsh' ? 'tag-project' : ''}`}>
                          {sourceShort(r.source)}
                        </span>
                        {r.cost_source === 'computed' && <span className="tag">估算</span>}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>

          {/* ── 自动检测通道状态 ── */}
          <div className="panel">
            <h3>自动检测通道</h3>
            <div className="muted" style={{ marginBottom: 8 }}>
              零配置：应用启动后每 3 秒增量读取本地用量文件并自动入库，重启不会重复计数。
            </div>
            <p className={vd.ccStatus?.started ? 'ok-text' : 'warn-text'}>
              {vd.ccStatus?.started ? '✓' : '✗'} <strong>Claude Code</strong>{' '}
              {vd.ccStatus?.started ? (
                <>
                  运行中 · <code>{vd.ccStatus.claude_home}\projects\**\*.jsonl</code>
                </>
              ) : (
                <>未启动{vd.ccStatus?.error ? ` · ${vd.ccStatus.error}` : ''}</>
              )}
            </p>
            <p className={vd.cxStatus?.started ? 'ok-text' : 'warn-text'}>
              {vd.cxStatus?.started ? '✓' : '✗'} <strong>Codex</strong>{' '}
              {vd.cxStatus?.started ? (
                <>
                  运行中 · <code>{vd.cxStatus.codex_home}\sessions\**\rollout-*.jsonl</code>
                </>
              ) : (
                <>未启动{vd.cxStatus?.error ? ` · ${vd.cxStatus.error}` : ''}</>
              )}
            </p>
            <p className={vd.wbStatus?.started ? 'ok-text' : 'warn-text'}>
              {vd.wbStatus?.started ? '✓' : '✗'} <strong>WorkBuddy</strong>{' '}
              {vd.wbStatus?.started ? (
                <>
                  运行中 · <code>{vd.wbStatus.workbuddy_home}\projects\**\*.jsonl</code>
                </>
              ) : (
                <>未启动{vd.wbStatus?.error ? ` · ${vd.wbStatus.error}` : ''}</>
              )}
            </p>
            <p className={hmReady ? 'ok-text' : 'warn-text'}>
              {hmReady ? '✓' : '⚠'} <strong>Hermes Agent</strong>{' '}
              {hmReady ? (
                <>
                  运行中 · <code>{vd.hmStatus?.state_db}</code>
                  <span className="muted">（累计计数取增量，含 profiles/*）</span>
                </>
              ) : vd.hmStatus?.started ? (
                <>
                  {vd.hmStatus?.error ?? '未找到 state.db'}
                  <span className="muted">
                    （免安装版：先启动 Hermes 即会自动识别，或在「设置 → Hermes Agent 数据目录」固化路径）
                  </span>
                </>
              ) : (
                <>未启动{vd.hmStatus?.error ? ` · ${vd.hmStatus.error}` : ''}</>
              )}
            </p>
            <p className={miReady ? 'ok-text' : 'warn-text'}>
              {miReady ? '✓' : '✗'} <strong>MiMo Code</strong>{' '}
              {miReady ? (
                <>
                  运行中 · <code>{vd.miStatus?.db_path}</code>
                  <span className="muted">（读取 assistant 消息的 tokens）</span>
                </>
              ) : (
                <>未启动{vd.miStatus?.error ? ` · ${vd.miStatus.error}` : ''}</>
              )}
            </p>
            <p className={zcReady ? 'ok-text' : 'warn-text'}>
              {zcReady ? '✓' : '✗'} <strong>ZCode</strong>{' '}
              {zcReady ? (
                <>
                  运行中 · <code>{vd.zcStatus?.db_path}</code>
                  <span className="muted">（读取 model_usage，含重试）</span>
                </>
              ) : (
                <>未启动{vd.zcStatus?.error ? ` · ${vd.zcStatus.error}` : ''}</>
              )}
            </p>
            <p className={dbAgentReady || dbLocalReady || dbProxyReady ? 'ok-text' : 'warn-text'}>
              {dbAgentReady || dbLocalReady || dbProxyReady ? '✓' : '⚠'} <strong>豆包 (Doubao / 火山方舟)</strong>{' '}
              {dbAgentReady ? (
                <>
                  运行中 · <code>{vd.dbStatus?.doubao_home}</code>
                  <span className="muted">
                    （已发现 {vd.dbStatus?.agent_sessions ?? 0} 个 Agent 编程会话轨迹，增量正文估算 + 火山方舟代理{' '}
                    {vd.status?.base_url ?? 'http://127.0.0.1:8765'}/doubao）
                  </span>
                </>
              ) : dbLocalReady ? (
                <>
                  运行中 · <code>{vd.dbStatus?.doubao_home}</code>
                  <span className="muted">（本地 JSONL + 火山方舟代理 {vd.status?.base_url ?? 'http://127.0.0.1:8765'}/doubao）</span>
                </>
              ) : dbProxyReady ? (
                <>
                  代理就绪 · <code>{vd.status?.base_url ?? 'http://127.0.0.1:8765'}/doubao</code>
                  <span className="muted">
                    {vd.dbStatus?.desktop_detected
                      ? '（已检测到豆包桌面端，普通聊天库已加密；使用 Agent 编程模式或火山方舟代理会自动入账）'
                      : '（把火山方舟 base_url 指向该地址即可自动统计）'}
                  </span>
                </>
              ) : (
                <>未就绪{vd.dbStatus?.error ? ` · ${vd.dbStatus.error}` : ''}</>
              )}
            </p>
            <p className={agReady ? 'ok-text' : 'warn-text'}>
              {agReady ? '✓' : '✗'} <strong>Antigravity</strong>{' '}
              {agReady ? (
                <>
                  运行中 · <code>{vd.agStatus?.home}\brain</code>
                  <span className="muted">（已发现 {vd.agStatus?.transcript_count ?? 0} 个会话 transcript.jsonl）</span>
                </>
              ) : (
                <>未启动{vd.agStatus?.error ? ` · ${vd.agStatus.error}` : ''}</>
              )}
            </p>
            <p className={qdReady ? 'ok-text' : 'warn-text'}>
              {qdReady ? '✓' : '✗'} <strong>Qoder</strong>{' '}
              {qdReady ? (
                <>
                  运行中 · <code>{vd.qdStatus?.db_path || vd.qdStatus?.home}</code>
                </>
              ) : (
                <>未启动{vd.qdStatus?.error ? ` · ${vd.qdStatus.error}` : ''}</>
              )}
            </p>
            <p className={trReady ? 'ok-text' : 'warn-text'}>
              {trReady ? '✓' : '✗'} <strong>Trae</strong>{' '}
              {trReady ? (
                <>
                  已检测到安装 · <code>{vd.trStatus?.db_path || vd.trStatus?.home}</code>
                  <span className="muted">
                    （Trae 本地 ai-agent 数据库与日志已加密不含明文 Token；自定义模型可填代理 {vd.status?.base_url ?? 'http://127.0.0.1:8765'}）
                  </span>
                </>
              ) : (
                <>未启动{vd.trStatus?.error ? ` · ${vd.trStatus.error}` : ''}</>
              )}
            </p>
            <p className={cuReady ? 'ok-text' : 'warn-text'}>
              {cuReady ? '✓' : '✗'} <strong>Cursor</strong>{' '}
              {cuReady ? (
                <>
                  运行中 · <code>{vd.cuStatus?.db_path || vd.cuStatus?.home}</code>
                </>
              ) : (
                <>未启动{vd.cuStatus?.error ? ` · ${vd.cuStatus.error}` : ''}</>
              )}
            </p>
          </div>
        </>
      )}
      {!vd && !error && <p className="loading">加载中…</p>}
    </div>
  )
}

function shortProjectName(raw: string): string {
  const cleaned = raw.replace(/[\\/]+$/, '')
  const parts = cleaned.split(/[\\/]/).filter(Boolean)
  if (parts.length <= 2) return cleaned || raw
  return `…/${parts.slice(-2).join('/')}`
}

function fmtDateCol(iso: string): string {
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  const pad = (x: number) => String(x).padStart(2, '0')
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
}
