# architecture

janem is three crates. The split is the whole design, everything else follows
from it.

```
crates/janem-discord   backend. gateway, rest, rate limits, cache, store.
crates/janem-tui       interface. ratatui views, theme, keymap, view state.
crates/janem           binary. config, auth, logging, wiring.
```

## the boundary

`janem-discord` does not know a terminal exists. It has no ratatui, no
crossterm, no notion of a pane, a cursor or a colour. Its public surface is:

- a `Client` you start with a token and a config,
- `Command` values you send into it,
- `ClientEvent` values it sends back,
- read-only snapshots for the state it holds.

`janem-tui` depends on that surface and nothing else. It never opens a socket,
never parses a Discord payload, never computes a rate limit. It owns view state
only: selection, scroll offsets, filter strings, the composer buffer, which
overlay is open.

Three things fall out of that rule:

1. the interface can be rewritten from scratch, by anyone, without reading the
   backend. That is the point of `docs/ui-spec.md`.
2. the backend can be run with no interface at all (`janem probe`), which is how
   it is tested against the real gateway.
3. a wrong cache or a missed rate limit is a backend bug, never a drawing bug,
   because the interface has no way to cause one.

The boundary is enforced by the compiler: `janem-tui` has no dependency that can
reach the network, and `janem-discord` has no dependency that can draw.

## data flow

```
                ┌──────────────── janem-tui ────────────────┐
 crossterm ───► │ input → view state → widgets → frame      │
                │            │                              │
                └────────────┼──────────────────────────────┘
                             │ Command
                             ▼
                ┌──────────── janem-discord ────────────────┐
                │ dispatch → rest client ──► discord api    │
                │         │                                 │
                │ gateway ─┴─► parser → cache → events      │
                └────────────┬──────────────────────────────┘
                             │ ClientEvent
                             ▼
                        view state, redraw
```

Commands are fire-and-forget with a correlation id. Anything a command needs to
report back (a message that was sent, a search that finished) comes back as an
event carrying the same id, so the interface can show a pending row and then
replace it with the real one without guessing.

## threading

- the backend runs on a tokio runtime it owns: one task for the gateway socket,
  one for the heartbeat, one for rest dispatch, one per long-lived subscription.
- the interface runs a single loop on the main thread: poll input with a timeout,
  drain backend events, draw if anything changed.
- the two talk over bounded channels in both directions - 256 commands, 2048
  events, 4096 signals - and the backend waits on them rather than dropping: a full
  event channel holds the sender, so a message event cannot be lost behind a burst of typing.
  The one place that does not wait is the gateway, which hands what it reads to an unbounded
  line with a task in front of it, so a slow reader cannot stall the socket.

Nothing in the interface blocks on the backend. Every operation that can take
time has a visible pending state in `ui-spec.md`.

## login

There are three ways in: a code scanned with the Discord app on a phone, an email and
password, or a pasted token. `sign_in.rs` is the one state machine behind them,
`login_driver.rs` runs what it asks for, and `ui/login.rs` draws it. Every way ends in a
session handed to the platform's secure storage. No other program's cookie store is read.

A captcha or a security key cannot be answered in a terminal, and the screen says so and
points at the code. The rest of the backend only ever sees a token, so a test can run it
with a fixture.

## the interface's files, one job each

`crates/janem-tui/src` is the whole screen side. Nothing here talks to discord; it
draws a snapshot and answers keys with an `Action` the binary carries out.

| file | what it owns |
| --- | --- |
| `app.rs` | the state the screen is made of: `App`, `Snapshot`, the overlay kinds and the rows each one lists, the composer's cursor, drafts per channel, the selection in every pane. No drawing. |
| `ui.rs`, `ui/` | every frame. `ui.rs` lays the screen out and holds the colour each person has; `side` is the rail, channels, posts and members, `talk` the conversation, `write` the composer, `popup` the overlays, and `forum`, `status`, `login`, `text`, `head` and `grid` are what their names say. Reads `App`, and only records in it where rows landed. |
| `paint.rs` | what every pane is painted with: mixing and measuring colours, slabs, the dimming behind a popup, and the one list all the lists are. |
| `motion.rs` | the clock and everything that moves by it. It stands still unless `run.rs` starts it. |
| `run.rs` | keys to `Action`, and the state changes a key makes before the action goes out: what `esc` closes, what `enter` picks, what a click on a row means. The key sweep test lives here. |
| `keymap.rs` | the bindings, their labels, their groups, and reading them from `keymap.toml`. A binding that exists is a binding the help list and the palette both show. |
| `markdown.rs` | a message body into styled lines: bold, italic, strike, code, quotes, bullets, headings, links, and fenced blocks handed to `syntax.rs`. |
| `syntax.rs` | colour inside a fenced block, by the language the fence names. A tokeniser, not a parser; an unknown language stays plain. |
| `media.rs` | fetching nothing, decoding everything: an image file into half blocks that fit a cell box, and the placeholder that says why one could not be drawn. |
| `emoji.rs` | the unicode table with shortcodes and meanings, which the composer completes from and the reaction picker lists. |
| `icons.rs` | every glyph the interface draws, in one place, so a font change is one struct. |
| `theme.rs` | the colour tokens, the default palette, and reading and writing a theme file. |
| `adapter.rs` | the backend's cache into a `Snapshot`: rows, formatted for the width they will be drawn at. |
| `notify.rs` | desktop notifications, so a mention reaches a person who is not looking. |

The rule that keeps these honest: `ui.rs` cannot change state, `run.rs` cannot draw,
and anything either of them needs from discord is an `Action` for the binary.

## where state lives

| state | owner | lifetime |
| --- | --- | --- |
| token | binary, after auth | process |
| connection, session id, sequence | backend | until shutdown |
| guilds, channels, members, messages, read state | backend cache | process, refreshed by gateway |
| message history per channel | backend cache + store | ring buffer in memory, full log on disk |
| rate limit buckets | backend | process |
| selection, scroll, overlays, composer text | interface | process |
| theme, keymap, preferences | config files | until edited |

The interface asks the backend for state; it never keeps a second copy of
Discord data that could drift. Where it needs speed (the message list it is
currently drawing) it holds a *borrowed view* built from a snapshot, rebuilt
whenever the backend says that channel changed.

## where the session lives

The Discord session is stored in exactly one place: the platform's own store, which on
Windows is the Credential Manager, under the service `janem`. The first account is the
entry `discord-session`, and every account after it is `discord-session:<user id>`, one
entry per account, which is what makes more than one account possible at all. There is
no file store and no fallback - if the platform store refuses a write, sign-in fails
with a message saying so and nothing is kept. The value is never printed, never
logged, never returned in a command's
output and never drawn: the type that carries it through sign-in has a
hand-written `Debug` that prints `<session redacted>`, and the progress state the
interface draws does not carry it at all. Verification is by use - the probe
connects and prints the username it comes back as, never the credential.

Signing in runs inside the process that stores the session, so the session never crosses a
process boundary and there is no child process whose stdout could become a tool result.

## the store

On-disk caching is append-only NDJSON, one file per channel named by its id
under `messages/`, written by the backend, no C dependencies and no database
server. There is no index file: the channels the store has are the directory
listing, which `Store::channels` reads. The
cache is a convenience: if it is deleted the client still works, it just has no
history to show before the gateway fills in. Nothing is ever read from the store
that the gateway could contradict.

## errors

Backend errors are typed (`Error`) and classified: auth, permission, rate limit,
network, protocol, internal. The interface maps classes to states, never to
strings. Anything the interface shows as an error came from a typed class, so
wording changes never change behaviour.
