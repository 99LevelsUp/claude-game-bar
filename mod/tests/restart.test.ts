// A bridge that dies is started again with backoff, from the path the current settings hold.
import { expect, test } from 'claude-code/testing'

import { BRIDGE, answer, fakeHost, settle, statusLine } from './fake'

test('a dead bridge is started again with backoff, never more than once a second', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.children).toHaveLength(1)

  // Dies at once: the next start waits a second from the last.
  host.child().exit()
  await settle(host)
  expect(host.child(0).isClosed).toBe(true)
  await answer(host, ui)
  await host.clock.advance(999)
  expect(host.children).toHaveLength(1)
  await host.clock.advance(1)
  await settle(host)
  expect(host.children).toHaveLength(2)

  // Dies again: the wait doubles.
  host.child().exit()
  await settle(host)
  await host.clock.advance(1_999)
  await answer(host, ui)
  expect(host.children).toHaveLength(2)
  await host.clock.advance(1)
  await settle(host)
  expect(host.children).toHaveLength(3)

  // A frame resets the backoff to a second.
  host.child().hello()
  host.child().frame('bar', 116, 1)
  await settle(host)
  host.child().exit()
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(4)
  await ui.unmount()
})

test('the next bridge starts from the path the settings hold now', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.child().argv).toEqual([BRIDGE, 'mod-bridge'])

  const next = '/opt/gamebar/bin/4.0.1/claude-game-bar'
  host.setBridgePath(next)
  host.child().exit()
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  expect(host.child().argv).toEqual([next, 'mod-bridge'])
  await ui.unmount()
})

test('with no bridge path set the status line is one notice line', async ($, on) => {
  const host = fakeHost(on, { bridgePath: null })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.children).toHaveLength(0)
  expect(await answer(host, ui)).toEqual({
    text: 'claude-game-bar: no bridge is set up; run `claude-game-bar install`',
  })

  // Once install writes the path, the next start uses it and the notice goes.
  host.setBridgePath(BRIDGE)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(1)
  host.child().hello()
  host.child().frame('bar', 116, 1)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'bar' })
  await ui.unmount()
})

test('a child the host refuses draws one notice line', async ($, on) => {
  const host = fakeHost(on, { refuse: 'blocked by policy' })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const drawn = await answer(host, ui)
  expect(drawn).toMatchObject({ text: expect.stringContaining("claude-game-bar: the bar's bridge did not start") })
  expect((drawn as { text: string }).text.includes('\n')).toBe(false)
  await ui.unmount()
})
