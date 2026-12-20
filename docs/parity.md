# parity checklist

Everything the reference client does, one line each, with where janem stands. The
point of this file is that it can be read at a glance and it never lies: a line
moves to `done` when the thing works, not when the code exists.

Status words: `done` means it works and has been checked. `partial` means some of
it works. `wip` means it is being built right now. `not started` means exactly
that. Nothing here is out of scope, including voice.

## core

| feature | status |
| --- | --- |
| gateway connection, identify, heartbeat with ack tracking | done |
| resume instead of reconnect, sequence and session id | done |
| close code table, backoff, zombie socket detection | done |
| rest client with per route buckets, global limit, 429 parking | done |
| typed error classes, no string matching | done |
| cache folded from gateway events, ring buffer per channel | done |
| local store, append only history per channel | done |
| local message search with `from:` filter | done |
| config file with defaults for everything | done |
| theme file: named colour tokens, partial themes valid | done |
| icon sets: nerd and unicode | done |

## login

| feature | status |
| --- | --- |
| sign in in a window janem owns, on discord's own page | done |
| capture the session the page holds, never read another program's cookies | done (window verified loading discord.com) |
| store the session in the platform's secure storage | done |
| sign out | not started |
| multiple accounts | not started |
| email and password login inside the client | not started |
| qr code login | not started |

## messaging

| feature | status |
| --- | --- |
| read channels and history | partial (backend yes, ui wiring just landed) |
| send a message, optimistic row until confirmed | partial |
| reply | done (shift+r or the message menu, the target rides on the send) |
| edit your own message | done (e or the message menu, body goes in the composer, enter saves) |
| delete your own message, with confirm | partial (d or the message menu deletes; no second confirm yet) |
| reactions, unicode and custom | partial (unicode reactions work; custom emoji need the emoji list) |
| message search in a channel | done (local; discord's own search endpoint not used) |
| pinned messages | not started |
| threads, readable | not started |
| threads, create and reply | not started |
| mention autocomplete | not started |
| channel and emoji autocomplete in the composer | not started |
| emoji picker | not started |
| gif picker | not started |
| attachments: show inline | partial - an image under the message, half blocks, sized to the pane |
| attachments: upload from the composer | not started |
| terminal file manager attachment picking | not started |
| rich embeds, stickers, polls | not started |
| markdown subset: bold, italic, underline, strike, code, quotes, lists, headings | not started |
| code blocks with syntax highlighting | not started |
| link detection and opening | not started |
| translation | not started |
| bot and slash commands in the composer | not started |
| typing indicators | partial (backend and ui, mock only) |

## channels and people

| feature | status |
| --- | --- |
| server rail with unread and mention badges | done (render verified) |
| channel list with categories, unread dots, mention counts | done (render verified) |
| switching channels loads history | partial (wired, not live tested) |
| direct messages list | not started |
| group dms | not started |
| fuzzy channel switcher | partial (overlay drawn, filtering works, not wired to navigation) |
| forums and media channels | not started |
| last channel per server remembered | not started |
| member list with presence and role colours | done (render verified) |
| member actions: profile, dm, mention | partial (profile overlay drawn) |
| notification inbox | not started |
| per server mentions only | not started |

## interface

| feature | status |
| --- | --- |
| five region frame, breakpoints, too small message | done (render verified at 100x30, 140x40, 180x50) |
| status line with connection, latency, hints | done |
| overlay stack, esc closes exactly one | done (render verified) |
| command palette | partial (drawn, not wired) |
| message actions menu | partial (drawn, not wired) |
| reaction picker | done (enter on a row reacts) |
| settings screen | partial (drawn, static) |
| keymap help | partial (drawn, static) |
| keymap file, every binding remappable | not started |
| leader key window | not started |
| mouse: click, double click, right click | not started |
| resize panes | not started |
| image protocols: kitty, sixel, iterm2 | partial - detected from the environment, drawing still goes through half blocks |
| image fallback: half blocks, then a placeholder line | done - a broken or missing image never breaks the frame |
| desktop notifications | not started |

## voice and screen share

| feature | status |
| --- | --- |
| voice channels, join and leave | not started |
| push to talk | not started |
| noise suppression | not started |
| watch a screen share | not started |
| broadcast a screen share | not started |
| export voice state for overlays | not started |

## parity order

1. messaging and media, live against the gateway
2. channels, dms, threads, pins, inbox
3. the rest of the interface: wiring every overlay, keymaps, mouse
4. voice and screen share
