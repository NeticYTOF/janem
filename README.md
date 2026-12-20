# janem

a discord client that lives in your terminal.

discord in a browser tab is a gig of ram and a spinner between you and a line of text. janem is one rust binary, drawn with ratatui, and it is built backend first. the gateway socket, the rest calls, the rate limit buckets, the cache and the local store are one crate with one contract: commands go in, events come out. the interface is a different crate that only talks to that contract and nothing else.

that split is the whole point. the ui can be thrown away and redrawn without reading a single line of the backend, because the backend is documented as a contract instead of described as code. docs/ui-spec.md has the layout, the tokens, every component, every state and the keymap. docs/backend.md has the commands and the events. someone who has never seen this repo should be able to rebuild the interface from those two files.

the backend is where the work went. one websocket to discord, identified, heartbeating, compressed, and resumed instead of reconnected when the connection drops, so a dead wifi for ten seconds costs you nothing. rest calls go through per route buckets that read discord's own headers, so the client knows a bucket is empty before discord has to tell it, and a 429 parks exactly one route instead of the whole app. state arrives as events and is folded into a cache keyed by id: guilds, channels, members, presences, read state, and a ring buffer of messages per channel with older pages fetched on scroll. everything is typed, ids are newtypes, and nothing the ui can do reaches the network.

messages are rendered as discord renders them, not as plain text: markdown subset, code blocks with highlighting, mentions, custom emoji, replies, attachments, embeds, stickers, reactions, edited markers, system messages. the composer is multi line, has mention and channel and emoji autocomplete, edits, replies, and a pending state for each message until the gateway confirms it.

login is a token. paste it, or set JANEM_TOKEN, or let janem remember it in its config directory with the file locked down to your user. there is no oauth app and no bot, this is your account talking to discord the way the official client does.

keys are what you would guess. j and k walk a list, h and l move between panes, i focuses the composer, esc walks back one step and never yanks you out of the composer, ctrl k is the command palette, ctrl p is the channel switcher, slash searches, enter opens message actions, r reacts, R replies, t opens the thread, p is the profile card, question mark shows everything. all of it is remappable in keymap.toml and every action is in the palette.

the theme is a toml file of named tokens, not a pile of hardcoded colours, and a partial theme is valid because every token has a default. dark by default, near black surfaces, one amber accent, no gradients.

config lives in %APPDATA%\janem on windows and ~/.config/janem everywhere else, the cache sits beside it, and the log is one file you can actually read.

building needs the msvc rust toolchain on windows and nothing else, no C libraries, no sqlite, no openssl. cargo build --release puts janem.exe in target/release. cargo test --workspace is the whole suite.

it is early. the backend is the part being built first and the interface is being drawn on top of it, so if something looks unfinished it probably is.

thats janem. discord, in a terminal, without the gigabyte.

