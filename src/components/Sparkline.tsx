/** 轻量级纯 SVG 迷你趋势线(Sparkline), 用于 KPI 卡片 */
interface SparklineProps {
  values: number[]
  color?: string
}

export default function Sparkline({ values, color = '#2563eb' }: SparklineProps) {
  if (values.length < 2) return null
  const w = 140
  const h = 26
  const pad = 2
  const max = Math.max(...values, 1e-9)
  const min = Math.min(...values, 0)
  const span = Math.max(max - min, 1e-9)
  const stepX = (w - pad * 2) / (values.length - 1)

  const pts = values.map((v, i) => {
    const x = pad + i * stepX
    const y = h - pad - ((v - min) / span) * (h - pad * 2)
    return `${x.toFixed(1)},${y.toFixed(1)}`
  })
  const polyline = pts.join(' ')
  const area = `${pad},${h - pad} ${polyline} ${(w - pad).toFixed(1)},${h - pad}`

  return (
    <svg className="sparkline-svg" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" aria-hidden="true">
      <polygon points={area} fill={color} fillOpacity={0.12} />
      <polyline
        points={polyline}
        fill="none"
        stroke={color}
        strokeWidth={1.75}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}
