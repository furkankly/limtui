import { expect, test } from 'claude-code/testing'
import { asked, frame, PANE, settle, world } from './world'

test('/sidescreen demo runs the child for a host, and tells it the room', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('demo'))
  expect(w.opened).toEqual([['sidescreen', 'demo', '--pipe']])

  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  // 32 rows less the two under the picture, in cells of 10 by 20.
  expect(w.sent).toContain('room 40 30 10 20')
  expect((await ui.find({ type: 'Text' }))?.text).toMatch(/starting/)
  w.say(`${JSON.stringify({ says: 'starting', kind: 'iphone' })}\n`)
  await settle()
  expect((await ui.find({ type: 'Text' }))?.text).toMatch(/starting iphone/)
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
  expect(image?.props.source).toEqual({ shm: '/sidescreen-1-1', format: 'rgba', width: 280, height: 600 })
  expect([image?.props.columns, image?.props.rows]).toEqual([28, 30])
  expect(w.sent.filter(l => l === 'shown')).toHaveLength(1)
  expect(w.blits).toEqual([])

  // Two lines in one piece, and a third cut in half.
  const third = frame(3)
  w.say(`${frame(2)}\n${third.slice(0, 20)}`)
  w.say(`${third.slice(20)}\n`)
  await settle()
  expect(w.blits).toEqual(['/sidescreen-1-2', '/sidescreen-1-3'])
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
  await ui.resize({ columns: 28, rows: 30, in: 'input' })

  const before = w.sent.length
  await ui.pointer({ type: 'down', x: 7, y: 15, button: 'left', fine: { x: 7, y: 22.5 }, in: 'input' })
  await ui.pointer({ type: 'move', x: 50, y: -3, button: 'left', in: 'input' })
  await ui.pointer({ type: 'up', x: 50, y: -3, button: 'left', in: 'input' })
  await ui.key({ key: 'h', in: 'input' })
  await ui.key({ key: 'return', in: 'input' })
  await ui.key({ key: 'c', ctrl: true, in: 'input' })
  await ui.key({ key: 'two  words', in: 'input' })
  await ui.key({ key: '\u001b[24~', in: 'input' })
  await settle()

  expect(w.sent.slice(before).filter(l => l !== 'shown' && l !== 'again')).toEqual([
    'pointer down 0.2500 0.7500 left',
    'pointer move 1.0000 0.0000',
    'pointer up 1.0000 0.0000 left',
    'text "h"',
    'key enter',
    'control c',
    'text "two  words"',
  ])
  w.exit()
  await settle()
  await ui.unmount()
})

test('the wheel over the picture scrolls the machine, and the pane elsewhere', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('windows'))
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  w.say(`${frame(1, 40, 22)}\n`)
  await settle()
  expect(await ui.find({ type: 'Image', key: 'view' })).toBeDefined()
  const scroll = { component: 'Pane' as const, requestId: 'sidescreen', offset: 0, bodyRows: 32, contentRows: 24 }
  const over = await $.ui.scroll({ ...scroll, by: 2, origin: { kind: 'person' }, pointer: { column: 19, row: 10 } })
  expect(w.sent.at(-1)).toBe('scroll 0.4875 0.4773 2')
  expect(over).toEqual({})
  // Beside the picture it is the pane's.
  const before = w.sent.length
  await $.ui.scroll({ ...scroll, by: 2, origin: { kind: 'person' }, pointer: { column: 10, row: 23 } })
  expect(w.sent.slice(before).filter(l => l.startsWith('scroll'))).toEqual([])
  w.exit()
  await settle()
  await ui.unmount()
})

test('closing the pane has the child quit, which deletes its machine', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run(asked('iphone'))
  expect(w.opened).toEqual([['sidescreen', 'iphone', '--pipe']])
  const second = await $.command.run(asked('android'))
  expect(second.text).toMatch(/shown already/)
  expect(w.opened).toHaveLength(1)

  await $.command.run(asked('close'))
  expect(w.sent.at(-1)).toBe('quit')
  expect(w.closed).toEqual(['sidescreen'])
  const again = await $.command.run(asked('android'))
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
  await $.command.run(asked('iphone'))
  w.say(`${JSON.stringify({ says: 'error', text: 'lim is not installed' })}\n`)
  w.exit()
  await settle()
  const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
  expect((await ui.find({ type: 'Text' }))?.text).toBe('it ended: lim is not installed')
  await ui.unmount()
})

test('words it cannot act on are help, and nothing is started', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  for (const args of ['', 'ipad', 'iphone --keep', 'open', 'open a b', 'open ../x', 'demo now']) {
    const said = await $.command.run(asked(args))
    expect(said.text, args).toMatch(/\/sidescreen iphone/)
  }
  expect(w.opened).toEqual([])
})

test('the tool opens, says and closes, and its open waits for permission', async ($, on) => {
  const w = world(on)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  const tool = 'mcp__sidescreen__screen'

  expect((await $.tool.run({ tool, action: 'status' } as never)).result).toBe('nothing is shown')
  const bad = await $.tool.run({ tool, action: 'open', kind: 'open ios_1' } as never)
  expect(bad.deny).toMatch(/kind is/)
  const opened = await $.tool.run({ tool, action: 'open', kind: 'iphone' } as never)
  expect(opened.result).toMatch(/starting iphone/)
  expect(w.opened).toEqual([['sidescreen', 'iphone', '--pipe']])

  w.say(`${JSON.stringify({ says: 'machine', id: 'ios_euca_01', kind: 'iphone' })}\n`)
  await settle()
  const status = await $.tool.run({ tool, action: 'status' } as never)
  expect(status.result).toMatch(/ios_euca_01 is shown, and still connecting/)
  expect(status.result).toMatch(/lim ios … --id ios_euca_01/)

  const closed = await $.tool.run({ tool, action: 'close' } as never)
  expect(closed.result).toMatch(/deleted/)
  expect(w.sent.at(-1)).toBe('quit')
  w.exit()
  await settle()
})

test('another surface is told where it draws', async ($, on) => {
  world(on)
  for (const surface of ['desktop', 'vscode', 'mobile'] as const) {
    const ui = await $.ui.mount({ ...PANE, surface })
    expect((await ui.find({ type: 'Text' }))?.text).toMatch(/Ghostty or kitty/)
    await ui.unmount()
  }
})
