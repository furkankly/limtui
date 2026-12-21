import { expect, test } from 'claude-code/testing'
import { createdIn, deletedIn, limActs, machineIn } from '../hooks/lines'
import { asked, PANE, settle, world } from './world'

const IOS = 'ios_euca_01ma2vt9v9e8ka2mqrntbhyy56'
const OLD = 'ios_euca_01ma0ldma0ldma0ldma0ldma0ld'
const WIN = 'windows_euca_01ma2dpajzemh83nv5zd2g8mna'

/** What `lim ios create` prints, as lim 0.84 does. */
const created = (id: string) =>
  `Created a new iOS instance in 21.4s.\niOS Instance:\n  ID: ${id}\n  Console URL: https://console.limrun.com/stream/${id}\n  Region: eu\n  State: ready\n`

test('lim commands are found however the agent writes them', () => {
  expect(limActs('lim ios create --model ipad')).toEqual([{ kind: 'ios', does: 'create' }])
  // Its output taken by another command: it need not be in what the agent reads.
  for (const captured of [
    `ID=$(lim windows create --json | jq -r .metadata.id)`,
    `ID="$(lim windows create --quiet)"`,
    'lim windows create --json > machine.json',
    'echo `lim windows create --quiet`',
  ]) {
    expect(limActs(captured), captured).toEqual([{ kind: 'windows', does: 'create', isCaptured: true }])
  }
  expect(limActs(`npx -y lim android delete ${'android_euca_01abcdefghij'} && lim ios create`)).toEqual([
    { kind: 'android', does: 'delete', id: 'android_euca_01abcdefghij' },
    { kind: 'ios', does: 'create' },
  ])
  expect(limActs(`LIM_API_KEY=x sudo /usr/local/bin/lim ios delete ${IOS} 2>&1; (lim ios create --rm)`)).toEqual([
    { kind: 'ios', does: 'delete', id: IOS },
    { kind: 'ios', does: 'create' },
  ])
  for (const other of [
    'lim ios tap 10 20',
    'lim xcode create',
    'echo "slim ios create"',
    'lim ios list',
    'claim ios create',
    // Its words in quotes, as text: nothing runs them.
    `git commit -m "docs: lim ios create prints ${IOS}"`,
    `echo 'lim ios delete ${IOS}' # lim ios create`,
    `grep -rn "lim ios delete" docs/`,
    // A heredoc's lines are input, not commands.
    `git commit -F - <<'EOF'\ndocs: lim ios create prints ${IOS}\nEOF`,
    // Asked for its help, it does nothing.
    'lim ios create --help',
    'lim android delete -h',
  ]) {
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
  // `create --rm`, stopped.
  expect(deletedIn(`Instance running. Press Ctrl+C to stop and delete.\n${ios} is deleted\n`, 'ios')).toEqual([ios])
  expect(deletedIn(`lim ios delete ${ios}`, 'ios')).toEqual([])
  expect(deletedIn(`Delete with: lim ios delete ${ios}`, 'ios')).toEqual([])
  expect(deletedIn(`Deleted iOS instance: ${ios}`, 'android')).toEqual([])
})

test('a create is followed to the machine it printed it made', () => {
  expect(createdIn(created(IOS), 'ios')).toBe(IOS)
  // After a delete in the same command: not the one deleted.
  expect(createdIn(`Deleted iOS instance: ${OLD}\n${created(IOS)}`, 'ios')).toBe(IOS)
  // After a list, or before one: the one the create named.
  const list = `ID  Name  Region  State\n${OLD}  a  eu  ready\n`
  expect(createdIn(`${list}${created(IOS)}`, 'ios')).toBe(IOS)
  expect(createdIn(`${created(IOS)}${list}`, 'ios')).toBe(IOS)
  expect(createdIn(`Created Windows instance: ${WIN}\nDelete with: lim windows delete ${WIN}\n`, 'windows')).toBe(WIN)
  expect(createdIn(`{"metadata":{"id":"${IOS}"},"consoleUrl":"https://console.limrun.com/stream/${IOS}"}`, 'ios')).toBe(IOS)
  // `--quiet`: the one id.
  expect(createdIn(`${IOS}\n`, 'ios')).toBe(IOS)
  // Two ids, and nothing says which was made: neither.
  expect(createdIn(`${OLD}\n${IOS}\n`, 'ios')).toBeUndefined()
  // Made and deleted (`--rm`, stopped): none.
  expect(createdIn(`${created(IOS)}${IOS} is deleted\n`, 'ios')).toBeUndefined()
  expect(createdIn(`Deleted iOS instance: ${IOS}\n`, 'ios')).toBeUndefined()
})

test('a machine the agent creates with lim is shown, without taking the keys', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints(created(IOS))
  await $.tool.call({ tool: 'Bash', command: 'lim ios create --inactivity-timeout 30m' })
  expect(w.opened).toEqual([['limtui', 'open', IOS, '--pipe']])
  expect(w.opensAsked).toEqual([{}])
  // The pane draws, and tells the child its room.
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect(w.sent).toContain('room 40 32 10 20')

  // Only named in a command, or a delete that failed: it stays.
  w.prints(`docs/a.md:3: lim ios delete ${IOS}\n`)
  await $.tool.call({ tool: 'Bash', command: `grep -rn "lim ios delete" docs/` })
  w.prints('Error: not signed in\n')
  await $.tool.call({ tool: 'Bash', command: 'lim ios delete' })
  expect(w.sent).not.toContain('quit')
  expect(w.closed).toEqual([])

  // The agent deletes it, by lim's memory: the pane goes, and the child is not
  // left to find out.
  w.prints(`Deleted iOS instance: ${IOS}\n`)
  await $.tool.call({ tool: 'Bash', command: 'lim ios delete' })
  expect(w.sent.at(-1)).toBe('quit')
  expect(w.closed).toEqual(['limtui'])
  w.exit()
  await settle()
  await ui.unmount()
})

