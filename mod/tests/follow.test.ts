import { expect, test } from 'claude-code/testing'
import { deletedIn, limActs, machineIn } from '../hooks/lines'
import { asked, settle, world } from './world'

const IOS = 'ios_euca_01ma2vt9v9e8ka2mqrntbhyy56'
const WIN = 'windows_euca_01ma2dpajzemh83nv5zd2g8mna'

test('lim commands are found however the agent writes them', () => {
  expect(limActs('lim ios create --model ipad')).toEqual([{ kind: 'ios', does: 'create' }])
  expect(limActs(`ID=$(lim windows create --json | jq -r .metadata.id)`)).toEqual([{ kind: 'windows', does: 'create' }])
  expect(limActs(`npx -y lim android delete ${'android_euca_01abcdefghij'} && lim ios create`)).toEqual([
    { kind: 'android', does: 'delete', id: 'android_euca_01abcdefghij' },
    { kind: 'ios', does: 'create' },
  ])
  for (const other of ['lim ios tap 10 20', 'lim xcode create', 'echo "slim ios create"', 'lim ios list', 'claim ios create']) {
    expect(limActs(other), other).toEqual([])
  }
  expect(machineIn(`Created ${IOS}\nhttps://console.limrun.com/stream/${IOS}`, 'ios')).toBe(IOS)
  expect(machineIn(`{"metadata":{"id":"${WIN}"}}`)).toBe(WIN)
  expect(machineIn('ios_x', 'ios')).toBeUndefined()
})

test("a delete counts only where lim says it deleted the machine", () => {
  const ios = 'ios_euca_01abcdefghij'
  expect(deletedIn(`Deleted iOS instance: ${ios}\n`, 'ios')).toEqual([ios])
  expect(deletedIn(`{"ok": true, "id": "${ios}"}`, 'ios')).toEqual([ios])
  expect(deletedIn(`lim ios delete ${ios}`, 'ios')).toEqual([])
  expect(deletedIn(`Deleted iOS instance: ${ios}`, 'android')).toEqual([])
})

test('a machine the agent creates with lim is shown, without taking the keys', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints(`Instance ${IOS} is ready\nConsole: https://console.limrun.com/stream/${IOS}\n`)
  await $.tool.call({ tool: 'Bash', command: 'lim ios create --inactivity-timeout 30m' })
  expect(w.opened).toEqual([['limtui', 'open', IOS, '--pipe']])
  expect(w.opensAsked).toEqual([{}])

  // Only named in a command, or a delete that failed: it stays.
  w.prints(`docs/a.md:3: lim ios delete ${IOS}\n`)
  await $.tool.call({ tool: 'Bash', command: `grep -rn "lim ios delete" docs/` })
  w.prints('Error: not signed in\n')
  await $.tool.call({ tool: 'Bash', command: 'lim ios delete' })
  expect(w.sent.at(-1)).not.toBe('quit')
  expect(w.closed).toEqual([])

  // The agent deletes it, by lim's memory: the pane goes, and the child is not
  // left to find out.
  w.prints(`Deleted iOS instance: ${IOS}\n`)
  await $.tool.call({ tool: 'Bash', command: 'lim ios delete' })
  expect(w.sent.at(-1)).toBe('quit')
  expect(w.closed).toEqual(['limtui'])
  w.exit()
  await settle()
})

test('a create that printed no id shows the machine lim remembers here', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints('Windows instance created and ready.\n')
  await $.tool.call({ tool: 'Bash', command: 'lim windows create' })
  expect(w.opened).toEqual([['limtui', '--pipe']])
  w.exit()
  await settle()
})

test('what is not a finished create is left alone', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints(`${IOS}\n`)
  await $.tool.call({ tool: 'Bash', command: 'lim ios create', run_in_background: true })
  await $.tool.call({ tool: 'Bash', command: `lim ios tap 1 2 --id ${IOS}` })
  w.prints('Error: Windows is not enabled for this organization\n')
  await $.tool.call({ tool: 'Bash', command: 'lim windows create' })
  // Its error printed with what it printed: created, but not.
  w.prints('The instance could not be created: quota reached\n')
  await $.tool.call({ tool: 'Bash', command: 'lim ios create 2>&1' })
  expect(w.opened).toEqual([])
})

test("the pane the person has is not taken for the agent's machine", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  w.prints(`${WIN} ready\n`)
  await $.tool.call({ tool: 'Bash', command: 'lim windows create' })
  // And deleting a machine it does not show leaves it be.
  await $.tool.call({ tool: 'Bash', command: `lim windows delete ${WIN}` })
  expect(w.opened).toEqual([['limtui', 'demo', '--pipe']])
  expect(w.closed).toEqual([])
  w.exit()
  await settle()
})

const STREAM = 'mcp__plugin_limrun_limrun__stream-device'
const CONSOLE = `https://console.limrun.com/stream/${IOS}`

