import { AlertTriangle, Check, CheckCircle2, Copy, Network, Play, RefreshCw, Square } from 'lucide-react'

import { GatewayProvider, useGateway } from './gateway/GatewayContext'
import AgentsSection from './gateway/AgentsSection'
import ChannelsSection from './gateway/ChannelsSection'
import KeysSection from './gateway/KeysSection'
import OverviewSection from './gateway/OverviewSection'
import RoutingSection from './gateway/RoutingSection'
import TrafficSection from './gateway/TrafficSection'
import type { GatewaySection } from './gateway/types'

export type { GatewaySection }

/** 每个子视图各自的标题与一句话说明（页头随视图变化） */
const SECTION_META: Record<GatewaySection, { title: string; desc: string }> = {
  overview: {
    title: '网关',
    desc: '运行状态 · 24 小时指标 · 监听与风控配置 · 渠道性能体检',
  },
  agents: {
    title: 'Agent',
    desc: '已接入的 Agent 点一下换模型，未接入的一键写入网关配置',
  },
  channels: {
    title: '供应商',
    desc: '托管上游 API Key、测速、导入模型与查余额',
  },
  routing: {
    title: '路由与路由组',
    desc: '路由规则按模型名 / 路径匹配；路由组给 Agent 一个自带主备的具名入口',
  },
  keys: {
    title: '虚拟 Key',
    desc: '为不同工具与项目签发独立令牌，做归因、限流与预算熔断',
  },
  traffic: {
    title: '实时流量',
    desc: '逐条查看代理请求的状态、协议链路、首字延迟与费用',
  },
}

function GatewayShell() {
  const {
    section,
    status,
    config,
    baseUrl,
    savingCfg,
    saveConfig,
    reload,
    toast,
    copiedKey,
    copyText,
  } = useGateway()

  const meta = SECTION_META[section]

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
            <span>{meta.title}</span>
            <span className={`gw-pill ${status?.running ? 'gw-pill-ok' : 'gw-pill-warn'}`}>
              <span className="gw-dot" />
              {status?.running ? `运行中 · ${status.bind_addr}:${status.port}` : '已暂停'}
            </span>
          </h1>
          <p className="muted" style={{ marginTop: 4, fontSize: 13 }}>
            {meta.desc}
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
          <button className="btn-ghost" onClick={reload} title="热重载网关">
            <RefreshCw size={14} />
            <span>重载</span>
          </button>
          {config && (
            <button
              className={config.enabled ? 'btn-ghost' : 'btn-primary'}
              disabled={savingCfg}
              onClick={() => saveConfig({ ...config, enabled: !config.enabled })}
            >
              {config.enabled ? <Square size={14} /> : <Play size={14} />}
              <span>{config.enabled ? '暂停网关' : '启动网关'}</span>
            </button>
          )}
        </div>
      </div>

      {/*
        所有子视图都保持挂载、只隐藏非当前视图：各视图里的表单状态（例如写了一半的
        路由规则）切到别的视图再回来时不会丢。只有实时流量会在切走时停掉自动刷新。
      */}
      <div hidden={section !== 'overview'}><OverviewSection /></div>
      <div hidden={section !== 'agents'}><AgentsSection /></div>
      <div hidden={section !== 'channels'}><ChannelsSection /></div>
      <div hidden={section !== 'routing'}><RoutingSection /></div>
      <div hidden={section !== 'keys'}><KeysSection /></div>
      <div hidden={section !== 'traffic'}><TrafficSection /></div>
    </div>
  )
}

export default function ProxyGatewayPage({
  section,
  onNavigate,
}: {
  section: GatewaySection
  /** 页内跳转（例如从供应商的模型列表直接去新建路由） */
  onNavigate?: (next: GatewaySection) => void
}) {
  return (
    <GatewayProvider section={section} onNavigate={onNavigate}>
      <GatewayShell />
    </GatewayProvider>
  )
}
