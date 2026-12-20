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
  | { does: 'show'; words: string[]; title: string; isDesktop: boolean }
  | { does: 'close' }
  | { does: 'help' }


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
    return { does: 'show', words: ['open', second], title: second, isDesktop: kind === 'windows' || kind === 'macos' }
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
  pageup: 'pageup',
  pagedown: 'pagedown',
  home: 'home',
  end: 'end',
  insert: 'insert',
  ...Object.fromEntries(Array.from({ length: 12 }, (_, i) => [`f${i + 1}`, `f${i + 1}`])),
}

/** A space may arrive as the character or under a name. */
const SPACES = new Set([' ', 'space', 'spacebar'])

export function keyLine(k: ClientKeyEvent): string | undefined {
  // What is held, as limtui names it: a Client's meta is Alt.
  const held = [k.shift && 'shift', k.meta && 'alt', k.ctrl && 'ctrl'].filter(Boolean).join(' ')
  const named = KEYS[k.key]
  if (named !== undefined) return `key ${named}${held && ` ${held}`}`
  // A key the host has no name for arrives as the bytes the terminal sent for
  // it, which limtui reads as it reads a terminal's.
  if (k.key.startsWith('\u001b')) return `keys ${JSON.stringify(k.key)}`
  const key = SPACES.has(k.key) ? ' ' : k.key
  if (k.ctrl || k.meta) {
    if ([...key].length !== 1) return undefined
    if (k.ctrl && !k.meta && /^[a-z]$/.test(key)) return `control ${key}`
    return `key ${JSON.stringify(key)} ${held}`
  }
  if (key === ' ') return 'text " "'
  // Keys typed fast, and a paste, arrive as one key holding the text. As a
  // JSON string, so that two spaces stay two.
  const text = k.key.replace(/[\u0000-\u001f\u007f]+/g, ' ')
  return text ? `text ${JSON.stringify(text)}` : undefined
}

/** A line the overlay posts, under its own count. */
export type Numbered = { seq: number; line: string }
export type Post = { lines: Numbered[] }

/**
 * The overlay's lines not yet passed on. Its posts coalesce, so each carries
 * its last few and every one is passed on once: a dropped `down` is a drag
 * the machine never sees begin. A remounted overlay counts from one again.
 */
export function unseen(lines: readonly Numbered[], seen: number): { lines: string[]; seen: number } {
  const newest = lines.at(-1)?.seq
  if (newest === undefined) return { lines: [], seen }
  let highest = newest < seen ? 0 : seen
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

/** What a shell command asks `lim` to do with a machine: each `lim <kind> create|delete`. */
export type LimAct = { kind: LimKind; does: 'create' | 'delete'; id?: string }

export function limActs(command: string): LimAct[] {
  const acts: LimAct[] = []
  const pattern = /(?:^|[\s;&|(`$])(?:npx\s+(?:-y\s+)?)?lim\s+(ios|android|windows|macos)\s+(create|delete)\b([^;&|)`\n]*)/g
  for (const [, kind, does, rest = ''] of command.matchAll(pattern)) {
    const id = machineIn(rest, kind as LimKind)
    acts.push({ kind: kind as LimKind, does: does as LimAct['does'], ...(id ? { id } : {}) })
  }
  return acts
}

/**
 * The machines `lim <kind> delete` says it deleted: "Deleted iOS instance:
 * <id>", or with `--json` `{"ok": true, "id": "<id>"}`. A delete that failed,
 * or a command that only names one, says neither.
 */
export function deletedIn(printed: string, kind: LimKind): string[] {
  const id = `${kind}_[a-z0-9]+_[a-z0-9]{8,}`
  const said = new RegExp(`Deleted [\\w ]*instance: (${id})\\b|"ok"\\s*:\\s*true[^}]*"id"\\s*:\\s*"(${id})"`, 'g')
  return [...printed.matchAll(said)].map(m => m[1] ?? m[2] ?? '').filter(Boolean)
}

/** The first machine id of a kind in some text: `ios_euca_01ma2vt9v9e8ka2mqrntbhyy56`. */
export function machineIn(text: string, kind?: LimKind): string | undefined {
  const kinds = kind ?? LIM_KINDS.join('|')
  return new RegExp(`\\b(?:${kinds})_[a-z0-9]+_[a-z0-9]{8,}\\b`).exec(text)?.[0]
}

/**
 * Limrun's MCP tools the pane answers to, under any server prefix: those that
 * create a machine, the one that shows the person a machine, and the one that
 * deletes it.
 */
export const LIMRUN_MCP =
  /^mcp__(?:.*_)?limrun__(?:create-(?:ios-simulator|android-emulator|macos-instance|windows-instance)|stream-device|delete-instance)$/
