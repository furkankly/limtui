import { expect, test } from 'claude-code/testing'
import { keyLine, mouseLine, readAsked, readLine, unseen, wheelLines } from '../hooks/lines'

test('a frame line is read only as an Image can take it', () => {
  const good = { says: 'frame', shm: '/limtui-12-3', width: 280, height: 600, columns: 28, rows: 30, column: 6, row: 1 }
  expect(readLine(JSON.stringify(good))).toEqual({ says: 'frame', frame: { ...good, says: undefined } })
  // Where in the room it goes is the room's start where it is not said.
  const { column: _c, row: _r, ...nowhere } = good
  expect(readLine(JSON.stringify(nowhere))).toEqual({ says: 'frame', frame: { ...good, says: undefined, column: 0, row: 0 } })
  for (const bad of [
    { ...good, shm: 'limtui-1' },
    { ...good, shm: '/a/b' },
    { ...good, shm: '/a-name-longer-than-macos-takes-it' },
    { ...good, width: 5000 },
    { ...good, columns: 0 },
    { ...good, rows: 2.5 },
    { ...good, height: '600' },
  ]) {
    expect(readLine(JSON.stringify(bad)), JSON.stringify(bad)).toBeUndefined()
  }
  expect(readLine('not json')).toBeUndefined()
  expect(readLine('null')).toBeUndefined()
  expect(readLine('{"says":"error"}')).toEqual({ says: 'error', text: 'it failed without saying why' })
})

test('the command is read into the child\'s words', () => {
  expect(readAsked('  ')).toMatchObject({ does: 'show', words: [] })
  expect(readAsked(' iphone ')).toEqual({ does: 'help' })
  expect(readAsked('open windows_euca_01')).toMatchObject({ words: ['open', 'windows_euca_01'], isDesktop: true })
  expect(readAsked('stop')).toEqual({ does: 'close' })
  expect(readAsked('open -rf')).toEqual({ does: 'help' })
})

test('the pointer is told as a terminal reports the mouse, in pixels of the room', () => {
  const cell = { width: 10, height: 20 }
  expect(mouseLine({ type: 'down', x: 0, y: 0, button: 'right' }, cell)).toBe('mouse 2 5 10')
  expect(mouseLine({ type: 'up', x: 0, y: 0, button: 'right' }, cell)).toBe('mouse 2 5 10 up')
  expect(mouseLine({ type: 'move', x: 3, y: 4 }, cell)).toBe('mouse 35 35 90')
  expect(mouseLine({ type: 'move', x: 3, y: 4, button: 'left' }, cell)).toBe('mouse 32 35 90')
  // Alt with the primary button pinches a phone.
  expect(mouseLine({ type: 'down', x: 2, y: 7, button: 'left', alt: true }, cell)).toBe('mouse 8 25 150')
  expect(mouseLine({ type: 'down', x: 1, y: 1, button: 'left', fine: { x: 1.25, y: 1.5 } }, cell)).toBe('mouse 0 13 30')
  // Held past the edge, a move is pinned at it.
  expect(mouseLine({ type: 'move', x: -3, y: 0, button: 'left' }, cell)).toBe('mouse 32 0 10')
  expect(mouseLine({ type: 'enter', x: 0, y: 0 }, cell)).toBeUndefined()
})

test('the wheel is a line a notch', () => {
  const cell = { width: 10, height: 20 }
  expect(wheelLines(2, 3, -2, cell)).toEqual(['mouse 64 25 70', 'mouse 64 25 70'])
  expect(wheelLines(2, 3, 1, cell)).toEqual(['mouse 65 25 70'])
  expect(wheelLines(2, 3, 40, cell)).toHaveLength(5)
})

test("the console's lines are read, and a bad one is not", () => {
  const chrome = readLine(JSON.stringify({ says: 'chrome', rows: [[['ab', '#1b1b1b', null, 1]]], mark: { column: 2, row: 1, columns: 3 } }))
  expect(chrome).toEqual({ says: 'chrome', rows: [[['ab', '#1b1b1b', null, 1]]], mark: { column: 2, row: 1, columns: 3 } })
  expect(readLine(JSON.stringify({ says: 'chrome', rows: [[['ab', 'red', null, 1]]] }))).toBeUndefined()
  // 3 by 1 pixels are 12 bytes, 16 letters of base64.
  const rgba = 'A'.repeat(16)
  expect(readLine(JSON.stringify({ says: 'mark', rgba, width: 3, height: 1, columns: 1 }))).toEqual({
    says: 'mark',
    mark: { rgba, width: 3, height: 1, columns: 1 },
  })
  expect(readLine(JSON.stringify({ says: 'mark', rgba, width: 30, height: 20, columns: 3 }))).toBeUndefined()
  expect(readLine('{"says":"copy","text":"hi"}')).toEqual({ says: 'copy', text: 'hi' })
  expect(readLine('{"says":"notice","title":"App crashed","text":"x"}')).toEqual({ says: 'notice', title: 'App crashed', text: 'x' })
  expect(readLine('{"says":"closed"}')).toEqual({ says: 'closed' })
})

test('keys are named, typed or left out', () => {
  expect(keyLine({ key: 'pagedown' })).toBe('key pagedown')
  expect(keyLine({ key: ' ' })).toBe('text " "')
  expect(keyLine({ key: 'a\nb"' })).toBe('text "a b\\""')
  // What is held goes with it; a Client's meta is Alt.
  expect(keyLine({ key: 'up', shift: true, meta: true })).toBe('key up shift alt')
  expect(keyLine({ key: 'f5' })).toBe('key f5')
  expect(keyLine({ key: 'v', meta: true })).toBe('key "v" alt')
  expect(keyLine({ key: '1', ctrl: true })).toBe('key "1" ctrl')
  expect(keyLine({ key: 'space', ctrl: true })).toBe('key " " ctrl')
  expect(keyLine({ key: 'c', ctrl: true })).toBe('control c')
  expect(keyLine({ key: 'ab', ctrl: true })).toBeUndefined()
  // A key without a name, as the terminal's bytes.
  expect(keyLine({ key: '\u001b[15;2~' })).toBe('keys "\\u001b[15;2~"')
})

test('each numbered line is passed on once, also from a remounted overlay', () => {
  const first = unseen([{ seq: 1, line: 'a' }, { seq: 2, line: 'b' }], 0)
  expect(first).toEqual({ lines: ['a', 'b'], seen: 2 })
  expect(unseen([{ seq: 2, line: 'b' }, { seq: 3, line: 'c' }], 2)).toEqual({ lines: ['c'], seen: 3 })
  expect(unseen([{ seq: 1, line: 'again' }], 3)).toEqual({ lines: ['again'], seen: 1 })
  expect(unseen([], 3)).toEqual({ lines: [], seen: 3 })
})
