// The events the mod forwards, made from its own events as 3.x's hooks journalled them.
import { expect, test } from 'claude-code/testing'

import { fakeHost, liveChild, settle, statusLine } from './fake'
import type { Host } from './fake'

const events = (host: Host) =>
  host
    .child()
    .sent.filter(l => l.type === 'event' && l.name !== 'SessionStart')
    .map(l => ({ name: l.name as string, ev: l.ev as Record<string, unknown> }))

async function started(host: Host) {
  host.child().hello()
  await settle(host)
}

test('a tool call sends PreToolUse, then PostToolUse, with the cut-down input', async ($, on) => {
  const host = fakeHost(on)
  on('tool.call', () => ({ result: { ok: true } }) as never)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await started(host)
  await $.tool.call({ tool: 'Agent', subagent_type: 'Explore', description: 'look', prompt: 'p' } as never)
  await settle(host)
  expect(events(host)).toEqual([
    { name: 'PreToolUse', ev: { tool_name: 'Agent', tool_input: { subagent_type: 'Explore', description: 'look' } } },
    { name: 'PostToolUse', ev: { tool_name: 'Agent', tool_input: { subagent_type: 'Explore', description: 'look' } } },
  ])
  await ui.unmount()
})

test("a write tool's body never goes to the child", async ($, on) => {
  const host = fakeHost(on)
  on('tool.call', () => ({ result: {} }) as never)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await started(host)
  await $.tool.call({ tool: 'Write', file_path: '/w/p/a.txt', content: 'a very long body' } as never)
  await settle(host)
  expect(JSON.stringify(host.child().sent)).not.toContain('a very long body')
  expect(events(host).map(e => e.ev)).toEqual([{ tool_name: 'Write' }, { tool_name: 'Write' }])
  await ui.unmount()
})

test('a tool call inside a subagent sends its agent id', async ($, on) => {
  const host = fakeHost(on)
  on('tool.call', () => ({ result: {} }) as never)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await started(host)
  await $.tool.call({ tool: 'Bash', command: 'ls', agentId: 'a1' } as never)
  await settle(host)
  expect(events(host).map(e => e.ev.agent_id)).toEqual(['a1', 'a1'])
  await ui.unmount()
})

test('a failed call and a refused one both send PostToolUseFailure', async ($, on) => {
  const host = fakeHost(on)
  let answer: unknown = { result: 'boom', isError: true }
  on('tool.call', () => answer as never)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await started(host)
  await $.tool.call({ tool: 'Bash', command: 'false' } as never)
  answer = { deny: 'the user said no' }
  await $.tool.call({ tool: 'Bash', command: 'rm x' } as never)
  await settle(host)
  expect(events(host).map(e => e.name)).toEqual(['PreToolUse', 'PostToolUseFailure', 'PreToolUse', 'PostToolUseFailure'])
  await ui.unmount()
})

test('a task created and a task completed send their task events', async ($, on) => {
  const host = fakeHost(on)
  on('tool.call', ($, e) => ((e as { tool: string }).tool === 'TaskCreate' ? { result: { task: { id: '7', subject: 'Fix it' } } } : { result: {} }) as never)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await started(host)
  await $.tool.call({ tool: 'TaskCreate', subject: 'Fix it', description: 'd' } as never)
  await $.tool.call({ tool: 'TaskUpdate', taskId: '7', status: 'completed' } as never)
  await settle(host)
  const list = events(host)
  expect(list.find(e => e.name === 'TaskCreated')).toEqual({ name: 'TaskCreated', ev: { task_id: '7', task_subject: 'Fix it' } })
  expect(list.find(e => e.name === 'TaskCompleted')).toEqual({ name: 'TaskCompleted', ev: { task_id: '7' } })
  await ui.unmount()
})

test("a call that ends after the session changed never reaches the new session's child", async ($, on) => {
  const host = fakeHost(on)
  let finishCall: () => void = () => undefined
  const held = new Promise<void>(resolve => (finishCall = resolve))
  on('tool.call', async () => {
    await held
    return { result: {} } as never
  })
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await started(host)
  const call = $.tool.call({ tool: 'Bash', command: 'sleep 9' } as never)
  await settle(host)
  host.sessionId = 'session-2'
  await host.clock.advance(1_000)
  await settle(host)
  const next = await liveChild(host)
  next.hello()
  await settle(host)
  finishCall()
  await call
  await settle(host)
  expect(next.sent.filter(l => l.type === 'event' && l.name !== 'SessionStart')).toEqual([])
  expect(host.child(0).sent.filter(l => l.name === 'PostToolUse')).toEqual([])
  await ui.unmount()
})

