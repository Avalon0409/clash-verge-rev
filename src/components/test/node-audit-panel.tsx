import {
  KeyRounded,
  OpenInNewRounded,
  PlayArrowRounded,
  RefreshRounded,
  SearchRounded,
  StopRounded,
  VisibilityOffRounded,
  VisibilityRounded,
  WifiTetheringRounded,
} from '@mui/icons-material'
import {
  Alert,
  Backdrop,
  Box,
  Button,
  CircularProgress,
  Checkbox,
  Dialog,
  DialogActions,
  DialogContent,
  DialogTitle,
  IconButton,
  InputBase,
  LinearProgress,
  MenuItem,
  Select,
  Stack,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableRow,
  Tooltip,
  Typography,
  useTheme,
} from '@mui/material'
import { Channel } from '@tauri-apps/api/core'
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { useTranslation } from 'react-i18next'

import { useProfiles } from '@/hooks/use-profiles'
import { useAppRefreshers } from '@/providers/app-data-context'
import {
  auditScore,
  cancelNodeAudit,
  checkLocalLeak,
  getAuditGeminiKeyStatus,
  listAuditNodes,
  selectAuditNode,
  setAuditGeminiKey,
  startNodeAudit,
  type AuditEvent,
  type AuditNode,
  type AuditProfile,
  type AuditReport,
} from '@/services/cmds'
import { showNotice } from '@/services/notice-service'
import { openExternalUrl } from '@/utils/open-external-url'

import {
  displayName,
  flag,
  geminiApiDisplay,
  googleRedirectDisplay,
} from './node-audit-display'
import NodeAuditDrawer from './node-audit-drawer'

const storage = 'node-audit-results-v1'
type Stored = Record<string, { node: AuditNode; report: AuditReport }>
const key = (n: AuditNode) => JSON.stringify([n.profile_uid, n.node_name])
const message = (e: unknown) =>
  typeof e === 'object' && e && 'detail' in e ? String(e.detail) : String(e)
function read(): Stored {
  try {
    return JSON.parse(localStorage.getItem(storage) ?? '{}') ?? {}
  } catch {
    return {}
  }
}

interface AuditStoreState {
  selected: string[] | null
  reports: Stored
  busy: boolean
  progress: [number, number]
  error: string
}

let activeRunId: number | undefined
let cancelPending = false
let auditState: AuditStoreState = {
  selected: null,
  reports: read(),
  busy: false,
  progress: [0, 0],
  error: '',
}
const auditListeners = new Set<() => void>()

function updateAuditState(patch: Partial<AuditStoreState>) {
  auditState = { ...auditState, ...patch }
  auditListeners.forEach((fn) => fn())
}

function subscribeAudit(listener: () => void) {
  auditListeners.add(listener)
  return () => {
    auditListeners.delete(listener)
  }
}

const getAuditSnapshot = () => auditState

async function startBackgroundAudit(nodes: AuditNode[]) {
  if (auditState.busy || !nodes.length) return
  cancelPending = false
  activeRunId = undefined
  updateAuditState({ busy: true, error: '', progress: [0, nodes.length] })
  const channel = new Channel<AuditEvent>()
  let ended = false
  channel.onmessage = (e) => {
    if (e.kind === 'Started') {
      activeRunId = e.run_id
      if (cancelPending) {
        cancelPending = false
        void cancelNodeAudit(e.run_id).catch((err) =>
          updateAuditState({ error: message(err) }),
        )
      }
    }
    if (e.kind === 'NodeFinished') {
      const next = {
        ...auditState.reports,
        [key(e.node)]: { node: e.node, report: e.report },
      }
      let storageError = auditState.error
      try {
        localStorage.setItem(storage, JSON.stringify(next))
      } catch (err) {
        storageError = message(err)
      }
      const [done, total] = auditState.progress
      updateAuditState({
        reports: next,
        progress: [done + 1, total],
        error: storageError,
      })
    }
    if (e.kind === 'Finished') {
      ended = true
      activeRunId = undefined
      cancelPending = false
      updateAuditState({
        busy: false,
        error: e.error ? e.error : auditState.error,
      })
    }
  }
  try {
    const id = await startNodeAudit(nodes, channel)
    if (cancelPending) {
      cancelPending = false
      await cancelNodeAudit(id)
    } else if (!ended) {
      activeRunId = id
    }
  } catch (e) {
    activeRunId = undefined
    cancelPending = false
    updateAuditState({ error: message(e), busy: false })
  }
}

function stopBackgroundAudit() {
  if (activeRunId !== undefined) {
    void cancelNodeAudit(activeRunId).catch((e) =>
      updateAuditState({ error: message(e) }),
    )
  } else if (auditState.busy) {
    cancelPending = true
  }
}

