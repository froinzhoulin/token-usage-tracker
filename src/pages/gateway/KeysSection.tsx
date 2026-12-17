import { useState } from 'react'
import { Check, Copy, KeyRound, Pencil, Trash2, X } from 'lucide-react'

import {
  gatewayCreateVirtualKey,
  gatewayDeleteVirtualKey,
  gatewayUpdateVirtualKey,
  type ProxyVirtualKey,
} from '../../api/client'
import { useGateway } from './GatewayContext'
import { parseModelsInput } from './presets'

/** 虚拟 Key：签发、归因、限流与预算策略 */
export default function KeysSection() {
  const {
    vkeys,
    channels,
    channelNameById,
    loadAll,
    notify,
    copiedKey,
    copyText,
    newlyCreatedKey,
    setNewlyCreatedKey,
  } = useGateway()

  // 虚拟 Key 表单
  const [showKeyForm, setShowKeyForm] = useState(false)
  const [vkEditId, setVkEditId] = useState<number | null>(null)
  const [vkName, setVkName] = useState('')
  const [vkSource, setVkSource] = useState('proxy')
  const [vkProject, setVkProject] = useState('')
  const [vkRpm, setVkRpm] = useState('')
  const [vkDaily, setVkDaily] = useState('')
  const [vkMonthly, setVkMonthly] = useState('')
  const [vkAction, setVkAction] = useState<'warn' | 'block'>('warn')
  const [vkAllowedModels, setVkAllowedModels] = useState('')
  const [vkAllowedChannels, setVkAllowedChannels] = useState<number[]>([])

  function resetKeyForm() {
    setVkName('')
    setVkProject('')
    setVkRpm('')
    setVkDaily('')
    setVkMonthly('')
    setVkAllowedModels('')
    setVkAllowedChannels([])
  }

  function openNewVKey() {
    setVkEditId(null)
    setVkSource('proxy')
    setVkAction('warn')
    resetKeyForm()
    setShowKeyForm(true)
  }

  function openEditVKey(vk: ProxyVirtualKey) {
    setVkEditId(vk.id)
    setVkName(vk.name)
    setVkSource(vk.source_tag || 'proxy')
    setVkProject(vk.project ?? '')
    setVkRpm(vk.rpm_limit != null ? String(vk.rpm_limit) : '')
    setVkDaily(vk.daily_budget_usd != null ? String(vk.daily_budget_usd) : '')
    setVkMonthly(vk.monthly_budget_usd != null ? String(vk.monthly_budget_usd) : '')
    setVkAction((vk.budget_action === 'block' ? 'block' : 'warn') as 'warn' | 'block')
    setVkAllowedModels((vk.allowed_models ?? []).join(', '))
    setVkAllowedChannels(vk.allowed_channel_ids ?? [])
    setShowKeyForm(true)
  }

  async function handleSaveVKey() {
    try {
      const allowedList = parseModelsInput(vkAllowedModels)
      if (vkEditId !== null) {
        const existing = vkeys.find((v) => v.id === vkEditId)
        await gatewayUpdateVirtualKey({
          id: vkEditId,
          name: vkName,
          source_tag: vkSource || 'proxy',
          project: vkProject.trim() || null,
          enabled: existing ? existing.enabled : true,
          rpm_limit: vkRpm ? Number(vkRpm) : null,
          daily_budget_usd: vkDaily ? Number(vkDaily) : null,
          monthly_budget_usd: vkMonthly ? Number(vkMonthly) : null,
          budget_action: vkAction,
          allowed_models: allowedList,
          allowed_channel_ids: vkAllowedChannels,
        })
        setShowKeyForm(false)
        setVkEditId(null)
        await loadAll()
        notify('ok', '虚拟 Key 策略已更新')
      } else {
        const created = await gatewayCreateVirtualKey({
          name: vkName,
          source_tag: vkSource || 'proxy',
          project: vkProject.trim() || null,
          enabled: true,
          rpm_limit: vkRpm ? Number(vkRpm) : null,
          daily_budget_usd: vkDaily ? Number(vkDaily) : null,
          monthly_budget_usd: vkMonthly ? Number(vkMonthly) : null,
          budget_action: vkAction,
          allowed_models: allowedList,
          allowed_channel_ids: vkAllowedChannels,
        })
        setNewlyCreatedKey(created)
        setShowKeyForm(false)
        resetKeyForm()
        await loadAll()
        notify('ok', '虚拟 Key 已签发，请立即复制保存')
      }
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handleToggleVKey(vk: ProxyVirtualKey) {
    try {
      await gatewayUpdateVirtualKey({
        id: vk.id,
        name: vk.name,
        source_tag: vk.source_tag,
        project: vk.project,
        enabled: !vk.enabled,
        rpm_limit: vk.rpm_limit,
        daily_budget_usd: vk.daily_budget_usd,
        monthly_budget_usd: vk.monthly_budget_usd,
        budget_action: vk.budget_action,
      })
      await loadAll()
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handleDeleteVKey(id: number) {
    try {
      await gatewayDeleteVirtualKey(id)
      await loadAll()
      notify('ok', '虚拟 Key 已吊销')
    } catch (e) {
      notify('err', String(e))
    }
  }

  return (
    <div className="gw-stack">
      {newlyCreatedKey && (
        <div className="card gw-secret-reveal">
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
            <strong style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
              <KeyRound size={15} /> 新签发的虚拟 Key（明文仅展示这一次，请立即复制）
            </strong>
            <button className="btn-ghost" onClick={() => setNewlyCreatedKey(null)}>
              <X size={14} />
            </button>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginTop: 8 }}>
            <code className="gw-code" style={{ flex: 1, margin: 0 }}>
              {newlyCreatedKey.plain_key}
            </code>
            <button
              className="btn-primary"
              onClick={() => copyText('new-vk', newlyCreatedKey.plain_key)}
            >
              {copiedKey === 'new-vk' ? <Check size={14} /> : <Copy size={14} />}
              <span>复制 Key</span>
            </button>
          </div>
        </div>
      )}

      <div className="card">
        <div className="card-head">
          <div>
            <h3>本地虚拟 Key（客户端归因 & 独立限流/预算）</h3>
            <p className="muted" style={{ fontSize: 12 }}>
              为不同工具或项目签发独立 <code>sk-tut-...</code> 令牌，自动归因项目并控制 RPM 与日/月预算
            </p>
          </div>
          <button className="btn-primary" onClick={openNewVKey}>
            <span>签发虚拟 Key</span>
          </button>
        </div>

        {showKeyForm && (
          <div className="gw-inline-panel">
            <div className="card-head" style={{ marginBottom: 12 }}>
              <h4>{vkEditId ? '编辑虚拟 Key 策略' : '签发新的本地虚拟 Key'}</h4>
              <button
                className="btn-ghost"
                onClick={() => {
                  setShowKeyForm(false)
                  setVkEditId(null)
                }}
              >
                <X size={14} />
              </button>
            </div>
            <div className="gw-form-grid">
              <label className="gw-field">
                <span>名称 *</span>
                <input
                  placeholder="例如 Claude Code 日常 / 自动化脚本"
                  value={vkName}
                  onChange={(e) => setVkName(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>归因来源标签</span>
                <input
                  placeholder="proxy / claude_code / cursor"
                  value={vkSource}
                  onChange={(e) => setVkSource(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>归因项目名（可选）</span>
                <input
                  placeholder="例如 my-saas-backend"
                  value={vkProject}
                  onChange={(e) => setVkProject(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>RPM 限流（留空不限）</span>
                <input
                  type="number"
                  placeholder="60"
                  value={vkRpm}
                  onChange={(e) => setVkRpm(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>日预算上限 USD（留空不限）</span>
                <input
                  type="number"
                  step="0.1"
                  placeholder="5.0"
                  value={vkDaily}
                  onChange={(e) => setVkDaily(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>月预算上限 USD（留空不限）</span>
                <input
                  type="number"
                  step="1"
                  placeholder="50.0"
                  value={vkMonthly}
                  onChange={(e) => setVkMonthly(e.target.value)}
                />
              </label>
              <label className="gw-field">
                <span>超预算动作</span>
                <select
                  value={vkAction}
                  onChange={(e) => setVkAction(e.target.value as 'warn' | 'block')}
                >
                  <option value="warn">仅告警放行 (warn)</option>
                  <option value="block">触发熔断拦截返回 429 (block)</option>
                </select>
              </label>
              <label className="gw-field" style={{ gridColumn: '1 / -1' }}>
                <span>
                  允许的模型白名单（可选，逗号分隔，支持 * 通配符，如 deepseek-*, qwen-*；留空 = 不限制）
                </span>
                <input
                  placeholder="留空不限；例如 deepseek-chat, deepseek-reasoner, qwen-*"
                  value={vkAllowedModels}
                  onChange={(e) => setVkAllowedModels(e.target.value)}
                />
                <small className="muted">使用路由改写或路由组时，白名单需包含客户端模型名和允许调用的上游模型名。</small>
              </label>
            </div>
            {channels.length > 0 && (
              <div style={{ marginTop: 12 }}>
                <div className="muted" style={{ fontSize: 12, marginBottom: 6 }}>
                  允许访问的渠道白名单（不勾选 = 允许全部渠道）：
                </div>
                <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                  {channels.map((c) => {
                    const checked = vkAllowedChannels.includes(c.id)
                    return (
                      <label key={c.id} className="btn-chip" style={{ cursor: 'pointer' }}>
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={(e) => {
                            if (e.target.checked) {
                              setVkAllowedChannels([...vkAllowedChannels, c.id])
                            } else {
                              setVkAllowedChannels(vkAllowedChannels.filter((x) => x !== c.id))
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
              <button
                className="btn-ghost"
                onClick={() => {
                  setShowKeyForm(false)
                  setVkEditId(null)
                }}
              >
                取消
              </button>
              <button className="btn-primary" onClick={handleSaveVKey}>
                {vkEditId ? '保存修改' : '立即签发'}
              </button>
            </div>
          </div>
        )}

        {vkeys.length === 0 ? (
          <div className="gw-empty">
            <KeyRound size={28} strokeWidth={1.5} />
            <p>暂未签发本地虚拟 Key</p>
            <p className="muted" style={{ fontSize: 12 }}>
              本机回环模式下可直接使用透明透传；若需多项目归因、预算熔断或局域网共享，建议签发虚拟 Key
            </p>
          </div>
        ) : (
          <div className="gw-card-list">
            {vkeys.map((vk) => (
              <div key={vk.id} className={`gw-item-card ${!vk.enabled ? 'is-disabled' : ''}`}>
                <div className="gw-item-main">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                    <strong>{vk.name}</strong>
                    <code className="gw-slug">{vk.key_prefix}</code>
                    <span className="gw-key-badge passthrough">来源: {vk.source_tag}</span>
                    {vk.project && (
                      <span className="gw-key-badge hosted">项目: {vk.project}</span>
                    )}
                    {vk.allowed_models && vk.allowed_models.length > 0 && (
                      <span className="gw-key-badge warn">
                        模型白名单: {vk.allowed_models.join(', ')}
                      </span>
                    )}
                    {vk.allowed_channel_ids && vk.allowed_channel_ids.length > 0 && (
                      <span className="gw-key-badge warn">
                        限渠道:{' '}
                        {vk.allowed_channel_ids
                          .map((id) => channelNameById.get(id)?.name ?? `#${id}`)
                          .join(', ')}
                      </span>
                    )}
                  </div>
                  <div className="muted" style={{ fontSize: 12, marginTop: 4 }}>
                    RPM: {vk.rpm_limit ?? '不限'} · 日预算:{' '}
                    {vk.daily_budget_usd != null ? `$${vk.daily_budget_usd}` : '不限'} · 月预算:{' '}
                    {vk.monthly_budget_usd != null ? `$${vk.monthly_budget_usd}` : '不限'} · 策略:{' '}
                    {vk.budget_action === 'block' ? '超限熔断' : '仅告警'}
                    {vk.last_used_at ? ` · 最近使用 ${vk.last_used_at}` : ''}
                  </div>
                </div>
                <div className="gw-item-actions">
                  <button className="btn-ghost" onClick={() => openEditVKey(vk)} title="编辑限流与预算策略">
                    <Pencil size={13} />
                    <span>编辑</span>
                  </button>
                  <button className="btn-ghost" onClick={() => handleToggleVKey(vk)}>
                    {vk.enabled ? '禁用' : '启用'}
                  </button>
                  <button className="btn-ghost" onClick={() => handleDeleteVKey(vk.id)}>
                    <Trash2 size={13} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  )
}
