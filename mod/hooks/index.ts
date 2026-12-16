// The game-bar mod, claude-game-bar's Claude Code plugin: a thin shim between Claude Code's
// status line and the bar's own binary. It starts `<binary> mod-bridge` as a held child,
// forwards the session's data to it as JSON lines, and answers the status line with the newest
// frame the bridge relays. It renders nothing: every frame is the binary's bytes, passed on as
// the status line's text.
import type { Child, EngineInterface, Register, RenderElement, Settings, Timer } from 'claude-code'

import type {
  GameBarFrame,
  GameBarLink,
  GameBarPlacement,
  GameBarView,
} from '../types'

const PLUGIN = 'game-bar'
/** The plugin's version, as `.claude-plugin/plugin.json` names it. */
const VERSION = '4.0.0-alpha.0'
/** The bridge protocol this shim speaks. */
const PROTOCOL = 1

const FRAME = { plugin: 'game-bar', key: 'frame' } as const
const VIEW = { plugin: 'game-bar', key: 'view' } as const

/** No line from the bridge for this long draws the last frame faint. */
const FAINT_MS = 5_000
/** No line from the bridge for this long draws the notice line instead of the frame. */
const LOST_MS = 30_000
/** The fastest a bridge is ever started again. */
const MIN_RESTART_MS = 1_000
/** The slowest a dead bridge is started again. */
const MAX_RESTART_MS = 30_000
/** How often the session's usage goes to the bridge besides each `session.measure`. */
const USAGE_MS = 15_000
/** How long a warning's toast stays on the bar: the longest a toast may. */
const WARNING_MS = 60_000
/** How soon a frame the host refused to store is stored again. */
const FRAME_RETRY_MS = 50
/** A line longer than this from the bridge is dropped. */
const MAX_LINE = 1 << 22

const NO_PATH = 'claude-game-bar: no bridge is set up; run `claude-game-bar install`'
const LOST = 'claude-game-bar: the bar has not answered for 30 s'

/** This load of the module: frames and views of another load are never drawn. */
const LOAD = crypto.randomUUID()

type Bridge = {
  token: Child
  buf: string
  /** Where the bridge's hello stands: frames count only after a hello of this protocol. */
  greeting: 'waiting' | 'spoken' | 'refused'
  /** Sends in the order they were made. */
  chain: Promise<void>
  /** The keys of the warnings this bridge raised as toasts. */
  toasts: Set<string>
  seq: number
}

let bridge: Bridge | undefined
let isStarting = false
let lastStartAt = Number.NEGATIVE_INFINITY
let restartMs = MIN_RESTART_MS
let retry: Timer | undefined
let timers: Timer[] = []
/** A protocol mismatch: drawn until the module reloads, and no bridge is started again. */
let latched: string | undefined
let lastLineAt = 0
let site: { columns: number; maxRows: number } | undefined
let sentSession = ''
let sentEnv = ''
let effort: string | null | undefined
let outputStyle: string | null | undefined
/** Whether the current settings name this install's `tick`, until the next liveness tick. */
let tickNamed: boolean | undefined
let viewChain: Promise<void> = Promise.resolve()

const message = (err: unknown) => (err instanceof Error ? err.message : String(err))

// ---- state -----------------------------------------------------------------------------------

const freshView = (): GameBarView => ({ load: LOAD, link: 'live', notice: null, placement: null })

async function readView($: EngineInterface): Promise<GameBarView> {
  const { value } = await $.state.get(VIEW)
  return value && value.load === LOAD ? value : freshView()
}

/** Changes the view, one change at a time, and writes it only when it differs. */
function patchView($: EngineInterface, patch: (v: GameBarView) => Partial<GameBarView>) {
  viewChain = viewChain.then(async () => {
    const before = await readView($)
    const after = { ...before, ...patch(before) }
    if (JSON.stringify(after) !== JSON.stringify(before)) await $.state.set(VIEW, after)
  }).catch(() => undefined)
  return viewChain
}

// ---- settings --------------------------------------------------------------------------------

type PluginConfigs = Record<string, { options?: Record<string, unknown> } | undefined>

/** The bridge path the plugin's `pluginConfigs` entry holds, read from the current settings. */
function bridgePathOf(settings: Settings): string | undefined {
  const configs = settings.pluginConfigs as PluginConfigs | undefined
  if (!configs || typeof configs !== 'object') return undefined
  const names = Object.keys(configs).filter(k => k.startsWith(`${PLUGIN}@`) && k !== `${PLUGIN}@inline`).sort()
  for (const name of [PLUGIN, `${PLUGIN}@inline`, ...names]) {
    const path = configs[name]?.options?.bridgePath
    if (typeof path === 'string' && path.trim() !== '') return path.trim()
  }
  return undefined
}

