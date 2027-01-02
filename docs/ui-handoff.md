# The handoff: how to rewrite the interface without reading the codebase

This is the document to read first. It is written for someone with the repository, no memory of
the night it was built, and a mandate to redo every screen. It says where to start, what each
screen is for, what it may call, what states it has, and which files are yours.

**What this is, and what it is not.** Written against `work/agent-ui` at `94f07b6` on 2 January
2027. Nothing in this tree has been compiled since the last build on 30 December, so every sentence
here is a reading of the source, not a measurement of a running program. Every file, symbol and line
count it names was checked against this tree on that date, by looking, not from memory. Anything
that is a plan rather than a state is marked as one. If a name here is not in the tree you were
given, the tree moved and this document did not: trust the tree.

`docs/backend-notes.md` holds the backend measurements; `docs/ui-pending-rework.md` holds the long,
itemised list of UI work already found and what each one needs.

Not checked on that date, and said here rather than left to look checked: the gate's test counts
(they need a run, and the tree had not been built since 30 December when this was written), the last
line of the range given for `shape` in `ui/popup.rs`, and whether the number of `OverlayKind`
variants named below is still the number of variants in the enum. Everything else in this document
was looked at.

## Five minutes: what this is

A Discord client that lives in a terminal. One process, two halves:

- `crates/janem-discord` is the backend: the gateway socket, the cache, the REST calls, the store
  on disk, voice. It owns every fact about Discord. It does not know a screen exists.
- `crates/janem-tui` is everything you are allowed to change: view state, key handling, and
  drawing. It never opens a socket and never holds a second copy of Discord state.

The window is four panes that touch: servers, channels, conversation, people (`ui/grid.rs`). The
look is glazed tile on the terminal's own background: only a panel is ever filled, and paper is
the only light thing on screen. Three colours have one job each: a person is a plate in their own
colour, cobalt is a popup, saffron is the row your keys are on.

## The three layers, and the one file that knows both

```
janem-discord cache  ->  adapter.rs  ->  Snapshot  ->  ui/*.rs  ->  frame
                            ^                             |
                            |                             v
                          run.rs  <-  handle_key  <-  keys, mouse
```

1. **`adapter.rs`** (1,310 lines) turns backend state into the rows the interface draws. Its own
   module doc says it is the only place that knows both sides, and that formatting lives there
   rather than in the draw code. If a screen needs a string that Discord's shape does not already
   give it, the change goes here, not in `ui/`.
2. **`app.rs`** (7,861 lines) is view state: which pane has focus, which row is selected, what is
   in the composer, which overlay is up. It reads a `Snapshot` and holds nothing the backend owns.
3. **`ui.rs` and `ui/*`** draw. `ui::draw(frame: &mut Frame, app: &App)` at `ui.rs:100` is the
   single entry point for a frame. Nothing under `ui/` talks to the network, holds a lock, or
   formats anything the backend already did.
4. **`run.rs`** (22,031 lines) is the loop: raw mode, keys in, frames out. `handle_key(app: &mut
   App, key: KeyEvent) -> Action` at `run.rs:1614` is a pure function, so every binding is
   testable without a terminal. The loop is the only thing that acts on an `Action`.

**What a screen may call:** `App` and its getters, `Snapshot` rows, `theme` tokens by name,
`paint` for slabs and lists, `ui::text` for measuring and wrapping, `icons` for glyphs. Nothing
else.

**What a screen may not do:** call `janem_discord`, format a timestamp or a name, keep its own
copy of anything Discord said, or change state behind `handle_key`'s back. A key handler returns
an `Action`; the loop performs it.

**What crosses the seam:** `janem_discord::Chore` (something to ask for, `chore.rs:9`),
`ClientEvent` (an answer, `client.rs:969`), and `Command` (`client.rs:68`) for what the client
sends on. If you find yourself wanting a new field on `Snapshot`, the change is `adapter.rs` plus
`app.rs`, and it is still yours to make; if you want a new REST call, it is the backend's.

## Where everything is

Drawing, in the order you will meet it:

