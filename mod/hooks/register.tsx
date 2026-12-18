import type { EngineInterface, Register } from 'claude-code'

import {
  LIMRUN_MCP,
  LIMRUN_MCP_DELETE,
  LIMRUN_MCP_STREAM,
  limActs,
  machineIn,
  readAsked,
  readLine,
  unseen,
  wholeLines,
  type Asked,
  type Frame,
  type Post,
} from './lines'
import type { ViewProps } from './view'

// A machine's screen in a pane, live, with the person's mouse and keys.
//
// The work is the binary's: `sidescreen <machine> --pipe` starts the machine,
// decodes its video, and puts each frame in shared memory under a name it
// writes on a line. This module is the host of that pipe. It hands each name
// to the terminal, which reads the pixels itself, so none crosses here; it
// tells the child how much room the pane has; and it passes on what the
// overlay heard. The child deletes the machine it started when it ends.
//
// It also follows the agent. Machines are Limrun's to start, through its `lim`
// CLI or its MCP server, as Limrun's own skills teach the agent; when the agent
// starts one, or asks Limrun to show one, the pane shows it, and when the agent
// deletes it, the pane closes. Nothing is asked of the agent for that.
//
//   lines.ts   the child's lines and the overlay's, read and written
//   view.tsx   the overlay on the picture, which takes the pointer and keys

/** The pane, and the picture in it. */
const PANE = 'sidescreen'
const VIEW = 'view'
const TOOL = 'mcp__sidescreen__screen'

/**
 * The binary, unless the `binary` option names another. A default here and
 * not only in the manifest: nothing promises an unset option arrives.
 */
const DEFAULT_BINARY = 'sidescreen'
let binary = DEFAULT_BINARY

/** Whether the pane follows the machines the agent starts. The `follow` option. */
let follows = true

/** Where this session is drawn. Following is for a terminal: elsewhere Limrun's own view is there. */
let surface: string | undefined

/** A cell's pixels where the terminal has not said: the picture's shape is a guess there. */
const FALLBACK_CELL = { width: 8, height: 17 }

/** Rows under the picture: what is shown, then the buttons. */
const UNDER = 2

/**
 * The body asked for, beside the conversation (columns) or above the prompt
 * (rows): a phone is narrow and tall, a desktop wants what it can get. Each
 * is a request, and a size the person gave the pane wins.
 */
const PHONE = { columns: 46, rows: 44 }
const DESKTOP = { columns: 120, rows: 36 }

/** How long a child told to quit has to delete its machine before it is ended. */
const QUIT_MS = 30_000

/** A frame the terminal would not take is answered for this late, so a pane that cannot draw is not fed at full pace. */
const DENIED_MS = 250

const HELP =
  '/sidescreen iphone | android | windows | macos   start a cloud machine and show it (billed by the minute until closed)\n' +
  '/sidescreen open <id>                            show a machine that already runs\n' +
  '/sidescreen demo                                 a pretend phone, which costs nothing\n' +
  '/sidescreen close                                close the pane, and delete the machine it started'

type Child = Awaited<ReturnType<EngineInterface['process']['open']>>['token']

/** What is shown, from the child's start to its end. */
type Showing = {
  token: Child
  title: string
  isDesktop: boolean
  /** What stands in the pane while there is no picture. */
  status: string
  machine?: { id: string; kind: string }
  /** The newest frame the child named. */
  frame?: Frame
  /** Whether that frame is still to be answered for, which the drawing of it does. */
  isOwed: boolean
  /** The cells of the Image as last drawn: a blit has to be of that size. */
  drawn?: { columns: number; rows: number }
  /** The room last told to the child. */
  room: string
  /** Why the terminal would not take a frame, while it does not. */
  denied?: string
  /** The overlay's count of the lines passed on. */
  seen: number
  isLeaving: boolean
  error?: string
}

let showing: Showing | undefined
/** Why the last one ended, when it was not asked to. */
let ended = ''

