import { useMemo, useState } from 'react'
import type { EChartsOption } from 'echarts'

import type { DistBucket, FlowLink, ModelPrice } from '../api/client'
import { glassTooltip } from '../utils/chartTheme'
import {
  costNumber,
  displayCost,
  escapeHtml,
  fmtCostNumber,
  fmtTokens,
  sourceLabel,
  type CurrencyContext,
} from '../utils/format'
import { useIsDark } from '../utils/theme'
import Chart from './Chart'

/** Token / 费用流向桑基图：软件(Source) → 厂商(Provider) → 模型(Model) */
export function TokenFlowSankey({
  links,
  cc,
  onSelectSource,
  onSelectModel,
}: {
  links: FlowLink[]
  cc: CurrencyContext
  onSelectSource?: (src: string) => void
  onSelectModel?: (model: string) => void
}) {
  const [metric, setMetric] = useState<'tokens' | 'cost'>('tokens')
  const isDark = useIsDark()
  const textColor = isDark ? '#cbd5e1' : '#334155'

  const { option, empty } = useMemo(() => {
    const srcToProv = new Map<string, number>()
    const provToMdl = new Map<string, number>()
    const nodeMeta = new Map<string, { kind: 'src' | 'prov' | 'mdl'; raw: string; label: string }>()

    for (const l of links) {
      const val = metric === 'cost' ? costNumber(l.cost_usd, cc) : l.total_tokens
      if (val <= 0) continue

      const srcId = `src:${l.source_app}`
      const provId = `prov:${l.provider}`
      const mdlId = `mdl:${l.model}`

      nodeMeta.set(srcId, { kind: 'src', raw: l.source_app, label: sourceLabel(l.source_app) })
      nodeMeta.set(provId, { kind: 'prov', raw: l.provider, label: l.provider })
      nodeMeta.set(mdlId, { kind: 'mdl', raw: l.model, label: l.model })

      const k1 = `${srcId}>>>${provId}`
      srcToProv.set(k1, (srcToProv.get(k1) ?? 0) + val)

      const k2 = `${provId}>>>${mdlId}`
      provToMdl.set(k2, (provToMdl.get(k2) ?? 0) + val)
    }

    const sankeyLinks: { source: string; target: string; value: number }[] = []
    for (const [k, v] of srcToProv) {
      const [source, target] = k.split('>>>')
      sankeyLinks.push({ source, target, value: Number(v.toFixed(4)) })
    }
    for (const [k, v] of provToMdl) {
      const [source, target] = k.split('>>>')
      sankeyLinks.push({ source, target, value: Number(v.toFixed(4)) })
    }

    const paletteByKind: Record<'src' | 'prov' | 'mdl', string> = {
      src: '#6366f1',
      prov: '#a855f7',
      mdl: '#10b981',
    }

    const nodes = Array.from(nodeMeta.entries()).map(([id, m]) => ({
      name: id,
      displayName: m.label,
      rawKey: m.raw,
      kind: m.kind,
      itemStyle: { color: paletteByKind[m.kind], borderRadius: 4 },
    }))

    const opt: EChartsOption = {
      tooltip: {
        ...glassTooltip(isDark),
        trigger: 'item',
        formatter: (p: unknown) => {
          const item = p as {
            dataType?: string
            data?: { source?: string; target?: string; value?: number; displayName?: string }
            value?: number
          }
          const fmt = (n: number) =>
            metric === 'cost' ? fmtCostNumber(n, cc) : fmtTokens(Math.round(n))
          if (item.dataType === 'edge' && item.data) {
            const s = nodeMeta.get(item.data.source ?? '')?.label ?? item.data.source
            const t = nodeMeta.get(item.data.target ?? '')?.label ?? item.data.target
            return `<strong>${escapeHtml(s)} → ${escapeHtml(t)}</strong><br/>${fmt(item.data.value ?? 0)}`
          }
          return `<strong>${escapeHtml(item.data?.displayName ?? '')}</strong><br/>${fmt(item.value ?? 0)}`
        },
      },
      series: [
        {
          type: 'sankey',
          left: 12,
          right: 136,
          top: 12,
          bottom: 12,
          nodeWidth: 13,
          nodeGap: 11,
          emphasis: { focus: 'adjacency' },
          lineStyle: { color: 'gradient', curveness: 0.5, opacity: isDark ? 0.36 : 0.42 },
          label: {
            color: textColor,
            fontSize: 12,
            formatter: (p: unknown) => {
              const d = (p as { data?: { displayName?: string } }).data
              const name = d?.displayName ?? ''
              return name.length > 22 ? `${name.slice(0, 21)}…` : name
            },
          },
          data: nodes,
          links: sankeyLinks,
        },
      ],
    }

    return { option: opt, empty: sankeyLinks.length === 0 }
  }, [links, metric, cc, isDark, textColor])

  const handleClick = (params: unknown) => {
    const p = params as { dataType?: string; data?: { kind?: string; rawKey?: string } }
    if (p.dataType !== 'node' || !p.data?.rawKey) return
    if (p.data.kind === 'src') onSelectSource?.(p.data.rawKey)
    if (p.data.kind === 'mdl' && p.data.rawKey !== '(未标注模型)') onSelectModel?.(p.data.rawKey)
  }

  return (
    <div className="panel">
      <div className="panel-head">
        <div>
          <h3>Token 流向分析（软件 → 厂商 → 模型）</h3>
          <span className="muted" style={{ fontSize: 12 }}>
            点击左侧软件或右侧模型节点可直接联动筛选
          </span>
        </div>
        <div className="seg seg-sm">
          <button
            className={`seg-btn ${metric === 'tokens' ? 'active' : ''}`}
            onClick={() => setMetric('tokens')}
          >
            按 Token
          </button>
          <button
            className={`seg-btn ${metric === 'cost' ? 'active' : ''}`}
            onClick={() => setMetric('cost')}
          >
            按费用
          </button>
        </div>
      </div>
      {empty ? (
        <p className="muted">当前筛选下暂无流向数据</p>
      ) : (
        <Chart option={option} height={310} onEvents={{ click: handleClick }} />
      )}
    </div>
  )
}

