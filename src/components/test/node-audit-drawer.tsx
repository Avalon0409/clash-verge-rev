import {
  CloseRounded,
  RefreshRounded,
  SwapHorizRounded,
} from '@mui/icons-material'
import {
  Box,
  Button,
  CircularProgress,
  Drawer,
  IconButton,
  Stack,
  Tooltip,
  Typography,
  useTheme,
} from '@mui/material'
import { useTranslation } from 'react-i18next'

import { auditScore, type AuditReport } from '@/services/cmds'

import { flag } from './node-audit-display'

const stripRegionCode = (region?: string | null) => {
  if (!region) return ''
  const ascii = region
    .replace(/[^\x20-\x7E]/g, '')
    .trim()
    .toUpperCase()
  return /^[A-Z]{2}$/.test(ascii) && ascii !== 'EU' ? ascii : ''
}

const rawRegionLabel = (region?: string | null) =>
  region ? region.replace(/[^\x20-\x7E]/g, '').trim() : ''

const aiBlockedRegions = new Set([
  'CN',
  'HK',
  'MO',
  'RU',
  'BY',
  'KP',
  'IR',
  'SY',
])

const describeAiService = (
  serviceName: string,
  ok: boolean | null | undefined,
  country: string | null,
  status: number | null,
) => {
  if (ok === true) {
    return {
      state: 'ok' as const,
      tag: country
        ? [flag(country), country].filter(Boolean).join(' ')
        : '可用',
      tip: `${serviceName} 可用${country ? ` · 出口 ${country}` : ''}${status ? ` · HTTP ${status}` : ''}`,
    }
  }
  if (ok === false) {
    const deniedByRegion =
      status === 403 || (country ? aiBlockedRegions.has(country) : false)
    if (deniedByRegion) {
      return {
        state: 'bad' as const,
        tag: country ? `受限 ${country}` : '地区受限',
        tip: `${serviceName} 地区不支持${country ? ` (${country})` : ''}${status ? ` · HTTP ${status}` : ''}`,
      }
    }
    if (status == null && !country) {
      return {
        state: 'bad' as const,
        tag: '连接失败',
        tip: `${serviceName} 请求超时或节点无法连通`,
      }
    }
    return {
      state: 'bad' as const,
      tag: status ? `异常 ${status}` : '不可用',
      tip: `${serviceName} 检测异常${country ? ` · 出口 ${country}` : ''}${status ? ` · HTTP ${status}` : ''}`,
    }
  }
  return {
    state: 'unknown' as const,
    tag: '—',
    tip: `${serviceName} 未返回检测状态`,
  }
}

