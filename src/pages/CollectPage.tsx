import { useEffect, useState } from 'react'
import {
  Bot,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  CircleDashed,
  Code2,
  Copy,
  Cpu,
  Globe,
  PlusCircle,
  Radio,
  Sparkles,
  Terminal,
} from 'lucide-react'

import {
  addRecord,
  antigravityStatus,
  claudeCodeStatus,
  codexStatus,
  collectorStatus,
  cursorStatus,
  doubaoStatus,
  hermesStatus,
  mimoStatus,
  qoderStatus,
  traeStatus,
  workbuddyStatus,
  zcodeStatus,
  type AntigravityWatcherInfo,
  type ClaudeCodeWatcherInfo,
  type CodexWatcherInfo,
  type CollectorStatusInfo,
  type DoubaoWatcherInfo,
  type HermesWatcherInfo,
  type IdeWatcherInfo,
  type MimoWatcherInfo,
  type WorkBuddyWatcherInfo,
  type ZcodeWatcherInfo,
} from '../api/client'

interface IntegrationItem {
  id: string
  name: string
  category: string
  ok: boolean
  summary: string
  pathHint: string
  featured?: boolean
}

export default function CollectPage() {
  const [status, setStatus] = useState<CollectorStatusInfo | null>(null)
  const [watchers, setWatchers] = useState<{
    cc: ClaudeCodeWatcherInfo | null
    cx: CodexWatcherInfo | null
    wb: WorkBuddyWatcherInfo | null
    hm: HermesWatcherInfo | null
    mi: MimoWatcherInfo | null
    zc: ZcodeWatcherInfo | null
    db: DoubaoWatcherInfo | null
    ag: AntigravityWatcherInfo | null
    qd: IdeWatcherInfo | null
    tr: IdeWatcherInfo | null
    cu: IdeWatcherInfo | null
  }>({
    cc: null,
    cx: null,
    wb: null,
    hm: null,
    mi: null,
    zc: null,
    db: null,
    ag: null,
    qd: null,
    tr: null,
    cu: null,
  })

  const [copiedKey, setCopiedKey] = useState<string | null>(null)
  const [expandedCode, setExpandedCode] = useState<'doubao' | 'openai' | null>(null)

  // 手动上报表单
  const [model, setModel] = useState('deepseek-v4-flash')
  const [provider, setProvider] = useState('deepseek')
  const [prompt, setPrompt] = useState('')
  const [completion, setCompletion] = useState('')
  const [session, setSession] = useState('')
  const [cost, setCost] = useState('')
  const [msg, setMsg] = useState('')
  const [sending, setSending] = useState(false)

  useEffect(() => {
    Promise.all([
      collectorStatus().catch(() => null),
      claudeCodeStatus().catch(() => null),
      codexStatus().catch(() => null),
      workbuddyStatus().catch(() => null),
      hermesStatus().catch(() => null),
      mimoStatus().catch(() => null),
      zcodeStatus().catch(() => null),
      doubaoStatus().catch(() => null),
      antigravityStatus().catch(() => null),
      qoderStatus().catch(() => null),
      traeStatus().catch(() => null),
      cursorStatus().catch(() => null),
    ]).then(([st, cc, cx, wb, hm, mi, zc, db, ag, qd, tr, cu]) => {
      setStatus(st)
      setWatchers({ cc, cx, wb, hm, mi, zc, db, ag, qd, tr, cu })
    })
  }, [])

  const proxyUrl = status?.base_url || 'http://127.0.0.1:8765'

  async function copyText(key: string, text: string) {
    try {
      await navigator.clipboard.writeText(text)
      setCopiedKey(key)
      window.setTimeout(() => setCopiedKey((cur) => (cur === key ? null : cur)), 2000)
    } catch {
      // ignore clipboard fallback
    }
  }

  async function handleSend() {
    setSending(true)
    setMsg('')
    try {
      await addRecord({
        recorded_at: new Date().toISOString(),
        source: 'manual',
        provider_code: provider || null,
        model_name: model || null,
        session_id: session || null,
        prompt_tokens: prompt ? Number(prompt) : null,
        completion_tokens: completion ? Number(completion) : null,
        cost_usd: cost ? Number(cost) : null,
      })
      setMsg('已记入一条用量，前往「总览仪表盘」即可查看')
      setPrompt('')
      setCompletion('')
    } catch (e) {
      setMsg(`失败: ${String(e)}`)
    } finally {
      setSending(false)
    }
  }

  const autoIntegrations: IntegrationItem[] = [
    {
      id: 'dsh',
      name: 'DSH (DeepSeek Harness)',
      category: '零配置自动采集',
      ok: true,
      featured: true,
      summary: '每 3 秒增量读取本机 DSH 会话用量快照，自动记录模型、缓存与估算费用。',
      pathHint: '~/.dsh/storages/session_projcache',
    },
    {
      id: 'claude_code',
      name: 'Claude Code',
      category: 'CLI Agent',
      ok: !!watchers.cc?.started,
      featured: !!watchers.cc?.started,
      summary: '自动解析本地项目 JSONL 会话日志，精确统计输入、缓存命中与输出 Token。',
      pathHint: watchers.cc?.claude_home ? `${watchers.cc.claude_home}\\projects` : '~/.claude/projects',
    },
    {
      id: 'antigravity',
      name: 'Antigravity',
      category: 'AI IDE',
      ok: !!(watchers.ag?.started && !watchers.ag?.error),
      summary: watchers.ag?.started
        ? `已发现 ${watchers.ag.transcript_count} 个本地会话轨迹并持续同步。`
        : watchers.ag?.error || '未检测到本地 Antigravity 会话目录',
      pathHint: watchers.ag?.home ? `${watchers.ag.home}\\brain` : '~/.gemini/antigravity/brain',
    },
    {
      id: 'codex',
      name: 'Codex CLI',
      category: 'CLI Agent',
      ok: !!watchers.cx?.started,
      summary: '实时追踪本地 Codex rollout 会话日志，自动聚合每次请求与项目归属。',
      pathHint: watchers.cx?.codex_home ? `${watchers.cx.codex_home}\\sessions` : '~/.codex/sessions',
    },
    {
      id: 'cursor',
      name: 'Cursor / Trae / Qoder',
      category: 'AI IDE 集群',
      ok: !!(
        (watchers.cu?.started && !watchers.cu?.error) ||
        (watchers.tr?.started && !watchers.tr?.error) ||
        (watchers.qd?.started && !watchers.qd?.error)
      ),
      summary: [
        watchers.cu?.started ? 'Cursor 已就绪' : null,
        watchers.qd?.started ? 'Qoder 已就绪' : null,
        watchers.tr?.started ? 'Trae 已检测' : null,
      ]
        .filter(Boolean)
        .join(' · ') || '等待检测本地 AI IDE 状态库',
      pathHint: watchers.cu?.db_path || watchers.qd?.db_path || '自动探测本机 IDE 数据目录',
    },
    {
      id: 'doubao',
      name: '豆包桌面端 Agent',
      category: '桌面客户端',
      ok: !!(watchers.db?.started && !watchers.db?.error),
      summary:
        watchers.db?.started && watchers.db.mode === 'agent'
          ? `已自动发现 ${watchers.db.agent_sessions} 个编程模式会话（仅读 Agent 轨迹，不触碰加密聊天库）。`
          : '零配置检测豆包编程/Agent 模式轨迹；API 调用可使用下方豆包透明代理。',
      pathHint: watchers.db?.doubao_home || '%LOCALAPPDATA%\\Doubao\\...\\.doubao',
    },
    {
      id: 'mimo_zcode',
      name: 'MiMo Code & ZCode',
      category: 'CLI 工具',
      ok: !!(
        (watchers.mi?.started && !watchers.mi?.error) ||
        (watchers.zc?.started && !watchers.zc?.error)
      ),
      summary: `MiMo Code: ${watchers.mi?.started ? '监听中' : '未检测到'} · ZCode: ${watchers.zc?.started ? '监听中' : '未检测到'}`,
      pathHint: watchers.mi?.db_path || watchers.zc?.db_path || '~/.local/share/mimocode & ~/.zcode',
    },
    {
      id: 'hermes_wb',
      name: 'Hermes & WorkBuddy',
      category: 'Agent 生态',
      ok: !!(
        (watchers.hm?.started && !watchers.hm?.error) ||
        watchers.wb?.started
      ),
      summary: `Hermes: ${watchers.hm?.started && !watchers.hm?.error ? '监听中' : '未就绪（可在设置页指定目录）'} · WorkBuddy: ${watchers.wb?.started ? '监听中' : '未检测到'}`,
      pathHint: watchers.hm?.state_db || watchers.wb?.workbuddy_home || '~/.hermes/state.db',
    },
  ]

  const onlineCount = autoIntegrations.filter((i) => i.ok).length

  const doubaoCode = `from openai import OpenAI

client = OpenAI(
    api_key="你的火山方舟 ARK_API_KEY",  # 仅透传，不保存
    base_url="${proxyUrl}/doubao",       # ← 自动转发至火山方舟
)

resp = client.chat.completions.create(
    model="doubao-seed-1-6",             # 或你的 ep-xxxx 接入点
    messages=[{"role": "user", "content": "你好"}],
)
print(resp.choices[0].message.content)`

  const openaiCode = `from openai import OpenAI

client = OpenAI(
    api_key="sk-你的key",          # 保持不变，仅透传不落盘
    base_url="${proxyUrl}",   # ← 只改这一行即可自动统计
)

resp = client.chat.completions.create(
    model="deepseek-v4-flash",     # 你的模型名，保持不变
    messages=[{"role": "user", "content": "你好"}],
)
print(resp.choices[0].message.content)`

  return (
    <div className="page">
      <div className="page-header">
        <div className="workbench-title-group">
          <h2>集成中心</h2>
          <span className="muted" style={{ fontSize: 12.5 }}>
            零配置本地采集通道状态与透明代理接入指南
          </span>
        </div>
        <span className={`badge ${status?.started ? 'ok-badge' : ''}`}>
          {status?.started ? <CheckCircle2 size={13} /> : <CircleDashed size={13} />}
          {status?.started ? `本地网关在线 · ${onlineCount}/${autoIntegrations.length} 组通道活跃` : '本地代理未启动'}
        </span>
      </div>

      {/* ── 顶部本地透明代理网关横幅 ── */}
      <div className="gateway-hero">
        <div style={{ display: 'flex', alignItems: 'center', gap: 14, minWidth: 0 }}>
          <div className="hub-icon-box" style={{ width: 44, height: 44, borderRadius: 12 }}>
            <Radio size={20} />
          </div>
          <div>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
              <strong style={{ fontSize: 15 }}>本地透明代理网关（OpenAI 兼容）</strong>
              {status?.started && (
                <span className="badge ok-badge" style={{ padding: '1px 8px', fontSize: 11 }}>
                  <span className="live-dot" style={{ width: 6, height: 6 }} />
                  运行中
                </span>
              )}
            </div>
            <div className="muted" style={{ fontSize: 12.5, marginTop: 3 }}>
              将任意客户端的 <code>base_url</code> 指向本机地址即可自动转发并记录 Token；API Key 仅透传，绝不读取或保存。
            </div>
          </div>
        </div>

        <div className="copy-endpoint-bar" style={{ minWidth: 260 }}>
          <code>{proxyUrl}</code>
          <button
            className="btn small"
            onClick={() => copyText('gateway', proxyUrl)}
            style={{ padding: '3px 9px' }}
          >
            {copiedKey === 'gateway' ? <Check size={13} /> : <Copy size={13} />}
            {copiedKey === 'gateway' ? '已复制' : '复制'}
          </button>
        </div>
      </div>

      {/* ── 零配置自动检测通道卡片网格 ── */}
      <div className="panel-head" style={{ marginBottom: -4, marginTop: 4 }}>
        <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7, fontSize: 14.5 }}>
          <Sparkles size={15} style={{ color: 'var(--accent-fg)' }} />
          零配置自动采集通道
        </h3>
        <span className="muted" style={{ fontSize: 12 }}>
          后台静默增量扫描本地会话快照，重启不会重复计数
        </span>
      </div>

      <div className="bento-hub-grid">
        {autoIntegrations.map((item) => (
          <div key={item.id} className={`hub-card ${item.featured ? 'featured' : ''}`}>
            <div className="hub-card-head">
              <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                <div className="hub-icon-box">
                  {item.category.includes('IDE') ? (
                    <Code2 size={16} />
                  ) : item.category.includes('CLI') ? (
                    <Terminal size={16} />
                  ) : (
                    <Bot size={16} />
                  )}
                </div>
                <div>
                  <div style={{ fontWeight: 650, fontSize: 13.5 }}>{item.name}</div>
                  <div className="muted" style={{ fontSize: 11 }}>{item.category}</div>
                </div>
              </div>
              <span
                className={`badge ${item.ok ? 'ok-badge' : ''}`}
                style={{ fontSize: 11, padding: '2px 8px' }}
              >
                {item.ok ? <CheckCircle2 size={11} /> : <CircleDashed size={11} />}
                {item.ok ? '运行中' : '待检测'}
              </span>
            </div>

            <p className="muted" style={{ margin: 0, fontSize: 12.5, lineHeight: 1.55 }}>
              {item.summary}
            </p>

            <div
              className="mono muted"
              style={{
                fontSize: 11,
                padding: '5px 8px',
                borderRadius: 7,
                background: 'var(--bg-subtle)',
                overflow: 'hidden',
                textOverflow: 'ellipsis',
                whiteSpace: 'nowrap',
              }}
              title={item.pathHint}
            >
              {item.pathHint}
            </div>
          </div>
        ))}
      </div>

      {/* ── 透明代理接入卡片 ── */}
      <div className="panel-head" style={{ marginBottom: -4, marginTop: 4 }}>
        <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7, fontSize: 14.5 }}>
          <Globe size={15} style={{ color: 'var(--accent-fg)' }} />
          透明代理快捷接入
        </h3>
        <span className="muted" style={{ fontSize: 12 }}>
          适用于自写脚本、第三方客户端或需要独立归类的 API 调用
        </span>
      </div>

      <div className="panel-grid">
        <div className="hub-card">
          <div className="hub-card-head">
            <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
              <div className="hub-icon-box">
                <Cpu size={16} />
              </div>
              <div>
                <div style={{ fontWeight: 650, fontSize: 14 }}>豆包 / 火山方舟专用代理</div>
                <div className="muted" style={{ fontSize: 11.5 }}>
                  自动转发至火山方舟 Ark，归类至「豆包」来源
                </div>
              </div>
            </div>
            <span className="tag">独立路由</span>
          </div>

          <div className="copy-endpoint-bar">
            <code>{proxyUrl}/doubao</code>
            <button
              className="btn small"
              onClick={() => copyText('doubao-url', `${proxyUrl}/doubao`)}
            >
              {copiedKey === 'doubao-url' ? <Check size={13} /> : <Copy size={13} />}
              {copiedKey === 'doubao-url' ? '已复制' : '复制'}
            </button>
          </div>

          <div className="row" style={{ justifyContent: 'space-between' }}>
            <button
              className="btn small"
              onClick={() => setExpandedCode((v) => (v === 'doubao' ? null : 'doubao'))}
            >
              {expandedCode === 'doubao' ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
              {expandedCode === 'doubao' ? '收起 Python 示例' : '展开 Python 示例'}
            </button>
            <button className="btn small" onClick={() => copyText('doubao-code', doubaoCode)}>
              {copiedKey === 'doubao-code' ? <Check size={13} /> : <Copy size={13} />}
              {copiedKey === 'doubao-code' ? '代码已复制' : '复制代码'}
            </button>
          </div>

          {expandedCode === 'doubao' && <pre className="code-block">{doubaoCode}</pre>}
        </div>

        <div className="hub-card">
          <div className="hub-card-head">
            <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
              <div className="hub-icon-box">
                <Terminal size={16} />
              </div>
              <div>
                <div style={{ fontWeight: 650, fontSize: 14 }}>通用 OpenAI / DeepSeek 代理</div>
                <div className="muted" style={{ fontSize: 11.5 }}>
                  转发至「系统设置」中配置的默认上游地址
                </div>
              </div>
            </div>
            <span className="tag">默认上游</span>
          </div>

          <div className="copy-endpoint-bar">
            <code>{proxyUrl}</code>
            <button className="btn small" onClick={() => copyText('openai-url', proxyUrl)}>
              {copiedKey === 'openai-url' ? <Check size={13} /> : <Copy size={13} />}
              {copiedKey === 'openai-url' ? '已复制' : '复制'}
            </button>
          </div>

          <div className="row" style={{ justifyContent: 'space-between' }}>
            <button
              className="btn small"
              onClick={() => setExpandedCode((v) => (v === 'openai' ? null : 'openai'))}
            >
              {expandedCode === 'openai' ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
              {expandedCode === 'openai' ? '收起 Python 示例' : '展开 Python 示例'}
            </button>
            <button className="btn small" onClick={() => copyText('openai-code', openaiCode)}>
              {copiedKey === 'openai-code' ? <Check size={13} /> : <Copy size={13} />}
              {copiedKey === 'openai-code' ? '代码已复制' : '复制代码'}
            </button>
          </div>

          {expandedCode === 'openai' && <pre className="code-block">{openaiCode}</pre>}
        </div>
      </div>

      {/* ── 手动补录表单 ── */}
      <div className="panel">
        <div className="panel-head">
          <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
            <PlusCircle size={15} style={{ color: 'var(--accent-fg)' }} />
            手动补录一条用量（备用 / 验证）
          </h3>
        </div>
        <div className="form-grid">
          <div className="form-field">
            <label>模型名 *</label>
            <input
              placeholder="如 deepseek-v4-flash"
              value={model}
              onChange={(e) => setModel(e.target.value)}
            />
          </div>
          <div className="form-field">
            <label>厂商代码</label>
            <input
              placeholder="如 deepseek / kimi / glm"
              value={provider}
              onChange={(e) => setProvider(e.target.value)}
            />
          </div>
          <div className="form-field">
            <label>输入 Token</label>
            <input
              placeholder="Prompt tokens"
              type="number"
              value={prompt}
              onChange={(e) => setPrompt(e.target.value)}
            />
          </div>
          <div className="form-field">
            <label>输出 Token</label>
            <input
              placeholder="Completion tokens"
              type="number"
              value={completion}
              onChange={(e) => setCompletion(e.target.value)}
            />
          </div>
          <div className="form-field">
            <label>会话 ID（可选）</label>
            <input
              placeholder="session_id"
              value={session}
              onChange={(e) => setSession(e.target.value)}
            />
          </div>
          <div className="form-field">
            <label>费用 USD（留空按单价估）</label>
            <input
              placeholder="可选"
              type="number"
              step="0.0001"
              value={cost}
              onChange={(e) => setCost(e.target.value)}
            />
          </div>
        </div>
        <div className="row" style={{ marginTop: 12, justifyContent: 'space-between' }}>
          <span className="muted" style={{ fontSize: 12 }}>
            写入后将标记为「手动录入」来源并实时计入看板统计
          </span>
          <button className="btn primary" disabled={sending || !model.trim()} onClick={handleSend}>
            <PlusCircle size={14} />
            {sending ? '写入中…' : '记入一条'}
          </button>
        </div>
        {msg && (
          <div className={msg.startsWith('失败') ? 'error-box' : 'ok-box'} style={{ marginTop: 12 }}>
            {msg}
          </div>
        )}
      </div>
    </div>
  )
}
