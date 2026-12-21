import { expect, test } from 'claude-code/testing'
import { asked, chrome, frame, PANE, settle, world } from './world'

test('/limtui demo runs the child for a host, and tells it the room', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  expect(w.opened).toEqual([['limtui', 'demo', '--pipe']])

  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  // The pane's whole body, in cells of 10 by 20: the console lays itself out in it.
  expect(w.sent).toContain('room 40 32 10 20')
  expect((await ui.find({ type: 'Text' }))?.text).toMatch(/finding the machine/)
  w.say(`${JSON.stringify({ says: 'machine', id: 'ios_euca_01abcdefgh', kind: 'iphone' })}\n`)
  await settle()
  expect((await ui.find({ type: 'Text' }))?.text).toMatch(/connecting to ios_euca_01abcdefgh/)
  w.exit()
  await settle()
  await ui.unmount()
})

test('the first frame is drawn, and those after it are swapped in', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })

  w.say(`${frame(1)}\n`)
  await settle()
  const image = await ui.find({ type: 'Image', key: 'view' })
  expect(image?.props.source).toEqual({ shm: '/limtui-1-1', format: 'rgba', width: 280, height: 600 })
  expect([image?.props.columns, image?.props.rows]).toEqual([28, 30])
  expect(w.sent.filter(l => l === 'shown')).toHaveLength(1)
  expect(w.blits).toEqual([])

  // Two lines in one piece, and a third cut in half.
  const third = frame(3)
  w.say(`${frame(2)}\n${third.slice(0, 20)}`)
  w.say(`${third.slice(20)}\n`)
  await settle()
  expect(w.blits).toEqual(['/limtui-1-2', '/limtui-1-3'])
  expect(w.sent.filter(l => l === 'shown')).toHaveLength(3)

  // Another size needs a drawing, and the drawing answers for it.
  w.say(`${frame(4, 20, 30)}\n`)
  await settle()
  expect(w.blits).toHaveLength(2)
  expect((await ui.find({ type: 'Image', key: 'view' }))?.props.columns).toBe(20)
  expect(w.sent.filter(l => l === 'shown')).toHaveLength(4)
  w.exit()
  await settle()
  await ui.unmount()
})

test("the pane paints the console the child drew, and the picture where it said", async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  // 2 by 1 pixels are 8 bytes, 12 letters of base64.
  const rgba = 'A'.repeat(11) + '='
  w.say(`${JSON.stringify({ says: 'mark', rgba, width: 2, height: 1, columns: 2 })}\n`)
  w.say(`${frame(1)}\n`)
  await settle()
  expect((await ui.find({ type: 'Text', text: /limtui │ Test screen/ }))?.text).toBeDefined()
  expect((await ui.find({ type: 'Text', text: /Click the screen/ }))?.text).toBeDefined()
  const mark = await ui.find({ type: 'Image', key: 'mark' })
  expect(mark?.props.source).toEqual({ rgba, width: 2, height: 1 })
  // The console's next drawing, as the pointer is on a button.
  w.say(`${chrome(' Screenshot · save a picture of the screen on this computer')}\n`)
  await settle()
  expect((await ui.find({ type: 'Text', text: /Screenshot · save a picture/ }))?.text).toBeDefined()
  expect(w.sent.filter(l => l.startsWith('focus'))).toEqual([])
  // The pane gives the keys back: the child is told, once.
  await ui.unmount()
  const away = await $.ui.mount({ ...PANE, props: { ...PANE.props, isFocused: false }, surface: 'terminal' })
  await away.find({ type: 'Text', text: /Test screen/ })
  expect(w.sent.filter(l => l.startsWith('focus'))).toEqual(['focus out'])
  w.exit()
  await settle()
  await away.unmount()
})

