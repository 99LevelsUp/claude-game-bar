// The game-bar mod, claude-game-bar's Claude Code plugin: a thin shim between Claude Code's
// status line and the session's own bar process. It starts `<binary> bar` as a held child, one
// per session, forwards the session's data to it as JSON lines, and answers the status line with
// the newest frame the child sends. It renders nothing: every frame is the binary's bytes, passed
// on as the status line's text. It starts another child when the session's id changes, when the
// child dies or goes silent, and when the version the mod wants was installed meanwhile. Which binary
// that is, and whether it is the installed one, is found in `install.ts`.
// What the user writes after `/game-bar` goes to the child as well, and its answer is shown: as text,
// or as the settings window, whose content is the child's too.
import type { Child, EngineInterface, Register, RenderElement, Timer } from 'claude-code'

import type { GameBarFrame, GameBarLink, GameBarRun, GameBarView, GameBarWindow } from '../types'
import { findBinary, installCommand } from './install'

/** The plugin's version, as `.claude-plugin/plugin.json` names it. */
const VERSION = '4.0.0-beta.5'
/** The line protocol this shim speaks. */
const PROTOCOL = 1

// The engine takes a `$.state` reference only with literal plugin and key strings, so it can list
// what a module reads and writes: not the PLUGIN constant.
const FRAME = { plugin: 'game-bar', key: 'frame' } as const
const VIEW = { plugin: 'game-bar', key: 'view' } as const
const WINDOW = { plugin: 'game-bar', key: 'window' } as const
const PANE = 'settings'

/** No line from the child for this long draws the last frame faint. */
const FAINT_MS = 5_000
/** No line from the child for this long draws the notice line instead of the frame. */
const LOST_MS = 30_000
/**
 * No line from one child for this long closes it and starts another: a child sends a keepalive
 * every second from its own thread, whatever its rendering is doing. A keepalive that says a render
 * has been running for longer than this counts as no line: the child draws nothing any more.
 */
const SILENT_MS = 5_000
/** A liveness tick this long after the last one, instead of a second, came late. */
const LATE_TICK_MS = 2_500
/** The ends of a session after which the process goes on under no other session id. */
const FINAL_ENDS = new Set(['prompt_input_exit', 'logout', 'other', 'unload'])
/** The fastest a child is ever started again. */
const MIN_RESTART_MS = 1_000
/** The slowest a dead child is started again. */
const MAX_RESTART_MS = 30_000
/** How often the session's usage goes to the child besides each `session.measure`. */
const USAGE_MS = 15_000
/** How long a warning's toast stays on the bar: the longest a toast may. */
const WARNING_MS = 60_000
/** How long the bar may take to answer a command. */
const REPLY_MS = 3_000
/** How long the toast stays that says what came of a command. */
const RESULT_MS = 15_000
/** How soon a frame the host refused to store is stored again. */
const FRAME_RETRY_MS = 50
/** A line longer than this from the child is dropped. */
const MAX_LINE = 1 << 22

const LOST = 'claude-game-bar: the bar has not answered for 30 s; if this stays, start a new session'
const IS_OPEN = 'claude-game-bar: the settings are in their window'
const NO_WINDOW = 'Write /game-bar settings to see them again.'
const NO_ANSWER = 'claude-game-bar: the bar did not answer'
const NO_BAR = 'claude-game-bar: no bar is running in this session'
const NO_HELLO =
  "claude-game-bar: the bar's binary does not speak the protocol of the bar's mod; update both"
const NO_HANDOVER = 'claude-game-bar: the bar hands over to a version that is not there'
const HANDOVER_FAILED =
  'claude-game-bar: the installed bar binary of the version the mod wants does not start'

/** This load of the module: frames and views of another load are never drawn. */
const LOAD = crypto.randomUUID()

/** What the bar answers to a command. */
type Answer = { text: string; hasWindow?: boolean }

type Bar = {
  token: Child
  buf: string
  /** Raw output after the last line break, not yet decoded. */
  bytes: Uint8Array
  /** Where the child's hello stands: frames count only after a hello of this protocol. */
  greeting: 'waiting' | 'spoken' | 'refused'
  /** Sends in the order they were made. */
  chain: Promise<void>
  /** The keys of the warnings this child raised as toasts. */
  toasts: Set<string>
  seq: number
  /** When this child last sent a line, or started. */
  heardAt: number
  /** The session id its session lines named: a child draws one session. */
  sessionId: string | undefined
  /** The version folder it runs from; none for a development build. */
  folder: string | undefined
  /** Takes over from another child: when it ends before its hello, its version is left out. */
  isHandedOver: boolean
}

