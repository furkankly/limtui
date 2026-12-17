import type { ClientModule } from 'claude-code'

import { keyLine, pointerLine, type Numbered } from './lines'

// A transparent region over the machine's picture, which takes no input of
// its own: an `Image` is a leaf. It turns the pointer and the keys into the
// child's lines and posts them; what a button or a key means is the machine's.
//
// A post landing in the same frame as an undelivered one replaces it, so each
// carries the newest lines with their numbers, and the hooks module passes on
// the ones it has not seen.

export type ViewProps = { columns: number; rows: number }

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
      const isMoveRun = lines.at(-1)?.line.startsWith('pointer move ') && line.startsWith('pointer move ')
      lines = [...(isMoveRun ? lines.slice(0, -1) : lines), { seq, line }].slice(-KEPT)
      surface.post({ lines })
    }
    surface.onKey(k => push(keyLine(k)))
    state = { push }
    surface.setState(state)
  }
  // Set on every call, so a pointer is scaled to the newest size.
  const { push } = state
  surface.onPointer(p => push(pointerLine(p, surface.columns || props.columns, surface.rows || props.rows)))

  const { Box } = surface.elements
  return Box({ width: props.columns, height: props.rows })
}

export default View
