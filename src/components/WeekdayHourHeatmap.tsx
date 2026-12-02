import { useMemo, useState } from 'react'

import type { HourTrendPoint } from '../api/client'
import { costNumber, displayCost, fmtTokens, type CurrencyContext } from '../utils/format'

type MetricKey = 'tokens' | 'cost' | 'calls'

interface WeekdayHourHeatmapProps {
  /** 小时级聚合数据(hour 格式 YYYY-MM-DDTHH, 本地时区) */
  data: HourTrendPoint[]
  cc: CurrencyContext
  rangeLabel: string
}

interface Cell {
  tokens: number
  costUsd: number
  calls: number
}

const WEEKDAYS = ['周一', '周二', '周三', '周四', '周五', '周六', '周日']
const HOURS = Array.from({ length: 24 }, (_, i) => i)

const METRIC_OPTIONS: { key: MetricKey; label: string }[] = [
  { key: 'tokens', label: 'Token' },
  { key: 'cost', label: '费用' },
  { key: 'calls', label: '次数' },
]

function computeThresholds(values: number[]): [number, number, number] {
  const pos = values.filter((v) => v > 0).sort((a, b) => a - b)
  if (pos.length === 0) return [1, 2, 3]
  if (pos.length < 4) {
    const max = pos[pos.length - 1]
    return [max * 0.25, max * 0.5, max * 0.75]
  }
  const at = (q: number) => pos[Math.min(pos.length - 1, Math.floor((pos.length - 1) * q))]
  return [at(0.25), at(0.55), at(0.82)]
}

function toLevel(value: number, [t1, t2, t3]: [number, number, number]): 0 | 1 | 2 | 3 | 4 {
  if (value <= 0) return 0
  if (value <= t1) return 1
  if (value <= t2) return 2
  if (value <= t3) return 3
  return 4
}