| file | lines | what it is |
| --- | --- | --- |
| `ui.rs` | 3,235 | the frame: panes, focus, what is over what, and `draw` |
| `ui/grid.rs` | 236 | the four columns at every width, and what a narrow window loses first |
| `ui/side.rs` | 1,290 | the servers, the channels or a forum's posts, and the people |
| `ui/talk.rs` | 1,775 | the conversation: header, what was said, who is typing, notices |
| `ui/write.rs` | 512 | the box you type in and the suggestions above it |
| `ui/status.rs` | 211 | the bottom line: connection, what the call is doing, the keys now |
| `ui/head.rs` | 107 | the line over the four panes |
| `ui/forum.rs` | 196 | a forum with nothing open: its posts as tiles |
| `ui/popup.rs` | 1,260 | every drawer and every card: the one file all overlays draw through |
| `ui/login.rs` | 801 | the first screen, and the three ways in |

Support, which you will use rather than change:

| file | lines | what it is |
| --- | --- | --- |
| `theme.rs` | 582 | colours by token name, and the TOML file that restyles them |
| `paint.rs` | 679 | colour arithmetic, slabs, lists. A field is a slab with half-cell edges |
| `ui/text.rs` | 184 | measuring, cutting, wrapping. Cells, not letters |
| `icons.rs` | 129 | every glyph, so a fontless terminal swaps one struct |
| `motion.rs` | 272 | a number between two states by name; off until the loop turns it on |
| `sharp.rs` | 1,005 | real pixels (sixel/kitty/iterm2) for pictures, after the frame |
| `scenery/` | 2,701 | what moves behind the window, painted last |

State and plumbing:

| file | lines | what it is |
| --- | --- | --- |
| `app.rs` | 7,861 | `Snapshot` (616), `Screen` (916), `OverlayKind` (1538), `Regions` (1751), `App` (2587) |
| `adapter.rs` | 1,310 | backend state to rows. The only file that knows both sides |
| `keymap.rs` | 1,931 | every binding, by name, so the keymap screen and the help are one table |
| `run.rs` | 22,031 | the loop, `handle_key`, and the tests for both |
| `notify.rs`, `clipboard.rs`, `outside.rs`, `backdrop.rs`, `plain.rs`, `emoji.rs`, `syntax.rs` | small | the machine outside the terminal: popups, clipboard, an editor, the paper, names, emoji, code colour |

## The state model

- **`Snapshot`** (`app.rs:616`) is the read model. Everything the interface draws comes from it.
  If a screen needs something and the snapshot does not carry it, the answer is `adapter.rs`.
- **`App`** (`app.rs:2587`) is what the interface owns: focus, selection, the composer, the
  overlay, the scroll, the regions of the last frame.
- **`Screen`** (`app.rs:916`) is `Login(SignIn)` or `Main`. Two screens, and login is the only
  modal one.
- **`OverlayKind`** (`app.rs:1538`) is every popup, and there are 36 of them: `Palette`,
  `Switcher`, `Threads`, `Links`, `Actions`, `RowActions`, `Answers`, `Reactions`, `Onboarding`,
  `Poll`, `Profile`, `Settings`, `Pins`, `Inbox`, `Search`, `Keymap`, `Gifs`, `Stickers`,
  `Leader`, `Looks`, `Theme`, `Colours`, `Accounts`, `Choice`, `Prompt`, `Confirm`, `People`,
  `Files`, `ThreadEdit`, `Downloads`, `Debug`, `Viewer`, `Folders`, `MoveToFolder`, `Streams`,
  `CallAudio`. One is up at a time. Everything that is a list to look through is a **drawer** on
  the status line; the two things that are about something on screen are **cards** beside it.
