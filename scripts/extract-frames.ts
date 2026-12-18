#!/usr/bin/env bun
// Takes Limrun's device frames out of @limrun/ui (MIT): the images its
// RemoteControl draws around a device, and where the screen sits in each.
//
//   bun scripts/extract-frames.ts [the @limrun/ui package's folder]
//
// writes assets/frames/*.webp and assets/frames/frames.json, which limview
// builds into itself. Without a folder the newest package is fetched with npm
// into a temporary one. The package ships the frames inside its bundle, as
// data URLs, so they are read from there.

import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const root = join(import.meta.dir, '..')
const out = join(root, 'assets/frames')
const ui = process.argv[2] ?? fetched()

/** The newest @limrun/ui, unpacked: npm pack writes its tarball here. */
function fetched() {
  const at = mkdtempSync(join(tmpdir(), 'limrun-ui-'))
  const packed = Bun.spawnSync(['npm', 'pack', '@limrun/ui', '--silent'], { cwd: at })
  const file = packed.stdout.toString().trim().split('\n').at(-1)
  if (!packed.success || !file) throw new Error(`npm pack @limrun/ui failed: ${packed.stderr}`)
  Bun.spawnSync(['tar', 'xzf', file], { cwd: at })
  return join(at, 'package')
}
const { version, license } = JSON.parse(readFileSync(join(ui, 'package.json'), 'utf8'))
const bundle = readFileSync(join(ui, 'dist/index.js'), 'utf8')

// The images, by the name the bundle gives each.
const images = new Map<string, { type: string; data: string }>()
for (const m of bundle.matchAll(/(\w+)\s*=\s*"data:image\/([a-z+]+);base64,([A-Za-z0-9+/=]+)"/g))
  images.set(m[1]!, { type: m[2]!, data: m[3]! })

/** The text of the object literal that starts at `from`, braces balanced. */
function literal(text: string, from: number) {
  let depth = 0
  for (let i = from; i < text.length; i++) {
    if (text[i] === '{') depth += 1
    else if (text[i] === '}' && --depth === 0) return text.slice(from, i + 1)
  }
  throw new Error('an object literal did not end')
}

/** `key: { … }` inside an object literal's text. */
function member(text: string, key: string) {
  const at = text.search(new RegExp(`(^|[\\s,{])"?${key}"?\\s*:\\s*\\{`))
  return at < 0 ? undefined : literal(text, text.indexOf('{', at))
}

/** A number as the bundle writes it: `0.9678`, `1558e-6` or `844 / 888`. */
function number(text: string | undefined) {
  if (!text) return undefined
  const [a, b] = text.split('/').map(s => Number(s.trim()))
  return b === undefined ? a : a! / b
}

function field(text: string | undefined, key: string) {
  return number(text?.match(new RegExp(`${key}\\s*:\\s*([\\d.e+-]+(?:\\s*/\\s*[\\d.e+-]+)?)`))?.[1])
}

const assetsAt = bundle.search(/\w+\s*=\s*\{\s*ios\s*:\s*\{\s*frame\s*:/)
if (assetsAt < 0) throw new Error('the default assets are not where they were: @limrun/ui changed')
const assets = literal(bundle, bundle.indexOf('{', assetsAt))

mkdirSync(out, { recursive: true })
/** Saves the image a slot names, and gives its file. */
function save(text: string | undefined, slot: string, file: string) {
  const name = text?.match(new RegExp(`(^|[\\s,{])${slot}\\s*:\\s*(\\w+)`))?.[2]
  const image = name ? images.get(name) : undefined
  // SVG frames (the iPad's, the Watch's) are left: OpenTUI draws raster images.
  if (!image || image.type !== 'webp') return undefined
  writeFileSync(join(out, file), Buffer.from(image.data, 'base64'))
  return file
}

const screen = (text: string | undefined) => {
  const s = member(text ?? '', 'screen')
  return s && { left: field(s, 'left')!, top: field(s, 'top')!, width: field(s, 'width')!, height: field(s, 'height')!, notch: field(s, 'notch') ?? 0 }
}

// Where a phone's screen sits in its frame, and its corners: the component's
// own layouts, in the bundle beside it.
const component = readFileSync(
  join(ui, 'dist', require('node:fs').readdirSync(join(ui, 'dist')).find((f: string) => /^use-guest-simulators-.*\.mjs$/.test(f))),
  'utf8',
)
function layout(text: string | undefined) {
  if (!text) return undefined
  const portrait = member(text, 'portrait')
  const landscape = member(text, 'landscape')
  return {
    radius: field(text, 'videoBorderRadiusMultiplier') ?? 0,
    portrait: { width: field(portrait, 'widthMultiplier'), height: field(portrait, 'heightMultiplier') },
    landscape: { width: field(landscape, 'widthMultiplier'), height: field(landscape, 'heightMultiplier') },
  }
}
const layoutsAt = component.search(/\w+\s*=\s*\{\s*ios\s*:\s*\{\s*videoBorderRadiusMultiplier/)
const layouts = literal(component, component.indexOf('{', layoutsAt))
const modelsAt = component.search(/\w+\s*=\s*\{\s*"iphone-se"\s*:/)
const models = literal(component, component.indexOf('{', modelsAt))
// The Android tablet's layout follows the models, on its own.
const tabletAt = component.search(/\w+\s*=\s*\{\s*videoBorderRadiusMultiplier:\s*32 \/ 1837/)
const tablet = tabletAt < 0 ? undefined : literal(component, component.indexOf('{', tabletAt))

const ios = member(assets, 'ios')
const android = member(assets, 'android')
const se = member(member(ios ?? '', 'modelFrames') ?? '', '"iphone-se"')

const frames = {
  source: `@limrun/ui ${version} (${license})`,
  ios: {
    frame: save(ios, 'frame', 'ios.webp'),
    frameLandscape: save(ios, 'frameLandscape', 'ios-landscape.webp'),
    layout: layout(member(layouts, 'ios')),
    models: {
      'iphone-se': {
        frame: save(se, 'frame', 'iphone-se.webp'),
        frameLandscape: save(se, 'frameLandscape', 'iphone-se-landscape.webp'),
        layout: layout(member(models, '"iphone-se"')),
      },
    },
  },
  android: {
    frame: save(android, 'frame', 'android.webp'),
    frameLandscape: save(android, 'frameLandscape', 'android-landscape.webp'),
    layout: layout(member(layouts, 'android')),
    tabletFrame: save(android, 'tabletFrame', 'android-tablet.webp'),
    tabletFrameLandscape: save(android, 'tabletFrameLandscape', 'android-tablet-landscape.webp'),
    tabletLayout: layout(tablet),
  },
  macos: { frame: save(member(assets, 'macos'), 'frame', 'macos.webp'), screen: screen(member(assets, 'macos')) },
  windows: { frame: save(member(assets, 'windows'), 'frame', 'windows.webp'), screen: screen(member(assets, 'windows')) },
}

writeFileSync(join(out, 'frames.json'), `${JSON.stringify(frames, null, 2)}\n`)
writeFileSync(
  join(out, 'LICENSE.md'),
  `The device frames here are Limrun's, taken from @limrun/ui ${version} by\nscripts/extract-frames.ts. That package is under the ${license} license:\nhttps://www.npmjs.com/package/@limrun/ui\n`,
)
console.log(JSON.stringify(frames, null, 2))
