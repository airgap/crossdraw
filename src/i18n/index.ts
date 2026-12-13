import { create } from 'zustand'
import en from './en.json'
import es from './es.json'

const catalogs = { en, es } satisfies Record<string, typeof en>
type Locale = keyof typeof catalogs
const storageKey = 'crossdraw:language'
const initial = typeof localStorage === 'undefined' ? null : localStorage.getItem(storageKey)

export const useLanguage = create<{ locale: Locale }>(() => ({ locale: initial === 'es' ? 'es' : 'en' }))

export function setLanguage(locale: Locale) {
  localStorage.setItem(storageKey, locale)
  useLanguage.setState({ locale })
}

export function useMessages() {
  return useLanguage((s) => catalogs[s.locale])
}