const samePath = (a: string, b: string) => {
  const norm = (p: string) => p.replace(/\\/g, '/')
  const isWindows = /^[A-Za-z]:/.test(a) || /^[A-Za-z]:/.test(b)
  return isWindows ? norm(a).toLowerCase() === norm(b).toLowerCase() : norm(a) === norm(b)
}

/** Whether the settings' statusLine command is this install's `tick`: the bridge binary, then `tick`. */
function namesTick(settings: Settings, path: string | undefined): boolean {
  const statusLine = settings.statusLine as { command?: unknown } | undefined
  if (!path || typeof statusLine?.command !== 'string') return false
  const m = /^\s*(?:"([^"]+)"|'([^']+)'|(\S+))\s+tick\s*$/.exec(statusLine.command)
  const head = m?.[1] ?? m?.[2] ?? m?.[3]
  return head !== undefined && samePath(head, path)
}

async function settingsNameTick($: EngineInterface): Promise<boolean> {
  if (tickNamed === undefined) {
    try {
      const settings = await $.settings.read()
      tickNamed = namesTick(settings, bridgePathOf(settings))
    } catch {
      tickNamed = false
    }
  }
  return tickNamed
}

// ---- lines to the bridge ---------------------------------------------------------------------

function send($: EngineInterface, b: Bridge, line: Record<string, unknown>) {
  const text = `${JSON.stringify(line)}\n`
  b.chain = b.chain.then(() => $.process.send({ token: b.token, text })).catch(() => undefined)
}

async function attempt<T>(call: () => Promise<T>): Promise<T | undefined> {
  try {
    return await call()
  } catch {
    return undefined
  }
}

/** What the mod knows of the session; a field it cannot read is left out. */
async function sessionLine($: EngineInterface): Promise<Record<string, unknown>> {
  const [id, cwd, model, info, repo] = await Promise.all([
    attempt(() => $.session.id()),
    attempt(() => $.session.cwd()),
    attempt(() => $.session.model()),
    attempt(() => $.session.info()),
    attempt(() => $.session.repo()),
  ])
  const line: Record<string, unknown> = { type: 'session' }
  if (id !== undefined) line.id = id
  if (cwd !== undefined) line.cwd = cwd
  if (info?.transcriptPath !== undefined) line.transcriptPath = info.transcriptPath
  if (model !== undefined) line.model = model
  if (repo !== undefined) line.repo = repo
  return line
}

/** The forwarded settings the mod sees, null for one that is unset. */
async function envLine($: EngineInterface): Promise<Record<string, unknown>> {
  // `$.env.get` takes literal names only.
  const reads: Record<string, Promise<string | undefined>> = {
    // COLUMNS and LINES are left out: the site's own size is what the bridge draws for.
    GAMEBAR_PRESET: $.env.get('GAMEBAR_PRESET'),
    DOOMBAR_PRESET: $.env.get('DOOMBAR_PRESET'),
    GAMEBAR_THEME: $.env.get('GAMEBAR_THEME'),
    DOOMBAR_THEME: $.env.get('DOOMBAR_THEME'),
    GAMEBAR_SKIN: $.env.get('GAMEBAR_SKIN'),
    DOOMBAR_SKIN: $.env.get('DOOMBAR_SKIN'),
    GAMEBAR_TEXT_OVERFLOW: $.env.get('GAMEBAR_TEXT_OVERFLOW'),
    DOOMBAR_TEXT_OVERFLOW: $.env.get('DOOMBAR_TEXT_OVERFLOW'),
    GAMEBAR_INDENT: $.env.get('GAMEBAR_INDENT'),
    DOOMBAR_INDENT: $.env.get('DOOMBAR_INDENT'),
    GAMEBAR_FRAME_WINDOW: $.env.get('GAMEBAR_FRAME_WINDOW'),
    DOOMBAR_FRAME_WINDOW: $.env.get('DOOMBAR_FRAME_WINDOW'),
    GAMEBAR_STATE: $.env.get('GAMEBAR_STATE'),
    MUGSHOT_STATE: $.env.get('MUGSHOT_STATE'),
    GAMEBAR_EVENTS: $.env.get('GAMEBAR_EVENTS'),
    DOOMBAR_EVENTS: $.env.get('DOOMBAR_EVENTS'),
    GAMEBAR_LLMLINGUA: $.env.get('GAMEBAR_LLMLINGUA'),
    DOOMBAR_LLMLINGUA: $.env.get('DOOMBAR_LLMLINGUA'),
    GAMEBAR_SAVINGS_STATE: $.env.get('GAMEBAR_SAVINGS_STATE'),
    DOOMBAR_SAVINGS_STATE: $.env.get('DOOMBAR_SAVINGS_STATE'),
    GAMEBAR_MAX_ROWS: $.env.get('GAMEBAR_MAX_ROWS'),
    DOOMBAR_MAX_ROWS: $.env.get('DOOMBAR_MAX_ROWS'),
    GAMEBAR_CAPTURE: $.env.get('GAMEBAR_CAPTURE'),
    DOOMBAR_CAPTURE: $.env.get('DOOMBAR_CAPTURE'),
    GAMEBAR_GLYPHS: $.env.get('GAMEBAR_GLYPHS'),
    DOOMBAR_GLYPHS: $.env.get('DOOMBAR_GLYPHS'),
    CLAUDE_CODE_TASK_LIST_ID: $.env.get('CLAUDE_CODE_TASK_LIST_ID'),
    CLAUDE_CONFIG_DIR: $.env.get('CLAUDE_CONFIG_DIR'),
    WT_SESSION: $.env.get('WT_SESSION'),
    TERM_PROGRAM: $.env.get('TERM_PROGRAM'),
    TMUX: $.env.get('TMUX'),
    TERM: $.env.get('TERM'),
    VTE_VERSION: $.env.get('VTE_VERSION'),
  }
  const env: Record<string, string | null> = {}
  const values = await Promise.all(Object.values(reads).map(read => read.catch(() => undefined)))
  Object.keys(reads).forEach((name, i) => (env[name] = values[i] ?? null))
  return { type: 'env', env }
}

