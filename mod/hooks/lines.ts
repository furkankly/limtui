import type { ClientKeyEvent, ClientPointerEvent } from 'claude-code'

// The two languages of `limtui --pipe`, which only read what they are
// handed: the JSON lines it writes, and the lines it reads. The binary's
// `src/pipe.rs` holds the other end of both.

/** A frame as the child names it: pixels in shared memory, for a box of cells. */
export type Frame = { shm: string; width: number; height: number; columns: number; rows: number }

export type Kind = 'windows' | 'macos' | 'iphone' | 'android'

export type Said =
  | { says: 'frame'; frame: Frame }
  | { says: 'machine'; id: string; kind: string }
  | { says: 'error'; text: string }

const whole = (n: unknown, most: number): n is number =>
  typeof n === 'number' && Number.isInteger(n) && n >= 1 && n <= most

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
      return { says: 'frame', frame: { shm, width, height, columns, rows } }
    }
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

/** A part of the picture, from 0 to 1, as the child reads one. */
const part = (n: number) => Math.min(1, Math.max(0, n)).toFixed(4)

/**
 * The pointer as a line. `columns` and `rows` are the region's, which the
 * picture fills. A move is sent with or without a button: a desktop hovers.
 */
export function pointerLine(p: ClientPointerEvent, columns: number, rows: number): string | undefined {
  if (columns <= 0 || rows <= 0) return undefined
  if (p.type !== 'down' && p.type !== 'up' && p.type !== 'move') return undefined
  // Whole cells are aimed at their middle; held past the edge, a move still
  // comes, from outside, and `part` pins it.
  const at = `${part((p.fine?.x ?? p.x + 0.5) / columns)} ${part((p.fine?.y ?? p.y + 0.5) / rows)}`
  // Alt with the primary button pinches a phone, as in Limrun's own viewer.
  const alt = p.alt ? ' alt' : ''
  if (p.type === 'move') return `pointer move ${at}${alt}`
  return `pointer ${p.type} ${at} ${p.button ?? 'left'}${alt}`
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
}

/** A space may arrive as the character or under a name. */
const SPACES = new Set([' ', 'space', 'spacebar'])

export function keyLine(k: ClientKeyEvent): string | undefined {
  if (k.meta) return undefined
  const named = KEYS[k.key]
  if (named !== undefined) return `key ${named}`
  if (SPACES.has(k.key)) return 'text " "'
  // A key the host has no name for arrives as the bytes the terminal sent for
  // it: an escape and a code, which is nothing typed.
  if (k.key.startsWith('\u001b')) return undefined
  if (k.ctrl) return /^[a-z]$/.test(k.key) ? `control ${k.key}` : undefined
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
