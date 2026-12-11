import type { ChannelPreset } from './types'

export const CHANNEL_PRESETS: ChannelPreset[] = [
  {
    label: 'DeepSeek',
    name: 'DeepSeek 官方',
    slug: 'deepseek',
    protocol: 'openai',
    base_url: 'https://api.deepseek.com',
    provider_code: 'deepseek',
    default_models: ['deepseek-chat', 'deepseek-reasoner'],
  },
  {
    label: 'Anthropic',
    name: 'Anthropic 官方',
    slug: 'anthropic',
    protocol: 'anthropic',
    base_url: 'https://api.anthropic.com',
    provider_code: 'anthropic',
    default_models: ['claude-sonnet-4-5', 'claude-opus-4-1', 'claude-haiku-4-5'],
  },
  {
    label: 'OpenAI',
    name: 'OpenAI 官方',
    slug: 'openai',
    protocol: 'openai',
    base_url: 'https://api.openai.com',
    provider_code: 'openai',
    default_models: ['gpt-5', 'gpt-4.1', 'o4-mini'],
  },
  {
    label: 'Gemini',
    name: 'Google Gemini',
    slug: 'gemini',
    protocol: 'gemini',
    base_url: 'https://generativelanguage.googleapis.com',
    provider_code: 'google',
    default_models: ['gemini-2.5-pro', 'gemini-2.5-flash'],
  },
  {
    label: '豆包 · 火山方舟',
    name: '火山方舟 (豆包)',
    slug: 'doubao',
    protocol: 'openai',
    base_url: 'https://ark.cn-beijing.volces.com/api/v3',
    provider_code: 'doubao',
    default_models: ['doubao-seed-2-0-pro', 'doubao-seed-1-6'],
  },
  {
    label: '智谱 GLM',
    name: '智谱 BigModel',
    slug: 'zhipu',
    protocol: 'openai',
    base_url: 'https://open.bigmodel.cn/api/paas/v4',
    provider_code: 'zhipu',
    default_models: ['glm-4.5', 'glm-4.5-air'],
  },
  {
    label: 'Kimi',
    name: 'Moonshot Kimi',
    slug: 'kimi',
    protocol: 'openai',
    base_url: 'https://api.moonshot.cn/v1',
    provider_code: 'moonshot',
    default_models: ['kimi-k2-0905-preview', 'moonshot-v1-auto'],
  },
  {
    label: '小米 MiMo',
    name: 'Xiaomi MiMo',
    slug: 'mimo',
    protocol: 'openai',
    base_url: 'https://api.xiaomimimo.com/v1',
    provider_code: 'mimo',
    default_models: ['mimo-v2-flash'],
  },
  {
    label: 'OpenRouter',
    name: 'OpenRouter 官方聚合',
    slug: 'openrouter',
    protocol: 'openai',
    base_url: 'https://openrouter.ai/api/v1',
    provider_code: 'openrouter',
    default_models: ['anthropic/claude-sonnet-4', 'openai/gpt-5', 'deepseek/deepseek-chat-v3'],
  },
  {
    label: '阿里云百炼',
    name: '阿里云百炼 (Qwen)',
    slug: 'dashscope',
    protocol: 'openai',
    base_url: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
    provider_code: 'qwen',
    default_models: ['qwen3-coder-plus', 'qwen-plus', 'qwen-max'],
  },
  {
    label: '硅基流动',
    name: 'SiliconFlow 硅基流动',
    slug: 'siliconflow',
    protocol: 'openai',
    base_url: 'https://api.siliconflow.cn/v1',
    provider_code: 'siliconflow',
    default_models: ['deepseek-ai/DeepSeek-V3', 'deepseek-ai/DeepSeek-R1', 'Qwen/Qwen3-Coder-480B-A35B-Instruct'],
  },
  {
    label: '腾讯云混元',
    name: '腾讯云混元 API',
    slug: 'hunyuan',
    protocol: 'openai',
    base_url: 'https://api.hunyuan.cloud.tencent.com/v1',
    provider_code: 'tencent',
    default_models: ['hunyuan-turbos-latest', 'hunyuan-t1-latest'],
  },
  {
    label: 'Groq',
    name: 'Groq 官方高速推理',
    slug: 'groq',
    protocol: 'openai',
    base_url: 'https://api.groq.com/openai/v1',
    provider_code: 'groq',
    default_models: ['llama-3.3-70b-versatile', 'qwen/qwen3-32b'],
  },
  {
    label: 'Ollama 本地',
    name: 'Ollama 本地模型',
    slug: 'ollama',
    protocol: 'openai',
    base_url: 'http://127.0.0.1:11434/v1',
    provider_code: 'ollama',
    default_models: ['qwen3:14b', 'deepseek-r1:14b'],
  },
]

/** 逗号 / 换行分隔的模型名列表 → 去重后的数组 */
export function parseModelsInput(raw: string): string[] {
  const seen = new Set<string>()
  for (const part of raw.split(/[\n,，]+/)) {
    const s = part.trim()
    if (s) seen.add(s)
  }
  return Array.from(seen)
}

/** 名称自动生成 slug：中文等非 ASCII 字符会被过滤，剩不下时留空让用户填 */
export function suggestSlug(name: string): string {
  return name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 40)
}