test('a console that changes is drawn with a fresh frame, so the picture does not go', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  w.say(`${frame(1)}\n`)
  await settle()
  expect((await ui.find({ type: 'Image', key: 'view' }))?.props.source).toMatchObject({ shm: '/limtui-1-1' })
  w.holdWaits()
  const before = w.sent.length
  // The Stats tab's numbers move, twice: the child is asked once for its
  // newest frame, and the pane is not drawn without one.
  w.say(`${chrome(' Last second 3 fps')}\n`)
  w.say(`${chrome(' Last second 4 fps')}\n`)
  await settle()
  expect(w.sent.slice(before).filter(l => l === 'again')).toHaveLength(1)
  expect(await ui.find({ type: 'Text', text: /Last second/ })).toBeUndefined()
  // The frame it sends is drawn with the newest console: not swapped into a
  // drawing whose pixels the terminal no longer has.
  w.say(`${frame(2)}\n`)
  await settle()
  expect((await ui.find({ type: 'Text', text: /Last second 4 fps/ }))?.text).toBeDefined()
  expect((await ui.find({ type: 'Image', key: 'view' }))?.props.source).toMatchObject({ shm: '/limtui-1-2' })
  expect(w.blits).toEqual([])
  expect(w.sent.slice(before).filter(l => l === 'shown')).toHaveLength(1)
  // Frames after it are swapped in again.
  w.say(`${frame(3)}\n`)
  await settle()
  expect(w.blits).toEqual(['/limtui-1-3'])
  // No frame soon: the console is drawn anyway.
  w.say(`${chrome(' Last second 2 fps')}\n`)
  await settle()
  expect(await ui.find({ type: 'Text', text: /Last second 2 fps/ })).toBeUndefined()
  w.endWaits()
  await settle()
  expect((await ui.find({ type: 'Text', text: /Last second 2 fps/ }))?.text).toBeDefined()
  w.exit()
  await settle()
  await ui.unmount()
})

test('what the console asks of the host is done, and its close closes the pane', async ($, on) => {
  const w = world(on)
  const copied: string[] = []
  on('ui.copy', (_, e) => {
    copied.push(e.text)
    return { value: { isCopied: true as const } }
  })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  w.say(`${frame(1)}\n`)
  w.say('{"says":"copy","text":"lim ios connect"}\n')
  w.say('{"says":"notice","title":"App crashed","text":"Notes crashed on the iPhone"}\n')
  w.say('{"says":"closed"}\n')
  await settle()
  expect(copied).toEqual(['lim ios connect'])
  expect(w.toasts.some(t => t.includes('App crashed: Notes crashed on the iPhone'))).toBe(true)
  expect(w.closed).toContain('limtui')
  expect(w.sent).toContain('quit')
  w.exit()
  await settle()
  await ui.unmount()
})

test('a frame the terminal will not take is dropped, and the pane says why', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  w.say(`${frame(1)}\n`)
  await settle()
  expect(await ui.find({ type: 'Image', key: 'view' })).toBeDefined()
  w.deny('no placeholder images')
  w.say(`${frame(2)}\n`)
  await settle()
  expect(w.sent, 'sent').toContain('dropped')
  expect((await ui.find({ type: 'Text', text: /no picture/ }))?.text).toMatch(/no placeholder images/)
  w.exit()
  await settle()
  await ui.unmount()
})

test('the pointer and the keys reach the child as its lines', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  w.say(`${frame(1)}\n`)
  await settle()
  await ui.resize({ columns: 40, rows: 32, in: 'input' })

  const before = w.sent.length
  await ui.pointer({ type: 'down', x: 7, y: 15, button: 'left', fine: { x: 7, y: 22.5 }, in: 'input' })
  await ui.pointer({ type: 'move', x: 50, y: -3, button: 'left', in: 'input' })
  await ui.pointer({ type: 'up', x: 50, y: -3, button: 'left', in: 'input' })
  await ui.key({ key: 'h', in: 'input' })
  await ui.key({ key: 'return', in: 'input' })
  await ui.key({ key: 'c', ctrl: true, in: 'input' })
  await ui.key({ key: 'a', ctrl: true, shift: true, in: 'input' })
  await ui.key({ key: 'two  words', in: 'input' })
  await ui.key({ key: 'ls\rpwd', in: 'input' })
  await ui.key({ key: 'clear', in: 'input' })
  await ui.key({ key: '\u001b[1;5P', in: 'input' })
  await settle()

  // As a terminal reports them, in pixels of the room: what each means is
  // the console's to say.
  expect(w.sent.slice(before).filter(l => l !== 'shown' && l !== 'again')).toEqual([
    'mouse 0 70 450',
    'mouse 32 505 0',
    'mouse 0 505 0 up',
    'text "h"',
    'key enter',
    'control c',
    'key "a" shift ctrl',
    'text "two  words"',
    // A run with Enter in it: the Enter is the key, not a space.
    'text "ls"',
    'key enter',
    'text "pwd"',
    // `clear`, a key the child has no name for, is nothing.
    // A key that comes as the terminal's bytes (Ctrl+F1 here) goes as them.
    'keys "\\u001b[1;5P"',
  ])
  w.exit()
  await settle()
  await ui.unmount()
})

