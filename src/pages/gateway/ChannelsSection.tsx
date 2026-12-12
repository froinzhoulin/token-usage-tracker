import { useState } from 'react'
import {
  AlertTriangle,
  Server,
  ShieldCheck,
  Trash2,
  Upload,
  Wallet,
  Wifi,
  X,
} from 'lucide-react'

import {
  gatewayCheckBalance,
  gatewayDeleteChannel,
  gatewayFetchChannelModels,
  gatewayPingChannel,
  gatewayUpsertChannel,
  type ChannelBalanceResult,
  type ChannelPingResult,
  type ProxyChannel,
} from '../../api/client'
import { useGateway } from './GatewayContext'
import { CHANNEL_PRESETS, parseModelsInput } from './presets'
import type { ChannelPreset } from './types'

function supportsOfficialBalance(ch: ProxyChannel): boolean {
  const low = `${ch.base_url} ${ch.provider_code ?? ''} ${ch.slug}`.toLowerCase()
  return (
    low.includes('deepseek') ||
    low.includes('openrouter') ||
    low.includes('siliconflow') ||
    low.includes('moonshot') ||
    low.includes('kimi')
  )
}

/** 供应商（上游渠道）：预设一键添加、测速、导入模型、查余额、启停与删除 */
export default function ChannelsSection() {
  const {
    channels,
    loadAll,
    notify,
    copyText,
    navigate,
    setRouteDraft,
  } = useGateway()

  // 渠道表单
  const [showChannelForm, setShowChannelForm] = useState(false)
  const [chEditId, setChEditId] = useState<number | null>(null)
  const [chName, setChName] = useState('')
  const [chSlug, setChSlug] = useState('')
  const [chProto, setChProto] = useState<'openai' | 'anthropic' | 'gemini'>('openai')
  const [chBaseUrl, setChBaseUrl] = useState('')
  const [chApiKey, setChApiKey] = useState('')
  const [chClearKey, setChClearKey] = useState(false)
  const [chProvider, setChProvider] = useState('')
  const [chPriority, setChPriority] = useState('100')
  const [chWeight, setChWeight] = useState('1')
  const [chTimeout, setChTimeout] = useState('120')
  const [chModelsText, setChModelsText] = useState('')

  const [pingMap, setPingMap] = useState<Record<number, ChannelPingResult | 'loading'>>({})
  const [balanceMap, setBalanceMap] = useState<Record<number, ChannelBalanceResult | 'loading'>>({})
  const [confirmDelCh, setConfirmDelCh] = useState<number | null>(null)

  // 模型导入弹窗
  const [importFor, setImportFor] = useState<ProxyChannel | null>(null)
  const [importModels, setImportModels] = useState<string[]>([])
  const [importPicked, setImportPicked] = useState<Set<string>>(new Set())
  const [importLoading, setImportLoading] = useState(false)
  const [importError, setImportError] = useState<string | null>(null)

  function openNewChannel(preset?: ChannelPreset) {
    setChEditId(null)
    setChName(preset?.name ?? '')
    setChSlug(preset?.slug ?? '')
    setChProto(preset?.protocol ?? 'openai')
    setChBaseUrl(preset?.base_url ?? '')
    setChApiKey('')
    setChClearKey(false)
    setChProvider(preset?.provider_code ?? '')
    setChPriority('100')
    setChWeight('1')
    setChTimeout('120')
    setChModelsText(preset?.default_models?.join(', ') ?? '')
    setShowChannelForm(true)
  }

  function openEditChannel(ch: ProxyChannel) {
    setChEditId(ch.id)
    setChName(ch.name)
    setChSlug(ch.slug)
    setChProto((ch.protocol as 'openai' | 'anthropic' | 'gemini') || 'openai')
    setChBaseUrl(ch.base_url)
    setChApiKey('')
    setChClearKey(false)
    setChProvider(ch.provider_code ?? '')
    setChPriority(String(ch.priority))
    setChWeight(String(ch.weight ?? 1))
    setChTimeout(String(ch.timeout_secs))
    setChModelsText((ch.models ?? []).join(', '))
    setShowChannelForm(true)
  }

  async function handleSaveChannel() {
    try {
      const apiKeyPayload =
        chEditId !== null
          ? chClearKey
            ? ''
            : chApiKey.trim()
              ? chApiKey.trim()
              : null
          : chApiKey.trim() || null
      const parsedModels = parseModelsInput(chModelsText)
      await gatewayUpsertChannel({
        id: chEditId,
        name: chName,
        slug: chSlug,
        protocol: chProto,
        base_url: chBaseUrl,
        api_key: apiKeyPayload,
        provider_code: chProvider || null,
        priority: Number(chPriority) || 100,
        weight: Math.max(1, Number(chWeight) || 1),
        timeout_secs: Number(chTimeout) || 120,
        enabled: true,
        models: parsedModels,
      })
      setShowChannelForm(false)
      await loadAll()
      notify('ok', chEditId ? '渠道已更新' : '上游渠道已添加')
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handlePingChannel(id: number) {
    setPingMap((m) => ({ ...m, [id]: 'loading' }))
    try {
      const res = await gatewayPingChannel(id)
      setPingMap((m) => ({ ...m, [id]: res }))
      if (res.ok && res.models && res.models.length > 0) {
        await loadAll()
      }
    } catch (e) {
      setPingMap((m) => ({
        ...m,
        [id]: { ok: false, status_code: null, latency_ms: 0, message: String(e), models: [] },
      }))
    }
  }

  async function handleCheckBalance(id: number) {
    setBalanceMap((m) => ({ ...m, [id]: 'loading' }))
    try {
      const res = await gatewayCheckBalance(id)
      setBalanceMap((m) => ({ ...m, [id]: res }))
    } catch (e) {
      setBalanceMap((m) => ({
        ...m,
        [id]: {
          ok: false,
          supported: true,
          balance_text: null,
          currency: null,
          message: String(e),
        },
      }))
    }
  }

  /** Shift+点击模型名：带着草稿跳到「路由与路由组」页并打开新建表单 */
  function quickCreateRouteFromModel(ch: ProxyChannel, modelId: string) {
    setRouteDraft({
      name: `${ch.name} · ${modelId}`,
      matchType: 'model_exact',
      pattern: modelId,
      targetId: ch.id,
    })
    navigate('routing')
  }

  async function openImportModels(ch: ProxyChannel) {
    setImportFor(ch)
    setImportLoading(true)
    setImportError(null)
    setImportModels([])
    setImportPicked(new Set(ch.models ?? []))
    try {
      const res = await gatewayFetchChannelModels(ch.id)
      if (!res.ok || res.models.length === 0) {
        setImportError(res.models.length === 0 ? `上游没有返回模型列表：${res.message}` : res.message)
      } else {
        setImportModels(res.models)
        // 默认勾选上游有、库里没有的
        const have = new Set(ch.models ?? [])
        setImportPicked(new Set(res.models.filter((m) => !have.has(m))))
      }
    } catch (e) {
      setImportError(String(e))
    } finally {
      setImportLoading(false)
    }
  }

  async function handleImportModels() {
    if (!importFor) return
    const ch = importFor
    // 与现有模型合并去重，不覆盖（保留用户手工加的）
    const merged = Array.from(new Set([...(ch.models ?? []), ...Array.from(importPicked)]))
    try {
      // 必须带全字段：后端对缺省 weight 是 unwrap_or(1)、extra_headers_json 直接写 NULL
      await gatewayUpsertChannel({
        id: ch.id,
        name: ch.name,
        slug: ch.slug,
        protocol: ch.protocol,
        base_url: ch.base_url,
        api_key: null,
        provider_code: ch.provider_code,
        priority: ch.priority,
        weight: ch.weight,
        timeout_secs: ch.timeout_secs,
        extra_headers_json: ch.extra_headers_json,
        enabled: ch.enabled,
        models: merged,
      })
      setImportFor(null)
      await loadAll()
      notify('ok', `已导入 ${merged.length - (ch.models?.length ?? 0)} 个模型到「${ch.name}」`)
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handleToggleChannel(ch: ProxyChannel) {
    try {
      // 必须带上 weight 与 extra_headers_json：后端对缺省值是
      // `weight.unwrap_or(1)` / 直接写 NULL，只改 enabled 会把权重重置为 1、
      // 把自定义请求头清空。
      await gatewayUpsertChannel({
        id: ch.id,
        name: ch.name,
        slug: ch.slug,
        protocol: ch.protocol,
        base_url: ch.base_url,
        api_key: null,
        provider_code: ch.provider_code,
        priority: ch.priority,
        weight: ch.weight,
        timeout_secs: ch.timeout_secs,
        extra_headers_json: ch.extra_headers_json,
        models: ch.models,
        enabled: !ch.enabled,
      })
      await loadAll()
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handleDeleteChannel(id: number) {
    try {
      await gatewayDeleteChannel(id)
      setConfirmDelCh(null)
      await loadAll()
      notify('ok', '渠道已删除')
    } catch (e) {
      notify('err', String(e))
    }
  }

  return (
    <div className="gw-stack">
      <div className="card">
        <div className="card-head">
          <div>
            <h3>供应商</h3>
            <p className="muted" style={{ fontSize: 12 }}>
              支持加密托管 API Key（AES-256-GCM 本地加密），也可留空 Key 作为纯透明透传渠道
            </p>
          </div>
          <button className="btn-primary" onClick={() => openNewChannel()}>
            <span>新建供应商</span>
          </button>
        </div>

        <div className="gw-preset-row">
          <span className="muted" style={{ fontSize: 12 }}>一键套用预设：</span>
          {CHANNEL_PRESETS.map((p) => (
            <button
              key={p.slug}
              className="btn-chip"
              onClick={() => openNewChannel(p)}
            >
              + {p.label}
            </button>
          ))}
        </div>

        {showChannelForm && (
          <div className="gw-inline-panel">
            <div className="card-head" style={{ marginBottom: 12 }}>
              <h4>{chEditId ? '编辑供应商' : '添加供应商'}</h4>
              <button className="btn-ghost" onClick={() => setShowChannelForm(false)}>
                <X size={14} />
              </button>
            </div>
            <div className="gw-form-grid">
              <label className="gw-field">
                <span>供应商名称 *</span>
                <input
                  placeholder="例如 DeepSeek 官方"
                  value={chName}
                  onChange={(e) => setChName(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>路径前缀 Slug *（用于 /p/&lt;slug&gt;）</span>
                <input
                  placeholder="例如 deepseek"
                  value={chSlug}
                  onChange={(e) => setChSlug(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>上游协议</span>
                <select
                  value={chProto}
                  onChange={(e) =>
                    setChProto(e.target.value as 'openai' | 'anthropic' | 'gemini')
                  }
                >
                  <option value="openai">OpenAI 兼容 (/v1/chat/completions)</option>
                  <option value="anthropic">Anthropic 原生 (/v1/messages)</option>
                  <option value="gemini">Google Gemini (/v1beta/models)</option>
                </select>
              </label>
              <label className="gw-field">
                <span>Base URL *</span>
                <input
                  placeholder="https://api.deepseek.com"
                  value={chBaseUrl}
                  onChange={(e) => setChBaseUrl(e.target.value)}
                />
              </label>
              <label className="gw-field" style={{ gridColumn: '1 / -1' }}>
                <span>
                  上游 API Key 池（可选；留空 = 透传客户端 Key；支持<strong>每行一把 Key</strong> 自动轮询 &amp; 429 自动换 Key）
                </span>
                <textarea
                  rows={2}
                  placeholder={
                    chEditId
                      ? '留空保持原 Key 不变；输入一把或多把 Key（每行一把）将覆盖原密钥池'
                      : 'sk-key1\nsk-key2（可填多行，遇 429 自动轮换下一把 Key）'
                  }
                  value={chApiKey}
                  onChange={(e) => {
                    setChApiKey(e.target.value)
                    if (e.target.value) setChClearKey(false)
                  }}
                  style={{ fontFamily: 'var(--font-mono)', fontSize: 12 }}
                />
              </label>
              <label className="gw-field">
                <span>归因厂商代码（可选）</span>
                <input
                  placeholder="deepseek / anthropic / openai / doubao"
                  value={chProvider}
                  onChange={(e) => setChProvider(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>优先级（越小越优先）</span>
                <input
                  type="number"
                  value={chPriority}
                  onChange={(e) => setChPriority(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>负载权重（加权分流用，默认 1）</span>
                <input
                  type="number"
                  min={1}
                  max={100}
                  value={chWeight}
                  onChange={(e) => setChWeight(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>超时时间（秒）</span>
                <input
                  type="number"
                  min={5}
                  max={600}
                  value={chTimeout}
                  onChange={(e) => setChTimeout(e.target.value)}
                />
              </label>
              <label className="gw-field" style={{ gridColumn: '1 / -1' }}>
                <span>
                  对外暴露的模型列表（可选，逗号分隔；点击「测速」时也会自动从上游 /models 拉取更新）
                </span>
                <input
                  placeholder="例如 deepseek-chat, deepseek-reasoner"
                  value={chModelsText}
                  onChange={(e) => setChModelsText(e.target.value)}
                />
              </label>
            </div>
            {chEditId && (
              <label style={{ display: 'inline-flex', alignItems: 'center', gap: 6, marginTop: 10, fontSize: 12 }}>
                <input
                  type="checkbox"
                  checked={chClearKey}
                  onChange={(e) => setChClearKey(e.target.checked)}
                />
                <span>清空已托管的上游 API Key（改回透传客户端自带 Key）</span>
              </label>
            )}
            <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 14 }}>
              <button className="btn-ghost" onClick={() => setShowChannelForm(false)}>
                取消
              </button>
              <button className="btn-primary" onClick={handleSaveChannel}>
                保存渠道
              </button>
            </div>
          </div>
        )}

        {channels.length === 0 ? (
          <div className="gw-empty">
            <Server size={28} strokeWidth={1.5} />
            <p>暂未配置自定义上游渠道（当前自动回退至设置页的全局默认上游）</p>
            <p className="muted" style={{ fontSize: 12 }}>
              点击上方预设即可 1 秒添加 DeepSeek / Anthropic / OpenAI / Gemini / 豆包等渠道
            </p>
          </div>
        ) : (
          <div className="gw-card-list">
            {channels.map((ch) => {
              const ping = pingMap[ch.id]
              const bal = balanceMap[ch.id]
              const canBalance = ch.has_api_key && supportsOfficialBalance(ch)
              return (
                <div key={ch.id} className={`gw-item-card ${!ch.enabled ? 'is-disabled' : ''}`}>
                  <div className="gw-item-main">
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                      <strong>{ch.name}</strong>
                      <span className={`gw-proto-badge proto-${ch.protocol}`}>
                        {ch.protocol.toUpperCase()}
                      </span>
                      <code className="gw-slug">/p/{ch.slug}</code>
                      {ch.has_api_key ? (
                        <span className="gw-key-badge hosted">
                          <ShieldCheck size={12} /> 加密托管 {ch.key_hint}
                        </span>
                      ) : (
                        <span className="gw-key-badge passthrough">透传模式</span>
                      )}
                    </div>
                    <div className="muted mono" style={{ fontSize: 12, marginTop: 4 }}>
                      {ch.base_url} · 超时 {ch.timeout_secs}s · 优先级 {ch.priority} · 权重 {ch.weight ?? 1}
                    </div>
                    {ping && ping !== 'loading' && (
                      <div
                        style={{
                          fontSize: 12,
                          marginTop: 6,
                          color: ping.ok ? 'var(--ok, #10b981)' : 'var(--danger, #ef4444)',
                        }}
                      >
                        {ping.ok ? '● 连通正常' : '● 连通异常'} ({ping.latency_ms} ms) — {ping.message}
                      </div>
                    )}
                    {bal && bal !== 'loading' && (
                      <div
                        style={{
                          fontSize: 12,
                          marginTop: 4,
                          color: bal.ok ? 'var(--accent-fg, #6366f1)' : 'var(--danger, #ef4444)',
                        }}
                      >
                        {bal.ok ? `💰 ${bal.message}` : `⚠ ${bal.message}`}
                      </div>
                    )}
                    {ch.models && ch.models.length > 0 && (
                      <div
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          gap: 6,
                          flexWrap: 'wrap',
                          marginTop: 8,
                        }}
                      >
                        <span className="muted" style={{ fontSize: 11 }}>
                          模型 ({ch.models.length})：
                        </span>
                        {ch.models.slice(0, 8).map((m) => (
                          <button
                            key={m}
                            className="btn-chip"
                            style={{ fontSize: 11, padding: '2px 7px' }}
                            title="点击复制模型名；Shift+点击快速为其新建路由"
                            onClick={(e) => {
                              if (e.shiftKey) {
                                quickCreateRouteFromModel(ch, m)
                              } else {
                                copyText(`m-${ch.id}-${m}`, m)
                                notify('ok', `已复制模型名: ${m}（Shift+点击可快速建路由）`)
                              }
                            }}
                          >
                            <span className="mono">{m}</span>
                          </button>
                        ))}
                        {ch.models.length > 8 && (
                          <span className="muted" style={{ fontSize: 11 }}>
                            +{ch.models.length - 8} 个已聚合至 /v1/models
                          </span>
                        )}
                      </div>
                    )}
                  </div>

                  <div className="gw-item-actions">
                    <button
                      className="btn-ghost"
                      disabled={ping === 'loading'}
                      onClick={() => handlePingChannel(ch.id)}
                      title="测试上游连通性并自动拉取 /models 列表"
                    >
                      <Wifi size={13} />
                      <span>{ping === 'loading' ? '检测中...' : '测速'}</span>
                    </button>
                    <button
                      className="btn-ghost"
                      onClick={() => openImportModels(ch)}
                      title="从上游拉取模型列表，勾选要导入的（不会覆盖已有模型）"
                    >
                      <Upload size={13} />
                      <span>导入模型</span>
                    </button>
                    {canBalance && (
                      <button
                        className="btn-ghost"
                        disabled={bal === 'loading'}
                        onClick={() => handleCheckBalance(ch.id)}
                        title="查询该上游官方账户剩余余额"
                      >
                        <Wallet size={13} />
                        <span>{bal === 'loading' ? '查询中...' : '查余额'}</span>
                      </button>
                    )}
                    <button className="btn-ghost" onClick={() => handleToggleChannel(ch)}>
                      {ch.enabled ? '禁用' : '启用'}
                    </button>
                    <button className="btn-ghost" onClick={() => openEditChannel(ch)}>
                      编辑
                    </button>
                    {confirmDelCh === ch.id ? (
                      <button
                        className="btn-danger"
                        onClick={() => handleDeleteChannel(ch.id)}
                      >
                        确认删除
                      </button>
                    ) : (
                      <button
                        className="btn-ghost"
                        onClick={() => setConfirmDelCh(ch.id)}
                        title="删除渠道"
                      >
                        <Trash2 size={13} />
                      </button>
                    )}
                  </div>
                </div>
              )
            })}
          </div>
        )}
      </div>

      {/* 模型导入弹窗 */}
      {importFor && (
        <div
          className="drawer-mask"
          style={{ alignItems: 'center', justifyContent: 'center' }}
          onClick={() => setImportFor(null)}
        >
          <div
            className="card"
            style={{ width: 520, maxWidth: '92vw', maxHeight: '80vh', overflow: 'auto' }}
            onClick={(e) => e.stopPropagation()}
          >
            <div className="card-head">
              <div>
                <h4>导入模型 · {importFor.name}</h4>
                <p className="muted" style={{ fontSize: 12 }}>
                  从上游拉取模型列表，勾选后并入该供应商已有的模型（不覆盖）。
                </p>
              </div>
              <button className="btn-ghost" onClick={() => setImportFor(null)}>
                <X size={14} />
              </button>
            </div>

            {importLoading && (
              <div className="muted" style={{ fontSize: 13, padding: '8px 0' }}>
                正在向上游拉取模型列表...
              </div>
            )}
            {importError && (
              <div className="gw-alert-banner" style={{ marginTop: 8 }}>
                <AlertTriangle size={15} />
                <span>{importError}</span>
              </div>
            )}
            {!importLoading && importModels.length > 0 && (
              <>
                <div style={{ display: 'flex', gap: 8, margin: '10px 0 6px' }}>
                  <button
                    className="btn-ghost"
                    onClick={() => setImportPicked(new Set(importModels))}
                  >
                    全选
                  </button>
                  <button className="btn-ghost" onClick={() => setImportPicked(new Set())}>
                    清空
                  </button>
                  <span className="muted" style={{ fontSize: 12, alignSelf: 'center' }}>
                    已选 {importPicked.size} / {importModels.length}
                  </span>
                </div>
                <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                  {importModels.map((m) => (
                    <label
                      key={m}
                      style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 13 }}
                    >
                      <input
                        type="checkbox"
                        checked={importPicked.has(m)}
                        onChange={(e) =>
                          setImportPicked((prev) => {
                            const next = new Set(prev)
                            if (e.target.checked) next.add(m)
                            else next.delete(m)
                            return next
                          })
                        }
                      />
                      <span className="mono">{m}</span>
                      {(importFor.models ?? []).includes(m) && (
                        <span className="muted" style={{ fontSize: 11 }}>
                          已有
                        </span>
                      )}
                    </label>
                  ))}
                </div>
              </>
            )}

            <div style={{ display: 'flex', gap: 8, marginTop: 14 }}>
              <button
                className="btn-primary"
                onClick={handleImportModels}
                disabled={importLoading || importPicked.size === 0}
              >
                导入所选（{importPicked.size}）
              </button>
              <button className="btn-ghost" onClick={() => setImportFor(null)}>
                取消
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
