// `/game-bar settings`: the window whose content the bar sends.
import type { CommandRunResult } from 'claude-code'
import { expect, test } from 'claude-code/testing'

import { type FakeChild, fakeHost, type Host, PLUGIN, settle, statusLine } from './fake'

const run = ($: { command: { run: (input: never) => Promise<CommandRunResult> } }, args: string, isFullscreen = true) =>
  $.command.run({ command: 'game-bar', args, origin: { kind: 'composer' }, presentation: { isFullscreen, columns: 116 } } as never)

const PANE = {
  plugin: PLUGIN,
  surface: 'terminal',
  component: 'Pane',
  requestId: 'settings',
  props: { title: 'x', isFocused: false, bodyColumns: 50, placement: 'dock', scroll: { offset: 0, bodyRows: 40 }, view: {} },
} as const

const windowWith = (isOn: boolean) => ({
  tab: 'glyphs',
  tabs: [{ name: 'glyphs', title: 'Glyphs', command: 'settings glyphs' }],
  notes: ['Check each set.'],
  rows: [{ name: 'octant', sample: '▀▄', isOn, command: `settings glyphs ${isOn ? 'off' : 'on'} octant` }],
})

/** Answers the newest command that the bar was sent. */
async function reply(host: Host, child: FakeChild, more: Record<string, unknown>) {
  await settle(host)
  const last = child.sent.filter(l => l.type === 'command').at(-1)
  child.say({ type: 'reply', id: last?.id, text: 'as text', ...more })
  await settle(host)
  return last?.args
}

async function greeted(host: Host): Promise<FakeChild> {
  await settle(host)
  const child = host.child()
  child.hello()
  await settle(host)
  return child
}

test('the window shows what the bar says, and a press changes it', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  const asked = run($, 'settings')
  expect(await reply(host, child, { window: windowWith(false) })).toBe('settings')
  expect((await asked).text).toContain('in their window')
  expect([...host.panes]).toEqual(['settings'])

  const pane = await $.ui.mount(PANE)
  expect(await pane.find({ type: 'Text', text: /Check each set/ })).toBeTruthy()
  expect(await pane.find({ type: 'Text', text: /▀▄/ })).toBeTruthy()
  expect((await pane.find({ key: 'glyphs-octant' }))?.text).toContain('[ ] octant')

  const pressed = pane.press({ key: 'glyphs-octant' })
  expect(await reply(host, child, { window: windowWith(true) })).toBe('settings glyphs on octant')
  await pressed
  expect((await pane.find({ key: 'glyphs-octant' }))?.text).toContain('[x] octant')

  // What the bar refuses is said, and the window stays as it is.
  const refused = pane.press({ key: 'glyphs-octant' })
  expect(await reply(host, child, { text: 'one has to stay' })).toBe('settings glyphs off octant')
  await refused
  expect(host.toasts.at(-1)?.text).toBe('one has to stay')
  expect((await pane.find({ key: 'glyphs-octant' }))?.text).toContain('[x] octant')
  await pane.unmount()
  await ui.unmount()
})

test('without a place for the window the answer is text', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  const plain = run($, 'settings', false)
  await reply(host, child, { window: windowWith(false) })
  expect((await plain).text).toBe('as text')
  expect(host.panes.size).toBe(0)

  host.hasRoom = false
  const narrow = run($, 'settings')
  await reply(host, child, { window: windowWith(false) })
  expect((await narrow).text).toBe('as text')
  expect(host.panes.size).toBe(0)
  await ui.unmount()
})

test('a window of another load of the mod says how to see it again', async ($, on) => {
  fakeHost(on)
  const pane = await $.ui.mount(PANE)
  expect(await pane.find({ type: 'Text', text: /\/game-bar settings/ })).toBeTruthy()
  await pane.unmount()
})