/** 模型效率象限气泡图：X = 单次均耗 Token，Y = 单次均价，气泡大小 = 总费用/总Token */
export function ModelEfficiencyScatter({
  models,
  cc,
  onSelectModel,
}: {
  models: DistBucket[]
  cc: CurrencyContext
  onSelectModel?: (model: string) => void
}) {
  const isDark = useIsDark()
  const textColor = isDark ? '#8b9bb4' : '#64748b'
  const splitColor = isDark ? 'rgba(255, 255, 255, 0.07)' : 'rgba(15, 23, 42, 0.07)'

  const { option, empty } = useMemo(() => {
    const pts = models
      .filter((m) => m.record_count > 0 && m.total_tokens > 0)
      .map((m) => {
        const avgTok = Math.round(m.total_tokens / m.record_count)
        const totalCost = costNumber(m.cost_usd, cc)
        const avgCost = totalCost / m.record_count
        const cacheRate =
          m.prompt_tokens > 0 ? (Math.min(m.cached_tokens, m.prompt_tokens) / m.prompt_tokens) * 100 : 0
        return {
          name: m.key,
          value: [avgTok, Number(avgCost.toFixed(5)), totalCost, m.record_count, cacheRate],
        }
      })

    const maxCost = Math.max(...pts.map((p) => p.value[2]), 1e-6)
    const opt: EChartsOption = {
      tooltip: {
        ...glassTooltip(isDark),
        trigger: 'item',
        formatter: (p: unknown) => {
          const item = p as { name?: string; value?: number[] }
          const v = item.value ?? [0, 0, 0, 0, 0]
          return [
            `<strong>${escapeHtml(item.name ?? '')}</strong>`,
            `单次均耗：${fmtTokens(v[0])} Tokens`,
            `单次均价：${fmtCostNumber(v[1], cc)}`,
            `累计费用：${fmtCostNumber(v[2], cc)}（${v[3]} 次）`,
            `缓存命中率：${v[4].toFixed(1)}%`,
          ].join('<br/>')
        },
      },
      grid: { left: 68, right: 28, top: 24, bottom: 42 },
      xAxis: {
        type: 'value',
        name: '单次均耗 (Tokens)',
        nameLocation: 'middle',
        nameGap: 26,
        nameTextStyle: { color: textColor, fontSize: 12 },
        axisLabel: {
          color: textColor,
          formatter: (v: number) => (v >= 1000 ? `${(v / 1000).toFixed(0)}k` : `${v}`),
        },
        splitLine: { lineStyle: { color: splitColor, type: 'dashed' } },
      },
      yAxis: {
        type: 'value',
        name: `单次均价 (${cc.display})`,
        nameTextStyle: { color: textColor, fontSize: 12 },
        axisLabel: { color: textColor },
        splitLine: { lineStyle: { color: splitColor, type: 'dashed' } },
      },
      series: [
        {
          type: 'scatter',
          data: pts,
          symbolSize: (val: number[]) => {
            const ratio = Math.sqrt((val[2] ?? 0) / maxCost)
            return Math.max(14, Math.min(48, 14 + ratio * 34))
          },
          itemStyle: {
            color: 'rgba(99, 102, 241, 0.72)',
            borderColor: '#818cf8',
            borderWidth: 1.5,
            shadowBlur: 14,
            shadowColor: 'rgba(99, 102, 241, 0.35)',
          },
          label: {
            show: true,
            position: 'top',
            color: textColor,
            fontSize: 11,
            formatter: (p: unknown) => {
              const n = (p as { name?: string }).name ?? ''
              return n.length > 16 ? `${n.slice(0, 15)}…` : n
            },
          },
        },
      ],
    }
    return { option: opt, empty: pts.length === 0 }
  }, [models, cc, isDark, textColor, splitColor])

  return (
    <div className="panel">
      <div className="panel-head">
        <div>
          <h3>模型性价比象限（单次均耗 vs 单次均价）</h3>
          <span className="muted" style={{ fontSize: 12 }}>
            气泡大小代表累计费用 · 右上角为高耗高价主力，左下角为轻量高性价比模型
          </span>
        </div>
      </div>
      {empty ? (
        <p className="muted">暂无模型费用数据</p>
      ) : (
        <Chart
          option={option}
          height={290}
          onEvents={{
            click: (p: unknown) => {
              const name = (p as { name?: string }).name
              if (name && name !== '(未标注)') onSelectModel?.(name)
            },
          }}
        />
      )}
    </div>
  )
}

