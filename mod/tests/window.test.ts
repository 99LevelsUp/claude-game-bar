// `/game-bar settings`: the window whose content the bar sends.
import { expect, test } from 'claude-code/testing'

import type { GameBarWindow } from '../types'
import { type FakeChild, fakeHost, greeted, type Host, PLUGIN, run, settle, statusLine } from './fake'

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

/** Answers the newest command that the bar was sent: with a window, or with why there is none. */
async function reply(host: Host, child: FakeChild, answer: GameBarWindow | string) {
  await settle(host)
  const last = child.sent.filter(l => l.type === 'command').at(-1)
  const hasWindow = typeof answer !== 'string'
  if (hasWindow) child.say({ type: 'window', window: answer })
  child.say({ type: 'reply', id: last?.id, text: hasWindow ? 'as text' : answer, hasWindow })
  await settle(host)
  return last?.args
}

test('the window shows what the bar says, and a press changes it', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  const asked = run($, 'settings', true)
  expect(await reply(host, child, windowWith(false))).toBe('settings')
  expect((await asked).text).toContain('in their window')
  expect([...host.panes]).toEqual(['settings'])
  expect(host.titles.get('settings')).toBe('GameBar')

  const pane = await $.ui.mount(PANE)
  expect(await pane.find({ type: 'Text', text: /Check each set/ })).toBeTruthy()
  expect(await pane.find({ type: 'Text', text: /▀▄/ })).toBeTruthy()
  expect((await pane.find({ key: 'glyphs-octant' }))?.text).toContain('[ ] octant')

  const pressed = pane.press({ key: 'glyphs-octant' })
  expect(await reply(host, child, windowWith(true))).toBe('settings glyphs on octant')
  await pressed
  expect((await pane.find({ key: 'glyphs-octant' }))?.text).toContain('[x] octant')

  // What the bar refuses is said, and the window stays as it is.
  const refused = pane.press({ key: 'glyphs-octant' })
  expect(await reply(host, child, 'one has to stay')).toBe('settings glyphs off octant')
  await refused
  expect(host.toasts.at(-1)?.text).toBe('one has to stay')
  expect((await pane.find({ key: 'glyphs-octant' }))?.text).toContain('[x] octant')
  await pane.unmount()
  await ui.unmount()
})

const skinWindow = (title: string, skin = 'test') => ({
  tab: 'skin',
  tabs: [
    { name: 'glyphs', title: 'Glyphs', command: 'settings glyphs' },
    { name: 'skin', title: 'Settings', command: 'settings skin' },
  ],
  notes: ['The settings of the skin test.'],
  rows: [
    { name: 'graphs', sample: 'Shows graphs alone.', isOn: false, command: 'settings skin test/graphs true' },
    { name: 'title', sample: 'What it says.', value: title, command: `settings skin ${skin}/title` },
    { name: 'long', sample: 'Too long.', command: 'settings skin test/long' },
  ],
})

test('a field sends what is written into it, and a line that is neither can only be read', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  const pane = await $.ui.mount(PANE)
  child.say({ type: 'window', window: skinWindow('old') })
  await settle(host)
  expect((await pane.find({ key: 'skin-graphs' }))?.text).toContain('[ ] graphs')
  expect(await pane.find({ type: 'Text', text: /What it says/ })).toBeTruthy()
  expect(await pane.find({ key: 'skin-long' })).toBeFalsy()
  expect(await pane.find({ type: 'Text', text: /Too long/ })).toBeTruthy()

  for (const [text, sent] of [
    ['two  words', 'settings skin test/title two  words'],
    [' ', 'settings skin test/title ""'],
  ] as const) {
    const written = pane.input({ key: 'settings skin test/title', text })
    expect(await reply(host, child, skinWindow(text))).toBe(sent)
    await written
  }
  const refused = pane.input({ key: 'settings skin test/title', text: 'x' })
  await reply(host, child, 'title stays as it is')
  await refused
  expect(host.toasts.at(-1)?.text).toBe('title stays as it is')

  // The field of another skin is another field, though its setting has the same name.
  child.say({ type: 'window', window: skinWindow('its', 'other') })
  await settle(host)
  expect(await pane.find({ key: 'settings skin test/title' })).toBeFalsy()
  expect(await pane.find({ key: 'settings skin other/title' })).toBeTruthy()
  await pane.unmount()
  await ui.unmount()
})

