// 4.0 draws under the prompt through the mod alone: a statusLine command's output never passes.
import { expect, test } from 'claude-code/testing'

import { BRIDGE, answer, fakeHost, settle, statusLine } from './fake'

const COMMAND_OUTPUT = 'row 1\nrow 2'

test("the child's frame is drawn whatever a statusLine command printed", async ($, on) => {
  const host = fakeHost(on, { statusLine: { type: 'command', command: `"${BRIDGE}" tick` } })
  const target = statusLine(116, 5)
  const ui = await $.ui.mount({ ...target, props: { ...target.props, text: COMMAND_OUTPUT } })
  await settle(host)
  expect(await answer(host, ui, { columns: 116, maxRows: 5, text: COMMAND_OUTPUT } as never)).toEqual({ empty: true })
  host.child().hello()
  host.child().frame('mod bar', 116, 1, 'under_prompt_command')
  await settle(host)
  expect(await answer(host, ui, { columns: 116, maxRows: 5, text: COMMAND_OUTPUT } as never)).toEqual({
    text: 'mod bar',
  })
  await ui.unmount()
})
