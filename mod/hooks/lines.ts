import type { ClientKeyEvent, ClientPointerEvent } from 'claude-code'

// The two languages of `limtui --pipe`, which only read what they are
// handed: the JSON lines it writes, and the lines it reads. The binary's
// `src/pipe.rs` holds the other end of both.

/**
 * A frame as the child names it: pixels in shared memory, for a box of cells
 * at a cell of the room.
 */
export type Frame = {
  shm: string
  width: number
  height: number
  columns: number
  rows: number
  column: number
  row: number
}

/** A run of one style in a row of the console: its text, colours (`#rrggbb`, or the host's own), and flags (1 bold, 2 underlined). */
export type Run = [text: string, fg: string | null, bg: string | null, flags: number]

/** Where limtui's mark goes in the console's header. */
export type MarkAt = { column: number; row: number; columns: number }

/** limtui's mark, drawn by the child at a cell's size. */
export type MarkImage = { rgba: string; width: number; height: number; columns: number }

export type Kind = 'windows' | 'macos' | 'iphone' | 'android'

export type Said =
  | { says: 'frame'; frame: Frame }
  | { says: 'machine'; id: string; kind: string }
  | { says: 'error'; text: string }
  // The console, which the child lays out and draws as in a terminal: what
  // it shows, and what it asks of the host.
  | { says: 'chrome'; rows: Run[][]; mark?: MarkAt }
  | { says: 'mark'; mark: MarkImage }
  | { says: 'copy'; text: string }
  | { says: 'notice'; title: string; text: string }
  | { says: 'closed' }

const whole = (n: unknown, most: number): n is number =>
  typeof n === 'number' && Number.isInteger(n) && n >= 1 && n <= most
const place = (n: unknown): number => (typeof n === 'number' && Number.isInteger(n) && n >= 0 && n < 255 ? n : 0)

/** The bytes some base64 decodes to, or -1 where it is not base64. */
const bytesIn = (b64: string) =>
  /^[A-Za-z0-9+/]*={0,2}$/.test(b64) && b64.length % 4 === 0 ? (b64.length / 4) * 3 - (b64.match(/=+$/)?.[0].length ?? 0) : -1

const COLOR = /^#[0-9a-f]{6}$/
const isRun = (r: unknown): r is Run =>
  Array.isArray(r) &&
  r.length === 4 &&
  typeof r[0] === 'string' &&
  (r[1] === null || (typeof r[1] === 'string' && COLOR.test(r[1]))) &&
  (r[2] === null || (typeof r[2] === 'string' && COLOR.test(r[2]))) &&
  typeof r[3] === 'number'

/** One line of the child's, or nothing for a line that is not one of them. */
export function readLine(line: string): Said | undefined {
  let said: Record<string, unknown>
  try {
    said = JSON.parse(line) as Record<string, unknown>
  } catch {
    return undefined
  }
  if (said === null || typeof said !== 'object') return undefined
  const text = (key: string) => (typeof said[key] === 'string' ? (said[key] as string) : '')
  switch (said.says) {
    case 'frame': {
      const { shm, width, height, columns, rows } = said
      // What an Image takes: a name of the letters a shared memory object
      // may have, pixels to 4096 a side, cells to 255.
      if (typeof shm !== 'string' || !/^\/[A-Za-z0-9._-]{1,30}$/.test(shm)) return undefined
      if (!whole(width, 4096) || !whole(height, 4096) || !whole(columns, 255) || !whole(rows, 255)) return undefined
      return { says: 'frame', frame: { shm, width, height, columns, rows, column: place(said.column), row: place(said.row) } }
    }
    case 'chrome': {
      const rows = said.rows
      if (!Array.isArray(rows) || rows.length > 255 || !rows.every(r => Array.isArray(r) && r.every(isRun))) return undefined
      const m = said.mark as Record<string, unknown> | null | undefined
      const mark = m && whole(m.columns, 16) ? { column: place(m.column), row: place(m.row), columns: m.columns } : undefined
      return { says: 'chrome', rows: rows as Run[][], ...(mark ? { mark } : {}) }
    }
    case 'mark': {
      const { rgba, width, height, columns } = said
      if (typeof rgba !== 'string' || !whole(width, 2048) || !whole(height, 2048) || !whole(columns, 16)) return undefined
      // Pixels of another size would have the whole pane refused.
      if (bytesIn(rgba) !== width * height * 4) return undefined
      return { says: 'mark', mark: { rgba, width, height, columns } }
    }
    case 'copy':
      return { says: 'copy', text: text('text') }
    case 'notice':
      return { says: 'notice', title: text('title'), text: text('text') }
    case 'closed':
      return { says: 'closed' }
    case 'machine':
      return text('id') ? { says: 'machine', id: text('id'), kind: text('kind') } : undefined
    case 'error':
      return { says: 'error', text: text('text') || 'it failed without saying why' }
    default:
      return undefined
  }
}