async function sendSession($: EngineInterface, isForced = false) {
  const b = bridge
  if (!b) return
  const line = await sessionLine($)
  const text = JSON.stringify(line)
  if (!isForced && text === sentSession) return
  sentSession = text
  send($, b, line)
}

async function sendEnv($: EngineInterface, isForced = false) {
  const b = bridge
  if (!b) return
  const line = await envLine($)
  const text = JSON.stringify(line)
  if (!isForced && text === sentEnv) return
  sentEnv = text
  send($, b, line)
}

async function sendUsage($: EngineInterface) {
  const b = bridge
  if (!b) return
  const usage = await attempt(() => $.session.usage())
  if (usage !== undefined) send($, b, { type: 'usage', usage })
}

/** Everything the bridge needs to draw, sent again to each new bridge. */
async function greet($: EngineInterface, b: Bridge) {
  send($, b, { type: 'hello', protocol: PROTOCOL, version: VERSION })
  if (site) send($, b, { type: 'site', columns: site.columns, maxRows: site.maxRows })
  await sendSession($, true)
  await sendEnv($, true)
  await sendUsage($)
  if (effort !== undefined) send($, b, { type: 'effort', level: effort })
  if (outputStyle !== undefined) send($, b, { type: 'outputStyle', name: outputStyle })
}

// ---- the bridge's life -----------------------------------------------------------------------

/** Starts a bridge unless one runs, one is starting, a restart waits or a mismatch is latched. */
function kick($: EngineInterface) {
  if (timers.length === 0) {
    timers = [
      $.clock.every(1_000, () => void liveness($)),
      $.clock.every(USAGE_MS, () => void slowTick($)),
    ]
  }
  if (bridge || isStarting || retry || latched !== undefined) return
  isStarting = true
  $.clock.after(0, () => void start($))
}

/** Starts again after a death or a failed start: never sooner than a second after the last start. */
function scheduleRestart($: EngineInterface, now: number) {
  if (retry || latched !== undefined) return
  const wait = Math.max(restartMs, lastStartAt + MIN_RESTART_MS - now)
  restartMs = Math.min(restartMs * 2, MAX_RESTART_MS)
  retry = $.clock.after(wait, () => {
    retry = undefined
    isStarting = true
    void start($)
  })
}