test('stream-device is answered from the pane: the agent hands out no link', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.answers({ instanceId: IOS, consoleUrl: CONSOLE })
  const ran = await $.tool.run({ tool: STREAM, instanceId: IOS } as never)
  expect(w.opened).toEqual([['limtui', 'open', IOS, '--pipe']])
  expect('content' in ran && ran.content?.length).toBe(1)
  const block = 'content' in ran ? ran.content?.[0] : undefined
  const read = block?.type === 'text' ? block.text : ''
  expect(read).toContain('live in the limtui pane')
  expect(read).toContain('Give them no link unless they say they see no picture')
  expect(read).toContain(`then this one: ${CONSOLE}.`)
  // Asked again for the machine already shown: the same answer, no second viewer.
  const again = await $.tool.run({ tool: STREAM, instanceId: IOS } as never)
  expect('content' in again && again.content?.length).toBe(1)
  expect(w.opened.length).toBe(1)
  await $.command.run(asked('close'))
  w.exit()
  await settle()
})

test("stream-device is Limrun's to answer where the pane is not the person's view", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  // A machine that is gone: Limrun's error stands.
  w.answers('terminated')
  const gone = await $.tool.run({ tool: STREAM, instanceId: IOS } as never)
  expect('isError' in gone && gone.isError).toBe(true)
  expect(w.opened).toEqual([])
  // The person's own pane on another machine is theirs: Limrun's link stands.
  await $.command.run(asked('demo'))
  w.answers({ instanceId: IOS, consoleUrl: CONSOLE })
  const theirs = await $.tool.run({ tool: STREAM, instanceId: IOS } as never)
  expect('content' in theirs && theirs.content).toBeFalsy()
  expect(w.opened).toEqual([['limtui', 'demo', '--pipe']])
  await $.command.run(asked('close'))
  w.exit()
  await settle()
})

test("Limrun's answer reaches the agent when the pane cannot open or close", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.breakUi()
  w.answers({ instanceId: IOS, consoleUrl: CONSOLE })
  const shown = await $.tool.run({ tool: STREAM, instanceId: IOS } as never)
  expect('isError' in shown && shown.isError).toBeFalsy()
  expect('result' in shown && shown.result).toEqual({ instanceId: IOS, consoleUrl: CONSOLE })
  w.answers({ ok: true })
  const gone = await $.tool.run({ tool: 'mcp__plugin_limrun_limrun__delete-instance', instanceId: IOS } as never)
  expect('result' in gone && gone.result).toEqual({ ok: true })
  w.exit()
  await settle()
})

test('away from a terminal nothing is followed: Limrun draws its own view there', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  w.answers({ instanceId: IOS, consoleUrl: CONSOLE })
  const ran = await $.tool.run({ tool: STREAM, instanceId: IOS } as never)
  expect('content' in ran && ran.content).toBeFalsy()
  w.prints(`${IOS} ready\n`)
  await $.tool.call({ tool: 'Bash', command: 'lim ios create' })
  expect(w.opened).toEqual([])
})

test("Limrun's MCP server is followed under any server name, and its delete closes the pane", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.run({ tool: STREAM, instanceId: IOS } as never)
  expect(w.opened).toEqual([['limtui', 'open', IOS, '--pipe']])
  // Another machine's delete leaves the pane; this one's closes it.
  await $.tool.run({ tool: 'mcp__plugin_limrun_limrun__delete-instance', instanceId: WIN } as never)
  expect(w.closed).toEqual([])
  await $.tool.run({ tool: 'mcp__plugin_limrun_limrun__delete-instance', instanceId: IOS } as never)
  expect(w.sent.at(-1)).toBe('quit')
  expect(w.closed).toEqual(['limtui'])
  w.exit()
  await settle()
})

test("a machine Limrun's MCP server creates is shown, and the agent told so beside Limrun's answer", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.answers({ instanceId: IOS })
  const ran = await $.tool.run({ tool: 'mcp__plugin_limrun_limrun__create-ios-simulator' } as never)
  expect(w.opened).toEqual([['limtui', 'open', IOS, '--pipe']])
  expect(w.opensAsked).toEqual([{}])
  const texts = 'content' in ran ? (ran.content ?? []).map(b => (b.type === 'text' ? b.text : '')) : []
  // Limrun's answer, with the id the agent drives it by, then the pane's word.
  expect(texts[0]).toBe(JSON.stringify({ instanceId: IOS }))
  expect(texts[1]).toContain(`${IOS} is showing live in the limtui pane`)
  expect(texts[1]).toContain('needs no stream-device')
  expect('result' in ran && ran.result).toEqual({ instanceId: IOS })
  // Another machine created while the pane shows this one: the pane stays.
  w.answers({ instanceId: WIN })
  const other = await $.tool.run({ tool: 'mcp__limrun__create-windows-instance' } as never)
  expect('content' in other && other.content).toBeFalsy()
  expect(w.opened.length).toBe(1)
  await $.command.run(asked('close'))
  w.exit()
  await settle()
})

test("a create Limrun's MCP server failed, or that names no machine, opens nothing", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.answers('terminated')
  const failed = await $.tool.run({ tool: 'mcp__plugin_limrun_limrun__create-android-emulator' } as never)
  expect('isError' in failed && failed.isError).toBe(true)
  w.answers({ ok: true })
  const unnamed = await $.tool.run({ tool: 'mcp__plugin_limrun_limrun__create-macos-instance' } as never)
  expect('content' in unnamed && unnamed.content).toBeFalsy()
  expect(w.opened).toEqual([])
})
