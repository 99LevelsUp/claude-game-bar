// Session data the shim forwards, and a child per session id.
import { expect, test } from 'claude-code/testing'

import { answer, fakeHost, liveChild, passAlive, settle, statusLine } from './fake'

test('session.measure sends the usage again', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const before = host.child().sent.filter(l => l.type === 'usage').length
  await $.session.measure({ context: { window: 1_000_000 }, rateLimits: [], changed: ['context'] } as never)
  await settle(host)
  expect(host.child().sent.filter(l => l.type === 'usage').length).toBe(before + 1)
  await ui.unmount()
})

test('the output style comes from the settings, once per change, and again to a new child', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  host.child().hello()
  host.settings.outputStyle = 'Explanatory'
  // The settings are read again with the usage, every 15 s.
  await passAlive(host, 32)
  const first = host.child().sent.filter(l => l.type === 'outputStyle')
  expect(first).toEqual([
    { type: 'outputStyle', name: null },
    { type: 'outputStyle', name: 'Explanatory' },
  ])

  host.child().exit()
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  const again = host.child(1).sent.filter(l => l.type === 'outputStyle')
  expect(again).toEqual([{ type: 'outputStyle', name: 'Explanatory' }])
  await ui.unmount()
})

test('the saved effort levels are sent by source, once per change', async ($, on) => {
  const host = fakeHost(on)
  Object.assign(host.settings, { effortLevel: 'high', modelSettings: { 'claude-opus-5-5': { effortLevel: 'low' }, other: {} } })
  host.sources.project = { effortLevel: 'max' }
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  host.child().hello()
  const user = { source: 'user', level: 'high', models: { 'claude-opus-5-5': 'low' } }
  const sent = () => host.child().sent.filter(l => l.type === 'savedEfforts').map(l => l.sources)
  expect(sent()).toEqual([[{ source: 'project', level: 'max', models: {} }, user]])
  host.sources = {}
  await passAlive(host, 32)
  expect(sent().slice(1)).toEqual([[user]])
  await ui.unmount()
})

test("a new session id ends the old child's input and starts a child for the new id", async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const old = host.child()
  old.hello()
  await settle(host)

  // No event says so: the next liveness tick sees the id change.
  host.sessionId = 'session-2'
  await host.clock.advance(1_000)
  await settle(host)
  expect(old.isEnded).toBe(true)
  expect(old.sent.filter(l => l.type === 'session').every(l => l.id === 'session-1')).toBe(true)
  const next = await liveChild(host)
  expect(next).not.toBe(old)
  expect(next.sent.find(l => l.type === 'session')).toMatchObject({ id: 'session-2' })
  await ui.unmount()
})

test("a new session never draws the old session's frame", async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const old = host.child()
  old.hello()
  old.frame('session one', 116, 1)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'session one' })

  host.sessionId = 'session-2'
  await host.clock.advance(1_000)
  await settle(host)
  // The new child greets and keeps alive, but has drawn nothing yet.
  const next = await liveChild(host)
  next.hello()
  next.say({ type: 'keepalive' })
  await settle(host)
  expect(await answer(host, ui)).toEqual({ empty: true })
  next.frame('session two', 116, 1)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'session two' })
  await ui.unmount()
})

test('a line the old child sent just before it was replaced does not stop the new one', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const old = host.child()

  // The mod has read the line, no hello, and is held before it judges it.
  let release = () => {}
  host.nowGate = new Promise<void>(resolve => (release = resolve))
  old.frame('too early', 116, 1)
  await settle(host)
  expect(host.nowGate).toBe(undefined)
  host.sessionId = 'session-2'
  await $.session.end({ reason: 'clear', sessionId: 'session-1', resume: { id: 'session-1' } } as never)
  await settle(host)
  expect(old.isEnded).toBe(true)
  release()
  await settle(host)

  const next = await liveChild(host)
  next.hello()
  next.frame('session two', 116, 1)
  await settle(host)
  expect(await answer(host, ui)).toEqual({ text: 'session two' })
  await ui.unmount()
})

test('/clear starts one new child, however many signals see the new id', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  host.child().hello()
  await settle(host)
  host.sessionId = 'session-2'
  await $.session.end({ reason: 'clear', sessionId: 'session-1', resume: { id: 'session-1' } } as never)
  await settle(host)
  for (let i = 0; i < 5; i++) {
    await host.clock.advance(1_000)
    await settle(host)
    for (const c of host.children.slice(1)) c.say({ type: 'keepalive' })
    await settle(host)
  }
  expect(host.children.filter(c => c.sent.some(l => l.type === 'session' && l.id === 'session-2'))).toHaveLength(1)
  await ui.unmount()
})

test('an end the mod does not know is taken as a possible new id, not as the end', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello()
  await settle(host)
  await $.session.end({ reason: 'some_future_reason', sessionId: 'session-1', resume: { id: 'session-1' } } as never)
  await settle(host)
  expect(child.isEnded).toBe(false)
  expect(host.children).toHaveLength(1)
  await ui.unmount()
})

test('the session ending another way ends the child and starts none', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello()
  await settle(host)
  await $.session.end({ reason: 'prompt_input_exit', sessionId: 'session-1', resume: { id: 'session-1' } } as never)
  await settle(host)
  expect(child.isEnded).toBe(true)
  await host.clock.advance(60_000)
  await settle(host)
  expect(host.children).toHaveLength(1)
  await ui.unmount()
})
