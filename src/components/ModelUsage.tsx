import { useCallback, useEffect, useMemo, useState } from 'react'
import type { EChartsOption } from 'echarts'
import { AlertTriangle, ArrowDown, ArrowUp, ArrowUpDown, Cpu, Info, X } from 'lucide-react'

import {
  getAnalyticsInsights,
  getDashboard,
  getHourlyTrend,
  listRecords,
  type AnalyticsInsights,
  type DashboardData,
  type DistBucket,
  type FlowLink,
  type HourTrendPoint,
  type ModelPrice,
  type Overview,
  type RecordFilter,
  type UsageRecord,
} from '../api/client'
import { glassTooltip, vLinear } from '../utils/chartTheme'
import {
  displayCost,
  escapeHtml,
  fmtDate,
  fmtTokens,
  sourceLabel,
  sourceShort,
  type CurrencyContext,
} from '../utils/format'
import { useIsDark } from '../utils/theme'
import Chart from './Chart'

const COLOR_UNCACHED = '#6366f1'
const COLOR_CACHED = '#10b981'
const COLOR_OUTPUT = '#f59e0b'

/** 图表最多展示的模型数（完整列表见下方表格） */
const CHART_TOP_N = 12

type SortKey =
  | 'total_tokens'
  | 'uncached_tokens'
  | 'cached_effective'
  | 'completion_tokens'
  | 'record_count'
  | 'cache_rate'
  | 'avg_per_call'
  | 'cost_usd'

interface ModelRow {
  key: string
  prompt_tokens: number
  completion_tokens: number
  cached_tokens: number
  uncached_tokens: number
  cached_effective: number
  total_tokens: number
  cost_usd: number | null
  record_count: number
  cache_rate: number | null
  avg_per_call: number | null
  providers: string[]
}

function buildModelRows(models: DistBucket[], flowLinks: FlowLink[]): ModelRow[] {
  // 从流向边里反推每个模型的主要厂商（flow_links 只取前 N 条，小模型可能缺失）
  const providerMap = new Map<string, Map<string, number>>()
  for (const l of flowLinks) {
    if (!l.provider || l.provider === '(未标注厂商)') continue
    const key = l.model === '(未标注模型)' ? '(未标注)' : l.model
    const inner = providerMap.get(key) ?? new Map<string, number>()
    inner.set(l.provider, (inner.get(l.provider) ?? 0) + l.total_tokens)
    providerMap.set(key, inner)
  }
  return models.map((b) => {
    const cachedEff = Math.min(b.cached_tokens, b.prompt_tokens)
    const uncached = Math.max(0, b.prompt_tokens - cachedEff)
    const providers = [...(providerMap.get(b.key)?.entries() ?? [])]
      .sort((a, c) => c[1] - a[1])
      .map(([p]) => p)
    return {
      ...b,
      uncached_tokens: uncached,
      cached_effective: cachedEff,
      cache_rate: b.prompt_tokens > 0 ? (cachedEff / b.prompt_tokens) * 100 : null,
      avg_per_call: b.record_count > 0 ? Math.round(b.total_tokens / b.record_count) : null,
      providers,
    }
  })
}

function sortValue(r: ModelRow, k: SortKey): number {
  switch (k) {
    case 'total_tokens':
      return r.total_tokens
    case 'uncached_tokens':
      return r.uncached_tokens
    case 'cached_effective':
      return r.cached_effective
    case 'completion_tokens':
      return r.completion_tokens
    case 'record_count':
      return r.record_count
    case 'cache_rate':
      return r.cache_rate ?? -1
    case 'avg_per_call':
      return r.avg_per_call ?? -1
    case 'cost_usd':
      return r.cost_usd ?? 0
  }
}

function compactNum(v: number): string {
  if (v >= 1_000_000_000) return `${(v / 1_000_000_000).toFixed(1)}B`
  if (v >= 1_000_000) return `${(v / 1_000_000).toFixed(1)}M`
  if (v >= 1_000) return `${Math.round(v / 1_000)}k`
  return String(v)
}

function sharePct(v: number, total: number): string {
  return total > 0 ? ((v / total) * 100).toFixed(1) : '0.0'
}