/** 各维度缓存命中率横向对比 */
export function CacheRateComparison({
  buckets,
  dim,
  onToggleDim,
}: {
  buckets: DistBucket[]
  dim: 'source' | 'model'
  onToggleDim: (d: 'source' | 'model') => void
}) {
  const rows = useMemo(() => {
    return buckets
      .filter((b) => b.prompt_tokens > 0)
      .map((b) => {
        const cached = Math.min(b.cached_tokens, b.prompt_tokens)
        const rate = (cached / b.prompt_tokens) * 100
        return {
          key: b.key,
          label: dim === 'source' ? sourceLabel(b.key) : b.key,
          rate,
          cached,
          prompt: b.prompt_tokens,
        }
      })
      .sort((a, b) => b.rate - a.rate)
      .slice(0, 10)
  }, [buckets, dim])

  return (
    <div className="panel">
      <div className="panel-head">
        <h3>缓存命中率对比</h3>
        <div className="seg seg-sm">
          <button
            className={`seg-btn ${dim === 'source' ? 'active' : ''}`}
            onClick={() => onToggleDim('source')}
          >
            按软件
          </button>
          <button
            className={`seg-btn ${dim === 'model' ? 'active' : ''}`}
            onClick={() => onToggleDim('model')}
          >
            按模型
          </button>
        </div>
      </div>
      {rows.length === 0 ? (
        <p className="muted">当前筛选下暂无输入 Token 数据</p>
      ) : (
        <div className="rank-list">
          {rows.map((r) => (
            <div className="rank-row" key={r.key}>
              <div className="rank-head">
                <span className="rank-name">{r.label}</span>
                <span className="rank-num">
                  {r.rate.toFixed(1)}%
                  <em>
                    缓存 {fmtTokens(r.cached)} / 输入 {fmtTokens(r.prompt)}
                  </em>
                </span>
              </div>
              <div className="rank-bar-bg">
                <div
                  className="rank-bar"
                  style={{
                    width: `${Math.max(r.rate, 0.8)}%`,
                    background:
                      r.rate >= 60
                        ? 'linear-gradient(90deg, #10b981, #34d399)'
                        : r.rate >= 25
                          ? 'linear-gradient(90deg, #6366f1, #38bdf8)'
                          : 'linear-gradient(90deg, #f59e0b, #fbbf24)',
                  }}
                />
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

/** What-If 模型替换费用模拟器：用当前筛选区间的真实 Token 结构试算换模型能省多少钱 */
export function ModelCostSimulator({
  prices,
  uncachedTokens,
  cachedTokens,
  completionTokens,
  actualCostUsd,
  cc,
}: {
  prices: ModelPrice[]
  uncachedTokens: number
  cachedTokens: number
  completionTokens: number
  actualCostUsd: number | null
  cc: CurrencyContext
}) {
  const [targetModel, setTargetModel] = useState<string>('')

  const calcUsd = (p: ModelPrice) => {
    const cachedRate = p.cached_input_per_mtok ?? p.input_per_mtok
    return (
      (uncachedTokens / 1_000_000) * p.input_per_mtok +
      (cachedTokens / 1_000_000) * cachedRate +
      (completionTokens / 1_000_000) * p.output_per_mtok
    )
  }

  const ranked = useMemo(() => {
    return prices
      .map((p) => ({ price: p, simUsd: calcUsd(p) }))
      .sort((a, b) => a.simUsd - b.simUsd)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [prices, uncachedTokens, cachedTokens, completionTokens])

  const selected = useMemo(() => {
    if (ranked.length === 0) return null
    if (targetModel) {
      const hit = ranked.find((r) => r.price.model_name === targetModel)
      if (hit) return hit
    }
    return ranked.find((r) => r.price.model_name === 'deepseek-v4-flash') ?? ranked[0]
  }, [ranked, targetModel])

  const totalTokens = uncachedTokens + cachedTokens + completionTokens
  const diffUsd = selected && actualCostUsd !== null ? selected.simUsd - actualCostUsd : null
  const diffPct =
    diffUsd !== null && actualCostUsd && actualCostUsd > 0 ? (diffUsd / actualCostUsd) * 100 : null

  return (
    <div className="panel">
      <div className="panel-head">
        <div>
          <h3>What-If 模型替换费用模拟器</h3>
          <span className="muted" style={{ fontSize: 12 }}>
            按当前筛选区间的真实 Token 结构（未缓存 {fmtTokens(uncachedTokens)} / 缓存{' '}
            {fmtTokens(cachedTokens)} / 输出 {fmtTokens(completionTokens)}）实时试算
          </span>
        </div>
        {ranked.length > 0 && (
          <select
            className="filter-select"
            style={{ maxWidth: 240 }}
            value={selected?.price.model_name ?? ''}
            onChange={(e) => setTargetModel(e.target.value)}
          >
            {prices.map((p) => (
              <option key={`${p.provider_code}:${p.model_name}`} value={p.model_name}>
                {p.provider_name} · {p.model_name}
              </option>
            ))}
          </select>
        )}
      </div>

      {totalTokens === 0 || !selected ? (
        <p className="muted">当前筛选下暂无 Token 数据可用于模拟试算</p>
      ) : (
        <>
          <div className="savings-banner">
            <div className="savings-box">
              <div className="stat-label">当前实际 / 估算费用</div>
              <div className="savings-val">{displayCost(actualCostUsd, cc)}</div>
              <div className="stat-hint">总计 {fmtTokens(totalTokens)} Tokens</div>
            </div>
            <div className="savings-box">
              <div className="stat-label">全部换为 {selected.price.model_name}</div>
              <div className="savings-val" style={{ color: 'var(--accent-fg)' }}>
                {displayCost(selected.simUsd, cc)}
              </div>
              <div className="stat-hint">
                输入 ${selected.price.input_per_mtok}/M · 输出 ${selected.price.output_per_mtok}/M
              </div>
            </div>
            <div className={`savings-box ${diffUsd !== null && diffUsd < 0 ? 'highlight' : ''}`}>
              <div className="stat-label">
                {diffUsd !== null && diffUsd <= 0 ? '预计可节省' : '预计费用变化'}
              </div>
              <div
                className="savings-val"
                style={diffUsd !== null && diffUsd > 0 ? { color: 'var(--warn)' } : undefined}
              >
                {diffUsd === null
                  ? '-'
                  : `${diffUsd <= 0 ? '-' : '+'}${displayCost(Math.abs(diffUsd), cc)}`}
              </div>
              <div className="stat-hint">
                {diffPct !== null
                  ? `${diffPct <= 0 ? '降低' : '增加'} ${Math.abs(diffPct).toFixed(1)}%`
                  : '当前无基准费用'}
              </div>
            </div>
          </div>

          <div style={{ marginTop: 12 }}>
            <div className="muted" style={{ fontSize: 12, marginBottom: 6 }}>
              同批 Token 快捷横向对比（点击切换模拟目标）：
            </div>
            <div className="row" style={{ gap: 8 }}>
              {ranked.slice(0, 5).map((r) => {
                const active = r.price.model_name === selected.price.model_name
                return (
                  <button
                    key={`${r.price.provider_code}:${r.price.model_name}`}
                    className={`src-chip ${active ? 'active' : ''}`}
                    onClick={() => setTargetModel(r.price.model_name)}
                  >
                    {r.price.model_name}
                    <em>{displayCost(r.simUsd, cc)}</em>
                  </button>
                )
              })}
            </div>
          </div>
        </>
      )}
    </div>
  )
}