test('a call that started with no child never reaches the child started since', async ($, on) => {
  const host = fakeHost(on)
  let finishCall: () => void = () => undefined
  const held = new Promise<void>(resolve => (finishCall = resolve))
  on('tool.call', async () => {
    await held
    return { result: {} } as never
  })
  // No status line ask yet, so no child: the call starts unseen.
  const call = $.tool.call({ tool: 'Bash', command: 'sleep 9' } as never)
  await settle(host)
  expect(host.children).toHaveLength(0)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await started(host)
  finishCall()
  await call
  await settle(host)
  expect(events(host)).toEqual([])
  await ui.unmount()
})

test('a spawned subagent sends SubagentStart, its turn end SubagentStop, the main turn Stop', async ($, on) => {
  const host = fakeHost(on)
  on('agent.spawn', () => ({ model: 'haiku', agentId: 'a9' }) as never)
  on('turn.complete', () => ({ text: '' }) as never)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await started(host)
  await $.agent.spawn({ prompt: 'p', description: 'look', subagentType: 'Explore' } as never)
  const end = { answer: '', durationMs: 1, isAborted: false, turnId: 't' }
  await $.turn.complete({ ...end, reason: 'answer', agentId: 'a9' } as never)
  await $.turn.complete({ ...end, reason: 'answer' } as never)
  await $.turn.complete({ ...end, reason: 'error' } as never)
  await $.turn.complete({ ...end, reason: 'aborted', isAborted: true } as never)
  await settle(host)
  expect(events(host)).toEqual([
    { name: 'SubagentStart', ev: { agent_id: 'a9', agent_type: 'Explore' } },
    { name: 'SubagentStop', ev: { agent_id: 'a9' } },
    { name: 'Stop', ev: {} },
    { name: 'StopFailure', ev: {} },
  ])
  await ui.unmount()
})

test("the permission mode is the settings' default until a spawn names the live one", async ($, on) => {
  const host = fakeHost(on)
  host.settings.permissions = { defaultMode: 'plan' }
  on('tool.call', () => ({ result: {} }) as never)
  on('agent.spawn', () => ({ model: 'haiku', agentId: 'a9' }) as never)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  const start = host.child().sent.find(l => l.type === 'event' && l.name === 'SessionStart')
  expect(start).toMatchObject({ ev: { permission_mode: 'plan' } })
  await started(host)
  await $.agent.spawn({ prompt: 'p', description: 'd', subagentType: 'Explore', permissionMode: 'acceptEdits' } as never)
  await $.tool.call({ tool: 'Bash', command: 'ls' } as never)
  await settle(host)
  // The settings read again with the usage name the same default: the spawn's mode stands.
  for (let i = 0; i < 16; i++) {
    await host.clock.advance(1_000)
    host.child().say({ type: 'keepalive' })
    await settle(host)
  }
  await $.tool.call({ tool: 'Bash', command: 'ls' } as never)
  await settle(host)
  expect(events(host).filter(e => e.name === 'PreToolUse').map(e => e.ev.permission_mode)).toEqual(['acceptEdits', 'acceptEdits'])

  // A changed default in the settings is taken.
  host.settings.permissions = { defaultMode: 'auto' }
  for (let i = 0; i < 16; i++) {
    await host.clock.advance(1_000)
    host.child().say({ type: 'keepalive' })
    await settle(host)
  }
  await $.tool.call({ tool: 'Bash', command: 'ls' } as never)
  await settle(host)
  expect(events(host).filter(e => e.name === 'PreToolUse').at(-1)?.ev.permission_mode).toBe('auto')
  await ui.unmount()
})

test('a tool call goes on before the child has read its event', async ($, on) => {
  const host = fakeHost(on)
  on('tool.call', () => ({ result: {} }) as never)
  const ui = await $.ui.mount(statusLine())
  await settle(host)
  await started(host)
  let release = () => {}
  host.sendGate = new Promise<void>(resolve => (release = resolve))
  const answered = await $.tool.call({ tool: 'Bash', command: 'ls' } as never)
  expect(answered).toMatchObject({ result: {} })
  expect(events(host)).toEqual([])
  host.sendGate = undefined
  release()
  await settle(host)
  expect(events(host).map(e => e.name)).toEqual(['PreToolUse', 'PostToolUse'])
  await ui.unmount()
})
