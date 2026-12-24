# janem

Janem is a Discord client that lives in your terminal. It's one Rust binary, drawn with ratatui, built backend first.

Discord in a browser tab is a gig of RAM and a spinner between you and a line of text. What actually matters is the bit you never see. The gateway socket, the REST calls, the rate limit buckets, the cache and the local store are all in one crate with one contract: commands in, events out. The interface is a completely separate crate which only talks to that contract and nothing else. It can't access the network, it can't touch the cache, it can't bypass a rate limit because none of that is accessible from where it sits.

That split is the whole point. The UI can be thrown away and re-drawn completely without ever having to read a single line of the backend code as it's all documented as a contract rather than described in code. docs/ui-spec.md has the layout and all its breakpoints, all the colour tokens with their hex values, the text and spacing rules, every component, every overlay, every loading/empty/error state. docs/keys.md has the keymap file and all the bindings in it and docs/backend.md has the commands and events. A person who had never opened this repo at all should be able to re-build the interface from those files.

The backend is where the work happens. There's one websocket to Discord, identified, heartbeating with jitter, compressed, and resumed instead of reconnected when the connection drops (so ten seconds of dead wifi costs you nothing and your session stays alive). REST calls go through per-route buckets built from Discord's own headers (so the client knows a bucket is empty before Discord has to tell it and a 429 will park exactly one route rather than the whole client). State comes in as events and is folded into a cache keyed by id (guilds, channels, roles, members, presences, read state and a ring buffer of messages per channel with older pages pulled when you scroll up). Everything is typed, ids are newtypes (nothing is a string that used to be an enum), all structs have the raw JSON so if Discord adds a field tomorrow it's not lost.

Messages render the way Discord renders them. Markdown subset, code blocks with syntax highlighting, mentions that resolve, custom emoji, replies, attachments, embeds, stickers, reactions, edited markers, system messages and a pending state for each message you send until the gateway confirms it. The composer is multi-line with mention, channel and emoji autocomplete and it grows as you type rather than having to scroll at a single line.

There are three ways to sign in: you can scan a code with the Discord app on your phone, you can type your email and password or you can paste a token. Scanning is the safer option as you never type your password anywhere. A captcha or security key can't be answered in a terminal so those accounts will scan a code. Regardless of which method you choose the session goes to Windows Credential Manager. It's never in a file, never in a log, never on screen and Janem will never read another program's cookies. That's your account talking to Discord in exactly the same way as the official client does (which also means it's against their terms and they do ban for it). That's a choice you make. This readme can't make it for you.

Keys are a file. j and k walk the list, h and l move between panes, i focuses the composer, enter goes in and esc walks back exactly one step. The box stays open while you talk. ctrl p goes anywhere, alt with up and down steps through the channels, alt n is the next unread, alt left is the channel before, ctrl k is the command palette, slash searches the channel you're in, enter opens what's selected, r reacts, shift r replies, t opens the thread, question mark shows the whole list drawn from the file itself. keymap.toml holds all of those bindings (all the defaults written out the first time Janem starts up). An action can have multiple keys or none at all. A line you delete keeps its default. A typo is a warning in settings rather than a dead client, and settings reloads without a restart.

There are 13 themes, each one being a place rather than a palette: Creme, Marble, Porcelain, Sakura, Matcha, Dusk, Koi, Tide, Rain, Aurora, Lagoon, Kintsugi and Mango. Each has its own paper, its own inks, its own hand drawn line and a little animated scene that plays behind the conversation, softly enough that every word still reads, and in the empty parts of everything else. Until you've kept one, Janem opens in a random theme each time. Press `f2` to flip to the next or `C` to try them on from a list. No theme fills the window so a see-through terminal remains see-through. On Windows Terminal `janem translucent` will add a see-through profile just for Janem.

config is in AppData on Windows and .config everywhere else. The message cache is right alongside it and the log is one file you can actually read. Deleting the cache just loses your history, nothing else. While you're in a call there's a small voice-state.json written next to the cache for the stream overlays to read (the channel, who's in it, who's talking, who's muted and whether your mic, share and camera are on). It's only written out when something changes and gets deleted when the call ends so an overlay will never show a call that's over. Janem never reads it back so its shape is entirely yours to change.

building requires the msvc rust toolchain on Windows and nothing else - no C libraries, no sqlite, no openssl, no node.

```
cargo build --release
```

that drops janem.exe in target/release. voice is behind a flag because it needs the opus codec, which is the one piece that builds native code:

```
cargo build --release --features audio
```

That compiles opus from source using the same toolchain in around 20 seconds and provides the encryption that Discord requires on every call. You can add video, as in --features audio,video, to share a screen and see cameras. A build without that flag will simply say voice is missing rather than fail to link.

```
cargo test --workspace
```

runs the suite. janem probe runs the backend with absolutely no interface at all and just prints out the event stream (that's how the gateway is tested without a terminal).

It's early. The backend came first and the interface is being built on top of that so if it looks a bit unfinished that's why.

discord in a terminal, no gigabyte. That's Janem.
