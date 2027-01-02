# keys

janem's keys are a file, not a table buried in the code. The list `?` draws comes
from the same file the client reads, so the help can never describe a key that does
nothing. Typing in it narrows the list, and the words beside each key are searched as
well as the key itself, so "deafen" finds `alt+m` without knowing it is `alt+m`.

## where the file is

`keymap.toml` sits beside `config.toml`: `%APPDATA%\janem\keymap.toml` on Windows,
`~/.config/janem/keymap.toml` everywhere else. janem writes it with every default
already in it the first time it starts, so there is something to edit instead of a
blank page and a trip to the docs. The settings screen (`,`) shows the path it
actually read, and says so in words if it could not read one.

## what a line means

One line per action, listing every key that fires it:

```toml
move_down = ["j", "down"]
```

A key is written the way you would say it: a character on its own, or `enter`,
`tab`, `esc`, `up`, `down`, `left`, `right`, `home`, `end`, `pageup`, `pagedown`,
`space`, `backspace`, `delete`, `insert`, `f1` to `f12`, with `ctrl+` or `alt+` in
front. Shift is folded into the character, the way the terminal reports it, so shift
and `a` is written `A` and shift and tab is `shift+tab`.

The rules, in the order you are likely to meet them:

- a line you delete keeps its default, so a file with one line in it is a valid file
- an empty list turns an action off: `help = []`
- a name that is not an action is a warning in settings, and the rest of the file loads
- a key that is not a key is a warning too, and only that key is dropped
- two actions on one key is a warning naming both, and the first one in the list wins
- broken toml falls back to the defaults with a warning, because a typo in a keymap
  should never be a wall between someone and their messages

Every warning lands on the settings screen with the name of the line it came from.
Nothing about a bad keymap is silent, and nothing about it stops janem starting.

## what can be changed and what cannot

The file holds the bindings that mean the same thing on every screen: moving,
panes, opening, the message actions, and the app keys. They are all in `?`, and the
ones you are likely to want are in the palette, both drawn from the file.

Keys that only mean something inside a text box or a filter stay fixed: `enter`
sends, `alt+enter` and `ctrl+j` insert a newline, `backspace` deletes, typing
filters a list, `enter` and `esc` pick and close in an overlay. Remapping those
would make typing mean something other than typing.

`ctrl+c` quits from anywhere, always. The file cannot take that away. It exists so
that there is never a state you cannot leave.

## reloading

The file is read when janem starts. After editing it, open settings (`,`) and pick
`reload keys`; the status line says whether it read cleanly or what was wrong. No
restart, no relaunch.

## the leader window

`space`, outside the composer, opens a short window of single letters. Each letter
runs an action, so the things used all day do not need a chord of their own. The
window lists every letter it answers to and, beside each one, the action's own key
for anyone who would rather press that. `esc` closes it, and `enter` runs the row
under the cursor, so it can be walked with the arrows instead.

The letters are a table at the end of the same file:

```toml
[leader_chords]
"g" = "switcher"
"i" = "inbox"
```

A letter names one action, and a name that does not exist is reported in settings
rather than silently doing nothing. The table in the file is the whole table: leaving
a letter out means the window does not offer it. The key that opens the window is
`leader` in the list below, so `space` is only the default.

## the bindings