export default function NodeAuditDrawer({
  name,
  profile,
  report: r,
  busy,
  retest,
  close,
  switching,
  switchDisabled,
  select,
}: {
  name: string
  profile: string
  report?: AuditReport
  busy: boolean
  retest: () => void
  close: () => void
  switching: boolean
  switchDisabled: boolean
  select: () => void
}) {
  const { t } = useTranslation()
  const theme = useTheme()
  const isDark = theme.palette.mode === 'dark'

  const drawerBg = isDark ? '#1c1e26' : '#ffffff'
  const tileBg = isDark ? 'rgba(255, 255, 255, 0.045)' : '#f6f7f9'
  const hairline = isDark
    ? 'rgba(255, 255, 255, 0.07)'
    : 'rgba(15, 23, 42, 0.07)'

  const green = isDark ? '#34d399' : '#15803d'
  const greenBg = isDark ? 'rgba(52, 211, 153, 0.13)' : '#ecfdf5'
  const amber = isDark ? '#fbbf24' : '#b45309'
  const amberBg = isDark ? 'rgba(251, 191, 36, 0.13)' : '#fffbeb'
  const red = isDark ? '#f87171' : '#dc2626'
  const redBg = isDark ? 'rgba(248, 113, 113, 0.13)' : '#fef2f2'
  const muted = theme.palette.text.secondary

  const scoreTone = !r
    ? muted
    : r.unreachable || r.score_min < 55
      ? red
      : r.score_min >= 75
        ? green
        : amber

  const countries = r?.entry_countries ?? []
  const isEntryCn = countries.length === 1 && countries[0] === 'CN'
  const entryShort = countries.length
    ? countries.length > 1
      ? countries.join('/')
      : `${flag(countries[0])} ${isEntryCn ? '国内中转 CN' : `海外 ${countries[0]}`}`
    : '未知'

  const dimLabels: Record<string, string> = {
    base: '基础连通与延迟',
    attributes: 'IP 纯净度',
    ai: 'AI 生态',
    link: '链路 / 媒体',
  }

  const routeCards = r
    ? [
        { label: '常规', code: r.ordinary, sub: r.ordinary_ip ?? '' },
        { label: 'CF', code: r.cf, sub: r.colo || '' },
        { label: 'GPT', code: r.gpt, sub: r.gpt_ip || '' },
        { label: 'Claude', code: r.claude, sub: r.claude_ip || '' },
        {
          label: 'Netflix',
          code: r.netflix.licensed.region ?? r.netflix.original.region,
          sub: r.netflix.licensed.catalog_page
            ? '全解'
            : r.netflix.original.catalog_page
              ? '自制'
              : '',
        },
      ]
    : []

  const baseCountry = r?.ordinary ?? r?.cf ?? r?.country

  const ipAttr = r
    ? r.ip_class === 'proxy' || r.proxy
      ? { label: '代理标记', color: red }
      : r.ip_class === 'hosting' || r.hosting
        ? { label: '机房 IDC', color: amber }
        : r.ip_class === 'isp' || r.hosting === false
          ? { label: '家宽 / ISP', color: green }
          : { label: '未知', color: muted }
    : null

  const geminiRegion =
    r?.gemini_region || stripRegionCode(r?.media[1]?.region) || ''
  const geminiWebOnlyCn = Boolean(
    r &&
      r.gemini_ok === false &&
      r.restricted &&
      r.gemini_api_state !== 'region_denied' &&
      r.media[1]?.status === 'Yes',
  )
  const geminiShortFail =
    r?.gemini_api_state === 'region_denied'
      ? 'API 受限'
      : geminiWebOnlyCn
        ? geminiRegion
          ? `仅网页 ${geminiRegion}`
          : '仅网页'
        : r?.gemini_reason?.includes('地区不支持')
          ? geminiRegion
            ? `受限 ${geminiRegion}`
            : '地区不支持'
          : r?.gemini_reason?.includes('超时')
            ? '超时'
            : r?.gemini_reason?.includes('验证')
              ? '需验证'
              : r?.gemini_reason || '不可用'

  const services: {
    name: string
    state: 'ok' | 'bad' | 'warn' | 'unknown'
    tag: string
    tip: string
  }[] = r
    ? [
        {
          name: 'Gemini',
          state:
            r.gemini_ok === true
              ? 'ok'
              : geminiWebOnlyCn
                ? 'warn'
                : r.gemini_ok === false
                  ? 'bad'
                  : 'unknown',
          tag:
            r.gemini_ok === true
              ? geminiRegion
                ? `${flag(geminiRegion)} ${geminiRegion}`
                : '可用'
              : geminiShortFail,
          tip:
            r.gemini_reason || (r.gemini_ok ? '网页端 Gemini 可用' : '不可用'),
        },
        {
          name: 'ChatGPT',
          ...describeAiService('ChatGPT', r.gpt_ok, r.gpt, r.gpt_status),
        },
        {
          name: 'Claude',
          ...describeAiService(
            'Claude',
            r.claude_ok,
            r.claude,
            r.claude_status,
          ),
        },
        {
          name: 'Google',
          state: r.restricted
            ? 'bad'
            : r.challenge
              ? 'warn'
              : r.google_status && r.google_status < 400
                ? 'ok'
                : 'unknown',
          tag: r.restricted
            ? '定位 CN'
            : r.challenge
              ? '需验证'
              : r.google_country
                ? [flag(r.google_country), r.google_country]
                    .filter(Boolean)
                    .join(' ')
                : r.google_status && r.google_status < 400
                  ? '正常'
                  : '—',
          tip: r.restricted
            ? 'Google Play 地区定位异常（CN）'
            : `Google Play · ${
                r.challenge
                  ? '触发人机验证'
                  : r.google_country
                    ? `认定地区 ${r.google_country}`
                    : r.google_status && r.google_status < 400
                      ? '正常'
                      : '未返回状态'
              }`,
        },
        {
          name: 'YouTube',
          state:
            r.media[0]?.status === 'Yes'
              ? 'ok'
              : r.media[0]?.status === 'No' ||
                  r.media[0]?.status?.startsWith('Failed')
                ? 'bad'
                : 'unknown',
          tag:
            r.media[0]?.status === 'No'
              ? '地区受限'
              : r.media[0]?.status?.startsWith('Failed')
                ? '连接失败'
                : (() => {
                    const code = stripRegionCode(r.media[0]?.region)
                    return code
                      ? [flag(code), code].filter(Boolean).join(' ')
                      : r.media[0]?.status === 'Yes'
                        ? '可用'
                        : '—'
                  })(),
          tip:
            r.media[0]?.status === 'No'
              ? 'YouTube Premium 提示当前地区不支持（疑似 IP 定位异常）'
              : r.media[0]?.status?.startsWith('Failed')
                ? 'YouTube 请求超时或连接失败'
                : `YouTube 认定地区：${stripRegionCode(r.media[0]?.region) || '—'}`,
        },
        {
          name: 'Netflix',
          state: r.netflix.licensed.catalog_page
            ? 'ok'
            : r.netflix.original.catalog_page
              ? 'warn'
              : r.netflix.licensed.http_status
                ? 'bad'
                : 'unknown',
          tag: r.netflix.licensed.catalog_page
            ? r.netflix.licensed.region
              ? `${flag(r.netflix.licensed.region)} ${r.netflix.licensed.region}`
              : '全解锁'
            : r.netflix.original.catalog_page
              ? '仅自制'
              : r.netflix.licensed.http_status
                ? '不可用'
                : '—',
          tip: `Netflix 非自制片 ${r.netflix.licensed.catalog_page ? '可见' : '不可见'} · 自制片 ${r.netflix.original.catalog_page ? '可见' : '不可见'}`,
        },
        {
          name: 'Disney+',
          state:
            r.media[2]?.status === 'Yes'
              ? 'ok'
              : r.media[2]?.status === 'No' ||
                  r.media[2]?.status?.startsWith('No ') ||
                  r.media[2]?.status?.startsWith('Failed')
                ? 'bad'
                : 'unknown',
          tag:
            r.media[2]?.status === 'No (IP Banned By Disney+)'
              ? 'IP 被拒'
              : r.media[2]?.status === 'No' ||
                  r.media[2]?.status?.startsWith('No ')
                ? '地区受限'
                : r.media[2]?.status?.startsWith('Failed')
                  ? '连接失败'
                  : (() => {
                      const code = stripRegionCode(r.media[2]?.region)
                      return code
                        ? [flag(code), code].filter(Boolean).join(' ')
                        : r.media[2]?.status === 'Yes'
                          ? '可用'
                          : '—'
                    })(),
          tip:
            r.media[2]?.status === 'No (IP Banned By Disney+)'
              ? 'Disney+ 封禁了该出口 IP'
              : r.media[2]?.status === 'No' ||
                  r.media[2]?.status?.startsWith('No ')
                ? 'Disney+ 当前地区不可用'
                : r.media[2]?.status?.startsWith('Failed')
                  ? 'Disney+ 请求超时或连接失败'
                  : `Disney+ 可用${stripRegionCode(r.media[2]?.region) ? ` · ${stripRegionCode(r.media[2]?.region)}` : ''}`,
        },
        {
          name: 'TikTok',
          state:
            r.media[3]?.status === 'Yes'
              ? 'ok'
              : r.media[3]?.status === 'No' ||
                  r.media[3]?.status?.startsWith('Failed')
                ? 'bad'
                : 'unknown',
          tag:
            r.media[3]?.status === 'No'
              ? '地区受限'
              : r.media[3]?.status?.startsWith('Failed')
                ? '连接失败'
                : (() => {
                    const code = stripRegionCode(r.media[3]?.region)
                    return code
                      ? [flag(code), code].filter(Boolean).join(' ')
                      : r.media[3]?.status === 'Yes'
                        ? '可用'
                        : '—'
                  })(),
          tip:
            r.media[3]?.status === 'No'
              ? 'TikTok 当前地区不可用'
              : r.media[3]?.status?.startsWith('Failed')
                ? 'TikTok 请求超时或连接失败'
                : (() => {
                    const code = stripRegionCode(r.media[3]?.region)
                    const raw = rawRegionLabel(r.media[3]?.region)
                    return code
                      ? `TikTok 可用 · 地区 ${code}`
                      : raw
                        ? `TikTok 可用（分区：${raw}）`
                        : 'TikTok 可用'
                  })(),
        },
        {
          name: 'GitHub',
          state:
            r.github && r.github < 400 ? 'ok' : r.github ? 'bad' : 'unknown',
          tag: r.github && r.github < 400 ? '可用' : r.github ? '不可达' : '—',
          tip: `GitHub 连通性${r.github ? ` · HTTP ${r.github}` : ''}`,
        },
      ]
    : []

  return (
    <Drawer
      anchor="right"
      open
      onClose={close}
      slotProps={{
        paper: {
          role: 'dialog',
          'aria-labelledby': 'audit-title',
          sx: {
            width: 'min(500px, 100vw)',
            display: 'flex',
            flexDirection: 'column',
            backgroundColor: drawerBg,
            backgroundImage: 'none',
            boxShadow: isDark
              ? '-8px 0 32px rgba(0, 0, 0, 0.45)'
              : '-8px 0 32px rgba(15, 23, 42, 0.08)',
          },
        },
      }}
    >
      {/* Header */}
      <Box
        sx={{
          px: 2.75,
          py: 2,
          borderBottom: `1px solid ${hairline}`,
          display: 'flex',
          alignItems: 'flex-start',
          justifyContent: 'space-between',
          gap: 1.5,
        }}
      >
        <Box sx={{ minWidth: 0, flex: 1 }}>
          <Tooltip title={name} arrow>
            <Typography
              variant="h6"
              id="audit-title"
              sx={{
                fontWeight: 700,
                fontSize: '1.02rem',
                lineHeight: 1.35,
                overflow: 'hidden',
                textOverflow: 'ellipsis',
                whiteSpace: 'nowrap',
              }}
            >
              {name}
            </Typography>
          </Tooltip>
          <Stack
            direction="row"
            spacing={1}
            sx={{ mt: 0.6, alignItems: 'center', flexWrap: 'wrap' }}
          >
            <Typography
              variant="caption"
              sx={{ color: 'text.secondary', fontSize: '0.76rem' }}
            >
              {profile}
            </Typography>
            {r?.ms != null && (
              <Typography
                variant="caption"
                sx={{
                  fontWeight: 600,
                  fontSize: '0.76rem',
                  fontVariantNumeric: 'tabular-nums',
                  color: r.ms < 180 ? green : r.ms < 350 ? amber : red,
                }}
              >
                · {r.ms} ms
              </Typography>
            )}
            {r?.unreachable && (
              <Box
                component="span"
                sx={{
                  px: 0.85,
                  py: 0.15,
                  borderRadius: 1,
                  fontSize: '0.7rem',
                  fontWeight: 600,
                  color: red,
                  backgroundColor: redBg,
                }}
              >
                外网不通
              </Box>
            )}
          </Stack>
        </Box>
        <IconButton
          size="small"
          onClick={close}
          aria-label={t('tests.audit.close')}
          sx={{ color: 'text.secondary', mt: -0.25 }}
        >
          <CloseRounded fontSize="small" />
        </IconButton>
      </Box>

      {/* Body */}
      <Box
        sx={{
          flex: 1,
          overflowY: 'auto',
          overflowX: 'hidden',
          px: 2.75,
          py: 2.25,
        }}
      >
        {r ? (
          <Stack spacing={2.5}>
            {/* Score Ruler */}
            <Box
              sx={{
                p: 2.25,
                borderRadius: 2.5,
                backgroundColor: tileBg,
              }}
            >
              <Stack
                direction="row"
                sx={{
                  alignItems: 'baseline',
                  justifyContent: 'space-between',
                  mb: 1.5,
                }}
              >
                <Stack
                  direction="row"
                  spacing={0.75}
                  sx={{ alignItems: 'baseline' }}
                >
                  <Typography
                    sx={{
                      fontSize: '2.4rem',
                      fontWeight: 800,
                      lineHeight: 1,
                      letterSpacing: '-0.03em',
                      color: scoreTone,
                      fontVariantNumeric: 'tabular-nums',
                    }}
                  >
                    {auditScore(r)}
                  </Typography>
                  <Typography
                    variant="body2"
                    sx={{
                      color: 'text.secondary',
                      fontWeight: 500,
                      fontVariantNumeric: 'tabular-nums',
                    }}
                  >
                    / 100
                  </Typography>
                </Stack>
                <Box
                  sx={{
                    px: 1.1,
                    py: 0.3,
                    borderRadius: 1.25,
                    fontSize: '0.74rem',
                    fontWeight: 600,
                    color: scoreTone,
                    backgroundColor:
                      r.unreachable || r.score_min < 55
                        ? redBg
                        : r.score_min >= 75
                          ? greenBg
                          : amberBg,
                  }}
                >
                  {r.unreachable || r.score_min === 0
                    ? '外网不通'
                    : r.score_min >= 80
                      ? '优秀'
                      : r.score_min >= 70
                        ? '良好'
                        : r.score_min >= 55
                          ? '一般'
                          : '较差'}
                </Box>
              </Stack>

              {/* Smooth Trust Gradient Bar */}
              <Box sx={{ position: 'relative', pt: 0.75, pb: 0.5 }}>
                <Box
                  sx={{
                    height: 7,
                    borderRadius: 99,
                    background:
                      'linear-gradient(90deg, #ef4444 0%, #f59e0b 45%, #84cc16 75%, #10b981 100%)',
                    opacity: r.unreachable ? 0.25 : 0.92,
                  }}
                />
                <Box
                  sx={{
                    position: 'absolute',
                    top: 2.5,
                    left: `calc(${Math.min(100, Math.max(0, r.score_min))}% - 7px)`,
                    width: 14,
                    height: 14,
                    borderRadius: '50%',
                    backgroundColor: drawerBg,
                    border: `3px solid ${scoreTone}`,
                    boxShadow: '0 1px 4px rgba(0,0,0,0.25)',
                  }}
                />
                <Stack
                  direction="row"
                  sx={{
                    justifyContent: 'space-between',
                    mt: 0.75,
                    color: 'text.secondary',
                    fontSize: '0.68rem',
                    fontVariantNumeric: 'tabular-nums',
                  }}
                >
                  <span>0</span>
                  <span>25</span>
                  <span>50</span>
                  <span>75</span>
                  <span>100</span>
                </Stack>
              </Box>

              {/* 4 Dimension Bars */}
              <Box
                sx={{
                  display: 'grid',
                  gridTemplateColumns: 'repeat(2, minmax(0, 1fr))',
                  gap: 1.5,
                  mt: 2,
                }}
              >
                {r.scores.map((s) => {
                  const pct = s.possible ? (s.earned / s.possible) * 100 : 0
                  const col = pct >= 80 ? green : pct >= 50 ? amber : red
                  return (
                    <Tooltip
                      key={s.key}
                      title={s.evidence || dimLabels[s.key]}
                      arrow
                      placement="top"
                    >
                      <Box>
                        <Stack
                          direction="row"
                          sx={{
                            justifyContent: 'space-between',
                            alignItems: 'center',
                            mb: 0.5,
                          }}
                        >
                          <Typography
                            variant="caption"
                            sx={{
                              fontWeight: 500,
                              color: 'text.secondary',
                              fontSize: '0.73rem',
                            }}
                          >
                            {dimLabels[s.key] ?? s.key}
                          </Typography>
                          <Typography
                            variant="caption"
                            sx={{
                              fontWeight: 700,
                              color: col,
                              fontVariantNumeric: 'tabular-nums',
                              fontSize: '0.74rem',
                            }}
                          >
                            {s.earned}/{s.possible}
                          </Typography>
                        </Stack>
                        <Box
                          sx={{
                            height: 4,
                            borderRadius: 99,
                            backgroundColor: isDark
                              ? 'rgba(255,255,255,0.08)'
                              : 'rgba(15,23,42,0.08)',
                            overflow: 'hidden',
                          }}
                        >
                          <Box
                            sx={{
                              width: `${pct}%`,
                              height: '100%',
                              borderRadius: 99,
                              backgroundColor: col,
                            }}
                          />
                        </Box>
                      </Box>
                    </Tooltip>
                  )
                })}
              </Box>
            </Box>

            {/* 4 Identity Tiles (borderless soft surfaces) */}
            <Box
              sx={{
                display: 'grid',
                gridTemplateColumns: 'repeat(2, minmax(0, 1fr))',
                gap: 1.1,
              }}
            >
              <Tooltip
                title={
                  [r.country, r.city, r.ip, r.asn, r.isp]
                    .filter(Boolean)
                    .join(' · ') || '—'
                }
                arrow
              >
                <Box
                  sx={{
                    p: 1.5,
                    borderRadius: 2,
                    backgroundColor: tileBg,
                    minWidth: 0,
                    overflow: 'hidden',
                  }}
                >
                  <Typography
                    variant="caption"
                    sx={{ color: 'text.secondary', fontSize: '0.7rem' }}
                  >
                    落地出口
                  </Typography>
                  <Typography
                    variant="body2"
                    sx={{
                      fontWeight: 700,
                      fontSize: '0.9rem',
                      mt: 0.25,
                      overflow: 'hidden',
                      textOverflow: 'ellipsis',
                      whiteSpace: 'nowrap',
                    }}
                  >
                    {r.country ? `${flag(r.country)} ${r.country}` : '—'}
                    {r.city ? (
                      <Box
                        component="span"
                        sx={{
                          ml: 0.6,
                          fontSize: '0.74rem',
                          fontWeight: 400,
                          color: 'text.secondary',
                        }}
                      >
                        {r.city}
                      </Box>
                    ) : null}
                  </Typography>
                  <Typography
                    variant="caption"
                    sx={{
                      display: 'block',
                      mt: 0.25,
                      color: 'text.secondary',
                      fontFamily:
                        'ui-monospace, SFMono-Regular, Menlo, monospace',
                      fontSize: '0.7rem',
                      overflow: 'hidden',
                      textOverflow: 'ellipsis',
                      whiteSpace: 'nowrap',
                    }}
                  >
                    {r.ip ?? '—'}
                  </Typography>
                </Box>
              </Tooltip>

              {ipAttr && (
                <Tooltip
                  title={[r.asn, r.isp].filter(Boolean).join(' · ') || '—'}
                  arrow
                >
                  <Box
                    sx={{
                      p: 1.5,
                      borderRadius: 2,
                      backgroundColor: tileBg,
                      minWidth: 0,
                      overflow: 'hidden',
                    }}
                  >
                    <Typography
                      variant="caption"
                      sx={{ color: 'text.secondary', fontSize: '0.7rem' }}
                    >
                      IP 属性
                    </Typography>
                    <Typography
                      variant="body2"
                      sx={{
                        fontWeight: 700,
                        fontSize: '0.9rem',
                        mt: 0.25,
                        color: ipAttr.color,
                        overflow: 'hidden',
                        textOverflow: 'ellipsis',
                        whiteSpace: 'nowrap',
                      }}
                    >
                      {ipAttr.label}
                    </Typography>
                    <Typography
                      variant="caption"
                      sx={{
                        display: 'block',
                        mt: 0.25,
                        color: 'text.secondary',
                        fontSize: '0.7rem',
                        overflow: 'hidden',
                        textOverflow: 'ellipsis',
                        whiteSpace: 'nowrap',
                      }}
                    >
                      {r.isp || r.asn || '—'}
                    </Typography>
                  </Box>
                </Tooltip>
              )}

              <Tooltip title={entryShort} arrow>
                <Box
                  sx={{
                    p: 1.5,
                    borderRadius: 2,
                    backgroundColor: tileBg,
                    minWidth: 0,
                    overflow: 'hidden',
                  }}
                >
                  <Typography
                    variant="caption"
                    sx={{ color: 'text.secondary', fontSize: '0.7rem' }}
                  >
                    入口方式
                  </Typography>
                  <Typography
                    variant="body2"
                    sx={{
                      fontWeight: 700,
                      fontSize: '0.88rem',
                      mt: 0.25,
                      color: isEntryCn ? amber : 'text.primary',
                      overflow: 'hidden',
                      textOverflow: 'ellipsis',
                      whiteSpace: 'nowrap',
                    }}
                  >
                    {entryShort}
                  </Typography>
                </Box>
              </Tooltip>

              <Box
                sx={{
                  p: 1.5,
                  borderRadius: 2,
                  backgroundColor: tileBg,
                  minWidth: 0,
                  overflow: 'hidden',
                }}
              >
                <Typography
                  variant="caption"
                  sx={{ color: 'text.secondary', fontSize: '0.7rem' }}
                >
                  风控测 IP 站
                </Typography>
                <Typography
                  variant="body2"
                  sx={{
                    fontWeight: 700,
                    fontSize: '0.88rem',
                    mt: 0.25,
                    color: r.ping_reset ? amber : green,
                    overflow: 'hidden',
                    textOverflow: 'ellipsis',
                    whiteSpace: 'nowrap',
                  }}
                >
                  {r.ping_reset ? '疑似屏蔽' : r.ping_status ? '正常放行' : '—'}
                </Typography>
              </Box>
            </Box>

            {/* 5-Column Route Comparison */}
            <Box>
              <Stack
                direction="row"
                sx={{
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  mb: 1,
                }}
              >
                <Typography
                  variant="subtitle2"
                  sx={{ fontWeight: 600, fontSize: '0.82rem' }}
                >
                  分流出口
                </Typography>
                <Typography
                  variant="caption"
                  sx={{
                    fontWeight: 600,
                    fontSize: '0.72rem',
                    color: r.drift ? amber : green,
                  }}
                >
                  {r.drift ? '存在跨国分流' : '多端一致'}
                </Typography>
              </Stack>
              <Box
                sx={{
                  display: 'grid',
                  gridTemplateColumns: 'repeat(5, minmax(0, 1fr))',
                  gap: 0.85,
                }}
              >
                {routeCards.map((rc) => {
                  const diff =
                    Boolean(rc.code) &&
                    Boolean(baseCountry) &&
                    rc.code !== baseCountry
                  return (
                    <Tooltip
                      key={rc.label}
                      title={`${rc.label}: ${rc.code ?? '—'} ${rc.sub}`}
                      arrow
                    >
                      <Box
                        sx={{
                          py: 1.1,
                          px: 0.5,
                          minWidth: 0,
                          overflow: 'hidden',
                          textAlign: 'center',
                          borderRadius: 2,
                          backgroundColor: diff ? amberBg : tileBg,
                        }}
                      >
                        <Typography
                          variant="caption"
                          sx={{
                            display: 'block',
                            color: 'text.secondary',
                            fontSize: '0.68rem',
                            mb: 0.35,
                          }}
                        >
                          {rc.label}
                        </Typography>
                        <Typography
                          sx={{
                            fontWeight: 700,
                            fontSize: '0.82rem',
                            lineHeight: 1.2,
                            color: diff ? amber : 'text.primary',
                          }}
                        >
                          {rc.code ? `${flag(rc.code)} ${rc.code}` : '—'}
                        </Typography>
                        <Typography
                          variant="caption"
                          sx={{
                            display: 'block',
                            mt: 0.25,
                            color: 'text.secondary',
                            fontSize: '0.64rem',
                            overflow: 'hidden',
                            textOverflow: 'ellipsis',
                            whiteSpace: 'nowrap',
                          }}
                        >
                          {rc.sub || ' '}
                        </Typography>
                      </Box>
                    </Tooltip>
                  )
                })}
              </Box>
            </Box>

            {/* 3x3 Service Availability Grid */}
            <Box>
              <Typography
                variant="subtitle2"
                sx={{ fontWeight: 600, fontSize: '0.82rem', mb: 1 }}
              >
                服务可用性
              </Typography>
              <Box
                sx={{
                  display: 'grid',
                  gridTemplateColumns: 'repeat(3, minmax(0, 1fr))',
                  gap: 0.85,
                }}
              >
                {services.map((sv) => {
                  const dotColor =
                    sv.state === 'ok'
                      ? green
                      : sv.state === 'bad'
                        ? red
                        : sv.state === 'warn'
                          ? amber
                          : theme.palette.text.disabled
                  const bg =
                    sv.state === 'ok'
                      ? greenBg
                      : sv.state === 'bad'
                        ? redBg
                        : sv.state === 'warn'
                          ? amberBg
                          : tileBg
                  return (
                    <Tooltip key={sv.name} title={sv.tip} arrow>
                      <Box
                        sx={{
                          px: 1.2,
                          py: 0.95,
                          minWidth: 0,
                          overflow: 'hidden',
                          borderRadius: 2,
                          backgroundColor: bg,
                          display: 'flex',
                          flexDirection: 'column',
                          gap: 0.35,
                        }}
                      >
                        <Stack
                          direction="row"
                          spacing={0.6}
                          sx={{ alignItems: 'center' }}
                        >
                          <Box
                            sx={{
                              width: 7,
                              height: 7,
                              borderRadius: '50%',
                              backgroundColor: dotColor,
                              flexShrink: 0,
                            }}
                          />
                          <Typography
                            variant="caption"
                            sx={{
                              fontWeight: 600,
                              fontSize: '0.75rem',
                              color: 'text.primary',
                            }}
                          >
                            {sv.name}
                          </Typography>
                        </Stack>
                        <Typography
                          variant="caption"
                          sx={{
                            pl: 1.55,
                            fontWeight: 600,
                            fontSize: '0.71rem',
                            color: sv.state === 'unknown' ? muted : dotColor,
                            overflow: 'hidden',
                            textOverflow: 'ellipsis',
                            whiteSpace: 'nowrap',
                            fontVariantNumeric: 'tabular-nums',
                          }}
                        >
                          {sv.tag}
                        </Typography>
                      </Box>
                    </Tooltip>
                  )
                })}
              </Box>
            </Box>
          </Stack>
        ) : (
          <Box
            sx={{
              py: 8,
              textAlign: 'center',
              borderRadius: 2.5,
              backgroundColor: tileBg,
            }}
          >
            <Typography variant="body2" sx={{ color: 'text.secondary', mb: 2 }}>
              {t('tests.audit.unmeasured')}
            </Typography>
            <Button
              variant="contained"
              size="small"
              disableElevation
              disabled={busy}
              startIcon={<RefreshRounded />}
              onClick={retest}
            >
              {t('tests.audit.retryNode')}
            </Button>
          </Box>
        )}
      </Box>

      {/* Footer */}
      <Box
        sx={{
          px: 2.75,
          py: 1.5,
          borderTop: `1px solid ${hairline}`,
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 1,
        }}
      >
        <Typography
          variant="caption"
          sx={{
            color: 'text.secondary',
            fontVariantNumeric: 'tabular-nums',
            fontSize: '0.72rem',
          }}
        >
          {r ? new Date(r.checked_at).toLocaleTimeString() : '—'}
        </Typography>
        <Stack direction="row" spacing={1}>
          <Button
            size="small"
            color="inherit"
            onClick={close}
            sx={{ textTransform: 'none' }}
          >
            {t('tests.audit.close')}
          </Button>
          <Button
            size="small"
            disabled={busy}
            startIcon={<RefreshRounded sx={{ fontSize: 16 }} />}
            onClick={retest}
            sx={{
              textTransform: 'none',
              backgroundColor: tileBg,
              color: 'text.primary',
              px: 1.5,
              borderRadius: 1.75,
            }}
          >
            补测
          </Button>
          <Button
            size="small"
            variant="contained"
            disableElevation
            disabled={switchDisabled}
            startIcon={
              switching ? (
                <CircularProgress size={14} />
              ) : (
                <SwapHorizRounded sx={{ fontSize: 16 }} />
              )
            }
            onClick={select}
            sx={{ textTransform: 'none', px: 1.75, borderRadius: 1.75 }}
          >
            {switching ? t('tests.audit.switching') : t('tests.audit.switch')}
          </Button>
        </Stack>
      </Box>
    </Drawer>
  )
}