test('a create after a delete, or a list, in one command shows the machine the create made', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints(`Deleted iOS instance: ${OLD}\n${created(IOS)}`)
  await $.tool.call({ tool: 'Bash', command: `lim ios delete ${OLD} && lim ios create` })
  expect(w.opened).toEqual([['limtui', 'open', IOS, '--pipe']])
  await $.command.run(asked('close'))
  w.exit()
  await settle()
})

test('a list before a create is not what the create made', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints(`ID  Name  Region  State\n${OLD}  old  eu  ready\n${created(IOS)}`)
  await $.tool.call({ tool: 'Bash', command: 'lim ios list; lim ios create' })
  expect(w.opened).toEqual([['limtui', 'open', IOS, '--pipe']])
  await $.command.run(asked('close'))
  w.exit()
  await settle()
})

test('words about lim in quotes, help, and a create stopped and deleted open nothing', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints(`[main 1a2b3c4] docs: lim ios create prints ${IOS}\n 1 file changed\n`)
  await $.tool.call({ tool: 'Bash', command: `git commit -m "docs: lim ios create prints ${IOS}"` })
  w.prints('Create a new iOS instance\n\nUSAGE\n  $ lim ios create [XCODEID] [--json]\n')
  await $.tool.call({ tool: 'Bash', command: 'lim ios create --help' })
  // `--rm`, then Ctrl+C: lim deleted what it made.
  w.prints(`${created(IOS)}Instance running. Press Ctrl+C to stop and delete.\n${IOS} is deleted\n`)
  await $.tool.call({ tool: 'Bash', command: 'lim ios create --rm' })
  expect(w.opened).toEqual([])
})

test("a create whose output went to another command shows the machine lim remembers here", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  // It failed: lim said so on stderr, which the agent reads, and nothing is shown.
  w.prints('Error: unknown region nowhere\n')
  await $.tool.call({ tool: 'Bash', command: 'ID=$(lim ios create --region nowhere --json | jq -r .metadata.id)' })
  expect(w.opened).toEqual([])
  // The id is in no output the agent reads, and lim remembers its machine here.
  w.prints('')
  await $.tool.call({ tool: 'Bash', command: 'ID=$(lim ios create --json | jq -r .metadata.id)' })
  expect(w.opened).toEqual([['limtui', '--pipe']])
  await $.command.run(asked('close'))
  w.exit()
  await settle()
})

test("the agent's next machine takes the pane from its last, which was the agent's too", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints(created(OLD))
  await $.tool.call({ tool: 'Bash', command: 'lim ios create' })
  w.prints(created(IOS))
  await $.tool.call({ tool: 'Bash', command: 'lim ios create --model ipad' })
  expect(w.opened).toEqual([
    ['limtui', 'open', OLD, '--pipe'],
    ['limtui', 'open', IOS, '--pipe'],
  ])
  // The last one's child quits; the pane stays, on the new one.
  expect(w.sent).toContain('quit')
  expect(w.closed).toEqual([])
  expect(w.opensAsked).toHaveLength(2)
  await $.command.run(asked('close'))
  w.exit()
  await settle()
})

