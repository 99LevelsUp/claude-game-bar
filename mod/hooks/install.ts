// Which binary the mod starts, and whether it is the one that was installed. The install directory
// holds a folder for each version, with the binary and its signed manifest. `claude-game-bar install`
// checks the signature before it places a version; this side cannot check one, so it compares the
// binary's SHA-256 with the manifest every time before it starts it.
import type { EngineInterface, SettingsSource } from 'claude-code'

const PLUGIN = 'game-bar'
const MANIFEST = 'release.json'
const RECORD = 'install.json'
const MOST_TEXT = 64 << 10
const MOST_BINARY = 256 << 20
/** A read answers at most 4 MiB. */
const PIECE = 3 << 20

async function isWindows($: EngineInterface): Promise<boolean> {
  return (await $.session.info()).platform === 'windows'
}

/** What installs the binary of `version` here, for the user to run. */
export async function installCommand($: EngineInterface, version: string): Promise<string> {
  const from = `https://github.com/99LevelsUp/claude-game-bar/releases/download/v${version}`
  return (await isWindows($)) ? `irm ${from}/install.ps1 | iex` : `curl -fsSL ${from}/install.sh | sh`
}

/**
 * Where the options are read, the first that names one. Never the settings of a project: a
 * repository could name a program of its own there.
 */
const SOURCES: readonly SettingsSource[] = ['policy', 'flag', 'user']

export type Binary = {
  path: string
  /** Its version folder; none for a build that the development option names. */
  folder?: string
}

/** Why no binary is started, and the folder of the one that is refused. */
export type Refusal = { why: string; folder?: string }

/** The engine has it, its type library does not yet. */
const fromBase64 = (text: string) =>
  (Uint8Array as unknown as { fromBase64(text: string): Uint8Array }).fromBase64(text)

type Entry = Awaited<ReturnType<EngineInterface['fs']['list']>>[number]

/** What is said of a binary with another hash, or of another size. */
const DIFFERENT = 'it is not the binary that its manifest names'

/** The binary with another hash that was refused last: it is not read again before it changes. */
let refused: { stamp: string; refusal: Refusal } | undefined

/** Whether `path` is the same wherever the session is. On Windows `/x` depends on the drive. */
const isAbsolute = (path: string, onWindows: boolean) => (onWindows ? /^[A-Za-z]:[\\/]/ : /^\/(?!\/)/).test(path)

/** The version of a folder named `<version>-<10 hex digits>`; undefined for any other name. */
function versionOf(folder: string): string | undefined {
  return /^(.+)-[0-9a-f]{10}$/.exec(folder)?.[1]
}

/** The two options that name a path, from the plugin's entry in each source's `pluginConfigs`. */
async function readOptions($: EngineInterface): Promise<{ installDir?: string; developmentBinary?: string }> {
  const found: { installDir?: string; developmentBinary?: string } = {}
  const onWindows = await isWindows($)
  for (const source of SOURCES) {
    const settings = await $.settings.read({ source }).catch(() => undefined)
    const configs = settings?.pluginConfigs as Record<string, { options?: Record<string, unknown> } | undefined> | undefined
    if (!configs || typeof configs !== 'object') continue
    const names = Object.keys(configs).filter(k => k.startsWith(`${PLUGIN}@`) && k !== `${PLUGIN}@inline`).sort()
    for (const name of [PLUGIN, `${PLUGIN}@inline`, ...names]) {
      for (const key of ['installDir', 'developmentBinary'] as const) {
        const path = configs[name]?.options?.[key]
        if (typeof path === 'string' && isAbsolute(path.trim(), onWindows)) found[key] ??= path.trim()
      }
    }
  }
  return found
}

async function readJson($: EngineInterface, path: string): Promise<Record<string, unknown>> {
  try {
    const value: unknown = JSON.parse(await $.fs.read(path, { length: MOST_TEXT }))
    return typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : {}
  } catch {
    return {}
  }
}