export default function NodeAuditPanel() {
  const { t } = useTranslation()
  const { patchProfiles, mutateProfiles } = useProfiles()
  const { refreshProxy } = useAppRefreshers()
  const switchLockRef = useRef(false)
  const theme = useTheme()
  const isDark = theme.palette.mode === 'dark'

  // Soft modern surface palette — zero harsh dark borders
  const cardBg = isDark ? '#252732' : '#ffffff'
  const fieldBg = isDark ? 'rgba(255, 255, 255, 0.06)' : '#f2f4f7'
  const fieldHoverBg = isDark ? 'rgba(255, 255, 255, 0.09)' : '#e9ecf1'
  const hairline = isDark
    ? 'rgba(255, 255, 255, 0.06)'
    : 'rgba(15, 23, 42, 0.06)'
  const cardShadow = isDark
    ? '0 1px 2px rgba(0, 0, 0, 0.3)'
    : '0 1px 2px rgba(15, 23, 42, 0.04), 0 4px 12px rgba(15, 23, 42, 0.025)'

  const green = isDark ? '#34d399' : '#15803d'
  const greenBg = isDark ? 'rgba(52, 211, 153, 0.14)' : '#ecfdf5'
  const amber = isDark ? '#fbbf24' : '#b45309'
  const amberBg = isDark ? 'rgba(251, 191, 36, 0.14)' : '#fffbeb'
  const red = isDark ? '#f87171' : '#dc2626'
  const redBg = isDark ? 'rgba(248, 113, 113, 0.14)' : '#fef2f2'

  const { selected, reports, busy, progress, error } = useSyncExternalStore(
    subscribeAudit,
    getAuditSnapshot,
  )
  const setSelected = useCallback(
    (next: string[] | null | ((prev: string[] | null) => string[] | null)) => {
      updateAuditState({
        selected: typeof next === 'function' ? next(auditState.selected) : next,
      })
    },
    [],
  )
  const setError = useCallback((msg: string) => {
    updateAuditState({ error: msg })
  }, [])

  const [current, setCurrent] = useState<string | null>(null)
  const [catalog, setCatalog] = useState<AuditProfile[]>([])
  const [query, setQuery] = useState(''),
    [country, setCountry] = useState('')
  const [filters, setFilters] = useState<string[]>([]),
    [sort, setSort] = useState('score')
  const [drawer, setDrawer] = useState<AuditNode>(),
    [switchNode, setSwitchNode] = useState<AuditNode>()
  const [groups, setGroups] = useState<string[]>()
  const [switchingKey, setSwitchingKey] = useState<string>()
  const [leak, setLeak] = useState<Awaited<ReturnType<typeof checkLocalLeak>>>()
  const [hasGeminiKey, setHasGeminiKey] = useState(false)
  const [keyDialogOpen, setKeyDialogOpen] = useState(false)
  const [keyDraft, setKeyDraft] = useState('')
  const [showKeyText, setShowKeyText] = useState(false)
  const [savingKey, setSavingKey] = useState(false)
  const chosen = selected ?? (current ? [current] : [])

  const refresh = useCallback(async () => {
    try {
      const [data, keyConfigured] = await Promise.all([
        listAuditNodes(),
        getAuditGeminiKeyStatus().catch(() => false),
      ])
      setCatalog(data.profiles)
      setCurrent(data.current)
      setHasGeminiKey(keyConfigured)
      setError('')
    } catch (e) {
      setError(message(e))
    }
  }, [setError])

  const handleSaveGeminiKey = async (nextKey: string | null) => {
    setSavingKey(true)
    try {
      const configured = await setAuditGeminiKey(nextKey)
      setHasGeminiKey(configured)
      setKeyDraft('')
      setShowKeyText(false)
      setKeyDialogOpen(false)
      showNotice.success(
        configured
          ? '已保存 Gemini API Key，重新检测节点即可实测 API 地区权限'
          : '已清除 Gemini API Key',
      )
    } catch (e) {
      showNotice.error(message(e))
    } finally {
      setSavingKey(false)
    }
  }

  useEffect(() => {
    void refresh()
  }, [refresh])

  const report = (node: AuditNode) => {
    const v = reports[key(node)]
    return v?.node.snapshot_revision === node.snapshot_revision &&
      v.report.score_version === 11
      ? v.report
      : undefined
  }

  const rows = catalog
    .filter((p) => chosen.includes(p.uid))
    .flatMap((p) =>
      p.nodes
        .filter((n) => n.toLowerCase().includes(query.toLowerCase()))
        .map((node_name) => ({
          profile_uid: p.uid,
          snapshot_revision: p.revision,
          node_name,
        })),
    )
    .filter((n) => {
      const r = report(n)
      return (
        (!country || r?.country === country) &&
        (!filters.includes('gemini') || r?.gemini_ok) &&
        (!filters.includes('high') || (r?.score_min ?? 0) >= 75) &&
        (!filters.includes('consistent') ||
          (r?.ordinary && r.cf && !r.drift)) &&
        (!filters.includes('alive') || !r?.unreachable)
      )
    })
    .sort((a, b) =>
      sort === 'ms'
        ? (report(a)?.ms ?? Infinity) - (report(b)?.ms ?? Infinity)
        : (report(b)?.score_min ?? -1) - (report(a)?.score_min ?? -1),
    )

  const measuredCount = rows.filter((n) => Boolean(report(n))).length
  const hasInvalidGeminiKey = rows.some(
    (n) => report(n)?.gemini_api_state === 'invalid_key',
  )
  const label = (n: AuditNode) =>
    catalog.find((p) => p.uid === n.profile_uid)?.name ?? n.profile_uid

  const start = startBackgroundAudit

  async function select(n: AuditNode, group?: string, switchProfile = false) {
    if (switchLockRef.current) return
    switchLockRef.current = true
    setSwitchingKey(key(n))
    let switched = false
    setError('')
    try {
      if (switchProfile) {
        const outcome = await patchProfiles({ current: n.profile_uid })
        if (outcome.status !== 'valid') throw Error(outcome.status)
        setCurrent(n.profile_uid)
        switched = true
      }
      const result = await selectAuditNode(n.profile_uid, n.node_name, group)
      if (!result.selected && result.groups.length) {
        showNotice.info('tests.audit.group')
        setGroups(result.groups)
        setSwitchNode(n)
        return
      }
      setSwitchNode(undefined)
      setGroups(undefined)
      if (!result.selected) throw Error(t('tests.audit.noSelector'))
      showNotice.success('tests.audit.switched')
      setDrawer(undefined)
    } catch (e) {
      const notSaved =
        typeof e === 'object' &&
        e &&
        'code' in e &&
        e.code === 'AUDIT_SELECTION_NOT_SAVED'
      const detail =
        (notSaved
          ? t('tests.audit.notSaved') + ' · '
          : switched
            ? t('tests.audit.partial', { profile: label(n) }) + ' · '
            : '') + message(e)
      setError(detail)
      showNotice.error(detail)
      setDrawer(undefined)
      setSwitchNode(undefined)
    } finally {
      await Promise.allSettled([refreshProxy(), mutateProfiles()])
      switchLockRef.current = false
      setSwitchingKey(undefined)
    }
  }

  const requestSwitch = (n: AuditNode) => {
    setGroups(undefined)
    if (current === n.profile_uid) void select(n)
    else setSwitchNode(n)
  }

  const filterChips: [string, string, string][] = [
    ['gemini', 'Gemini', t('tests.audit.gemini')],
    ['high', '≥75', t('tests.audit.high')],
    ['consistent', '无分流', t('tests.audit.consistent')],
    ['alive', '仅可用', t('tests.audit.alive')],
  ]

  const borderlessSelectSx = {
    height: 34,
    borderRadius: 2,
    backgroundColor: fieldBg,
    fontSize: '0.82rem',
    '& .MuiOutlinedInput-notchedOutline': { border: 'none' },
    '&:hover': { backgroundColor: fieldHoverBg },
    '& .MuiSelect-select': { py: '6px', px: 1.5 },
  }

  const renderAiDot = (
    name: string,
    ok: boolean | 'warn' | null | undefined,
    tip: string,
  ) => {
    const dot =
      ok === true
        ? green
        : ok === 'warn'
          ? amber
          : ok === false
            ? red
            : theme.palette.text.disabled
    return (
      <Tooltip key={name} title={tip} arrow>
        <Box
          component="span"
          sx={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: 0.55,
            fontSize: '0.76rem',
            fontWeight: 500,
            color:
              ok === true
                ? 'text.primary'
                : ok === 'warn'
                  ? amber
                  : ok === false
                    ? red
                    : 'text.disabled',
          }}
        >
          <Box
            component="span"
            sx={{
              width: 7,
              height: 7,
              borderRadius: '50%',
              backgroundColor: dot,
              flexShrink: 0,
            }}
          />
          {name}
        </Box>
      </Tooltip>
    )
  }

  const renderSoftTag = (
    text: string,
    color: string,
    bg: string,
    tip?: string,
  ) => {
    const node = (
      <Box
        component="span"
        sx={{
          px: 0.7,
          py: 0.15,
          borderRadius: 1,
          fontSize: '0.68rem',
          fontWeight: 600,
          lineHeight: 1.35,
          whiteSpace: 'nowrap',
          color,
          backgroundColor: bg,
        }}
      >
        {text}
      </Box>
    )
    return tip ? (
      <Tooltip title={tip} arrow>
        {node}
      </Tooltip>
    ) : (
      node
    )
  }

  return (
    <Stack spacing={1.75}>
      {switchingKey && (
        <Backdrop
          open
          sx={{
            zIndex: (th) => th.zIndex.modal + 1,
            backgroundColor: isDark
              ? 'rgba(15, 23, 42, 0.45)'
              : 'rgba(255, 255, 255, 0.55)',
            backdropFilter: 'blur(3px)',
          }}
        >
          <Stack
            direction="row"
            spacing={1.5}
            sx={{
              px: 2.5,
              py: 1.5,
              borderRadius: 2.5,
              alignItems: 'center',
              backgroundColor: theme.palette.background.paper,
              boxShadow: isDark
                ? '0 8px 28px rgba(0,0,0,0.45)'
                : '0 8px 28px rgba(15,23,42,0.12)',
              border: `1px solid ${hairline}`,
            }}
          >
            <CircularProgress size={18} />
            <Typography variant="body2" sx={{ fontWeight: 600 }}>
              {t('tests.audit.switching')}
            </Typography>
          </Stack>
        </Backdrop>
      )}
      {error && (
        <Alert
          severity="error"
          onClose={() => setError('')}
          sx={{ borderRadius: 2.5 }}
        >
          {error}
        </Alert>
      )}
      {hasInvalidGeminiKey && (
        <Alert
          severity="warning"
          sx={{ borderRadius: 2.5 }}
          action={
            <Button
              size="small"
              color="inherit"
              onClick={() => setKeyDialogOpen(true)}
            >
              重新配置
            </Button>
          }
        >
          当前配置的 Gemini API Key 无效或已过期，API 地区未确认。更新 Key
          后可重新检测。
        </Alert>
      )}

      {/* Borderless Soft Control Surface */}
      <Box
        sx={{
          borderRadius: 3,
          backgroundColor: cardBg,
          boxShadow: cardShadow,
          overflow: 'hidden',
        }}
      >
        <Stack spacing={1.25} sx={{ p: 1.75 }}>
          {/* Row 1: Subscriptions + Primary Action */}
          <Stack
            direction="row"
            sx={{
              gap: 1,
              flexWrap: 'wrap',
              alignItems: 'center',
              justifyContent: 'space-between',
            }}
          >
            <Stack
              direction="row"
              sx={{ gap: 1, flexWrap: 'wrap', alignItems: 'center' }}
            >
              <Select
                size="small"
                multiple
                displayEmpty
                value={chosen}
                sx={{ ...borderlessSelectSx, minWidth: 170, maxWidth: 260 }}
                inputProps={{ 'aria-label': t('tests.audit.subscriptions') }}
                renderValue={(ids) =>
                  catalog
                    .filter((p) => ids.includes(p.uid))
                    .map((p) => p.name)
                    .join(' · ') || t('tests.audit.subscriptions')
                }
                onChange={(e) =>
                  setSelected(
                    typeof e.target.value === 'string'
                      ? [e.target.value]
                      : e.target.value,
                  )
                }
              >
                {catalog.map((p) => (
                  <MenuItem key={p.uid} value={p.uid} dense>
                    <Checkbox size="small" checked={chosen.includes(p.uid)} />
                    <Typography variant="body2">{p.name}</Typography>
                  </MenuItem>
                ))}
              </Select>

              <Button
                size="small"
                onClick={() => setSelected(catalog.map((p) => p.uid))}
                sx={{
                  height: 34,
                  px: 1.5,
                  borderRadius: 2,
                  backgroundColor: fieldBg,
                  color: 'text.primary',
                  fontSize: '0.8rem',
                  fontWeight: 500,
                  textTransform: 'none',
                  '&:hover': { backgroundColor: fieldHoverBg },
                }}
              >
                {t('tests.audit.all')}
              </Button>

              <Tooltip title={t('tests.audit.refresh')}>
                <span>
                  <IconButton
                    size="small"
                    disabled={busy}
                    onClick={() => void refresh()}
                    aria-label={t('tests.audit.refresh')}
                    sx={{
                      width: 34,
                      height: 34,
                      borderRadius: 2,
                      backgroundColor: fieldBg,
                      '&:hover': { backgroundColor: fieldHoverBg },
                    }}
                  >
                    <RefreshRounded sx={{ fontSize: 18 }} />
                  </IconButton>
                </span>
              </Tooltip>

              <Tooltip
                title={
                  hasGeminiKey
                    ? '已开启 Gemini API 地区实测（0 费用 countTokens），点击修改或清除'
                    : '配置 Gemini API Key，实测 IPv4 countTokens 调用'
                }
              >
                <Button
                  size="small"
                  startIcon={
                    hasGeminiKey ? (
                      <Box
                        component="span"
                        sx={{
                          width: 7,
                          height: 7,
                          borderRadius: '50%',
                          backgroundColor: green,
                          display: 'inline-block',
                        }}
                      />
                    ) : (
                      <KeyRounded sx={{ fontSize: 16 }} />
                    )
                  }
                  onClick={() => {
                    setKeyDraft('')
                    setShowKeyText(false)
                    setKeyDialogOpen(true)
                  }}
                  sx={{
                    height: 34,
                    px: 1.4,
                    borderRadius: 2,
                    backgroundColor: hasGeminiKey ? greenBg : fieldBg,
                    color: hasGeminiKey ? green : 'text.secondary',
                    fontSize: '0.78rem',
                    fontWeight: hasGeminiKey ? 600 : 500,
                    textTransform: 'none',
                    '&:hover': {
                      backgroundColor: hasGeminiKey ? greenBg : fieldHoverBg,
                    },
                  }}
                >
                  {hasGeminiKey ? 'API 实测已开启' : 'API 实测'}
                </Button>
              </Tooltip>

              <Tooltip title={t('tests.audit.local')}>
                <Button
                  size="small"
                  startIcon={<WifiTetheringRounded sx={{ fontSize: 16 }} />}
                  onClick={() =>
                    void checkLocalLeak()
                      .then(setLeak)
                      .catch((e) => setError(message(e)))
                  }
                  sx={{
                    height: 34,
                    px: 1.4,
                    borderRadius: 2,
                    backgroundColor: fieldBg,
                    color: 'text.secondary',
                    fontSize: '0.78rem',
                    fontWeight: 500,
                    textTransform: 'none',
                    '&:hover': { backgroundColor: fieldHoverBg },
                  }}
                >
                  {leak
                    ? `v4 ${leak.ipv4 ?? '—'} · v6 ${leak.ipv6 ?? '—'}`
                    : '本机出口'}
                </Button>
              </Tooltip>
            </Stack>

            <Stack direction="row" spacing={1.25} sx={{ alignItems: 'center' }}>
              <Typography
                variant="caption"
                sx={{
                  color: 'text.secondary',
                  fontVariantNumeric: 'tabular-nums',
                  fontWeight: 500,
                  fontSize: '0.76rem',
                }}
              >
                已测 {measuredCount} / {rows.length}
              </Typography>
              {busy ? (
                <Button
                  size="small"
                  disableElevation
                  startIcon={<StopRounded sx={{ fontSize: 16 }} />}
                  onClick={stopBackgroundAudit}
                  sx={{
                    height: 34,
                    px: 1.75,
                    borderRadius: 2,
                    backgroundColor: redBg,
                    color: red,
                    fontWeight: 600,
                    fontVariantNumeric: 'tabular-nums',
                    textTransform: 'none',
                    '&:hover': { backgroundColor: redBg },
                  }}
                >
                  {t('tests.audit.stop')} {progress.join('/')}
                </Button>
              ) : (
                <Button
                  size="small"
                  variant="contained"
                  disableElevation
                  disabled={!rows.length}
                  startIcon={<PlayArrowRounded sx={{ fontSize: 18 }} />}
                  onClick={() => void start(rows)}
                  sx={{
                    height: 34,
                    px: 2,
                    borderRadius: 2,
                    fontWeight: 600,
                    fontVariantNumeric: 'tabular-nums',
                    textTransform: 'none',
                  }}
                >
                  {t('tests.audit.start')} ({rows.length})
                </Button>
              )}
            </Stack>
          </Stack>

          {/* Row 2: Borderless Search + Filters */}
          <Stack
            direction="row"
            sx={{ gap: 1, flexWrap: 'wrap', alignItems: 'center' }}
          >
            <Box
              sx={{
                display: 'flex',
                alignItems: 'center',
                gap: 0.75,
                height: 34,
                px: 1.25,
                width: 195,
                borderRadius: 2,
                backgroundColor: fieldBg,
                '&:focus-within': { backgroundColor: fieldHoverBg },
              }}
            >
              <SearchRounded sx={{ fontSize: 16, color: 'text.secondary' }} />
              <InputBase
                placeholder={t('tests.audit.search')}
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                sx={{ fontSize: '0.8rem', flex: 1 }}
              />
            </Box>

            <Box
              sx={{
                display: 'flex',
                alignItems: 'center',
                height: 34,
                px: 1.25,
                width: 105,
                borderRadius: 2,
                backgroundColor: fieldBg,
                '&:focus-within': { backgroundColor: fieldHoverBg },
              }}
            >
              <InputBase
                placeholder="国家 (SG)"
                inputProps={{ 'aria-label': t('tests.audit.country') }}
                value={country}
                onChange={(e) => setCountry(e.target.value.toUpperCase())}
                sx={{ fontSize: '0.8rem', flex: 1 }}
              />
            </Box>

            <Select
              size="small"
              value={sort}
              sx={{ ...borderlessSelectSx, width: 112 }}
              inputProps={{ 'aria-label': t('tests.audit.sort') }}
              onChange={(e) => setSort(e.target.value)}
            >
              <MenuItem value="score">{t('tests.audit.score')}</MenuItem>
              <MenuItem value="ms">延迟</MenuItem>
            </Select>

            <Box
              sx={{
                width: '1px',
                height: 18,
                backgroundColor: hairline,
                mx: 0.5,
                display: { xs: 'none', sm: 'block' },
              }}
            />

            {filterChips.map(([id, shortLabel, tip]) => {
              const active = filters.includes(id)
              return (
                <Tooltip key={id} title={tip} arrow>
                  <Box
                    component="button"
                    type="button"
                    onClick={() =>
                      setFilters((f) =>
                        f.includes(id) ? f.filter((v) => v !== id) : [...f, id],
                      )
                    }
                    sx={{
                      border: 'none',
                      cursor: 'pointer',
                      height: 30,
                      px: 1.35,
                      borderRadius: 1.75,
                      fontSize: '0.76rem',
                      fontWeight: active ? 600 : 500,
                      transition: 'all 140ms ease',
                      color: active
                        ? theme.palette.primary.main
                        : theme.palette.text.secondary,
                      backgroundColor: active
                        ? isDark
                          ? 'rgba(10, 132, 255, 0.18)'
                          : 'rgba(0, 122, 255, 0.1)'
                        : fieldBg,
                      '&:hover': {
                        backgroundColor: active
                          ? isDark
                            ? 'rgba(10, 132, 255, 0.24)'
                            : 'rgba(0, 122, 255, 0.14)'
                          : fieldHoverBg,
                      },
                    }}
                  >
                    {shortLabel}
                  </Box>
                </Tooltip>
              )
            })}
          </Stack>
        </Stack>

        {busy && (
          <LinearProgress
            variant="determinate"
            value={progress[1] ? (100 * progress[0]) / progress[1] : 0}
            sx={{ height: 2.5 }}
          />
        )}
      </Box>

      {catalog
        .filter((p) => chosen.includes(p.uid))
        .flatMap((p) =>
          [...new Set(p.warnings)].map((w) => (
            <Alert
              severity="warning"
              key={p.uid + w}
              sx={{ borderRadius: 2.5 }}
            >
              {p.name} ·{' '}
              {t(('tests.audit.' + w) as 'tests.audit.missingProvider')}
            </Alert>
          )),
        )}

      {/* Clean Elevated Table */}
      <Box
        sx={{
          borderRadius: 3,
          backgroundColor: cardBg,
          boxShadow: cardShadow,
          overflowX: 'auto',
        }}
      >
        <Table size="small" stickyHeader>
          <TableHead>
            <TableRow>
              {[
                {
                  label: t('tests.audit.score'),
                  width: 76,
                  align: 'left' as const,
                },
                { label: t('tests.audit.node'), align: 'left' as const },
                { label: '延迟', width: 88, align: 'left' as const },
                { label: '出口 / 链路', width: 255, align: 'left' as const },
                { label: 'AI 能力', width: 225, align: 'left' as const },
                {
                  label: t('tests.audit.actions'),
                  width: 118,
                  align: 'right' as const,
                },
              ].map((col) => (
                <TableCell
                  key={col.label}
                  align={col.align}
                  sx={{
                    width: col.width,
                    py: 1.25,
                    fontSize: '0.73rem',
                    fontWeight: 600,
                    color: 'text.secondary',
                    backgroundColor: isDark ? '#20222c' : '#fafbfc',
                    borderBottom: `1px solid ${hairline}`,
                    whiteSpace: 'nowrap',
                  }}
                >
                  {col.label}
                </TableCell>
              ))}
            </TableRow>
          </TableHead>
          <TableBody>
            {rows.length === 0 ? (
              <TableRow>
                <TableCell
                  colSpan={6}
                  sx={{
                    py: 6,
                    textAlign: 'center',
                    color: 'text.secondary',
                    borderBottom: 'none',
                  }}
                >
                  {t('tests.audit.unmeasured')}
                </TableCell>
              </TableRow>
            ) : (
              rows.map((n) => {
                const r = report(n)
                const isActiveProfile = current === n.profile_uid
                const isCnRelay =
                  r?.entry_countries?.length === 1 &&
                  r.entry_countries[0] === 'CN'
                const scoreFg = !r
                  ? theme.palette.text.disabled
                  : r.unreachable || r.score_min < 55
                    ? red
                    : r.score_min >= 75
                      ? green
                      : amber
                const scoreBg = !r
                  ? fieldBg
                  : r.unreachable || r.score_min < 55
                    ? redBg
                    : r.score_min >= 75
                      ? greenBg
                      : amberBg

                const ipShort = r
                  ? r.ip_class === 'proxy' || r.proxy
                    ? '代理'
                    : r.ip_class === 'hosting' || r.hosting
                      ? '机房'
                      : r.ip_class === 'isp' || r.hosting === false
                        ? '家宽'
                        : ''
                  : ''

                return (
                  <TableRow
                    hover
                    key={key(n)}
                    onClick={() => setDrawer(n)}
                    sx={{
                      cursor: 'pointer',
                      '& td': {
                        py: 1.15,
                        borderBottom: `1px solid ${hairline}`,
                      },
                      '&:last-child td': { borderBottom: 'none' },
                      '&:hover': {
                        backgroundColor: isDark
                          ? 'rgba(255, 255, 255, 0.03) !important'
                          : 'rgba(15, 23, 42, 0.025) !important',
                      },
                    }}
                  >
                    {/* Borderless Score Pill */}
                    <TableCell>
                      <Box
                        sx={{
                          display: 'inline-flex',
                          alignItems: 'center',
                          justifyContent: 'center',
                          minWidth: 44,
                          px: 1,
                          py: 0.35,
                          borderRadius: 1.5,
                          fontSize: '0.8rem',
                          fontWeight: 700,
                          whiteSpace: 'nowrap',
                          fontVariantNumeric: 'tabular-nums',
                          color: scoreFg,
                          backgroundColor: scoreBg,
                        }}
                      >
                        {r ? auditScore(r) : '—'}
                      </Box>
                    </TableCell>

                    {/* Node + Profile */}
                    <TableCell sx={{ maxWidth: 260 }}>
                      <Box
                        component="button"
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation()
                          setDrawer(n)
                        }}
                        sx={{
                          all: 'unset',
                          cursor: 'pointer',
                          display: 'block',
                          width: '100%',
                          fontSize: '0.84rem',
                          fontWeight: 600,
                          color: 'text.primary',
                          overflow: 'hidden',
                          textOverflow: 'ellipsis',
                          whiteSpace: 'nowrap',
                          '&:hover': { color: 'primary.main' },
                        }}
                        title={displayName(n.node_name)}
                      >
                        {displayName(n.node_name)}
                      </Box>
                      <Stack
                        direction="row"
                        spacing={0.6}
                        sx={{ alignItems: 'center', mt: 0.25 }}
                      >
                        {isActiveProfile && (
                          <Box
                            sx={{
                              width: 5,
                              height: 5,
                              borderRadius: '50%',
                              backgroundColor: green,
                              flexShrink: 0,
                            }}
                          />
                        )}
                        <Typography
                          variant="caption"
                          sx={{
                            color: 'text.secondary',
                            fontSize: '0.71rem',
                            lineHeight: 1.2,
                          }}
                        >
                          {label(n)}
                        </Typography>
                      </Stack>
                    </TableCell>

                    {/* Latency */}
                    <TableCell align="left">
                      <Typography
                        variant="body2"
                        sx={{
                          fontSize: '0.79rem',
                          fontWeight: 600,
                          whiteSpace: 'nowrap',
                          fontVariantNumeric: 'tabular-nums',
                          color:
                            r?.ms == null
                              ? 'text.disabled'
                              : r.ms < 180
                                ? green
                                : r.ms < 350
                                  ? amber
                                  : red,
                        }}
                      >
                        {r?.unreachable
                          ? '不通'
                          : r?.ms != null
                            ? `${r.ms} ms`
                            : '—'}
                      </Typography>
                    </TableCell>

                    {/* Exit & Routing unified soft tags */}
                    <TableCell align="left">
                      {r?.unreachable ? (
                        renderSoftTag(
                          '外网不通',
                          red,
                          redBg,
                          '基础外网连通检测 (generate_204) 失败',
                        )
                      ) : (
                        <Box
                          sx={{
                            display: 'flex',
                            alignItems: 'center',
                            flexWrap: 'nowrap',
                            gap: 0.6,
                            whiteSpace: 'nowrap',
                          }}
                        >
                          <Typography
                            variant="body2"
                            sx={{
                              fontWeight: 600,
                              fontSize: '0.82rem',
                              whiteSpace: 'nowrap',
                            }}
                          >
                            {r?.country
                              ? [flag(r.country), r.country]
                                  .filter(Boolean)
                                  .join(' ')
                              : '—'}
                          </Typography>
                          {ipShort &&
                            renderSoftTag(
                              ipShort,
                              ipShort === '家宽'
                                ? green
                                : ipShort === '代理'
                                  ? red
                                  : theme.palette.text.secondary,
                              ipShort === '家宽'
                                ? greenBg
                                : ipShort === '代理'
                                  ? redBg
                                  : fieldBg,
                              ipShort === '家宽'
                                ? '民用住宅 / ISP 线路（IP 纯净度满分档）'
                                : ipShort === '代理'
                                  ? '被标记为公开代理出口（风控扣分）'
                                  : '数据中心机房 IDC（对比家宽略扣分）',
                            )}
                          {isCnRelay &&
                            renderSoftTag(
                              '中转',
                              amber,
                              amberBg,
                              '入口 IP 位于中国大陆（国内中转线路）',
                            )}
                          {r?.drift &&
                            renderSoftTag(
                              '分流',
                              amber,
                              amberBg,
                              '不同服务出口国家不一致（服务端二次分流）',
                            )}
                          {r?.restricted &&
                            renderSoftTag(
                              googleRedirectDisplay(r).tag,
                              red,
                              redBg,
                              googleRedirectDisplay(r).tip,
                            )}
                        </Box>
                      )}
                    </TableCell>

                    {/* Minimalist AI Status Dots (strict single-row flex gap, never misaligned) */}
                    <TableCell align="left">
                      {r ? (
                        <Box
                          sx={{
                            display: 'flex',
                            alignItems: 'center',
                            gap: 1.5,
                            flexWrap: 'nowrap',
                            whiteSpace: 'nowrap',
                          }}
                        >
                          {renderAiDot(
                            r.gemini_api_state === 'ok'
                              ? 'Gemini'
                              : r.gemini_api_state === 'region_denied'
                                ? 'Gemini 受限'
                                : r.gemini_api_state === 'invalid_key'
                                  ? 'Gemini Key无效'
                                  : 'Gemini 未测',
                            r.gemini_ok,
                            geminiApiDisplay(r).tip,
                          )}
                          {renderAiDot(
                            'GPT',
                            r.gpt_ok,
                            r.gpt_ok
                              ? `ChatGPT 可用${r.gpt ? ` · 出口 ${r.gpt}` : ''}`
                              : r.gpt_status === 403 ||
                                  (r.gpt &&
                                    [
                                      'CN',
                                      'HK',
                                      'MO',
                                      'RU',
                                      'BY',
                                      'KP',
                                      'IR',
                                      'SY',
                                    ].includes(r.gpt))
                                ? `ChatGPT 地区不支持${r.gpt ? ` (${r.gpt})` : ''}`
                                : r.gpt_status == null && !r.gpt
                                  ? 'ChatGPT 请求超时或连接失败'
                                  : `ChatGPT 异常${r.gpt_status ? ` (HTTP ${r.gpt_status})` : ''}`,
                          )}
                          {renderAiDot(
                            'Claude',
                            r.claude_ok,
                            r.claude_ok
                              ? `Claude 可用${r.claude ? ` · 出口 ${r.claude}` : ''}`
                              : r.claude_status === 403 ||
                                  (r.claude &&
                                    [
                                      'CN',
                                      'HK',
                                      'MO',
                                      'RU',
                                      'BY',
                                      'KP',
                                      'IR',
                                      'SY',
                                    ].includes(r.claude))
                                ? `Claude 地区不支持${r.claude ? ` (${r.claude})` : ''}`
                                : r.claude_status == null && !r.claude
                                  ? 'Claude 请求超时或连接失败'
                                  : `Claude 异常${r.claude_status ? ` (HTTP ${r.claude_status})` : ''}`,
                          )}
                        </Box>
                      ) : (
                        <Typography
                          variant="caption"
                          sx={{ color: 'text.disabled' }}
                        >
                          —
                        </Typography>
                      )}
                    </TableCell>

                    {/* Borderless Actions */}
                    <TableCell
                      align="right"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <Stack
                        direction="row"
                        spacing={0.5}
                        sx={{
                          justifyContent: 'flex-end',
                          alignItems: 'center',
                        }}
                      >
                        <Tooltip title="补测" arrow>
                          <span>
                            <IconButton
                              size="small"
                              disabled={busy}
                              aria-label={t('tests.audit.retryNode')}
                              onClick={() => void start([n])}
                              sx={{
                                width: 28,
                                height: 28,
                                color: 'text.secondary',
                                '&:hover': {
                                  color: 'text.primary',
                                  backgroundColor: fieldBg,
                                },
                              }}
                            >
                              <RefreshRounded sx={{ fontSize: 16 }} />
                            </IconButton>
                          </span>
                        </Tooltip>
                        <Button
                          size="small"
                          disabled={!!switchingKey}
                          onClick={() => requestSwitch(n)}
                          sx={{
                            minWidth: 0,
                            px: 1.25,
                            py: 0.35,
                            whiteSpace: 'nowrap',
                            flexShrink: 0,
                            fontSize: '0.75rem',
                            fontWeight: 600,
                            borderRadius: 1.5,
                            backgroundColor: fieldBg,
                            color: 'text.primary',
                            textTransform: 'none',
                            '&:hover': { backgroundColor: fieldHoverBg },
                          }}
                        >
                          {switchingKey === key(n) ? (
                            <>
                              <CircularProgress size={14} />{' '}
                              {t('tests.audit.switching')}
                            </>
                          ) : (
                            t('tests.audit.switch')
                          )}
                        </Button>
                      </Stack>
                    </TableCell>
                  </TableRow>
                )
              })
            )}
          </TableBody>
        </Table>
      </Box>

      {drawer && (
        <NodeAuditDrawer
          name={displayName(drawer.node_name)}
          switching={switchingKey === key(drawer)}
          switchDisabled={!!switchingKey}
          profile={label(drawer)}
          report={report(drawer)}
          busy={busy}
          retest={() => void start([drawer])}
          close={() => setDrawer(undefined)}
          select={() => requestSwitch(drawer)}
        />
      )}

      <Dialog
        open={keyDialogOpen}
        onClose={() => {
          if (!savingKey) setKeyDialogOpen(false)
        }}
        aria-labelledby="audit-gemini-key-title"
        slotProps={{
          paper: {
            sx: {
              borderRadius: 3,
              width: 'min(480px, 92vw)',
              p: 0.5,
            },
          },
        }}
      >
        <DialogTitle
          id="audit-gemini-key-title"
          sx={{ fontWeight: 700, fontSize: '1rem', pb: 1 }}
        >
          Gemini API 地区实测（可选）
        </DialogTitle>
        <DialogContent>
          <Stack spacing={1.75}>
            <Typography
              variant="body2"
              sx={{ color: 'text.secondary', lineHeight: 1.6 }}
            >
              填入 Key 后，通过 IPv4 目标调用 <code>countTokens</code>。若 API
              明确拒绝该地区，再通过域名请求一次作对照。
            </Typography>

            <Box
              sx={{
                p: 1.75,
                borderRadius: 2.5,
                backgroundColor: fieldBg,
              }}
            >
              <Typography
                variant="caption"
                sx={{
                  fontWeight: 700,
                  color: 'text.primary',
                  display: 'block',
                  mb: 0.85,
                  fontSize: '0.78rem',
                }}
              >
                如何免费获取不扣费的 API Key（3 步）
              </Typography>
              <Stack
                spacing={0.6}
                sx={{
                  color: 'text.secondary',
                  fontSize: '0.78rem',
                  lineHeight: 1.55,
                }}
              >
                <Typography variant="caption" sx={{ fontSize: '0.78rem' }}>
                  1. 使用海外节点点击下方按钮打开{' '}
                  <strong>Google AI Studio</strong>
                </Typography>
                <Typography variant="caption" sx={{ fontSize: '0.78rem' }}>
                  2. 点击 <strong>「创建 API 密钥」→「在新项目中创建」</strong>
                  ，<strong>不要绑定任何信用卡/结算信息</strong>，确认结算层级为{' '}
                  <strong>「免费层级」</strong>（无卡物理不扣费）
                </Typography>
                <Typography variant="caption" sx={{ fontSize: '0.78rem' }}>
                  3. 复制生成的密钥粘贴到下方保存即可；更稳妥可在 Google Cloud
                  中将其 API 权限限制为仅允许{' '}
                  <code>Generative Language API</code>
                </Typography>
              </Stack>
              <Button
                size="small"
                endIcon={<OpenInNewRounded sx={{ fontSize: 14 }} />}
                onClick={() =>
                  void openExternalUrl(
                    'https://aistudio.google.com/apikey',
                  ).catch(showNotice.error)
                }
                sx={{
                  mt: 1.25,
                  px: 1.5,
                  py: 0.5,
                  borderRadius: 1.75,
                  backgroundColor: cardBg,
                  color: 'primary.main',
                  fontSize: '0.78rem',
                  fontWeight: 600,
                  textTransform: 'none',
                  '&:hover': { backgroundColor: fieldHoverBg },
                }}
              >
                前往 Google AI Studio 获取免费 Key
              </Button>
            </Box>

            <Box>
              <Typography
                variant="caption"
                sx={{
                  color: 'text.secondary',
                  fontWeight: 600,
                  display: 'block',
                  mb: 0.6,
                }}
              >
                {hasGeminiKey
                  ? '当前状态：已配置（输入新 Key 可覆盖，或点击左下角清除）'
                  : '粘贴你的免费 Gemini API Key'}
              </Typography>
              <Box
                sx={{
                  display: 'flex',
                  alignItems: 'center',
                  px: 1.25,
                  height: 38,
                  borderRadius: 2,
                  backgroundColor: fieldBg,
                  '&:focus-within': {
                    boxShadow: `0 0 0 2px ${theme.palette.primary.main}33`,
                  },
                }}
              >
                <InputBase
                  fullWidth
                  type={showKeyText ? 'text' : 'password'}
                  value={keyDraft}
                  placeholder={
                    hasGeminiKey
                      ? '已安全保存，如需更换请粘贴新 Key…'
                      : 'AIza... 或 AQ...'
                  }
                  onChange={(e) => setKeyDraft(e.target.value)}
                  inputProps={{
                    autoComplete: 'off',
                    spellCheck: false,
                    'aria-label': 'Gemini API Key',
                  }}
                  sx={{ fontSize: '0.84rem', fontFamily: 'monospace' }}
                />
                <IconButton
                  size="small"
                  onClick={() => setShowKeyText((v) => !v)}
                  aria-label={showKeyText ? '隐藏密钥' : '显示密钥'}
                >
                  {showKeyText ? (
                    <VisibilityOffRounded sx={{ fontSize: 17 }} />
                  ) : (
                    <VisibilityRounded sx={{ fontSize: 17 }} />
                  )}
                </IconButton>
              </Box>
              <Typography
                variant="caption"
                sx={{
                  color: 'text.secondary',
                  display: 'block',
                  mt: 0.75,
                  fontSize: '0.72rem',
                }}
              >
                密钥仅保存在本机私有文件（0600 权限），探测时仅放入{' '}
                <code>x-goog-api-key</code> 请求头，不上传第三方、不记入日志。
              </Typography>
            </Box>
          </Stack>
        </DialogContent>
        <DialogActions
          sx={{
            px: 2.5,
            pb: 2,
            justifyContent: 'space-between',
          }}
        >
          <Box>
            {hasGeminiKey && (
              <Button
                size="small"
                color="error"
                disabled={savingKey}
                onClick={() => void handleSaveGeminiKey(null)}
                sx={{ textTransform: 'none' }}
              >
                清除 Key
              </Button>
            )}
          </Box>
          <Stack direction="row" spacing={1}>
            <Button
              size="small"
              color="inherit"
              disabled={savingKey}
              onClick={() => setKeyDialogOpen(false)}
              sx={{ textTransform: 'none' }}
            >
              取消
            </Button>
            <Button
              size="small"
              variant="contained"
              disableElevation
              disabled={savingKey || !keyDraft.trim()}
              onClick={() => void handleSaveGeminiKey(keyDraft.trim())}
              sx={{ textTransform: 'none', borderRadius: 1.75, px: 2 }}
            >
              {savingKey ? '保存中…' : '保存'}
            </Button>
          </Stack>
        </DialogActions>
      </Dialog>

      <Dialog
        open={!!switchNode}
        onClose={() => {
          if (!switchLockRef.current) setSwitchNode(undefined)
        }}
        aria-labelledby="audit-confirm"
        slotProps={{ paper: { sx: { borderRadius: 3, minWidth: 340 } } }}
      >
        <DialogTitle id="audit-confirm" sx={{ fontWeight: 700, pb: 1 }}>
          {groups ? t('tests.audit.group') : t('tests.audit.switchProfile')}
        </DialogTitle>
        <DialogContent>
          <Typography variant="body2" sx={{ color: 'text.secondary' }}>
            {switchNode && label(switchNode)}
          </Typography>
          <Typography variant="subtitle1" sx={{ fontWeight: 600, mt: 0.5 }}>
            {switchNode && displayName(switchNode.node_name)}
          </Typography>
        </DialogContent>
        <DialogActions sx={{ px: 2.5, pb: 2 }}>
          <Button
            size="small"
            color="inherit"
            disabled={!!switchingKey}
            onClick={() => setSwitchNode(undefined)}
          >
            {t('tests.audit.close')}
          </Button>
          {switchNode &&
            (groups ?? [undefined]).map((g) => (
              <Button
                size="small"
                variant="contained"
                disableElevation
                disabled={!!switchingKey}
                key={g ?? 'apply'}
                onClick={() => void select(switchNode, g, groups === undefined)}
              >
                {switchingKey ? (
                  <>
                    <CircularProgress size={14} /> {t('tests.audit.switching')}
                  </>
                ) : (
                  (g ?? t('tests.audit.switch'))
                )}
              </Button>
            ))}
        </DialogActions>
      </Dialog>
    </Stack>
  )
}
