// `/game-bar`: the shim hands what was typed to the bar and shows what the bar answers.
import type { CommandRunResult } from 'claude-code'
import { expect, test } from 'claude-code/testing'

import { type FakeChild, fakeHost, type Host, liveChild, settle, statusLine } from './fake'

const run = ($: { command: { run: (input: never) => Promise<CommandRunResult> } }, args: string) =>
  $.command.run({
    command: 'game-bar',
    args,
    origin: { kind: 'composer' },
    presentation: { isFullscreen: false, columns: 116 },
  } as never)

const commands = (child: FakeChild) => child.sent.filter(l => l.type === 'command')

async function greeted(host: Host): Promise<FakeChild> {
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame('bar', 116, 1)
  await settle(host)
  return child
}

test('the command is registered once, and runs while a turn is in flight', async ($, on) => {
  const host = fakeHost(on)
  await $.session.start({ cwd: '/w/p', surface: 'terminal', isInteractive: true } as never)
  expect(host.registered.map(c => ({ name: c.name, immediate: c.immediate }))).toEqual([
    { name: 'game-bar', immediate: true },
  ])
})

test('what was typed goes to the bar, and its answer is shown to the person alone', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  const first = run($, 'skin list')
  const second = run($, 'skin  set doom title a  b')
  await settle(host)
  const sent = commands(child)
  expect(sent.map(l => l.args)).toEqual(['skin list', 'skin  set doom title a  b'])
  expect(sent[0]?.id).not.toBe(sent[1]?.id)
  // Each answer goes to its own question, whatever the order, and one that nobody asked to none.
  child.say({ type: 'reply', id: 999_999, text: 'nobody' })
  child.say({ type: 'reply', id: sent[1]?.id, text: 'set' })
  child.say({ type: 'reply', id: sent[0]?.id, text: 'a\nb' })
  await settle(host)
  expect(await first).toEqual({ text: 'a\nb', isTextDisplayOnly: true })
  expect(await second).toEqual({ text: 'set', isTextDisplayOnly: true })
  await ui.unmount()
})

test('a bar that does not answer in 3 s is given up', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  let text: string | undefined
  const asked = run($, 'skin list').then(r => (text = r.text))
  await settle(host)
  await host.clock.advance(2_900)
  await settle(host)
  expect(text).toBe(undefined)
  await host.clock.advance(200)
  await settle(host)
  await asked
  expect(text).toBe('claude-game-bar: the bar did not answer')
  // An answer that comes after all is dropped.
  child.say({ type: 'reply', id: commands(child)[0]?.id, text: 'late' })
  await settle(host)
  expect(host.toasts).toEqual([])
  await ui.unmount()
})

test('a bar that ends, or none, is told at once', async ($, on) => {
  const host = fakeHost(on)
  expect((await run($, 'skin list')).text).toBe('claude-game-bar: no bar is running in this session')
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  const asked = run($, 'skin list')
  await settle(host)
  child.exit()
  await settle(host)
  expect((await asked).text).toBe('claude-game-bar: the bar did not answer')
  // The next bar is asked anew, and never what the last one was.
  const next = await liveChild(host)
  await settle(host)
  expect(commands(next)).toEqual([])
  await ui.unmount()
})

test('without a binary the command says what the status line says', async ($, on) => {
  const host = fakeHost(on, { bridgePath: null })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  expect((await run($, 'skin list')).text).toContain('no bar binary is set up')
  await ui.unmount()
})

test('what came of a download is a toast, each time', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(statusLine())
  const child = await greeted(host)
  child.say({ type: 'result', text: 'doom is the skin now' })
  child.say({ type: 'result', text: 'doom is the skin now' })
  await settle(host)
  expect(host.toasts).toEqual([
    { text: 'doom is the skin now', key: undefined },
    { text: 'doom is the skin now', key: undefined },
  ])
  await ui.unmount()
})