- **`Regions`** (`app.rs:1751`) is where the last frame put things: the four panes, the composer,
  and the small hit targets (a thread count, the theme's name, the notice card). Mouse handling
  reads it; that is why a click lands on what the person saw.

## Screen by screen

Each of these is "what it is for, what it may call, what states it has, which file".

**The server rail and the channel list** (`ui/side.rs`). What places exist and what is new in
them. States: selected, unread, mentioned, muted, category, thread, voice. A server's row shows
its initials when the window is narrow; the rail is the first thing to shrink and the last to go.
May call: snapshot guilds/channels/read state. May not: decide what is unread, which the backend
already decided.

**The conversation** (`ui/talk.rs`). What was said, who said it, what janem has to say. States:
normal, grouped under one author, edited, deleted, replied-to, pinned, a card or an embed, a
picture, a poll, a thread starter, a system line ("so-and-so joined"). May call: snapshot messages
and formatting from the adapter. May not: sort messages, or decide which ones are unread.

**The composer** (`ui/write.rs`). What is being typed, as the next line of the conversation.
States: empty, typing, multiline, replying, editing, with a suggestion list over it, with an emoji
or mention completing, disabled where the person may not speak. May call: `App`'s draft, the
keymap for what Enter does here.

**The status line** (`ui/status.rs`). The one line that says whether this is connected, what the
call is doing, and which keys mean something right now. States: connected/reconnecting/offline,
in a call with mute/deaf state, and the key hints, which change with focus. It is the narrowest
thing in the client and it is drawn at widths the screen gate never lets a real window reach, so
it is written to saturate rather than to fit.

**The head** (`ui/head.rs`). What this is, which build, and the two things worth saying above
everything: a newer version, and that the account is deafened.

**The four columns** (`ui/grid.rs`). Four columns that touch. A narrow window loses one thing at a
time and always in the same order: the people go, then the servers shrink to initials, then the
servers go. **The screen gate** (`ui.rs:112-120`) refuses to draw the interface at all below 24x9
on the main screen and says "needs at least 24x9" instead. That floor is why a card narrower than
four columns is a unit test rather than a screen.

**Overlays** (`ui/popup.rs`). One file, two shapes. A drawer stands on the status line where the
composer was and is filtered by the line that was the composer; it leaves the index alone. A card
opens beside the thing it is about: what acts on a message opens under that message, a person's
card beside their name. The width decision is `shape` at `popup.rs:70-90`, and it floors nothing:
a card is as wide as its pane when the pane is narrow, and every width after that is a subtraction
from the one before it.

**The login screen** (`ui/login.rs`). The name in five glazed tiles, one sentence, three ways in,
and a dot on the j that hops while something is waited for. States: each `sign_in::Step`, a QR
code, an MFA challenge, an error, and the retry. This is the one screen that reads
`janem_discord::sign_in` directly rather than a snapshot, because it is the one screen that runs
before there is a session.

## Keys

`keymap.rs` is one table, by name, and the keymap screen, the help and the palette all read it, so
a binding is described in one place. `handle_key` (`run.rs:1614`) is pure: it takes the app and a
key and returns an `Action`. If you add a binding, add it there and test it there; the loop needs
no change.

## Tests, and the gate

Conventions that already exist, and that new screens should follow:

- A **frame test** builds an `App`, draws into a `ratatui::Buffer`, and asserts on cells. Examples
  in `ui/status.rs` (`the_foot_line_draws_in_a_narrow_window`), `ui/popup.rs`
  (`a_picture_card_narrower_than_its_own_edges_draws`,
  `a_popup_in_a_narrow_window_draws_and_does_not_fall_over`), `ui.rs` for the frame as a whole.
- A **key test** calls `handle_key` and asserts on the `Action` and on `App`, never on a terminal.
- A **state test** applies gateway events to the backend cache and asserts what the adapter made of
  them; those live in `crates/janem-discord`, not here.
- Tests live in `#[cfg(test)] mod tests` at the bottom of the file they test. A test that passes
  on the old code is theatre: write it so it fails before the fix.

The gate, at `0959d01`:

```
cargo test -p janem-tui                     863 passed, 1 failed, 0 ignored
cargo test -p janem-discord                 366 in the library + 2 in tests/has_image.rs, 1 ignored
cargo test -p janem-discord --features dave 385 in the library + 2 in tests/has_image.rs, 1 ignored
```

The two discord numbers were read at `e5a8c2d`; the tui one was read at `0959d01`, and nothing that
landed between them touched a tui file.

One test is red on purpose and it is not yours to make green by editing it: see the open question
below.

## What is not yours

`crates/janem-discord` is the backend: gateway, cache, REST, store, voice, sign-in. A UI change
does not touch it. If a screen needs a fact it does not have, the change is `adapter.rs` and
`app.rs`; if it needs something fetched or sent, that is a `Chore`, and the backend owns it.

Inside `janem-tui`, three files are shared rather than screen-owned: `run.rs` (the loop and the
key handling), `adapter.rs` (the seam), and `sharp.rs`/`scenery/` (how pictures and the background
are painted). Change them deliberately, and expect their tests to be about the mechanism rather
than the look.

## The open question, named as open

`run::tests::a_list_opened_from_the_settings_is_drawn_over_them` is red at `0959d01` and has been
for the whole of this lineage. It is not a bug report and it is not a settled decision: it is the
question of what a list opened from the settings should do to the form it came from.

`ui.rs:172-182` keeps a form under a list only when the form is a Profile card. The settings are a
drawer, so a list opened from them takes the screen, and `back_to` returns the form on dismiss.
Two ways out are written in `docs/ui-pending-rework.md` at the end: keep the form on screen under
the list (which means solving the double-outline problem the comment names), or say plainly that a
list from the settings replaces the form and change that test and the one sentence in that
document to match. Either is a decision for the UI owner. Until it is made, the test stays red and
stays unedited: it is the only thing holding the question open.

## Where the long documents are

- `docs/ui-pending-rework.md` - every UI finding, item by item, with line numbers and a fix shape.
  Read the item you are about to touch; do not read the file end to end.
- `docs/backend-notes.md` - the gate's numbers and how they were counted, the window order, and
  the backend findings. Its gate section is the record of what each run printed.
- `crates/janem-discord/tests/pending/README.md` - what is parked and what would unblock it. It is
  empty of drafts now; the README records where each of the four went.
- `docs/with-an-account.md` - what the gate can and cannot prove without a Discord account, and the
  ordered first session for somebody who can sign in. Read it before the first real run.


## The scenery needs a font most terminals do not have

A constraint the next person to touch this has to know before, not after.

The scenery is not drawn with box-drawing characters. `scenery/canvas.rs:450` builds it
from `char::from_u32(0x1cd00 + bits)`, and a few cells come from the block beside it
(`canvas.rs:431-438` use U+1CEA8, U+1CEAB, U+1FB82, U+1FB85, U+1CEA3, U+1CEA0). That is
two Unicode blocks:

- **U+1CD00 to U+1CEFF** - Symbols for Legacy Computing Supplement, added in Unicode 16.
- **U+1FB00 to U+1FBFF** - Symbols for Legacy Computing, added in Unicode 13.

Most terminal fonts do not have either block, and Windows Terminal's default fonts
(Cascadia Mono, Cascadia Code, Consolas) do not. Where the font is missing a glyph the
terminal draws a box, so the scenery becomes a field of outlined squares.

The numbers, measured rather than guessed, from a 140x40 frame: 163 distinct characters,
89 of which DejaVu Sans Mono can draw and **74 of which it cannot** - all of them the
scenery. A frame holds 388 scenery cells at 140x40 and 624 at 180x50, so this is not a
detail at the edge of the picture.

The only font found that covers them is **GNU Unifont 16.0.04**, upper-plane build
(`unifont_upper-16.0.04.otf`, 5.9 MB), which is what the demo pictures were drawn with.
Coverage was checked by reading each font's character table rather than by trusting names
or docs: a codepoint is drawn by the first font whose table has it.

Two ways out, and the choice is the interface owner's:

1. **Ship a font with that block.** Bundle or download the Unifont upper plane, and have
   janem either set it for its own window or tell the person to install it. Costs 5.9 MB
   and a first-run step; gives the scenery as designed, everywhere.
2. **Fall back to a lower-plane scenery.** Draw the same scene from characters every
   terminal font has - the block elements at U+2580 to U+259F and box drawing at U+2500 to
   U+257F are in every monospace font, which is what `paint` already relies on elsewhere.
   Costs a second canvas and a way to know which one to use; needs no download and no
   first-run step, and looks coarser.

There is a third that is not really one: leave it and let the boxes be. That is what a
person sees today in a default Windows Terminal, so it is worth knowing that is the
current answer rather than a hypothetical.
