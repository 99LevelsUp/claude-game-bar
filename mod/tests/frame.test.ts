// What the status line answers from the frames the bridge relays.
import { expect, test } from 'claude-code/testing'

import { BRIDGE, answer, fakeHost, settle, statusLine } from './fake'

const ROWS = [
  '\x1b[38;2;222;202;128mMODEL\x1b[39m Opus 5.5 \x1b]8;;https://example.com/pr/1\x1b\\#1\x1b]8;;\x1b\\',
  '\x1b[1;31mHEALTH\x1b[0m 87%',
  'plain row',
]

test('the newest frame is answered byte for byte, less its final line break', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame(`old\n`, 116, 1)
  child.frame(`${ROWS.join('\n')}\n`, 116, 3)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: ROWS.join('\n') })
  await ui.unmount()
})

test('a character whose bytes two pieces of output split is drawn whole', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  const child = host.child()
  child.hello()
  const line = new TextEncoder().encode(`${JSON.stringify({ type: 'frame', text: 'HP é ❤', columns: 116, rows: 1 })}\n`)
  // Cut inside the two bytes of é.
  const cut = line.indexOf(0xc3) + 1
  child.writeBytes(line.slice(0, cut))
  await settle(host)
  child.writeBytes(line.slice(cut))
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'HP é ❤' })
  await ui.unmount()
})

test('a split character is drawn whole when a text piece ends its line', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  const child = host.child()
  child.hello()
  const line = new TextEncoder().encode(JSON.stringify({ type: 'frame', text: 'HP é ❤', columns: 116, rows: 1 }))
  const cut = line.indexOf(0xc3) + 1
  child.writeBytes(line.slice(0, cut))
  child.writeBytes(line.slice(cut))
  child.write('\n')
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'HP é ❤' })
  await ui.unmount()
})

test('before the first frame of a load the status line is an empty Box', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  expect(await answer(host, ui)).toEqual({ empty: true })
  host.child().hello()
  await settle(host)
  expect(await answer(host, ui)).toEqual({ empty: true })
  await ui.unmount()
})

test('a frame stored by another load of the module is never drawn', async ($, on) => {
  const host = fakeHost(on)
  let isSeeded = true
  on('state.get', ($, e, next) => {
    if (isSeeded && e.plugin === 'game-bar' && e.key === 'frame') {
      const value = { load: 'an earlier load', seq: 9, text: 'stale bar', columns: 80, rows: 1 }
      return { value: { value, version: 1 } } as never
    }
    return next(e)
  })
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  expect(await answer(host, ui)).toEqual({ empty: true })
  isSeeded = false
  host.child().hello()
  host.child().frame('fresh bar', 116, 1)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'fresh bar' })
  await ui.unmount()
})

test('a frame the host refuses to store is stored again, and the bridge is still read', async ($, on) => {
  const host = fakeHost(on)
  let refusals = 1
  on('state.set', ($, e, next) => {
    if (refusals > 0 && e.plugin === 'game-bar' && e.key === 'frame') {
      refusals -= 1
      return { deny: 'a render hook is drawing' } as never
    }
    return next(e)
  })
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame('first bar', 116, 1)
  await settle(host)
  await host.clock.advance(100)
  expect(await answer(host, ui)).toEqual({ text: 'first bar' })

  refusals = 1
  child.frame('second bar', 116, 1)
  child.frame('third bar', 116, 1)
  await settle(host)
  await host.clock.advance(100)
  expect(await answer(host, ui)).toEqual({ text: 'third bar' })
  expect(host.children).toHaveLength(1)
  await ui.unmount()
})

test('a frame is drawn only while its size fits the site', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame('a\nb\nc\nd\ne', 116, 5)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'a\nb\nc\nd\ne' })

  // Narrower: the 116-column frame would be cut, so nothing is drawn until one that fits lands.
  expect(await answer(host, ui, { columns: 100, maxRows: 5 })).toEqual({ empty: true })
  expect(child.sent.at(-1)).toEqual({ type: 'site', columns: 100, maxRows: 5 })
  child.frame('A\nB\nC\nD\nE', 100, 5)
  await settle(host)
  expect(await answer(host, ui, { columns: 100, maxRows: 5 })).toEqual({ text: 'A\nB\nC\nD\nE' })

  // Fewer rows (a task list showed): the 5-row frame waits for a 3-row one.
  expect(await answer(host, ui, { columns: 100, maxRows: 3 })).toEqual({ empty: true })
  child.frame('x\ny\nz', 100, 3)
  await settle(host)
  expect(await answer(host, ui, { columns: 100, maxRows: 3 })).toEqual({ text: 'x\ny\nz' })

  // A frame smaller than the site fits it.
  expect(await answer(host, ui, { columns: 120, maxRows: 5 })).toEqual({ text: 'x\ny\nz' })

  // No rows to spare: an empty Box.
  expect(await answer(host, ui, { columns: 120, maxRows: 0 })).toEqual({ empty: true })
  await ui.unmount()
})

test("the child's frame is drawn whatever a statusLine command printed", async ($, on) => {
  const text = 'row 1\nrow 2'
  const host = fakeHost(on, { statusLine: { type: 'command', command: `"${BRIDGE}" tick` } })
  const target = statusLine(116, 5)
  const ui = await $.ui.mount({ ...target, props: { ...target.props, text } })
  await settle(host)
  expect(await answer(host, ui, { columns: 116, maxRows: 5, text } as never)).toEqual({ empty: true })
  host.child().hello()
  host.child().frame('mod bar', 116, 1)
  await settle(host)
  expect(await answer(host, ui, { columns: 116, maxRows: 5, text } as never)).toEqual({ text: 'mod bar' })
  await ui.unmount()
})
