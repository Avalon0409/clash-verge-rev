import getSystem from '@/utils/get-system'

export function flag(code?: string | null, system = getSystem()) {
  const upper = code?.toUpperCase()
  if (
    !upper ||
    !/^[A-Z]{2}$/.test(upper) ||
    system === 'windows' ||
    (system === 'macos' && upper === 'TW')
  )
    return ''
  return String.fromCodePoint(
    ...Array.from(upper, (c) => c.charCodeAt(0) + 0x1f1e6 - 65),
  )
}

export function displayName(name: string, system = getSystem()) {
  if (system !== 'windows' && system !== 'macos') return name
  const removed: string[] = []
  const text = name.replace(/\p{Regional_Indicator}{2}/gu, (pair) => {
    if (system === 'macos' && pair !== '🇹🇼') return pair
    removed.push(
      Array.from(pair, (c) =>
        String.fromCharCode(c.codePointAt(0)! - 0x1f1e6 + 65),
      ).join(''),
    )
    return ''
  })
  return removed.length ? text.trim() || removed.join(' ') : name
}