function shortProject(raw: string | null): string {
  if (!raw) return '-'
  const parts = raw.replace(/[\\/]+$/, '').split(/[\\/]/).filter(Boolean)
  if (parts.length <= 2) return raw
  return `…/${parts.slice(-2).join('/')}`
}

/** 「模型用量」视角：不同模型的 Token 构成、调用次数、缓存率与费用，点击模型查看详情 */
export default function ModelUsage({
  models,
  overview,
  flowLinks,
  prices,
  cc,
  rangeLabel,
  isSingleDay,
  baseFilter,
}: {
  models: DistBucket[]
  overview: Overview
  flowLinks: FlowLink[]
  prices: ModelPrice[]
  cc: CurrencyContext
  rangeLabel: string
  isSingleDay: boolean
  baseFilter: RecordFilter
}) {
  const isDark = useIsDark()
  const chartTextColor = isDark ? '#8b9bb4' : '#64748b'
  const chartSplitColor = isDark ? 'rgba(255, 255, 255, 0.07)' : 'rgba(15, 23, 42, 0.07)'

  const [sortKey, setSortKey] = useState<SortKey>('total_tokens')
  const [sortDir, setSortDir] = useState<'asc' | 'desc'>('desc')
  const [detailModel, setDetailModel] = useState<string | null>(null)

  const rows = useMemo(() => buildModelRows(models, flowLinks), [models, flowLinks])

  const totalTokensAll = useMemo(() => {
    const sumRows = rows.reduce((acc, r) => acc + r.total_tokens, 0)
    return Math.max(overview.total_tokens, sumRows)
  }, [overview.total_tokens, rows])

  const totalCostAll = useMemo(() => rows.reduce((acc, r) => acc + (r.cost_usd ?? 0), 0), [rows])

  const summary = useMemo(() => {
    const topToken = [...rows].sort((a, b) => b.total_tokens - a.total_tokens)[0]
    const topCost = rows
      .filter((r) => (r.cost_usd ?? 0) > 0)
      .sort((a, b) => (b.cost_usd ?? 0) - (a.cost_usd ?? 0))[0]
    const bestCache = rows
      .filter((r) => r.prompt_tokens > 0 && r.cached_effective > 0 && r.cache_rate !== null)
      .sort((a, b) => (b.cache_rate ?? 0) - (a.cache_rate ?? 0))[0]
    return { topToken, topCost, bestCache }
  }, [rows])

  const sortedRows = useMemo(() => {
    return [...rows].sort((a, b) => {
      const diff = sortValue(a, sortKey) - sortValue(b, sortKey)
      return sortDir === 'asc' ? diff : -diff
    })
  }, [rows, sortKey, sortDir])

  const toggleSort = useCallback(
    (key: SortKey) => {
      if (key === sortKey) {
        setSortDir((d) => (d === 'desc' ? 'asc' : 'desc'))
      } else {
        setSortKey(key)
        setSortDir('desc')
      }
    },
    [sortKey],
  )

  // ── Token 构成横向堆叠条形图 ──
  const positiveModels = useMemo(
    () => rows.filter((r) => r.total_tokens > 0).sort((a, b) => b.total_tokens - a.total_tokens),
    [rows],
  )
  const chartModels = useMemo(() => positiveModels.slice(0, CHART_TOP_N), [positiveModels])

  const chartOption = useMemo<EChartsOption>(() => {
    const names = chartModels.map((r) => r.key)
    return {
      tooltip: {
        ...glassTooltip(isDark),
        trigger: 'axis',
        axisPointer: { type: 'shadow' },
        formatter: (params: unknown) => {
          const arr = Array.isArray(params) ? params : [params]
          const idx = (arr[0] as { dataIndex?: number } | undefined)?.dataIndex
          const row = idx !== undefined ? chartModels[idx] : undefined
          if (!row) return ''
          const line = (name: string, color: string, v: number) =>
            `<span style="display:inline-block;width:8px;height:8px;border-radius:50%;background:${color};margin-right:6px"></span>${name}：<strong>${fmtTokens(v)}</strong>`
          return [
            `<strong>${escapeHtml(row.key)}</strong>`,
            line('未缓存输入', COLOR_UNCACHED, row.uncached_tokens),
            line('缓存命中', COLOR_CACHED, row.cached_effective),
            line('输出', COLOR_OUTPUT, row.completion_tokens),
            `总 Token：<strong>${fmtTokens(row.total_tokens)}</strong>`,
            `调用 ${row.record_count} 次 · 费用 ${escapeHtml(displayCost(row.cost_usd, cc))}${
              row.cache_rate !== null ? ` · 缓存率 ${row.cache_rate.toFixed(1)}%` : ''
            }`,
          ].join('<br/>')
        },
      },
      grid: { left: 8, right: 60, top: 8, bottom: 20, containLabel: true },
      xAxis: {
        type: 'value',
        axisLabel: { color: chartTextColor, fontSize: 11, formatter: (v: number) => compactNum(v) },
        splitLine: { lineStyle: { color: chartSplitColor, type: 'dashed' } },
      },
      yAxis: {
        type: 'category',
        inverse: true,
        data: names,
        axisLabel: {
          color: chartTextColor,
          fontSize: 11.5,
          formatter: (name: string) => (name.length > 22 ? `${name.slice(0, 21)}…` : name),
        },
        axisLine: { show: false },
        axisTick: { show: false },
      },
      series: [
        {
          name: '未缓存输入',
          type: 'bar',
          stack: 'tok',
          barMaxWidth: 18,
          data: chartModels.map((r) => r.uncached_tokens),
          itemStyle: { color: COLOR_UNCACHED, borderRadius: [4, 0, 0, 4] },
        },
        {
          name: '缓存命中',
          type: 'bar',
          stack: 'tok',
          barMaxWidth: 18,
          data: chartModels.map((r) => r.cached_effective),
          itemStyle: { color: COLOR_CACHED },
        },
        {
          name: '输出',
          type: 'bar',
          stack: 'tok',
          barMaxWidth: 18,
          data: chartModels.map((r) => r.completion_tokens),
          itemStyle: { color: COLOR_OUTPUT, borderRadius: [0, 4, 4, 0] },
        },
      ],
    }
  }, [chartModels, cc, isDark, chartTextColor, chartSplitColor])

  const chartEvents = useMemo(
    () => ({
      click: (p: unknown) => {
        const name = (p as { name?: string } | undefined)?.name
        if (name && name !== '(未标注)') setDetailModel(name)
      },
    }),
    [],
  )

  const chartHeight = Math.max(190, chartModels.length * 38 + 36)

  const sortIcon = (key: SortKey) =>
    sortKey === key ? (
      sortDir === 'desc' ? (
        <ArrowDown size={12} />
      ) : (
        <ArrowUp size={12} />
      )
    ) : (
      <ArrowUpDown size={12} className="sort-idle" />
    )

  const sortableTh = (key: SortKey, label: string) => (
    <th
      key={key}
      className={`num sortable ${sortKey === key ? 'sorted' : ''}`}
      onClick={() => toggleSort(key)}
      title={`点击按${label}排序`}
    >
      <span className="th-sort">
        {label}
        {sortIcon(key)}
      </span>
    </th>
  )

  return (
    <>
      {rows.length === 0 ? (
        <div className="panel">
          <p className="muted">当前筛选下暂无模型用量数据</p>
        </div>
      ) : (
        <>
          {/* ── 模型用量摘要 ── */}
          <div className="savings-banner">
            <div className="savings-box">
              <div className="stat-label">覆盖模型</div>
              <div className="savings-val">{overview.model_count || rows.length}</div>
              <div className="stat-hint">
                {overview.provider_count} 家厂商 · {overview.record_count.toLocaleString('en-US')} 次调用
              </div>
            </div>
            <div className="savings-box">
              <div className="stat-label">用量最高模型</div>
              <div
                className="savings-val"
                style={{ fontSize: 16, lineHeight: 1.35, wordBreak: 'break-all' }}
                title={summary.topToken?.key}
              >
                {summary.topToken?.key ?? '-'}
              </div>
              <div className="stat-hint">
                {summary.topToken
                  ? `${fmtTokens(summary.topToken.total_tokens)} Tokens · 占 ${sharePct(summary.topToken.total_tokens, totalTokensAll)}%`
                  : '暂无数据'}
              </div>
            </div>
            <div className="savings-box">
              <div className="stat-label">缓存命中率最高</div>
              <div className="savings-val">
                {summary.bestCache?.cache_rate != null ? `${summary.bestCache.cache_rate.toFixed(1)}%` : '-'}
              </div>
              <div className="stat-hint" title={summary.bestCache?.key}>
                {summary.bestCache
                  ? `${summary.bestCache.key} · 命中 ${fmtTokens(summary.bestCache.cached_effective)}`
                  : '暂无缓存命中记录'}
              </div>
            </div>
            <div className="savings-box">
              <div className="stat-label">费用最高模型</div>
              <div className="savings-val">
                {summary.topCost ? displayCost(summary.topCost.cost_usd, cc) : '-'}
              </div>
              <div className="stat-hint" style={{ wordBreak: 'break-all' }} title={summary.topCost?.key}>
                {summary.topCost
                  ? `${summary.topCost.key} · 占费用 ${sharePct(summary.topCost.cost_usd ?? 0, totalCostAll)}%`
                  : '暂无费用数据'}
              </div>
            </div>
          </div>

          {/* ── 各模型 Token 构成对比 ── */}
          <div className="panel">
            <div className="panel-head">
              <div>
                <h3>各模型 Token 用量构成</h3>
                <span className="muted" style={{ fontSize: 12 }}>
                  {rangeLabel} · 点击任意模型条形查看该模型详细用量
                </span>
              </div>
              {positiveModels.length > CHART_TOP_N && (
                <span className="muted" style={{ fontSize: 12 }}>
                  按用量仅显示前 {CHART_TOP_N} 个模型，完整列表见下表
                </span>
              )}
            </div>
            {chartModels.length === 0 ? (
              <p className="muted">当前筛选下暂无可视化用量数据</p>
            ) : (
              <>
                <Chart option={chartOption} height={chartHeight} onEvents={chartEvents} />
                <div className="model-comp-legend">
                  <span>
                    <i style={{ background: COLOR_UNCACHED }} />
                    未缓存输入
                  </span>
                  <span>
                    <i style={{ background: COLOR_CACHED }} />
                    缓存命中
                  </span>
                  <span>
                    <i style={{ background: COLOR_OUTPUT }} />
                    输出
                  </span>
                </div>
              </>
            )}
          </div>

          {/* ── 模型用量明细表（表头可排序） ── */}
          <div className="panel">
            <div className="panel-head">
              <div>
                <h3>
                  模型用量明细<span className="rank-head-meta">（{rangeLabel}）</span>
                </h3>
                <span className="muted" style={{ fontSize: 12 }}>
                  共 {rows.length} 个模型 · 点击表头排序，点击模型行查看趋势与最近调用
                </span>
              </div>
            </div>
            <div className="table-wrap model-table-wrap">
              <table className="data-table model-table">
                <thead>
                  <tr>
                    <th>模型</th>
                    {sortableTh('record_count', '调用次数')}
                    {sortableTh('uncached_tokens', '未缓存输入')}
                    {sortableTh('cached_effective', '缓存命中')}
                    {sortableTh('completion_tokens', '输出')}
                    {sortableTh('total_tokens', '总 Token')}
                    {sortableTh('cache_rate', '缓存率')}
                    {sortableTh('avg_per_call', '单次均耗')}
                    {sortableTh('cost_usd', '费用')}
                  </tr>
                </thead>
                <tbody>
                  {sortedRows.map((r) => {
                    const clickable = r.key !== '(未标注)'
                    return (
                      <tr
                        key={r.key}
                        className={clickable ? 'model-row-clickable' : undefined}
                        onClick={clickable ? () => setDetailModel(r.key) : undefined}
                        title={clickable ? '点击查看该模型详细用量' : undefined}
                      >
                        <td>
                          <div className="model-name-cell">
                            <strong>{r.key}</strong>
                            {r.providers.length > 0 && (
                              <span className="muted model-provider">{r.providers.join(' / ')}</span>
                            )}
                          </div>
                        </td>
                        <td className="num">{r.record_count.toLocaleString('en-US')}</td>
                        <td className="num">{fmtTokens(r.uncached_tokens)}</td>
                        <td className="num">{fmtTokens(r.cached_effective)}</td>
                        <td className="num">{fmtTokens(r.completion_tokens)}</td>
                        <td className="num">
                          <strong>{fmtTokens(r.total_tokens)}</strong>
                          <span className="muted model-share"> {sharePct(r.total_tokens, totalTokensAll)}%</span>
                        </td>
                        <td className="num">{r.cache_rate !== null ? `${r.cache_rate.toFixed(1)}%` : '-'}</td>
                        <td className="num">{r.avg_per_call !== null ? fmtTokens(r.avg_per_call) : '-'}</td>
                        <td className="num">{displayCost(r.cost_usd, cc)}</td>
                      </tr>
                    )
                  })}
                </tbody>
              </table>
            </div>
          </div>
        </>
      )}

      {detailModel && (
        <ModelDetailDrawer
          model={detailModel}
          baseFilter={baseFilter}
          overviewTotal={totalTokensAll}
          prices={prices}
          cc={cc}
          rangeLabel={rangeLabel}
          isSingleDay={isSingleDay}
          onClose={() => setDetailModel(null)}
        />
      )}
    </>
  )
}

