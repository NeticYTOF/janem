# ui spec

Everything the interface needs, with nothing about how the backend works. If you
are rebuilding the ui, this file plus the `Command`/`ClientEvent` contract in
`backend.md` is all you need.

## the bar: convenience first

This is the rule every screen is judged against before it counts as done. It is
not a suggestion and it outranks any layout preference below.

1. **Nothing needs the docs to use the first time.** A person who has never seen
   janem signs in and sends a message without reading anything.
2. **No dead ends.** Every error says what happened and what to do next, in
   words. Never a code, never a bare "failed".
3. **Every list is reachable without knowing a command**, and every overlay
   closes with `esc`. Nothing traps the keyboard.
4. **The common action is one key**, and that key is shown where the action is:
   in the status line, in the overlay's hint, in the empty state.
5. **Sensible defaults for everything.** A config file is for people who want to
   change something, never a requirement to start.
6. **Never make anyone retype what the app already knows.** The channel you last
   read, the message you were replying to, the text you were drafting after a
   failed send, the search you just ran: all of it comes back.
7. **The app does the work.** Once somebody has signed in the session is stored and the
   first channel opens. No manual and no terminal incantation.

Login is the worked example of this bar, not an exception to it. See `login`
below.

## the frame

One screen: an index of places on the left, a page of talk, the people on the right, and
one line of status at the bottom. The servers and the channels share the index, servers
on top, so both have room for whole names and the conversation has the width that a
server rail would take.

```
 servers           |  hack club         |  # general  topic      1 thread  | 24 people
                   |                    |                                  |
 dms             2 |  text channels     |  yesterday ----------------------| owner 1
                   |  general           |  [agneya] 9:41 pm                | . aarav
 hack club       2 |  help            2 |  what was said                   |
 > 4 servers       |  showcase        = |                                  | online 2
 loadout           |                    |  [aarav] 9:42 pm                 | . someone
                   |  voice             |  an answer                       |
                   |  lounge          ~ | [ message #general, i to type  ] | 18 more (n)
 . aarav  creme  f2                      enter write here  esc servers  ? keys
```

The lists are kept quiet, because a real account has fifty servers in it:

- a row says one thing beside its name at most: a count of what is for you, or else what kind
  of place it is when it is not a text channel. unread is a brighter name, never a dot.
- names lose the emoji and lines servers put round them, and headings are not in capitals.
- air divides things before a line does. titles have no rule under them.
- the bottom line names three or four keys. `?` has the rest.

Three things hold in every theme:

- no theme fills the window. the paper is asked of the terminal as its own background
  (OSC 10, 11 and 12) and given back on the way out, so a see-through terminal stays
  see-through. the only filled cells are the row the keys are on, the message the cursor is on,
  tiles, reactions, cards, code and the cursor, and each but the tiles is a wash of a colour
  over the paper, never more of it than leaves the words readable.
- a person is a tile: their role colour when they have one, else one of eight picked by id.
- the accent is you: the row the keys are on, mentions, the wash behind the picked message
  and the rim of the box while you are writing in it (which also says `writing`). the list
  the keys are in wears the theme's mark beside its title.

A message is a tile with a person's first letter on their colour, their name and the clock
beside it, its words hanging under the name, and one row of air before somebody else speaks. What the same person says within seven
minutes goes straight under, a reply included, with no plate, no clock and no air; its
clock shows at the end of its first line while the cursor is on it. In a pane under 56 cells there is no room to hang the words, so the name itself is the
tile and the words start under it. Tiles start
two cells into the pane, and the two cells hold the marks beside a message. A day line has
air before it and none after. Every title, channel, person and divider is one row, and the
only air in a list is the row between two groups of people. These are concord's numbers
(`MESSAGE_ROW_GAP`, `MESSAGE_SELECTION_PREFIX_WIDTH`, `AUTHOR_GROUP_MAX_GAP`). The window
opens on the start of a message, never on the tail of one: a name over half a sentence
reads as if that was all they said. A message too tall to fit shows its start and its end
with a row between them saying how many lines are folded, and `ctrl+u` and `ctrl+d` read
through it. The window stays where it is while the cursor moves inside it. The composer's words start in the same
column.

- servers: all of them while there are few. a long list gets a quarter of the height, and
  up to six tenths while it is focused.
- index: 23 cells, any width from 12 to 40 a person drags it to, and never more than two
  fifths of the screen.
- member list: 24 cells from 110 cols. under that it opens at 18 while it is focused and closes behind you. the people who
  are around are grouped under their highest role, the heading wearing that role's own
  colour and counting the people under it (`owner 1`, `maintainer 1`), and everyone with
  no role under `online 2`; the people who are out are one group at the end under
  `offline 1` whatever their roles are, because a role says what somebody is and not
  whether they are here. the order of the role headings is the server's own role order,
  highest first, and the order inside a group is the server's member order. a heading
  with nobody under it is not drawn, and the cursor walks people, never a heading. when
  the server has more people than the page the gateway has sent, a last row says how many
  are missing and names the key that asks for them (`18 more, n loads them`), because a
  list that looks complete when it is not is worse than one that says it is short. in a pane too narrow for the sentence the key comes first (`n  18 more`). while the
  connection is down its presence dots are the last thing discord said rather than
  the truth, so the pane's top row says `presence is old`, or `dots are old` when
  the pane is too narrow for the longer words. an unread count needs no such note:
  it counts what already arrived and stays true either way
