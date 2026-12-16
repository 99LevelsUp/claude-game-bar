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
