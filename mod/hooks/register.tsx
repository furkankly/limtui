import type { EngineInterface, Register } from 'claude-code'

import {
  LIMRUN_MCP,
  wheelLines,
  createdIn,
  deletedIn,
  isMachineId,
  limActs,
  machineIn,
  readAsked,
  readLine,
  unseen,
  wholeLines,
  type Asked,
  type Cell,
  type Frame,
  type MarkAt,
  type MarkImage,
  type Post,
  type Run,
} from './lines'
import type { ViewProps } from './view'

// A machine's screen in a pane, live, with the person's mouse and keys.
//
// The work is the binary's: `limtui [open <id>] --pipe` connects to a
// machine, decodes its video, and puts each frame in shared memory under a
// name it writes on a line. Its console, the same as in a terminal, it lays
// out in the pane's room and tells as rows of styled text. This module is the
// host of that pipe, and only paints and passes on: it draws the rows, hands
// each frame's name to the terminal, which reads the pixels itself, so none
// crosses here; it tells the child how much room the pane has; and it passes
// on the mouse and keys as a terminal would. What a click means, on a button
// or on the machine, is the console's to say, so the pane has every feature
// the terminal's console has that Claude Code lets a pane have.
//
// Machines are Limrun's: the agent starts, drives and deletes them with
// Limrun's `lim` CLI or MCP server, as Limrun's own skills teach it, and the
// pane shows each one the agent starts or shows. `lim <kind> create`, and
// Limrun's MCP `create-…` tools, start a machine, so the pane opens on it;
// MCP `stream-device` is the agent showing the person a machine, so the pane
// opens on it. Where it is the MCP server's, the agent is told the pane shows
// it. Deleting the machine shown, either way, closes the pane. The agent is
// given no tool of ours, and asked nothing.
//
// Where Claude Code says it cannot draw pictures in this terminal at all,
// though the terminal can (Rex is one), the machine moves to a split the
// terminal makes beside the conversation, `limtui … --split right`, which
// draws for itself; and so does every machine shown after it this session.
// Claude Code's own answer decides, not the terminal's name: a pane is
// used wherever it draws.
//
//   lines.ts   the child's lines and the overlay's, read and written
//   view.tsx   the overlay on the console, which takes the pointer and keys

/** The pane, and the picture in it. */
const PANE = 'limtui'
const VIEW = 'view'

/**
 * The binary, unless the `binary` option names another. A default here and
 * not only in the manifest: nothing promises an unset option arrives.
 */
const DEFAULT_BINARY = 'limtui'
let binary = DEFAULT_BINARY

/**
 * Why a frame was refused, when the refusal is for good: Claude Code draws no
 * pictures in this terminal. Any other refusal passes.
 */
const DRAWS_NEITHER = /terminal draws neither/

/** Whether this session shows machines in a split of the terminal's, not the pane. */
let splits = false
/** The machine last shown in a split, or `demo`. */
let inSplit: string | undefined
/** The splits this session opened, by what they show: only these it closes. */
const opened = new Set<string>()
/** Whether the last split asked for was one already open, so none opened. */
let wasOpen = false

/**
 * How long the agent's `stream-device` or create waits to learn whether the
 * pane draws: at most this, and never past its hook's budget, less a margin.
 */
const OUTCOME_MS = 15_000
const BUDGET_MARGIN_MS = 1_500

/**
 * How long `limtui … --split` may take: it waits up to 30 seconds for the
 * view in the split to show, and lim to find the machine before that.
 */
const SPLIT_MS = 90_000

/** What the engine says when the binary is not there to run. */
const MISSING = /ENOENT|not found|no such file/i

/** Whether the binary was found missing: the agent's machines are not followed till the person asks again. */
let isMissing = false

/** What the person is told when the binary is not there. */
const notInstalled = () =>
  `${binary === DEFAULT_BINARY ? 'limtui is' : `limtui (${binary}) is`} not installed: ` +
  'brew install furkankly/tap/limtui, or cargo install limtui'

/** Why the binary could not run, as the person reads it; and whether it is missing is recorded. */
function couldNotRun(err: unknown): string {
  const why = String(err)
  if (MISSING.test(why)) {
    isMissing = true
    return notInstalled()
  }
  return `could not run ${binary}: ${why.slice(0, 160)}`
}