- composer: a strip with one line in it when empty, ten rows at most, then it scrolls.
- status line: always present, 1 cell, full width.

A category in the channel list is a row of its own, marked `▾` when it is open and
`▸` when it is folded shut. `z` folds the category the cursor is in and opens it again.
The cursor moves onto the category when it folds, because the row it was on is no longer
drawn. The keys step over hidden rows and over the headings of open categories, so the
cursor is on a channel unless the category it is on is folded. A folded row carries the mentions and unreads of the channels inside it
(`▸ TEXT CHANNELS 2`), because a fold that hides a mention would be worse than no fold.
Which categories are shut is written to the config's ui table as `folded`, so the list
comes back the way it was left, and a channel being read stays open when its category
folds: the fold is about the list, not about what is on screen.

A voice channel lists the people sitting in it under the channel, indented, with `muted`
or `deaf` beside the ones who are, whether or not you are in that call: a server with
four voice channels otherwise says nothing about three of them. The call you are in draws
its own list instead, with speaking dots and each person's volume, so the same people are
never listed twice.

Below 60 columns there is one pane at a time, the one the keys are in, and moving between
panes slides from one to the next. Below 24x9 (30x10 to sign in) the client says in one
centred line which size it needs.

## themes

| theme | paper | line | scene |
| --- | --- | --- | --- |
| `creme` | cream | running stitch | flowers in a breeze |
| `marble` | white | inlay | light running down gold veins |
| `porcelain` | white glaze | double rim | blue waves |
| `sakura` | blush | brush | a snowy mountain over cherry trees, a branch and falling petals |
| `matcha` | tea green | brush | bamboo in front of misty hills |
| `dusk` | peach | plain | hills, sun, birds |
| `koi` | pond green | plain | koi swimming, lilies and lotus |
| `tide` | navy | plain | a moon and its road on the swell, a lantern boat |
| `rain` | slate | dashes | rain on a street of lit houses |
| `aurora` | night | plain | curtains of light over a ridge of firs |
| `lagoon` | deep water | beads | jellyfish and motes |
| `kintsugi` | black glaze | mended seam | gold cracks |
| `mango` | plum | brush | netic setting with the sun, a dolphin with a mango on its head |

the line in that table is how cards are drawn (the message box, popups, the picked
message). the dividers between panes and the rules under titles are the same quiet line in
every theme. a light crosses the window now and then, along whatever lines it passes.

`f2` puts on the next theme and keeps it, also while a message is being written. `C`, or a
click on the theme's name in the bottom line, opens the list: the theme under the cursor
is on while the cursor is there, `enter` keeps it (`look = "koi"` in `theme.toml`), `esc`
puts the old one back. until one is kept, or with `look = "random"`, janem
opens in a random theme every time.

the scenery is a painting that goes on behind the conversation at half strength, never so much of it that a word drops under the contrast it is held to, and keeps clear of the words everywhere else: two dots by four to a cell, any colour to a dot, soft at the edges.
each cell shows the two colours that say most about its dots. it fades out before it reaches a
word and never goes in a box; a drawn line crosses it. what lives in it (a koi, a flower) has an
empty stretch of the window for a home, stays until somebody writes there, then fades. while the
window is looked at it moves at sixty frames a second, and every second frame is dropped if the
terminal cannot keep up. one theme dissolves into the next over 320 ms, and the room dims behind a
popup, except the list of themes. a terminal without the small blocks gets the old quarter blocks.

a program cannot make a terminal see-through. any terminal's own opacity setting shows
through janem. on windows terminal `janem translucent` writes a profile fragment of
janem's own, and `janem translucent --remove` takes it away. a terminal that ignores
OSC 11 (apple terminal, the linux console) gets the paper painted instead; `fill = true`
in `theme.toml` asks for that anywhere.

## tokens

Every colour is a named token and a theme gives each one a value; `theme.toml` may change
any of them under `[color]`, and settings has the same under `single colours`. A test holds
text to a contrast of 9 and every other word to 4.5 on the paper of every theme.

A role colour too close to the paper is moved towards `text_strong` until it reaches a
contrast of 4.5, and one that already reads is left as it was chosen.

### text

Terminals have no fonts, so emphasis is weight and tone: `bold` for names, channels with
unreads and the selected row; `muted` and `faint` for what is secondary; `italic` for the
composer placeholder; `underline` for links; `crossed_out` for struck text. The terminal's
own `dim` is never used, because how far it dims is the terminal's choice and on a dark
theme it is often past reading.

### spacing

One unit is one cell. Panes touch, with a thin line between them. A card - the composer, a popup -
has a line round it in the theme's own hand. A line of a message is never longer than 84 cells, however wide the terminal is.

### glyphs

Two icon sets: `nerd` (the default) and `unicode` (plain ascii). Neither has a glyph
that is two cells wide, because terminals disagree about how wide those are. Every glyph in the interface comes from the set:
channel types, unread dots, status dots, reply arrows, thread markers, voice
speakers, lock, pin, bot tag, selection marker. A set is a struct of `&str`
fields; adding a set is adding one struct.

## components

