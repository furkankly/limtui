# Mouse and keys

What a person does in the view happens on the device, at the exact pixel.

## Sub-features

- `input-click` a press and a release, within 3 of the phone's pixels.
- `input-drag` a drag that leaves the picture goes on at its edge and ends.
- `input-hover` hovering, and clicking beside the phone, touch nothing.
- `input-pinch` dragging with Alt held puts down two fingers, the second
  mirrored through the middle, and spreads them; no single finger touches.
- `input-wheel` the wheel drags a finger on a phone, as Limrun's viewer does:
  down, a drag a turn, and up once the wheel rests; sideways too.
- `input-text` typed text, also outside ASCII, arrives on a phone.
- `input-keys` Enter, Backspace, arrows, and Home for the home screen.
- `input-paste` a paste on an iPhone goes in Limrun's clipboard message,
  marked to paste, the text whole.
- `input-held` keys held with others, as kitty's keyboard protocol and xterm
  tell them (Cmd+S, Ctrl+Shift+Z, Esc, Shift+Up, F5), reach a phone as
  Limrun's viewer sends them: Android's code, what is held in its meta state.
- `quit-restores` Ctrl+Q ends with status 0 and gives the terminal back.

## How to get to it (user POV)

- Use the mouse and the keyboard in any view. Ctrl+Q closes it. On a phone,
  drag with Alt (Option) held to pinch, and the wheel scrolls.

## Driving it with verify

Preconditions: none.

- Run `$V run input`. Proof: the `device got […]` lines in `demo.log`, which
  the test screen writes.

## Checked on a real machine

- 2026-12-20, an iPhone (deleted after, all lists empty): with Settings open,
  six turns of the wheel down through `--pipe` scrolled its list from the top
  to Developer, with the phone's own momentum, and six turns up scrolled it
  back up. As Limrun's viewer, a dragged finger, lifted 150 ms after the last
  turn.
- 2026-12-20, a Mac (deleted after, all lists empty): a bracketed paste of
  "Merhaba dünya — çok güzel ✓" and "second line 日本語" into limtui reached
  an empty TextEdit document whole, both lines, and `pbpaste` on the Mac gave
  the same text: put on its clipboard, then Cmd+V, as Limrun's viewer does.
- 2026-12-20, real kitty (its keyboard protocol on), the test screen: kitty's
  own `send-key` for Cmd+S, Ctrl+Shift+Z, Alt+X, F5, Shift+Up, Ctrl+C, Esc and
  Cmd+M reached the phone as Android's codes with their meta state (Cmd+M as
  Menu); Ctrl+Q closed the view, and kitty's flags read 0 after it.
- 2026-12-20, a Mac (deleted after, all lists empty), through real kitty:
  Cmd+A in TextEdit, typing over it, Alt+Left and Cmd+S saved the file, which
  read "Typed over by limtui" on the Mac.
- 2026-12-21, an Android and an iPhone (each deleted after, all lists empty):
  Limrun's clipboard message, the bytes its viewer sends, pasted "Merhaba dünya
  ✓ 日本語" whole into the iPhone's Contacts search, and a key after it
  arrived. The Android closed its control channel at it, with the paste flag
  and without: limtui streamed with the stream token, which an Android lets
  send input only. Limrun's console pasted on the same Android. On the iPhone 262,014 bytes in one message went through and 262,314
  closed the channel: a clipboard message is 256 KiB at most. Chrome refuses
  a bigger one before it is sent, so Limrun's console drops a paste over
  256 KiB without a word.
- 2026-12-21, streaming with the machine's own token, an Android, an iPhone,
  a Mac and Windows (each deleted after, all lists empty): the Android pasted
  "Güle güle ✓ 日本語" whole into its search, in two runs of three, a key
  after it each time; the third run never connected, before the fix to the
  Failed state above (`console.md`). The iPhone pasted "Merhaba dünya ✓
  日本語" into Contacts search and the Mac "limtui full token ✓ 日本語" into
  a TextEdit document, each with the key after it; Windows connected and
  showed its desktop. Eight starts in a row on the Android connected the
  first time, six of them through a Failed that recovered.

## Gotchas

- The test screen takes two fingers as an iPhone does, in one message.
  Android takes a finger a message, as Limrun's viewer sends them; no journey
  proves that on a device.
- A terminal that keeps Option-click for itself, as some do on macOS, never
  says Alt was held, and so never pinches.
- Windows and macOS take key positions, not text, so only what a US keyboard
  types arrives there. `windows` proves that path, not this journey.
