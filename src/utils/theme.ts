import { useEffect, useState } from 'react'

export type ThemeMode = 'system' | 'light' | 'dark'
export type AccentTheme = 'indigo' | 'emerald' | 'violet'

const THEME_STORAGE_KEY = 'token-tracker-theme'
const ACCENT_STORAGE_KEY = 'token-tracker-accent'

export function getStoredTheme(): ThemeMode {
  if (typeof window === 'undefined') return 'system'
  const v = window.localStorage.getItem(THEME_STORAGE_KEY)
  if (v === 'light' || v === 'dark' || v === 'system') return v
  return 'system'
}

export function getStoredAccent(): AccentTheme {
  if (typeof window === 'undefined') return 'indigo'
  const v = window.localStorage.getItem(ACCENT_STORAGE_KEY)
  if (v === 'indigo' || v === 'emerald' || v === 'violet') return v
  return 'indigo'
}

export function resolveDark(mode: ThemeMode): boolean {
  if (mode === 'dark') return true
  if (mode === 'light') return false
  if (typeof window === 'undefined') return false
  return window.matchMedia?.('(prefers-color-scheme: dark)').matches ?? false
}

export function applyTheme(mode: ThemeMode): boolean {
  const dark = resolveDark(mode)
  if (typeof document !== 'undefined') {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light'
  }
  if (typeof window !== 'undefined') {
    window.localStorage.setItem(THEME_STORAGE_KEY, mode)
    window.dispatchEvent(new CustomEvent('app-theme-change', { detail: { mode, dark } }))
  }
  return dark
}

export function applyAccent(accent: AccentTheme): void {
  if (typeof document !== 'undefined') {
    document.documentElement.dataset.accent = accent
  }
  if (typeof window !== 'undefined') {
    window.localStorage.setItem(ACCENT_STORAGE_KEY, accent)
    window.dispatchEvent(new CustomEvent('app-accent-change', { detail: { accent } }))
  }
}

/** 响应式获取当前是否为暗色主题, 供 ECharts 等组件动态换色 */
export function useIsDark(): boolean {
  const [dark, setDark] = useState<boolean>(() => resolveDark(getStoredTheme()))

  useEffect(() => {
    const sync = () => setDark(resolveDark(getStoredTheme()))
    const mq = window.matchMedia?.('(prefers-color-scheme: dark)')
    mq?.addEventListener?.('change', sync)
    window.addEventListener('app-theme-change', sync)
    return () => {
      mq?.removeEventListener?.('change', sync)
      window.removeEventListener('app-theme-change', sync)
    }
  }, [])

  return dark
}

/** 响应式获取当前主色光晕方案 */
export function useAccent(): [AccentTheme, (a: AccentTheme) => void] {
  const [accent, setAccentState] = useState<AccentTheme>(() => getStoredAccent())

  useEffect(() => {
    applyAccent(getStoredAccent())
    const sync = () => setAccentState(getStoredAccent())
    window.addEventListener('app-accent-change', sync)
    return () => window.removeEventListener('app-accent-change', sync)
  }, [])

  const setAccent = (next: AccentTheme) => {
    setAccentState(next)
    applyAccent(next)
  }

  return [accent, setAccent]
}
