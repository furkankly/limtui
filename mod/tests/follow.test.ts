import { expect, test } from 'claude-code/testing'
import { limActs, machineIn } from '../hooks/lines'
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

test('a machine the agent creates with lim is shown, without taking the keys', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints(`Instance ${IOS} is ready\nConsole: https://console.limrun.com/stream/${IOS}\n`)
  await $.tool.call({ tool: 'Bash', command: 'lim ios create --inactivity-timeout 30m' })
  expect(w.opened).toEqual([['sidescreen', 'open', IOS, '--pipe']])
  expect(w.opensAsked).toEqual([{}])

  // The agent deletes it, by lim's memory: the pane goes, and the child is not
  // left to find out.
  await $.tool.call({ tool: 'Bash', command: 'lim ios delete' })
  expect(w.sent.at(-1)).toBe('quit')
  expect(w.closed).toEqual(['sidescreen'])
  w.exit()
  await settle()
})

test('a create that printed no id shows the machine lim remembers here', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints('Windows instance created and ready.\n')
  await $.tool.call({ tool: 'Bash', command: 'lim windows create' })
  expect(w.opened).toEqual([['sidescreen', '--pipe']])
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
  expect(w.opened).toEqual([['sidescreen', 'demo', '--pipe']])
  expect(w.closed).toEqual([])
  w.exit()
  await settle()
})

test("Limrun's MCP tools are followed under any server name", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'mcp__plugin_limrun_limrun__stream-device', instanceId: IOS } as never)
  expect(w.opened).toEqual([['sidescreen', 'open', IOS, '--pipe']])
  // Another machine's delete leaves the pane; this one's closes it.
  await $.tool.call({ tool: 'mcp__plugin_limrun_limrun__delete-instance', instanceId: WIN } as never)
  expect(w.closed).toEqual([])
  await $.tool.call({ tool: 'mcp__plugin_limrun_limrun__delete-instance', instanceId: IOS } as never)
  expect(w.sent.at(-1)).toBe('quit')
  expect(w.closed).toEqual(['sidescreen'])
  w.exit()
  await settle()
})

test('an MCP create is followed by the id it answered', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.answers({ content: [{ type: 'text', text: JSON.stringify({ instanceId: WIN, state: 'ready' }) }] })
  await $.tool.call({ tool: 'mcp__plugin_limrun_limrun__create-windows-instance' } as never)
  expect(w.opened).toEqual([['sidescreen', 'open', WIN, '--pipe']])
  await $.command.run(asked('close'))
  w.exit()
  await settle()
})
