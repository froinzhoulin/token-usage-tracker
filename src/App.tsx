import { lazy, Suspense, useEffect, useState, type ReactNode } from 'react'
import {
  Activity,
  Bot,
  CalendarClock,
  CircleDollarSign,
  Cpu,
  KeyRound,
  Layers,
  LayoutGrid,
  Monitor,
  Moon,
  Network,
  PlugZap,
  Route,
  Server,
  ShieldCheck,
  SlidersHorizontal,
  Sun,
  TableProperties,
} from 'lucide-react'

import {
  getHealth,
  getSettings,
  inTauri,
  setSettings,
  type HealthInfo,
  type SettingsView,
} from './api/client'
import TitleBar from './components/TitleBar'
import type { AnalyticsView } from './pages/Dashboard'
import type { GatewaySection } from './pages/ProxyGatewayPage'
import {
  applyTheme,
  getStoredTheme,
  useAccent,
  type ThemeMode,
} from './utils/theme'
import './styles/global.css'

const Dashboard = lazy(() => import('./pages/Dashboard'))
const Records = lazy(() => import('./pages/Records'))
const CollectPage = lazy(() => import('./pages/CollectPage'))
const ProxyGatewayPage = lazy(() => import('./pages/ProxyGatewayPage'))
const SettingsPage = lazy(() => import('./pages/Settings'))

type MainTab = 'analytics' | 'gateway' | 'records' | 'collect' | 'settings'

type NavItem<T extends string> = { key: T; label: string; icon: ReactNode }

/** 数据分析：四个分析视角 */
const ANALYTICS_NAV: NavItem<AnalyticsView>[] = [
  { key: 'overview', label: '总览仪表盘', icon: <LayoutGrid size={16} strokeWidth={1.9} /> },
  { key: 'models', label: '模型用量', icon: <Cpu size={16} strokeWidth={1.9} /> },
  { key: 'cost', label: '成本与效率', icon: <CircleDollarSign size={16} strokeWidth={1.9} /> },
  { key: 'sessions', label: '会话与项目', icon: <Layers size={16} strokeWidth={1.9} /> },
  { key: 'patterns', label: '时间与习惯', icon: <CalendarClock size={16} strokeWidth={1.9} /> },
]

/** 网关：Agent 接入与模型编排，与数据分析平级 */
const GATEWAY_NAV: NavItem<GatewaySection>[] = [
  { key: 'agents', label: 'Agent', icon: <Bot size={16} strokeWidth={1.9} /> },
  { key: 'overview', label: '网关', icon: <Network size={16} strokeWidth={1.9} /> },
]

/** 网关 › 模型：供应商 / 路由与路由组 */
const GATEWAY_MODEL_NAV: NavItem<GatewaySection>[] = [
  { key: 'channels', label: '供应商', icon: <Server size={16} strokeWidth={1.9} /> },
  { key: 'routing', label: '路由与路由组', icon: <Route size={16} strokeWidth={1.9} /> },
]

/** 网关 › 接入：虚拟 Key 与实时流量 */
const GATEWAY_OPS_NAV: NavItem<GatewaySection>[] = [
  { key: 'keys', label: '虚拟 Key', icon: <KeyRound size={16} strokeWidth={1.9} /> },
  { key: 'traffic', label: '实时流量', icon: <Activity size={16} strokeWidth={1.9} /> },
]

const MANAGE_NAV: NavItem<Exclude<MainTab, 'analytics' | 'gateway'>>[] = [
  { key: 'collect', label: '集成中心', icon: <PlugZap size={16} strokeWidth={1.9} /> },
  { key: 'records', label: '用量明细', icon: <TableProperties size={16} strokeWidth={1.9} /> },
  { key: 'settings', label: '系统设置', icon: <SlidersHorizontal size={16} strokeWidth={1.9} /> },
]

const THEME_CYCLE: { mode: ThemeMode; label: string; icon: ReactNode }[] = [
  { mode: 'system', label: '跟随系统', icon: <Monitor size={14} strokeWidth={1.9} /> },
  { mode: 'light', label: '浅色毛玻璃', icon: <Sun size={14} strokeWidth={1.9} /> },
  { mode: 'dark', label: '深色微光', icon: <Moon size={14} strokeWidth={1.9} /> },
]