| action | defaults | what it does |
| --- | --- | --- |
| `move_down` | `j`, `down` | one row down in the focused pane |
| `move_up` | `k`, `up` | one row up, pulling older messages when the top is reached |
| `pane_next` | `l`, `right`, `tab` | focus the next pane. `tab` goes round from the last to the first, the other two stop there and say so |
| `pane_prev` | `h`, `left`, `shift+tab` | focus the pane before, the same way |
| `channel_next` | `alt+down`, `ctrl+down` | the channel below, from any pane and with a message half written. shut categories and calls are passed over |
| `channel_prev` | `alt+up`, `ctrl+up` | the channel above |
| `next_unread` | `U`, `alt+n` | the next channel with something new, in any server. the ones that name you come first |
| `back` | `b`, `alt+left`, `ctrl+o` | the channel you were in before this one, and again to return |
| `looks` | `C` | pick a theme |
| `next_look` | `f2` | the next theme, straight away |
| `open` | `enter` | go into what is selected: a server, a channel ready to write in, the actions of a message, somebody's card. a call takes `enter` twice, because the others see you join |
| `open_selected` | `o` | open the row under the cursor in the server rail or the channel list |
| `react` | `r` | the reaction picker for the selected message |
| `thread_open` | `t` | read the thread hung off the selected message |
| `thread_new` | `M` | start a thread on the selected message |
| `message_reply` | `R` | reply to the selected message |
| `message_edit` | `e` | edit one of your own messages |
| `message_delete` | `d` | delete one of your own messages |
| `pins` | `P` | the pinned messages in this channel |
| `acknowledge` | `A` | mark this whole server read |
| `jump_unread` | `u` | go to the first message that arrived since you were last here, which is the line the divider sits above |
| `newest` | `end` | go to the newest message. the line under the list says how many are below you and names this key, so reading back through a channel is one key from the end |
| `fold` | `z` | fold the category the cursor is in shut, and open it again. a shut category keeps the mentions of what is inside it on its own row, and which ones are shut is written to the config so the list comes back the way you left it |
| `members_more` | `n` | load more members, with the member list focused |
| `compose` | `i` | focus the composer |
| `search` | `/` | search the channel you are in |
| `gifs` | `g` | the gif picker: type to search, arrows to walk, enter sends the one under the cursor |
| `voice` | `v` | join the voice channel under the cursor, and leave the one you are in |
| `preview-big` | `S` | make a watched screen share take most of the screen, and small again |
| `forum-filter` | `F` | narrow a forum's post list to one of its tags, one press per tag, and a press after the last tag shows every post again |
| `share-screen` | `s` | start sharing your screen into the call, and stop it again. outside a call the key says it needs one |
| `pane-wider` | `>` | make the list the cursor is in wider: the channel list, or the member list when the cursor is there. the same thing dragging the channel list's edge does |
| `pane-narrower` | `<` | make that list narrower |
| `attach` | `a` | open the file picker. the files it picks are held under the composer rather than sent on the spot, so a line can go with them: a picked file is marked in the list and counted in its title, picking it again takes it off, `enter` sends the files with the line or alone on an empty box, `esc` drops them. one message carries ten files, because discord refuses the eleventh. the same list `/attach` opens, for anyone who would rather press a key than remember a command |
| `noise filter` | `f` | turn the room filter on or off in a call. the line under the people in the channel list says which it is, and flips as you press it |
| `camera` | `c` | start sending your camera into the call, and stop it again. the same stream a screen share uses, so a build without the camera feature says so instead of sending a black picture |

