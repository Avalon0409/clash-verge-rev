import { expect, it } from 'vitest'

import { displayName, flag } from './node-audit-display'

it('keeps text labels usable on Windows and macOS', () => {
  expect(flag('JP', 'windows')).toBe('')
  expect(flag('TW', 'macos')).toBe('')
  expect(displayName('🇯🇵 JP 01', 'windows')).toBe('JP 01')
  expect(displayName('🇹🇼 台湾', 'macos')).toBe('台湾')
  expect(displayName('🇹🇼', 'windows')).toBe('TW')
  expect(displayName('🇯🇵 JP', 'macos')).toBe('🇯🇵 JP')
})
