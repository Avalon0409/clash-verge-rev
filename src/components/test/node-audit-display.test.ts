import { expect, it } from 'vitest'

import {
  displayName,
  flag,
  geminiApiDisplay,
  googleRedirectDisplay,
} from './node-audit-display'

it('keeps text labels usable on Windows and macOS', () => {
  expect(flag('JP', 'windows')).toBe('')
  expect(flag('TW', 'macos')).toBe('')
  expect(displayName('🇯🇵 JP 01', 'windows')).toBe('JP 01')
  expect(displayName('🇹🇼 台湾', 'macos')).toBe('台湾')
  expect(displayName('🇹🇼', 'windows')).toBe('TW')
  expect(displayName('🇯🇵 JP', 'macos')).toBe('🇯🇵 JP')
})

it('shows the IPv4 and domain observations independently for GG Japan, HO Singapore and HB Hong Kong', () => {
  const google = {
    google_ipv4_state: 'hkredirect',
    google_reason: 'IPv4 触发大陆重定向',
  } as const
  const gemini = {
    gemini_api_state: 'region_denied',
    gemini_api_domain_state: 'ok',
    gemini_region: 'JP',
    gemini_web_reason: '网页端可用',
    unreachable: false,
  } as const
  expect(
    googleRedirectDisplay({ ...google, google_domain_state: 'ok' }),
  ).toEqual({ tag: 'IPv4 定位 CN', tip: 'IPv4 触发大陆重定向，域名路径未触发' })
  expect(geminiApiDisplay(gemini).tip).toContain(
    'IPv4 API 地区不支持，仅域名路径可用',
  )
  expect(
    googleRedirectDisplay({ ...google, google_domain_state: 'hkredirect' }).tag,
  ).toBe('定位 CN')
  expect(
    geminiApiDisplay({
      ...gemini,
      gemini_api_state: 'ok',
      gemini_api_domain_state: null,
      gemini_region: 'CN',
      gemini_web_reason: '地区不支持',
    }).tag,
  ).toBe('API 可用')
  expect(
    geminiApiDisplay({
      ...gemini,
      gemini_region: null,
      gemini_web_reason: '连接超时',
    }).tag,
  ).toBe('API 受限')
})
