import type { AuditReport } from '@/services/cmds'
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

export function googleRedirectDisplay(
  r: Pick<
    AuditReport,
    'google_ipv4_state' | 'google_domain_state' | 'google_reason'
  >,
) {
  const labels = {
    ok: '未触发',
    hkredirect: '触发大陆重定向',
    challenge: '需验证',
    unknown: '未知',
    error: '请求失败',
  }
  const domain = r.google_domain_state
  const tag =
    r.google_ipv4_state === 'hkredirect'
      ? domain === 'hkredirect'
        ? '定位 CN'
        : 'IPv4 定位 CN'
      : labels[r.google_ipv4_state]
  return {
    tag,
    tip: domain
      ? r.google_reason + '，域名路径' + labels[domain]
      : r.google_reason,
  }
}

export function geminiApiDisplay(
  r: Pick<
    AuditReport,
    | 'gemini_api_state'
    | 'gemini_api_domain_state'
    | 'gemini_region'
    | 'gemini_web_reason'
    | 'unreachable'
  >,
) {
  const labels = {
    ok: 'API 可用',
    region_denied: 'API 受限',
    invalid_key: 'Key 无效',
    rate_limited: 'API 限流',
    error: 'API 未确认',
  }
  const api = r.gemini_api_state
  const domain = r.gemini_api_domain_state
  let tip =
    api === 'ok'
      ? 'IPv4 countTokens 调用成功'
      : api === 'region_denied'
        ? 'IPv4 API 地区不支持'
        : api
          ? 'IPv4 ' + labels[api]
          : 'API 未实测'
  if (domain)
    tip += domain === 'ok' ? '，仅域名路径可用' : '，域名路径' + labels[domain]
  if (!r.unreachable && r.gemini_web_reason)
    tip +=
      ' · 域名网页' +
      (r.gemini_region ? ' (' + r.gemini_region + ')' : '') +
      '：' +
      r.gemini_web_reason
  return {
    tag: api ? labels[api] : 'API 未实测',
    tip: r.unreachable ? '外网不通，API 未实测' : tip,
  }
}
