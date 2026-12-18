import type { TestBody } from 'claude-code/testing'

export type On = Parameters<TestBody>[1]

// The world a pane runs in. Nothing sits beneath the plugin: each hook here
// stands for the engine, the terminal or the `sidescreen --pipe` child.

export const PANE = {
  plugin: 'sidescreen',
  component: 'Pane',
  requestId: 'sidescreen',
  props: {
    title: 'sidescreen · pretend phone',
    isFocused: true,
    bodyColumns: 40,
    placement: 'dock',
    scroll: { offset: 0, bodyRows: 32 },
    view: {},
  },
} as const

/** A frame as the child names it, for a phone in 40 by 30 cells of 10 by 20. */
export const frame = (n: number, columns = 28, rows = 30) =>
  JSON.stringify({ says: 'frame', shm: `/sidescreen-1-${n}`, width: columns * 10, height: rows * 20, columns, rows })

/** Lets pending work run: a line is read, a frame drawn, a child ends. */
export async function settle() {
  for (let i = 0; i < 20; i += 1) await new Promise(resolve => setTimeout(resolve, 0))
}

export function world(on: On) {
  const opened: string[][] = []
  /** Every line sent to the child, in order. */
  const sent: string[] = []
  const blits: string[] = []
  const closed: string[] = []
  let denying: string | undefined
  let isPlaced = true
  const said: string[] = []
  let wake: (() => void) | undefined
  let hasExited = false
  let opens = 0
  const opensAsked: { focus?: true }[] = []
  /** What the agent's next Bash command prints, and the MCP tool answers. */
  let printed = ''
  let answered: unknown = { content: [] }
  on('tool.call', (_, e) => {
    if (e.tool === 'Bash') return { result: { stdout: printed, stderr: '', interrupted: false } }
    return { result: answered }
  })
  // Limrun's server, reached at tool.run as core reaches it.
  on('tool.run', (_, e) => {
    if (e.tool === 'Bash') return { result: { stdout: printed, stderr: '', interrupted: false } }
    const text = JSON.stringify(answered)
    return answered === 'terminated'
      ? { isError: true as const, result: undefined, text: 'Instance is terminated. Create a new one.' }
      : { result: answered, text }
  })

  on('process.open', (_, e) => {
    opens += 1
    opened.push([...e.argv])
    return { value: { pid: 1000 + opens } }
  })
  on('process.send', (_, e) => {
    sent.push(...e.text.split('\n').filter(Boolean))
    return { value: undefined }
  })
  on('process.close', () => ({ value: undefined }))
  on('process.read', async () => {
    while (said.length === 0 && !hasExited) await new Promise<void>(resolve => (wake = resolve))
    const text = said.shift()
    if (text === undefined) return { value: { exit: { code: 0, signal: null } } }
    return { value: { stream: 'stdout' as const, text } }
  })
  on('state.get', () => ({ value: { value: { width: 10, height: 20 }, version: 1 } }))
  on('ui.open', (_, e) => {
    opensAsked.push({ ...(e.focus ? { focus: e.focus } : {}) })
    return { value: isPlaced ? { isPlaced: true } : { isPlaced: false, reason: 'narrow' } }
  })
  on('ui.close', (_, e) => {
    closed.push(e.id)
    return { value: undefined }
  })
  on('ui.blit', (_, e) => {
    if ('source' in e && 'shm' in e.source) blits.push(e.source.shm)
    return { value: denying === undefined ? {} : { deny: denying } }
  })
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  // The pane's own scroll, when the plugin leaves the wheel to it.
  on('ui.scroll', () => ({}))
  // No wait is waited: what comes after one is what a test looks at.
  on('clock.sleep', () => ({ value: undefined }))
  on('command.register', (_, e) => ({ value: { command: e.name } }))
  on('tool.register', (_, e) => ({ value: { tool: `mcp__sidescreen__${e.name}` } }))

  return {
    opened,
    opensAsked,
    prints(text: string) {
      printed = text
    },
    answers(value: unknown) {
      answered = value
    },
    sent,
    blits,
    closed,
    /** The child writes this. */
    say(text: string) {
      said.push(text)
      wake?.()
    },
    /** The child exits. */
    exit() {
      hasExited = true
      wake?.()
    },
    deny(why: string | undefined) {
      denying = why
    },
    narrow() {
      isPlaced = false
    },
  }
}

/** The person's `/sidescreen <args>`. */
export const asked = (args: string) =>
  ({
    command: 'sidescreen',
    args,
    origin: { kind: 'person' },
    presentation: { isFullscreen: true, columns: 160 },
  }) as never