/** One line to the child. Sends go in the order made. */
function say($: EngineInterface, s: Showing, line: string) {
  void $.process.send({ token: s.token, text: `${line}\n` }).catch(() => undefined)
}

const sourceOf = (frame: Frame) =>
  ({ shm: frame.shm, format: 'rgba', width: frame.width, height: frame.height }) as const

/** A frame the child named: swapped into the Image, or left for a drawing of the pane to mount. */
async function shown($: EngineInterface, s: Showing, frame: Frame) {
  s.frame = frame
  if (s.drawn?.columns !== frame.columns || s.drawn.rows !== frame.rows) {
    // An Image of another size, or none yet: only a drawing changes that,
    // and it answers for the frame.
    s.isOwed = true
    $.ui.invalidate('ui.render')
    return
  }
  const { deny } = await $.ui.blit({ requestId: PANE, key: VIEW, source: sourceOf(frame) })
  if (deny === undefined) {
    if (s.denied !== undefined) {
      s.denied = undefined
      $.ui.invalidate('ui.render')
    }
    say($, s, 'shown')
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
        else {
          if (said.says === 'starting') s.status = `starting ${said.kind}… this takes up to a minute`
          else if (said.says === 'machine') {
            s.machine = { id: said.id, kind: said.kind }
            s.status = `connecting to ${said.id}…`
          } else if (said.says === 'deleting') s.status = 'deleting the machine…'
          else s.error = said.text
          $.ui.invalidate('ui.render')
        }
      }
    }
  } catch (err) {
    s.error ??= String(err).slice(0, 200)
  }
  if (showing === s) showing = undefined
  // The child's own last words, when it did not say why in a line.
  const words = errors.trim().split('\n').at(-1) ?? ''
  ended = s.isLeaving ? '' : (s.error ?? words) || 'the machine went away'
  $.ui.invalidate('ui.render')
}