test('one of several is chosen by a press, shows how it looks, and has buttons of its own', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  const pane = await $.ui.mount(PANE)
  const skins = (chosen: string) => ({
    tab: 'skins',
    tabs: [{ name: 'skins', title: 'Skins', command: 'settings skins' }],
    notes: [],
    rows: [
      {
        name: 'doom 1.2.1',
        sample: '',
        isChosen: chosen === 'doom',
        command: 'skin use doom',
        actions: chosen === 'doom' ? [] : [{ label: '[x]', command: 'skin delete doom' }],
        preview: [[['HEALTH', 'ff0000', '202020'], ['▆', null, null]]] as GameBarWindow['rows'][number]['preview'],
      },
      // Another one of that name.
      { name: 'doom 2.0.0', sample: 'from a/skins', isChosen: false, command: 'skin use a/skins/doom' },
    ],
  })
  child.say({ type: 'window', window: skins('minimal') })
  await settle(host)
  expect((await pane.find({ key: 'skin use doom' }))?.text).toContain('( ) doom 1.2.1')
  expect((await pane.find({ key: 'skin use a/skins/doom' }))?.text).toContain('( ) doom 2.0.0')
  expect(await pane.find({ type: 'Text', text: /from a\/skins/ })).toBeTruthy()
  const health = await pane.find({ type: 'Text', text: /^HEALTH$/ })
  expect([health?.props.color, health?.props.backgroundColor]).toEqual(['#ff0000', '#202020'])
  expect((await pane.find({ key: 'skin use doom-preview' }))?.props.marginLeft).toBe('(•) '.length)

  const deleted = pane.press({ key: 'skin delete doom' })
  expect(await reply(host, child, 'doom is deleted')).toBe('skin delete doom')
  await deleted
  expect(host.toasts.at(-1)?.text).toBe('doom is deleted')
  const chosen = pane.press({ key: 'skin use doom' })
  expect(await reply(host, child, skins('doom'))).toBe('skin use doom')
  await chosen
  expect((await pane.find({ key: 'skin use doom' }))?.text).toContain('(•) doom 1.2.1')
  expect(await pane.find({ key: 'skin delete doom' })).toBeFalsy()
  await pane.unmount()
  await ui.unmount()
})

test('the tab that is shown is inverted, and a press shows another', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  child.say({ type: 'window', window: skinWindow('x') })
  await settle(host)
  const pane = await $.ui.mount(PANE)
  const isInverted = async (title: string) => (await pane.find({ type: 'Text', text: ` ${title} ` }))?.props.inverse === true
  expect([await isInverted('Glyphs'), await isInverted('Settings')]).toEqual([false, true])
  // The host inverts a button under the pointer; the grey is the mod's, and the shown one is none.
  expect(await pane.find({ key: 'tab-skin' })).toBeFalsy()
  expect(JSON.stringify(await pane.find({ key: 'tab-glyphs-box' }))).toContain('"hover":{"color":"inactive"}')
  const pressed = pane.press({ key: 'tab-glyphs' })
  expect(await reply(host, child, windowWith(true))).toBe('settings glyphs')
  await pressed
  expect(await isInverted('Glyphs')).toBe(true)
  await pane.unmount()
  await ui.unmount()
})

