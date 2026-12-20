import type { ClientModule } from 'claude-code'

import { keyLine, mouseLine, type Cell, type Numbered } from './lines'

// A transparent region over the console the child draws, which takes no
// input of its own: it turns the pointer and the keys into the child's lines
// and posts them, as a terminal would report them. What a click or a key
// means, on a button or on the machine, is the child's console's to say.
//
// A post landing in the same frame as an undelivered one replaces it, so each
// carries the newest lines with their numbers, and the hooks module passes on
// the ones it has not seen.

export type ViewProps = { columns: number; rows: number; cell: Cell }

/** Lines each post carries. */
const KEPT = 48

type ViewState = { push: (line: string | undefined) => void }

const View: ClientModule<ViewProps, ViewState> = (props, surface) => {
  let state = surface.state
  if (state === undefined) {
    let seq = 0
    let lines: Numbered[] = []
    const push = (line: string | undefined) => {
      if (line === undefined) return
      seq += 1
      // A move replaces the move before it: the machine wants where the
      // pointer is, not every place it crossed.
      const isMove = (l: string | undefined) => l !== undefined && /^mouse (3[2-9]|4\d|5\d|6[0-3]) /.test(l)
      const isMoveRun = isMove(lines.at(-1)?.line) && isMove(line)
      lines = [...(isMoveRun ? lines.slice(0, -1) : lines), { seq, line }].slice(-KEPT)
      surface.post({ lines })
    }
    surface.onKey(k => push(keyLine(k)))
    state = { push }
    surface.setState(state)
  }
  // Set on every call, so a pointer is told in the newest cell's pixels.
  const { push } = state
  surface.onPointer(p => push(mouseLine(p, props.cell)))

  const { Box } = surface.elements
  return Box({ width: props.columns, height: props.rows })
}

export default View
