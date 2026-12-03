import * as echarts from 'echarts'

export const BENTO_PALETTE = [
  '#6366f1',
  '#10b981',
  '#0ea5e9',
  '#f59e0b',
  '#a855f7',
  '#ec4899',
  '#64748b',
]

/** 统一的毛玻璃深/浅色 ECharts Tooltip 样式 */
export function glassTooltip(isDark: boolean) {
  return {
    backgroundColor: isDark ? 'rgba(15, 20, 30, 0.9)' : 'rgba(255, 255, 255, 0.94)',
    borderColor: isDark ? 'rgba(255, 255, 255, 0.12)' : 'rgba(15, 23, 42, 0.1)',
    borderWidth: 1,
    padding: [9, 13],
    textStyle: {
      color: isDark ? '#f1f5f9' : '#0f172a',
      fontSize: 12,
    },
    extraCssText:
      'backdrop-filter: blur(12px); -webkit-backdrop-filter: blur(12px); border-radius: 10px; box-shadow: 0 12px 32px rgba(0, 0, 0, 0.22);',
  }
}

/** 垂直线性渐变辅助器 */
export function vLinear(topColor: string, bottomColor: string) {
  return new echarts.graphic.LinearGradient(0, 0, 0, 1, [
    { offset: 0, color: topColor },
    { offset: 1, color: bottomColor },
  ])
}