let bar: Bar | undefined
let isStarting = false
let lastStartAt = Number.NEGATIVE_INFINITY
let restartMs = MIN_RESTART_MS
let retry: Timer | undefined
let timers: Timer[] = []
/** A protocol mismatch or a handover that leads nowhere: drawn until the module reloads, and no child starts. */
let latched: string | undefined
/** The session ended for good: no child starts again. */
let isOver = false
/** The folder of a child that ended because the version the mod wants is there now. */
let handoverFrom: string | undefined
/** How often the version that is to take over failed: the first time may have been a chance. */
let handoverFailures = 0
/** The folder of a version that could not take over: left out until the module reloads. */
let failedFolder: string | undefined
/** How often a render of this session hung: the process then leaves the skin out. */
let hangs = 0
let lastLineAt = 0
let lastTickAt = Number.POSITIVE_INFINITY
let site: { columns: number; maxRows: number } | undefined
let sentSession = ''
let sentEnv = ''
/** The main loop's effort, as its last request carried it. */
let effort: string | undefined
/**
 * The permission mode as last seen: the settings' default, then the mode each subagent's spawn
 * names. No event carries the live mode, so a switch shows at the next spawn.
 */
let permissionMode: string | undefined
/** The settings' default permission mode as last read: a change to it is taken. */
let settingsMode: string | undefined
let outputStyle: string | null | undefined
let sentEfforts = ''
/** Where a level of effort may be saved, the source that goes first at the front. */
const EFFORT_SOURCES = ['policy', 'flag', 'local', 'project', 'user'] as const
let viewChain: Promise<void> = Promise.resolve()
/** The commands that wait for an answer, by the number they were sent with. */
const asked = new Map<number, { bar: Bar; answer: (answer: Answer) => void }>()
let lastAsked = 0
/** What the settings window shows, as a child said it last. */
let newest: GameBarWindow | undefined

const message = (err: unknown) => (err instanceof Error ? err.message : String(err))

// ---- state -----------------------------------------------------------------------------------

const freshView = (): GameBarView => ({ load: LOAD, link: 'live', notice: null })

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

// ---- lines to the child ----------------------------------------------------------------------

function send($: EngineInterface, b: Bar, line: Record<string, unknown>) {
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
    GAMEBAR_SKIN: $.env.get('GAMEBAR_SKIN'),
    GAMEBAR_MAX_ROWS: $.env.get('GAMEBAR_MAX_ROWS'),
    GAMEBAR_GLYPHS: $.env.get('GAMEBAR_GLYPHS'),
    GAMEBAR_JOINED_EMOJI: $.env.get('GAMEBAR_JOINED_EMOJI'),
    TERM: $.env.get('TERM'),
    TERM_PROGRAM: $.env.get('TERM_PROGRAM'),
    TMUX: $.env.get('TMUX'),
    VTE_VERSION: $.env.get('VTE_VERSION'),
    WT_SESSION: $.env.get('WT_SESSION'),
    SSH_CONNECTION: $.env.get('SSH_CONNECTION'),
    SSH_TTY: $.env.get('SSH_TTY'),
    CLAUDE_CONFIG_DIR: $.env.get('CLAUDE_CONFIG_DIR'),
    CLAUDE_CODE_TASK_LIST_ID: $.env.get('CLAUDE_CODE_TASK_LIST_ID'),
    CLAUDE_CODE_EFFORT_LEVEL: $.env.get('CLAUDE_CODE_EFFORT_LEVEL'),
  }
  const env: Record<string, string | null> = {}
  const values = await Promise.all(Object.values(reads).map(read => read.catch(() => undefined)))
  Object.keys(reads).forEach((name, i) => (env[name] = values[i] ?? null))
  return { type: 'env', env }
}

/**
 * Sends what the mod knows of the session when it changed. A child draws one session, so a new
 * session id is never sent to it: it is replaced by a child that gets the new id first.
 */
async function sendSession($: EngineInterface, isForced = false) {
  const b = bar
  if (!b) return
  const line = await sessionLine($)
  if (bar !== b) return
  if (typeof line.id === 'string' && b.sessionId !== undefined && line.id !== b.sessionId) {
    replace($, b)
    return
  }
  const text = JSON.stringify(line)
  if (!isForced && text === sentSession) return
  sentSession = text
  if (typeof line.id === 'string') b.sessionId = line.id
  send($, b, line)
}

/** Replaces the child once the session's id is another than the one it draws. */
async function checkSession($: EngineInterface) {
  const b = bar
  if (!b || b.sessionId === undefined) return
  const id = await attempt(() => $.session.id())
  if (bar === b && id !== undefined && id !== b.sessionId) replace($, b)
}

async function sendEnv($: EngineInterface, isForced = false) {
  const b = bar
  if (!b) return
  const line = await envLine($)
  const text = JSON.stringify(line)
  if (!isForced && text === sentEnv) return
  sentEnv = text
  send($, b, line)
}

async function sendUsage($: EngineInterface) {
  const b = bar
  if (!b) return
  const usage = await attempt(() => $.session.usage())
  if (usage !== undefined) send($, b, { type: 'usage', usage })
}

