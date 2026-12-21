import { expect, test } from 'claude-code/testing'
import { PANE, asked, frame, settle, world } from './world'

const IOS = 'ios_euca_01ma2vt9v9e8ka2mqrntbhyy56'
const STREAM = 'mcp__plugin_limrun_limrun__stream-device'
/** What Claude Code says in Rex: the terminal draws pictures, but not for Claude Code. */
const DRAWS_NEITHER =
  'the Image draws its alt here: the terminal draws neither kitty placeholder images ' +
  '(probe: graphics reply OK, terminal rex 1.0.1) nor iTerm2 inline images'

/** A demo in the pane whose second frame Claude Code refuses for good. */
type Engine = Parameters<Extract<Parameters<typeof test>[1], (...args: never[]) => unknown>>[0]

async function refusedForGood($: Engine, w: ReturnType<typeof world>) {
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  w.say(`${frame(1)}\n`)
  await settle()
  // The pane draws the Image, which shows only its alt in such a terminal.
  expect(await ui.find({ type: 'Image', key: 'view' })).toBeDefined()
  w.deny(DRAWS_NEITHER)
  w.say(`${frame(2)}\n`)
  await settle()
  return ui
}

test('where Claude Code draws no pictures at all, the machine moves to a split of the terminal', async ($, on) => {
  const w = world(on)
  const ui = await refusedForGood($, w)
  expect(w.ran).toEqual([['limtui', 'demo', '--split', 'right']])
  // limtui waits up to 30 seconds for the view in the split: the run is given longer.
  expect(w.runTimeouts[0]).toBeGreaterThanOrEqual(60_000)
  // The pane's child is told to go, and the pane closes.
  expect(w.sent).toContain('quit')
  expect(w.closed).toEqual(['limtui'])
  w.exit()
  await settle()
  await ui.unmount()

  // From then on this session shows in a split, with no pane child, and
  // says whether one opened or was open already.
  const opened = await $.command.run(asked(`open ${IOS}`))
  expect('text' in opened && opened.text).toBe(`${IOS} opened in a split beside this conversation`)
  const again = await $.command.run(asked(`open ${IOS}`))
  expect('text' in again && again.text).toBe(`${IOS} is already open in the split beside this conversation`)
  expect(w.ran.at(-1)).toEqual(['limtui', 'open', IOS, '--split', 'right'])
  expect(w.opened).toEqual([['limtui', 'demo', '--pipe']])
  // /limtui close closes the split; the machine runs on.
  await $.command.run(asked('close'))
  expect(w.ran.at(-1)).toEqual(['limtui', 'close', IOS])
})

test('a refusal that may pass keeps the pane', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  w.say(`${frame(1)}\n`)
  await settle()
  expect(await ui.find({ type: 'Image', key: 'view' })).toBeDefined()
  w.deny('the pane is not on screen')
  w.say(`${frame(2)}\n`)
  await settle()
  expect(w.ran).toEqual([])
  expect(w.closed).toEqual([])
  w.exit()
  await settle()
  await ui.unmount()
})

test("after the move, the agent's stream-device is answered from the split, and its delete closes it", async ($, on) => {
  const w = world(on)
  const ui = await refusedForGood($, w)
  w.exit()
  await settle()
  await ui.unmount()

  w.answers({ instanceId: IOS, consoleUrl: `https://console.limrun.com/stream/${IOS}` })
  const answered = await $.tool.run({ tool: STREAM, instanceId: IOS } as never)
  expect(w.ran.at(-1)).toEqual(['limtui', 'open', IOS, '--split', 'right'])
  const block = 'content' in answered ? answered.content?.[0] : undefined
  const read = block?.type === 'text' ? block.text : ''
  expect(read).toContain('live in a terminal split beside this conversation')
  expect(read).toContain('Tell them it is in the split')

  await $.tool.run({ tool: 'mcp__plugin_limrun_limrun__delete-instance', instanceId: IOS } as never)
  expect(w.ran.at(-1)).toEqual(['limtui', 'close', IOS])
})

test('a terminal that cannot split says why, and Limrun\'s own answer stands', async ($, on) => {
  const w = world(on)
  w.refuseSplits('this terminal is not one limtui can split: Rex, tmux and kitty are, and WezTerm on Linux')
  const ui = await refusedForGood($, w)
  expect(w.toasts.join('\n')).toContain('not one limtui can split')
  w.exit()
  await settle()
  await ui.unmount()

  w.answers({ instanceId: IOS, consoleUrl: `https://console.limrun.com/stream/${IOS}` })
  const answered = await $.tool.run({ tool: STREAM, instanceId: IOS } as never)
  expect('content' in answered && answered.content).toBeFalsy()
})
