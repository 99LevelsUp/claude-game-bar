// A skin that draws under the prompt through the statusLine command: its output passes unchanged.
import { expect, test } from 'claude-code/testing'

import { BRIDGE, answer, fakeHost, settle, statusLine } from './fake'

const COMMAND_OUTPUT = 'row 1\nrow 2\nrow 3\nrow 4\nrow 5\nrow 6'

const withText = (text: string) => {
  const target = statusLine(116, 5)
  return { ...target, props: { ...target.props, text } }
}

test('the under_prompt_command placement passes the command output through unchanged', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(withText(COMMAND_OUTPUT))
  await settle(host)
  host.child().hello()
  host.child().frame('mod rows', 116, 1, 'under_prompt_command')
  await settle(host)
  expect(await answer(host, ui, { columns: 116, maxRows: 5, text: COMMAND_OUTPUT } as never)).toEqual({
    text: COMMAND_OUTPUT,
  })
  expect(await ui.keepsBeneath()).toBe(true)
  await ui.unmount()
})

test('a frame that carries no placements keeps the command placement', async ($, on) => {
  const host = fakeHost(on)
  const ui = await $.ui.mount(withText(COMMAND_OUTPUT))
  await settle(host)
  const child = host.child()
  child.hello()
  child.frame('mod rows', 116, 1, 'under_prompt_command')
  await settle(host)
  // The bridge's frame for a site with no row to spare names no placements.
  child.say({ type: 'frame', text: '', columns: 116, rows: 0, placements: null, source: 'daemon' })
  await settle(host)
  expect(await answer(host, ui, { columns: 116, maxRows: 5, text: COMMAND_OUTPUT } as never)).toEqual({
    text: COMMAND_OUTPUT,
  })
  await ui.unmount()
})

test("settings naming this install's tick pass the command through until the bridge reports", async ($, on) => {
  const host = fakeHost(on, { statusLine: { type: 'command', command: `"${BRIDGE}" tick` } })
  const ui = await $.ui.mount(withText(COMMAND_OUTPUT))
  await settle(host)
  expect(host.children).toHaveLength(1)
  expect(await answer(host, ui, { columns: 116, maxRows: 5, text: COMMAND_OUTPUT } as never)).toEqual({
    text: COMMAND_OUTPUT,
  })

  // The bridge reports the mod placement: the shim answers its own frame.
  host.child().hello()
  host.child().frame('mod bar', 116, 1, 'under_prompt_mod')
  await settle(host)
  expect(await answer(host, ui, { columns: 116, maxRows: 5, text: COMMAND_OUTPUT } as never)).toEqual({
    text: 'mod bar',
  })
  await ui.unmount()
})

test("a statusLine command that is not this install's tick is not passed through", async ($, on) => {
  const host = fakeHost(on, { statusLine: { type: 'command', command: '/elsewhere/claude-game-bar tick' } })
  const ui = await $.ui.mount(withText(COMMAND_OUTPUT))
  await settle(host)
  expect(await answer(host, ui, { columns: 116, maxRows: 5, text: COMMAND_OUTPUT } as never)).toEqual({
    empty: true,
  })
  await ui.unmount()
})