/** Everything a child needs to draw, sent again to each new child. */
async function greet($: EngineInterface, b: Bar) {
  const hello: Record<string, unknown> = { type: 'hello', protocol: PROTOCOL, hangs }
  // Told of a version that cannot take over, an older binary would end for it again and again.
  if (failedFolder === undefined) hello.version = VERSION
  if (b.folder === undefined) hello.development = true
  send($, b, hello)
  if (site) send($, b, { type: 'site', columns: site.columns, maxRows: site.maxRows })
  await sendSession($, true)
  await sendEnv($, true)
  await sendUsage($)
  if (effort !== undefined) send($, b, { type: 'effort', level: effort })
  outputStyle = undefined
  sentEfforts = ''
  await sendSavedEfforts($)
  await readSettings($)
  // Each child starts its session's bar afresh, as at the session's start.
  forward($, 'SessionStart', {})
}

/**
 * Sends what each source of settings says of the effort, the one that goes first at the front. No
 * request has told the level at a session's start, and the bar works it out from these.
 */
async function sendSavedEfforts($: EngineInterface) {
  const b = bar
  if (!b || effort !== undefined) return
  const sources: Record<string, unknown>[] = []
  const all = await Promise.all(EFFORT_SOURCES.map(source => attempt(() => $.settings.read({ source }))))
  for (const [i, source] of EFFORT_SOURCES.entries()) {
    const settings = all[i] as
      | { effortLevel?: unknown; modelSettings?: Record<string, { effortLevel?: unknown } | null> | null }
      | undefined
    const models: Record<string, unknown> = {}
    for (const [model, own] of Object.entries(settings?.modelSettings ?? {})) {
      if (typeof own?.effortLevel === 'string') models[model] = own.effortLevel
    }
    const level = settings?.effortLevel
    if (typeof level === 'string' || Object.keys(models).length > 0) sources.push({ source, level, models })
  }
  const text = JSON.stringify(sources)
  if (bar !== b || text === sentEfforts) return
  sentEfforts = text
  send($, b, { type: 'savedEfforts', sources })
}

/**
 * What the bar takes from the settings: the output style, sent when it changed (null when they
 * name none), and the default permission mode, taken when it changed.
 */
async function readSettings($: EngineInterface) {
  const b = bar
  if (!b) return
  const settings = await attempt(() => $.settings.read())
  if (!settings) return
  const mode =(settings as { permissions?: { defaultMode?: unknown } }).permissions?.defaultMode
  const defaultMode = typeof mode === 'string' && mode !== '' ? mode : undefined
  if (defaultMode !== settingsMode) {
    settingsMode = defaultMode
    if (defaultMode !== undefined) permissionMode = defaultMode
  }
  const style = (settings as { outputStyle?: unknown }).outputStyle
  const name = typeof style === 'string' && style !== '' ? style : null
  if (bar !== b || name === outputStyle) return
  outputStyle = name
  send($, b, { type: 'outputStyle', name })
}

// ---- events ----------------------------------------------------------------------------------

type Ev = Record<string, unknown>

/**
 * An event in the shape of a Claude Code hook event. Sent and never awaited, so a hook that
 * forwards one goes on at once; with no child to take it, it is dropped.
 */
function forward($: EngineInterface, name: string, ev: Ev) {
  forwardTo($, bar, name, ev)
}

/** An event for the child `to` alone: dropped when there is none, or another child draws now. */
function forwardTo($: EngineInterface, to: Bar | undefined, name: string, ev: Ev) {
  // Every event carries the permission mode; the fold takes it from any of them.
  if (to && to === bar) send($, to, { type: 'event', name, ev: permissionMode ? { ...ev, permission_mode: permissionMode } : ev })
}

/**
 * A tool call's input cut down to the fields the fold reads: a write tool's input
 * carries the whole file body, which never goes to the child.
 */
function toolInput(e: Ev): Ev | undefined {
  switch (e.tool) {
    case 'TaskUpdate':
      return { taskId: e.taskId, status: e.status }
    case 'Agent':
      return { subagent_type: e.subagent_type, description: e.description }
    default:
      return typeof e.subject === 'string' && e.subject !== '' ? { subject: e.subject } : undefined
  }
}

/** The id a TaskCreate's result names, whichever spelling it has; undefined when it names none. */
function createdTaskId(result: unknown): string | undefined {
  const r = result as { task?: { id?: unknown }; taskId?: unknown; id?: unknown } | null | undefined
  const id = r?.task?.id ?? r?.taskId ?? r?.id
  return typeof id === 'string' || typeof id === 'number' ? String(id) : undefined
}

/**
 * What a finished tool call tells the bar. Only the child that
 * saw the call start hears its end: a child of another session, or one started since, never saw it.
 */
