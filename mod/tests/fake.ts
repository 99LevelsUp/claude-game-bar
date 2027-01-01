// A fake host for the shim's tests: settings, the bar's child on `$.process`, the session's
// nouns, toasts, and what the status line was finally handed. Every hook here sits beneath the
// plugin, so it answers as the engine would.
import { mock } from 'claude-code/testing'
import type { Child, CommandRunResult, On } from 'claude-code'

export const PLUGIN = 'game-bar'
export const INSTALL = '/opt/gamebar'

/** A version as `install` places it: the binary and its manifest in a folder named for both. */
export type Placed = { folder: string; path: string; binary: Uint8Array; manifest: Record<string, string> }

export async function release(version = '4.0.0-beta.5', body = 'the bar', target = 'x86_64-unknown-linux-musl'): Promise<Placed> {
  const binary = new TextEncoder().encode(body)
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', binary))
  const sha256 = Array.from(digest, b => b.toString(16).padStart(2, '0')).join('')
  const folder = `${version}-${sha256.slice(0, 10)}`
  const manifest = { version, target, sha256, signature: '0'.repeat(128) }
  return { folder, path: `${INSTALL}/bin/${folder}/claude-game-bar`, binary, manifest }
}

/** The version the mod wants. */
export const WANTED = await release()
export const BRIDGE = WANTED.path

export const statusLine = (columns = 116, maxRows = 5) =>
  ({
    plugin: PLUGIN,
    surface: 'terminal',
    component: 'StatusLine',
    props: { text: null, isManaged: false, isWorking: false, maxRows, columns },
  }) as const

type Piece = { text: string } | { base64: string } | { exit: number }

/** One child the shim opened. */
export class FakeChild {
  readonly sent: Record<string, unknown>[] = []
  readonly argv: string[]
  /** The shim closed it: its tree is gone. */
  isClosed = false
  /** The shim ended its input: the bar ends by itself, as the real one does. */
  isEnded = false
  private hasExited = false
  private queue: Piece[] = []
  private wake: (() => void) | undefined

  constructor(argv: readonly string[]) {
    this.argv = [...argv]
  }

  /** Writes one line to the shim. */
  say(line: Record<string, unknown>) {
    this.push({ text: `${JSON.stringify(line)}\n` })
  }

  /** Writes raw text to the shim. */
  write(text: string) {
    this.push({ text })
  }

  /** Writes raw bytes to the shim, as the engine hands over output that is no whole UTF-8. */
  writeBytes(bytes: Uint8Array) {
    this.push({ base64: btoa(String.fromCharCode(...bytes)) })
  }

  hello(protocol = 1) {
    this.say({ type: 'hello', protocol, version: '4.0.0' })
  }

  /** A frame line as the bar sends it. */
  frame(text: string, columns: number, rows: number) {
    this.say({ type: 'frame', text, columns, rows })
  }

  exit(code = 1) {
    if (this.hasExited) return
    this.hasExited = true
    this.push({ exit: code })
  }

  sentTypes(): unknown[] {
    return this.sent.map(l => l.type)
  }

  async next(): Promise<Piece> {
    while (this.queue.length === 0) await new Promise<void>(resolve => (this.wake = resolve))
    return this.queue.shift()!
  }

  private push(piece: Piece) {
    this.queue.push(piece)
    const wake = this.wake
    this.wake = undefined
    wake?.()
  }
}

export type Host = ReturnType<typeof fakeHost>

/**
 * Installs the fake host on the test's `on`, with `installed` placed, the first one as the current
 * version. `settings` is what the user's settings hold and may be changed between reads; `refuse`
 * makes `$.process.open` refuse.
 */