| component | notes |
| --- | --- |
| going in and out | enter on a server goes to its channels, enter on a channel to the box, esc comes back one step at a time. a channel being walked past opens when the cursor rests on it. a call takes enter twice, and any other key in between forgets the first. the box stays open after sending; esc in it lets go of a reply or held files before it leaves |
| going across | `alt+up` and `alt+down` step through the channels, `alt+n` or `U` goes to the next unread in any server, `alt+left` or `b` goes back to the last channel. all of them work from any pane and from inside the box, which stays open |
| channel list | discord's order: no category first, then each category, text above voice. air over a heading, no emoji in front of a name, people without a glyph, one mark to a row |
| server row | the whole name, how many mentions or dms are waiting, bright when unread, lit when open. a folder is a row with a caret in the colour the folder was given, shut until somebody opens it with `enter`, a click or `Z`. one with no name says how many servers it holds. the keys walk the rows as drawn |
| channel row | name, a glyph at the end for voice and forums, the thread glyph when a thread under it is unread and the count beside it (`<glyph>3`) when more than one is, bold when unread, mention count, voice user rows beneath. a category row carries the same marker when a thread under any of its channels is unread, counting them all, so a fold never hides one and never rounds two waiting threads down to one |
| channel header | name, topic on the right when it fits, and the channel's thread count at the right edge with one cell of air before the pane's edge (`<thread glyph> 3 threads, 2 unread`). the count is left off when the channel holds none, so a quiet channel's header says nothing rather than saying zero, and it is left off while a thread is open, because there it would be a count of the channel underneath. the topic gives way to the count rather than the other way round, so a long topic cannot push it off the line. a click on the count opens the thread list already narrowed to that channel, which is the question the number raises, and the click stops there rather than also landing on the conversation underneath. connection pill. while a thread is open the name is the thread's own with the thread glyph, followed by `in #<parent>` in `faint`, so the reader is told which channel the messages belong under; the line above the composer then reads `<thread> in #<parent> - esc leaves`, and the placeholder reads `message <thread glyph> <thread>, i to type` rather than naming the channel underneath |
| message row | the author's plate, the clock and `edited` or `sending` on one row, then the reply preview, body, embeds, attachments and reactions. the picked message is lit with a saffron edge, and the status line names what can be done to it. one that mentions you has a saffron bar |
| message group | consecutive messages from one author inside 7 minutes share one header |
| composer | multi-line, mention autocomplete above it, attachment tray, char counter when over 1800 |
| member row | status dot, name in role colour or plain when they have none, bot tag, group headers by role |
| popup frame | a drawer that stands on the status line, or a card beside what it is about. the title is at the top with the keys at the right of it, or under it when they do not both fit. nothing behind it changes |
| list row | primary text, right-aligned meta. filled with saffron and written in ink when the keys are on it, a step lighter when it is picked or open and the keys are elsewhere. picking a row that deletes something fills it with `danger` instead |
| notice | a card at the top right of the conversation, gone after a few seconds or on the next key that does something |
| status line | a dot for the connection and who is signed in, or in words what is wrong with it. latency is in the settings. the theme and its key, rate limit state, unread total, mode hint, and in a call where the join has got to (`asking to join`, `opening the socket`, `handshaking`, then the count of people in it) beside whether the microphone is open. a build without the audio feature keeps the call up and sends nothing, so the microphone slot says `no sound in this build` instead of claiming a microphone it cannot use: a silent call that looks fine is the one thing this line must never do |
| slow mode | a channel with a slow mode says so in the line above the box (`slow mode: one message every 30s`, then `slow mode: 12s left before the next message` once a message has gone out). enter inside the wait refuses the send, keeps the words, and says how long is left. an edit is not held by it. a wait that came from discord's own rate limit counts the same way and is named for what it is (`discord is holding this channel for 5s`, and `discord is holding #general for 5s` on the notice line), because a channel with no slow mode of its own saying "slow mode" is a sentence about the wrong thing |
| composer limit | past 1800 characters the row above the box carries the count and what it means: `1850/2000, 150 left` in `warn` until the limit, then `2007/2000, 7 over` in `danger`. a box too narrow for the sentence falls back to the bare count rather than cutting it in half. past the limit the line above the box says `7 over - enter will not send it`, ahead of every other banner, because that is the one thing that stops the next enter. enter over the limit refuses the send, keeps the words in the box, and the notice says how many characters it is and what to do about it |
| terminal window title | `janem - #channel`, with ` (n)` when n channels are waiting, rewritten only when it changes, and cleared when janem exits. it is the one part of the interface visible while you are looking at another window |

## screens and overlays

`login`, `main`, and overlays that sit above `main`.

### login

The name on five glazed tiles, a letter to each, and under it three ways in: scan a code
with a phone (first, and the safer one), email and password, or paste a token. The dot of
the j hops while janem is waiting for something. Every step says what it is, what went
wrong if something did, and how to leave it.

| step | what it shows |
| --- | --- |
| choose | the three ways, with what the chosen one means |
| code | the code to scan, how many are left, who scanned it, or that it was turned down |
| password | the two fields, the password as dots |
| second step | which way to be sent a code, then the code |
| token | one field, as dots |
| saving | "saving your session" |

A captcha or a security key cannot be answered here: the screen says so and says to scan a
code instead. janem never reads another program's cookie store.

After the session is saved the card is replaced by the main screen with the last
channel that account had open, or the first channel it can read when there is no
history.



