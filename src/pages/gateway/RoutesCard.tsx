import { useEffect, useState } from 'react'
import { ArrowRight, Plus, Route, Sparkles, Trash2, X } from 'lucide-react'

import {
  gatewayDeleteRoute,
  gatewayUpsertRoute,
  type ProxyRoute,
} from '../../api/client'
import { useGateway } from './GatewayContext'
import type { RouteDraft } from './types'

type MatchType = 'model_glob' | 'model_exact' | 'prefix'
type LbStrategy = 'failover' | 'weighted'

/** 路由规则：按模型名 / 路径前缀匹配，带模型重写、主备 Failover 与加权负载均衡 */
export default function RoutesCard() {
  const {
    routes,
    channels,
    channelNameById,
    loadAll,
    notify,
    routeDraft,
    setRouteDraft,
  } = useGateway()

  // 路由表单
  const [showRouteForm, setShowRouteForm] = useState(false)
  const [rtEditId, setRtEditId] = useState<number | null>(null)
  const [rtName, setRtName] = useState('')
  const [rtMatchType, setRtMatchType] = useState<MatchType>('model_glob')
  const [rtPattern, setRtPattern] = useState('claude-*')
  const [rtTargetId, setRtTargetId] = useState<number>(0)
  const [rtFallbacks, setRtFallbacks] = useState<number[]>([])
  const [rtRewriteModel, setRtRewriteModel] = useState('')
  const [rtPriority, setRtPriority] = useState('100')
  const [rtLbStrategy, setRtLbStrategy] = useState<LbStrategy>('failover')

  function openNewRoute() {
    setRtEditId(null)
    setRtName('')
    setRtMatchType('model_glob')
    setRtPattern('claude-*')
    setRtTargetId(channels[0]?.id ?? 0)
    setRtFallbacks([])
    setRtRewriteModel('')
    setRtPriority('100')
    setRtLbStrategy('failover')
    setShowRouteForm(true)
  }

  function openEditRoute(r: ProxyRoute) {
    setRtEditId(r.id)
    setRtName(r.name)
    setRtMatchType((r.match_type as MatchType) || 'model_glob')
    setRtPattern(r.match_pattern)
    setRtTargetId(r.target_channel_id)
    setRtFallbacks(r.fallback_channel_ids)
    setRtRewriteModel(r.rewrite_model ?? '')
    setRtPriority(String(r.priority))
    setRtLbStrategy(r.lb_strategy === 'weighted' ? 'weighted' : 'failover')
    setShowRouteForm(true)
  }

  function openDraft(draft: RouteDraft) {
    setRtEditId(null)
    setRtName(draft.name)
    setRtMatchType(draft.matchType)
    setRtPattern(draft.pattern)
    setRtTargetId(draft.targetId)
    setRtFallbacks([])
    setRtRewriteModel(draft.rewriteModel ?? '')
    setRtPriority(draft.priority ?? '100')
    setRtLbStrategy('failover')
    setShowRouteForm(true)
  }

  // 供应商页 Shift+点击模型名带过来的草稿：打开表单后立即清掉，避免下次进入重复弹出
  useEffect(() => {
    if (!routeDraft) return
    openDraft(routeDraft)
    setRouteDraft(null)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [routeDraft, setRouteDraft])

  function applyRouteTemplate(kind: 'claude_to_openai' | 'to_gemini' | 'catch_all') {
    if (kind === 'to_gemini') {
      const gemCh = channels.find((c) => c.enabled && c.protocol === 'gemini')
      if (!gemCh) {
        notify('err', '请先在「供应商」中添加并启用 Google Gemini 渠道')
        return
      }
      setRtEditId(null)
      setRtName(`通用 Agent → ${gemCh.name}`)
      setRtMatchType('model_glob')
      setRtPattern('gemini-*')
      setRtTargetId(gemCh.id)
      setRtFallbacks([])
      setRtRewriteModel(gemCh.models?.[0] || 'gemini-2.5-flash')
      setRtPriority('40')
      setRtLbStrategy('failover')
      setShowRouteForm(true)
      return
    }
    const firstOpenAi = channels.find((c) => c.enabled && c.protocol === 'openai') ?? channels[0]
    if (!firstOpenAi) {
      notify('err', '请先在「供应商」中添加至少一个渠道')
      return
    }
    setRtEditId(null)
    if (kind === 'claude_to_openai') {
      const defaultModel = firstOpenAi.models?.[0] || 'deepseek-chat'
      setRtName(`Claude Code → ${firstOpenAi.name}`)
      setRtMatchType('model_glob')
      setRtPattern('claude-*')
      setRtTargetId(firstOpenAi.id)
      setRtFallbacks([])
      setRtRewriteModel(defaultModel)
      setRtPriority('50')
      setRtLbStrategy('failover')
    } else {
      setRtName(`默认兜底 → ${firstOpenAi.name}`)
      setRtMatchType('model_glob')
      setRtPattern('*')
      setRtTargetId(firstOpenAi.id)
      setRtFallbacks([])
      setRtRewriteModel('')
      setRtPriority('999')
      setRtLbStrategy('failover')
    }
    setShowRouteForm(true)
  }

  async function handleSaveRoute() {
    if (!rtTargetId) {
      notify('err', '请先创建并选择一个目标上游渠道')
      return
    }
    try {
      await gatewayUpsertRoute({
        id: rtEditId,
        name: rtName,
        match_type: rtMatchType,
        match_pattern: rtPattern,
        target_channel_id: rtTargetId,
        fallback_channel_ids: rtFallbacks.filter((id) => id !== rtTargetId),
        rewrite_model: rtRewriteModel.trim() || null,
        priority: Number(rtPriority) || 100,
        enabled: true,
        lb_strategy: rtLbStrategy,
      })
      setShowRouteForm(false)
      await loadAll()
      notify('ok', rtEditId ? '路由规则已更新' : '路由规则已添加')
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handleDeleteRoute(id: number) {
    try {
      await gatewayDeleteRoute(id)
      await loadAll()
      notify('ok', '路由规则已删除')
    } catch (e) {
      notify('err', String(e))
    }
  }

  return (
    <div className="card">
      <div className="card-head">
        <div>
          <h3>路由规则、模型映射与主备 Failover</h3>
          <p className="muted" style={{ fontSize: 12 }}>
            按优先级顺序匹配；当客户端协议与目标渠道协议不同（OpenAI ↔ Anthropic）时自动触发无感双向转换
          </p>
        </div>
        <button className="btn-primary" onClick={openNewRoute}>
          <Plus size={14} />
          <span>新建路由</span>
        </button>
      </div>

      <div className="gw-preset-row">
        <span className="muted" style={{ fontSize: 12, display: 'inline-flex', alignItems: 'center', gap: 4 }}>
          <Sparkles size={12} /> 常用场景模板：
        </span>
        <button
          className="btn-chip"
          onClick={() => applyRouteTemplate('claude_to_openai')}
        >
          + Claude Code → OpenAI/国产渠道（自动跨协议）
        </button>
        <button
          className="btn-chip"
          onClick={() => applyRouteTemplate('to_gemini')}
        >
          + 通用 Agent → Gemini 渠道（OpenAI/Anthropic 自动转 Gemini）
        </button>
        <button
          className="btn-chip"
          onClick={() => applyRouteTemplate('catch_all')}
        >
          + 全模型默认兜底路由 (*)
        </button>
      </div>

      {showRouteForm && (
        <div className="gw-inline-panel">
          <div className="card-head" style={{ marginBottom: 12 }}>
            <h4>{rtEditId ? '编辑路由规则' : '新建路由规则'}</h4>
            <button className="btn-ghost" onClick={() => setShowRouteForm(false)}>
              <X size={14} />
            </button>
          </div>
          <div className="gw-form-grid">
            <label className="gw-field">
              <span>规则名称 *</span>
              <input
                placeholder="例如 Claude Code 转 DeepSeek"
                value={rtName}
                onChange={(e) => setRtName(e.target.value)}
              />
            </label>
            <label className="gw-field">
              <span>匹配方式</span>
              <select
                value={rtMatchType}
                onChange={(e) => setRtMatchType(e.target.value as MatchType)}
              >
                <option value="model_glob">模型通配符 (如 claude-* / deepseek-*)</option>
                <option value="model_exact">模型精确匹配</option>
                <option value="prefix">路径前缀匹配 (如 /fast)</option>
              </select>
            </label>
            <label className="gw-field">
              <span>匹配表达式 *</span>
              <input
                placeholder="claude-*"
                value={rtPattern}
                onChange={(e) => setRtPattern(e.target.value)}
              />
            </label>
            <label className="gw-field">
              <span>主目标渠道 *</span>
              <select
                value={rtTargetId}
                onChange={(e) => setRtTargetId(Number(e.target.value))}
              >
                <option value={0}>-- 请选择渠道 --</option>
                {channels.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name} ({c.protocol.toUpperCase()})
                  </option>
                ))}
              </select>
            </label>
            <label className="gw-field">
              <span>模型名重写（可选，留空原样透传）</span>
              <input
                placeholder="例如 deepseek-chat"
                value={rtRewriteModel}
                onChange={(e) => setRtRewriteModel(e.target.value)}
              />
            </label>
            <label className="gw-field">
              <span>优先级（越小越先匹配）</span>
              <input
                type="number"
                value={rtPriority}
                onChange={(e) => setRtPriority(e.target.value)}
              />
            </label>
            <label className="gw-field">
              <span>多渠道调度策略</span>
              <select
                value={rtLbStrategy}
                onChange={(e) => setRtLbStrategy(e.target.value as LbStrategy)}
              >
                <option value="failover">主备故障切换 (Failover)</option>
                <option value="weighted">按渠道权重加权负载均衡 (Weighted)</option>
              </select>
            </label>
          </div>

          {channels.length > 1 && (
            <div style={{ marginTop: 12 }}>
              <div className="muted" style={{ fontSize: 12, marginBottom: 6 }}>
                备用 Failover 渠道（主渠道遇到 429 / 5xx / 超时时按顺序自动切换）：
              </div>
              <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                {channels
                  .filter((c) => c.id !== rtTargetId)
                  .map((c) => {
                    const checked = rtFallbacks.includes(c.id)
                    return (
                      <label key={c.id} className="btn-chip" style={{ cursor: 'pointer' }}>
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={(e) => {
                            if (e.target.checked) {
                              setRtFallbacks([...rtFallbacks, c.id])
                            } else {
                              setRtFallbacks(rtFallbacks.filter((x) => x !== c.id))
                            }
                          }}
                        />
                        <span>{c.name}</span>
                      </label>
                    )
                  })}
              </div>
            </div>
          )}

          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 14 }}>
            <button className="btn-ghost" onClick={() => setShowRouteForm(false)}>
              取消
            </button>
            <button className="btn-primary" onClick={handleSaveRoute}>
              保存路由
            </button>
          </div>
        </div>
      )}

      {routes.length === 0 ? (
        <div className="gw-empty">
          <Route size={28} strokeWidth={1.5} />
          <p>尚未添加路由规则</p>
          <p className="muted" style={{ fontSize: 12 }}>
            例如：把 <code>claude-*</code> 路由到 DeepSeek 渠道并重写为 <code>deepseek-chat</code>，即可让 Claude Code 无缝跑在 DeepSeek 上
          </p>
        </div>
      ) : (
        <div className="gw-card-list">
          {routes.map((r) => {
            const target = channelNameById.get(r.target_channel_id)
            return (
              <div key={r.id} className="gw-item-card">
                <div className="gw-item-main">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                    <strong>{r.name}</strong>
                    <code className="gw-slug">
                      {r.match_type}: {r.match_pattern}
                    </code>
                    <ArrowRight size={13} className="muted" />
                    <span className="gw-key-badge hosted">
                      {target ? `${target.name} (${target.protocol.toUpperCase()})` : `#${r.target_channel_id}`}
                    </span>
                    {r.rewrite_model && (
                      <span className="gw-key-badge passthrough">
                        重写模型 → {r.rewrite_model}
                      </span>
                    )}
                    {r.lb_strategy === 'weighted' && (
                      <span className="gw-key-badge warn">加权负载均衡</span>
                    )}
                  </div>
                  {r.fallback_channel_ids.length > 0 && (
                    <div className="muted" style={{ fontSize: 12, marginTop: 4 }}>
                      Failover 备选：
                      {r.fallback_channel_ids
                        .map((id) => channelNameById.get(id)?.name ?? `#${id}`)
                        .join(' → ')}
                    </div>
                  )}
                </div>
                <div className="gw-item-actions">
                  <button className="btn-ghost" onClick={() => openEditRoute(r)}>
                    编辑
                  </button>
                  <button className="btn-ghost" onClick={() => handleDeleteRoute(r.id)}>
                    <Trash2 size={13} />
                  </button>
                </div>
              </div>
            )
          })}
        </div>
      )}
    </div>
  )
}
