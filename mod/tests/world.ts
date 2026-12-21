import type { TestBody } from 'claude-code/testing'

export type On = Parameters<TestBody>[1]

// The world a pane runs in. Nothing sits beneath the plugin: each hook here
// stands for the engine, the terminal or the `limtui --pipe` child.

export const PANE = {
  plugin: 'limtui',
  component: 'Pane',
  requestId: 'limtui',
  props: {
    title: 'limtui · the test screen',
    isFocused: true,
    bodyColumns: 40,
    placement: 'dock',
    scroll: { offset: 0, bodyRows: 32 },
    view: {},
  },
} as const

/** A frame as the child names it, for a phone in 40 by 30 cells of 10 by 20. */
export const frame = (n: number, columns = 28, rows = 30) =>
  JSON.stringify({ says: 'frame', shm: `/limtui-1-${n}`, width: columns * 10, height: rows * 20, columns, rows, column: 6, row: 1 })

/**
 * The console as the child draws it in the pane's 40 by 32 room: a header,
 * the stage, a footer. Its mark goes at the header's left.
 */
export const chrome = (footer = ' Click the screen to use it') =>
  JSON.stringify({
    says: 'chrome',
    rows: [
      [['  limtui │ Test screen', '#1b1b1b', '#ffffff', 1]],
      ...Array.from({ length: 30 }, () => [[' '.repeat(40), null, '#efede8', 0]]),
      [[footer, '#6e6b66', '#ffffff', 0]],
    ],
    mark: { column: 0, row: 0, columns: 2 },
  })

/** Lets pending work run: a line is read, a frame drawn, a child ends. */
export async function settle() {
  for (let i = 0; i < 20; i += 1) await new Promise(resolve => setTimeout(resolve, 0))
}

export function world(on: On) {
  const opened: string[][] = []
  /** Every command run to its end, as \`limtui … --split right\`, and how long each may take. */
  const ran: string[][] = []
  const runTimeouts: (number | undefined)[] = []
  /** The binary is not installed: it cannot be started. */
  let isMissing = false
  let splitRefused: string | undefined
  /** The splits limtui has open, as it knows them. */
  const splitsOpen = new Set<string>()
  const toasts: string[] = []
  /** Every line sent to the child, in order. */
  const sent: string[] = []
  const blits: string[] = []
  const closed: string[] = []
  let denying: string | undefined
  let isPlaced = true
  /** The pane cannot be opened or closed: the engine throws. */
  let isUiBroken = false
  const said: string[] = []
  let wake: (() => void) | undefined
  let hasExited = false
  /** Whether the child drew its console: it does before its first frame. */
  let drew = false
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
    if (isMissing) return { deny: `spawn ${e.argv[0]} ENOENT` }
    opens += 1
    opened.push([...e.argv])
    return { value: { pid: 1000 + opens } }
  })
  on('process.send', (_, e) => {
    sent.push(...e.text.split('\n').filter(Boolean))
    return { value: undefined }
  })
  on('process.close', () => ({ value: undefined }))
  // \`limtui … --split\` and \`limtui close\`, which run to their end.
  on('process.run', (_, e) => {
    if (isMissing) return { deny: `spawn ${e.argv[0]} ENOENT` }
    ran.push([...e.argv])
    runTimeouts.push(e.init?.timeoutMs)
    const words = e.argv.slice(1)
    const done = (stdout: string, exitCode = 0, stderr = '') =>
      ({ value: { exitCode, stdout, stderr, isStdoutTruncated: false, isStderrTruncated: false } })
    if (words[0] === 'close') {
      for (const id of words.slice(1)) splitsOpen.delete(id)
      return done(JSON.stringify({ says: 'closed', ids: words.slice(1) }))
    }
    if (splitRefused !== undefined) return done('', 1, `limtui: ${splitRefused}\n`)
    const id = (words[0] === 'open' ? words[1] : words[0] === 'demo' ? 'demo' : undefined) ?? 'ios_here_01'
    const already = splitsOpen.has(id)
    splitsOpen.add(id)
    return done(`${JSON.stringify({ says: 'shown', id, already, terminal: 'rex', pane: 'block:9' })}\n`)
  })
  on('process.read', async () => {
    while (said.length === 0 && !hasExited) await new Promise<void>(resolve => (wake = resolve))
    const text = said.shift()
    if (text === undefined) return { value: { exit: { code: 0, signal: null } } }
    return { value: { stream: 'stdout' as const, text } }
  })
  let cell = { width: 10, height: 20 }
  on('state.get', () => ({ value: { value: cell, version: 1 } }))
  on('ui.open', (_, e) => {
    if (isUiBroken) throw new Error('the pane broke')
    opensAsked.push({ ...(e.focus ? { focus: e.focus } : {}) })
    return { value: isPlaced ? { isPlaced: true } : { isPlaced: false, reason: 'narrow' } }
  })
  on('ui.close', (_, e) => {
    if (isUiBroken) throw new Error('the pane broke')
    closed.push(e.id)
    return { value: undefined }
  })
  on('ui.blit', (_, e) => {
    if ('source' in e && 'shm' in e.source) blits.push(e.source.shm)
    return { value: denying === undefined ? {} : { deny: denying } }
  })
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('ui.toast', (_, e) => {
    toasts.push(typeof e === 'string' ? e : JSON.stringify(e))
    return { value: undefined }
  })
  // The pane's own scroll, when the plugin leaves the wheel to it.
  on('ui.scroll', () => ({}))
  // No wait is waited: what comes after one is what a test looks at. Held,
  // each waits till the test lets them all end.
  let held: (() => void)[] | undefined
  on('clock.sleep', async () => {
    const waits = held
    if (waits !== undefined) await new Promise<void>(resolve => waits.push(resolve))
    return { value: undefined }
  })
  on('command.register', (_, e) => ({ value: { command: e.name } }))
  on('tool.register', (_, e) => ({ value: { tool: `mcp__limtui__${e.name}` } }))

  return {
    opened,
    ran,
    runTimeouts,
    toasts,
    /** A cell's pixels, as the terminal measures them. */
    cellPixels(width: number, height: number) {
      cell = { width, height }
    },
    /** The binary is not on this computer. */
    missing() {
      isMissing = true
    },
    /** The terminal will not split, for this reason. */
    refuseSplits(why: string) {
      splitRefused = why
    },
    opensAsked,
    /** What the next command prints: stdout and stderr, as the Bash tool joins them. */
    prints(text: string) {
      printed = text
    },
    answers(value: unknown) {
      answered = value
    },
    sent,
    blits,
    closed,
    /** The child writes this: its console first, where it has not yet. */
    say(text: string) {
      if (!drew && text.includes('"frame"')) said.push(`${chrome()}\n`)
      drew ||= text.includes('"frame"') || text.includes('"chrome"')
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
    breakUi() {
      isUiBroken = true
    },
    /** Waits wait from now, till `endWaits`. */
    holdWaits() {
      held = []
    },
    /** The held waits end, and those after them are not held. */
    endWaits() {
      const waits = held ?? []
      held = undefined
      for (const end of waits) end()
    },
  }
}

/** The person's `/limtui <args>`. */
export const asked = (args: string) =>
  ({
    command: 'limtui',
    args,
    origin: { kind: 'person' },
    presentation: { isFullscreen: true, columns: 160 },
  }) as never