/** Splits what a pipe gave into its whole lines and the start of the next. */
export function wholeLines(text: string): { lines: string[]; rest: string } {
  const lines = text.split('\n')
  const rest = lines.pop() ?? ''
  return { lines, rest }
}

/** What `/limtui` was asked, as the child's own words. */
export type Asked =
  | {
      does: 'show'
      words: string[]
      title: string
      isDesktop: boolean
      /** A build machine's id, `xcode_…` or `gradle_…`: it has no screen for a pane. */
      isBuilder?: true
    }
  | { does: 'close' }
  | { does: 'help' }

/** The kinds of build machine, as their ids start. */
const BUILDERS = ['xcode', 'gradle']

export function readAsked(args: string): Asked {
  const words = args.trim().split(/\s+/).filter(Boolean)
  const [first = '', second] = words
  // Nothing named: the machine the agent here uses, as `lim` remembers it.
  if (words.length === 0) return { does: 'show', words: [], title: 'this workspace\'s machine', isDesktop: false }
  if (first === 'close' || first === 'stop') return { does: 'close' }
  if (first === 'demo' && words.length === 1) {
    return { does: 'show', words: ['demo'], title: 'the test screen', isDesktop: false }
  }
  // An id starts with its kind, as `lim` names it: `ios_euca_01ma…`.
  if (first === 'open' && second !== undefined && words.length === 2 && /^[a-z]+_[A-Za-z0-9_]+$/.test(second)) {
    const kind = second.split('_')[0] ?? ''
    return {
      does: 'show',
      words: ['open', second],
      title: second,
      isDesktop: kind === 'windows' || kind === 'macos',
      ...(BUILDERS.includes(kind) ? { isBuilder: true as const } : {}),
    }
  }
  // Machines are started through Limrun, by the agent or the person: never here.
  return { does: 'help' }
}

/** A cell's size in pixels. */
export type Cell = { width: number; height: number }

const BUTTONS = { left: 0, middle: 1, right: 2 } as const

/** A pixel of the room, from a position in cells: never before its start. */
const pixel = (cells: number, size: number) => Math.max(0, Math.round(cells * size))

/**
 * The pointer as the child's console reads it: as a terminal reports the
 * mouse (SGR codes), in pixels of the room, so the console tells its buttons
 * from the picture as it does in a terminal. Whole cells are aimed at their
 * middle; held past the edge, a move still comes, and is pinned at it.
 */
export function mouseLine(p: ClientPointerEvent, cell: Cell): string | undefined {
  if (p.type !== 'down' && p.type !== 'up' && p.type !== 'move') return undefined
  const button = p.button === undefined ? undefined : BUTTONS[p.button]
  // Shift, Alt and Ctrl as a terminal adds them: Alt with the primary
  // button pinches a phone, as in Limrun's own viewer.
  const held = (p.shift ? 4 : 0) + (p.alt ? 8 : 0) + (p.ctrl ? 16 : 0)
  const code = p.type === 'move' ? (button === undefined ? 35 : 32 + button) : (button ?? 0)
  const at = `${pixel(p.fine?.x ?? p.x + 0.5, cell.width)} ${pixel(p.fine?.y ?? p.y + 0.5, cell.height)}`
  return `mouse ${code + held} ${at}${p.type === 'up' ? ' up' : ''}`
}

/** The wheel at a cell, `by` rows down (up where negative), as a terminal reports it: a line a notch, five at most. */
export function wheelLines(column: number, row: number, by: number, cell: Cell): string[] {
  const code = by < 0 ? 64 : 65
  const at = `${pixel(column + 0.5, cell.width)} ${pixel(row + 0.5, cell.height)}`
  return Array.from({ length: Math.min(5, Math.abs(Math.round(by))) }, () => `mouse ${code} ${at}`)
}

/** Named keys a Client reports, as the child names them. */
const KEYS: Record<string, string> = {
  up: 'up',
  down: 'down',
  left: 'left',
  right: 'right',
  return: 'enter',
  enter: 'enter',
  tab: 'tab',
  backspace: 'backspace',
  delete: 'delete',
  escape: 'escape',
  pageup: 'pageup',
  pagedown: 'pagedown',
  home: 'home',
  end: 'end',
  insert: 'insert',
  ...Object.fromEntries(Array.from({ length: 12 }, (_, i) => [`f${i + 1}`, `f${i + 1}`])),
}