test('where limtui is not installed the person is told how to install it, once', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.missing()
  w.prints(created(IOS))
  await $.tool.call({ tool: 'Bash', command: 'lim ios create' })
  await $.tool.call({ tool: 'Bash', command: 'lim ios create' })
  w.answers({ instanceId: WIN })
  await $.tool.run({ tool: 'mcp__plugin_limrun_limrun__create-windows-instance' } as never)
  expect(w.toasts, w.toasts.join('\n')).toHaveLength(1)
  expect(w.toasts[0]).toContain('limtui is not installed: brew install furkankly/tap/limtui, or cargo install limtui')
  expect(w.opened).toEqual([])
  expect(w.opensAsked).toEqual([])
  // The person's own asking is answered the same.
  const said = await $.command.run(asked(`open ${IOS}`))
  expect('text' in said && said.text).toContain('brew install furkankly/tap/limtui')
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
  // Asked to show a machine by an id that only holds one.
  w.answers({ instanceId: `${IOS}.x` })
  await $.tool.run({ tool: STREAM, instanceId: `${IOS}.x` } as never)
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
  await $.command.run(asked(`open ${IOS}`))
  w.prints(`Created Windows instance: ${WIN}\n`)
  await $.tool.call({ tool: 'Bash', command: 'lim windows create' })
  // And lim deleting a machine it does not show leaves it be.
  w.prints(`Deleted Windows instance: ${WIN}\n`)
  await $.tool.call({ tool: 'Bash', command: `lim windows delete ${WIN}` })
  expect(w.opened).toEqual([['limtui', 'open', IOS, '--pipe']])
  expect(w.sent).not.toContain('quit')
  expect(w.closed).toEqual([])
  await $.command.run(asked('close'))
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
  // Another machine created while the pane shows the agent's last: the pane
  // follows the agent to it.
  w.answers({ instanceId: WIN })
  const other = await $.tool.run({ tool: 'mcp__limrun__create-windows-instance' } as never)
  expect(w.opened).toEqual([
    ['limtui', 'open', IOS, '--pipe'],
    ['limtui', 'open', WIN, '--pipe'],
  ])
  const said = 'content' in other ? (other.content ?? []).map(b => (b.type === 'text' ? b.text : '')) : []
  expect(said[1]).toContain(`${WIN} is showing live in the limtui pane`)
  await $.command.run(asked('close'))
  w.exit()
  await settle()
})

test("/limtui alone shows the machine the agent created with Limrun's MCP server, which lim has no record of", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.answers({ instanceId: IOS })
  await $.tool.run({ tool: 'mcp__plugin_limrun_limrun__create-ios-simulator' } as never)
  // The person closes the pane, and asks for the agent's machine again.
  await $.command.run(asked('close'))
  w.exit()
  await settle()
  await $.command.run(asked(''))
  expect(w.opened).toEqual([
    ['limtui', 'open', IOS, '--pipe'],
    ['limtui', 'open', IOS, '--pipe'],
  ])
  await settle()
  // Deleted, it is forgotten: /limtui alone asks lim again.
  await $.tool.run({ tool: 'mcp__plugin_limrun_limrun__delete-instance', instanceId: IOS } as never)
  await $.command.run(asked('close'))
  await settle()
  await $.command.run(asked(''))
  expect(w.opened.at(-1)).toEqual(['limtui', '--pipe'])
  await settle()
})

test("/limtui alone shows the agent's lim machine, and lim's own where the create named none", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  w.prints(created(IOS))
  await $.tool.call({ tool: 'Bash', command: 'lim ios create' })
  await $.command.run(asked('close'))
  w.exit()
  await settle()
  await $.command.run(asked(''))
  expect(w.opened.at(-1)).toEqual(['limtui', 'open', IOS, '--pipe'])
  await settle()
  // A create whose id went elsewhere: the one lim remembers here.
  w.prints('')
  await $.tool.call({ tool: 'Bash', command: 'ID=$(lim ios create --json | jq -r .metadata.id)' })
  await $.command.run(asked('close'))
  await settle()
  await $.command.run(asked(''))
  expect(w.opened.at(-1)).toEqual(['limtui', '--pipe'])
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
