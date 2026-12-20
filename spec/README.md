# Specs

[spock](https://github.com/leostera/spock) specs of limtui's stateful
parts. Each has the model limtui follows, and a model of how limtui was
before, which spock shows breaking:

| Spec | What holds | Before |
|---|---|---|
| `fingers.spock` | A phone never gets a finger put down twice, or one moved or lifted that is up, even when a button comes up unseen in another window or the window loses the front. | `unseen_release` |
| `clipboard.spock` | Only what was copied on the iPhone, or pasted there, comes to this computer: never what it held before the view opened. | `threads` |
| `reconnect.spock` | A view ends only when the machine never showed in three tries, is gone, or shows nothing for six tries in a row; a deleted machine's view always ends. | `one_blip_ends_it`, `gave_up_at_once` |
| `builds.spock` | A build machine's view notifies a build's end once, and never for one that ended before the view opened, even when a list asked before the end arrives after it. | `stale_list` |

limtui tells what it does as `tracing` events, target `spock::<spec>`, and
`cargo test` checks its runs against the specs with `spock_trace`. Nothing
is made of the events unless a test listens.

```console
$ cargo install --locked spock-cli   # 0.18
$ spock check spec/                  # every model, against its `expect`
$ cargo test                         # the specs, and limtui's runs against them
```
