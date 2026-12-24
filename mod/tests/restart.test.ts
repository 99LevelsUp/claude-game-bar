// A child that dies or hangs is started again with backoff, and one that names the version the mod
// wants hands over to it.
import { expect, test, type TestBody } from 'claude-code/testing'

import { BRIDGE, WANTED, answer, fakeHost, liveChild, release, settle, statusLine } from './fake'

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

test('the next child starts from the version that is installed now', async ($, on) => {
  const old = await release('3.9.0')
  const host = fakeHost(on, { installed: [old] })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.child().argv).toEqual([old.path, 'bar'])

  host.place(WANTED)
  host.child().exit()
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  expect(host.child().argv).toEqual([BRIDGE, 'bar'])
  await ui.unmount()
})

test('with no version installed the status line is one notice line', async ($, on) => {
  const host = fakeHost(on, { installed: [] })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.children).toHaveLength(0)
  expect(await answer(host, ui)).toEqual({
    text: 'claude-game-bar: no bar binary is set up; run: curl -fsSL https://github.com/99LevelsUp/claude-game-bar/releases/download/v4.0.0-alpha.0/install.sh | sh',
  })

  // Once install has placed one, the next start uses it and the notice goes.
  host.place(WANTED)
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
  expect(drawn).toMatchObject({ text: expect.stringContaining('install.sh | sh') })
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

test('the time a child takes to open does not count as its silence', async ($, on) => {
  const host = fakeHost(on)
  let open: () => void = () => undefined
  host.openGate = new Promise<void>(resolve => (open = resolve))
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await host.clock.advance(6_000)
  open()
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(1)
  expect(host.child().isClosed).toBe(false)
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

/** A session whose version is an older one, which then hands over to the wanted one placed since. */
async function handover($: Parameters<TestBody>[0], on: Parameters<TestBody>[1]) {
  const old = await release('3.9.0')
  const host = fakeHost(on, { installed: [old] })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.child().argv).toEqual([old.path, 'bar'])
  expect(host.child().sent[0]?.version).toBe('4.0.0-alpha.0')
  host.child().hello()
  host.place(WANTED)
  host.setCurrent(WANTED, old)
  host.child().say({ type: 'restart', path: '/whatever/it/says' })
  host.child().exit(0)
  await settle(host)
  return { host, ui, old }
}

test('a restart line starts the installed version the mod wants, and one from that is not followed', async ($, on) => {
  const { host, ui } = await handover($, on)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  expect(host.child().argv).toEqual([BRIDGE, 'bar'])

  // A loop, held as a notice until the mod reloads.
  host.child().hello()
  host.child().say({ type: 'restart', path: '/elsewhere/claude-game-bar' })
  host.child().exit(0)
  await settle(host)
  await host.clock.advance(60_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  expect(await answer(host, ui)).toMatchObject({ text: expect.stringContaining('hands over to a version that is not there') })
  await ui.unmount()
})

test('two builds of the wanted version that hand over to each other come to an end', async ($, on) => {
  const { host, ui } = await handover($, on)
  const other = await release(undefined, 'another build')
  host.place(other)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.child().argv).toEqual([BRIDGE, 'bar'])
  const handOver = async () => {
    host.child().hello()
    host.child().say({ type: 'restart', path: '/elsewhere/claude-game-bar' })
    host.child().exit(0)
    await settle(host)
  }
  // The other one is the current one by now, so it gets its try; it leads to itself again.
  host.setCurrent(other, WANTED)
  await handOver()
  expect((await liveChild(host)).argv).toEqual([other.path, 'bar'])
  await handOver()
  await host.clock.advance(60_000)
  await settle(host)
  expect(host.children).toHaveLength(3)
  expect(await answer(host, ui)).toMatchObject({ text: expect.stringContaining('hands over to a version that is not there') })
  await ui.unmount()
})

test('a restart line with no such version installed is not followed', async ($, on) => {
  const old = await release('3.9.0')
  const host = fakeHost(on, { installed: [old] })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  host.child().hello()
  host.child().say({ type: 'restart', path: BRIDGE })
  host.child().exit(0)
  await settle(host)
  await host.clock.advance(60_000)
  await settle(host)
  expect(host.children).toHaveLength(1)
  expect(await answer(host, ui)).toMatchObject({ text: expect.stringContaining('hands over to a version that is not there') })
  await ui.unmount()
})

test('a wanted version that fails once takes over at its second try', async ($, on) => {
  const { host, ui } = await handover($, on)
  await host.clock.advance(1_000)
  await settle(host)
  host.child().exit(1)
  await settle(host)
  const again = await liveChild(host)
  expect(again.argv).toEqual([BRIDGE, 'bar'])
  again.hello()
  again.frame('bar', 116, 1)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'bar' })
  expect(host.toasts.filter(t => t.text !== undefined)).toEqual([])
  await ui.unmount()
})

const FAILURES = [
  ['ends before its hello', 'does not start'],
  ['never says hello', 'does not start'],
  ['does not start', 'no such file'],
  ['was changed since', 'is not the binary that its manifest names'],
] as const

for (const [how, why] of FAILURES) {
  test(`when the wanted version ${how}, the one before it goes on drawing`, async ($, on) => {
    const { host, ui, old } = await handover($, on)
    if (how === 'was changed since') host.files.set(WANTED.path, new TextEncoder().encode('the bat'))
    if (how === 'does not start') host.refuse = 'no such file'
    // Twice: the first time may have been a chance.
    for (const wait of [1_000, 2_000]) {
      expect(host.toasts.filter(t => t.text?.includes(why))).toHaveLength(0)
      await host.clock.advance(wait)
      await settle(host)
      if (!how.endsWith('hello')) continue
      expect(host.child().argv).toEqual([BRIDGE, 'bar'])
      if (how === 'never says hello') await host.clock.advance(5_000)
      else host.child().exit(1)
      await settle(host)
    }
    host.refuse = undefined
    const back = await liveChild(host)
    expect(back.argv).toEqual([old.path, 'bar'])
    // It is told of no version, so it does not end for the wanted one again.
    expect(back.sent[0]).toEqual({ type: 'hello', protocol: 1, hangs: 0 })
    back.hello()
    back.frame('bar', 116, 1)
    await settle(host)
    expect(await answer(host, ui)).toEqual({ text: 'bar' })
    expect(host.toasts.filter(t => t.text?.includes(why))).toHaveLength(1)
    await ui.unmount()
  })
}