/** 单个模型的用量详情抽屉：Token 构成、趋势、来源/厂商分布与最近调用 */
function ModelDetailDrawer({
  model,
  baseFilter,
  overviewTotal,
  prices,
  cc,
  rangeLabel,
  isSingleDay,
  onClose,
}: {
  model: string
  baseFilter: RecordFilter
  overviewTotal: number
  prices: ModelPrice[]
  cc: CurrencyContext
  rangeLabel: string
  isSingleDay: boolean
  onClose: () => void
}) {
  const isDark = useIsDark()
  const chartTextColor = isDark ? '#8b9bb4' : '#64748b'
  const chartSplitColor = isDark ? 'rgba(255, 255, 255, 0.07)' : 'rgba(15, 23, 42, 0.07)'

  const [dash, setDash] = useState<DashboardData | null>(null)
  const [insights, setInsights] = useState<AnalyticsInsights | null>(null)
  const [records, setRecords] = useState<UsageRecord[]>([])
  const [hourly, setHourly] = useState<HourTrendPoint[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)

  const filterKey = JSON.stringify({ ...baseFilter, model_name: model })

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  useEffect(() => {
    let cancelled = false
    const f = JSON.parse(filterKey) as RecordFilter
    setLoading(true)
    setError(null)
    Promise.all([
      getDashboard(f),
      getAnalyticsInsights(f),
      listRecords(f, 0, 20),
      isSingleDay ? getHourlyTrend(f) : Promise.resolve([] as HourTrendPoint[]),
    ])
      .then(([d, ins, recs, hrs]) => {
        if (cancelled) return
        setDash(d)
        setInsights(ins)
        setRecords(recs.rows)
        setHourly(hrs)
      })
      .catch((e) => {
        if (!cancelled) setError(String(e))
      })
      .finally(() => {
        if (!cancelled) setLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [filterKey, isSingleDay])

  const stats = useMemo(() => {
    const o = dash?.overview
    const prompt = o?.prompt_tokens ?? 0
    const cached = Math.min(o?.cached_tokens ?? 0, prompt)
    const uncached = Math.max(0, prompt - cached)
    const completion = o?.completion_tokens ?? 0
    const total = o?.total_tokens ?? 0
    const calls = o?.record_count ?? 0
    return {
      prompt,
      cached,
      uncached,
      completion,
      total,
      calls,
      cost: o?.cost_usd ?? null,
      cacheRate: prompt > 0 ? (cached / prompt) * 100 : null,
      avgPerCall: calls > 0 ? Math.round(total / calls) : null,
      share: overviewTotal > 0 ? (total / overviewTotal) * 100 : null,
    }
  }, [dash, overviewTotal])

  const price = useMemo(() => {
    const matches = prices.filter((p) => p.model_name === model)
    if (matches.length === 0) return null
    const providerKeys = new Set((dash?.by_provider ?? []).map((b) => b.key))
    return matches.find((p) => providerKeys.has(p.provider_code)) ?? matches[0]
  }, [prices, model, dash?.by_provider])

  const trendPoints = dash?.trend ?? []
  const hasTrend = isSingleDay ? hourly.some((p) => p.total_tokens > 0) : trendPoints.some((p) => p.total_tokens > 0)

  const trendOption = useMemo<EChartsOption>(() => {
    const axisCommon = {
      axisLabel: { color: chartTextColor, fontSize: 11 },
      splitLine: { lineStyle: { color: chartSplitColor, type: 'dashed' as const } },
    }
    if (isSingleDay) {
      const points = hourly
      return {
        tooltip: {
          ...glassTooltip(isDark),
          trigger: 'axis',
          formatter: (params: unknown) => {
            const arr = Array.isArray(params) ? params : [params]
            const idx = (arr[0] as { dataIndex?: number } | undefined)?.dataIndex
            const pt = idx !== undefined ? points[idx] : undefined
            if (!pt) return ''
            return [
              `<strong>${escapeHtml(`${Number(pt.hour.slice(11))}:00`)}</strong>`,
              `Token：<strong>${fmtTokens(pt.total_tokens)}</strong>`,
              `费用：${escapeHtml(displayCost(pt.cost_usd, cc))} · ${pt.record_count} 次`,
            ].join('<br/>')
          },
        },
        grid: { left: 56, right: 16, top: 16, bottom: 26 },
        xAxis: {
          type: 'category',
          data: points.map((p) => `${Number(p.hour.slice(11))}:00`),
          axisLabel: { interval: 3, color: chartTextColor },
          axisLine: { show: false },
          axisTick: { show: false },
        },
        yAxis: [{ type: 'value', ...axisCommon }],
        series: [
          {
            name: 'Token',
            type: 'bar',
            data: points.map((p) => p.total_tokens),
            itemStyle: { color: vLinear('#6366f1', 'rgba(99, 102, 241, 0.28)'), borderRadius: [5, 5, 0, 0] },
            barMaxWidth: 16,
          },
        ],
      }
    }
    const points = trendPoints
    return {
      tooltip: {
        ...glassTooltip(isDark),
        trigger: 'axis',
        axisPointer: { type: 'shadow' },
        formatter: (params: unknown) => {
          const arr = Array.isArray(params) ? params : [params]
          const idx = (arr[0] as { dataIndex?: number } | undefined)?.dataIndex
          const pt = idx !== undefined ? points[idx] : undefined
          if (!pt) return ''
          const cached = Math.min(pt.cached_tokens, pt.prompt_tokens)
          const uncached = Math.max(0, pt.prompt_tokens - cached)
          return [
            `<strong>${escapeHtml(pt.day)}</strong>`,
            `未缓存输入：${fmtTokens(uncached)}`,
            `缓存命中：${fmtTokens(cached)}`,
            `输出：${fmtTokens(pt.completion_tokens)}`,
            `合计：<strong>${fmtTokens(pt.total_tokens)}</strong>`,
            `费用：${escapeHtml(displayCost(pt.cost_usd, cc))} · ${pt.record_count} 次`,
          ].join('<br/>')
        },
      },
      grid: { left: 56, right: 16, top: 16, bottom: 26 },
      xAxis: {
        type: 'category',
        data: points.map((p) => p.day.slice(5)),
        axisLabel: { color: chartTextColor },
        axisLine: { show: false },
        axisTick: { show: false },
      },
      yAxis: [{ type: 'value', ...axisCommon }],
      series: [
        {
          name: '未缓存输入',
          type: 'bar',
          stack: 'tok',
          barMaxWidth: 24,
          data: points.map((p) => Math.max(0, p.prompt_tokens - Math.min(p.cached_tokens, p.prompt_tokens))),
          itemStyle: { color: COLOR_UNCACHED },
        },
        {
          name: '缓存命中',
          type: 'bar',
          stack: 'tok',
          barMaxWidth: 24,
          data: points.map((p) => Math.min(p.cached_tokens, p.prompt_tokens)),
          itemStyle: { color: COLOR_CACHED },
        },
        {
          name: '输出',
          type: 'bar',
          stack: 'tok',
          barMaxWidth: 24,
          data: points.map((p) => p.completion_tokens),
          itemStyle: { color: COLOR_OUTPUT, borderRadius: [5, 5, 0, 0] },
        },
      ],
    }
  }, [isSingleDay, hourly, trendPoints, cc, isDark, chartTextColor, chartSplitColor])

  const composition = [
    { label: '未缓存输入', value: stats.uncached, color: COLOR_UNCACHED },
    { label: '缓存命中', value: stats.cached, color: COLOR_CACHED },
    { label: '输出', value: stats.completion, color: COLOR_OUTPUT },
  ]

  // by_source 在后端会刻意忽略 source 筛选（供看板来源标签栏显示全部软件），
  // 详情抽屉里的占比是相对当前筛选口径计算的，所以这里按当前 source 筛选再收敛一次
  const sources = (dash?.by_source ?? []).filter((s) => !baseFilter.source || s.key === baseFilter.source)
  const sourceMax = Math.max(1, ...sources.map((s) => s.total_tokens))
  const providers = dash?.by_provider ?? []
  const cacheSaved = insights?.cache_savings_usd ?? 0

  return (
    <div className="drawer-backdrop" onClick={onClose}>
      <div className="drawer-panel" onClick={(e) => e.stopPropagation()}>
        <div className="drawer-head">
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
            <Cpu size={17} style={{ color: 'var(--accent-fg)', flexShrink: 0 }} />
            <h3 className="model-drawer-title" title={`模型用量详情 · ${model}`}>
              模型用量详情 · {model}
            </h3>
          </div>
          <button className="btn small" onClick={onClose} title="关闭 (Esc)">
            <X size={14} />
            关闭
          </button>
        </div>

        <div className="drawer-body">
          {error && (
            <div className="error-box">
              <AlertTriangle size={15} />
              <span>加载失败: {error}</span>
            </div>
          )}

          {loading && !dash ? (
            <>
              <div className="skeleton" style={{ height: 96 }} />
              <div className="skeleton" style={{ height: 210 }} />
              <div className="skeleton" style={{ height: 160 }} />
            </>
          ) : dash ? (
            <>
              {/* ── 核心指标 ── */}
              <div className="savings-banner">
                <div className="savings-box highlight">
                  <div className="stat-label">{rangeLabel}总 Token</div>
                  <div className="savings-val">{fmtTokens(stats.total)}</div>
                  <div className="stat-hint">
                    {stats.share !== null && `占当前筛选 ${stats.share.toFixed(1)}% · `}
                    {stats.calls} 次调用
                  </div>
                </div>
                <div className="savings-box">
                  <div className="stat-label">未缓存输入</div>
                  <div className="savings-val">{fmtTokens(stats.uncached)}</div>
                  <div className="stat-hint">
                    {stats.prompt > 0 ? `占输入 ${sharePct(stats.uncached, stats.prompt)}%` : '无输入 Token'}
                  </div>
                </div>
                <div className="savings-box">
                  <div className="stat-label">缓存命中</div>
                  <div className="savings-val">{fmtTokens(stats.cached)}</div>
                  <div className="stat-hint">
                    {stats.cacheRate !== null ? `缓存率 ${stats.cacheRate.toFixed(1)}%` : '无缓存命中'}
                  </div>
                </div>
                <div className="savings-box">
                  <div className="stat-label">输出</div>
                  <div className="savings-val">{fmtTokens(stats.completion)}</div>
                  <div className="stat-hint">
                    {stats.total > 0 ? `占总量 ${sharePct(stats.completion, stats.total)}%` : '-'}
                  </div>
                </div>
                <div className="savings-box">
                  <div className="stat-label">估算费用</div>
                  <div className="savings-val">{displayCost(stats.cost, cc)}</div>
                  <div className="stat-hint">
                    {cacheSaved > 0.0001 ? `缓存已节省 ${displayCost(cacheSaved, cc)}` : '暂无缓存节省'}
                  </div>
                </div>
                <div className="savings-box">
                  <div className="stat-label">调用次数</div>
                  <div className="savings-val">{stats.calls.toLocaleString('en-US')}</div>
                  <div className="stat-hint">
                    {stats.avgPerCall !== null ? `单次均耗 ${fmtTokens(stats.avgPerCall)}` : '-'}
                  </div>
                </div>
              </div>

              {/* ── Token 构成 ── */}
              {stats.total > 0 && (
                <div>
                  <div className="model-section-title">Token 构成</div>
                  <div className="model-comp-bar">
                    {composition
                      .filter((s) => s.value > 0)
                      .map((s) => (
                        <span
                          key={s.label}
                          style={{ width: `${(s.value / stats.total) * 100}%`, background: s.color }}
                          title={`${s.label}: ${fmtTokens(s.value)}`}
                        />
                      ))}
                  </div>
                  <div className="model-comp-legend">
                    {composition.map((s) => (
                      <span key={s.label}>
                        <i style={{ background: s.color }} />
                        {s.label} {fmtTokens(s.value)}（{sharePct(s.value, stats.total)}%）
                      </span>
                    ))}
                  </div>
                </div>
              )}

              {/* ── 用量趋势 ── */}
              <div>
                <div className="model-section-title">
                  {isSingleDay ? `${rangeLabel} 24 小时用量` : `${rangeLabel}每日用量趋势`}
                </div>
                {hasTrend ? (
                  <Chart option={trendOption} height={210} />
                ) : (
                  <p className="muted">当前筛选下暂无趋势数据</p>
                )}
              </div>

              {/* ── 单价库信息 ── */}
              {price && (
                <div className="model-price-note">
                  <Info size={13} style={{ flexShrink: 0 }} />
                  <span>
                    单价库（{price.provider_name}）：输入 ${price.input_per_mtok}/M · 缓存 $
                    {price.cached_input_per_mtok ?? price.input_per_mtok}/M · 输出 ${price.output_per_mtok}/M
                  </span>
                </div>
              )}

              {/* ── 软件来源分布 ── */}
              {sources.length > 0 && (
                <div>
                  <div className="model-section-title">按软件来源分布</div>
                  <div className="rank-list">
                    {sources.map((s) => (
                      <div className="rank-row" key={s.key}>
                        <div className="rank-head">
                          <span className="rank-name">{sourceLabel(s.key)}</span>
                          <span className="rank-num">
                            {fmtTokens(s.total_tokens)}
                            <em>
                              {sharePct(s.total_tokens, stats.total)}% · {s.record_count} 次
                            </em>
                          </span>
                        </div>
                        <div className="rank-bar-bg">
                          <div
                            className="rank-bar"
                            style={{ width: `${Math.max((s.total_tokens / sourceMax) * 100, 0.5)}%` }}
                          />
                        </div>
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {/* ── 厂商分布 ── */}
              {providers.length > 0 && (
                <div>
                  <div className="model-section-title">按厂商分布</div>
                  <div className="row" style={{ gap: 6 }}>
                    {providers.map((p) => (
                      <span className="tag" key={p.key}>
                        {p.key} · {fmtTokens(p.total_tokens)} Tokens
                      </span>
                    ))}
                  </div>
                </div>
              )}

              {/* ── 最近调用 ── */}
              {records.length > 0 && (
                <div>
                  <div className="model-section-title">最近调用（最新 {records.length} 条）</div>
                  <div className="table-wrap">
                    <table className="data-table recent-table">
                      <thead>
                        <tr>
                          <th>时间</th>
                          <th>来源</th>
                          <th className="num">输入 / 缓存 / 输出</th>
                          <th className="num">费用</th>
                          <th>项目</th>
                        </tr>
                      </thead>
                      <tbody>
                        {records.map((r) => (
                          <tr key={r.id}>
                            <td className="num time">{fmtDate(r.recorded_at).slice(5)}</td>
                            <td>
                              <span className="tag">{sourceShort(r.source)}</span>
                            </td>
                            <td className="num">
                              ↑{fmtTokens(r.prompt_tokens)} / 缓{fmtTokens(r.cached_tokens)} / ↓
                              {fmtTokens(r.completion_tokens)}
                            </td>
                            <td className="num">{displayCost(r.cost_usd, cc)}</td>
                            <td className="muted ellipsis" title={r.project ?? undefined}>
                              {shortProject(r.project)}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                </div>
              )}
            </>
          ) : null}
        </div>
      </div>
    </div>
  )
}
