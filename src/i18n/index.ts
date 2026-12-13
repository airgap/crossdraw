import { create } from 'zustand'
import en from './en.json'
import es from './es.json'
import spanishLabels from './labels.es.json'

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

// Registry labels double as English source strings. Document and workspace names stay verbatim.
const labels = {
  en: (label: string) => label,
  es: (label: string) =>
    Object.hasOwn(spanishLabels, label) ? spanishLabels[label as keyof typeof spanishLabels] : label,
}

export function useLabel() {
  return useLanguage((state) => labels[state.locale])
}

export function translateLabel(label: string) {
  return labels[useLanguage.getState().locale](label)
}

// Resolve once so placeholders and replacement tokens in a user-supplied name stay literal.
export function formatLabel(template: string, values: Record<string, string | number>): string {
  return template.replace(/\{(\w+)\}/g, (_, key: string) => {
    if (!Object.hasOwn(values, key)) throw new Error('Missing translation value for ' + key)
    return String(values[key])
  })
}