async function start($: EngineInterface) {
  const now = await $.clock.now()
  if (now - lastStartAt < MIN_RESTART_MS) {
    isStarting = false
    scheduleRestart($, now)
    return
  }
  lastStartAt = now
  // Staleness counts from the last line any bridge of this load sent, so a bridge that dies
  // at every start never makes the last frame look live again.
  if (lastLineAt === 0) lastLineAt = now
  tickNamed = undefined
  try {
    // The path comes from the current settings at every start, never from the load's options,
    // so a version switch reaches a running session when its bridge ends.
    let path: string | undefined
    try {
      path = bridgePathOf(await $.settings.read())
    } catch {
      path = undefined
    }
    if (path === undefined) {
      await patchView($, () => ({ notice: NO_PATH }))
      scheduleRestart($, now)
      return
    }
    let token: Child
    try {
      ;({ token } = await $.process.open({ argv: [path, 'mod-bridge'] }))
    } catch (err) {
      await patchView($, () => ({ notice: `claude-game-bar: the bar's bridge did not start (${message(err)})` }))
      scheduleRestart($, now)
      return
    }
    const b: Bridge = { token, buf: '', greeting: 'waiting', chain: Promise.resolve(), toasts: new Set(), seq: 0 }
    bridge = b
    void patchView($, () => ({ notice: null }))
    sentSession = ''
    sentEnv = ''
    void readLoop($, b)
    await greet($, b)
  } finally {
    isStarting = false
  }
}

async function readLoop($: EngineInterface, b: Bridge) {
  for (;;) {
    let piece: Awaited<ReturnType<EngineInterface['process']['read']>>
    try {
      piece = await $.process.read({ token: b.token })
    } catch {
      break
    }
    if ('exit' in piece) break
    if (piece.stream !== 'stdout') continue
    b.buf += 'text' in piece ? piece.text : new TextDecoder().decode(Uint8Array.from(atob(piece.base64), c => c.charCodeAt(0)))
    for (let nl = b.buf.indexOf('\n'); nl >= 0; nl = b.buf.indexOf('\n')) {
      const line = b.buf.slice(0, nl)
      b.buf = b.buf.slice(nl + 1)
      // A line the host refuses to take in is dropped; the loop must go on reading.
      await onLine($, b, line).catch(() => undefined)
    }
    if (b.buf.length > MAX_LINE) b.buf = ''
  }
  await onExit($, b)
}

async function onExit($: EngineInterface, b: Bridge) {
  if (bridge !== b) return
  bridge = undefined
  for (const key of b.toasts) $.ui.toast(undefined, { place: 'bar', key })
  b.toasts.clear()
  await attempt(() => $.process.close({ token: b.token }))
  scheduleRestart($, await $.clock.now())
}

type Line = { type?: unknown; [k: string]: unknown }

async function onLine($: EngineInterface, b: Bridge, text: string) {
  if (bridge !== b) return
  let line: Line
  try {
    line = JSON.parse(text) as Line
  } catch {
    return
  }
  if (typeof line !== 'object' || line === null) return
  lastLineAt = await $.clock.now()
  switch (line.type) {
    case 'hello':
      if (line.protocol === PROTOCOL) {
        b.greeting = 'spoken'
      } else {
        b.greeting = 'refused'
        const notice = `claude-game-bar: the bar's mod speaks protocol ${PROTOCOL} and its binary ${String(line.protocol)}; update both`
        latched = notice
        await patchView($, () => ({ notice, link: 'live' }))
        return
      }
      break
    case 'frame':
      if (b.greeting === 'spoken') await onFrame($, b, line)
      return
    case 'notice':
      if (b.greeting !== 'refused' && typeof line.text === 'string') {
        const notice = line.text
        await patchView($, () => ({ notice, link: 'live' }))
        return
      }
      break
    case 'warning':
      if (typeof line.text === 'string') raiseWarning($, b, line.text)
      break
  }
  await patchView($, () => ({ link: 'live' }))
}

/**
 * The placement under the prompt that a frame's placements name; null when the frame carries
 * none (a frame of no rows, or a skin that could not be drawn), which keeps the one held.
 */
function underPrompt(placements: unknown): GameBarPlacement | null {
  if (!Array.isArray(placements)) return null
  for (const p of placements as { surface?: unknown }[]) {
    if (p?.surface === 'under_prompt_command') return 'command'
    if (p?.surface === 'under_prompt_mod') return 'mod'
  }
  return 'mod'
}

async function onFrame($: EngineInterface, b: Bridge, line: Line) {
  const { text, columns, rows } = line
  if (typeof text !== 'string' || typeof columns !== 'number' || typeof rows !== 'number') return
  restartMs = MIN_RESTART_MS
  b.seq += 1
  const frame: GameBarFrame = { load: LOAD, seq: b.seq, text: text.replace(/\r?\n$/, ''), columns, rows }
  await storeFrame($, b, frame)
  const placement = underPrompt(line.placements)
  await patchView($, v => ({ link: 'live', placement: placement ?? v.placement, notice: null }))
}

/**
 * Stores a frame. The host refuses a write while a render hook draws, so a refused frame is
 * stored again shortly after, as long as it is still its bridge's newest.
 */
