// When the bar's child starts, and what it is sent first.
import { expect, test } from 'claude-code/testing'

import { BRIDGE, answer, fakeHost, settle, statusLine } from './fake'

test('session.start alone starts no child; the first status line ask starts one', async ($, on) => {
  const host = fakeHost(on)
  await $.session.start({ cwd: '/w/p', surface: 'terminal', isInteractive: true } as never)
  await host.clock.advance(5_000)
  expect(host.children).toHaveLength(0)

  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect(host.children).toHaveLength(1)
  expect(host.child().argv).toEqual([BRIDGE, 'bar'])

  // Further asks start no second child while the first lives.
  await answer(host, ui)
  await answer(host, ui)
  expect(host.children).toHaveLength(1)
  await ui.unmount()
})

test('a new child is sent hello, the site, the session, the env, the usage, the settings, then the start', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine(116, 5))
  await settle(host)
  const sent = host.child().sent
  expect(sent[0]).toEqual({ type: 'hello', protocol: 1, version: '4.0.0-beta.5', hangs: 0 })
  expect(sent[1]).toEqual({ type: 'site', columns: 116, maxRows: 5 })
  expect(sent[2]).toEqual({
    type: 'session',
    id: 'session-1',
    cwd: '/w/p',
    transcriptPath: '/t.jsonl',
    model: 'Opus 5.5',
    repo: null,
  })
  expect(sent[3]).toMatchObject({ type: 'env', env: { GAMEBAR_SKIN: 'doom', GAMEBAR_GLYPHS: null } })
  expect(sent[3]?.env).not.toHaveProperty('GAMEBAR_THEME')
  expect(sent[4]).toMatchObject({ type: 'usage', usage: { context: { window: 1_000_000 } } })
  expect(sent[5]).toEqual({ type: 'savedEfforts', sources: [] })
  expect(sent[6]).toEqual({ type: 'outputStyle', name: null })
  expect(sent[7]).toEqual({ type: 'event', name: 'SessionStart', ev: {} })

  // A changed site is sent once; the same site again is not.
  await answer(host, ui, { columns: 90, maxRows: 3 })
  await answer(host, ui, { columns: 90, maxRows: 3 })
  expect(sent.filter(l => l.type === 'site')).toEqual([
    { type: 'site', columns: 116, maxRows: 5 },
    { type: 'site', columns: 90, maxRows: 3 },
  ])
  await ui.unmount()
})

test('a status line drawn on no terminal starts no child', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount({ ...statusLine(), surface: 'desktop' } as never)
  await settle(host)
  await host.clock.advance(5_000)
  expect(host.children).toHaveLength(0)
  await ui.unmount()
})