| overlay | opened by | contents |
| --- | --- | --- |
| command palette | `ctrl+k` | fuzzy list of every action with its key |
| go anywhere | `ctrl+p`, while writing too | every place there is, in sections. with nothing typed: `lately` (the channels you were in, the one before this first, so `ctrl+p` `enter` goes back), `waiting elsewhere` (unread in other servers, the ones that name you first), `here` (this server's channels, each with the threads that hang off it), `people` and `servers`. typing looks through every channel of every server as well, the words in any order against the name and the server, and what starts with the word comes before what only holds it. the rows keep the rail's glyphs, and say their server and what is unread down the right. the list is rebuilt when the snapshot is, with the cursor kept on the same place rather than the same row |
| search | `/` | query box, filters (from, in, has, before, after), result list |
| message actions | `enter` on a message | reply, edit, delete, react, thread, copy, pin, open link, try the picture again |
| reaction picker | `r` | recent, guild emoji, unicode, search |
| profile card | `p` on a member | avatar, roles, joined, mutuals, actions, and a "start a group dm" row |
| people picker | from the member card | the server's members in order, "added" on the ones picked, and a last row that starts the group dm with the count |
| settings | `,` | theme, keymap, notifications, cache, about |
| keymap help | `?` | every binding, grouped, searchable |
| notifications inbox | `ctrl+n` | mentions and unreads, jump on enter |
| image viewer | `o` on an attachment | fits the pane, half-block or graphics protocol. `j`/`k` walk the files of the message, `+`/`-`/`z` zoom, `y` copies the link, `s` saves, `p` opens it outside |
| confirm | any destructive action | yes/no, destructive action highlighted `danger` |

Where a popup opens says what it is about. Everything that is a list to look through is a
drawer: it comes up out of the composer, and the line that filters it is on the row the
composer was on, so whatever is being typed is typed in one place and does not move while
the list over it changes. A drawer that is typed in keeps the height of its whole list
while it is filtered. It leaves the index alone. A menu about a message opens against that
message, and a person's card opens beside their row in the member list. A
popup scrolls when its rows do not fit. A row too long for the popup is cut, and said whole
under the list while the cursor is on it. Letters type wherever there is a line to type
in, and the arrows walk the list. `esc` closes the topmost one and nothing else.

## motion

Things move to say where they came from or where they went, and never make anybody wait:
a key acts at once, whatever is still moving.

- the cursor's row fills at once, and the one it left cools over 220ms
- the conversation scrolls to where it is going rather than jumping, and is remembered
  against a message, so older history loading above does not move what is being read
- a drawer rises out of the line that is typed in and a card opens from the edge nearest
  what it is about, the servers and the member list slide open, and a channel comes up from half its brightness
- the typing dots, a picture on its way and the sign-in dot are the only things that loop

`motion` in settings turns all of it off, and is kept in the config as `motion` in the ui
table. The clock is `motion.rs`. It stands still in tests and in `--dump-frame`, which
always show the finished screen. To look at a movement, or at a state that is hard to
reach, step it by hand: `cargo run --example film -- popup 100x30 40 6`.

## states

Every pane and every overlay has all of these, and each one is drawn, not
skipped:

| state | what it looks like |
| --- | --- |
| loading | skeleton rows in `faint`, no spinner in the message list, a small spinner in headers |
| empty | one centred muted line saying why it is empty, plus the key that fixes it |
| error | one centred line in `danger` with the class of error, plus `r` to retry |
| pending | the row exists with a `faint` clock glyph, replaced by the real row on the event |
| stale | a `warn` line on the top row of the conversation pane while the connection is down, taking its row out of the list rather than covering the top message: `reconnecting for 42s - the list may be behind`, `reconnecting for 42s - some will not arrive` when discord will not replay the gap, and `offline - nothing new will arrive`. it says what the state means for the messages below rather than repeating the state the status line already names |
| disconnected | the status line turns `danger` and the message list keeps its content. the composer still takes what is typed, because a box that goes dead mid-sentence loses the sentence: `enter` refuses the send with `not connected - the message is kept, enter retries`, or `the files are kept` when files are held, and the words or the files stay where they are until the connection is back. a connection that drops mid-send reads the same way, `message back in the box - the connection dropped`, rather than handing back the transport's own url and rust error |

The whole app has one connection state: `connecting`, `ready`, `reconnecting`,
`offline`, `auth_failed`. It is always visible in the status line and it is the
only thing that ever changes the status line's colour.

`reconnecting` counts how long it has been going once that is worth reading
(`reconnecting for 42s`, nothing under five seconds, because a count on a two
second hiccup reads like something that needs watching). The backend also says
whether the session will be picked back up; when it will not, the label adds
`some events were missed`, since that is the difference between a blip and a gap.
`offline` carries the backend's own reason after it (`offline: the token
expired`) rather than the bare word.

## keymap

Every binding below is a line in `keymap.toml` and can be changed there; `keys.md`
owns that file, its format and its failure rules. The table is the set of defaults,
and `?` draws the list from the file rather than from this table, so a remapped key
shows its new key in the help, in the palette and in every hint.

| key | action |
| --- | --- |
| `j` / `k`, arrows | move selection in the focused pane |
| `h` / `l`, `tab` / `shift+tab` | move focus between panes |
| `enter` | go into what is selected: a server, a channel, the actions of a message, a member card |
| `o` | open the row under the cursor in the server rail or the channel list |
| `i` | focus the composer |
| `enter` | in the people picker, add the person under the cursor, or start the group dm on the last row |
| `esc` | close the top overlay, then the thread, then the notice |
| `ctrl+k` | command palette |
| `ctrl+p` | go anywhere |
| `ctrl+i` | notifications inbox |
| `/` | search in this channel |
| `r` | react to the selected message |
| `R` | reply |
| `e` | edit your own message |
| `d` | delete your own message |
| `t` | open the thread on the selected message |
| `M` | start a thread on the selected message |
| `ctrl+d` / `ctrl+u`, page keys | half a page down or up |
| `ctrl+e` | write the message in your editor |
| `ctrl+v` | paste |
| `u` | the first message that arrived since you were last here, or a line saying nothing is new |
| `P` | pinned messages in this channel |
| `A` | mark this server read |
| `n` | load more members, with the member list focused |
| `,` / `ctrl+n` | settings |
| `?` | keymap help |
| `q` | quit |
| `ctrl+c` | quit always; the file cannot take it away |

In the composer: a line starting with `/` is a slash command. The channel's command
list is fetched when the channel is opened, the name is suggested as it is typed, and
`enter` sends it to discord as an interaction with the words after the name as its
arguments. While the name and its arguments are typed, the line above the box says what
the command wants next, naming a choice's values because they are the only words it will
take there: `/remind takes what`, then `/remind takes when: now, later`. While one of
those values is being typed, the suggestion box above the composer offers them under the
option's name, and `tab` fills the word in followed by a space; a value typed out in full
is not offered back, so `enter` sends rather than completing. a command that is a menu is
asked one level at a time: the first word picks the subcommand, the box offers the
subcommands to pick from, and once one is picked the line names what that subcommand
wants. `/attach` is janem's own and never leaves the client.

In the composer: `enter` sends, `alt+enter` and `ctrl+j` insert a newline,
`left`/`right` move the cursor a character and `home`/`end` go to either end of the
line, `up`/`down` walk the autocomplete while it is open and otherwise move the cursor
a line through a draft with several lines in it, keeping the column where that line is
long enough to hold it, `backspace` deletes behind the cursor and `delete` under it, `@`
and `#` and `:` open autocomplete, `esc` leaves the composer. `up` in an empty box puts
your last message in the channel back in the box as an edit of it, so a typo or a thing
worth saying again is one key away, and `esc` leaves that message alone.
The cursor is drawn as a reversed cell, and a line longer than the box wraps inside it
rather than running off the edge. A file held under the box is named with its size in the
line above it, because its weight is what decides whether it will go, and a file heavier
than discord takes is refused where it is picked rather than after the wait. Every key in this paragraph is a binding in the keymap
file, so a file can move sending, the line break and the suggestion keys like any other
key, and while a suggestion list is open the line above the box says which keys take the
one picked and which walk it.

A half written message belongs to the channel it is being written for: switching
channel puts it away and brings it back when that channel is opened again, so a
sentence is never lost by looking at something else. It is dropped once it is sent, and
an edit or a forum post is not kept this way, because those belong to the message or
the post they are about.

`ctrl+e` opens the draft in `$VISUAL` or `$EDITOR` and brings back what was saved without
sending it, and `ctrl+v` pastes. `shift+enter` arrives as a plain enter in these terminals
and so sends.

## forums

A forum channel is a list of posts, not a stream, so selecting one replaces the
channel list with its posts: the forum's name is the heading, each row is a post's
title, and the post being read is the selected row. Moving the cursor reads that post
immediately, because that is what clicking a post does in discord's own client, and
`esc` goes back to the channel list. A post is a thread, and a thread id is a channel
id, so the conversation, the composer and the history all work on it unchanged.

A thread is opened with `t` on the message that started it and left with `esc`. While one
is open the composer is talking to the thread, not to the channel under it: a message, a
picked file, a poll vote and a slash command all go there, through the one answer to
"where does this send", and the line above the box says `into <thread> - enter sends
here, esc leaves the thread` so the answer is on screen rather than remembered.

Starting a post is `M` inside the forum: the composer opens with the notice saying
that the first line is the title and the rest is the post, since a forum post needs
both and one box is a better trade than two. `alt+enter` makes the second line. A
post with no body is refused with the words kept in the composer rather than thrown
away.

## mouse

The app captures the mouse, which means a click and a wheel do the obvious thing and
a plain drag no longer selects text. Most terminals still select with `shift` held,
and `ctrl+shift+c` copies, so nothing is lost.

- a click focuses the pane it lands in and picks the row under it, in the rail, the
  channel list and the member list. it lands on what is drawn there rather than on the
  entry with that index: both lists record the row each entry took in the last frame,
  because they draw rows that are not entries (a category heading, a folded category
  that hides rows, the people sitting in a voice channel, an `online` heading). a click
  on a category row folds or opens it, a click on a channel goes into it with the box
  ready, a voice channel takes two, a click on somebody opens their card, a click on the
  box starts writing, and a click on a heading picks nothing at all
- the wheel looks up and down whatever list the mouse is over. the cursor, the channel
  being read and the box stay as they were, and the next key that moves the cursor brings
  the list back to it. over the conversation it does what
  `j` and `k` do there, including pulling older messages at the top
- the conversation is the exception to clicking: its rows are as tall as their text,
  so a click there focuses the pane and leaves the message selection alone rather
  than guessing at which message was meant
- while a popup is open the mouse is the popup's: the wheel walks its list, a click picks
  a row and a click outside closes it. in the viewer the wheel zooms
- double click and right click are not wired yet

## overlays, as built

Every overlay is the same widget: a title, an optional filter line, rows, and a hint
beside the title. `enter` picks, `esc` closes exactly one, `j`/`k`
or the arrows move, typing filters. They are drawn over the conversation, never
instead of it, and they never reflow the frame behind them. A row that carries a
machine value to act on, a message id to jump to, a url to send, a glyph to react
with, keeps it in the row and does not draw it: the id is for the code, not for
reading.

| overlay | opens with | rows are | picking a row |
| --- | --- | --- | --- |
| commands (palette) | `ctrl+k` | every action, with its key | runs it |
| go to (switcher) | `ctrl+p` | channels and dms, fuzzy filtered | opens that channel |
| message | `enter` on a message | reply, react, open thread, edit, delete, pin, copy | does it, or says it is not wired |
| react | `r` | emoji glyph, shortcode and meaning, from the same table the composer completes from | reacts |
| member | `enter` on a member | name, presence, dm, mention, roles, join date, bot tag | opens a dm, or arms the composer with a mention |
| pinned | `shift+p` | the box is titled `pinned in #<channel>`, and each row is the author, a colon and as much of the message as fits the box, cut with three dots; a row is never wider than the box, whatever the author's name is | jumps to it when it is loaded, and moves the cursor into the conversation so the jump is visible; a list that arrives for a channel you have left says so in the status line instead of opening over the channel you are reading |
A conversation shorter than the pane starts on the pane's first row, its day line first,
and the space is under it. One that is longer is seen through a window: it opens on the newest message and
sits at the bottom while the cursor is there, and walking up with the keys moves the
window up to the message under the cursor with two lines of what came before it. A
message that arrives while the cursor is on the newest one moves the cursor with it.
While the cursor is up in the history the last row of the pane is given to a line that
counts what is below it and names the key that goes there (`2 more below - end goes to
the newest`), because a channel that has grown under the window otherwise looks the same
as a quiet one. It goes away, and the list gets its row back, as soon as the cursor is on
the newest message. Every
other list - the rail, the channel list, the member list, a forum's posts, an overlay -
stays still until the cursor is within two rows of its edge and then scrolls a row at a
time, so the rows do not slide under the eye and the row the keys are on is never hidden. When the day changes between two messages, a line says which day the
messages under it belong to - `today`, `yesterday`, or the date - in the accent colour,
the same way the line for what arrived since the last visit is drawn.

| threads | `T` | every active thread in the server being read, in one list: unread first, then the thread that moved last, each row shaped `<thread glyph> name` with `unread in #<channel>` or `in #<channel>` down the right. the title names the server and the order (`threads in hack club, unread first`), because a thread name can live in two servers and the top row is otherwise a guess. typing filters the list like the palette. picking a row opens the thread and leaves the rail on the channel it hangs off. the list is asked for each time it opens, so a thread that started since the last look is in it. `tab` narrows it to the channel the rail is on and back, with the title saying which (`threads in #general, tab for the server`) and the typed filter kept, the same way the inbox narrows to a server |
| inbox | `ctrl+i` | no id is shown down the right hand side, because the server is already in the row and an id is not something to show anyone; unread mentions and dms, newest first, each row shaped `author in #channel on server: the words` when the list is showing every server and `author in #channel: the words` when it is narrowed to one, with a dm written as `author in person: the words`; the words are cut with three dots so the row fits the box, and keep at least a dozen cells whatever the names are. `tab` narrows the list to the server the rail is on and back to everywhere, and the title says which it is (`inbox everywhere, tab for one server` / `inbox in hack club, tab for everywhere`); on the dms row there is no server to narrow to and the notice says so. the list is rebuilt when the snapshot is, so a mention arriving while the box is open appears in it, with the cursor and the typed filter kept | jumps to it, or says it is in another server |
| search | `/` | the box is titled `search in #<channel>`; each row is the author, a colon and as much of the message as fits the box, cut with three dots | jumps to it: a hit on screen lands at once, and a hit further back fetches the page around it and lands when it arrives, saying so in the status line while it waits |
| pins | `P` | the channel's pinned messages, newest first, each row the author, a colon and as much of the message as fits, cut with three dots; the title names the channel the pins came from. the list is rebuilt when the snapshot is, so a pin or an unpin while it is open shows up in it |
| gifs | `g` | tenor results, title, size and url; opens on trending | `enter` on a new search searches, `enter` on the search that is showing sends the gif under the cursor |
| settings | `,` or `ctrl+n` | version, account (press enter to switch or add), connection, latency, counts, image protocol, status, motion, messages kept per channel, config and cache paths, the keymap path and any problem in it | `status` and `messages kept per channel` open a list of values, `custom status` opens a line to type, and all three write the config file when picked; `reload keys` rereads the keymap file; the rest are facts about the running client |
| pick one | from a settings row | the values that setting takes, each with a sentence saying what it means | applies it, saves it, and says in the status line whether it was saved |
| leader | `space` outside the composer | every chord the leader answers to, the chord in the first column and what it runs beside it, with the action's own key in brackets when it is a different key | a one-letter chord runs that action and closes the window; a longer chord keeps the window open and narrows it to the chords the letters so far could still become, and runs on its last letter; `enter` runs the row under the cursor; `esc` closes it; letters that start no chord say `no leader chord starts with <letters>` and close |
| accounts | `account` in settings | every account janem holds a session for, the one in use marked `in use`, and a last row `add an account` | picking another closes the current connection, opens that account, and says `signed in as <name>` in the status line; picking the one in use says so and stays put; the last row runs the same sign in as the first one |
| a key that cannot work here | anywhere | the status line says what the key needs, in the words of the thing it needs: `nobody is in the call yet, v joins a voice channel` for the call keys, `there is no message under the cursor` for reply, react, edit and thread, `pick a channel first, j and k walk the channel list` for pins and threads, `a dm has no member list`, `a dm has nothing to mark read`, and `n loads more members, and the member list is its own pane: h and l move between panes` | nothing else happens: no overlay opens, nothing is sent, and the notice clears on the next key that does something |
| any list with nothing in it | the key that opens it, with nothing to show | one line in the box saying why: `nothing waiting: mentions and dms land here` for the inbox, `nothing pinned in this channel`, `no channels to go to yet`, `no accounts saved, enter adds one`, and `nothing matches <what was typed>` when a filter is what emptied it | nothing to pick, so enter does nothing; `esc` closes it. a blank box is never shown, because an empty frame reads as a broken screen |
| message actions | `enter` on a message | reply, react, open thread, open link, edit, delete, pin, copy text, copy message id, and on a message that carries files `try the picture again`, `save the picture` and `save the file`, each with its key and any condition (`yours only`, `needs manage messages`) | the row runs its action; `pin` pins the message, or unpins it when it is already in the pin list, and the status line says which |
| stickers | `G` | every sticker this server offers first, then discord's own packs, each as its name and the pack in brackets; before anything has loaded, one row saying they load in a moment | `enter` sends the one under the cursor into the channel being read; a row that is not a loaded sticker says `that sticker is not loaded, press G again` rather than sending nothing |
| theme | `theme` in settings | every colour the interface uses, its name in the first column and what it is set to now beside it | picking one opens the palette: the sixteen terminal colours, then every colour the theme ships with, with the one in use marked `the colour it has now` and the default marked `the colour it ships with`; picking a colour sets it, writes it into the theme file as `[color]` with the rest of the file left alone, says `accent is now red` in the status line, and comes back to the list so more than one can be changed in a row |
| notifications | `notifications` in settings | on and off, each with a sentence saying what it does | writes the ui table and says in the status line whether it was saved; `off` leaves the inbox counting mentions, it only stops the desktop popup |
| type it | `custom status` in settings | one line, starting with whatever the status is now | saves what is typed and sends it; an empty line clears it; `esc` cancels |
| keys | `?` | every binding, grouped, drawn from the keymap file | nothing |

### where a popup sits, and what is under it

One slot, `App.overlay`. `popup::shape` decides two things about whatever is in it: how wide
the card is, and whether it is a drawer across the pane or a box:

- a list opened from a form is a box, `pane.width.min(46).max(30)`, and only where the pane is
  at least 70 wide; narrower than that and a box over a form leaves its corners showing, so it
  is a drawer instead;
- a list about a message is 50 wide, or the whole pane when the pane is under 54;
- a person's card is 50 wide when the pane is at least 54;
- everything else is a drawer across the conversation, never across the whole window.

`App.back_to` keeps the form a list was opened from, and `close_overlay` puts it back, so
escape from a list opened out of the settings or the card goes back to the form rather than
out to the room. The frame draws it first, veils it at 0.4 of the paper, and draws the list
over it, so it is plain which of the two the keys are in and where dismissing goes back to.

Only when the form is the card. The card is a box of its own size wherever it is drawn, so it
sits under a list the way it looks; the settings are a drawer, laid out with its parts down
one side, and giving that a list's box draws its own edges inside it, which reads as a border
gone wrong rather than as a form behind a list (SHELL-016b). The room behind a popup is hushed
by half, except behind the looks, where the room is the thing being looked at. The picture
viewer is the one box that is not a list: it draws itself, and what it drew is kept as a page
so closing it folds away the way a popup goes rather than cutting to the room.

## the composer, in detail

- one line of input that grows to ten as the text wraps; the conversation shrinks,
  nothing else moves. past ten rows the box stops growing and scrolls to the cursor
  instead, so the row the next letter lands on is always inside it. the box wraps its
  own text rather than letting the paragraph do it, because it has to know which row the
  cursor landed on: prose breaks between words, a word too long for a row is broken, and
  every space that was typed is drawn
- a line at the top of the box when the composer is doing more than sending: editing
  a message, replying to one, or holding a picked file, each with what `enter` and
  `esc` will do: `editing this message - enter saves, esc cancels` (just `editing - ...` when that
  does not fit), `replying to
  <name> - enter sends, esc cancels`, `into <thread> - enter sends here, esc
  leaves`, and for a held file `<name> <size> - enter sends, esc drops`, with the
  placeholder under it reading `a line to go with the file, or enter to send it
  alone`. with more than one file the banner counts them (`2 files - enter sends,
  esc drops`), because a list of names would not fit one line beside the keys.
  every banner is one line in a box that is 56 columns wide at 120 and 60 at 100,
  so the part that varies gives way and never the keys: a long file name is cut
  short but for its extension (`a-really-long-file-….png`), and a banner still too
  long for the box ends in an ellipsis rather than through a word
- the message being edited or replied to stays lit in the history while the box is open,
  and one being edited says `editing` beside its clock
- `enter` sends, `ctrl+j` or `alt+enter` writes a newline, `esc` leaves and drops
  any reply or edit it was holding
- `@` completes members, `#` completes channels, `:` completes emoji by shortcode
  or by meaning ("shipped" finds the rocket). Two arrows move, `tab` or `enter`
  takes the suggestion and replaces exactly the token, `esc` closes the box and
  keeps the message
- `/attach <path>` sends a file with the message in one request; the path may
  contain spaces
- picking a file from `a` or a bare `/attach` does not send it: it is held until
  `enter`, so the sentence that explains the file is typed before it goes rather
  than after. the file goes with whatever is in the box, and by itself when the box
  is empty. `esc` drops it, and changing channel drops it with a notice, because a
  file sent to the wrong channel cannot be taken back
- several files ride on one message, up to discord's ten: picking another adds it
  to the set rather than replacing the first, a picked file is marked `✓` in the
  picker and counted in its title (`2 picked  C:\path`), picking it again takes it
  off, and the eleventh is refused with the reason rather than by discord
- a message that comes back refused keeps its words: they go back in the box and
  the cursor goes with them, so the next `enter` is the retry, and the notice leads
  with `message back in the box` before the reason. if the box already holds
  something newer, or the cursor has moved to another channel, the words are kept
  as that channel's draft and the notice says `message saved as a draft there`,
  because pushing them in front of newer words would lose those instead. an edit
  that is refused comes back the same way and brings the message it was changing
  with it, so the banner reads `editing this message` again and the next `enter`
  saves the edit rather than sending a new message
- a file send that comes back refused puts its files back under the box and the
  cursor with them, so the next `enter` is the retry. the notice leads with what
  became of them (`files back under the box - discord is holding this channel for
  3s`) because the status line is one line. a refusal that arrives after the
  channel changed drops them instead, with `files dropped, the channel changed`,
  since a file put under the wrong channel's box is worse than one to pick again
- the suggestion box is drawn above the composer, darker than the conversation it covers, with
  a title showing what has been typed after the trigger

## how a message body is drawn

Message text is markdown, parsed into styled runs before it reaches the frame:
`**bold**`, `*italic*` and `_italic_`, `__underline__`, `~~strike~~`, `` `code` ``,
fenced blocks, `>` quotes, `-` bullets and `#` headings. A marker only counts when
it can close, so "2 * 3" keeps its asterisk. Fenced code is never reflowed, keeps
its indentation, and gets a bar down the left and its own colour token (`code`).
Quotes get the same bar in the faint colour, bullets get a dot. URLs are pulled out
of the runs and drawn underlined in the link colour, with trailing punctuation left
outside the link.

A forum or media channel with nothing open draws its posts as tiles in the main pane:
a slab per post, the title wrapped inside it, the tags on the last row, and the selected
one lit. Tiles are at least 26 cells wide and share the row evenly, up to four across, 8
rows tall or 11 once they are 34 wide. The sidebar
still lists the posts one per line and the keys still walk that list, so the grid cannot
get out of step with what enter will open.

The rows are a title (two at most), then the picture the post's first message
carries, drawn from the same image cache a message's picture uses. The picture is asked
for one post at a time and only for the post under the cursor: the starter message is
fetched from the beginning of the thread, then its attachment. Until it lands the tile
says "loading the picture"; if it cannot be drawn it says "[picture]"; a post with no
picture shows the first of what it said.

Where the terminal takes pictures (sixel, kitty's way or iterm2's) every picture is real
pixels, and so are two small ones that are blocks and letters elsewhere: the face beside a
message, three cells by two and round, and an emoji somebody made, two cells in a line of
words. Everything is drawn in blocks first and swapped when the frame is done, cell for cell,
and only where nothing is over it: so a popup, a notice or a half scrolled page never has a
picture through it, and a popup dims the pictures behind it with the rest of the room. A big
picture is blocks while the page moves and sharp a tenth of a second after it stops.

A message's pictures draw under it. One picture takes the pane's width,
up to 48 cells; two to four share it in a row with a one cell gap, so a post of four
screenshots reads as four pictures rather than one. A picture that is shorter than its
neighbours leaves its columns empty instead of pulling the row left, and one that has
not arrived yet keeps its column with a placeholder naming the file, so nothing jumps
about while the rest are fetched. Only the selected message's pictures are fetched, one
at a time and in the order they were posted.

A fenced code block keeps its own spacing and gets a bar down its left edge, and its
words are coloured by the language the fence names: comments faint, strings in the ok
colour, numbers in the info colour, keywords bold accent. A fence with no language, or
a language janem does not know, is left in the plain code colour, because a wrong
guess is harder to read than no colour.

An image attachment is drawn under its message as coloured half blocks, two pixels
per cell, at most ten rows and never wider than the pane, keeping its aspect. When
the file cannot be read the line says so in words and the frame carries on. `o`
opens the first link on a message, or the picture when one has been fetched.

## what the interface never does

- it never guesses an id, a name or a permission; anything it does not have it
  asks the backend for and shows a loading state until it arrives
- it never renders a message it did not receive as an event
- it never blocks the loop on a network call
- it never shows a spinner where a skeleton would do, and never a skeleton where
  the data is already in the cache
