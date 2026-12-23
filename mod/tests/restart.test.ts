// A child that dies or hangs is started again with backoff, from the path the current settings
// hold, and a child naming the binary of the version the mod wants hands over to it.
import { expect, test } from 'claude-code/testing'

import { BRIDGE, answer, fakeHost, liveChild, settle, statusLine } from './fake'

test('a child that opens after the session ended is ended at once', async ($, on) => {
  const host = fakeHost(on)
  let open: () => void = () => undefined
  host.openGate = new Promise<void>(resolve => (open = resolve))
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.children).toHaveLength(0)
  await $.session.end({ reason: 'prompt_input_exit', sessionId: 'session-1', resume: { id: 'session-1' } } as never)
  await settle(host)
  host.openGate = undefined
  open()
  await settle(host)
  expect(host.children).toHaveLength(1)
  expect(host.child().isEnded).toBe(true)
  await host.clock.advance(60_000)
  await settle(host)
  expect(host.children).toHaveLength(1)
  await ui.unmount()
})

test('a dead child is started again with backoff, never more than once a second', async ($, on) => {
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

test('the next child starts from the path the settings hold now', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.child().argv).toEqual([BRIDGE, 'bar'])

  const next = '/opt/gamebar/bin/4.0.1/claude-game-bar'
  host.setBridgePath(next)
  host.child().exit()
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  expect(host.child().argv).toEqual([next, 'bar'])
  await ui.unmount()
})

test('with no binary path set the status line is one notice line', async ($, on) => {
  const host = fakeHost(on, { bridgePath: null })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.children).toHaveLength(0)
  expect(await answer(host, ui)).toEqual({
    text: 'claude-game-bar: no bar binary is set up; run `claude-game-bar install`',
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
  expect(drawn).toMatchObject({ text: expect.stringContaining('claude-game-bar: the bar did not start') })
  expect((drawn as { text: string }).text.includes('\n')).toBe(false)
  await ui.unmount()
})

test('a child that sends nothing for 5 s is closed and started again after the backoff', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello()
  await settle(host)
  await host.clock.advance(4_000)
  await settle(host)
  expect(child.isClosed).toBe(false)
  await host.clock.advance(1_000)
  await settle(host)
  expect(child.isClosed).toBe(true)
  expect(host.children).toHaveLength(1)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  await ui.unmount()
})

test('a status line ask while a silent child is being closed starts the only next child', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  host.child().hello()
  await settle(host)
  let release = () => {}
  host.closeGate = new Promise<void>(resolve => (release = resolve))
  await host.clock.advance(5_000)
  await settle(host)
  expect(host.child(0).isClosed).toBe(true)

  // The close is still under way: the ask starts the next child.
  await answer(host, ui)
  await settle(host)
  expect(host.children).toHaveLength(2)
  host.closeGate = undefined
  release()
  host.child(1).hello()
  await settle(host)
  for (let i = 0; i < 3; i++) {
    await host.clock.advance(1_000)
    host.child(1).say({ type: 'keepalive' })
    await settle(host)
  }
  expect(host.children).toHaveLength(2)
  expect(host.child(1).isClosed).toBe(false)
  await ui.unmount()
})

test('a child that sends only keepalives, its renders ending in time, is not closed', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello()
  for (let i = 0; i < 10; i++) {
    await host.clock.advance(1_000)
    child.say({ type: 'keepalive', stuck_ms: i % 2 === 0 ? 0 : 4_000 })
    await settle(host)
  }
  expect(child.isClosed).toBe(false)
  expect(host.children).toHaveLength(1)
  await ui.unmount()
})

test('a child whose render does not end is drawn faint, closed and started again', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame('bar', 116, 1)
  await settle(host)
  for (let stuck = 0; stuck <= 5_000; stuck += 1_000) {
    child.say({ type: 'keepalive', stuck_ms: stuck })
    await settle(host)
    expect(child.isClosed).toBe(false)
    await host.clock.advance(1_000)
    await settle(host)
  }
  expect(child.isClosed).toBe(false)
  child.say({ type: 'keepalive', stuck_ms: 6_000 })
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(child.isClosed).toBe(true)
  expect(await answer(host, ui)).toEqual({ text: '\x1b[2mbar\x1b[22m' })
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  await ui.unmount()
})

