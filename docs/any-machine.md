# Any machine, not only Limrun

Research notes, 2026-12-18. An idea, not a decision. Nothing here is built.

## The idea

limview shows any machine's screen in a terminal or an agent's pane, and
passes it the mouse and the keys. A provider integrates with as little as
possible, and an agent could write the integration.

## What we found

**No tool does exactly this**: one viewer, in the terminal or an agent's pane,
for any provider's machine. The search covered GitHub, crates.io and the web;
something small or new could have been missed. The parts all exist.

**Most machines already speak one of three things:**

| Protocol | Who | In Rust |
|---|---|---|
| **VNC (RFB)**, often inside a WebSocket | E2B, Daytona, Cua's local machines, Lume (macOS VMs), Coder's portabledesktop, a Modal example, any computer with a VNC server | [`vnc-rs`](https://crates.io/crates/vnc-rs); [desktui](https://github.com/mishushakov/desktui) (MIT); [DeskVNC](https://github.com/psmux/DeskVNC)'s `vnc-core` (MIT or Apache-2.0) |
| **screen-relay** (H.264 over a WebSocket, also WebRTC) | Vercel Sandbox; any Linux, Mac or Windows machine it is installed on | none found; [the protocol](https://github.com/vercel-labs/screen-relay/blob/main/PROTOCOL.md) is documented in 169 lines |
| **WebRTC with its own messages** | Limrun | ours |

Also: RDP for Windows ([IronRDP](https://github.com/Devolutions/IronRDP)),
scrcpy for Android devices, MJPEG or H.264 from
[serve-sim](https://github.com/EvanBacon/serve-sim) for local iPhone
simulators, and Chrome's `Page.startScreencast` for browsers.

**Limrun needs no reverse engineering.** Its client is open source (MIT), and
its first twelve control messages have scrcpy's numbers.

## Closest projects

| Project | What it is | What it means for us |
|---|---|---|
| [screen-relay](https://github.com/vercel-labs/screen-relay) (Vercel Labs, Apache-2.0, 550 stars, since October 2026) | Streams a desktop to a browser and gives agents a CLI. Also shows in chat clients, as an MCP App | The nearest. It is the machine's side plus a browser viewer. Support it, do not rebuild it |
| [open-sb](https://github.com/invertix-ai/open-sb) (MIT, 10 stars) | One TypeScript interface over 17 sandbox providers. `desktop()` returns a URL, a WebSocket, a password and headers | Proof that a connection fits in a few fields. Its shape is worth matching |
| [Pydantic AI, PR 14586](https://github.com/pydantic/pydantic-ai/pull/14586) (closed, not merged) | `live_view_url()` for E2B, Daytona and boxd | Others want this. Only a browser link |
| [desktui](https://github.com/mishushakov/desktui) (MIT, 63 stars) | VNC in the terminal, in Rust, with kitty graphics | The nearest viewer. VNC only, starts no machines |
| [krd](https://github.com/zzjcool/krd) (MIT, 172 stars) | A Mac's desktop in a terminal pane, over SSH | Same experience, Macs only |
| [farsee](https://github.com/zw3rk/farsee), [vncat](https://github.com/reconquest/vncat) | VNC in the terminal; farsee also RDP | Same experience, small, desktops only. Read from their descriptions, not tried |
| [DeskVNC](https://github.com/psmux/DeskVNC) (174 stars) | VNC, RDP and SSH in one app, with agent control | A window, not a pane. Its `remote-core` is a good model of one contract over several protocols |
| [Guacamole](https://github.com/apache/guacamole-server) (Apache-2.0) | Turns VNC, RDP and SSH into one protocol for browsers | The old, proven version of the idea. Needs its own server |
| [agent-device](https://github.com/callstack/agent-device) (MIT) | Drives devices for agents, with provider plugins | Its side is driving, not watching |
| [DeviceTerm](https://github.com/sethdeckard/deviceterm) | A terminal app with live Apple devices in panes | The same experience, as its own terminal, for Apple devices |

## The smallest surface

Two levels. The first needs no code from anybody.

**1. A connection.** Whoever has a machine hands over a few lines of JSON, on
stdin so that no secret is in the arguments:

```json
{
  "protocol": "vnc",
  "url": "wss://6080-abc.example.dev/websockify",
  "password": "…",
  "headers": { "x-access-token": "…" },
  "drive": "e2b-desktop <command> --id abc"
}
```

`limview open -` shows it. `drive` is told to the agent and never run.

**2. A provider.** A program on the `PATH` named `limview-<name>`, as git and
kubectl do it, in any language. Two commands: `get <id>`, which prints a
connection, and `list`. With it `limview open e2b_<id>` works as `limview
open ios_<id>` does; the provider's own tools start and delete machines, as
`lim` does for Limrun. Limrun would be the first one, which keeps us honest.

Inside, a protocol gives frames and takes the pointer, keys and text. Drawing,
input and the panes do not change.

## Not ours to build

- The streaming side on the machine: screen-relay, VNC servers and others.
- An API over every sandbox provider: open-sb.
- Driving a machine: each provider's own tools.

## Risks

- **Vercel could add a terminal viewer** to screen-relay.
- **VNC is slower at moving pictures** than video. Enough for watching an agent
  work; not measured here.
- **Trust.** A provider's program runs on the user's computer, and a machine's
  screen is data from strangers. Connections carry secrets: never in arguments,
  logs or evidence.
- **An API too early.** One protocol makes a bad interface. Add the second
  before promising anything.

## If we do it

1. VNC, tried on a local Docker desktop, which is free. One protocol, and E2B,
   Daytona, Cua and Lume come within reach.
2. `limview open -` with the JSON above.
3. screen-relay, for Vercel Sandbox.
4. Only then `limview-<name>` providers, with Limrun moved to it.

## Not checked

- No provider above was tried. What they speak is from their code and docs.
- `vnc-rs`, `vnc-core` and desktui's client were not compared.
- Cua's hosted machines, Scrapybara, Browserbase, Steel and Kernel.
- Names of protocols and fields are a sketch.
