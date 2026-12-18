import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import type { EChartsOption } from 'echarts'
import {
  Activity,
  AlertTriangle,
  ArrowRight,
  Coins,
  Compass,
  FileBarChart2,
  Filter,
  Flame,
  Sparkles,
  TrendingDown,
  TrendingUp,
  X,
  Zap,
} from 'lucide-react'

import {
  antigravityStatus,
  claudeCodeStatus,
  codexStatus,
  collectorStatus,
  cursorStatus,
  doubaoStatus,
  getAnalyticsInsights,
  getDailyTrend,
  getDashboard,
  getHourlyTrend,
  getSettings,
  hermesStatus,
  listPrices,
  listRecords,
  mimoStatus,
  qoderStatus,
  traeStatus,
  workbuddyStatus,
  zcodeStatus,
  type AnalyticsInsights,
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
  type ModelPrice,
  type RecordFilter,
  type SettingsView,
  type TrendPoint,
  type UsageRecord,
  type WorkBuddyWatcherInfo,
  type ZcodeWatcherInfo,
} from '../api/client'
import {
  CacheRateComparison,
  ModelCostSimulator,
  ModelEfficiencyScatter,
  TokenFlowSankey,
} from '../components/AnalyticsCharts'
import CalendarHeatmap from '../components/CalendarHeatmap'
import Chart from '../components/Chart'
import DrilldownDrawer, { type DrawerState } from '../components/DrilldownDrawer'
import ModelUsage from '../components/ModelUsage'
import ReportModal from '../components/ReportModal'
import Sparkline from '../components/Sparkline'
import WeekdayHourHeatmap from '../components/WeekdayHourHeatmap'
import {
  costNumber,
  daysAgoLocal,
  displayCost,
  escapeHtml,
  fmtClock,
  fmtCostNumber,
  fmtDate,
  fmtTokens,
  localDateStr,
  sourceLabel,
  sourceShort,
  todayLocal,
} from '../utils/format'
import { BENTO_PALETTE, glassTooltip, vLinear } from '../utils/chartTheme'
import { useIsDark } from '../utils/theme'

export type AnalyticsView = 'overview' | 'models' | 'cost' | 'sessions' | 'patterns'

const POLL_MS = 5000

type RangeKey = 'today' | 'yesterday' | '7' | '30' | 'month' | '' | 'custom'

const RANGES: { key: RangeKey; label: string }[] = [
  { key: 'today', label: '今日' },
  { key: 'yesterday', label: '昨日' },
  { key: '7', label: '近7天' },
  { key: '30', label: '近30天' },
  { key: 'month', label: '本月' },
  { key: '', label: '全部' },
  { key: 'custom', label: '自定义' },
]

const VIEW_META: Record<AnalyticsView, { title: string; desc: string }> = {
  overview: { title: '总览仪表盘', desc: '核心指标、环比趋势与多维分布一屏掌握' },
  models: { title: '模型用量', desc: '按模型查看 Token 构成、调用次数、缓存命中与费用明细' },
  cost: { title: '成本与效率', desc: '缓存省钱审计、Token 流向桑基图与模型性价比象限' },
  sessions: { title: '会话与项目', desc: '高耗会话上下文膨胀诊断与项目维度归因' },
  patterns: { title: '时间与习惯', desc: '年度活跃日历、7×24 时段热力与工作日/周末规律' },
}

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

const PALETTE = BENTO_PALETTE

interface ViewData {
  dash: DashboardData
  insights: AnalyticsInsights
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
  sources: DistBucket[]
}

