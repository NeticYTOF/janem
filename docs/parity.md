# parity checklist

Everything the reference client does, one line each, with where janem stands. The
point of this file is that it can be read at a glance and it never lies: a line
moves to `done` when the thing works, not when the code exists.

Status words: `done` means it works and has been checked. `partial` means some of
it works. `wip` means it is being built right now. `not started` means exactly
that. Nothing here is out of scope, including voice.

## the account route

janem signs in as you and talks to discord as your account. that is not a route
discord supports for third party clients: their terms say a user account may not be
automated, and an account can be actioned for it. the supported route is a bot, and a
bot cannot do much of what a client does - it cannot read your dms, it cannot see a
server it is not in, and reading message content needs privileged intents the server
owner has to grant.

so every feature below that only works through your account session is marked
`(account route)`. nothing here is written as achievable the supported way when the
only way is the one discord forbids. the risk is his to take with his own account and
that is his call, but the file says so instead of implying it away.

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
| sign out | done (settings offers it: one press asks, a second forgets the session from the platform's secure store, and the notice says to restart for the login window. the running connection stays up until then, which the notice also says) |
| multiple accounts | done (each account's session is filed under its user id in the platform's store, the list of accounts is a name and an id and nothing secret, settings lists them with the one in use marked, picking another closes the current connection and opens that one, and the last row signs in to a new account in its own window. a session stored before accounts existed is filed under its account on the first start. not verified against a second real account yet) |
| email and password login inside the client | not started |
| qr code login | not started |

## messaging

| feature | status |
| --- | --- |
| read channels and history | done (selecting a channel asks for its history, the cache and the store answer, and the rows draw; tested against the mock and the command shapes. a channel opens on its newest message, the window sits at the bottom while the cursor is there, and walking up with the keys brings the window up to the message under the cursor with two lines of what came before it, so an older message can be read rather than only picked. a message that arrives while the cursor is on the newest moves the cursor with it, so a conversation does not slide out from under it, and anyone scrolled up keeps their place. every other list scrolls with its cursor the same way - the server rail, the channel list with its categories and the people in a call, the member list, the forum's posts and every overlay - so a list longer than its pane never hides the row the keys are on. `u` puts the cursor on the first message that arrived since the last visit, says how many there are, and says plainly when there is nothing new; the line above that message and the key read the same answer, so they cannot disagree) (account route) |
| send a message, optimistic row until confirmed | done (enter sends with a local nonce, the row appears at once marked as sending, and the confirmed message replaces it when the gateway echoes it back) (account route) |
| reply | done (shift+r or the message menu, the target rides on the send) (account route) |
| edit your own message | done (e or the message menu, body goes in the composer, enter saves; `up` in an empty box brings back the last message you wrote in the channel as that edit, so a typo is one key away, and the message being changed keeps a bar down the left of every line of it so the history shows which one it is) (account route) |
| delete your own message, with confirm | done (d or the message menu opens a confirmation: the row that says yes deletes, the row that says no keeps it, and the message that was asked about is the one that goes) (account route) |
| reactions, unicode and custom | done (unicode reactions come from the picker, which is the same table the composer completes from; the server's own emoji are read from the guild, listed after the unicode ones as `:name:  this server`, and sent as `name:id`. in the composer `:name` completes to `<:name:id>`, or `<a:name:id>` when the emoji moves) (account route) |
| message search in a channel | done (/ opens the box, two letters search the cache and the store, enter jumps; discord's own search endpoint is not used) (account route) |
| pinned messages | done (shift+p lists them and jumps to one, and the message menu's `pin` row pins or unpins depending on whether the message is already in the list; the list is asked for again after a change. not pinned in a real channel yet) (account route) |
| threads, readable | done (t opens the thread under the message, its messages load like any channel's, and esc goes back) (account route) |
| threads, create and reply | partial (shift+m starts one named after the message and opens it; a message typed while a thread is open answers in the thread rather than in the channel underneath it, and so do a picked file, a poll vote and a slash command, all of them through one `composer_channel` that prefers the thread. the line above the composer says which thread that is and that esc leaves it. the send itself has not been run against discord) (account route) |
| mention autocomplete | done (type @, arrows pick, tab or enter takes the name) (account route) |
| channel and emoji autocomplete in the composer | done (@ members, # channels, :emoji from both the unicode table and the server's own emoji) (account route) |
| emoji picker | done (48 shortcodes with meanings, the same table the composer completes from) (account route) |
| gif picker | done (see the interface section: search and trending through the account's own tenor route, enter sends) (account route) |
| replies | done for reading and for going back to the answered message (a reply draws `↩ replying to <name>` under its header, and the message actions grow a `go to <name>'s message` row that puts the cursor on the message it answers; when that message is older than the loaded history the notice says so instead of doing nothing. the answer travels with the message, so no extra request is needed) |
| where the new messages start | done (each channel remembers the newest message it had when it was last left, and coming back draws `── new since you were last here` above the first one that arrived after that. when the remembered message is no longer in the loaded history the divider is left out rather than guessed at. the marks are kept in read-marks.json beside the cache, so a restart does not forget where reading stopped) |
| copying a message | done (the message actions copy the text, the message id, or a discord link to the message, through the terminal's own clipboard sequence, osc 52. the notice names what was copied, because a clipboard is invisible; a terminal that ignores the sequence ignores it, which nothing here can detect) |
| message grouping | done (messages from the same person within five minutes share one name and one clock: the name, the avatar and the time are drawn on the first of them and the rest are body lines under it, with no blank line between them. a message that starts a thread always gets its own header, and two messages with no timestamp to compare are never grouped. a grouped message keeps its clock in the gutter where the avatar would be, so the name is not repeated but the time is never lost, because guessing would put words under the wrong name. when the day changes between two messages a line says which day the ones under it belong to - today, yesterday, or the date - drawn in the accent colour like the "new since" line, so a conversation read across midnight is not a wall of clocks) |
| attachments: show inline | done (every picture on a message draws under it as half blocks: one is as wide as the pane allows, up to four sit in a row and share the width between them, a shorter picture keeps its columns rather than pulling the next one left, and one that has not been fetched yet keeps its place with a placeholder naming it, so the row does not jump about as pictures arrive. the name and size are on the line above. pictures are asked for one at a time, for every message the last frame drew rather than only the one under the cursor, with the cursor's own message first, so a channel of screenshots fills in as it is read without a burst of requests) (account route) |
| attachments: upload from the composer | partial (/attach <path>, multipart with the text in one call, not live tested) (account route) |
| attachment picking | done (`/attach <path>` sends a file, and `/attach` on its own opens a file list: the box names the folder, `..` walks up, folders come before files and end in a slash, enter on a folder walks into it and enter on a file holds it under the composer until enter sends it, with the line typed above it or alone. several files ride on one message, up to discord's ten: picking another adds to the set, a picked file is marked and counted in the title, picking it again takes it off, and the eleventh is refused where it can be said. a refused send puts its files back under the box with the cursor, so the next enter retries, and a refusal that arrives after the channel changed drops them rather than putting them under the wrong channel. names that cannot be read are left out rather than shown as something unpickable. a file too heavy to send is refused where it is picked, with its size and the limit in the sentence, and the files are counted together because the limit is on the whole message; the backend's own refusal now comes from the files' sizes before anything is read, so a file too big to send is never pulled into memory first, and the line above the box names a held file's size beside its name. typing filters the list like every other list, and the folder last used is written to the config under [ui] as last_folder and opened again next time, as long as it still exists) |
| rich embeds, stickers, polls | done (each has its own row in the interface section: embeds draw behind a bar, png stickers draw, and a poll shows its question, answers and counts with a number key to vote) (account route) |
| markdown subset: bold, italic, underline, strike, code, quotes, lists, headings | done (parsed into styled runs, tested) (account route) |
| code blocks with syntax highlighting | done for the languages listed below (blocks keep their spacing and get a bar, and the words are coloured by what the fence says the block is: comments faint, strings green, numbers blue, keywords accent, in rust, js, ts, python, sh, json, toml, go, c/c++/java/cs, sql and lua. a language it does not know is left plain, because a wrong guess reads worse than no colour) (account route) |
| link detection and opening | done (links are found, drawn underlined, and o opens the first one) (account route) |
| translation | not started (account route) |
| bot and slash commands in the composer | done for text commands (the channel's command list is suggested as you type and `/name args` runs it; see the slash commands row for what is still missing) (account route) |
| typing indicators | done (TYPING_START from the gateway lands in the cache with the moment it arrived and the line under the composer names who is typing; the mock shows the same line. the line goes on its own ten seconds later, because discord sends nothing when somebody stops, and a line that waited for an event would stay on screen for the rest of the session) (account route) |

## channels and people

| feature | status |
| --- | --- |
| server rail with unread and mention badges | done (render verified) (account route) |
| channel list with categories, unread dots, mention counts | done (render verified; opening a channel acks it so the dot clears; a category folds shut with `z` and the fold is remembered in the config, with the mentions of the channels inside it carried on the folded row; every voice channel lists who is sitting in it, from the gateway's voice states kept per channel, with muted and deaf marked) (account route) |
| switching channels loads history | done (picking a channel asks the backend for its history once per channel, and the rows arrive as a history page) (account route) |
| direct messages list | done for listing and reading (the rail starts with dms, the list comes from /users/@me/channels, and picking one reads it like a channel; not live tested against discord) (account route) |
| group dms | done for reading (they come back in the same list with their names joined and read like a dm) and for starting one: the member card's "start a group dm" row opens a list of the server's members where enter adds a person and the last row starts it, saying how many are picked (not live tested against discord) (account route) |
| fuzzy channel switcher | done (ctrl+p lists every channel, typing filters it, and enter goes to the one under the cursor) (account route) |
| forums and media channels | forums done (see the forums row), and a forum with nothing open lays its posts out as tiles in the main pane: a title, the post's picture when its first message carries one, and its tags, with the selected tile in the focus colour and one to four across depending on the width: the tiles share the whole width, there are never more columns than posts, and a wider tile is taller so the picture gets the room instead of being stamped into four rows. the picture is asked for one post at a time, when that post is selected: the starter message is fetched from the beginning of the thread, then its attachment, and the tile says the picture is loading until it lands. media channels are listed and read like text channels and get the same tiles (account route) |
| last channel per server remembered | done (reading a channel writes it into the config's ui table under last_channels, one entry per server, and moving onto a server puts the cursor back on it. the dms are not remembered, since they are not a server) |
| member list with presence and role colours | done (render verified; the people who are around are grouped under their highest role, the heading in that role's colour and counting them, the people with no role under `ONLINE <n>`, and everyone who is out under `OFFLINE <n>` whatever their roles are. the headings follow the server's role order and are not rows the cursor can land on) (account route) |
| member actions: profile, dm, mention | done (the card shows name, status, roles and join date; dm opens the channel through /users/@me/channels and refreshes the dm list; mention arms the composer) (account route) |
| notification inbox | partial (ctrl+i lists unread mentions and dms from the cache; picking one switches to its channel and lands the cursor on the message. a channel that was not open has no page yet, so the jump waits for the page to arrive and then lands on it; a message older than the page loaded says so rather than landing at the bottom. a row in another server is refused with what to do about it, since the channel list only holds the open server) (account route) |
| per server mentions only | done (the rail counts mentions per server, shift+a marks a whole server read and clears its badges, and the inbox narrows to one server with tab, saying in its title which question it is answering. a direct message is never in a server's list) (account route) |

## interface

| feature | status |
| --- | --- |
| five region frame, breakpoints, too small message | done (render verified at 100x30, 140x40, 180x50) |
| status line with connection, latency, hints | done |
| overlay stack, esc closes exactly one | done (render verified) |
| command palette | done (ctrl+k lists the actions with the keys that fire them, and enter runs the one under the cursor through the same code the key runs) |
| message actions menu | done (enter on a message lists reply, react, open thread, copy text, edit, delete, pin and copy id; each runs, and the two that cannot work on that message say why) |
| reaction picker | done (enter on a row reacts) |
| settings screen | done (every line is real: version, account, connection, latency, counts, image protocol, config and cache paths, the keymap path and its problems. editable from it: status, custom status, notifications, the theme's colours, the account list, how many messages a channel keeps, and a reload of the keymap) |
| change your own status | done (online, idle, dnd, invisible, sent as a gateway presence update on op 3, saved to the config file, and put back on the socket after a reconnect) |
| a custom status line | done (typed from settings, saved to the config, and sent with the status; an empty line clears it) |
| forums | done for reading and posting (selecting a forum lists its posts, moving reads them, esc goes back, and `M` starts a post: first line the title, the rest the post). tags are read and carried: a forum's tags and a post's tags both come off the channel object, a post is created with the tags it carries, and a tag id the forum does not offer is dropped rather than shown as a number. the tag picker is in the composer: tab adds the forum's next tag, the banner names the tags the post will carry, and pressing tab with every tag on clears them. a post row shows its tags after its title. `F` narrows the post list to one tag at a time and the heading says which tag it is showing. not yet: sorting past discord's own order, and the post filters a forum can set |
| slash commands | partial (the channel's command list is fetched when the channel opens and suggested in the composer; typing `/name args` runs it as an interaction with the words as options. a whole number, a number and a yes or no are sent as what they are rather than as text, since discord checks the type, and a required option with no word after it is refused here naming the option instead of by discord saying the command was invalid. an option that only takes some values sends the value the command declared rather than the word typed, since the two can differ, and a word that is not one of them is refused naming the ones that are. the line above the composer names what a typed command wants next and the values a choice will take, so the order of its options is never a guess, and while one of those values is being typed the box above the composer offers them under the option's name: tab fills the word in with the space the next option starts after, up and down walk the values, and a value already spelled out in full is not offered back, so enter still sends the command. a command that is really a menu is asked one level at a time: the line names the subcommands to pick from and the box offers them, and once one is picked the line names what that subcommand wants; the words then go to discord as the nested option a subcommand is, with a subcommand that holds nothing sending no options rather than an empty list) |
| gif picker | done (search and trending through the account's own tenor route, arrows walk the results, enter sends the gif as its url, which discord renders. no inline preview yet) |
| keymap help | done (drawn from the keymap file, so it always shows the keys that actually fire) |
| keymap file, every binding remappable | partial (the shared bindings are a file: written with every default on first start, read at start, reloadable from settings, tolerant the way the reference is tolerant - an unknown name or key is a warning and the rest of the file loads, and two actions on one key is named in a warning. the leader window's letters are a table in the same file. every list in the interface is walked, picked and closed with the keys the file names, and the hint on a popup names those same keys, so moving picking off enter does not leave a hint about a key that does nothing. the composer's own keys are in the file too - send, newline, take a suggestion and the two that walk one - and the line above the box names the keys that take and walk a suggestion, so the whole interface can be rearranged from the one file. two bindings only clash where both can fire: enter sending a message and enter opening a row are the same key in two different places, and the file does not warn about that. the leader window takes chords of up to three keys as well as single letters) |
| leader key window | done (space opens a list of the chords in the keymap file's leader_chords table, each running its action, with enter running the row under the cursor. a chord is one letter or up to three with spaces between them: a one-letter chord runs as soon as it is typed, and a longer one keeps the window open with the list narrowed to the chords it could still become, so the next letter is never a guess. a chord that starts nothing says so and closes, and a chord that is also the start of a longer one is named in the file's warnings, since the longer one could never be typed) |
| mouse: click, double click, right click | done in the conversation (a click focuses a pane and selects what is under the pointer, in the conversation that is the message itself even when it takes several rows, and in the channel and member lists the row that is drawn there rather than the entry with that index, so headings, folded categories and voice rooms land right and a click on a category folds it; a double click replies to it and a right click opens its actions; the wheel walks the list under the cursor). a drag on the channel list's edge widens or narrows it, and the width stays where it was let go (12 to 40 columns, so it cannot eat the conversation) |
| resize panes | done for the channel list (drag its edge). the server rail and the member list keep the widths the layout gives them |
| image protocols: kitty, sixel, iterm2 | partial - detected from the environment, drawing still goes through half blocks |
| embeds | done (author, title, description and fields under the message, behind a bar, capped at eight lines so a link preview cannot take the screen) |
| sending a sticker | done (G opens the picker with the server's own stickers first and then discord's packs, enter sends the one under the cursor, and a sticker from a pack the account has no nitro for comes back as discord's own error in the status line rather than a silent nothing. not sent in a real channel yet) |
| stickers | done for png and animated png stickers (the picture is fetched from discord's sticker route and drawn as half blocks like any image, and the name still shows under it). a lottie sticker has no still picture, so it keeps its name line and says nothing else |
| polls | done (the question and each numbered answer with its vote count, a note when one of them is your own vote, and a number key votes for that answer; the composer is never swallowed by it) |
| image fallback: half blocks, then a placeholder line | done - a broken or missing image never breaks the frame. every picture is drawn as half blocks, two pixels a cell, in every terminal, and the settings line says so: it names what the terminal looks like (kitty, sixel or iterm2, read from the environment) and says janem does not draw those yet. an inline image has to be placed at a cell whose position the app knows, and the message list scrolls inside the paragraph widget, so where a picture lands is not a number janem has: kitty's unicode placeholders, or a message list drawn line by line, would be what it takes |
| desktop notifications | done (a mention or a dm outside the channel being read, or anything at all while the terminal has lost focus, goes out as OSC 9 or OSC 777 with the bell as the fallback, wrapped for tmux; on and off from settings) |

## voice and screen share

| feature | status |
| --- | --- |
| voice channels, join and leave | built (with the audio flag: the microphone goes out as twenty millisecond opus frames and everyone else's sound comes back and plays. a join has two deadlines and both end it with a reason rather than a line that says "asking to join" or "handshaking" for the rest of the session: fifteen seconds for the gateway to answer with a session and a server, then fifteen seconds for the whole voice handshake, after which the status line clears and the notice says what went unanswered, the packets are sealed xsalsa20-poly1305 the way discord seals them, leaving stops the socket and the microphone together, and a socket that closes by itself ends the call on screen with a reason rather than leaving a dead call saying it is connected, which is what a gateway reconnect under a live call used to leave behind. proven against the wire shapes and the library, not yet in a real call) |
| encrypted calls (dave) | built (with the dave flag: the key exchange is answered step by step, each opus frame is sealed with the group key before the packet is sealed with the call key, and a call that cannot encrypt holds the sound back rather than sending it plain. not yet proven in a real call) |
| volume and mute per person | built (a mute and a gain from 0 to 200 percent for each person in the call, applied to their sound before it plays, with keys for it in the channel pane) |
| who is talking | built (from the sound that is actually arriving, shown as a filled dot, not from the flag anyone sends) |
| picking a microphone and a speaker | built (janem devices lists them, the voice section of the config names them, and a device that will not run at 48k is refused in words) |
| push to talk | done (hold ctrl+t where the terminal reports key releases, one press toggles where it does not; while shut the sender throws the microphone's sound away and sends silence, so the call stays connected and nobody hears him. the status line says mic open or mic shut the whole time, and says `no sound in this build` instead when the binary was built without the audio feature, since there is no microphone state to report then. not verified in a real call) |
| resizing the panes | done for the channel list and the member list (the two angle brackets widen and narrow the list the cursor is in, two columns a press, inside the same bounds a drag on the channel list's edge has, and the status line says which list and what width. the message list takes whatever is left, so it has no width of its own to set. both widths are written to the config file under [ui] and read back on the next start, and a drag on either list's edge writes its width once when the hand lets go rather than on every event: the channel list's right edge and the member list's left edge both drag. on a screen narrower than 110 columns the member list is not worth a column of the conversation, so there it appears only while the cursor is in it) |
| noise suppression | done for the microphone (a steep high pass at 90 hz in two stages takes out the rumble, then a gate measures each block against the room's own level, which it learns from the quiet parts: it falls fast when a room gets quieter and rises slowly so a voice never becomes the floor. the gate ramps over five milliseconds so it cannot click, holds open a quarter of a second after the last loud block so the gaps between words do not chop the sound, and the settings screen has a `noise filter` row that turns it on or off mid call. it is not a model based suppressor: a television in the next room still gets through. not verified in a real call) |
| a jitter buffer | done (packets wait per stream and play in sequence order, a late one still plays in turn, a missing one is concealed by the decoder rather than left as a hole, three in a row at most before the stream jumps to what arrived, and a lone held packet waits 80ms then gives up. unit tested against a fake clock; not yet heard in a real call on a bad network) |
| broadcast a screen share | built (with the video flag: s in a call asks the gateway for a stream, opens the share socket on its own connection, grabs the screen, scales it, encodes h264 and sends it on a frame clock until s again or the call ends. discord documents none of this, so every shape was read from a working client. the encoder takes about a fifth of a second a frame at 640x360 on this machine, so a share runs at a few frames a second rather than thirty) |
| broadcast your camera | built behind a `camera` feature (c in a call sends the camera down the same stream a screen share uses: the device is opened on a thread of its own because the camera handle cannot cross threads, frames are taken three bytes a pixel, the alpha byte is added and the same conversion a screen grab gets shrinks it to 640 wide, and the share clock encodes the newest picture. anything older is thrown away rather than queued, so a slow camera sends the present. the sidebar says camera on while it runs. the device has not been opened on real hardware here: the conversion and the error paths are tested, the camera itself is not) |
| watch a screen share | built, with a key (`S`) to draw it big (the same socket that carries sound carries the picture: packets are opened with the counter nonce, put back together, decoded, and drawn as a small bordered preview titled with the sharer's name. a terminal cell is not a pixel, so the preview is brightness at block size, and it says it is a preview) |
| video calls | not started |
| export voice state for overlays | built (while in a call, `voice-state.json` beside the cache says the channel, its name, who is in it, who is talking, who is muted or deafened, and whether the microphone, the share and the camera are on. it is rewritten only when something changes and removed when the call ends, so an overlay never reads a call that is not happening. not yet read by any overlay program here, so the shape is documented rather than proven against one) |

## parity order

1. messaging and media, live against the gateway
2. channels, dms, threads, pins, inbox
3. the rest of the interface: wiring every overlay, keymaps, mouse
4. voice and screen share