function afterTool($: EngineInterface, e: Ev, ev: Ev, origin: Bar | undefined, answer: { deny?: unknown; isError?: unknown; result?: unknown }) {
  // A refused permission comes back as the tool's error: both are a failed call to the bar.
  const isFailed = answer.deny !== undefined || answer.isError === true
  forwardTo($, origin, isFailed ? 'PostToolUseFailure' : 'PostToolUse', ev)
  if (isFailed) return
  if (e.tool === 'TaskCreate') {
    const id = createdTaskId(answer.result)
    // With no id the task list on disk still shows it.
    if (id !== undefined) forwardTo($, origin, 'TaskCreated', { task_id: id, task_subject: e.subject, agent_id: ev.agent_id })
  } else if (e.tool === 'TaskUpdate' && e.status === 'completed' && e.taskId !== undefined) {
    forwardTo($, origin, 'TaskCompleted', { task_id: String(e.taskId), agent_id: ev.agent_id })
  }
}

// ---- the child's life ------------------------------------------------------------------------

/** Starts a child unless one runs, one is starting, a restart waits, or nothing may start. */
function kick($: EngineInterface) {
  if (isOver) return
  if (timers.length === 0) {
    timers = [
      $.clock.every(1_000, () => background(liveness($))),
      $.clock.every(USAGE_MS, () => background(slowTick($))),
    ]
  }
  if (bar || isStarting || retry || latched !== undefined) return
  isStarting = true
  $.clock.after(0, () => background(start($)))
}

/**
 * Runs work no one waits on. Its failure is dropped: once the module unloads, the engine refuses
 * every call it makes, and a rejection nothing handles would be reported against the session.
 */
function background(work: Promise<unknown>) {
  work.catch(() => undefined)
}

/** Runs a mod hook's own side work so that nothing it throws reaches the call the hook watches. */
function quietly(work: () => void) {
  try {
    work()
  } catch {
    // The call goes on whatever the bar's side of it did.
  }
}

/** Starts again after a death or a failed start: never sooner than a second after the last start. */
function scheduleRestart($: EngineInterface, now: number) {
  if (retry || latched !== undefined || isOver) return
  const wait = Math.max(restartMs, lastStartAt + MIN_RESTART_MS - now)
  restartMs = Math.min(restartMs * 2, MAX_RESTART_MS)
  retry = $.clock.after(wait, () => {
    retry = undefined
    // A status line ask may have started a child meanwhile.
    if (bar || isStarting) return
    isStarting = true
    background(start($))
  })
}

async function start($: EngineInterface) {
  const now = await $.clock.now()
  // One child at a time: a second would be left running with its input open.
  if (isOver || latched !== undefined || bar) {
    isStarting = false
    return
  }
  if (now - lastStartAt < MIN_RESTART_MS) {
    isStarting = false
    scheduleRestart($, now)
    return
  }
  lastStartAt = now
  // Staleness counts from the last line any child of this load sent, so a child that dies at
  // every start never makes the last frame look live again.
  if (lastLineAt === 0) lastLineAt = now
  try {
    // Looked for at every start, so a version switch reaches a running session when its child ends.
    const found = await findBinary($, VERSION, failedFolder)
    if (isOver) return
    if (handoverFrom !== undefined && found.folder === handoverFrom) {
      await noHandover($)
      return
    }
    const isHandedOver = handoverFrom !== undefined
    if ('why' in found) {
      if (isHandedOver) handoverFailed($, found.folder, found.why)
      else await patchView($, () => ({ notice: found.why }))
      scheduleRestart($, now)
      return
    }
    let token: Child
    try {
      ;({ token } = await $.process.open({ argv: [found.path, 'bar'] }))
    } catch (err) {
      const remedy = found.folder === undefined ? 'build it again' : `run: ${await installCommand($, VERSION)}`
      const why = `claude-game-bar: the bar did not start (${message(err)}); ${remedy}`
      if (isHandedOver) handoverFailed($, found.folder, why)
      await patchView($, () => ({ notice: why }))
      scheduleRestart($, now)
      return
    }
    // Reading the binary took its time.
    const openedAt = await $.clock.now()
    // The session may have ended, or a mismatch latched, while the child was opening: it ends at
    // once instead of running on with no one to end it.
    if (isOver || latched !== undefined || bar) {
      void attempt(() => $.process.end({ token }))
      return
    }
    const b: Bar = {
      token,
      buf: '',
      bytes: new Uint8Array(0),
      greeting: 'waiting',
      chain: Promise.resolve(),
      toasts: new Set(),
      seq: 0,
      heardAt: openedAt,
      sessionId: undefined,
      folder: found.folder,
      isHandedOver,
    }
    bar = b
    void patchView($, () => ({ notice: null }))
    sentSession = ''
    sentEnv = ''
    background(readLoop($, b))
    await greet($, b)
  } finally {
    isStarting = false
  }
}