tab has one meaning that changes with what the composer is doing: it accepts an
autocomplete, and while a forum post is being written it walks that forum's tags, adding
the next one each press and clearing them once all are on, so a tag is never stuck on a
post with no way to take it off.
| `switcher` | `ctrl+p` | go anywhere. it opens on where you were last and what is waiting, then what is here, and typing looks through every channel, person and server. words in any order: `general loadout` is general in loadout. it works while a message is being written |
| `palette` | `ctrl+k` | every command, with its key |
| `threads` | `T` | every active thread in this server, unread first, then the one that moved last, each row saying which channel it hangs off and whether it is unread. `t` opens the thread a message is in, this lists every thread there is, so the two sit on the same key the way `g` and `G` do. picking one opens it and puts the rail on the channel it hangs off. `tab` in the list asks the other question: the server, or only the channel the rail is on, with the title saying which and the typed filter kept. on the dm list there are no threads and never will be, so the key says where they live instead of opening a box that can only be empty |
| `inbox` | `ctrl+i` | mentions and unreads. `tab` in the list asks the other question: everywhere, or only the server the rail is on, with the title saying which and the rows carrying their server |
| `settings` | `,`, `ctrl+n` | settings, including this file's path |
| `help` | `?` | this list, drawn from the file |
| `redraw` | `ctrl+l` | draw the whole screen again, for when another program has written over the terminal and the frame is left in pieces. everything on screen is forgotten and drawn from the state, so nothing is lost by it |
| `leader` | `space` | open the leader window, a short list of single letters |
| `stickers` | `G` | the sticker picker: this server's stickers, then discord's packs |
| `push_to_talk` | `ctrl+t` | hold to talk in a call; one press toggles where the terminal cannot report a release |
| `dismiss` | `esc` | close the overlay, then the thread, then a forum's post list, then the notice, and only then move the keys back a pane |
| `quit` | `q` | quit |
| `half_page_down` | `ctrl+d`, `pagedown` | half a page down the conversation, stopping inside a message too tall for the window. in a list or a popup it moves the cursor |
| `half_page_up` | `ctrl+u`, `pageup` | half a page up the same way, pulling older messages at the top. the page keys also work while a draft is being written |
| `open_in_editor` | `ctrl+e` | write the message in `$VISUAL` or `$EDITOR`. saving and closing puts it in the box and does not send it |
| `paste_clipboard` | `ctrl+v` | put the clipboard's text in the box, or on the line of the popup that is open. a copied file or picture goes on the message instead, and so does a file dropped on the terminal. it never sends |
| `pin_emoji` | `ctrl+f` | in the emoji picker, keep the emoji under the cursor at the top, or let it go. pins are kept in the config's ui table as `pinned_emoji` |
| `viewer_copy_url` | `y` | in the picture viewer, copy the link to the file |
| `viewer_save` | `s` | in the viewer, save the file. a name already taken gets a number |
| `viewer_play` | `p`, `enter` | in the viewer, play the file or open it outside janem |
| `zoom_in` | `+`, `=` | in the viewer, look closer |
| `zoom_out` | `-` | in the viewer, step back |
| `zoom_toggle` | `z` | in the viewer, the whole picture or a close look |

The viewer's keys and `pin_emoji` only fire there, so they can share a key with something
in the panes: `s` shares a screen in a call and saves a file in the viewer.

## the composer, which is not in the file

The composer's keys are fixed on purpose, and they are the ones a terminal user
already has in their fingers: `enter` sends, `alt+enter` or `ctrl+j` inserts a new
line, `left` and `right` move the cursor a character and `home` and `end` go to
either end of the line, `backspace` deletes behind the cursor and `delete` deletes
under it, `up` and `down` walk the autocomplete while it is open and otherwise move the
cursor a line through a draft, `up` in an empty box puts your last message in the
channel back in the box to edit it, `@`, `#`,
`:` and a leading `/` open autocomplete, `tab` accepts a suggestion, `esc` closes the
suggestion, then lets go of a reply or of held files, and then leaves the composer.

the box stays open after a message is sent, so a conversation is typing and `enter`.
`tab` and `shift+tab` leave it for the next pane or the one before, and what was typed
waits there. the keys that go somewhere (`ctrl+p`, `ctrl+k`, `ctrl+i`, `alt+up`,
`alt+down`, `alt+left`, `alt+n`) work from inside it.

the cursor is drawn as a reversed cell, so where the next letter lands is visible
rather than guessed at, and a line longer than the box wraps inside it instead of
running off the edge.

a line that starts with `/` is a slash command: the channel's commands are suggested
as the name is typed, and `enter` sends it to discord as an interaction with the
words after the name as its arguments. `/attach` is janem's own and stays here: with a path it sends that file, and on its own it opens a file list you can walk and filter.

## the mouse

a press on a channel goes into it with the box ready, a press on the box starts writing,
and a press on somebody opens their card. a call takes two presses. the wheel looks up and
down the list it is over and leaves the cursor, the channel and the box as they were; the
next arrow key brings the list back to the cursor.

## why a file and not a settings screen

Both, eventually. The file is what makes every binding changeable today, and it is
also what makes the settings screen possible later: a screen that edits a file is a
screen that can be trusted, because the truth is visible when the screen is closed.
Until then the settings screen shows the path, the problems, and the reload.
