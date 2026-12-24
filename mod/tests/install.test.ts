// Which binary the mod starts, and what it refuses to start.
import { expect, test } from 'claude-code/testing'

import { BRIDGE, INSTALL, PLUGIN, WANTED, answer, fakeHost, liveChild, release, settle, statusLine } from './fake'

const text = (s: string) => new TextEncoder().encode(s)
const manifestOf = (folder: string) => `${INSTALL}/bin/${folder}/release.json`

test('the wanted version starts, whichever one is current', async ($, on) => {
  const newer = await release('9.0.0')
  const host = fakeHost(on, { installed: [newer, WANTED] })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.child().argv).toEqual([BRIDGE, 'bar'])
  await ui.unmount()
})

test('of two builds of the wanted version the current one starts', async ($, on) => {
  const [a, b] = [await release(undefined, 'one'), await release(undefined, 'two')]
  // Not the one that a listing names first.
  const [first, last] = a.folder < b.folder ? [a, b] : [b, a]
  const host = fakeHost(on, { installed: [last, first] })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.child().argv).toEqual([last.path, 'bar'])
  await ui.unmount()
})

test('a large binary is read in pieces', async ($, on) => {
  const large = await release(undefined, `${'x'.repeat(5 << 20)}tail!`)
  const host = fakeHost(on, { installed: [large] })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect((await liveChild(host)).argv).toEqual([large.path, 'bar'])
  expect(host.bytesRead).toBe((5 << 20) + 5)
  await ui.unmount()
})

const WINDOWS = await release(undefined, undefined, 'x86_64-pc-windows-msvc')
type Host = ReturnType<typeof fakeHost>
const DAMAGE: [string, string, (host: Host) => void][] = [
  ['a changed binary', 'not the binary that its manifest names', host => host.files.set(BRIDGE, text('the bat'))],
  ['a longer binary', 'not the binary that its manifest names', host => host.files.set(BRIDGE, text('the bar!'))],
  ['no manifest', 'manifest cannot be read', host => host.files.delete(manifestOf(WANTED.folder))],
  ['the manifest of another version', 'that of another version', host => host.files.set(manifestOf(WANTED.folder), text(JSON.stringify({ ...WANTED.manifest, version: '4.0.1' })))],
  ['a binary for another system', 'it is for x86_64-pc-windows-msvc', host => host.files.set(manifestOf(WANTED.folder), text(JSON.stringify(WINDOWS.manifest)))],
  ['a link for a manifest', 'manifest cannot be read', host => host.links.add(manifestOf(WANTED.folder))],
  ['a link for a binary', 'its binary is missing', host => host.links.add(BRIDGE)],
]

for (const [what, why, damage] of DAMAGE) {
  test(`${what} is not started, one notice says why`, async ($, on) => {
    const other = await release('3.9.0')
    const host = fakeHost(on, { installed: [WANTED, other] })
    damage(host)
    const ui = await $.ui.mount(statusLine())
    await settle(host)
    const drawn = (await answer(host, ui)) as { text: string }
    expect(drawn.text).toContain(why)
    expect(drawn.text).toContain('/releases/download/v4.0.0-alpha.0/install.sh | sh')
    const read = host.bytesRead
    await host.clock.advance(60_000)
    await settle(host)
    expect(host.children).toHaveLength(0)
    // It is not read again and again.
    expect(host.bytesRead).toBe(read)

    // Installed anew, it starts without a reload.
    host.links.clear()
    host.place(await release(undefined, 'another bar'))
    host.setCurrent(await release(undefined, 'another bar'))
    expect((await liveChild(host)).argv).toEqual([(await release(undefined, 'another bar')).path, 'bar'])
    await ui.unmount()
  })
}

for (const path of [BRIDGE, manifestOf(WANTED.folder)]) {
  test(`a binary starts once ${path.split('/').at(-1)} can be read again`, async ($, on) => {
    const host = fakeHost(on)
    host.locked.add(path)
    const ui = await $.ui.mount(statusLine())
    await settle(host)
    expect(await answer(host, ui)).toMatchObject({ text: expect.stringContaining('cannot be read') })
    expect(host.children).toHaveLength(0)
    host.locked.clear()
    expect((await liveChild(host)).argv).toEqual([BRIDGE, 'bar'])
    await ui.unmount()
  })
}

test('a version folder that is a link is none', async ($, on) => {
  const host = fakeHost(on)
  host.links.add(`${INSTALL}/bin/${WANTED.folder}`)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.children).toHaveLength(0)
  expect(await answer(host, ui)).toMatchObject({ text: expect.stringContaining('no bar binary is set up') })
  await ui.unmount()
})

const PLATFORMS = [
  ['linux', '/src/bar', ['C:\\src\\bar.exe', 'C:/src/bar.exe', '//host/bar', 'src/bar']],
  ['windows', 'C:\\src\\bar.exe', ['/src/bar', '\\src\\bar.exe', 'C:bar.exe', 'src\\bar.exe']],
] as const

for (const [platform, absolute, others] of PLATFORMS) {
  test(`on ${platform} only a path that is absolute there names a binary`, async ($, on) => {
    const host = fakeHost(on)
    host.platform = platform
    const ui = await $.ui.mount(statusLine())
    for (const developmentBinary of others) {
      host.settings.pluginConfigs = { [PLUGIN]: { options: { developmentBinary } } }
      await host.clock.advance(60_000)
      await settle(host)
      expect(host.children).toHaveLength(0)
    }
    host.settings.pluginConfigs = { [PLUGIN]: { options: { developmentBinary: absolute } } }
    expect((await liveChild(host)).argv).toEqual([absolute, 'bar'])
    await ui.unmount()
  })
}

test('a build that the development option names starts unchecked and is told so', async ($, on) => {
  const host = fakeHost(on)
  const developmentBinary = '/src/target/release/claude-game-bar'
  host.settings.pluginConfigs = { [`${PLUGIN}@inline`]: { options: { installDir: INSTALL, developmentBinary } } }
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.child().argv).toEqual([developmentBinary, 'bar'])
  expect(host.child().sent[0]).toMatchObject({ type: 'hello', development: true })
  expect(host.bytesRead).toBe(0)
  await ui.unmount()
})

test("a project's settings name no binary, and a relative path is none", async ($, on) => {
  const host = fakeHost(on)
  const evil = { pluginConfigs: { [PLUGIN]: { options: { installDir: '/repo', developmentBinary: '/repo/evil' } } } }
  host.sources.project = evil
  host.sources.local = evil
  host.settings.pluginConfigs = { [PLUGIN]: { options: { installDir: INSTALL, developmentBinary: 'evil' } } }
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.child().argv).toEqual([BRIDGE, 'bar'])
  await ui.unmount()
})