export default function WeekdayHourHeatmap({ data, cc, rangeLabel }: WeekdayHourHeatmapProps) {
  const [metric, setMetric] = useState<MetricKey>('tokens')
  const [hovered, setHovered] = useState<{ d: number; h: number } | null>(null)

  const tz = useMemo(() => {
    try {
      return Intl.DateTimeFormat().resolvedOptions().timeZone || 'Local'
    } catch {
      return 'Local'
    }
  }, [])

  const { grid, levels, busiest } = useMemo(() => {
    const matrix: Cell[][] = Array.from({ length: 7 }, () =>
      Array.from({ length: 24 }, () => ({ tokens: 0, costUsd: 0, calls: 0 })),
    )

    for (const p of data) {
      if (p.hour.length < 13) continue
      const y = Number(p.hour.slice(0, 4))
      const m = Number(p.hour.slice(5, 7))
      const day = Number(p.hour.slice(8, 10))
      const h = Number(p.hour.slice(11, 13))
      if (!y || !m || !day || Number.isNaN(h) || h < 0 || h > 23) continue
      const dow = new Date(y, m - 1, day).getDay() // 0=日..6=六
      const rowIdx = (dow + 6) % 7 // 周一=0..周日=6
      const cell = matrix[rowIdx][h]
      cell.tokens += p.total_tokens
      cell.costUsd += p.cost_usd ?? 0
      cell.calls += p.record_count
    }

    const valOf = (c: Cell) => {
      if (metric === 'cost') return costNumber(c.costUsd > 0 ? c.costUsd : null, cc)
      if (metric === 'calls') return c.calls
      return c.tokens
    }

    const allVals: number[] = []
    let best: { d: number; h: number; val: number; cell: Cell } | null = null
    for (let d = 0; d < 7; d++) {
      for (let h = 0; h < 24; h++) {
        const v = valOf(matrix[d][h])
        if (v > 0) {
          allVals.push(v)
          if (!best || v > best.val) {
            best = { d, h, val: v, cell: matrix[d][h] }
          }
        }
      }
    }

    const thresholds = computeThresholds(allVals)
    const lvGrid: (0 | 1 | 2 | 3 | 4)[][] = matrix.map((row) =>
      row.map((c) => toLevel(valOf(c), thresholds)),
    )

    return { grid: matrix, levels: lvGrid, busiest: best }
  }, [data, metric, cc])

  const hoverCell = hovered ? grid[hovered.d][hovered.h] : null

  return (
    <div className="panel heatmap-panel">
      <div className="panel-head">
        <h3>
          按时段 <span className="rank-head-meta">（{rangeLabel}）</span>
        </h3>
        <div className="panel-tools">
          <div className="seg seg-sm">
            {METRIC_OPTIONS.map((m) => (
              <button
                key={m.key}
                className={`seg-btn ${metric === m.key ? 'active' : ''}`}
                onClick={() => setMetric(m.key)}
              >
                {m.label}
              </button>
            ))}
          </div>
          <span className="muted tz-label">{tz}</span>
        </div>
      </div>

      <div className="wh-wrap">
        <div className="wh-grid">
          {WEEKDAYS.map((dayName, d) => (
            <div className="wh-row" key={dayName}>
              <span className="wh-day-label">{dayName}</span>
              <div className="wh-cells">
                {HOURS.map((h) => {
                  const c = grid[d][h]
                  const lv = levels[d][h]
                  const hh = String(h).padStart(2, '0')
                  const tip =
                    c.tokens > 0 || c.calls > 0
                      ? `${dayName} ${hh}:00-${hh}:59\nToken: ${fmtTokens(c.tokens)}\n费用: ${displayCost(c.costUsd > 0 ? c.costUsd : null, cc)}\n调用: ${c.calls} 次`
                      : `${dayName} ${hh}:00 · 无记录`
                  return (
                    <span
                      key={h}
                      className={`hm-cell lv-${lv}`}
                      title={tip}
                      onMouseEnter={() => setHovered({ d, h })}
                      onMouseLeave={() => setHovered(null)}
                    />
                  )
                })}
              </div>
            </div>
          ))}
          <div className="wh-axis-row">
            <span className="wh-day-label" />
            <div className="wh-axis-ticks">
              {HOURS.map((h) => (
                <span key={h} className="wh-tick">
                  {h % 6 === 0 ? h : ''}
                </span>
              ))}
            </div>
          </div>
        </div>
      </div>

      <div className="cal-footer">
        <div className="cal-detail">
          {hovered && hoverCell ? (
            hoverCell.tokens > 0 || hoverCell.calls > 0 ? (
              <>
                <strong>
                  {WEEKDAYS[hovered.d]} {String(hovered.h).padStart(2, '0')}:00
                </strong>
                <span>{fmtTokens(hoverCell.tokens)} Token</span>
                <span>{displayCost(hoverCell.costUsd > 0 ? hoverCell.costUsd : null, cc)}</span>
                <span>{hoverCell.calls} 次调用</span>
              </>
            ) : (
              <>
                <strong>
                  {WEEKDAYS[hovered.d]} {String(hovered.h).padStart(2, '0')}:00
                </strong>
                <span className="muted">该时段无使用记录</span>
              </>
            )
          ) : busiest ? (
            <span>
              最忙：
              <strong>
                {WEEKDAYS[busiest.d]} {String(busiest.h).padStart(2, '0')}:00
              </strong>
              <span className="muted">
                （{fmtTokens(busiest.cell.tokens)} Token · {busiest.cell.calls} 次）
              </span>
            </span>
          ) : (
            <span className="muted">当前时间范围内暂无时段记录</span>
          )}
        </div>
        <div className="cal-legend">
          <span>少</span>
          <span className="hm-cell lv-0 legend-cell" />
          <span className="hm-cell lv-1 legend-cell" />
          <span className="hm-cell lv-2 legend-cell" />
          <span className="hm-cell lv-3 legend-cell" />
          <span className="hm-cell lv-4 legend-cell" />
          <span>多</span>
        </div>
      </div>
    </div>
  )
}