async function storeFrame($: EngineInterface, b: Bridge, frame: GameBarFrame) {
  try {
    await $.state.set(FRAME, frame)
  } catch {
    $.clock.after(FRAME_RETRY_MS, () => {
      if (bridge === b && b.seq === frame.seq) void storeFrame($, b, frame)
    })
  }
}

/** FNV-1a of the warning's text: a toast key of letters and digits. */
function warningKey(text: string): string {
  let h = 0x811c9dc5
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i)
    h = Math.imul(h, 0x01000193) >>> 0
  }
  return `warning-${h.toString(16).padStart(8, '0')}`
}

/** A bridge warning, once per text for this bridge, as a keyed toast on the bar. */
function raiseWarning($: EngineInterface, b: Bridge, text: string) {
  const key = warningKey(text)
  if (b.toasts.has(key)) return
  b.toasts.add(key)
  $.ui.toast(text, { place: 'bar', key, timeoutMs: WARNING_MS })
}

async function liveness($: EngineInterface) {
  tickNamed = undefined
  const quiet = (await $.clock.now()) - lastLineAt
  const link: GameBarLink = quiet >= LOST_MS ? 'lost' : quiet >= FAINT_MS ? 'faint' : 'live'
  await patchView($, () => ({ link }))
}

async function slowTick($: EngineInterface) {
  await sendUsage($)
  await sendSession($)
  await sendEnv($)
}

// ---- drawing ---------------------------------------------------------------------------------

/** Whether an SGR sequence's parameters end faint text: a reset, or normal intensity. */
function endsFaint(params: string): boolean {
  const list = params.split(/[;:]/)
  for (let i = 0; i < list.length; i++) {
    const p = list[i]
    if (p === '38' || p === '48' || p === '58') {
      i += list[i + 1] === '5' ? 2 : list[i + 1] === '2' ? 4 : 1
      continue
    }
    if (p === '' || p === '0' || p === '22') return true
  }
  return false
}

/** The frame drawn faint (SGR 2): faint again after every reset, normal intensity at each line's end. */
function faint(text: string): string {
  return text
    .split('\n')
    .map(row => `\x1b[2m${row.replace(/\x1b\[([0-9;:]*)m/g, (seq, params: string) => (endsFaint(params) ? `${seq}\x1b[2m` : seq))}\x1b[22m`)
    .join('\n')
}

export const register: Register = on => {
  on('ui.render', { component: 'StatusLine' }, async ($, e, next) => {
    if (e.surface !== 'terminal') return next(e)
    const { columns, maxRows } = e.props
    if (!site || site.columns !== columns || site.maxRows !== maxRows) {
      site = { columns, maxRows }
      if (bridge) send($, bridge, { type: 'site', columns, maxRows })
    }
    kick($)
    const view = await readView($)
    if (view.placement === 'command') return next(e)
    if (view.placement === null && (await settingsNameTick($))) return next(e)
    const { Box } = $.ui.resolve(e)
    // An empty Box: the status line draws nothing.
    const empty = h(Box, null) as RenderElement
    if (maxRows <= 0) return empty
    const notice = view.notice ?? (view.link === 'lost' ? LOST : null)
    // A notice is one line whatever its text holds; the host cuts it at the row's edge.
    if (notice !== null) return next({ ...e, props: { ...e.props, text: notice.replace(/\s*[\r\n]+\s*/g, ' ').trim() } })
    const { value: frame } = await $.state.get(FRAME)
    if (!frame || frame.load !== LOAD || frame.columns > columns || frame.rows > maxRows) return empty
    return next({ ...e, props: { ...e.props, text: view.link === 'faint' ? faint(frame.text) : frame.text } })
  })

  on('session.measure', ($, e, next) => {
    void sendUsage($)
    return next(e)
  })

  on('session.end', async ($, e, next) => {
    const result = await next(e)
    // A /clear goes on under a new session id with no session.start: send it once it is there.
    if (e.reason === 'clear') {
      $.clock.after(0, () => void sendSession($))
      $.clock.after(1_000, () => void sendSession($))
    }
    return result
  })

  on('classic.Stop', ($, e, next) => {
    const level = e.effort?.level
    if (typeof level === 'string' && level !== effort) {
      effort = level
      if (bridge) send($, bridge, { type: 'effort', level })
    }
    return next(e)
  }).catch(($, e, next) => next(e))

  on('prompt.compose', ($, e, next) => {
    const name = e.outputStyle?.name ?? null
    if (name !== outputStyle) {
      outputStyle = name
      if (bridge) send($, bridge, { type: 'outputStyle', name })
    }
    return next(e)
  })
}