/** Lets go of a child: it is no longer the one drawn, and its toasts go. */
function retire($: EngineInterface, b: Bar) {
  if (bar === b) bar = undefined
  for (const key of b.toasts) $.ui.toast(undefined, { place: 'bar', key })
  b.toasts.clear()
  // What it said of the settings goes with it; the next child says it anew.
  newest = undefined
  void storeWindow($, newest)
  for (const one of [...asked.values()]) if (one.bar === b) one.answer({ text: NO_ANSWER })
}

/**
 * Ends the child of a session that is over, so it ends by itself, and starts the next one at
 * once. The old session's frame goes with it: the next child draws another session.
 */
function replace($: EngineInterface, b: Bar) {
  if (bar !== b) return
  hangs = 0
  retire($, b)
  void attempt(() => $.process.end({ token: b.token }))
  clearFrame($)
  kick($)
}

/** Drops the stored frame, again shortly after when the host refuses, unless a child drew since. */
function clearFrame($: EngineInterface) {
  $.state.set(FRAME, null).catch(() => {
    $.clock.after(FRAME_RETRY_MS, () => {
      if (!bar || bar.seq === 0) clearFrame($)
    })
  })
}

/** The session ended for good: its child ends and none starts again. */
function finish($: EngineInterface) {
  isOver = true
  retry?.cancel()
  retry = undefined
  for (const timer of timers) timer.cancel()
  timers = []
  const b = bar
  if (!b) return
  retire($, b)
  void attempt(() => $.process.end({ token: b.token }))
}