export function fakeHost(on: On, init: { installed?: Placed[]; statusLine?: unknown; refuse?: string } = {}) {
  // The mock clock answers `$.clock.now`, and an event takes one hook: the gate goes around it.
  const gated = ((event: string, hook: (...args: unknown[]) => unknown) =>
    (on as (event: string, hook: unknown) => unknown)(
      event,
      event !== 'clock.now'
        ? hook
        : async (...args: unknown[]) => {
            const gate = host.nowGate
            host.nowGate = undefined
            if (gate) await gate
            return hook(...args)
          },
    )) as unknown as On
  const clock = mock.clock(gated, { now: 1_000_000 })
  mock.env(on, { GAMEBAR_SKIN: 'doom' })
  const settings: Record<string, unknown> = { pluginConfigs: { [PLUGIN]: { options: { installDir: INSTALL } } } }
  const installed = init.installed ?? [WANTED]
  const files = new Map<string, Uint8Array>()
  const write = (path: string, data: unknown) =>
    files.set(path, data instanceof Uint8Array ? data : new TextEncoder().encode(JSON.stringify(data)))
  // The engine spells a path as its own system does.
  const plain = (path: string) => path.replace(/^[A-Za-z]:/, '').replaceAll('\\', '/')
  const place = (placed: Placed) => {
    write(placed.path, placed.binary)
    write(`${INSTALL}/bin/${placed.folder}/release.json`, placed.manifest)
  }
  const setCurrent = (current: Placed, previous?: Placed) =>
    write(`${INSTALL}/install.json`, { current: current.folder, previous: previous?.folder ?? null })
  installed.forEach(place)
  if (installed[0]) setCurrent(installed[0], installed[1])
  if (init.statusLine !== undefined) settings.statusLine = init.statusLine
  const children: FakeChild[] = []
  const toasts: { text: string | undefined; key: string | undefined }[] = []
  const registered: { name: string; immediate?: true }[] = []
  const host = {
    panes: new Set<string>(),
    titles: new Map<string, string | undefined>(),
    hasRoom: true,
    clock,
    /** The commands the plugin registered. */
    registered,
    settings,
    /** What the other sources of settings hold. */
    sources: {} as Record<string, Record<string, unknown>>,
    files,
    /** The paths that are links. */
    links: new Set<string>(),
    /** The paths that cannot be read now. */
    locked: new Set<string>(),
    /** How many bytes of binaries were read. */
    bytesRead: 0,
    place,
    setCurrent,
    children,
    toasts,
    refuse: init.refuse,
    sessionId: 'session-1',
    platform: 'linux',
    /** While set, `$.process.send` answers only once it settles: a child that reads slowly. */
    sendGate: undefined as Promise<void> | undefined,
    /** While set, `$.process.open` answers only once it settles: a child slow to start. */
    openGate: undefined as Promise<void> | undefined,
    /** While set, `$.process.close` answers only once it settles: a close that takes its time. */
    closeGate: undefined as Promise<void> | undefined,
    /** Once set, the next `$.clock.now` alone answers only once it settles. */
    nowGate: undefined as Promise<void> | undefined,
    /** What the status line was last handed by the plugin; `undefined` when it drew a tree. */
    handed: undefined as string | null | undefined,
    child(i = children.length - 1): FakeChild {
      const c = children[i]
      if (!c) throw new Error(`no child ${i}; ${children.length} opened`)
      return c
    },
  }
  // The engine hands the plugin a token of its own for the one a hook answered: map each new
  // token to the oldest child not yet seen (the shim holds one bridge at a time).
  const byToken = new Map<string, FakeChild>()
  const childOf = (token: unknown) => {
    const key = String(token)
    let c = byToken.get(key)
    if (!c) {
      const seen = new Set(byToken.values())
      c = children.find(x => !seen.has(x))
      if (c) byToken.set(key, c)
    }
    return c
  }

  on('session.start', ($, e) => ({ cwd: e.cwd }))
  on('session.end', ($, e) => ({ sessionId: e.sessionId }) as never)
  on('session.measure', ($, e) => ({ changed: e.changed }) as never)
  on('settings.read', ($, e) => {
    const { source } = e as { source?: string }
    const all = Object.assign({}, settings, ...Object.values(host.sources)) as Record<string, unknown>
    return { value: source === undefined ? all : source === 'user' ? { ...settings } : (host.sources[source] ?? {}) } as never
  })
  on('fs.list', ($, e) => {
    const entries = new Map<string, { name: string; kind: string; size: number; mtimeMs: number; isLink: boolean }>()
    const dir = plain(e.path)
    for (const [path, bytes] of files) {
      if (!path.startsWith(`${dir}/`)) continue
      const [name = '', ...rest] = path.slice(dir.length + 1).split('/')
      const isLink = host.links.has(`${dir}/${name}`)
      const isFile = rest.length === 0 && !isLink
      entries.set(name, { name, kind: isLink ? 'other' : isFile ? 'file' : 'dir', size: isFile ? bytes.length : 0, mtimeMs: 0, isLink })
    }
    const byName = [...entries.values()].sort((a, b) => (a.name < b.name ? -1 : 1))
    return (byName.length === 0 ? { deny: 'ENOENT' } : { value: byName }) as never
  })
  on('fs.read', ($, e) => {
    const bytes = files.get(plain(e.path))
    if (!bytes) return { deny: 'ENOENT' } as never
    if (host.locked.has(plain(e.path))) return { deny: 'EBUSY' } as never
    const start = e.offset ?? 0
    const piece = bytes.slice(start, start + (e.length ?? bytes.length))
    if (e.as === 'bytes' && piece.length > 4 << 20) return { deny: 'EFBIG' } as never
    if (e.as !== 'bytes') return { value: new TextDecoder().decode(piece) } as never
    host.bytesRead += piece.length
    return { value: { base64: (piece as Uint8Array & { toBase64(): string }).toBase64() } } as never
  })
  on('process.open', async ($, e) => {
    if (host.openGate) await host.openGate
    if (host.refuse !== undefined) return { deny: host.refuse } as never
    children.push(new FakeChild(e.argv))
    return { value: { token: `c${children.length - 1}` as Child, pid: 4000 + children.length } } as never
  })
  on('process.send', async ($, e) => {
    if (host.sendGate) await host.sendGate
    const c = childOf(e.token)
    for (const line of e.text.split('\n').filter(Boolean)) c?.sent.push(JSON.parse(line) as Record<string, unknown>)
    return { value: undefined } as never
  })
  on('process.read', async ($, e) => {
    const c = childOf(e.token)
    if (!c) return { value: { exit: { code: 1, signal: null } } } as never
    const piece = await c.next()
    if ('exit' in piece) return { value: { exit: { code: piece.exit, signal: null } } } as never
    return { value: { stream: 'stdout', ...piece } } as never
  })
  on('process.end', ($, e) => {
    const c = childOf(e.token)
    if (c) {
      c.isEnded = true
      c.exit(0)
    }
    return { value: undefined } as never
  })
  on('process.close', async ($, e) => {
    const c = childOf(e.token)
    if (c) {
      c.isClosed = true
      c.exit(137)
    }
    if (host.closeGate) await host.closeGate
    return { value: undefined } as never
  })
  on('ui.toast', ($, e) => {
    toasts.push({ text: e.text, key: e.key })
    return { value: undefined } as never
  })
  on('ui.open', ($, e) => {
    host.panes.add(e.id)
    host.titles.set(e.id, e.title)
    return { value: host.hasRoom ? { isPlaced: true } : { isPlaced: false, reason: 'narrow' } } as never
  })
  on('ui.close', ($, e) => {
    host.panes.delete(e.id)
    return { value: undefined } as never
  })
  on('command.register', ($, e) => {
    registered.push({ name: e.name, immediate: e.immediate })
    return { value: { command: e.name } } as never
  })
  on('session.id', () => ({ value: host.sessionId }) as never)
  on('session.cwd', () => ({ value: '/w/p' }) as never)
  on('session.model', () => ({ value: 'Opus 5.5' }) as never)
  on('session.repo', () => ({ value: null }) as never)
  on('session.info', () => ({ value: { transcriptPath: '/t.jsonl', platform: host.platform } }) as never)
  on('session.usage', () => ({ value: { context: { window: 1_000_000 }, rateLimits: [] } }) as never)
  on('ui.render', { component: 'StatusLine' }, ($, e, next) => {
    host.handed = e.props.text
    return next(e)
  })
  return host
}