export default function App() {
  const [tab, setTab] = useState<MainTab>('analytics')
  const [analyticsView, setAnalyticsView] = useState<AnalyticsView>('overview')
  const [gatewaySection, setGatewaySection] = useState<GatewaySection>('overview')
  const [health, setHealth] = useState<HealthInfo | null>(null)
  const [themeMode, setThemeMode] = useState<ThemeMode>(() => getStoredTheme())
  const [accent, setAccent] = useAccent()
  const [settingsCache, setSettingsCache] = useState<SettingsView | null>(null)

  useEffect(() => {
    applyTheme(themeMode)
  }, [themeMode])

  useEffect(() => {
    getHealth()
      .then(setHealth)
      .catch(() => {})
    getSettings()
      .then((s) => {
        setSettingsCache(s)
        if (s.theme === 'light' || s.theme === 'dark' || s.theme === 'system') {
          setThemeMode(s.theme)
          applyTheme(s.theme)
        }
      })
      .catch(() => {})

    const syncTheme = (e: Event) => {
      const custom = e as CustomEvent<{ mode?: ThemeMode }>
      if (custom.detail?.mode) {
        setThemeMode(custom.detail.mode)
      }
    }
    window.addEventListener('app-theme-change', syncTheme)
    return () => window.removeEventListener('app-theme-change', syncTheme)
  }, [])

  function cycleTheme() {
    const idx = THEME_CYCLE.findIndex((t) => t.mode === themeMode)
    const next = THEME_CYCLE[(idx + 1) % THEME_CYCLE.length].mode
    setThemeMode(next)
    applyTheme(next)
    if (settingsCache) {
      const updated = { ...settingsCache, theme: next }
      setSettingsCache(updated)
      setSettings(updated).catch(() => {})
    }
  }

  const themeInfo = THEME_CYCLE.find((t) => t.mode === themeMode) ?? THEME_CYCLE[0]

  return (
    <div className="app-viewport">
      <div className="ambient-orb ambient-orb-1" aria-hidden="true" />
      <div className="ambient-orb ambient-orb-2" aria-hidden="true" />

      <TitleBar
        health={health}
        themeMode={themeMode}
        onCycleTheme={cycleTheme}
        accent={accent}
        onChangeAccent={setAccent}
      />

      <div className="app-shell">
        <aside className="sidebar">
          <nav className="sidebar-nav">
            <div className="sidebar-group-label">数据分析</div>
            {ANALYTICS_NAV.map((item) => {
              const active = tab === 'analytics' && analyticsView === item.key
              return (
                <button
                  key={item.key}
                  className={`side-btn ${active ? 'active' : ''}`}
                  onClick={() => {
                    setTab('analytics')
                    setAnalyticsView(item.key)
                  }}
                >
                  <span className="side-ico">{item.icon}</span>
                  <span>{item.label}</span>
                </button>
              )
            })}

            <div className="sidebar-group-label" style={{ marginTop: 10 }}>
              网关
            </div>
            {GATEWAY_NAV.map((item) => (
              <button
                key={item.key}
                className={`side-btn ${tab === 'gateway' && gatewaySection === item.key ? 'active' : ''}`}
                onClick={() => {
                  setTab('gateway')
                  setGatewaySection(item.key)
                }}
              >
                <span className="side-ico">{item.icon}</span>
                <span>{item.label}</span>
              </button>
            ))}

            <div className="sidebar-group-label sidebar-sub-label">模型</div>
            {GATEWAY_MODEL_NAV.map((item) => (
              <button
                key={item.key}
                className={`side-btn side-btn-nested ${
                  tab === 'gateway' && gatewaySection === item.key ? 'active' : ''
                }`}
                onClick={() => {
                  setTab('gateway')
                  setGatewaySection(item.key)
                }}
              >
                <span className="side-ico">{item.icon}</span>
                <span>{item.label}</span>
              </button>
            ))}

            <div className="sidebar-group-label sidebar-sub-label">接入</div>
            {GATEWAY_OPS_NAV.map((item) => (
              <button
                key={item.key}
                className={`side-btn side-btn-nested ${
                  tab === 'gateway' && gatewaySection === item.key ? 'active' : ''
                }`}
                onClick={() => {
                  setTab('gateway')
                  setGatewaySection(item.key)
                }}
              >
                <span className="side-ico">{item.icon}</span>
                <span>{item.label}</span>
              </button>
            ))}

            <div className="sidebar-group-label" style={{ marginTop: 10 }}>
              接入与管理
            </div>
            {MANAGE_NAV.map((item) => (
              <button
                key={item.key}
                className={`side-btn ${tab === item.key ? 'active' : ''}`}
                onClick={() => setTab(item.key)}
              >
                <span className="side-ico">{item.icon}</span>
                <span>{item.label}</span>
              </button>
            ))}
          </nav>

          <div className="sidebar-foot">
            <button
              className="theme-toggle-btn"
              onClick={cycleTheme}
              title="点击切换界面主题（跟随系统 / 浅色毛玻璃 / 深色微光）"
            >
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
                <span className="side-ico">{themeInfo.icon}</span>
                <span>{themeInfo.label}</span>
              </span>
              <span className="muted" style={{ fontSize: 11 }}>
                切换
              </span>
            </button>
            <div className="sidebar-privacy">
              <ShieldCheck size={13} strokeWidth={2} />
              <span>本地离线存储 · 隐私安全</span>
            </div>
          </div>
        </aside>

        <div className="main-area">
          <main className="content">
            <Suspense
              fallback={
                <div className="page" style={{ padding: 28 }}>
                  <div className="muted" style={{ fontSize: 13 }}>正在加载模块...</div>
                </div>
              }
            >
              {tab === 'analytics' && (
                <Dashboard
                  view={analyticsView}
                  onChangeView={setAnalyticsView}
                  onOpenSettings={() => setTab('settings')}
                />
              )}
              {tab === 'gateway' && (
                <ProxyGatewayPage
                  section={gatewaySection}
                  onNavigate={(next) => setGatewaySection(next)}
                />
              )}
              {tab === 'records' && <Records />}
              {tab === 'collect' && <CollectPage />}
              {tab === 'settings' && <SettingsPage />}
            </Suspense>
          </main>

          {health && !health.db_ready && inTauri() && (
            <footer className="warn-bar">后端未就绪: {health.message}</footer>
          )}
        </div>
      </div>
    </div>
  )
}