async function readLoop($: EngineInterface, b: Bar) {
  for (;;) {
    let piece: Awaited<ReturnType<EngineInterface['process']['read']>>
    try {
      piece = await $.process.read({ token: b.token })
    } catch {
      break
    }
    if ('exit' in piece) break
    if (piece.stream !== 'stdout') continue
    // Text and raw pieces go through the same bytes, so a character split over raw pieces comes
    // out whole and in its place whatever piece ends its line.
    const bytes = 'text' in piece ? new TextEncoder().encode(piece.text) : Uint8Array.from(atob(piece.base64), c => c.charCodeAt(0))
    b.buf += decodeLines(b, bytes)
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

/**
 * The text of a piece of raw output, up to its last line break. The bytes after it wait for the
 * next piece: a character two pieces split is decoded whole, since a line break is never inside one.
 */
function decodeLines(b: Bar, piece: Uint8Array): string {
  const bytes = new Uint8Array(b.bytes.length + piece.length)
  bytes.set(b.bytes)
  bytes.set(piece, b.bytes.length)
  const end = bytes.lastIndexOf(0x0a) + 1
  b.bytes = bytes.slice(end)
  if (b.bytes.length > MAX_LINE) b.bytes = new Uint8Array(0)
  return new TextDecoder().decode(bytes.subarray(0, end))
}

async function onExit($: EngineInterface, b: Bar) {
  await attempt(() => $.process.close({ token: b.token }))
  if (await giveUp($, b)) scheduleRestart($, await $.clock.now())
}

/**
 * Lets go of a child that ended or hangs, unless that is done already. One that never said hello did
 * not take over.
 */
async function giveUp($: EngineInterface, b: Bar): Promise<boolean> {
  const isSilent = () => b.isHandedOver && b.greeting === 'waiting'
  const remedy = isSilent() ? await installCommand($, VERSION) : ''
  if (bar !== b) return false
  if (isSilent()) handoverFailed($, b.folder, `${HANDOVER_FAILED}; run: ${remedy}`)
  retire($, b)
  return true
}

/** A handover that leads nowhere is held until the module reloads. */
async function noHandover($: EngineInterface) {
  const notice = `${NO_HANDOVER}; run: ${await installCommand($, VERSION)}`
  latched = notice
  await patchView($, () => ({ notice, link: 'live' }))
}

/**
 * The version in `folder` did not take over. It gets one more try; after that the one before it draws
 * again, and the user is told why.
 */
function handoverFailed($: EngineInterface, folder: string | undefined, why: string) {
  handoverFailures += 1
  if (handoverFailures < 2) return
  failedFolder = folder
  handoverFrom = undefined
  $.ui.toast(why, { place: 'bar', key: 'handover', timeoutMs: WARNING_MS })
}

type Line = { type?: unknown; [k: string]: unknown }

/** The line's object; an empty one for a line that holds none. */
function parseLine(text: string): Line {
  try {
    const line: unknown = JSON.parse(text)
    return typeof line === 'object' && line !== null ? (line as Line) : {}
  } catch {
    return {}
  }
}

/** Takes no frame from this child, and holds the notice until the module reloads. */
async function refuse($: EngineInterface, b: Bar, notice: string) {
  b.greeting = 'refused'
  latched = notice
  await patchView($, () => ({ notice, link: 'live' }))
}

async function onLine($: EngineInterface, b: Bar, text: string) {
  if (bar !== b || text.trim() === '') return
  const line = parseLine(text)
  const now = await $.clock.now()
  // A new session may have replaced the child meanwhile: what it said no longer counts.
  if (bar !== b) return
  // A binary of another protocol may still name the one to hand over to, whatever it says first.
  if (b.greeting === 'waiting' && line.type !== 'hello') await refuse($, b, NO_HELLO)
  // A refused child draws nothing and may still name the binary to hand over to: it is not closed.
  if (b.greeting === 'spoken' && line.type === 'keepalive' && typeof line.stuck_ms === 'number' && line.stuck_ms > SILENT_MS) {
    // As silent as if its last line had come when the render began. It is closed now, not at the
    // next tick: a frame in between would hide that the render hung. After a tick that is late,
    // the mod and the process may both have been held, so the next keepalive decides.
    lastLineAt = now - line.stuck_ms
    b.heardAt = now
    if (now - lastTickAt <= LATE_TICK_MS) {
      hangs += 1
      await closeSilent($, b, now)
    }
    return
  }
  lastLineAt = now
  b.heardAt = now
  switch (line.type) {
    case 'hello':
      if (b.greeting !== 'waiting') break
      if (line.protocol !== PROTOCOL) {
        await refuse($, b, `claude-game-bar: the bar's mod speaks protocol ${PROTOCOL} and its binary ${String(line.protocol)}; update both`)
        return
      }
      b.greeting = 'spoken'
      // It took over: what a later one of its version does is no matter of the handover.
      if (b.isHandedOver) handoverFrom = undefined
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
    case 'error':
      // A render that failed keeps the last frame drawn and says why, once per text.
      if (typeof line.text === 'string') raiseWarning($, b, line.text)
      break
    case 'restart':
      await onRestart($, b)
      return
    case 'chosen':
      // Another skin is drawn now, or the same one starts anew and gets another try.
      hangs = 0
      break
    case 'reply':
      if (typeof line.id === 'number' && typeof line.text === 'string') {
        asked.get(line.id)?.answer({ text: line.text, hasWindow: line.hasWindow === true })
      }
      break
    case 'window':
      if (b.greeting !== 'spoken') break
      newest = line.window as GameBarWindow
      await storeWindow($, newest)
      break
    case 'result':
      // Not on the bar's one line, which would cut off what to write next.
      if (typeof line.text === 'string') $.ui.toast(line.text, { timeoutMs: RESULT_MS })
      break
  }
  await patchView($, () => ({ link: 'live' }))
}

/**
 * The child found the version the mod wants and ends; that one starts next, even after a protocol
 * mismatch, since it speaks the mod's protocol. The mod finds it for itself, among its own
 * installed versions, whatever path the child names. A handover that leads back to the same folder
 * would start a loop: it is not followed, and a notice holds until the module reloads. A development
 * build hands over to nothing.
 */
async function onRestart($: EngineInterface, b: Bar) {
  if (b.folder === undefined) {
    await noHandover($)
    return
  }
  handoverFrom = b.folder
  handoverFailures = 0
  latched = undefined
}

async function onFrame($: EngineInterface, b: Bar, line: Line) {
  const { text, columns, rows } = line
  if (typeof text !== 'string' || typeof columns !== 'number' || typeof rows !== 'number') return
  restartMs = MIN_RESTART_MS
  b.seq += 1
  const frame: GameBarFrame = { load: LOAD, seq: b.seq, text: text.replace(/\r?\n$/, ''), columns, rows }
  await storeFrame($, b, frame)
  await patchView($, () => ({ link: 'live', notice: null }))
}

/**
 * Stores a frame. The host refuses a write while a render hook draws, so a refused frame is
 * stored again shortly after, as long as it is still its child's newest.
 */
async function storeFrame($: EngineInterface, b: Bar, frame: GameBarFrame) {
  try {
    await $.state.set(FRAME, frame)
  } catch {
    $.clock.after(FRAME_RETRY_MS, () => {
      if (bar === b && b.seq === frame.seq) void storeFrame($, b, frame)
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

/** A child's warning, once per text for this child, as a keyed toast on the bar. */
function raiseWarning($: EngineInterface, b: Bar, text: string) {
  const key = warningKey(text)
  if (b.toasts.has(key)) return
  b.toasts.add(key)
  $.ui.toast(text, { place: 'bar', key, timeoutMs: WARNING_MS })
}

/** Closes a child that hangs, its whole tree, and starts another after the backoff. */
async function closeSilent($: EngineInterface, b: Bar, now: number) {
  if (!(await giveUp($, b))) return
  await attempt(() => $.process.close({ token: b.token }))
  scheduleRestart($, now)
}

async function liveness($: EngineInterface) {
  const now = await $.clock.now()
  // A tick that comes late means the mod itself was held (a suspend, a busy host): the silence
  // it sees is its own, so each child's count starts over instead of a healthy one being closed.
  const isLate = now - lastTickAt > LATE_TICK_MS
  lastTickAt = now
  const b = bar
  if (b && isLate) b.heardAt = now
  // Not even a keepalive.
  if (b && now - b.heardAt >= SILENT_MS) await closeSilent($, b, now)
  const quiet = now - lastLineAt
  const link: GameBarLink = quiet >= LOST_MS ? 'lost' : quiet >= FAINT_MS ? 'faint' : 'live'
  // The host may have refused to store a latched notice while a render hook drew: stored again.
  await patchView($, () => (latched === undefined ? { link } : { link, notice: latched }))
  await checkSession($)
}

async function slowTick($: EngineInterface) {
  await sendUsage($)
  await sendSession($)
  await sendEnv($)
  await sendSavedEfforts($)
  await readSettings($)
}

// ---- the command -----------------------------------------------------------------------------

/** What the bar answers to `/game-bar <args>`, or why it does not. */
async function ask($: EngineInterface, args: string): Promise<Answer> {
  const b = bar
  if (!b || b.greeting === 'refused') return { text: latched ?? (await readView($)).notice ?? NO_BAR }
  const id = (lastAsked += 1)
  return new Promise(resolve => {
    const late = $.clock.after(REPLY_MS, () => answer({ text: NO_ANSWER }))
    const answer = (said: Answer) => {
      late.cancel()
      asked.delete(id)
      resolve(said)
    }
    asked.set(id, { bar: b, answer })
    send($, b, { type: 'command', id, args })
  })
}

// ---- the settings window ---------------------------------------------------------------------

/** Stores what the window shows; one the host refuses is stored again while it is the newest. */
async function storeWindow($: EngineInterface, window: GameBarWindow | undefined) {
  try {
    await $.state.set(WINDOW, window ? { load: LOAD, window } : null)
  } catch {
    $.clock.after(FRAME_RETRY_MS, () => {
      if (newest === window) void storeWindow($, window)
    })
  }
}

/** Answers a command: in the window when it shows the same and there is room, else as text. */
async function run($: EngineInterface, args: string, isFullscreen: boolean): Promise<string> {
  const { text, hasWindow } = await ask($, args)
  // Outside fullscreen no click reaches a window, so the text with its commands says more.
  if (!hasWindow || !isFullscreen) return text
  const opened = await attempt(() => $.ui.open({ id: PANE, title: 'GameBar' }))
  if (opened?.isPlaced) return IS_OPEN
  await attempt(() => $.ui.close({ id: PANE }))
  return text
}

/** A press in the window: the bar says by itself what it shows then, but not why nothing changed. */
async function press($: EngineInterface, command: string) {
  const { text, hasWindow } = await ask($, command)
  if (!hasWindow) $.ui.toast(text, { timeoutMs: RESULT_MS })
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
      if (bar) send($, bar, { type: 'site', columns, maxRows })
    }
    kick($)
    const view = await readView($)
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

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e, next) => {
    if (e.surface !== 'terminal') return next(e)
    const { Box, Text, Button, Input } = $.ui.resolve(e)
    const { value } = await $.state.get(WINDOW)
    if (!value || value.load !== LOAD) return h(Text, null, NO_WINDOW) as RenderElement
    const { tab, tabs, notes, rows } = value.window
    const button = (key: string, command: string, ...label: (string | RenderElement)[]) =>
      h(Button, { key, plain: true, onPress: () => press($, command) }, ...label) as RenderElement
    // As the host draws the titles of its panes: the one that is shown inverted, the one under the
    // pointer inverted in grey, a space between them. The one that is shown is no button, which the
    // host would invert once more under the pointer. It inverts the others there by itself, so only
    // the colour is ours, by the Box: a Text in a button lights no hover.
    const titles = tabs.map(t => {
      const key = `tab-${t.name}`
      const label = ` ${t.title} `
      if (t.name === tab) return h(Text, { color: 'text', inverse: true }, label)
      const onPress = () => press($, t.command)
      return h(Box, { key: `${key}-box` }, h(Button, { key, plain: true, label, hover: { color: 'inactive' }, onPress }))
    })
    const width = Math.max(0, ...rows.map(r => r.name.length))
    const colour = (hex: string | null) => (hex === null ? undefined : `#${hex}`)
    const run = ([text, color, background]: GameBarRun) =>
      h(Text, { color: colour(color), backgroundColor: colour(background) }, text)
    const lines = rows.map(r => {
      if (r.isChosen !== undefined) {
        // By its command: two sources may have a skin of one name.
        const choose = button(r.command, r.command, `(${r.isChosen ? '•' : ' '}) ${r.name}`)
        const sample = h(Box, { flexGrow: 1 }, h(Text, { dimColor: true, wrap: 'truncate-end' }, `  ${r.sample}`))
        const actions = (r.actions ?? []).map(a => button(a.command, a.command, a.label))
        const preview = (r.preview ?? []).map(line => h(Text, { wrap: 'truncate-end' }, ...line.map(run)))
        return h(
          Box,
          { flexDirection: 'column', marginBottom: 1 },
          h(Box, { flexDirection: 'row' }, choose, sample, ...actions),
          // Below the name, so that the buttons before the names stand out.
          h(Box, { key: `${r.command}-preview`, flexDirection: 'column', marginLeft: 4 }, ...preview),
        )
      }
      const key = `${tab}-${r.name}`
      const name = r.name.padEnd(width)
      if (r.value === undefined) {
        const label = r.isOn === undefined ? h(Text, null, name) : button(key, r.command, `[${r.isOn ? 'x' : ' '}] ${name}`)
        return h(Box, { flexDirection: 'row' }, label, h(Text, null, `  ${r.sample}`))
      }
      // Quotes make an empty text a value of its own.
      const onSubmit = (text: string) => press($, `${r.command} ${text.trim() === '' ? '""' : text}`)
      return h(
        Box,
        { flexDirection: 'column' },
        // By its command, which names the skin: what is half written for one is not another's.
        h(Input, { key: r.command, label: `${name} `, value: r.value, submitLabel: 'set', onSubmit }),
        h(Text, { dimColor: true }, `  ${r.sample}`),
      )
    })
    return h(
      Box,
      { flexDirection: 'column' },
      h(Box, { flexDirection: 'row', gap: 1 }, ...titles),
      ...notes.flatMap(note => [h(Text, null, ' '), h(Text, { dimColor: true }, note)]),
      h(Text, null, ' '),
      ...lines,
    ) as RenderElement
  })

  on('session.start', async ($, e, next) => {
    // Without the command the bar still draws.
    await attempt(() =>
      $.command.register({
        name: 'game-bar',
        description: "The bar's settings and its skins",
        argumentHint: 'settings, skin list|use|next|delete|add|remove|update|pin|unpin|params|set|forget|dev|debug',
        immediate: true,
      }),
    )
    return next(e)
  })

  // The answer holds texts of downloaded skins, so it is for the person alone, not for the model.
  on('command.run', { command: 'game-bar' }, async ($, e) => ({
    text: await run($, e.args, e.presentation.isFullscreen),
    isTextDisplayOnly: true as const,
  }))

  on('session.measure', ($, e, next) => {
    background(sendUsage($))
    return next(e)
  })

  on('session.end', async ($, e, next) => {
    const result = await next(e)
    if (FINAL_ENDS.has(e.reason)) {
      finish($)
    } else {
      // A /clear or a resume, or an end this mod does not know: the process may go on under
      // another id, which `$.session.id()` gives once it is there.
      $.clock.after(0, () => background(checkSession($)))
      $.clock.after(1_000, () => background(checkSession($)))
    }
    return result
  })

  // The bar's events come from the mod's own events, never from classic hooks: an organization's
  // required plugin can keep every classic hook from a user's mod. Each hook calls `next` once
  // and returns what it answered untouched.
  on('tool.call', ($, e, next) => {
    let ev: Ev | undefined
    const origin = bar
    quietly(() => {
      ev = { tool_name: e.tool, tool_input: toolInput(e as Ev), agent_id: e.agentId }
      forward($, 'PreToolUse', ev)
    })
    const answered = next(e)
    answered.then(
      answer => quietly(() => ev && afterTool($, e as Ev, ev, origin, answer)),
      () => undefined,
    )
    return answered
  })

  on('agent.spawn', ($, e, next) => {
    quietly(() => {
      if (typeof e.permissionMode === 'string' && e.permissionMode !== '') permissionMode = e.permissionMode
    })
    const answered = next(e)
    answered.then(
      answer =>
        quietly(() => {
          const id = (answer as { agentId?: unknown }).agentId
          if (typeof id === 'string' && id !== '') forward($, 'SubagentStart', { agent_id: id, agent_type: e.subagentType })
        }),
      () => undefined,
    )
    return answered
  })

  on('turn.complete', ($, e, next) => {
    quietly(() => {
      if (e.agentId) forward($, 'SubagentStop', { agent_id: e.agentId })
      else if (e.reason === 'error') forward($, 'StopFailure', {})
      // An interrupted turn sends no Stop, as Claude Code runs no Stop hook for one.
      else if (e.reason !== 'aborted') forward($, 'Stop', {})
    })
    return next(e)
  })

  on('turn.step', async function* ($, e, next) {
    quietly(() => {
      if (!e.agentId && typeof e.effort === 'string' && e.effort !== effort) {
        effort = e.effort
        if (bar) send($, bar, { type: 'effort', level: e.effort })
      }
    })
    return yield* next(e)
  })
}