const NOT_HANDED = Symbol('not handed')

/** What the status line answers now: the text handed to the engine, or `{ empty: true }`. */
export async function answer(
  host: Host,
  ui: { redraw: (props?: never) => Promise<void>; drawn: () => Promise<unknown> },
  props?: { columns: number; maxRows: number },
): Promise<{ text: string | null } | { empty: true }> {
  await host.clock.settle()
  ;(host as { handed: unknown }).handed = NOT_HANDED
  await ui.redraw(
    (props ? { text: null, isManaged: false, isWorking: false, ...props } : undefined) as never,
  )
  await host.clock.settle()
  if ((host as { handed: unknown }).handed !== NOT_HANDED) return { text: host.handed ?? null }
  const drawn = (await ui.drawn()) as { type?: string; children?: unknown[] }
  if (drawn.type === 'Box' && (drawn.children ?? []).length === 0) return { empty: true }
  throw new Error(`the status line drew neither text nor an empty Box: ${JSON.stringify(drawn)}`)
}

/** Lets the shim take in what the fake child wrote. */
export async function settle(host: Host) {
  for (let i = 0; i < 5; i++) await host.clock.settle()
}

/** Lets `seconds` pass, a multiple of 4, while the child says often enough that it is alive. */
export async function passAlive(host: Host, seconds: number) {
  for (let passed = 0; passed < seconds; passed += 4) {
    await host.clock.advance(4_000)
    host.child().say({ type: 'keepalive' })
    await settle(host)
  }
}

/** Waits, half a second at a time, until a child runs that the shim has not closed or ended. */
export async function liveChild(host: Host, withinMs = 60_000): Promise<FakeChild> {
  for (let t = 0; t <= withinMs; t += 500) {
    const c = host.children.at(-1)
    if (c && !c.isClosed && !c.isEnded) return c
    await host.clock.advance(500)
    await settle(host)
  }
  throw new Error(`no live child within ${withinMs} ms`)
}

/** Runs `/game-bar <args>` as the person would. */
export const run = (
  $: { command: { run: (input: never) => Promise<CommandRunResult> } },
  args: string,
  isFullscreen = false,
) =>
  $.command.run({
    command: 'game-bar',
    args,
    origin: { kind: 'composer' },
    presentation: { isFullscreen, columns: 116 },
  } as never)

/** The child once it said hello and drew. */
export async function greeted(host: Host): Promise<FakeChild> {
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame('bar', 116, 1)
  await settle(host)
  return child
}