/** The SHA-256 of a file's first `size` bytes, in hexadecimal digits; undefined when it has fewer. */
async function sha256($: EngineInterface, path: string, size: number): Promise<string | undefined> {
  const bytes = new Uint8Array(size)
  for (let at = 0; at < size; ) {
    const { base64 } = await $.fs.read(path, { as: 'bytes', offset: at, length: Math.min(PIECE, size - at) })
    const piece = fromBase64(base64)
    if (piece.length === 0 || piece.length > size - at) return undefined
    bytes.set(piece, at)
    at += piece.length
  }
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
  return Array.from(digest, b => b.toString(16).padStart(2, '0')).join('')
}

/** What is wrong with the binary `exe` among the `files` of `folder`; undefined when it is the installed one. */
async function flaw($: EngineInterface, folder: string, at: string, files: Entry[], exe: Entry): Promise<string | undefined> {
  const manifest = files.some(e => e.name === MANIFEST) ? await readJson($, at + MANIFEST) : {}
  const { version, target, sha256: hash } = manifest
  if (typeof version !== 'string' || typeof target !== 'string' || typeof hash !== 'string') return 'its manifest cannot be read'
  if (folder !== `${version}-${hash.slice(0, 10)}`) return 'its manifest is that of another version'
  if ((await isWindows($)) !== target.includes('-windows-')) return `it is for ${target}`
  if (exe.size > MOST_BINARY || (await sha256($, at + exe.name, exe.size)) !== hash) return DIFFERENT
  return undefined
}

/**
 * The binary to start: the one that the development option names, else the installed one of `version`,
 * else the one that is current or was before it. `but` names a folder that is left out. It is
 * compared with its manifest now; one that differs is refused, and no other one takes its place.
 */
export async function findBinary($: EngineInterface, version: string, but?: string): Promise<Binary | Refusal> {
  const { installDir, developmentBinary } = await readOptions($)
  if (developmentBinary !== undefined) return { path: developmentBinary }
  const install = await installCommand($, version)
  const notInstalled = `claude-game-bar: no bar binary is set up; run: ${install}`
  if (installDir === undefined) return { why: notInstalled }
  const slash = installDir.includes('\\') ? '\\' : '/'
  const root = installDir.replace(/[\\/]+$/, '')
  const bin = `${root}${slash}bin`
  // A link is no `dir` here, and no `file` below.
  const entries = await $.fs.list(bin).catch(() => [])
  const folders = entries.filter(e => e.kind === 'dir' && e.name !== but && versionOf(e.name)).map(e => e.name)
  const { current, previous } = await readJson($, `${root}${slash}${RECORD}`)
  const rank = (name: string) => (name === current ? 0 : name === previous ? 1 : 2)
  const wanted = folders.filter(name => versionOf(name) === version).sort((a, b) => rank(a) - rank(b) || (a < b ? -1 : 1))
  const folder = wanted[0] ?? folders.find(name => name === current) ?? folders.find(name => name === previous)
  if (folder === undefined) return { why: notInstalled }

  const at = `${bin}${slash}${folder}${slash}`
  const files = (await $.fs.list(at.slice(0, -1)).catch(() => [])).filter(e => e.kind === 'file')
  const exe = files.find(e => e.name === 'claude-game-bar' || e.name === 'claude-game-bar.exe')
  const stamp = JSON.stringify([at, files.map(e => [e.name, e.size, e.mtimeMs])])
  if (refused?.stamp === stamp) return refused.refusal
  const why = exe ? await flaw($, folder, at, files, exe).catch(() => 'it cannot be read') : 'its binary is missing'
  if (exe && why === undefined) return { path: at + exe.name, folder }
  const refusal = { folder, why: `claude-game-bar: ${folder} is not started: ${why}; run: ${install}` }
  // Anything else may be over in a moment, such as a file that another program holds.
  if (why === DIFFERENT) refused = { stamp, refusal }
  return refusal
}