export default function Dashboard({
  view = 'overview',
  onChangeView,
  onOpenSettings,
}: {
  view?: AnalyticsView
  onChangeView?: (v: AnalyticsView) => void
  onOpenSettings?: () => void
}) {
  const [vd, setVd] = useState<ViewData | null>(null)
  const [settings, setSettings] = useState<SettingsView>({
    display_currency: 'CNY',
    usd_cny_rate: 7.1,
    collector_upstream: 'https://api.deepseek.com',
    hermes_home: '',
    monthly_budget_usd: null,
    daily_budget_usd: null,
    theme: 'system',
  })

  // ── 全局多维筛选条件 ──
  const [range, setRange] = useState<RangeKey>('7')
  const [customFrom, setCustomFrom] = useState<string>(() => daysAgoLocal(6))
  const [customTo, setCustomTo] = useState<string>(() => todayLocal())
  const [source, setSource] = useState('')
  const [modelFilter, setModelFilter] = useState('')
  const [projectFilter, setProjectFilter] = useState('')

  // ── 图表局部视图状态 ──
  const [trendMode, setTrendMode] = useState<TrendMode>('overview')
  const [distDim, setDistDim] = useState<DimKey>('model')
  const [distMetric, setDistMetric] = useState<MetricKey>('tokens')
  const [rankDim, setRankDim] = useState<DimKey>('project')
  const [rankMetric, setRankMetric] = useState<MetricKey>('tokens')
  const [cacheDim, setCacheDim] = useState<'source' | 'model'>('source')
  const [comparePrev, setComparePrev] = useState(false)
  const [reportOpen, setReportOpen] = useState(false)
  const [prices, setPrices] = useState<ModelPrice[]>([])
  const [drawer, setDrawer] = useState<DrawerState>(null)
  const [error, setError] = useState<string | null>(null)
  const [lastUpdated, setLastUpdated] = useState<Date | null>(null)

  const filterStateRef = useRef({
    range,
    customFrom,
    customTo,
    source,
    modelFilter,
    projectFilter,
  })
  filterStateRef.current = { range, customFrom, customTo, source, modelFilter, projectFilter }

  const isDark = useIsDark()
  const chartTextColor = isDark ? '#8b9bb4' : '#64748b'
  const chartSplitColor = isDark ? 'rgba(255, 255, 255, 0.07)' : 'rgba(15, 23, 42, 0.07)'

  useEffect(() => {
    getSettings().then(setSettings).catch(() => {})
    listPrices().then(setPrices).catch(() => {})
  }, [])

  const buildFilter = useCallback(
    (s: typeof filterStateRef.current): RecordFilter => {
      const f: RecordFilter = {}
      if (s.range === 'today') {
        f.from = todayLocal()
        f.to = todayLocal()
      } else if (s.range === 'yesterday') {
        const y = daysAgoLocal(1)
        f.from = y
        f.to = y
      } else if (s.range === '7' || s.range === '30') {
        f.from = daysAgoLocal(Number(s.range) - 1)
        f.to = todayLocal()
      } else if (s.range === 'month') {
        const now = new Date()
        f.from = localDateStr(new Date(now.getFullYear(), now.getMonth(), 1))
        f.to = todayLocal()
      } else if (s.range === 'custom') {
        if (s.customFrom) f.from = s.customFrom
        if (s.customTo) f.to = s.customTo
      }
      if (s.source) f.source = s.source
      if (s.modelFilter) f.model_name = s.modelFilter
      if (s.projectFilter) f.project = s.projectFilter
      return f
    },
    [],
  )

  const currentFilter = useMemo(
    () => buildFilter({ range, customFrom, customTo, source, modelFilter, projectFilter }),
    [buildFilter, range, customFrom, customTo, source, modelFilter, projectFilter],
  )

  const refresh = useCallback(async () => {
    const cur = filterStateRef.current
    const f = buildFilter(cur)
    const noDateFilter: RecordFilter = {}
    if (cur.source) noDateFilter.source = cur.source
    if (cur.modelFilter) noDateFilter.model_name = cur.modelFilter
    if (cur.projectFilter) noDateFilter.project = cur.projectFilter

    try {
      const [
        dash,
        insights,
        dailyAll,
        hourly,
        rc,
        st,
        ccSt,
        cxSt,
        wbSt,
        hmSt,
        miSt,
        zcSt,
        dbSt,
        agSt,
        qdSt,
        trSt,
        cuSt,
      ] = await Promise.all([
        getDashboard(f),
        getAnalyticsInsights(f),
        getDailyTrend(noDateFilter),
        getHourlyTrend(f),
        listRecords(noDateFilter, 0, 12),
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
        insights,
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
  }, [refresh, range, customFrom, customTo, source, modelFilter, projectFilter])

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

  const rangeLabel =
    range === 'custom'
      ? `${customFrom || '起'} ~ ${customTo || '止'}`
      : RANGES.find((r) => r.key === range)?.label ?? '全部'
  const o = vd?.dash.overview
  const prevO = vd?.insights.previous_overview ?? null
  const isSingleDay = range === 'today' || range === 'yesterday'
  const effectiveTrendMode: TrendMode =
    isSingleDay && trendMode === 'breakdown' ? 'overview' : trendMode

  // ── 效率衍生指标 & 环比 ──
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

    const pctDelta = (cur: number | null | undefined, prev: number | null | undefined) => {
      if (cur === null || cur === undefined || prev === null || prev === undefined) return null
      if (prev <= 0) return cur > 0 ? 100 : null
      return ((cur - prev) / prev) * 100
    }

    const tokenDelta = prevO ? pctDelta(total, prevO.total_tokens) : null
    const costDelta = prevO ? pctDelta(o?.cost_usd ?? 0, prevO.cost_usd ?? 0) : null
    const callsDelta = prevO ? pctDelta(calls, prevO.record_count) : null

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
      tokenDelta,
      costDelta,
      callsDelta,
    }
  }, [o, prevO])

  // ── Sparkline 序列 ──
  const sparkData = useMemo(() => {
    if (isSingleDay) {
      const h = vd?.hourly ?? []
      return {
        tokens: h.map((p) => p.total_tokens),
        cost: h.map((p) => costNumber(p.cost_usd, cc)),
        calls: h.map((p) => p.record_count),
      }
    }
    const t = vd?.dash.trend ?? []
    return {
      tokens: t.map((p) => p.total_tokens),
      cost: t.map((p) => costNumber(p.cost_usd, cc)),
      calls: t.map((p) => p.record_count),
    }
  }, [vd, isSingleDay, cc])

  // ── 本月预算与燃尽预测(基于全量 dailyAll 计算当月累计) ──
  const budgetSummary = useMemo(() => {
    const dailyAll = vd?.dailyAll ?? []
    const now = new Date()
    const ymPrefix = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}`
    const todayKey = todayLocal()
    let monthCostUsd = 0
    let todayCostUsd = 0
    let monthActiveDays = 0
    for (const p of dailyAll) {
      if (p.day.startsWith(ymPrefix)) {
        monthCostUsd += p.cost_usd ?? 0
        if ((p.cost_usd ?? 0) > 0) monthActiveDays += 1
      }
      if (p.day === todayKey) {
        todayCostUsd += p.cost_usd ?? 0
      }
    }
    const dayOfMonth = now.getDate()
    const daysInMonth = new Date(now.getFullYear(), now.getMonth() + 1, 0).getDate()
    const projectedMonthUsd = dayOfMonth > 0 ? (monthCostUsd / dayOfMonth) * daysInMonth : 0
    return {
      monthCostUsd,
      todayCostUsd,
      projectedMonthUsd,
      monthActiveDays,
      dayOfMonth,
      daysInMonth,
    }
  }, [vd?.dailyAll])

  // ── 本地智能洞察(纯规则计算，零联网) ──
  const smartInsights = useMemo(() => {
    const list: { kind: 'info' | 'good' | 'warn'; icon: ReactNode; text: string }[] = []
    if (!vd) return list

    const topModel = vd.dash.by_model[0]
    const topSrc = (source ? vd.sources.filter((s) => s.key === source) : vd.sources)[0]
    if (metrics.tokenDelta !== null && metrics.total > 0) {
      const dir = metrics.tokenDelta >= 0 ? '上升' : '下降'
      const abs = Math.abs(metrics.tokenDelta).toFixed(1)
      const driver = topModel ? `，主力消耗模型为 ${topModel.key}` : ''
      list.push({
        kind: metrics.tokenDelta > 30 ? 'warn' : metrics.tokenDelta < -10 ? 'good' : 'info',
        icon:
          metrics.tokenDelta > 30 ? (
            <Zap size={14} strokeWidth={2.2} />
          ) : metrics.tokenDelta < -10 ? (
            <TrendingDown size={14} strokeWidth={2.2} />
          ) : (
            <TrendingUp size={14} strokeWidth={2.2} />
          ),
        text: `${rangeLabel} Token 用量较上一等长周期${dir} ${abs}%${driver}`,
      })
    } else if (topSrc && metrics.total > 0) {
      const share = ((topSrc.total_tokens / metrics.total) * 100).toFixed(1)
      list.push({
        kind: 'info',
        icon: <Compass size={14} strokeWidth={2.2} />,
        text: `${rangeLabel}主力工具为 ${sourceLabel(topSrc.key)}（占 ${share}%），累计 ${fmtTokens(topSrc.total_tokens)} Tokens`,
      })
    }

    const savedUsd = vd.insights.cache_savings_usd
    if (metrics.cacheRate !== null && metrics.cached > 0) {
      const savedText = savedUsd > 0.0001 ? `，估算已为你节省 ${displayCost(savedUsd, cc)}` : ''
      list.push({
        kind: metrics.cacheRate >= 45 ? 'good' : 'info',
        icon: <Sparkles size={14} strokeWidth={2.2} />,
        text: `缓存命中率 ${metrics.cacheRate.toFixed(1)}%（命中 ${fmtTokens(metrics.cached)} Tokens）${savedText}`,
      })
    }

    const bloated = vd.insights.top_sessions.find((s) => s.max_single_prompt >= 100_000)
    if (bloated) {
      list.push({
        kind: 'warn',
        icon: <Flame size={14} strokeWidth={2.2} />,
        text: `检测到高上下文会话（${sourceLabel(bloated.source)} 单轮峰值 ${fmtTokens(bloated.max_single_prompt)} Tokens），适时新开会话可显著降本`,
      })
    } else if (
      settings.monthly_budget_usd &&
      budgetSummary.projectedMonthUsd > settings.monthly_budget_usd
    ) {
      list.push({
        kind: 'warn',
        icon: <AlertTriangle size={14} strokeWidth={2.2} />,
        text: `按本月当前节奏，月底预计花费 ${displayCost(budgetSummary.projectedMonthUsd, cc)}，已超出月预算 ${displayCost(settings.monthly_budget_usd, cc)}`,
      })
    }

    return list.slice(0, 3)
  }, [vd, metrics, rangeLabel, source, cc, settings.monthly_budget_usd, budgetSummary])

  // ── 工作日 vs 周末对比 ──
  const weekdayVsWeekend = useMemo(() => {
    const pts = vd?.dash.trend ?? []
    let wdTok = 0
    let wdDays = 0
    let weTok = 0
    let weDays = 0
    for (const p of pts) {
      const d = new Date(`${p.day}T12:00:00`)
      if (Number.isNaN(d.getTime())) continue
      const dow = d.getDay()
      if (dow === 0 || dow === 6) {
        weTok += p.total_tokens
        weDays += 1
      } else {
        wdTok += p.total_tokens
        wdDays += 1
      }
    }
    const wdAvg = wdDays > 0 ? Math.round(wdTok / wdDays) : 0
    const weAvg = weDays > 0 ? Math.round(weTok / weDays) : 0
    const total = wdTok + weTok
    return {
      wdTok,
      wdDays,
      wdAvg,
      weTok,
      weDays,
      weAvg,
      wdShare: total > 0 ? (wdTok / total) * 100 : 0,
      weShare: total > 0 ? (weTok / total) * 100 : 0,
    }
  }, [vd?.dash.trend])

  // ── 1) 主趋势图 ──
  const trendOption = useMemo<EChartsOption>(() => {
    const axisCommon = {
      axisLabel: { color: chartTextColor, fontSize: 11.5 },
      splitLine: { lineStyle: { color: chartSplitColor, type: 'dashed' as const } },
    }
    const barGrad = vLinear('#6366f1', 'rgba(99, 102, 241, 0.25)')
    const callsArea = vLinear('rgba(168, 85, 247, 0.28)', 'rgba(168, 85, 247, 0.02)')
    if (isSingleDay) {
      const points = vd?.hourly ?? []
      const labels = points.map((p) => `${Number(p.hour.slice(11))}:00`)
      if (effectiveTrendMode === 'calls') {
        return {
          tooltip: { ...glassTooltip(isDark), trigger: 'axis', valueFormatter: (v) => `${Number(v)} 次` },
          grid: { left: 56, right: 24, top: 24, bottom: 26 },
          xAxis: {
            type: 'category',
            data: labels,
            axisLabel: { interval: 3, color: chartTextColor },
            axisLine: { show: false },
            axisTick: { show: false },
          },
          yAxis: [{ type: 'value', name: '次数', minInterval: 1, ...axisCommon }],
          series: [
            {
              name: '调用次数',
              type: 'line',
              smooth: true,
              showSymbol: false,
              data: points.map((p) => p.record_count),
              itemStyle: { color: '#a855f7' },
              lineStyle: { width: 2.2 },
              areaStyle: { color: callsArea },
            },
          ],
        }
      }
      return {
        tooltip: { ...glassTooltip(isDark), trigger: 'axis' },
        legend: { data: ['Token', '费用'], textStyle: { color: chartTextColor } },
        grid: { left: 64, right: 64, top: 32, bottom: 26 },
        xAxis: {
          type: 'category',
          data: labels,
          axisLabel: { interval: 3, color: chartTextColor },
          axisLine: { show: false },
          axisTick: { show: false },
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
            itemStyle: { color: barGrad, borderRadius: [5, 5, 0, 0] },
            barMaxWidth: 16,
            tooltip: { valueFormatter: (v) => fmtTokens(Number(v)) },
          },
          {
            name: '费用',
            type: 'line',
            yAxisIndex: 1,
            smooth: true,
            showSymbol: false,
            lineStyle: { width: 2.2 },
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
          ...glassTooltip(isDark),
          trigger: 'axis',
          axisPointer: { type: 'shadow' },
          valueFormatter: (v) => fmtTokens(Number(v)),
        },
        legend: { data: ['未缓存输入', '缓存命中', '输出'], textStyle: { color: chartTextColor } },
        grid: { left: 64, right: 24, top: 32, bottom: 26 },
        xAxis: {
          type: 'category',
          data: days,
          axisLabel: { color: chartTextColor },
          axisLine: { show: false },
          axisTick: { show: false },
        },
        yAxis: [{ type: 'value', name: 'Tokens', ...axisCommon }],
        series: [
          {
            name: '未缓存输入',
            type: 'bar',
            stack: 'tok',
            barMaxWidth: 26,
            data: points.map((p) => Math.max(0, p.prompt_tokens - Math.min(p.cached_tokens, p.prompt_tokens))),
            itemStyle: { color: '#6366f1' },
          },
          {
            name: '缓存命中',
            type: 'bar',
            stack: 'tok',
            barMaxWidth: 26,
            data: points.map((p) => Math.min(p.cached_tokens, p.prompt_tokens)),
            itemStyle: { color: '#10b981' },
          },
          {
            name: '输出',
            type: 'bar',
            stack: 'tok',
            barMaxWidth: 26,
            data: points.map((p) => p.completion_tokens),
            itemStyle: { color: '#f59e0b', borderRadius: [5, 5, 0, 0] },
          },
        ],
      }
    }

    if (effectiveTrendMode === 'calls') {
      return {
        tooltip: { ...glassTooltip(isDark), trigger: 'axis', valueFormatter: (v) => `${Number(v)} 次` },
        grid: { left: 56, right: 24, top: 24, bottom: 26 },
        xAxis: {
          type: 'category',
          data: days,
          axisLabel: { color: chartTextColor },
          axisLine: { show: false },
          axisTick: { show: false },
        },
        yAxis: [{ type: 'value', name: '次数', minInterval: 1, ...axisCommon }],
        series: [
          {
            name: '调用次数',
            type: 'line',
            smooth: true,
            showSymbol: false,
            lineStyle: { width: 2.2 },
            data: points.map((p) => p.record_count),
            itemStyle: { color: '#a855f7' },
            areaStyle: { color: callsArea },
          },
        ],
      }
    }

    // 异常尖峰日识别(当点数 >= 5 时，标出超过 mean + 1.5*std 的高峰点)
    const tokVals = points.map((p) => p.total_tokens)
    const meanTok = tokVals.length > 0 ? tokVals.reduce((a, b) => a + b, 0) / tokVals.length : 0
    const stdTok =
      tokVals.length >= 5
        ? Math.sqrt(tokVals.reduce((a, b) => a + (b - meanTok) ** 2, 0) / tokVals.length)
        : 0
    const peakPoints =
      tokVals.length >= 5 && stdTok > 0
        ? points
            .map((p, idx) =>
              p.total_tokens > meanTok + 1.5 * stdTok && p.total_tokens > 0
                ? {
                    name: '尖峰',
                    coord: [idx, p.total_tokens],
                    value: 'Peak',
                    itemStyle: { color: '#f43f5e' },
                  }
                : null,
            )
            .filter((x): x is NonNullable<typeof x> => x !== null)
            .slice(0, 3)
        : []

    const prevPts = vd?.insights.previous_trend ?? []
    const showCompare = comparePrev && prevPts.length > 0
    const prevAligned = showCompare ? points.map((_, idx) => prevPts[idx]?.total_tokens ?? 0) : []

    return {
      tooltip: { ...glassTooltip(isDark), trigger: 'axis' },
      legend: {
        data: showCompare ? ['总Token', '上周期Token', '费用'] : ['总Token', '费用'],
        textStyle: { color: chartTextColor },
      },
      grid: { left: 64, right: 64, top: 36, bottom: 26 },
      xAxis: {
        type: 'category',
        data: days,
        axisLabel: { color: chartTextColor },
        axisLine: { show: false },
        axisTick: { show: false },
      },
      yAxis: [
        { type: 'value', name: 'Tokens', ...axisCommon },
        { type: 'value', name: '费用', splitLine: { show: false }, axisLabel: { color: chartTextColor } },
      ],
      series: [
        {
          name: '总Token',
          type: 'bar',
          barMaxWidth: 26,
          data: tokVals,
          itemStyle: { color: barGrad, borderRadius: [6, 6, 0, 0] },
          tooltip: { valueFormatter: (v) => fmtTokens(Number(v)) },
          markPoint:
            peakPoints.length > 0
              ? {
                  symbolSize: 38,
                  label: { color: '#fff', fontSize: 10 },
                  data: peakPoints,
                }
              : undefined,
        },
        ...(showCompare
          ? [
              {
                name: '上周期Token',
                type: 'line' as const,
                smooth: true,
                showSymbol: false,
                data: prevAligned,
                lineStyle: { type: 'dashed' as const, width: 2, color: '#94a3b8' },
                itemStyle: { color: '#94a3b8' },
                tooltip: { valueFormatter: (v: unknown) => fmtTokens(Number(v)) },
              },
            ]
          : []),
        {
          name: '费用',
          type: 'line',
          yAxisIndex: 1,
          smooth: true,
          showSymbol: false,
          lineStyle: { width: 2.2 },
          data: points.map((p) => costNumber(p.cost_usd, cc)),
          itemStyle: { color: '#f59e0b' },
          tooltip: { valueFormatter: (v) => fmtCostNumber(Number(v), cc) },
        },
      ],
    }
  }, [vd, isSingleDay, effectiveTrendMode, comparePrev, cc, isDark, chartTextColor, chartSplitColor])

  const handleTrendClick = useCallback(
    (params: unknown) => {
      if (isSingleDay || !vd) return
      const idx = (params as { dataIndex?: number })?.dataIndex
      if (idx === undefined || idx < 0 || idx >= vd.dash.trend.length) return
      const day = vd.dash.trend[idx].day
      setDrawer({ kind: 'day', day, baseFilter: buildFilter(filterStateRef.current) })
    },
    [isSingleDay, vd, buildFilter],
  )

  // ── 2) Token 构成环形图 ──
  const compositionOption = useMemo<EChartsOption>(() => {
    const items = [
      { name: '未缓存输入', value: metrics.uncached, itemStyle: { color: '#6366f1' } },
      { name: '缓存命中', value: metrics.cached, itemStyle: { color: '#10b981' } },
      { name: '输出', value: metrics.completion, itemStyle: { color: '#f59e0b' } },
    ].filter((x) => x.value > 0)

    return {
      tooltip: {
        ...glassTooltip(isDark),
        trigger: 'item',
        formatter: (p: unknown) => {
          const item = p as { name?: string; value?: number; percent?: number }
          return `<strong>${escapeHtml(item.name ?? '')}</strong><br/>${fmtTokens(item.value ?? 0)} (${item.percent ?? 0}%)`
        },
      },
      legend: { bottom: 0, textStyle: { color: chartTextColor, fontSize: 12 }, itemWidth: 10, itemHeight: 10 },
      series: [
        {
          name: 'Token 构成',
          type: 'pie',
          radius: ['52%', '74%'],
          center: ['50%', '43%'],
          padAngle: 2,
          itemStyle: { borderRadius: 5 },
          avoidLabelOverlap: true,
          label: { show: false },
          data: items,
        },
      ],
    }
  }, [metrics, isDark, chartTextColor])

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

  // ── 3) 多维占比环形图（点击软件/模型/项目联动筛选） ──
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
        ...glassTooltip(isDark),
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
          return `<strong>${escapeHtml(full)}</strong><br/>${formatted} (${item.percent ?? 0}%)`
        },
      },
      legend: {
        type: 'scroll',
        orient: 'vertical',
        right: 4,
        top: 'middle',
        itemWidth: 10,
        itemHeight: 10,
        textStyle: { color: chartTextColor, fontSize: 12 },
        formatter: (name: string) => (name.length > 18 ? `${name.slice(0, 17)}…` : name),
      },
      series: [
        {
          name: '多维占比',
          type: 'pie',
          radius: ['50%', '74%'],
          center: ['33%', '50%'],
          padAngle: 2,
          itemStyle: { borderRadius: 5 },
          avoidLabelOverlap: true,
          label: { show: false },
          data: distPieData,
        },
      ],
    }
  }, [distPieData, distDim, distMetric, cc, isDark, chartTextColor])

  const handleDistPieClick = useCallback(
    (params: unknown) => {
      const key = (params as { data?: { rawKey?: string } })?.data?.rawKey
      if (!key || key === '__other__' || key === '(未标注)') return
      if (distDim === 'source') setSource((prev) => (prev === key ? '' : key))
      else if (distDim === 'model') setModelFilter((prev) => (prev === key ? '' : key))
      else if (distDim === 'project') setProjectFilter((prev) => (prev === key ? '' : key))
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

  const chipKeys = (() => {
    const inRange = allSources.map((s) => s.key)
    const known = vd?.dash.sources_all ?? []
    const extra = known.filter((k) => !inRange.includes(k)).sort()
    return [...inRange, ...extra]
  })()

  // ── 通道在线计数 ──
  const monitoring = !!vd?.status?.started
  const activeChannels = [
    monitoring ? '本地代理' : null,
    vd?.ccStatus?.started ? 'Claude Code' : null,
    vd?.cxStatus?.started ? 'Codex' : null,
    vd?.wbStatus?.started ? 'WorkBuddy' : null,
    vd?.hmStatus?.started && !vd?.hmStatus?.error ? 'Hermes' : null,
    vd?.miStatus?.started && !vd?.miStatus?.error ? 'MiMo' : null,
    vd?.zcStatus?.started && !vd?.zcStatus?.error ? 'ZCode' : null,
    vd?.dbStatus?.started && !vd?.dbStatus?.error ? '豆包' : null,
    vd?.agStatus?.started && !vd?.agStatus?.error ? 'Antigravity' : null,
    vd?.qdStatus?.started && !vd?.qdStatus?.error ? 'Qoder' : null,
    vd?.trStatus?.started && !vd?.trStatus?.error ? 'Trae' : null,
    vd?.cuStatus?.started && !vd?.cuStatus?.error ? 'Cursor' : null,
  ].filter((x): x is string => x !== null)

  const hasActiveFilters = Boolean(source || modelFilter || projectFilter)
  const meta = VIEW_META[view]

  // ── 费用口径占比 ──
  const costSourceStats = useMemo(() => {
    const rows = vd?.insights.cost_sources ?? []
    const totalRecs = rows.reduce((acc, r) => acc + r.record_count, 0)
    const mapLabel: Record<string, { label: string; color: string }> = {
      official: { label: '官方精确账单', color: '#10b981' },
      computed: { label: '单价库自动估算', color: '#2563eb' },
      manual: { label: '手动录入/编辑', color: '#8b5cf6' },
      unknown: { label: '未计价', color: '#94a3b8' },
    }
    return {
      totalRecs,
      items: rows.map((r) => ({
        ...r,
        label: mapLabel[r.cost_source]?.label ?? r.cost_source,
        color: mapLabel[r.cost_source]?.color ?? '#94a3b8',
        pct: totalRecs > 0 ? (r.record_count / totalRecs) * 100 : 0,
      })),
    }
  }, [vd?.insights.cost_sources])

  return (
    <div className="page dash-page">
      {/* ── 顶部工作台标题 + 通道胶囊 ── */}
      <div className="workbench-header">
        <div className="workbench-title-group">
          <h2>{meta.title}</h2>
          <span className="muted" style={{ fontSize: 12.5 }}>
            {meta.desc}
          </span>
        </div>

        <div className="row" style={{ gap: 8 }}>
          <button
            className="btn primary"
            onClick={() => setReportOpen(true)}
            title="一键生成周报/月报复盘卡片，支持导出高清 PNG 长图或 Markdown"
          >
            <FileBarChart2 size={14} strokeWidth={2} />
            生成报告
          </button>
          <button
            className={`channel-pill ${activeChannels.length > 0 ? 'on' : ''}`}
            onClick={() => setDrawer({ kind: 'channels' })}
            title="点击查看全部自动检测通道与本地代理详情"
          >
            <span className="dot" />
            <span>
              {activeChannels.length > 0
                ? `${activeChannels.length} 个通道运行中`
                : '检测未运行'}
            </span>
            {lastUpdated && <span className="muted">· {fmtClock(lastUpdated)}</span>}
          </button>
        </div>
      </div>

      {/* ── 吸顶多维筛选栏 ── */}
      <div className="filter-dock">
        <div className="filter-row">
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

          <div className="filter-selects">
            {range === 'custom' && (
              <div className="date-range-inputs">
                <input
                  type="date"
                  className="date-input-sm"
                  value={customFrom}
                  onChange={(e) => setCustomFrom(e.target.value)}
                />
                <span>至</span>
                <input
                  type="date"
                  className="date-input-sm"
                  value={customTo}
                  onChange={(e) => setCustomTo(e.target.value)}
                />
              </div>
            )}

            <select
              className="filter-select"
              value={modelFilter}
              onChange={(e) => setModelFilter(e.target.value)}
              title="按模型筛选"
            >
              <option value="">全部模型</option>
              {(vd?.dash.known_models ?? []).map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
            </select>

            <select
              className="filter-select"
              value={projectFilter}
              onChange={(e) => setProjectFilter(e.target.value)}
              title="按项目筛选"
            >
              <option value="">全部项目</option>
              {(vd?.dash.known_projects ?? []).map((p) => (
                <option key={p} value={p}>
                  {shortProjectName(p)}
                </option>
              ))}
            </select>
          </div>
        </div>

        {/* 来源标签栏 */}
        <div className="src-bar">
          <span className="src-label">
            <Filter size={12} strokeWidth={2} />
            软件
          </span>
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
                onClick={() => setSource(source === k ? '' : k)}
                title={
                  isEmpty
                    ? `${sourceLabel(k)}：${rangeLabel}无数据`
                    : `${bucket?.record_count ?? 0} 条记录 · ${rangeLabel}`
                }
              >
                {sourceLabel(k)}
                <em>{fmtTokens(tokens)}</em>
              </button>
            )
          })}
        </div>

        {/* 已激活筛选条件 Pill */}
        {hasActiveFilters && (
          <div className="active-filters">
            <span className="muted" style={{ fontSize: 12 }}>
              已筛选:
            </span>
            {source && (
              <span className="filter-pill">
                软件: {sourceLabel(source)}
                <button onClick={() => setSource('')} aria-label="清除软件筛选">
                  <X size={12} />
                </button>
              </span>
            )}
            {modelFilter && (
              <span className="filter-pill">
                模型: {modelFilter}
                <button onClick={() => setModelFilter('')} aria-label="清除模型筛选">
                  <X size={12} />
                </button>
              </span>
            )}
            {projectFilter && (
              <span className="filter-pill">
                项目: {shortProjectName(projectFilter)}
                <button onClick={() => setProjectFilter('')} aria-label="清除项目筛选">
                  <X size={12} />
                </button>
              </span>
            )}
            <button
              className="btn small"
              onClick={() => {
                setSource('')
                setModelFilter('')
                setProjectFilter('')
              }}
            >
              清空全部
            </button>
          </div>
        )}
      </div>

      {error && (
        <div className="error-box">
          <AlertTriangle size={15} />
          <span>
            加载失败: {error}
            {vd && <span className="muted">（下方为上次成功加载的数据）</span>}
          </span>
        </div>
      )}

      {!vd && !error && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          <div className="hero-grid">
            <div className="skeleton" style={{ height: 126 }} />
            <div className="skeleton" style={{ height: 126 }} />
            <div className="skeleton" style={{ height: 126 }} />
            <div className="skeleton" style={{ height: 126 }} />
          </div>
          <div className="skeleton" style={{ height: 280 }} />
          <div className="dash-analytics-grid">
            <div className="skeleton" style={{ height: 260 }} />
            <div className="skeleton" style={{ height: 260 }} />
          </div>
        </div>
      )}

      {vd && view === 'overview' && (
        <>
          {/* ── 智能洞察摘要 ── */}
          {smartInsights.length > 0 && (
            <div className="insight-strip">
              {smartInsights.map((ins, i) => (
                <div key={i} className={`insight-item ${ins.kind}`}>
                  <span className="insight-ico-badge">{ins.icon}</span>
                  <span>{ins.text}</span>
                </div>
              ))}
            </div>
          )}

          {/* ── 核心 KPI 卡片（含环比 + Sparkline） ── */}
          <div className="hero-grid">
            <div className="hero-card hero-main">
              <div className="kpi-card-top">
                <div className="hero-label">
                  <Zap size={13} strokeWidth={2.2} style={{ color: 'var(--accent-fg)' }} />
                  {rangeLabel}总 Token
                </div>
                <DeltaBadge value={metrics.tokenDelta} />
              </div>
              <div className="hero-value">{fmtTokens(o?.total_tokens)}</div>
              <div className="hero-sub">
                输入 {fmtTokens(o?.prompt_tokens)} · 输出 {fmtTokens(o?.completion_tokens)}
                {o && o.cached_tokens > 0 && ` · 缓存 ${fmtTokens(o.cached_tokens)}`}
              </div>
              <Sparkline values={sparkData.tokens} color="#6366f1" />
            </div>

            <div className="hero-card">
              <div className="kpi-card-top">
                <div className="hero-label">
                  <Coins size={13} strokeWidth={2.2} style={{ color: '#f59e0b' }} />
                  {rangeLabel}估算费用
                </div>
                <DeltaBadge value={metrics.costDelta} />
              </div>
              <div className="hero-value accent-value">{displayCost(o?.cost_usd, cc)}</div>
              <div className="hero-sub">
                {o && o.cost_usd === null
                  ? '单价缺失→仅按官方费用计'
                  : !isSingleDay && metrics.avgCostPerDay !== null
                    ? `日均 ${displayCost(metrics.avgCostPerDay, cc)} · ${cc.display}`
                    : `成本口径: ${cc.display}`}
              </div>
              <Sparkline values={sparkData.cost} color="#f59e0b" />
            </div>

            <div className="hero-card">
              <div className="kpi-card-top">
                <div className="hero-label">
                  <Activity size={13} strokeWidth={2.2} style={{ color: '#a855f7' }} />
                  调用 / 上报次数
                </div>
                <DeltaBadge value={metrics.callsDelta} />
              </div>
              <div className="hero-value">{o?.record_count ?? 0}</div>
              <div className="hero-sub">
                覆盖 {o?.day_count ?? 0} 天
                {metrics.avgPerCall !== null && ` · 均 ${fmtTokens(metrics.avgPerCall)}/次`}
              </div>
              <Sparkline values={sparkData.calls} color="#a855f7" />
            </div>

            <div className="hero-card">
              <div className="kpi-card-top">
                <div className="hero-label">
                  <Sparkles size={13} strokeWidth={2.2} style={{ color: 'var(--ok)' }} />
                  缓存效率 & 省钱
                </div>
                {metrics.cacheRate !== null && (
                  <span className="delta-badge down">{metrics.cacheRate.toFixed(1)}%</span>
                )}
              </div>
              <div className="hero-value" style={{ color: 'var(--ok)' }}>
                {vd.insights.cache_savings_usd > 0.0001
                  ? displayCost(vd.insights.cache_savings_usd, cc)
                  : `${o?.model_count ?? 0} 模型`}
              </div>
              <div className="hero-sub">
                {vd.insights.cache_savings_usd > 0.0001
                  ? `${o?.model_count ?? 0} 款模型 · ${o?.provider_count ?? 0} 家厂商`
                  : `${o?.provider_count ?? 0} 家厂商 · 暂无缓存折扣记录`}
              </div>
            </div>
          </div>

          {/* ── 预算水位 & 月底预测条 ── */}
          {(settings.monthly_budget_usd || settings.daily_budget_usd) ? (
            <div className="panel budget-card">
              <div className="panel-head" style={{ marginBottom: 0 }}>
                <h3>预算消耗水位</h3>
                <button className="btn" style={{ padding: '3px 10px', fontSize: 12 }} onClick={onOpenSettings}>
                  调整预算
                </button>
              </div>
              {settings.monthly_budget_usd && (
                <div>
                  <div className="budget-meta-row" style={{ marginBottom: 6 }}>
                    <span>
                      本月已用 <strong>{displayCost(budgetSummary.monthCostUsd, cc)}</strong> / 预算{' '}
                      {displayCost(settings.monthly_budget_usd, cc)}（
                      {Math.min(
                        999,
                        (budgetSummary.monthCostUsd / settings.monthly_budget_usd) * 100,
                      ).toFixed(1)}
                      %）
                    </span>
                    <span>
                      按当前节奏月底预计：<strong>{displayCost(budgetSummary.projectedMonthUsd, cc)}</strong>
                    </span>
                  </div>
                  <div className="budget-bar-track">
                    <div
                      className={`budget-bar-fill ${
                        budgetSummary.monthCostUsd >= settings.monthly_budget_usd
                          ? 'danger'
                          : budgetSummary.monthCostUsd >= settings.monthly_budget_usd * 0.8
                            ? 'warn'
                            : ''
                      }`}
                      style={{
                        width: `${Math.min(
                          100,
                          (budgetSummary.monthCostUsd / settings.monthly_budget_usd) * 100,
                        )}%`,
                      }}
                    />
                  </div>
                </div>
              )}
              {settings.daily_budget_usd && (
                <div>
                  <div className="budget-meta-row" style={{ marginBottom: 6 }}>
                    <span>
                      今日已用 <strong>{displayCost(budgetSummary.todayCostUsd, cc)}</strong> / 日预算{' '}
                      {displayCost(settings.daily_budget_usd, cc)}
                    </span>
                    <span>
                      {((budgetSummary.todayCostUsd / settings.daily_budget_usd) * 100).toFixed(1)}%
                    </span>
                  </div>
                  <div className="budget-bar-track">
                    <div
                      className={`budget-bar-fill ${
                        budgetSummary.todayCostUsd >= settings.daily_budget_usd
                          ? 'danger'
                          : budgetSummary.todayCostUsd >= settings.daily_budget_usd * 0.8
                            ? 'warn'
                            : ''
                      }`}
                      style={{
                        width: `${Math.min(
                          100,
                          (budgetSummary.todayCostUsd / settings.daily_budget_usd) * 100,
                        )}%`,
                      }}
                    />
                  </div>
                </div>
              )}
            </div>
          ) : (
            <div className="panel" style={{ padding: '12px 16px' }}>
              <div className="row" style={{ justifyContent: 'space-between' }}>
                <span className="muted" style={{ fontSize: 12.5, display: 'inline-flex', alignItems: 'center', gap: 7 }}>
                  <Sparkles size={14} style={{ color: 'var(--accent-fg)' }} />
                  <span>
                    本月累计费用 <strong className="mono">{displayCost(budgetSummary.monthCostUsd, cc)}</strong>
                    （预计月底 <strong className="mono">{displayCost(budgetSummary.projectedMonthUsd, cc)}</strong>）。可设置日/月预算以开启水位预警。
                  </span>
                </span>
                <button className="btn small" onClick={onOpenSettings}>
                  设置预算
                </button>
              </div>
            </div>
          )}

          {/* ── 主趋势图（点击柱子下钻单日抽屉） ── */}
          <div className="panel">
            <div className="panel-head">
              <div>
                <h3>{isSingleDay ? `${rangeLabel} 24 小时用量` : `${rangeLabel}用量趋势`}</h3>
                {!isSingleDay && (
                  <span className="muted" style={{ fontSize: 12 }}>
                    点击任意日期柱子可滑出「单日剖析抽屉」查看小时曲线与明细
                  </span>
                )}
              </div>
              <div className="panel-tools">
                {!isSingleDay && effectiveTrendMode === 'overview' && (vd.insights.previous_trend?.length ?? 0) > 0 && (
                  <button
                    className={`src-chip ${comparePrev ? 'active' : ''}`}
                    style={{ height: 28, fontSize: 12 }}
                    onClick={() => setComparePrev((v) => !v)}
                    title="在趋势图上叠加显示上一等长周期的每日 Token 虚线"
                  >
                    {comparePrev ? '✓ 已叠加上周期' : '+ 对比上周期'}
                  </button>
                )}
                <div className="seg seg-sm">
                  <button
                    className={`seg-btn ${effectiveTrendMode === 'overview' ? 'active' : ''}`}
                    onClick={() => setTrendMode('overview')}
                  >
                    Token + 费用
                  </button>
                  {!isSingleDay && (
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
            </div>
            <Chart
              option={trendOption}
              height={265}
              onEvents={!isSingleDay ? { click: handleTrendClick } : undefined}
            />
          </div>

          {/* ── 双栏核心分布 ── */}
          <div className="dash-analytics-grid">
            <div className="panel">
              <div className="panel-head">
                <h3>Token 结构与效率</h3>
                <button className="btn small" onClick={() => onChangeView?.('cost')}>
                  深度成本分析
                  <ArrowRight size={13} />
                </button>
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

            <div className="panel">
              <div className="panel-head">
                <div>
                  <h3>多维占比分布</h3>
                  <span className="muted" style={{ fontSize: 11.5 }}>
                    点击扇区可直接联动筛选
                  </span>
                </div>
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
                  onEvents={{ click: handleDistPieClick }}
                />
              )}
            </div>
          </div>

          {/* ── 最近检测实时流 ── */}
          <div className="panel">
            <h3>最近检测到（每 5 秒自动刷新）</h3>
            {vd.recent.length === 0 ? (
              <p className="muted">还没有记录。开始使用任意已支持客户端，或到「采集与上报」页测试。</p>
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
        </>
      )}

      {vd && view === 'models' && (
        <ModelUsage
          models={vd.dash.by_model}
          overview={vd.dash.overview}
          flowLinks={vd.insights.flow_links}
          prices={prices}
          cc={cc}
          rangeLabel={rangeLabel}
          isSingleDay={isSingleDay}
          baseFilter={currentFilter}
        />
      )}

      {vd && view === 'cost' && (
        <>
          {/* ── 缓存省钱审计 & 费用口径透明度 ── */}
          <div className="panel">
            <div className="panel-head">
              <h3>缓存省钱审计与计费口径</h3>
              <span className="muted" style={{ fontSize: 12 }}>
                基于当前模型单价库计算缓存折扣收益
              </span>
            </div>
            <div className="savings-banner">
              <div className="savings-box highlight">
                <div className="stat-label">缓存命中累计节省</div>
                <div className="savings-val">{displayCost(vd.insights.cache_savings_usd, cc)}</div>
                <div className="stat-hint">
                  若无缓存预计需多付此金额
                </div>
              </div>
              <div className="savings-box">
                <div className="stat-label">{rangeLabel}实际 / 估算总费用</div>
                <div className="savings-val">{displayCost(o?.cost_usd, cc)}</div>
                <div className="stat-hint">
                  有效缓存占比 {metrics.cacheRate !== null ? `${metrics.cacheRate.toFixed(1)}%` : '-'}
                </div>
              </div>
              <div className="savings-box">
                <div className="stat-label">平均每百万 Token 综合单价</div>
                <div className="savings-val">
                  {metrics.total > 0 && o?.cost_usd !== null && o?.cost_usd !== undefined
                    ? displayCost((o.cost_usd / metrics.total) * 1_000_000, cc)
                    : '-'}
                </div>
                <div className="stat-hint">总费用 ÷ 总 Token × 1M</div>
              </div>
              <div className="savings-box">
                <div className="stat-label">未缓存输入 / 缓存命中</div>
                <div className="savings-val" style={{ fontSize: 18 }}>
                  {fmtTokens(metrics.uncached)} / {fmtTokens(metrics.cached)}
                </div>
                <div className="stat-hint">输出 {fmtTokens(metrics.completion)}</div>
              </div>
            </div>

            {costSourceStats.totalRecs > 0 && (
              <div style={{ marginTop: 14 }}>
                <div className="muted" style={{ fontSize: 12, marginBottom: 6 }}>
                  费用口径构成（共 {costSourceStats.totalRecs} 条记录）
                </div>
                <div className="cost-source-bar">
                  {costSourceStats.items.map((item) => (
                    <div
                      key={item.cost_source}
                      style={{
                        width: `${Math.max(item.pct, 1)}%`,
                        background: item.color,
                      }}
                      title={`${item.label}: ${item.record_count} 条 (${item.pct.toFixed(1)}%)`}
                    />
                  ))}
                </div>
                <div className="cost-source-legend">
                  {costSourceStats.items.map((item) => (
                    <span key={item.cost_source}>
                      <span className="cs-dot" style={{ background: item.color }} />
                      {item.label}：{item.record_count} 条 ({item.pct.toFixed(1)}%)
                    </span>
                  ))}
                </div>
              </div>
            )}
          </div>

          {/* ── What-If 模型替换费用模拟器 ── */}
          <ModelCostSimulator
            prices={prices}
            uncachedTokens={metrics.uncached}
            cachedTokens={metrics.cached}
            completionTokens={metrics.completion}
            actualCostUsd={o?.cost_usd ?? null}
            cc={cc}
          />

          {/* ── Token 流向桑基图 ── */}
          <TokenFlowSankey
            links={vd.insights.flow_links}
            cc={cc}
            onSelectSource={(s) => setSource((prev) => (prev === s ? '' : s))}
            onSelectModel={(m) => setModelFilter((prev) => (prev === m ? '' : m))}
          />

          {/* ── 模型性价比象限 + 缓存命中率对比 ── */}
          <div className="dash-analytics-grid">
            <ModelEfficiencyScatter
              models={vd.dash.by_model}
              cc={cc}
              onSelectModel={(m) => setModelFilter((prev) => (prev === m ? '' : m))}
            />
            <CacheRateComparison
              buckets={cacheDim === 'source' ? panelSources : vd.dash.by_model}
              dim={cacheDim}
              onToggleDim={setCacheDim}
            />
          </div>
        </>
      )}

      {vd && view === 'sessions' && (
        <>
          {/* ── 高消耗会话 Top 20（点击查看上下文膨胀曲线） ── */}
          <div className="panel">
            <div className="panel-head">
              <div>
                <h3>高消耗会话 Top 20 & 上下文膨胀诊断</h3>
                <span className="muted" style={{ fontSize: 12 }}>
                  点击任意会话行滑出「逐轮上下文膨胀曲线」，快速定位长对话滚雪球元凶
                </span>
              </div>
            </div>
            {vd.insights.top_sessions.length === 0 ? (
              <p className="muted">当前筛选下暂无带 session_id 的会话记录</p>
            ) : (
              <div style={{ overflowX: 'auto' }}>
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>会话 ID</th>
                      <th>软件</th>
                      <th>模型</th>
                      <th>项目</th>
                      <th className="num">轮数</th>
                      <th className="num">单轮峰值输入</th>
                      <th className="num">总 Token</th>
                      <th className="num">缓存率</th>
                      <th className="num">费用</th>
                      <th>最近活跃</th>
                    </tr>
                  </thead>
                  <tbody>
                    {vd.insights.top_sessions.map((s) => {
                      const cRate =
                        s.prompt_tokens > 0
                          ? (Math.min(s.cached_tokens, s.prompt_tokens) / s.prompt_tokens) * 100
                          : 0
                      const bloated = s.max_single_prompt >= 100_000
                      return (
                        <tr
                          key={`${s.source}:${s.session_id}`}
                          className="session-row"
                          onClick={() => setDrawer({ kind: 'session', session: s })}
                        >
                          <td className="session-id-cell" title={s.session_id}>
                            {s.session_id}
                          </td>
                          <td>
                            <span className="tag">{sourceShort(s.source)}</span>
                          </td>
                          <td>{s.model_name}</td>
                          <td title={s.project}>{s.project ? shortProjectName(s.project) : '-'}</td>
                          <td className="num">{s.turns}</td>
                          <td className="num">
                            {fmtTokens(s.max_single_prompt)}
                            {bloated && <span className="bloat-tag">高膨胀</span>}
                          </td>
                          <td className="num">
                            <strong>{fmtTokens(s.total_tokens)}</strong>
                          </td>
                          <td className="num">{cRate.toFixed(0)}%</td>
                          <td className="num">{displayCost(s.cost_usd, cc)}</td>
                          <td className="num">{fmtDate(s.last_at)}</td>
                        </tr>
                      )
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </div>

          {/* ── 多维用量排行 ── */}
          <div className="panel">
            <div className="panel-head">
              <h3>
                按{DIM_OPTIONS.find((d) => d.key === rankDim)?.label ?? ''}排行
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
              <p className="muted">当前筛选下暂无排行数据</p>
            ) : (
              <div className="rank-list">
                {rankRows.map((item) => {
                  const val = metricVal(item, rankMetric)
                  const pct = rankTotal > 0 ? (val / rankTotal) * 100 : 0
                  const barPct = (val / rankMax) * 100
                  const clickable =
                    (rankDim === 'source' || rankDim === 'model' || rankDim === 'project') &&
                    item.key !== '(未标注)'
                  const onClickRow = () => {
                    if (!clickable) return
                    if (rankDim === 'source') setSource(source === item.key ? '' : item.key)
                    if (rankDim === 'model') setModelFilter(modelFilter === item.key ? '' : item.key)
                    if (rankDim === 'project') setProjectFilter(projectFilter === item.key ? '' : item.key)
                  }
                  const cRate =
                    item.prompt_tokens > 0
                      ? (Math.min(item.cached_tokens, item.prompt_tokens) / item.prompt_tokens) * 100
                      : null
                  return (
                    <div
                      className="rank-row"
                      key={item.key}
                      onClick={onClickRow}
                      style={clickable ? { cursor: 'pointer' } : undefined}
                      title={clickable ? '点击联动筛选该项' : item.key}
                    >
                      <div className="rank-head">
                        <span className="rank-name">{bucketDisplayName(rankDim, item.key)}</span>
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
                        {item.record_count} 次调用
                        {item.record_count > 0 &&
                          ` · 均 ${fmtTokens(Math.round(item.total_tokens / item.record_count))} Token/次`}
                        {cRate !== null && ` · 缓存 ${cRate.toFixed(1)}%`}
                      </div>
                    </div>
                  )
                })}
              </div>
            )}
          </div>
        </>
      )}

      {vd && view === 'patterns' && (
        <>
          {/* ── 工作日 vs 周末对比 ── */}
          <div className="panel">
            <div className="panel-head">
              <h3>工作日 vs 周末用量规律</h3>
              <span className="muted" style={{ fontSize: 12 }}>
                基于「{rangeLabel}」内有记录的日期统计
              </span>
            </div>
            <div className="savings-banner">
              <div className="savings-box">
                <div className="stat-label">工作日日均 Token</div>
                <div className="savings-val">{fmtTokens(weekdayVsWeekend.wdAvg)}</div>
                <div className="stat-hint">
                  活跃 {weekdayVsWeekend.wdDays} 天 · 占总量 {weekdayVsWeekend.wdShare.toFixed(1)}%
                </div>
              </div>
              <div className="savings-box">
                <div className="stat-label">周末日均 Token</div>
                <div className="savings-val">{fmtTokens(weekdayVsWeekend.weAvg)}</div>
                <div className="stat-hint">
                  活跃 {weekdayVsWeekend.weDays} 天 · 占总量 {weekdayVsWeekend.weShare.toFixed(1)}%
                </div>
              </div>
              <div className="savings-box">
                <div className="stat-label">工作日 / 周末强度比</div>
                <div className="savings-val">
                  {weekdayVsWeekend.weAvg > 0
                    ? `${(weekdayVsWeekend.wdAvg / weekdayVsWeekend.weAvg).toFixed(2)}×`
                    : weekdayVsWeekend.wdAvg > 0
                      ? '纯工作日'
                      : '-'}
                </div>
                <div className="stat-hint">日均 Token 对比</div>
              </div>
            </div>
          </div>

          {/* ── 使用日历点状图 ── */}
          <CalendarHeatmap
            data={vd.dailyAll}
            cc={cc}
            sourceTitle={source ? sourceLabel(source) : ''}
          />

          {/* ── 7×24 时段热力图 ── */}
          <WeekdayHourHeatmap data={vd.hourly} cc={cc} rangeLabel={rangeLabel} />
        </>
      )}

      {/* ── 右侧下钻抽屉（单日剖析 / 会话膨胀 / 通道状态） ── */}
      <DrilldownDrawer
        drawer={drawer}
        cc={cc}
        channels={{
          status: vd?.status ?? null,
          ccStatus: vd?.ccStatus ?? null,
          cxStatus: vd?.cxStatus ?? null,
          wbStatus: vd?.wbStatus ?? null,
          hmStatus: vd?.hmStatus ?? null,
          miStatus: vd?.miStatus ?? null,
          zcStatus: vd?.zcStatus ?? null,
          dbStatus: vd?.dbStatus ?? null,
          agStatus: vd?.agStatus ?? null,
          qdStatus: vd?.qdStatus ?? null,
          trStatus: vd?.trStatus ?? null,
          cuStatus: vd?.cuStatus ?? null,
        }}
        onClose={() => setDrawer(null)}
      />

      {/* ── 周报 / 月报卡片生成与导出弹窗 ── */}
      <ReportModal
        open={reportOpen}
        baseFilter={buildFilter(filterStateRef.current)}
        currentLabel={rangeLabel}
        dailyAll={vd?.dailyAll ?? []}
        cc={cc}
        onClose={() => setReportOpen(false)}
      />
    </div>
  )
}

function DeltaBadge({ value }: { value: number | null }) {
  if (value === null) return null
  if (Math.abs(value) < 0.5) {
    return <span className="delta-badge flat">≈ 0%</span>
  }
  const up = value > 0
  return (
    <span className={`delta-badge ${up ? 'up' : 'down'}`} title="较上一等长周期环比">
      {up ? '▲' : '▼'} {Math.abs(value).toFixed(1)}%
    </span>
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
