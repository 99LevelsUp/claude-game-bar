// Bridge warnings go to keyed bar toasts while the bar keeps its rows.
import { expect, test } from 'claude-code/testing'

import { answer, fakeHost, settle, statusLine } from './fake'

test('a render error says why in a toast while the last frame stays drawn', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame('bar', 116, 1)
  child.say({ type: 'error', text: 'gamebar: the skin failed to draw' })
  await settle(host)
  expect(host.toasts.map(t => t.text)).toEqual(['gamebar: the skin failed to draw'])
  expect(await answer(host, ui)).toEqual({ text: 'bar' })
  await ui.unmount()
})

test('each distinct warning raises one keyed toast per bridge, removed when that bridge ends', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame('bar', 116, 1)
  child.say({ type: 'warning', text: 'gamebar: the endpoint is held by another user' })
  child.say({ type: 'warning', text: 'gamebar: the endpoint is held by another user' })
  child.say({ type: 'warning', text: 'gamebar: a second warning' })
  child.frame('bar 2', 116, 1)
  await settle(host)

  expect(host.toasts.map(t => t.text)).toEqual([
    'gamebar: the endpoint is held by another user',
    'gamebar: a second warning',
  ])
  const keys = host.toasts.map(t => t.key)
  expect(keys[0]).toMatch(/^[A-Za-z0-9_-]{1,64}$/)
  expect(keys[0]).not.toBe(keys[1])
  // The bar keeps its rows: the warning is not drawn in the status line.
  expect(await answer(host, ui)).toEqual({ text: 'bar 2' })

  // The warning clears with the bridge that raised it.
  child.exit()
  await settle(host)
  // The engine hands a removal on as a blank text under the warning's key.
  expect(host.toasts.slice(2).map(t => ({ text: t.text ?? '', key: t.key }))).toEqual([
    { text: '', key: keys[0] },
    { text: '', key: keys[1] },
  ])

  // The next bridge raises a warning that still holds once more.
  await host.clock.advance(1_000)
  await settle(host)
  host.child().hello()
  host.child().say({ type: 'warning', text: 'gamebar: the endpoint is held by another user' })
  await settle(host)
  expect(host.toasts.at(-1)).toEqual({ text: 'gamebar: the endpoint is held by another user', key: keys[0] })
  await ui.unmount()
})