/** Starts the child for what was asked. Throws when it cannot be run. */
async function start($: EngineInterface, asked: Extract<Asked, { does: 'show' }>) {
  const { token } = await $.process.open({ argv: [binary, ...asked.words, '--pipe'] })
  const s: Showing = {
    token,
    title: asked.title,
    isDesktop: asked.isDesktop,
    status: 'starting…',
    isOwed: false,
    room: '',
    seen: 0,
    isLeaving: false,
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
 * Has the child quit, which is when it deletes the machine it started. It is
 * given time for that, and ended if it takes more.
 */
function leave($: EngineInterface) {
  const s = showing
  if (s === undefined || s.isLeaving) return
  s.isLeaving = true
  s.status = 'closing…'
  say($, s, 'quit')
  void $.clock
    .sleep(QUIT_MS)
    .then(() => (showing === s ? $.process.close({ token: s.token }) : undefined))
    .catch(() => undefined)
}

/**
 * Shows a machine the agent started or asked to show, unless the person has
 * the pane on another: theirs is not taken from them. `id` absent: the one
 * `lim` remembers for this workspace.
 */
async function follow($: EngineInterface, id: string | undefined): Promise<'shown' | 'waits' | undefined> {
  if (!follows || surface !== 'terminal' || showing !== undefined) return
  const kind = id?.split('_')[0] ?? ''
  const asked: Extract<Asked, { does: 'show' }> = {
    does: 'show',
    words: id === undefined ? [] : ['open', id],
    title: id ?? 'this workspace\'s machine',
    isDesktop: kind === 'windows' || kind === 'macos',
  }
  const text = await open($, asked, false)
  if (text.startsWith('could not run')) $.ui.toast(`sidescreen ${text}`)
  return showing === undefined ? undefined : text ? 'waits' : 'shown'
}

/** Opens the pane and starts what was asked; the words for whoever asked. */
async function open($: EngineInterface, asked: Extract<Asked, { does: 'show' }>, focus: boolean): Promise<string> {
  if (showing !== undefined) {
    return showing.isLeaving
      ? `${showing.title} is still closing; try again in a moment`
      : `${showing.title} is shown already: /sidescreen close first`
  }
  try {
    await start($, asked)
  } catch (err) {
    return `could not run ${binary}: ${String(err).slice(0, 160)}`
  }
  const placed = await $.ui.open({
    id: PANE,
    title: `sidescreen · ${asked.title}`,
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
      name: 'sidescreen',
      description: 'Show a cloud machine or phone live in a pane, and use it with the mouse and keys',
      argumentHint: '[iphone | android | windows | macos | demo | open <id> | close]',
      immediate: true,
    })
    await $.tool.register({
      name: 'screen',
      description:
        'Shows a machine in a pane beside the conversation, live, so the person can watch and use it ' +
        'while you work on it. `open` with a `kind` starts one: `iphone`, `android`, `windows` and `macos` ' +
        'are cloud machines from Limrun, billed by the minute until closed, so close what you open; `demo` is a ' +
        'pretend phone that costs nothing. `status` says what is shown and the machine\'s id, which the `lim` ' +
        'command takes to drive it. `close` closes the pane and deletes the machine it started. ' +
        'A machine takes up to a minute to start: `open` answers at once, and `status` has the id when it is there.',
      inputSchema: {
        type: 'object',
        properties: {
          action: { type: 'string', enum: ['open', 'status', 'close'] },
          kind: {
            type: 'string',
            enum: ['iphone', 'android', 'windows', 'macos', 'demo'],
            description: 'What to open. Only with `open`.',
          },
        },
        required: ['action'],
      },
    })
    return next(e)
  })

  on('command.run', { command: 'sidescreen' }, async ($, e) => {
    const asked = readAsked(e.args)
    if (asked.does === 'help') return { text: HELP }
    if (asked.does === 'close') {
      if (showing === undefined) return { text: 'nothing is shown' }
      leave($)
      await $.ui.close({ id: PANE })
      return {}
    }
    const text = await open($, asked, true)
    return text ? { text } : {}
  })

  // At `tool.run`, after the call is allowed: an answer at `tool.call` would
  // skip the permission check, and `open` spends the person's money.
  on('tool.run', { tool: TOOL }, async ($, e) => {
    const { action, kind } = e as { action?: unknown; kind?: unknown }
    if (action === 'status') {
      const s = showing
      if (s === undefined) return { result: ended ? `nothing is shown; the last ended: ${ended}` : 'nothing is shown' }
      if (s.machine === undefined) return { result: `${s.title}: ${s.status}` }
      const lim = s.machine.id.split('_')[0] ?? ''
      return {
        result:
          `${s.machine.kind} ${s.machine.id} is shown${s.frame === undefined ? ', and still connecting' : ''}. ` +
          `Drive it with \`lim ${lim} … --id ${s.machine.id}\` (\`lim ${lim} --help\` lists what it takes). ` +
          'Do not delete it yourself: closing the pane does.',
      }
    }
    if (action === 'close') {
      if (showing === undefined) return { result: 'nothing is shown' }
      leave($)
      await $.ui.close({ id: PANE })
      return { result: 'closing; the machine sidescreen started is being deleted' }
    }
    if (action !== 'open') return { deny: 'action is open, status or close' }
    const asked = readAsked(typeof kind === 'string' ? kind : '')
    // A machine that already runs is the person's to open, by its id.
    if (asked.does !== 'show' || asked.words[0] === 'open') {
      return { deny: 'kind is iphone, android, windows, macos or demo' }
    }
    const text = await open($, asked, false)
    if (showing === undefined || text.includes('already') || text.includes('closing')) return { deny: text }
    return { result: `starting ${asked.title}${text ? ` (${text})` : ''}; ask for status in a while` }
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    if (e.surface !== 'terminal') {
      const { Text } = $.ui.resolve(e)
      return <Text dimColor>sidescreen draws in a terminal that shows pictures: Ghostty or kitty.</Text>
    }
    const { Box, Button, Client, Image, Text } = $.ui.resolve(e)
    const s = showing
    if (s === undefined) {
      return (
        <Text dimColor wrap="wrap">
          {ended ? `it ended: ${ended}` : 'nothing is shown: /sidescreen iphone, android, windows, macos or demo'}
        </Text>
      )
    }

    // Recorded before anything else: this is the only place the pane's size
    // is known, and the child fits the picture to it.
    const { value: cell = FALLBACK_CELL } = await $.state.get({ plugin: 'engine', key: 'cellPixels' } as const)
    const cells = (n: number) => Math.min(255, Math.max(1, Math.floor(n)))
    const room = `room ${cells(e.props.bodyColumns)} ${cells(e.props.scroll.bodyRows - UNDER)} ${cell.width} ${cell.height}`
    const isNewRoom = room !== s.room
    if (isNewRoom) {
      s.room = room
      say($, s, room)
    }

    const frame = s.frame
    if (frame === undefined) {
      return (
        <Text dimColor={s.error === undefined} color={s.error === undefined ? undefined : 'error'} wrap="wrap">
          {s.error ?? s.status}
        </Text>
      )
    }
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
    const overlay: ViewProps = { columns: frame.columns, rows: frame.rows }
    const label = s.machine?.id ?? s.title

    return (
      <Box flexDirection="column">
        <Box position="relative" width={frame.columns} height={frame.rows}>
          <Image
            key={VIEW}
            source={sourceOf(frame)}
            columns={frame.columns}
            rows={frame.rows}
            alt={`${label}: this terminal cannot show its picture`}
          />
          <Box position="absolute" top={0} left={0} right={0} bottom={0}>
            <Client key="input" module="./view.tsx" props={overlay} width={frame.columns} height={frame.rows} />
          </Box>
        </Box>
        {s.denied === undefined ? (
          <Text dimColor wrap="truncate-end">
            {s.isLeaving ? s.status : `${label} · click it to type there, Esc to come back`}
          </Text>
        ) : (
          <Text color="warning" wrap="truncate-end">{`no picture: ${s.denied}`}</Text>
        )}
        <Box flexDirection="row" columnGap={2}>
          {s.isDesktop ? null : (
            <Button key="home" plain onPress={() => say($, s, 'key home')}>
              <Text backgroundColor="subtle" color="text">{' home '}</Text>
            </Button>
          )}
          {/* No hotkey: a letter pressed before a click has given the machine
              the keys would close it, and closing deletes the machine. */}
          <Button
            key="close"
            plain
            onPress={() => {
              leave($)
              void $.ui.close({ id: PANE })
            }}
          >
            <Text backgroundColor="subtle" color="text">{' close '}</Text>
            <Text dimColor>{s.machine === undefined ? '' : ' and delete the machine'}</Text>
          </Button>
        </Box>
      </Box>
    )
  })

  // The overlay's pointer and keys, passed on once each.
  on('ui.message', { requestId: PANE, element: 'input' }, async ($, e, next) => {
    const post = e.data as Post
    const s = showing
    if (s === undefined || s.isLeaving || !Array.isArray(post?.lines)) return next(e)
    const passed = unseen(post.lines, s.seen)
    s.seen = passed.seen
    for (const line of passed.lines) {
      // Only what a person does: the room and the quit are this module's.
      if (/^(pointer|key|text|control) /.test(line)) say($, s, line)
    }
    return next(e)
  })

  // The wheel over the picture scrolls the machine, not the pane; answering
  // keeps the pane where it is.
  on('ui.scroll', { requestId: PANE }, async ($, e, next) => {
    const s = showing
    const at = e.pointer
    if (e.origin.kind !== 'person' || s?.drawn === undefined || at === undefined) return next(e)
    const { columns, rows } = s.drawn
    if (at.column < 0 || at.column >= columns || at.row < 0 || at.row >= rows) return next(e)
    const part = (cell: number, of: number) => ((cell + 0.5) / of).toFixed(4)
    say($, s, `scroll ${part(at.column, columns)} ${part(at.row, rows)} ${e.by}`)
    return {}
  })

  // The agent's `lim <kind> create` and `delete`, however the command is
  // written. Acted on once the command has run, by what it printed.
  on('tool.call', { tool: 'Bash' }, async ($, e, next) => {
    const ran = await next(e)
    if (e.tool !== 'Bash' || e.run_in_background) return ran
    const acts = limActs(e.command)
    if (acts.length === 0) return ran
    const result = (ran as { result?: { stdout?: unknown } }).result
    const printed = typeof result?.stdout === 'string' ? result.stdout : ''
    const shown = showing?.machine
    for (const act of acts) {
      if (act.does === 'delete' && shown !== undefined && shown.id.startsWith(`${act.kind}_`)) {
        // With no id, lim deletes the one it remembers, which is the one followed.
        if (act.id === undefined || act.id === shown.id) {
          leave($)
          await $.ui.close({ id: PANE })
        }
      }
    }
    const created = acts.findLast(act => act.does === 'create')
    if (created !== undefined) {
      // Its id as printed; failing that, the machine lim remembers here.
      const id = machineIn(printed, created.kind)
      if (id !== undefined || /\bready\b|created/i.test(printed)) await follow($, id)
    }
    return ran
  })

  // Limrun's MCP server: a machine it started, or one the agent asks it to show.
  on('tool.call', { tool: LIMRUN_MCP }, async ($, e, next) => {
    const ran = await next(e)
    const asked = (e as { instanceId?: unknown }).instanceId
    const id = typeof asked === 'string' ? machineIn(asked) : machineIn(JSON.stringify(ran))
    if (id !== undefined && !('deny' in ran && ran.deny)) await follow($, id)
    return ran
  })

  // The agent asking Limrun to show the person a machine. Limrun's answer is
  // a page that apps drawing MCP Apps show inline; a terminal gets its link.
  // Shown in the pane instead, the agent is told so, and passes on no link.
  // At `tool.run`, as only there a plugin rewrites what the model reads.
  on('tool.run', { tool: LIMRUN_MCP_STREAM }, async ($, e, next) => {
    const ran = await next(e)
    const asked = (e as { instanceId?: unknown }).instanceId
    if ('deny' in ran && ran.deny) return ran
    if (ran.isError || typeof asked !== 'string' || machineIn(asked) === undefined) return ran
    const followed = await follow($, asked)
    // Shown by an earlier create, or just now; not the person's other machine.
    if (surface !== 'terminal' || showing?.machine?.id !== asked) return ran
    const link = /https:\/\/\S+?(?=["\s]|$)/.exec(ran.text ?? '')?.[0]
    const where =
      followed === 'waits'
        ? 'in the sidescreen pane, which opens beside this conversation once the terminal is wide enough'
        : 'live in the sidescreen pane beside this conversation'
    const text =
      `${asked} is showing ${where}, where the person can watch it and tap, click or type on it. ` +
      'Tell them it is in the pane. Give them no link unless they say they see no picture there ' +
      '(the pane draws pictures in Ghostty and kitty only)' +
      (link ? `; then this one: ${link}` : '') + '.'
    return { result: ran.result, content: [{ type: 'text' as const, text }] }
  })

  // The agent deleting the shown machine through Limrun's MCP server.
  on('tool.call', { tool: LIMRUN_MCP_DELETE }, async ($, e, next) => {
    const ran = await next(e)
    const asked = (e as { instanceId?: unknown }).instanceId
    if (!('deny' in ran && ran.deny) && showing !== undefined && asked === showing.machine?.id) {
      leave($)
      await $.ui.close({ id: PANE })
    }
    return ran
  })

  // The person's own close of the pane: the child quits, and deletes its machine.
  on('ui.close', async ($, e, next) => {
    if (e.id === PANE) leave($)
    return next(e)
  })
}