/**
 * What a create that did not finish says, as `lim … create 2>&1` prints it:
 * "could not be created" has the word created in it too.
 */
const FAILED = /\b(?:error|failed|could not|cannot|can't)\b/i

/** Whether the pane follows the machines the agent starts. The `follow` option. */
let follows = true

/** Where this session is drawn. Following is for a terminal: elsewhere Limrun's own view is there. */
let surface: string | undefined

/** A cell's pixels where the terminal has not said: the picture's shape is a guess there. */
const FALLBACK_CELL = { width: 8, height: 17 }

/**
 * The body asked for, beside the conversation (columns) or above the prompt
 * (rows): the console around a phone, its inspector beside it, and a
 * desktop wants what it can get. Each is a request, and a size the person
 * gave the pane wins.
 */
const PHONE = { columns: 96, rows: 44 }
const DESKTOP = { columns: 140, rows: 44 }

/**
 * How long a child told to quit has to end before it is ended: a recording
 * it made is saved first, which lim downloads.
 */
const QUIT_MS = 120_000

/** A frame the terminal would not take is answered for this late, so a pane that cannot draw is not fed at full pace. */
const DENIED_MS = 250

/**
 * How long a console that changed waits for a frame to be drawn with. The
 * child sends its newest at once; a pane drawn without one shows none.
 */
const AGAIN_MS = 250

const HELP =
  '/limtui              show the Limrun machine the agent uses in this workspace\n' +
  '/limtui open <id>    show a Limrun machine by its id\n' +
  '/limtui demo         a test screen made on this computer, to check that limtui\n' +
  '                     shows here. Needs no Limrun machine\n' +
  '/limtui close        close the pane, or the split; the machine runs on\n' +
  '\n' +
  'Where Claude Code draws no pictures in this terminal, the machine is shown in\n' +
  'a split beside the conversation instead: in Rex, tmux or kitty.'

type Child = Awaited<ReturnType<EngineInterface['process']['open']>>['token']

/** What is shown, from the child's start to its end. */
type Showing = {
  token: Child
  title: string
  /** The words it was started with. */
  words: string[]
  isDesktop: boolean
  /** Whether a frame was drawn, or the child ended first; unknown till then. */
  outcome?: 'drawn' | 'ended'
  /** Its move to a split, once the pane was found to draw no pictures: why not, or ''. */
  moved?: Promise<string>
  /** What stands in the pane while there is no picture. */
  status: string
  machine?: { id: string; kind: string }
  /** The newest frame the child named. */
  frame?: Frame
  /** Whether that frame is still to be answered for, which the drawing of it does. */
  isOwed: boolean
  /** Whether the console changed, and the pane is drawn with the next frame. */
  wantsDraw: boolean
  /** The cells of the Image as last drawn: a blit has to be of that size. */
  drawn?: { columns: number; rows: number }
  /** The room last told to the child. */
  room: string
  /** Why the terminal would not take a frame, while it does not. */
  denied?: string
  /** The console as the child last drew it, and limtui's mark at its size. */
  chrome?: { rows: Run[][]; mark?: MarkAt }
  mark?: MarkImage
  /** A cell's pixels, as the pane was last drawn. */
  cell?: Cell
  /** Whether the pane had the keys, as last told to the child. */
  focus?: 'focus in' | 'focus out'
  /** The overlay's count of the lines passed on, and the mount that counted them. */
  seen: number
  mount?: string
  isLeaving: boolean
  /** Whether the child ended. */
  hasEnded: boolean
  /** Whether the pane opened on it by following the agent, not by the person's asking. */
  isFollowed: boolean
  error?: string
}

let showing: Showing | undefined
/** Why the last one ended, when it was not asked to. */
let ended = ''

/**
 * The machine the agent last started or showed, with lim or Limrun's MCP
 * server, till it is deleted: what `/limtui` alone shows. lim remembers its
 * own creates for the workspace; an MCP create it never sees.
 */
let agentMachine: string | undefined

/** One line to the child. Sends go in the order made. */
function say($: EngineInterface, s: Showing, line: string) {
  void $.process.send({ token: s.token, text: `${line}\n` }).catch(() => undefined)
}

const sourceOf = (frame: Frame) =>
  ({ shm: frame.shm, format: 'rgba', width: frame.width, height: frame.height }) as const

/** A frame the child named: swapped into the Image, or left for a drawing of the pane to mount. */
async function shown($: EngineInterface, s: Showing, frame: Frame) {
  s.frame = frame
  if (s.wantsDraw || s.drawn?.columns !== frame.columns || s.drawn.rows !== frame.rows) {
    s.wantsDraw = false
    // A console that changed, an Image of another size, or none yet: only a
    // drawing shows that, and it answers for the frame.
    s.isOwed = true
    $.ui.invalidate('ui.render')
    return
  }
  const { deny } = await $.ui.blit({ requestId: PANE, key: VIEW, source: sourceOf(frame) })
  if (deny === undefined) {
    s.outcome ??= 'drawn'
    if (s.denied !== undefined) {
      s.denied = undefined
      $.ui.invalidate('ui.render')
    }
    say($, s, 'shown')
    return
  }
  if (DRAWS_NEITHER.test(deny) && s.moved === undefined && !s.isLeaving) {
    say($, s, 'dropped')
    s.moved = moveToSplit($, s)
    return
  }
  if (s.denied !== deny) {
    s.denied = deny
    $.ui.invalidate('ui.render')
  }
  await $.clock.sleep(DENIED_MS)
  // Nobody read it, so the child removes it.
  say($, s, 'dropped')
}

/**
 * The pane drawn again, as its console changed. A picture is drawn again
 * with it, and the terminal removed the shown frame's pixels once it read
 * them: drawn now, the picture would be gone till the next frame, which a
 * still screen sends seldom. So the child is asked for its newest frame, and
 * the pane drawn with that; without one soon, drawn anyway.
 */
function redraw($: EngineInterface, s: Showing) {
  if (s.frame === undefined || s.drawn === undefined || s.isLeaving) {
    $.ui.invalidate('ui.render')
    return
  }
  // Asked already: that drawing shows this change too.
  if (s.wantsDraw) return
  s.wantsDraw = true
  say($, s, 'again')
  void $.clock
    .sleep(AGAIN_MS)
    .then(() => {
      if (!s.wantsDraw) return
      s.wantsDraw = false
      $.ui.invalidate('ui.render')
    })
    .catch(() => undefined)
}

/** Reads the child until it ends: the loop is how its lines are heard. */
async function pump($: EngineInterface, s: Showing) {
  let buffered = ''
  let errors = ''
  try {
    for (;;) {
      const piece = await $.process.read({ token: s.token })
      if ('exit' in piece) break
      if (!('text' in piece)) continue
      if (piece.stream === 'stderr') {
        errors = (errors + piece.text).slice(-400)
        continue
      }
      const { lines, rest } = wholeLines(buffered + piece.text)
      buffered = rest
      for (const line of lines) {
        const said = readLine(line)
        if (said === undefined) continue
        if (said.says === 'frame') await shown($, s, said.frame)
        else if (said.says === 'copy') {
          // The console said it copied: where nothing took it, the person is told.
          const copied = await $.ui.copy({ text: said.text }).catch(() => undefined)
          if (copied?.isCopied === false) $.ui.toast(`limtui: nothing was copied (${copied.reason})`)
        }
        else if (said.says === 'notice') $.ui.toast(`${said.title}: ${said.text}`)
        else if (said.says === 'closed') {
          // Closed from the console, as Close or Ctrl+Q: the pane goes too.
          leave($)
          await $.ui.close({ id: PANE }).catch(() => undefined)
        } else {
          if (said.says === 'machine') {
            s.machine = { id: said.id, kind: said.kind }
            s.status = `connecting to ${said.id}…`
          } else if (said.says === 'chrome') {
            s.chrome = { rows: said.rows, ...(said.mark ? { mark: said.mark } : {}) }
          } else if (said.says === 'mark') s.mark = said.mark
          else s.error = said.text
          redraw($, s)
        }
      }
    }
  } catch (err) {
    s.error ??= MISSING.test(String(err)) ? couldNotRun(err) : String(err).slice(0, 200)
    // No longer read: it is not left showing the machine to no one.
    say($, s, 'quit')
    await $.process.close({ token: s.token }).catch(() => undefined)
  }
  s.hasEnded = true
  if (s.moved === undefined) s.outcome ??= 'ended'
  // The child's own last words, when it did not say why in a line.
  const words = errors.trim().split('\n').at(-1) ?? ''
  if (showing !== s) return
  showing = undefined
  ended = s.isLeaving ? '' : (s.error ?? words) || 'the machine went away'
  if (isMissing && s.error === notInstalled()) $.ui.toast(s.error)
  $.ui.invalidate('ui.render')
}

/**
 * Shows in a split what the pane could not: this session's machines go there
 * from now on. Why it could not, or ''.
 */
async function moveToSplit($: EngineInterface, s: Showing): Promise<string> {
  splits = true
  leave($)
  await $.ui.close({ id: PANE })
  const why = await split($, s.machine === undefined ? s.words : ['open', s.machine.id])
  if (why) $.ui.toast(`limtui: ${why}`)
  return why
}

/**
 * Has the terminal open a split beside this pane showing what `words` name,
 * and waits until it shows. Why it did not, or ''.
 */
async function split($: EngineInterface, words: string[]): Promise<string> {
  let ran
  try {
    // Not the default 30 seconds: limtui itself waits as long for the view.
    ran = await $.process.run([binary, ...words, '--split', 'right'], { timeoutMs: SPLIT_MS })
  } catch (err) {
    return couldNotRun(err)
  }
  isMissing = false
  const last = (text: string) => text.trim().split('\n').at(-1) ?? ''
  if (ran.exitCode === 0) {
    try {
      const said = JSON.parse(last(ran.stdout)) as { says?: unknown; id?: unknown; already?: unknown }
      if (said.says === 'shown' && typeof said.id === 'string') {
        inSplit = said.id
        wasOpen = said.already === true
        // One already shown is someone else's, the person's own maybe.
        if (!wasOpen) opened.add(said.id)
        return ''
      }
    } catch {
      // Not its answer: said below.
    }
  }
  return last(ran.stderr).replace(/^limtui: /, '') || `${binary} ended with ${ran.exitCode}`
}

/**
 * Closes the split this session opened showing `id`, every one when absent.
 * The machine runs on.
 */
async function closeSplit($: EngineInterface, id?: string) {
  const closing = id === undefined ? [...opened] : opened.has(id) ? [id] : []
  for (const each of closing) {
    opened.delete(each)
    if (inSplit === each) inSplit = undefined
    await $.process.run([binary, 'close', each]).catch(() => undefined)
  }
}

/** Starts the child for what was asked. Throws when it cannot be run. */
async function start($: EngineInterface, asked: Extract<Asked, { does: 'show' }>, isFollowed: boolean) {
  const { token } = await $.process.open({ argv: [binary, ...asked.words, '--pipe'] })
  isMissing = false
  const s: Showing = {
    token,
    title: asked.title,
    words: asked.words,
    isDesktop: asked.isDesktop,
    status: 'finding the machine…',
    isOwed: false,
    wantsDraw: false,
    room: '',
    seen: 0,
    isLeaving: false,
    hasEnded: false,
    isFollowed,
  }
  // Opened by its id, the machine is known before the child says so, and a
  // delete in that time is not missed.
  const [word, id] = asked.words
  if (word === 'open' && id !== undefined) s.machine = { id, kind: id.split('_')[0] ?? '' }
  showing = s
  ended = ''
  void pump($, s)
  return s
}

/**
 * Has the child quit. It is given time to save a recording it made, and
 * ended if it takes more. The machine runs on.
 */
function leave($: EngineInterface) {
  const s = showing
  if (s === undefined || s.isLeaving) return
  s.isLeaving = true
  s.status = 'closing…'
  say($, s, 'quit')
  void $.clock
    .sleep(QUIT_MS)
    .then(() => (s.hasEnded ? undefined : $.process.close({ token: s.token })))
    .catch(() => undefined)
}

/**
 * Shows a machine the agent started or asked to show, unless the person has
 * the pane on another: theirs is not taken from them. One the pane shows
 * because it followed the agent gives way to the agent's next. `id` absent:
 * the one `lim` remembers for this workspace.
 */
async function follow(
  $: EngineInterface,
  id: string | undefined,
  kind = id?.split('_')[0] ?? '',
): Promise<'shown' | 'waits' | 'split' | undefined> {
  // Unnamed, it is the one lim remembers here, which /limtui alone asks for.
  agentMachine = id
  // Not there to run: said once, and not again at every create.
  if (!follows || surface !== 'terminal' || isMissing) return
  if (splits) {
    const why = await split($, id === undefined ? [] : ['open', id])
    if (why) $.ui.toast(`limtui: ${why}`)
    return why ? undefined : 'split'
  }
  const was = showing
  if (was !== undefined) {
    // The person's own, or the one asked for already.
    if (!was.isFollowed && !was.isLeaving) return
    if (id !== undefined && was.machine?.id === id && !was.isLeaving) return
    // The agent's last machine, or one closing: the new one takes the pane.
    leave($)
    showing = undefined
  }
  const asked: Extract<Asked, { does: 'show' }> = {
    does: 'show',
    words: id === undefined ? [] : ['open', id],
    title: id ?? 'this workspace\'s machine',
    isDesktop: kind === 'windows' || kind === 'macos',
  }
  const text = await open($, asked, false, true)
  if (showing === undefined && text) $.ui.toast(text.startsWith('limtui') ? text : `limtui: ${text}`)
  return showing === undefined ? undefined : text ? 'waits' : 'shown'
}

/** Opens the pane and starts what was asked; the words for whoever asked. */
async function open(
  $: EngineInterface,
  asked: Extract<Asked, { does: 'show' }>,
  focus: boolean,
  isFollowed = false,
): Promise<string> {
  if (splits) {
    const why = await split($, asked.words)
    if (why) return why
    return wasOpen
      ? `${asked.title} is already open in the split beside this conversation`
      : `${asked.title} opened in a split beside this conversation`
  }
  if (showing !== undefined) {
    return showing.isLeaving
      ? `${showing.title} is still closing; try again in a moment`
      : `${showing.title} is shown already: /limtui close first`
  }
  // `--pipe` names no build machine's screen: only a split of its own shows one.
  if (asked.isBuilder) {
    return `${asked.title} is a build machine, which has no screen for this pane: ` +
      `limtui open ${asked.title} shows it in a terminal`
  }
  try {
    await start($, asked, isFollowed)
  } catch (err) {
    return couldNotRun(err)
  }
  const placed = await $.ui.open({
    id: PANE,
    title: `limtui · ${asked.title}`,
    ...(focus ? { focus: true as const } : {}),
    ...(asked.isDesktop ? DESKTOP : PHONE),
  })
  return placed.isPlaced ? '' : 'started, and its pane opens when the terminal is wide enough for it'
}

export const register: Register = (on, options) => {
  if (typeof options.binary === 'string' && options.binary.trim()) binary = options.binary.trim()
  if (options.follow === false) follows = false

  on('session.start', async ($, e, next) => {
    surface = e.surface ?? undefined
    await $.command.register({
      name: 'limtui',
      description: 'Show a cloud machine or phone live in a pane, and use it with the mouse and keys',
      argumentHint: '[demo | open <id> | close]',
      immediate: true,
    })
    return next(e)
  })

  on('command.run', { command: 'limtui' }, async ($, e) => {
    const named = readAsked(e.args)
    // Nothing named: the machine the agent last started or showed, which an
    // MCP create leaves lim no record of; else the one lim remembers here.
    const asked = named.does === 'show' && named.words.length === 0 && agentMachine !== undefined
      ? readAsked(`open ${agentMachine}`)
      : named
    if (asked.does === 'help') return { text: HELP }
    if (asked.does === 'close') {
      // The pane may still be open on a viewer that ended by itself.
      if (showing !== undefined) leave($)
      await $.ui.close({ id: PANE })
      await closeSplit($)
      return {}
    }
    const text = await open($, asked, true)
    return text ? { text } : {}
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    if (e.surface !== 'terminal') {
      const { Text } = $.ui.resolve(e)
      return <Text dimColor>limtui draws in a terminal that shows pictures: Ghostty, kitty or Rex.</Text>
    }
    const { Box, Client, Image, Text } = $.ui.resolve(e)
    const s = showing
    if (s === undefined) {
      return (
        <Text dimColor wrap="wrap">
          {ended ? `it ended: ${ended}` : 'nothing is shown: /limtui shows the agent\'s machine'}
        </Text>
      )
    }

    // Recorded before anything else: this is the only place the pane's size
    // is known, and the child lays its console out in it.
    const { value: measured = FALLBACK_CELL } = await $.state.get({ plugin: 'engine', key: 'cellPixels' } as const)
    // Whole pixels, as the child reads the room; the pointer is told in the same.
    const cell = { width: Math.max(1, Math.round(measured.width)), height: Math.max(1, Math.round(measured.height)) }
    s.cell = cell
    const cells = (n: number) => Math.min(255, Math.max(1, Math.floor(n)))
    const room = { columns: cells(e.props.bodyColumns), rows: cells(e.props.scroll.bodyRows) }
    const roomLine = `room ${room.columns} ${room.rows} ${cell.width} ${cell.height}`
    const isNewRoom = roomLine !== s.room
    if (isNewRoom) {
      s.room = roomLine
      say($, s, roomLine)
    }

    // The pane gave the keys back, or took them: an iPhone's clipboard is
    // copied here as the person leaves, as when a terminal loses the front.
    const focus = e.props.isFocused ? 'focus in' : 'focus out'
    if (focus !== (s.focus ?? 'focus in')) say($, s, focus)
    s.focus = focus

    // The console, as the child drew it: until it has, what is happening.
    const chrome = s.chrome
    if (chrome === undefined || s.isLeaving) {
      return (
        <Text dimColor={s.error === undefined} color={s.error === undefined ? undefined : 'error'} wrap="wrap">
          {s.error ?? s.status}
        </Text>
      )
    }
    const frame = s.frame
    if (frame !== undefined) {
      if (s.isOwed) {
        // This drawing is what shows the frame.
        s.isOwed = false
        say($, s, 'shown')
      } else if (!isNewRoom) {
        // The terminal removed the pixels once it had read them, so a drawing
        // made for another reason has none to show: the child sends them again.
        say($, s, 'again')
      }
      s.drawn = { columns: frame.columns, rows: frame.rows }
    }
    const label = s.machine?.id ?? s.title
    const width = Math.max(1, ...chrome.rows.map(r => r.reduce((n, [text]) => n + text.length, 0)))
    const overlay: ViewProps = { columns: room.columns, rows: chrome.rows.length || 1, cell }
    const mark = chrome.mark !== undefined && s.mark?.columns === chrome.mark.columns ? s.mark : undefined

    return (
      <Box position="relative" width={Math.min(room.columns, width)} height={chrome.rows.length}>
        <Box flexDirection="column">
          {chrome.rows.map((runs, y) => (
            <Text key={`row-${y}`} wrap="truncate-end">
              {runs.map(([text, fg, bg, flags], x) => (
                <Text
                  key={`run-${x}`}
                  color={fg ?? undefined}
                  backgroundColor={bg ?? undefined}
                  bold={(flags & 1) !== 0}
                  underline={(flags & 2) !== 0}
                >
                  {text}
                </Text>
              ))}
            </Text>
          ))}
        </Box>
        {frame === undefined ? null : (
          <Box position="absolute" top={frame.row} left={frame.column}>
            <Image
              key={VIEW}
              source={sourceOf(frame)}
              columns={frame.columns}
              rows={frame.rows}
              alt={s.denied === undefined ? `${label}: this terminal cannot show its picture` : `no picture: ${s.denied}`}
            />
          </Box>
        )}
        {frame === undefined || s.denied === undefined ? null : (
          <Box position="absolute" top={frame.row} left={frame.column} width={frame.columns}>
            <Text color="error" wrap="wrap">{`no picture: ${s.denied}`}</Text>
          </Box>
        )}
        {mark === undefined || chrome.mark === undefined ? null : (
          <Box position="absolute" top={chrome.mark.row} left={chrome.mark.column}>
            <Image
              key="mark"
              source={{ rgba: mark.rgba, width: mark.width, height: mark.height }}
              columns={mark.columns}
              rows={1}
              alt=" "
            />
          </Box>
        )}
        <Box position="absolute" top={0} left={0} right={0} bottom={0}>
          <Client key="input" module="./view.tsx" props={overlay} width={overlay.columns} height={overlay.rows} />
        </Box>
      </Box>
    )
  })

  // The overlay's pointer and keys, passed on once each.
  on('ui.message', { requestId: PANE, element: 'input' }, async ($, e, next) => {
    const post = e.data as Post
    const s = showing
    if (s === undefined || s.isLeaving || !Array.isArray(post?.lines)) return next(e)
    // Another mount of the overlay counts from one again.
    const mount = typeof post.mount === 'string' ? post.mount : undefined
    const passed = unseen(post.lines, s.seen, mount !== s.mount)
    s.mount = mount
    s.seen = passed.seen
    for (const line of passed.lines) {
      // Only what a person does: the room and the quit are this module's.
      if (/^(mouse|keys?|text|control) /.test(line)) say($, s, line)
    }
    return next(e)
  })

  // The wheel over the console is the console's, as in a terminal: it
  // scrolls a list, or the machine under the picture. Answering keeps the
  // pane where it is.
  on('ui.scroll', { requestId: PANE }, async ($, e, next) => {
    const s = showing
    const at = e.pointer
    if (e.origin.kind !== 'person' || s?.chrome === undefined || s.cell === undefined || at === undefined) return next(e)
    if (at.column < 0 || at.row < 0 || at.row >= s.chrome.rows.length) return next(e)
    for (const line of wheelLines(at.column, at.row, e.by, s.cell)) say($, s, line)
    return {}
  }).catch(($, e, next) => next(e))

  // The agent's `lim <kind> create` and `delete`, as the shell reads the
  // command: not its words in quotes, nor a `--help`. Acted on once the command
  // has run, by what it printed: a delete only where lim says it deleted the
  // machine, and a create's machine only as lim printed it, never one deleted.
  on('tool.call', { tool: 'Bash' }, async ($, e, next) => {
    const ran = await next(e)
    if (e.tool !== 'Bash' || e.run_in_background) return ran
    // What the agent ran is answered whatever happens here.
    try {
      const acts = limActs(e.command)
      if (acts.length === 0) return ran
      const isError = 'isError' in ran && ran.isError === true
      const result = isError ? undefined : (ran as { result?: { stdout?: unknown; stderr?: unknown; interrupted?: unknown } }).result
      const printed = typeof result?.stdout === 'string' ? result.stdout : ''
      const errors = typeof result?.stderr === 'string' ? result.stderr : ''
      // An error's text holds what was printed before it.
      const said = isError ? (typeof ran.text === 'string' ? ran.text : '') : printed
      // A delete, or a `create --rm` stopped: the machine lim says is gone.
      for (const kind of new Set(acts.map(act => act.kind))) {
        const gone = deletedIn(said, kind)
        if (showing?.machine !== undefined && gone.includes(showing.machine.id)) {
          leave($)
          await $.ui.close({ id: PANE })
        }
        for (const id of gone) {
          if (agentMachine === id) agentMachine = undefined
          await closeSplit($, id)
        }
      }
      const created = acts.findLast(act => act.does === 'create')
      if (created === undefined || result === undefined || result.interrupted === true) return ran
      const id = createdIn(printed, created.kind)
      // No id printed at all: the machine lim remembers here, where the create
      // says it is done, or where its output went elsewhere (`ID=$(lim ios
      // create --json | jq …)`) and nothing says it failed.
      const isUnnamed = machineIn(printed, created.kind) === undefined
      const isDone = /\bready\b|\bcreated\b/i.test(printed) && !FAILED.test(printed)
      const isCapturedFine = created.isCaptured === true && !FAILED.test(`${printed}\n${errors}`)
      if (id !== undefined || (isUnnamed && (isDone || isCapturedFine))) await follow($, id, created.kind)
    } catch {
      // The pane's trouble, not the agent's.
    }
    return ran
  }).catch(($, e, next) => next(e))

  // Limrun's MCP server. A `create-…` is the agent starting a machine, as
  // `lim <kind> create` is: the pane opens on it, and the agent is told so
  // beside Limrun's answer. `stream-device` is the agent showing the person a
  // machine: Limrun answers with a page that apps drawing MCP Apps show
  // inline, and a terminal gets its link. Shown in the pane instead, the
  // agent is told so, and passes on no link. `delete-instance` of the machine
  // shown closes the pane. At `tool.run`, as only there a plugin rewrites what
  // the model reads, and after the call was allowed and answered.
  on('tool.run', { tool: LIMRUN_MCP }, async ($, e, next) => {
    const ran = await next(e)
    if (('deny' in ran && ran.deny) || ran.isError) return ran
    const isCreate = /__create-[a-z-]+$/.test(e.tool)
    // A create names its new machine in its answer; the others are asked one.
    const asked = isCreate
      ? machineIn(`${ran.text ?? ''} ${JSON.stringify(ran.result ?? null)}`)
      : (e as { instanceId?: unknown }).instanceId
    if (typeof asked !== 'string') return ran
    // What Limrun answered reaches the agent whatever happens to the pane.
    try {
      if (e.tool.endsWith('__delete-instance')) {
        if (agentMachine === asked) agentMachine = undefined
        if (showing !== undefined && asked === showing.machine?.id) {
          leave($)
          await $.ui.close({ id: PANE })
        }
        await closeSplit($, asked)
        return ran
      }
      if (!isMachineId(asked)) return ran
      let followed = await follow($, asked)
      const s = showing
      if (followed === 'shown' && s?.machine?.id === asked) {
        // Whether the pane draws is known from the first frames: the agent is
        // told where it really is. A sleep spends the hook's own budget, so the
        // wait ends well inside it.
        const left = () => next.budget.remainingMs - BUDGET_MARGIN_MS
        for (let waited = 0; s.outcome === undefined && s.moved === undefined && waited < OUTCOME_MS; waited += 250) {
          if (left() < 250) break
          await $.clock.sleep(250, { signal: next.signal })
        }
        if (s.moved !== undefined) {
          // The move to a split runs a command; awaited no longer than the budget lets.
          const wait = Math.max(0, Math.min(SPLIT_MS, left()))
          const timer = new AbortController()
          const stop = () => timer.abort()
          next.signal.addEventListener('abort', stop)
          const why = await Promise.race([
            s.moved,
            $.clock.sleep(wait, { signal: timer.signal }).then(
              () => 'not yet known',
              () => 'not yet known',
            ),
          ]).finally(() => {
            next.signal.removeEventListener('abort', stop)
            stop()
          })
          followed = why ? undefined : 'split'
        }
      }
      const link = /https:\/\/\S+?(?=["\s]|$)/.exec(ran.text ?? '')?.[0]
      const where =
        followed === 'split' && inSplit === asked
          ? 'live in a terminal split beside this conversation'
          : showing?.machine?.id !== asked || showing.isLeaving
            ? undefined
            : followed === 'waits'
              ? 'in the limtui pane, which opens beside this conversation once the terminal is wide enough'
              : 'live in the limtui pane beside this conversation'
      // Shown just now, or before; not the person's own other machine.
      if (surface !== 'terminal' || where === undefined) return ran
      const there = followed === 'split' ? 'the split' : 'the pane'
      const shown =
        `${asked} is showing ${where}, where the person can watch it and tap, click or type on it. ` +
        `Tell them it is in ${there}`
      if (isCreate) {
        // Limrun's answer stands, with the id the agent drives it by.
        const said = ran.text ?? JSON.stringify(ran.result ?? null)
        const text = `${shown}. It needs no stream-device to be seen.`
        return { result: ran.result, content: [{ type: 'text' as const, text: said }, { type: 'text' as const, text }] }
      }
      const text =
        `${shown}. Give them no link unless they say they see no picture there` +
        (link ? `; then this one: ${link}` : '') + '.'
      return { result: ran.result, content: [{ type: 'text' as const, text }] }
    } catch {
      return ran
    }
  }).catch(($, e, next) => next(e))

  // The person's own close of the pane: the child quits. The machine runs on.
  on('ui.close', async ($, e, next) => {
    if (e.id === PANE) leave($)
    return next(e)
  }).catch(($, e, next) => next(e))
}
