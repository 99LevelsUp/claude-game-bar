// A child speaking another protocol, and the child's own notices.
import { expect, test } from 'claude-code/testing'

import { answer, fakeHost, settle, statusLine } from './fake'

test('a child of an unknown protocol draws one notice line and no frame', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello(2)
  child.frame('should not show', 116, 1)
  await settle(host)
  const notice = "claude-game-bar: the bar's mod speaks protocol 1 and its binary 2; update both"
  expect(await answer(host, ui)).toEqual({ text: notice })

  // It is not started again in a loop: the mismatch holds until the mod reloads.
  child.exit()
  await settle(host)
  await host.clock.advance(60_000)
  expect(host.children).toHaveLength(1)
  expect(await answer(host, ui)).toEqual({ text: notice })
  await ui.unmount()
})

test('a child of another protocol that names the wanted binary hands over to it', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const wanted = '/opt/gamebar/bin/4.0.0-alpha.0-0123456789/claude-game-bar'
  host.child().hello(2)
  host.child().say({ type: 'restart', path: wanted })
  host.child().exit(0)
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  expect(host.child().argv).toEqual([wanted, 'bar'])
  host.child().hello()
  host.child().frame('bar', 116, 1)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'bar' })
  await ui.unmount()
})

for (const [what, first] of [
  ['a frame', { type: 'frame', text: 'too early', columns: 116, rows: 1 }],
  ['a notice', { type: 'notice', text: 'gamebar: not drawn' }],
  ['a stuck keepalive', { type: 'keepalive', stuck_ms: 6_000 }],
  ['no JSON', undefined],
] as const) {
  test(`a child whose first line is ${what} draws one notice line, also after a hello`, async ($, on) => {
    const host = fakeHost(on)
    const ui = await $.ui.mount(statusLine())
    await settle(host)
    const child = host.child()
    if (first) child.say(first)
    else child.write('Usage: other-program [options]\n')
    await settle(host)
    const notice = "claude-game-bar: the bar's binary does not speak the protocol of the bar's mod; update both"
    expect(await answer(host, ui)).toEqual({ text: notice })
    child.hello()
    child.frame('bar', 116, 1)
    await settle(host)
    expect(await answer(host, ui)).toEqual({ text: notice })

    // Latched: it is not started again until the mod reloads.
    child.exit()
    await settle(host)
    await host.clock.advance(60_000)
    expect(host.children).toHaveLength(1)
    expect(await answer(host, ui)).toEqual({ text: notice })
    await ui.unmount()
  })
}

test('a protocol notice the host refuses to store is stored again', async ($, on) => {
  const host = fakeHost(on)
  let refusals = 0
  on('state.set', ($, e, next) => {
    if (refusals > 0 && e.plugin === 'game-bar' && e.key === 'view') {
      refusals -= 1
      return { deny: 'a render hook is drawing' } as never
    }
    return next(e)
  })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  refusals = 1
  host.child().hello(2)
  await settle(host)
  expect(refusals).toBe(0)
  await host.clock.advance(1_000)
  await settle(host)
  expect(await answer(host, ui)).toMatchObject({ text: expect.stringContaining('speaks protocol 1 and its binary 2') })
  await ui.unmount()
})

for (const isStuck of [false, true]) test(`a child whose first line${isStuck ? ', after a stuck keepalive,' : ''} names the wanted binary hands over to it`, async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const wanted = '/opt/gamebar/bin/4.0.0-alpha.0-0123456789/claude-game-bar'
  if (isStuck) host.child().say({ type: 'keepalive', stuck_ms: 6_000 })
  host.child().say({ type: 'restart', path: wanted })
  host.child().exit(0)
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  expect(host.child().argv).toEqual([wanted, 'bar'])
  host.child().hello()
  host.child().frame('bar', 116, 1)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'bar' })
  await ui.unmount()
})

test("the child's notice replaces the frame until a frame arrives", async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello()
  child.say({ type: 'notice', text: 'gamebar: the bar cannot be drawn' })
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'gamebar: the bar cannot be drawn' })
  child.frame('bar', 116, 1)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'bar' })
  await ui.unmount()
})

test('a notice of several lines is drawn as one line', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello()
  child.say({ type: 'notice', text: 'gamebar: the bar cannot be drawn\r\n  the skin failed to load\n' })
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'gamebar: the bar cannot be drawn the skin failed to load' })
  await ui.unmount()
})

test('a refused start with a message of several lines is drawn as one line', async ($, on) => {
  const host = fakeHost(on, { refuse: 'blocked by policy\nask your admin' })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const drawn = (await answer(host, ui)) as { text: string }
  expect(drawn.text).toContain('claude-game-bar: the bar did not start')
  expect(drawn.text).toContain('ask your admin')
  expect(drawn.text.includes('\n')).toBe(false)
  await ui.unmount()
})
