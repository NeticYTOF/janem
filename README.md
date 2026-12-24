# janem

janem is a discord client that lives in your terminal. one rust binary, drawn with ratatui, built backend first.

discord in a browser tab is a gig of ram and a spinner between you and a line of text. so the part that matters here is the part you never see. the gateway socket, the rest calls, the rate limit buckets, the cache and the local store are one crate with one contract: commands go in, events come out. the interface is a different crate that only talks to that contract and nothing else. it can't reach the network, it can't touch the cache, it can't skip a rate limit, because none of that is reachable from where it sits.

that split is the whole design. the ui can be thrown away and redrawn without reading a single line of the backend, since the backend is documented as a contract instead of described as code. docs/ui-spec.md carries the layout and its breakpoints, every colour token with its hex, the text and spacing rules, each component, every overlay, every loading and empty and error state. docs/keys.md carries the keymap file and every binding in it, and docs/backend.md carries the commands and the events. someone who has never opened this repo should be able to rebuild the interface from those files alone.

the backend is where the work went. one websocket to discord, identified, heartbeating with jitter, compressed, and resumed instead of reconnected when the connection drops, so ten seconds of dead wifi costs you nothing and your session stays alive. rest calls go through per route buckets built from discord's own headers, so the client knows a bucket is empty before discord has to tell it, and a 429 parks exactly one route instead of the whole client. state arrives as events and is folded into a cache keyed by id: guilds, channels, roles, members, presences, read state, and a ring buffer of messages per channel with older pages pulled when you scroll up. everything is typed, ids are newtypes, nothing is a string that used to be an enum, and every struct keeps the raw json so a field discord adds tomorrow is not lost.

messages render the way discord renders them. markdown subset, code blocks with syntax highlighting, markdown subset, code blocks with syntax highlighting, mentions that resolve, custom emoji, replies, attachments, embeds, stickers, reactions, edited markers, system messages, and a pending state for each message you send until the gateway confirms it. the composer is multi line with mention, channel and emoji autocomplete, and it grows as you type instead of scrolling at one line.

there are three ways to sign in: scan a code with the discord app on your phone, type your email and password, or paste a token. scanning is the safer one, because no password is typed anywhere. a captcha or a security key cannot be answered in a terminal, so those accounts scan a code. whichever way you pick, the session goes to windows credential manager. it is never in a file, never in a log, never on screen, and janem never reads another program's cookies. this is your account talking to discord the way the official client does, which also means it is against their terms and they do ban for it. that is a choice you make. this readme cannot make it for you.

keys are a file. j and k walk a list, h and l move between panes, i focuses the composer, enter goes in and esc walks back exactly one step, the box stays open while you talk, ctrl p goes anywhere, alt with up and down steps through the channels, alt n is the next unread, alt left is the channel before, ctrl k is the command palette, slash searches the channel you are in, enter opens what is selected, r reacts, shift r replies, t opens the thread, question mark shows the whole list drawn from the file itself. keymap.toml holds every one of those bindings: written out with all the defaults the first time janem starts, an action can have several keys or none, a line you delete keeps its default, a typo is a warning in settings instead of a dead client, and settings reloads it without a restart.

there are thirteen themes, and each one is a place rather than a palette: creme, marble, porcelain, sakura, matcha, dusk, koi, tide, rain, aurora, lagoon, kintsugi and mango. each has its own paper, inks, hand-drawn line and a small animated scene that goes on behind the conversation, softly enough that every word still reads, and in the empty parts of everything else. until you keep one, janem opens in a random theme every time. press `f2` to flip to the next, or `C` to try them on from a list. no theme fills the window, so a see-through terminal stays see-through; on windows terminal, `janem translucent` adds a see-through profile just for janem.

config sits in appdata on windows and .config everywhere else, the message cache lives beside it, and the log is one file you can actually read. deleting the cache costs you history, nothing else. while you are in a call, a small voice-state.json is written beside the cache for stream overlays to read: the channel, who is in it, who is talking, who is muted, and whether your microphone, share and camera are on. it is rewritten only when something changes and deleted when the call ends, so an overlay never shows a call that is over. janem never reads it back, so its shape is yours to change.

building needs the msvc rust toolchain on windows and nothing beyond it, no C libraries, no sqlite, no openssl, no node.

```
cargo build --release
```

that drops janem.exe in target/release. voice is behind a flag because it needs the opus codec, which is the one piece that builds native code:

```
cargo build --release --features audio
```

that compiles opus from source on the same toolchain, in about twenty seconds, and brings the encryption discord asks of every call. add video, as in --features audio,video, to share a screen and see cameras. a build without the flag works and says that voice is missing rather than failing to link.

```
cargo test --workspace
```

runs the suite. janem probe runs the backend with no interface at all and prints the event stream, which is how the gateway gets tested without a terminal.

it is early. the backend came first and the interface is being drawn on top of it, so if something looks unfinished it is.

discord in a terminal, without the gigabyte. thats janem.