test('the wheel over the console is the console\'s, and the pane\'s below it', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('open windows_euca_01abcdefgh'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  w.say(`${frame(1, 28, 22)}\n`)
  await settle()
  expect(await ui.find({ type: 'Image', key: 'view' })).toBeDefined()
  const scroll = { component: 'Pane' as const, requestId: 'limtui', offset: 0, bodyRows: 32, contentRows: 34 }
  const over = await $.ui.scroll({ ...scroll, by: 2, origin: { kind: 'person' }, pointer: { column: 19, row: 10 } })
  expect(w.sent.slice(-2)).toEqual(['mouse 65 195 210', 'mouse 65 195 210'])
  expect(over).toEqual({})
  // Below the console it is the pane's.
  const before = w.sent.length
  await $.ui.scroll({ ...scroll, by: 2, origin: { kind: 'person' }, pointer: { column: 10, row: 33 } })
  expect(w.sent.slice(before).filter(l => l.startsWith('mouse'))).toEqual([])
  w.exit()
  await settle()
  await ui.unmount()
})

test('closing the pane has the child quit', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked(''))
  expect(w.opened).toEqual([['limtui', '--pipe']])
  const second = await $.command.run(asked('open android_euca_01abcdefgh'))
  expect(second.text).toMatch(/shown already/)
  expect(w.opened).toHaveLength(1)

  await $.command.run(asked('close'))
  expect(w.sent.at(-1)).toBe('quit')
  expect(w.closed).toEqual(['limtui'])
  const again = await $.command.run(asked('demo'))
  expect(again.text).toMatch(/still closing/)
  w.exit()
  await settle()
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect((await ui.find({ type: 'Text' }))?.text).toMatch(/nothing is shown/)
  await ui.unmount()
})

test('a child that ends by itself says why in the pane', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('open ios_euca_01abcdefgh'))
  w.say(`${JSON.stringify({ says: 'error', text: 'lim is not installed' })}\n`)
  w.exit()
  await settle()
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect((await ui.find({ type: 'Text' }))?.text).toBe('it ended: lim is not installed')
  await ui.unmount()
  // Its pane still closes.
  await $.command.run(asked('close'))
  expect(w.closed).toEqual(['limtui'])
})

test('the room is told in whole pixels, and the pointer in the same', async ($, on) => {
  const w = world(on)
  // A cell of fractional pixels, as some terminals measure it.
  w.cellPixels(10.4, 20.6)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect(w.sent.filter(l => l.startsWith('room'))).toEqual(['room 40 32 10 21'])
  w.exit()
  await settle()
  await ui.unmount()
})

test('a build machine is refused for the pane, saying why', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  const said = await $.command.run(asked('open xcode_euca_01abcdefgh'))
  expect('text' in said && said.text).toMatch(/xcode_euca_01abcdefgh is a build machine/)
  expect(w.opened).toEqual([])
  expect(w.opensAsked).toEqual([])
})

test('words it cannot act on are help, and nothing is started', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  // Machines are started through Limrun, never here.
  for (const args of ['help', 'iphone', 'windows', 'iphone --keep', 'open', 'open a b', 'open ../x', 'demo now']) {
    const said = await $.command.run(asked(args))
    expect(said.text, args).toMatch(/\/limtui open <id>/)
  }
  expect(w.opened).toEqual([])
})

test('another surface is told where it draws', async ($, on) => {
  world(on)
  for (const surface of ['desktop', 'vscode', 'mobile'] as const) {
    const ui = await $.ui.mount({ ...PANE, surface })
    expect((await ui.find({ type: 'Text' }))?.text).toMatch(/Ghostty, kitty or Rex/)
    await ui.unmount()
  }
})
