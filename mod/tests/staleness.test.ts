// A quiet bar: faint after 5 s, the notice after 30 s, and back when a line arrives. A child that
// quiet is also closed and started again, so the line that brings the bar back comes from the next.
import { expect, test } from 'claude-code/testing'

import { answer, fakeHost, liveChild, settle, statusLine } from './fake'

const BAR = '\x1b[31mHP\x1b[0m 87%\nsecond'
const FAINT = '\x1b[2m\x1b[31mHP\x1b[0m\x1b[2m 87%\x1b[22m\n\x1b[2msecond\x1b[22m'
const LOST = 'claude-game-bar: the bar has not answered for 30 s'

test('no line for 5 s draws the frame faint, and the next line restores it', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame(BAR, 116, 2)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: BAR })

  await host.clock.advance(4_000)
  expect(await answer(host, ui)).toEqual({ text: BAR })
  await host.clock.advance(1_000)
  expect(await answer(host, ui)).toEqual({ text: FAINT })

  const next = await liveChild(host)
  expect(next).not.toBe(child)
  next.say({ type: 'keepalive' })
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: BAR })
  await ui.unmount()
})

test('faint skips 256-colour and true-colour parameters and keeps OSC 8 links', async ($, on) => {
  const link = '\x1b]8;;https://example.com\x1b\\L\x1b]8;;\x1b\\'
  const bar = `\x1b[38;2;0;22;0mA\x1b[1;22mB\x1b[38;5;0;48;5;22mC${link}\x1b[0m`
  const faint = `\x1b[2m\x1b[38;2;0;22;0mA\x1b[1;22m\x1b[2mB\x1b[38;5;0;48;5;22mC${link}\x1b[0m\x1b[2m\x1b[22m`
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  host.child().hello()
  host.child().frame(bar, 116, 1)
  await settle(host)
  await host.clock.advance(5_000)
  expect(await answer(host, ui)).toEqual({ text: faint })
  await ui.unmount()
})

test('no line for 30 s draws the notice line, until a line arrives', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame(BAR, 116, 2)
  await settle(host)

  await host.clock.advance(29_000)
  expect(await answer(host, ui)).toEqual({ text: FAINT })
  await host.clock.advance(1_000)
  expect(await answer(host, ui)).toEqual({ text: LOST })

  const next = await liveChild(host)
  next.say({ type: 'keepalive' })
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: BAR })
  await ui.unmount()
})

test('children that die at every start keep counting from the last line any of them sent', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame(BAR, 116, 2)
  await settle(host)
  child.exit()
  await settle(host)

  const quietFor = async (ms: number) => {
    for (let t = 0; t < ms; t += 500) {
      await host.clock.advance(500)
      await settle(host)
      for (const c of host.children.slice(1)) if (!c.isClosed) c.exit()
      await settle(host)
    }
  }
  await quietFor(5_000)
  expect(host.children.length).toBeGreaterThan(2)
  expect(await answer(host, ui)).toEqual({ text: FAINT })
  await quietFor(25_000)
  expect(await answer(host, ui)).toEqual({ text: LOST })
  await ui.unmount()
})

test('children that never say anything draw the notice line after 30 s', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  await host.clock.advance(29_000)
  expect(await answer(host, ui)).toEqual({ empty: true })
  await host.clock.advance(1_000)
  expect(await answer(host, ui)).toEqual({ text: LOST })
  await ui.unmount()
})
