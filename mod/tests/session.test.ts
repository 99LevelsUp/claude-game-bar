// Session data the shim forwards after the bridge's start.
import { expect, test } from 'claude-code/testing'

import { fakeHost, settle, statusLine } from './fake'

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

test('effort and output style are sent once per change, and again to a new bridge', async ($, on) => {
  const host = fakeHost(on)
  on('classic.Stop', () => ({}) as never)
  on('prompt.compose', ($, e) => e as never)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await $.classic.Stop({ stop_hook_active: false, effort: { level: 'high' } } as never)
  await $.classic.Stop({ stop_hook_active: false, effort: { level: 'high' } } as never)
  const compose = {
    model: 'claude-opus-5-5',
    promptModel: 'claude-opus-5-5',
    surfaces: [],
    tools: [],
    outputStyle: { name: 'Explanatory', isKeepingCodingInstructions: true },
    traits: [],
    sections: [],
  } as never
  await $.prompt.compose(compose)
  await $.prompt.compose(compose)
  await settle(host)
  const first = host.child().sent.filter(l => l.type === 'effort' || l.type === 'outputStyle')
  expect(first).toEqual([
    { type: 'effort', level: 'high' },
    { type: 'outputStyle', name: 'Explanatory' },
  ])

  host.child().exit()
  await settle(host)
  await host.clock.advance(1_000)
  await settle(host)
  expect(host.children).toHaveLength(2)
  const again = host.child(1).sent.filter(l => l.type === 'effort' || l.type === 'outputStyle')
  expect(again).toEqual(first)
  await ui.unmount()
})

test('after /clear the new session id is sent', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  host.sessionId = 'session-2'
  await $.session.end({ reason: 'clear', sessionId: 'session-1', resume: { id: 'session-1' } } as never)
  await settle(host)
  const sessions = host.child().sent.filter(l => l.type === 'session')
  expect(sessions.at(-1)).toMatchObject({ type: 'session', id: 'session-2' })
  await ui.unmount()
})