/**
 * Names the host gives keys the child has none for: sent as nothing, not
 * typed as their letters. A run typed fast arrives as one key too, so only
 * names a key reader gives are here.
 */
const UNNAMED = /^(?:clear|begin|f(?:1[3-9]|[2-9]\d)|capslock|numlock|scrolllock|printscreen|pause|menu|undefined)$/

/** A space may arrive as the character or under a name. */
const SPACES = new Set([' ', 'space', 'spacebar'])

/** The control characters a run may hold, as the keys they are. */
const CONTROLS: Record<string, string> = {
  '\r\n': 'enter',
  '\r': 'enter',
  '\n': 'enter',
  '\t': 'tab',
  '\b': 'backspace',
  '\u007f': 'backspace',
  '\u001b': 'escape',
}

/**
 * Keys typed fast, and a paste, arrive as one key holding the text: its
 * characters as text, as a JSON string so that two spaces stay two, and each
 * control character in it as its key. A sequence a terminal sends for a key
 * goes as its bytes; another control character as nothing.
 */
function typed(text: string): string[] {
  const lines: string[] = []
  const pieces = /([^\u0000-\u001f\u007f]+)|(\u001b(?:\[[0-?]*[ -/]*[@-~]|O[^\u0000-\u001f]))|(\r\n|[\u0000-\u001f\u007f])/g
  for (const [, run, sequence, control] of text.matchAll(pieces)) {
    if (run !== undefined) lines.push(`text ${JSON.stringify(run)}`)
    else if (sequence !== undefined) lines.push(`keys ${JSON.stringify(sequence)}`)
    else if (control !== undefined && CONTROLS[control] !== undefined) lines.push(`key ${CONTROLS[control]}`)
  }
  return lines
}

/** A key as the child's lines: most are one, a typed run with Enter in it more, a key it has no name for none. */
export function keyLines(k: ClientKeyEvent): string[] {
  // What is held, as limtui names it: a Client's meta is Alt.
  const held = [k.shift && 'shift', k.meta && 'alt', k.ctrl && 'ctrl'].filter(Boolean).join(' ')
  const named = KEYS[k.key]
  if (named !== undefined) return [`key ${named}${held && ` ${held}`}`]
  if (UNNAMED.test(k.key)) return []
  // A key the host has no name for arrives as the bytes the terminal sent for
  // it, which limtui reads as it reads a terminal's.
  if (k.key.startsWith('\u001b')) return [`keys ${JSON.stringify(k.key)}`]
  const key = SPACES.has(k.key) ? ' ' : k.key
  if (k.ctrl || k.meta) {
    if ([...key].length !== 1) return []
    // Ctrl and a letter alone is the control character; with Shift or Alt
    // too, a chord that keeps them.
    if (k.ctrl && !k.meta && !k.shift && /^[a-z]$/.test(key)) return [`control ${key}`]
    return [`key ${JSON.stringify(key)} ${held}`]
  }
  if (key === ' ') return ['text " "']
  return typed(k.key)
}

/** A line the overlay posts, under its own count. */
export type Numbered = { seq: number; line: string }
/** What the overlay posts: its newest lines, under the name of the mount that counted them. */
export type Post = { mount?: string; lines: Numbered[] }

/**
 * The overlay's lines not yet passed on. Its posts coalesce, so each carries
 * its last few and every one is passed on once: a dropped `down` is a drag
 * the machine never sees begin. A remounted overlay counts from one again:
 * `isNewMount` says it is one, and a count gone back says so too.
 */
export function unseen(
  lines: readonly Numbered[],
  seen: number,
  isNewMount = false,
): { lines: string[]; seen: number } {
  const newest = lines.at(-1)?.seq
  if (newest === undefined) return { lines: [], seen: isNewMount ? 0 : seen }
  let highest = isNewMount || newest < seen ? 0 : seen
  const fresh: string[] = []
  for (const { seq, line } of lines) {
    if (seq <= highest) continue
    highest = seq
    fresh.push(line)
  }
  return { lines: fresh, seen: highest }
}

/** `lim`'s name for each kind, as an id starts with it. */
const LIM_KINDS = ['ios', 'android', 'windows', 'macos'] as const
export type LimKind = (typeof LIM_KINDS)[number]

/**
 * What a shell command asks `lim` to do with a machine: each `lim <kind>
 * create|delete`. `isCaptured`: what that command prints goes to another
 * command or a file, `$(…)`, a pipe or `>`, so the agent's output need not
 * hold it.
 */
export type LimAct = { kind: LimKind; does: 'create' | 'delete'; id?: string; isCaptured?: true }

/** One simple command of a shell line: its words, as the shell splits and unquotes them. */
export type Simple = { words: string[]; isCaptured: boolean }

/**
 * The simple commands in a shell line, as a shell reads it, roughly: quotes
 * keep their text a word and run nothing, but `$(…)` and backquotes in double
 * quotes do; `;`, `&`, `&&`, `||`, `|`, newlines and parentheses part
 * commands; `#` at a word's start comments to the line's end; a heredoc's
 * lines are its command's input, not commands.
 */
export function simpleCommands(line: string): Simple[] {
  type Level = { words: string[]; word?: string; quote: '' | '"' | "'"; close: string; isSub: boolean }
  const done: Simple[] = []
  const outer: Level[] = []
  let at: Level = { words: [], quote: '', close: '', isSub: false }
  /** The heredocs begun on this line, which start on the next: their ends, and whether tabs before one go. */
  const heredocs: { end: string; isIndented: boolean }[] = []
  const add = (text: string) => {
    at.word = (at.word ?? '') + text
  }
  const endWord = () => {
    if (at.word !== undefined) at.words.push(at.word)
    at.word = undefined
  }
  const endCommand = (isPiped = false) => {
    endWord()
    if (at.words.length > 0) {
      const isRedirected = at.words.some(w => /^(?:1|&)?>/.test(w))
      done.push({ words: at.words, isCaptured: at.isSub || isPiped || isRedirected })
    }
    at.words = []
  }
  // `$(`, a backquote or `(`: a command within, ended by `close`.
  const open = (close: string, isSub: boolean) => {
    outer.push(at)
    at = { words: [], quote: '', close, isSub: isSub || at.isSub }
  }
  const shut = () => {
    endCommand()
    const isSub = at.isSub
    const back = outer.pop()
    if (back === undefined) return
    at = back
    // What it printed stands in the word it was in.
    if (isSub) add('')
  }
  for (let i = 0; i < line.length; i += 1) {
    const c = line[i] ?? ''
    const next = line[i + 1]
    if (at.quote === "'") {
      if (c === "'") at.quote = ''
      else add(c)
      continue
    }
    if (at.quote === '"') {
      if (c === '"') at.quote = ''
      else if (c === '\\' && next !== undefined && '$`"\\\n'.includes(next)) {
        add(next)
        i += 1
      } else if (c === '$' && next === '(') {
        i += 1
        open(')', true)
      } else if (c === '`') open('`', true)
      else add(c)
      continue
    }
    if (at.close !== '' && c === at.close) {
      shut()
      continue
    }
    if (c === '\\') {
      if (next !== undefined && next !== '\n') add(next)
      i += 1
    } else if (c === "'" || c === '"') {
      at.quote = c
      add('')
    } else if (c === '$' && next === '(') {
      i += 1
      open(')', true)
    } else if (c === '`') open('`', true)
    else if (c === '(') {
      endCommand()
      open(')', false)
    } else if (c === '#' && at.word === undefined) {
      while (i + 1 < line.length && line[i + 1] !== '\n') i += 1
    } else if (c === '<' && next === '<' && line[i + 2] !== '<') {
      const doc = /^<<(-?)[ \t]*(['"]?)([A-Za-z0-9_.-]+)\2/.exec(line.slice(i))
      if (doc === null) add(c)
      else {
        heredocs.push({ end: doc[3] ?? '', isIndented: doc[1] === '-' })
        add(doc[0])
        i += doc[0].length - 1
      }
    } else if (c === '\n' && heredocs.length > 0) {
      endCommand()
      // Each heredoc's lines, to its end's line, are input.
      for (const { end, isIndented } of heredocs.splice(0)) {
        for (;;) {
          const from = i + 1
          if (from >= line.length) break
          const to = line.indexOf('\n', from)
          const text = line.slice(from, to < 0 ? line.length : to)
          i = to < 0 ? line.length : to
          if ((isIndented ? text.replace(/^\t+/, '') : text) === end) break
        }
      }
    } else if (c === ' ' || c === '\t') endWord()
    else if (c === '&' && (next === '>' || at.word?.endsWith('>') || at.word?.endsWith('<'))) add(c)
    else if (c === '|') {
      // `||` runs the next command after; `|` and `|&` hand it the output.
      const isPipe = next !== '|'
      if (next === '|' || next === '&') i += 1
      endCommand(isPipe)
    } else if (c === ';' || c === '&' || c === '\n' || c === ')') {
      if ((c === '&' && next === '&') || (c === ';' && next === ';')) i += 1
      endCommand()
    } else add(c)
  }
  // An unended quote or `$(` ends with the line.
  for (;;) {
    endCommand()
    if (outer.length === 0) break
    shut()
  }
  return done
}

/** What may stand before a command and run it: `sudo lim …`, `npx -y lim …`. */
const RUNNERS = new Set(['sudo', 'env', 'time', 'command', 'exec', 'nohup', 'npx', 'bunx', 'pnpx'])

export function limActs(command: string): LimAct[] {
  const acts: LimAct[] = []
  for (const { words, isCaptured } of simpleCommands(command)) {
    let i = 0
    let isRun = false
    // Variables set for it, what runs it, and that one's flags.
    for (; i < words.length; i += 1) {
      const word = words[i] ?? ''
      if (RUNNERS.has(word)) isRun = true
      else if (!/^[A-Za-z_][A-Za-z0-9_]*=/.test(word) && !(isRun && word.startsWith('-'))) break
    }
    if (!/^(?:.*\/)?lim$/.test(words[i] ?? '')) continue
    const [kind = '', does = '', ...rest] = words.slice(i + 1)
    if (!(LIM_KINDS as readonly string[]).includes(kind) || (does !== 'create' && does !== 'delete')) continue
    // Asked for its help, it does nothing.
    if (rest.some(w => w === '--help' || w === '-h')) continue
    const id = rest.find(w => isMachineId(w) && w.startsWith(`${kind}_`))
    acts.push({
      kind: kind as LimKind,
      does,
      ...(id ? { id } : {}),
      ...(isCaptured ? { isCaptured: true as const } : {}),
    })
  }
  return acts
}

/** A machine id's pattern, of one kind or any. */
const idOf = (kind?: LimKind) => `(?:${kind ?? LIM_KINDS.join('|')})_[a-z0-9]+_[a-z0-9]{8,}`

/** Whether some text is a machine id, whole: `ios_euca_01ma2vt9v9e8ka2mqrntbhyy56`. */
export function isMachineId(text: string): boolean {
  return new RegExp(`^${idOf()}$`).test(text)
}

/**
 * The machines lim says it deleted: `lim <kind> delete` as "Deleted iOS
 * instance: <id>", or with `--json` `{"ok": true, "id": "<id>"}`; and
 * `create --rm` as "<id> is deleted" once it is stopped. A delete that failed,
 * or a command that only names one, says none of them.
 */
export function deletedIn(printed: string, kind: LimKind): string[] {
  const id = idOf(kind)
  const said = new RegExp(
    `Deleted [\\w ]*instance: (${id})\\b|"ok"\\s*:\\s*true[^}]*"id"\\s*:\\s*"(${id})"|\\b(${id}) is deleted\\b`,
    'g',
  )
  return [...printed.matchAll(said)].map(m => m[1] ?? m[2] ?? m[3] ?? '').filter(Boolean)
}

/**
 * The machine a `lim <kind> create` printed it made, in what a whole command
 * printed: never one the same output says was deleted. Where the create says
 * so in its own words ("ID: <id>", "Created Windows instance: <id>", its
 * console link `…/stream/<id>`), the last it said; else the one id of the
 * kind printed, as `--quiet` prints it. Others printed too, by a `lim ios
 * list` say, and it is not known which: none.
 */
export function createdIn(printed: string, kind: LimKind): string | undefined {
  const id = idOf(kind)
  const gone = new Set(deletedIn(printed, kind))
  const said = new RegExp(`(?:\\bID:\\s*|\\bCreated [\\w ]*?instance:?\\s+|/stream/)(${id})\\b`, 'g')
  const told = [...printed.matchAll(said)].map(m => m[1] ?? '').filter(each => each && !gone.has(each))
  if (told.length > 0) return told.at(-1)
  const all = new Set([...printed.matchAll(new RegExp(`\\b${id}\\b`, 'g'))].map(m => m[0]))
  const [only] = all
  return all.size === 1 && only !== undefined && !gone.has(only) ? only : undefined
}

/** The first machine id of a kind in some text: `ios_euca_01ma2vt9v9e8ka2mqrntbhyy56`. */
export function machineIn(text: string, kind?: LimKind): string | undefined {
  return new RegExp(`\\b${idOf(kind)}\\b`).exec(text)?.[0]
}

/**
 * Limrun's MCP tools the pane answers to, under any server prefix: those that
 * create a machine, the one that shows the person a machine, and the one that
 * deletes it.
 */
export const LIMRUN_MCP =
  /^mcp__(?:.*_)?limrun__(?:create-(?:ios-simulator|android-emulator|macos-instance|windows-instance)|stream-device|delete-instance)$/