test('a frame right after a stuck keepalive does not save the child from the restart', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello()
  await host.clock.advance(1_000)
  child.say({ type: 'keepalive', stuck_ms: 5_500 })
  child.frame('late', 116, 1)
  await settle(host)
  expect(child.isClosed).toBe(true)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  await ui.unmount()
})

test('a new child hears how often a render of its session hung', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const said = () => host.child().sent[0]?.hangs
  expect(said()).toBe(0)
  for (const hangs of [1, 2]) {
    host.child().hello()
    host.child().frame('bar', 116, 1)
    await settle(host)
    host.child().say({ type: 'keepalive', stuck_ms: 6_000 })
    await settle(host)
    await host.clock.advance(5_000)
    await settle(host)
    expect(said()).toBe(hangs)
  }

  // Another session starts at none.
  host.child().hello()
  await settle(host)
  host.sessionId = 'session-2'
  await host.clock.advance(1_000)
  await settle(host)
  await liveChild(host)
  expect(said()).toBe(0)
  await ui.unmount()
})

test('the hangs of a skin do not count for the one chosen after it', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const hang = async () => {
    host.child().say({ type: 'keepalive', stuck_ms: 6_000 })
    await settle(host)
    await host.clock.advance(5_000)
    await settle(host)
    return host.child().sent[0]?.hangs
  }
  host.child().hello()
  expect(await hang()).toBe(1)
  host.child().hello()
  host.child().say({ type: 'chosen' })
  await settle(host)
  expect(await hang()).toBe(1)
  await ui.unmount()
})

test('a restart line starts the binary it names, and one from that binary is not followed', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const wanted = '/opt/gamebar/bin/4.0.0-alpha.0-0123456789/claude-game-bar'
  host.child().hello()
  host.child().say({ type: 'restart', path: wanted })
  host.child().exit(0)
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  expect(host.child().argv).toEqual([wanted, 'bar'])

  // The handed-over binary names yet another: a loop, held as a notice until the mod reloads.
  host.child().hello()
  host.child().say({ type: 'restart', path: '/elsewhere/claude-game-bar' })
  host.child().exit(0)
  await settle(host)
  await host.clock.advance(60_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  expect(await answer(host, ui)).toMatchObject({
    text: expect.stringContaining('the bar binary the mod was handed over to names another one'),
  })
  await ui.unmount()
})

test('a handed-over binary that ends before its hello gives way to the settings path, then a notice', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const wanted = '/opt/gamebar/bin/4.0.0-alpha.0-0123456789/claude-game-bar'
  host.child().hello()
  host.child().say({ type: 'restart', path: wanted })
  host.child().exit(0)
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.child().argv).toEqual([wanted, 'bar'])
  // It starts, then dies without a word.
  host.child().exit(1)
  await settle(host)
  const back = await liveChild(host)
  expect(back.argv).toEqual([BRIDGE, 'bar'])
  // The settings' binary names the same one again and ends, as the bar does after a restart line:
  // no loop, one notice until the module reloads.
  back.hello()
  back.say({ type: 'restart', path: wanted })
  back.exit(0)
  await settle(host)
  await host.clock.advance(60_000)
  await settle(host)
  expect(host.children).toHaveLength(3)
  expect(await answer(host, ui)).toMatchObject({
    text: expect.stringContaining('of the version the mod wants does not start'),
  })
  await ui.unmount()
})

test('a handed-over binary that does not start gives way to the settings path', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  host.child().hello()
  host.child().say({ type: 'restart', path: '/gone/claude-game-bar' })
  host.child().exit(0)
  await settle(host)
  host.refuse = 'no such file'
  await host.clock.advance(1_000)
  await settle(host)
  host.refuse = undefined
  const next = await liveChild(host)
  expect(next.argv).toEqual([BRIDGE, 'bar'])
  await ui.unmount()
})
