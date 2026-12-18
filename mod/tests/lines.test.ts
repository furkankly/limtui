import { expect, test } from 'claude-code/testing'
import { keyLine, pointerLine, readAsked, readLine, unseen } from '../hooks/lines'

test('a frame line is read only as an Image can take it', () => {
  const good = { says: 'frame', shm: '/limview-12-3', width: 280, height: 600, columns: 28, rows: 30 }
  expect(readLine(JSON.stringify(good))).toEqual({ says: 'frame', frame: { ...good, says: undefined } })
  for (const bad of [
    { ...good, shm: 'limview-1' },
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

test('a pointer is a part of the picture', () => {
  expect(pointerLine({ type: 'down', x: 0, y: 0, button: 'right' }, 10, 10)).toBe('pointer down 0.0500 0.0500 right')
  expect(pointerLine({ type: 'move', x: 3, y: 4 }, 10, 10)).toBe('pointer move 0.3500 0.4500')
  expect(pointerLine({ type: 'down', x: 2, y: 7, button: 'left', alt: true }, 10, 10)).toBe(
    'pointer down 0.2500 0.7500 left alt',
  )
  expect(pointerLine({ type: 'move', x: 3, y: 4, button: 'left', alt: true }, 10, 10)).toBe('pointer move 0.3500 0.4500 alt')
  expect(pointerLine({ type: 'enter', x: 0, y: 0 }, 10, 10)).toBeUndefined()
  expect(pointerLine({ type: 'down', x: 0, y: 0 }, 0, 10)).toBeUndefined()
})

test('keys are named, typed or left out', () => {
  expect(keyLine({ key: 'pagedown' })).toBe('key pagedown')
  expect(keyLine({ key: ' ' })).toBe('text " "')
  expect(keyLine({ key: 'a\nb"' })).toBe('text "a b\\""')
  expect(keyLine({ key: 'v', meta: true })).toBeUndefined()
  expect(keyLine({ key: '1', ctrl: true })).toBeUndefined()
})

test('each numbered line is passed on once, also from a remounted overlay', () => {
  const first = unseen([{ seq: 1, line: 'a' }, { seq: 2, line: 'b' }], 0)
  expect(first).toEqual({ lines: ['a', 'b'], seen: 2 })
  expect(unseen([{ seq: 2, line: 'b' }, { seq: 3, line: 'c' }], 2)).toEqual({ lines: ['c'], seen: 3 })
  expect(unseen([{ seq: 1, line: 'again' }], 3)).toEqual({ lines: ['again'], seen: 1 })
  expect(unseen([], 3)).toEqual({ lines: [], seen: 3 })
})