test('an open window follows the bar, whoever changed the settings and whatever the host refuses', async ($, on) => {
  const host = fakeHost(on)
  let refusals = 0
  on('state.set', ($, e, next) => {
    if (e.plugin === PLUGIN && e.key === 'window' && refusals > 0) {
      refusals -= 1
      return { deny: 'a render hook is drawing' } as never
    }
    return next(e)
  })
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  const pane = await $.ui.mount(PANE)
  const shown = async () => (await pane.find({ key: 'glyphs-octant' }))?.text
  child.say({ type: 'window', window: windowWith(false) })
  await settle(host)
  expect(await shown()).toContain('[ ] octant')

  // The bar is late: the press is told so, and the window follows when the change is there.
  const pressed = pane.press({ key: 'glyphs-octant' })
  await settle(host)
  await host.clock.advance(3_000)
  await pressed
  expect(host.toasts.at(-1)?.text).toContain('did not answer')
  child.say({ type: 'window', window: windowWith(true) })
  await settle(host)
  expect(await shown()).toContain('[x] octant')

  // The first of the two is refused, and is not what is stored at last.
  refusals = 1
  child.say({ type: 'window', window: windowWith(true) })
  child.say({ type: 'window', window: windowWith(false) })
  await settle(host)
  await host.clock.advance(100)
  await settle(host)
  expect(await shown()).toContain('[ ] octant')

  // The newest is stored again until it is there.
  refusals = 2
  child.say({ type: 'window', window: windowWith(true) })
  await settle(host)
  for (let i = 0; i < 2; i++) {
    await host.clock.advance(50)
    await settle(host)
  }
  expect(await shown()).toContain('[x] octant')
  await pane.unmount()
  await ui.unmount()
})

test('without a place for the window the answer is text', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  const plain = run($, 'settings')
  await reply(host, child, windowWith(false))
  expect((await plain).text).toBe('as text')
  expect(host.panes.size).toBe(0)

  host.hasRoom = false
  const narrow = run($, 'settings', true)
  await reply(host, child, windowWith(false))
  expect((await narrow).text).toBe('as text')
  expect(host.panes.size).toBe(0)
  await ui.unmount()
})

test('the window of a child that is gone is not shown', async ($, on) => {
  const host = fakeHost(on)
  let isRefused = false
  on('state.set', ($, e, next) => {
    if (e.plugin === PLUGIN && e.key === 'window' && isRefused) {
      isRefused = false
      return { deny: 'a render hook is drawing' } as never
    }
    return next(e)
  })
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  const pane = await $.ui.mount(PANE)
  child.say({ type: 'window', window: windowWith(false) })
  await settle(host)
  expect(await pane.find({ key: 'glyphs-octant' })).toBeTruthy()
  isRefused = true
  child.exit()
  await settle(host)
  await host.clock.advance(50)
  await settle(host)
  expect(await pane.find({ key: 'glyphs-octant' })).toBeFalsy()
  expect(await pane.find({ type: 'Text', text: /\/game-bar settings/ })).toBeTruthy()
  await pane.unmount()
  await ui.unmount()
})

test('a child that is refused shows no window', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.say({ type: 'hello', protocol: 99, version: '9.9.9' })
  child.say({ type: 'window', window: windowWith(false) })
  await settle(host)
  const pane = await $.ui.mount(PANE)
  expect(await pane.find({ key: 'glyphs-octant' })).toBeFalsy()
  await pane.unmount()
  await ui.unmount()
})

test('a window of another load of the mod says how to see it again', async ($, on) => {
  fakeHost(on)
  on('state.get', ($, e, next) =>
    e.plugin === PLUGIN && e.key === 'window' ? ({ value: { value: { load: 'another', window: windowWith(true) }, version: 1 } } as never) : next(e),
  )
  const pane = await $.ui.mount(PANE)
  expect(await pane.find({ key: 'glyphs-octant' })).toBeFalsy()
  expect(await pane.find({ type: 'Text', text: /\/game-bar settings/ })).toBeTruthy()
  await pane.unmount()
})
