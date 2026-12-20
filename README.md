janem is a discord client that lives in your terminal. one rust binary, drawn with ratatui, built backend first.

discord in a browser tab is a gig of ram and a spinner between you and a line of text. so the part that matters here is the part you never see. the gateway socket, the rest calls, the rate limit buckets, the cache and the local store are one crate with one contract: commands go in, events come out. the interface is a different crate that only talks to that contract and nothing else. it cannot reach the network, it cannot touch the cache, it cannot skip a rate limit, because none of that is reachable from where it sits.

that split is the whole design. the ui can be thrown away and redrawn without reading a single line of the backend, since the backend is documented as a contract instead of described as code. docs/ui-spec.md carries the layout and its breakpoints, every colour token with its hex, the text and spacing rules, each component, every overlay, every loading and empty and error state, and the default keymap. docs/backend.md carries the commands and the events. someone who has never opened this repo should be able to rebuild the interface from those two files alone.

the backend is where the work went. one websocket to discord, identified, heartbeating with jitter, compressed, and resumed instead of reconnected when the connection drops, so ten seconds of dead wifi costs you nothing and your session stays alive. rest calls go through per route buckets built from discord's own headers, so the client knows a bucket is empty before discord has to tell it, and a 429 parks exactly one route instead of the whole client. state arrives as events and is folded into a cache keyed by id: guilds, channels, roles, members, presences, read state, and a ring buffer of messages per channel with older pages pulled when you scroll up. everything is typed, ids are newtypes, nothing is a string that used to be an enum, and every struct keeps the raw json so a field discord adds tomorrow is not lost.

messages render the way discord renders them, not as flat text. markdown subset, code blocks with syntax highlighting, mentions that resolve, custom emoji, replies, attachments, embeds, stickers, reactions, edited markers, system messages, and a pending state for each message you send until the gateway confirms it. the composer is multi line with mention, channel and emoji autocomplete, and it grows as you type instead of scrolling at one line.

login is a token. paste it, or set JANEM_TOKEN, or let janem keep it in its config directory with the file locked to your user. no oauth app, no bot, no second account. this is your account talking to discord the way the official client does, which also means it is against their terms and they do ban for it. that is a choice you make, not something this readme can wave away.

keys are what you would guess. j and k walk a list, h and l move between panes, i focuses the composer, esc walks back exactly one step and never yanks you out of the composer, ctrl k is the command palette, ctrl p is the channel switcher, slash searches the channel you are in, enter opens the actions for a message, r reacts, shift r replies, t opens the thread, p is the profile card, question mark shows the whole list. all of it lives in keymap.toml and every action is in the palette.

the theme is a file of named tokens rather than a pile of hardcoded colours. every token has a default, so a partial theme is valid, and tokens can link to each other so changing one accent changes everything that uses it. dark by default, near black surfaces, one amber accent, no gradients.

config sits in appdata on windows and .config everywhere else, the message cache lives beside it, and the log is one file you can actually read. deleting the cache costs you history, nothing else.

building needs the msvc rust toolchain on windows and nothing beyond it, no C libraries, no sqlite, no openssl, no node. cargo build --release drops janem.exe in target/release. cargo test --workspace runs the suite. janem probe runs the backend with no interface at all and prints the event stream, which is how the gateway gets tested without a terminal.

it is early. the backend came first and the interface is being drawn on top of it, so if something looks unfinished it is.

discord in a terminal, without the gigabyte. thats janem.
