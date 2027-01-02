# UI pending rework: what was added since f944e65

## what the gate runs, and what it does not

`cargo test -p janem-discord` was 354 tests when it was last run. Counted in the source at
`fd936a9`, the crate has 479 test attributes, 3 of them `#[ignore]`d; some sit behind the `audio`
and `video` features, which is why a default-feature run reports fewer. Nothing has been run since
30 December, so 354 is a memory of the last run and 479 is a count of this tree. The workspace is **1,247**: `janem-tui/src/run.rs` alone
holds 496 of them, `ui.rs` 117, `app.rs` 26, and the rest are spread across the other files. So the
gate the 4am window was going to run covers the backend and none of the interface.

That matters tonight in particular: two of the tests written today are in the interface crate - the
clamp on the overlay highlight (`app.rs`, `a_list_that_shrinks_under_a_typed_filter_keeps_the_cursor_on_a_row`)
and the dropped edit (`run.rs`, `an_edit_that_is_dropped_says_so`) - so a green `-p janem-discord`
says nothing about either of them. **The window should run the whole workspace** (`cargo test
--workspace`), or at least `-p janem-discord -p janem-tui`.

Three tests are `#[ignore]`d and each says why: `qr_login.rs:375` talks to discord, and
`voice/capture.rs:221` and `voice/share.rs:269` read the real screen and are run by hand on the
machine that has one. The "1 ignored" in the backend count is the qr one.

## everything found on 1 January, in the order a person would notice it

The sections below are in the order the findings came; this is the same set ordered by what somebody
using the app would hit first. Each line says what it looks like, where it is, and whether it is
already fixed on this branch.

1. **A file that came in half is kept as if it were whole** - a picture drawn in half, or a file
   somebody asked to keep that is quietly not what was sent. `FetchAttachment` in `client.rs` wrote
   what came straight to the finished name and decided a file was there by its size. **Fixed**
   (438a5b4): what comes is written to `<name>.part` and renamed into place.
2. **Leaving a channel throws away a half-typed edit without a word** - the correction is gone and
   nothing said so, where the files picked for that channel do get a notice. `stash_draft` in
   `app.rs`. **Fixed** (c0e458a): it says which of the two was dropped.
3. **The highlight can point past the end of a list** - a list rebuilt under a typed filter leaves
   no row highlighted and the press doing nothing. `selected` is read through `filtered()` but was
   clamped against `items` in four places in `run.rs`. **Fixed** (9e78d27): `Overlay::clamp_selection`.
4. **A vote or a sticker never answers its nonce** - anything waiting on it waits for ever.
   `handle_command` in `client.rs`. **Fixed** (e25f91e).
5. **A call keeps ringing in a channel that is gone** - a server left, or a channel deleted while
   janem was shut. `leave` and `drop_gone` in `state.rs` removed a subset of what a channel holds.
   **Fixed** (3f44077): both call `lose` per channel.
6. **A volume set for somebody is forgotten when they blip** - they come back at 100% and unmuted in
   the middle of a call they had been turned down in. `Callers::left` in `voice.rs`. **Fixed**
   (7eceeec): the stream goes, the setting stays until the call ends.
7. **A big server's member list changes and the screen is never told** - `PASSIVE_UPDATE_V1`/`V2`
   reached the cache and nothing else. `apply_dispatch` in `client.rs`. **Fixed** (9e1c885).
8. **The session goes stale** - slash-command completion and running one keep the session from
   sign-in after discord replaces it. `state.rs`. **Fixed** (ee3b030).
9. **A nickname that is an action makes the name row do it** - your own card's first row is your
   name, and `pick_profile` (`run.rs:6899`) decides by label, "sign out" first (`run.rs:6903`). A
   nickname of "sign out" signs you out; "dm" opens a direct message. The people list has the same
   shape (`run.rs:7065`, where a member called "start the group dm" starts one). **Open, and the
   fix is not the one written here before**: `description` (`app.rs:1498`) is the row's second line
   as drawn ("bio and servers", "to report or link", the nickname it would replace), so it cannot
   carry a stable token without changing the card. The card builder already knows the rule - the
   "now" rows (`app.rs:1199-1204`) keep `label: "now"` and put the person's words in `description`,
   with the comment "never the row's own words, because what a row does goes by those". The name
   row (`app.rs:1181-1189`) is the one row that cannot obey it, because a card whose first row does
   not say the name is not a card. So `pick_profile` has to know which row it was handed: the
   people list already does exactly that with `std::ptr::eq` against `overlay.items`
   (`run.rs:7078-7079`), and the same identity test works here - find the first row whose label is
   `member.name`, compare it by pointer with the picked item, and answer `Action::None` when it is
   that row. Two traps when it is written: the existing tests clone the row before calling
   `pick_profile` (`run.rs:21948-21955`), so a pointer test needs the row borrowed out of the
   overlay rather than cloned; and "no server open" is inserted at row 0 (`app.rs:1345`), so the
   name is not always the first row.

   **Correction, 2 January: the pointer test cannot work, and this is the fix that can.** The row
   that is picked is cloned before the overlay closes - `run.rs:3113-3116` takes
   `filtered().get(selected).map(|item| (*item).clone())` and only then calls `close_overlay()` -
   so by the time `pick_profile` runs there is no pointer into `overlay.items` left to compare
   against, in the tests or on the real path. The identity is gone; the *index* is not. So: take
   `overlay.selected` alongside the clone (the same `overlay.filtered().get(...)` call already has
   it), pass it into `pick_profile`, find the name row as the first row whose label is
   `member.name`, and answer `Action::None` when the picked index is that row. The people list's
   `std::ptr::eq` (`run.rs:7091-7092`) works because it never closes the overlay before it looks;
   this one does, which is why the two are not the same shape. Two things to keep: the name row is
   the *first* row with that label, so "no server open" at row 0 is harmless; and the tests at
   `run.rs:21977-21982` may keep cloning, because an index survives a clone.
10. **The message actions list offers what the account cannot use** - "edit" and "delete" on somebody
    else's message are refused by discord after the press, and a pin row the account may not use
    disappears instead of explaining itself, where the row list keeps such a row faint with its
    reason. `action_items` (`app.rs:2169`, `retain` at `app.rs:2205`). **Open, and it is three
    places rather than one.** The faint rows come from `dim_chores` (`app.rs:2635`), filled by
    `menu_rows` (`run.rs:7868`) and drawn by `popup.rs:1021-1022` - and that drawing is guarded by
    `overlay.kind == OverlayKind::RowActions`, so an `Actions` list cannot go faint even with the
    reasons filled in. So: `action_items` keeps the pin row and gives every refused row a reason
    ("only a moderator can pin here", "not yours to edit") instead of `retain`ing it away; the
    builder at `app.rs:5418` fills `dim_chores` from those reasons the way `app.rs:5443` does for
    the row list; and `popup.rs:1021` stops being about `RowActions` alone. Two of the three are
    drawing, so the change is Opus's - the reason strings are the only part that is words.
11. **A channel trimmed of its oldest messages leaves no marker above them** - scrolling up ends at
    the top of what is held and the load-older key does nothing, because a gap is anchored to a row
    on screen and this hole is above every row. `trim` (`state.rs:389`) and `keep_message`
    (`state.rs:1884`). **Half done in 28fdc9f**: the cache now knows. `Cache::more_above(channel)`
    (`state.rs:2320`) is true when something went off the front to make room, set in `trim` and in
    `make_room`'s else branch, and false again once an empty `Page::Before` shows there is nothing
    above after all. What is left is the reader's half and it is Opus's: when `more_above` is true
    the top of the pane needs a row saying the older messages are not loaded, and the load-older key
    should ask for a page before the oldest held even when no gap is on screen. Two tests state the
    cache half - `a_channel_that_lost_its_top_says_there_is_more_above` and
    `asking_above_the_oldest_and_finding_nothing_is_the_beginning`. **The disk half is in too**
    (a6f0010): `Store::begins_here(channel)` (`store.rs:223`) is false when the file was cut back
    to its newest end, and the row on screen answers for both - if either the cache or the store
    says the top is gone, it is gone, and the marker goes above the oldest row.
    Two facts that make the rest concrete. `Snapshot` already carries `gaps` for the channel
    (filled at `adapter.rs:354` from `cache.gaps`), so the marker has a home: the top flag goes
    beside it. And `Store::begins_here` **cannot** be called from `adapter::snapshot`, because the
    store lives in the client and the adapter is handed only the cache - so the disk half has to
    arrive some other way, either on the `HistoryPage` event or as a cache field the client sets
    when it reads the store. That is a decision for the window, not for a blind edit.
12. **A bulk delete says one message and means many** - a mod purging a hundred leaves ninety-nine
    rows on screen until the channel is asked for again. `MESSAGE_DELETE_BULK` in `client.rs`.
    **Fixed in 7f16e09**: a new `ClientEvent::MessagesDeleted { channel_id, message_ids }` carries
    every id, the bulk arm collects them all (and says nothing at all when the list is empty),
    and the interface handles it beside `MessageDeleted` (`run.rs:767`). One event, not one per
    id: the dispatcher answers with one event and changing that for this case would rewrite
    every arm of the match. Two tests: `a_purge_says_every_message_it_took`, and the on-disk
    test now waits for both ids instead of the first.
13. **A card field takes a control chord as a letter** - ctrl+A puts an "a" in the bio, ctrl+Z a "z",
    and there is no word-wise editing. `run.rs:1605` against the composer's `run.rs:1916`. **Fixed in
    6a4a7aa**: the field's letter arm now refuses `CONTROL | ALT`, which is the expression the rest of
    the file already uses (`run.rs:1699`). Not "modifiers empty" as written here before: shift has to
    keep working, or a capital and a shifted mark cannot be typed at all. Test
    `a_control_chord_does_not_put_its_letter_in_a_card_field` holds three chords out and types "aB".
    Word-wise editing is still not there - that is a feature rather than a fault, and it is the
    composer's and the field's together, so it belongs with whoever owns the box.
14. **The loop drains the backend before it reads a key, with no bound** - a reconnect replaying a
    backlog delays key handling until the queue is empty. `pump` (`run.rs:155`) called at
    `run.rs:9326`. **Fixed in a5c4e4c**: `pump` takes at most `Live::A_TURN` (256, `run.rs:82`) per
    turn and leaves the rest in the channel, where the next turn comes back for it - at a frame
    every 16ms that is still sixteen thousand events a second, so no real burst is held up, and a
    replay of ten thousand no longer locks the keys out for its duration. Test
    `a_burst_is_taken_a_turn_at_a_time`: a burst of `A_TURN + 5` gives 256 on the first pump and all
    of them on the second, so nothing is dropped.
15. **`granted` folds every channel's permissions on every role change** - the one place a big
    server could stutter the interface. `state.rs:1428`, `look` at `state.rs:1495`. **Open, shape
    only** - skip a role this account does not hold.

    **Line numbers corrected and the shape made concrete, 2 January.** The dispatch arm is
    `state.rs:1033-1038`, and the call is `self.look(guild, None)` at 1038; `look` is 1533-1560,
    `granted` is 1466, `apply_role` is 2047 and `apply_role_delete` is 2059. The 1428 and 1495
    above were stale. What `look` costs with `only = None`: one `granted` per channel of the
    server, and each of those folds every role of the server with a scan of the account's own
    roles inside it - channels times roles times own roles, under the write lock, on the socket
    thread, for a role event that may not concern this account at all.

    The shape to write, in the dispatch arm: have `apply_role` and `apply_role_delete` answer
    whether the change can move what this account may see, and call `look` only when it can. That
    is true when the role is one the account holds - its id in `own.roles`, or the everyone role,
    which carries the server's own id - **and** its permission bits differ from the ones that were
    there. A role the account does not hold cannot change `granted`, and a held role whose bits
    are unchanged cannot either. Two tests already guard the behaviour and must keep passing
    untouched: `a_role_that_changes_opens_and_closes_channels` (4111) and
    `the_channels_a_role_closes_are_the_ones_listed_as_closed` (4122). It is still a
    write-with-a-build item: getting the held-role test wrong hides or shows a channel, which is
    the one fault here that a green build would not catch.
16. **A new `ClientEvent` variant compiles without deciding what it does** - the pump ends
    `_ => self.dirty = true` (`run.rs:779`). A note rather than a defect.

## small backend things, for the first window after 4am

found reading `state.rs` on 1 January, all in `crates/janem-discord/src/state.rs`.

**status, 1 January evening: three of the four are written and pushed, and none of it is built.**
the channel that goes is `3f44077`; the session and the big server's member list are both in
`ee3b030`, one commit by accident (the second commit had nothing left to take). that is three new
tests and one existing test extended, so the batch the next window runs should be **349 passed, 0
failed, 1 ignored**. the fourth, `granted`, is still only a shape: it is the one that could leave a
channel wrongly visible or wrongly hidden, so it should be written with a build to hand rather than
blind. the four bullets below are as they were.

- **a call in a channel that is gone.** `leave` (`state.rs:2151`) and `drop_gone` (`state.rs:1309`)
  should call `lose` (`state.rs:1076`) per channel instead of removing a subset by hand, so `calls`
  and `ended` go with the channel. today `rings` (`state.rs:2342`) answers from `calls` without
  checking the channel still exists, so a call in a channel of a server that was left keeps
  ringing. proves it: `a_server_that_is_left_takes_everything_about_it` (`state.rs:3705`) gains one
  line - `!cache.rings(channel)` - and a new test does the same for a channel that `drop_gone`
  removes.
- **the session goes stale.** `apply_ready` takes `session_id` (`state.rs:1108`) and nothing writes
  it again, so slash-command completion and running one (`client.rs:1813`, `client.rs:1837`) keep
  the session from sign-in. add `SESSIONS_REPLACE` to the dispatcher and write it. proves it: one
  test - after a `SESSIONS_REPLACE`, `cache.session()` is the one it named.
- **the member list of a big server.** `PASSIVE_UPDATE_V1`/`V2` are not handled (`_ => {}` at
  `state.rs:1070`), and they are what a big server sends instead of `GUILD_MEMBER_LIST_UPDATE`. fold
  their ops the way `apply_member_list` (`state.rs:1667`) already does. proves it: a passive update
  with a sync puts the people in the list exactly as a `GUILD_MEMBER_LIST_UPDATE` chunk does.
- **`granted` costs the whole server.** a role event calls `look(guild, None)` (`state.rs:1495`),
  which folds roles and overwrites for every channel (`state.rs:1428`), under the write lock, on the
  socket thread. skip it when the role that changed is not one this account holds and its
  permissions did not change. proves it: only that the hidden set is unchanged after such a role
  change - the saving itself needs instrumentation nobody has, so that test is a guard, not a proof.
- **a bulk delete says one message and means many.** `MESSAGE_DELETE_BULK` in `client.rs`'s
  `apply_dispatch` reads `ids[0]` and sends one `MessageDeleted`, so a mod purging a hundred
  messages leaves ninety-nine rows on screen until the channel is asked for again. the cache drops
  them all (`apply_delete_bulk`); only the interface is told about one. proves it: a new event
  carrying the ids and an arm for it in `run.rs`, so it is a build-window change, not a blind one.
  the fifth item, and the only one here that touches the interface.
- **two commands answered only when they failed.** `VotePoll` and `SendSticker` in `handle_command`
  sent nothing on success, so a caller that waited on their nonce waited for ever - nothing does
  today, which is exactly how such a thing ships. both answer `CommandOk` now (this commit).
  proves it: `a_vote_and_a_sticker_answer_the_nonce_they_were_sent_with`.

## status, 31 December

the UI work described here is stopped, on his instruction. this file is meant to be handed to whoever picks the
interface up next, so here is where it actually stands:

- every UI commit described here is on branch `work/agent-ui`, which contains `main` and is 484 commits ahead
  of it. none of it is in `main`. the sentence below about everything being committed and on `main` is out of
  date: `main` is `8a1a138`, and what is on it is Opus's six passes (`ui/claude-pass-1` to `ui/claude-pass-6`,
  newest `dc17117`, 24 December 09:55) and seven UI commits after them.
- nothing has been built and no dump has been taken since the stop, so every frame claim below is as of the
  stop and not as of the branch's head. dump again before trusting one.
- the last UI changes were eight `wip:` commits: `9a686b2` (the downloads list's delete as a key of its own),
  `d88b4bb`, `0cb553c`, `50a3dd7`, `b6d2286`, `ccb98e1`, `7519c13` and `f466ecb`. everything after them on the
  branch is documentation and backend tests.

This is a brief for whoever reworks this interface next, not a spec for what it should
be. It describes the UI that was added on top of f944e65, exactly where it lives, what
each key does, and what is rough about it. Everything here is committed and on `main`.

Nothing in this file is a promise that the shape is right. It is a description of what is
there so a rework does not have to read the diff.

## what is owed, in the order it should be done

nothing is owed on the frame side: every change on this branch since `0345a19` has been read in
a dump at 80x24 and 140x40, and the action lists at 60x18 and 200x50 as well. the machine kills
the janem bin crate at under about 3 GB free, so a build that dies with no error line is that,
not the code.

1. the pile is `docs/concord-coverage.md`. a row it calls implemented carries either a test name
   or the frame recipe that shows it, so the table can be checked rather than trusted.
2. the table was written by reading code, and a fair number of its "missing" notes were about
   behaviour that already existed: `GUILD-004e`, `CHAN-005g`, `CHAN-005a`, `POPUP-019`, and the
   two server-action rows were done already and only wanted a test or a frame. take the next row
   the same way: open it, look at it, and write code only where something is really gone.
3. what a frame still cannot reach: anything that only shows across a restart, like the folds
   and the folders that are written down. the two fixture gaps that used to be here are closed:
   the mock's #general carries a number for an id so a channel's action rows can be drawn, and
   the dump has a group dm so its mark can be.
4. the three rows left that are real work, with what each needs first (`SHELL-007e` is done:
   `App::search_scope` is the enum, the box says which of the three it is looking at, and the
   people are narrowed out of `snapshot.members` with nothing asked of discord):
   - `POPUP-028` the strip of titles in the gif picker is done: the categories come back from the
     trending answer the picker already asks for (`SearchGifs` with an empty query fetches them and
     sends `ClientEvent::GifCategories`), and `ui/popup.rs` draws them as a strip above the gifs.
     `Command::FetchGifCategories` is the one piece that never ran, and it is redundant - the
     trending fetch does the same work in the same breath (found 31 Dec).
   - `SHELL-010` is done: a leader chord can begin with a key that is not a letter, because the
     leader window and the `[leader_chords]` reader both take a written key now instead of one
     character. the defaults table is still plain chars, so no help line moved.
   - `SHELL-016b` the form under a list is now framable and the frame says what is wrong:
     `--overlay form-list` puts the settings form aside and opens the accounts list over it. at
     80x24 the list covers the pane and no corner of the form shows, which is right. at 140x40
     the form is drawn under the list and both cards are 46 wide and one row apart, so the right
     edge of the pane has three stacked bottom edges: the form's, the list's, and the pane's own
     frame. the shape and place maths are in `ui/popup.rs` (the `back_to` guards at 59 and 106),
     and the form is drawn from `ui.rs` 172 before the list. the `-1` that lifts the list off the
     form's bottom is deliberate ("so the form shows on every side"), so the fix is in how the
     form's outline is drawn under a box, not in that number.
     three attempts, so nobody repeats them: taking the lift away leaves two edges instead of
     three, because the form's own bottom border then sits one row under the list's; blanking the
     rows below the list's card (`paint::fill` over the strip, then the same veil) removes the
     form's leftover content row but not the border, because the form's bottom border lands on the
     pane's bottom frame and the frame and the "18 more (n)" hint are drawn after the popup, so
     the tail comes back; and shortening the form's card by a row in `place()` changed nothing,
     which means the form drawn under a box is not going through the `back_to` branch of `shape`
     at all. a fourth attempt shortened the height that `draw` computes rather than the card
     `place` returns, and the tail was still there, which settles it: the settings form drawn
     under the box is full the width of the pane (its rows run to the right edge and the tail is
     its bottom-right corner sitting on the pane's frame), so it is not going through the 46-wide
     `back_to` branch of `shape` at all. read `popup::draw` from the top, and find what draws the
     form full width before touching `shape` again.

     done (184aa64), and the reading above was wrong about the width: both cards were 46 wide all
     along. `popup::place` moves every box to the message under the cursor, and that branch ran even
     when a form was put aside, so the accounts list landed at the message rather than on the form,
     one row above the form's own bottom edge, which is what put three edges down the right of the
     pane. the branch is now skipped when `app.back_to` is set (`popup.rs`, the `else if
     app.back_to.is_none()` before `message_rows`), so the list takes the row the form's bottom edge
     already has, covers it, and leaves two edges: its own and the pane's frame. the form still
     shows on three sides. frames: `--overlay form-list` at 140x40 and 80x24 (80x24 unchanged, the
     list covers the pane there). a trace of `place` was how this was found; it is gone from the
     tree.
   - `POPUP-033` is half done: the fetcher reports bytes (`rest.rs::download_to_with` pours them
     through `ClientEvent::AttachmentProgress`) and the row says how far it has got. what is not
     proven is a real multi-megabyte fetch from a live session, because the files this account
     could reach were too small to show progress moving. the rest of that row is a live download,
     not code.

5. `global_wait` is a drawing decision, not a wiring one. a global 429 parks every request
   until the time discord named, and nothing tells the person waiting: `RateLimiter::global_wait`
   (`ratelimit.rs:210-217`) is documented "for the status line" and is called nowhere, and
   `Rest::limiter` (`rest.rs:280-283`), which is how the client would reach it, is called
   nowhere either. showing it means a place on the foot that says something is parked and for
   how long, which is a frame and a layout, so it belongs with the events the backend does not
   send yet rather than in the backend. the numbers are there for whoever draws it.
6. `tag_names` (`model.rs:732-743`) turns a forum post's applied tag ids into the names the forum
   offers, dropping ids it does not offer, and nothing calls it - so a post's tags show as ids or
   not at all. it is already proven by its own test (`model.rs:1256-1260`); what is missing is the
   row that draws it.
7. three events the backend sends and the tui never handles: `Ready { user, guilds }` (sent once,
   `client.rs:2279`, the person and their servers), `HistoryPage` (five senders, the store answering
   a page of older messages), and `ReadStateUpdated` (three senders, the unread mark on a channel).
   confirmed rather than assumed: the tui matches these fully qualified and there is no glob import
   of the enum anywhere in it, so nothing handles them under another name. together they are what
   tell the screen whose account it is, let somebody scroll past what the cache holds, and show the
   unread mark.

## Every way to dump a frame

`janem --dump-frame WIDTHxHEIGHT` prints one frame of the interface and nothing else, and
every flag below is global, so they combine. A frame is the only proof a change is done, so
this is the list to check anything against.

| flag | what it puts in the frame |
| --- | --- |
| `--ansi` | the same frame with colour escapes, for looking at colour and not only layout |
| `--screen main\|login` | which screen; the login screen has its own states below |
| `--login-state NAME` | `idle`, `token`, `token-checking`, `token-refused`, `password`, `password-checking`, `password-refused`, `mfa`, `mfa-texting`, `code-app`, `code-text`, `code-refused`, `qr-fetching`, `qr`, `qr-expired`, `qr-scanned`, `qr-cancelled`, `saving` |
| `--state NAME` | `ready`, `dms`, `empty`, `loading`, `reconnecting`, `offline`, `long`, `busy` |
| `--overlay NAME` | a popup over the screen; `--closing` with `--after` draws it on its way out |
| `--focus servers\|channels\|messages\|members` | which pane the keys are in |
| `--guild N` | which row of the rail the frame is on, counting from nothing, so a frame can be of one server's channels or actions rather than whichever row the state left the rail on |
| `--after MS` | the frame that many milliseconds after whatever was asked for, on its way in |
| `--press KEYS` | keys pressed before the frame, a space between one and the next |
| `--notice said\|done\|wrong` | a card up, at rest, as if something had just happened, before any keys are pressed: with `--press esc` it is the card and then esc taking it away. any other words are the notice itself, for looking at a long one |
| `--drag rail+6`, `channels-4`, `members+3` | a pane's edge dragged and let go |
| `--composer TEXT`, `--composer-at N` | words in the box, and where the cursor sits in them |
| `--forum NAME` | a forum or media channel open, for the grid of its posts |
| `--channel-filter TEXT` | the channel list narrowed, for the filter at work |
| `--viewer-zoom N` | how close the picture viewer is looking, in doublings |
| `--latest VERSION` | the version-is-out notice, without a network |
| `--deafened` | the frame as a deafened account |
| `--scenery`, `--look NAME` | the look's scene, and which look |

`--overlay row-actions` with `--focus servers` or `--focus channels` draws that server's or that
channel's action rows: the dumper leaves `App::chores` empty and `open_overlay` fills it for the
focused pane, with the same list the key builds (`run::menu_rows`). with `--focus members` it is
the card's own menu, as it always was. the frames are `--state ready --focus servers --guild 1
--overlay row-actions`, and at 80x24 and 140x40 both show `mark the server read` and `turn the
server's news off`. `--focus channels` is the same for a channel, and at 80x24 and 140x40 shows
`mark as read`, `closed threads`, `mute for` and `unmute`: the fixture's #general carries a
number for an id for that reason, because the channel rows are built from a channel id and "c1"
is not one. `--folders` groups the servers the dump actually has, by their own ids, for the same
reason: a folder that names a server the account does not have groups nothing and draws nothing.

The overlays named `bio`, `name`, `picture`, `pronouns`, `nickname` and `prompt` open the prompts
the card and the status row open, through the same code the key goes through, so a prompt can be
checked in a frame like anything else: `--overlay bio` at 80x24 draws `your bio    190 characters
empty clears it` beside the title, and at 40x12 the hint takes a row of its own, whole. `--overlay
picture` is the same for the path the picture row asks for, `--overlay avatar-preview` is the picture
row's preview, `--overlay thread-edit` opens the first thread so its card has something to say, and
`--overlay picture --press enter` is
the refusal: the prompt stays up with `a picture needs a path` where its hint was, at 80x24 and at
40x12.

The sixth, `your pronouns here`, has a name of its own since efb2fc7: `--overlay pronouns-here`
calls `app.guild_pronouns_prompt()` the way `nickname` calls `app.nickname_prompt()`. The frames
are 80x24 (hint stacked under the title, the typed line below), 140x40 (title and hint on one row)
and 40x12 (both whole), and all three were read.

An unknown `--overlay` name used to be drawn as the palette: `overlay_kind` ended in `_ =>
OverlayKind::Palette`, so a misspelt name said nothing and a frame could look like proof of
something it never drew. Since efb2fc7 it names `palette` and bails on anything else
(`there is no overlay called {other}`), which is what `--state` and the `--pane` names already
did. `--overlay not-a-thing` printing that error is the frame for it.

A release build links where the dev one has run out of memory: `cargo build -j 1 --release -p
janem` (16 minutes from cold, then incremental), and `target/release/janem.exe --dump-frame ...`
prints the same frames. When even that is not there, a frame is still owed and can be taken from
a test: `cargo test -j 1 -p janem-tui
--lib the_card_at_both_sizes -- --nocapture` draws the profile card at 80x24 and 140x40 through
the same `dump_frame` the CLI prints, and prints both. That is a frame, not a substitute for one;
what it cannot do is run the keys a dump would run.

Every overlay that exists was dumped at 40x12 and measured: thirty of them, each inside a 40
column box with no line past the width and no more than twelve lines. The names that are not
overlays (`looks`, `row-actions`) print `there is no overlay called ...` and are not frames. If
that sweep is run again, read the files with `-Encoding UTF8`: PowerShell 5.1 decodes the
box-drawing characters as three bytes each and every line measures three times its width.

Two limits worth knowing before trusting a frame. `--press` runs the key and keeps what the
key did to the app itself, but a key that only returns an action for the run loop (copying,
jumping, picking a line in the palette) does nothing in a dump: `--notice` draws the card and
a test is what covers the rest. And the fixtures are small, so a list shorter than half a page
cannot show the difference between half a page and ten rows.

## Closing the picture viewer (branch `work/agent-ui`, 2026-12-24)

The viewer used to cut straight to the room when it closed. What it drew is now kept as a
page of its own (`ui/popup.rs` `keep`) and handed to the same `Leaving` that folds a popup
back, so it folds and fades the way everything else does. `--dump-frame 80x24 --overlay
viewer --after 40 --closing` draws it half folded.

Still rough: while the box grows, the newest line of the conversation can sit under it for a
frame or two. Looked for on 2026-12-24 and not found: `--state long --composer "..." --after 40`
and `--after 90` both draw the typing line clear above the box, so either the motion pass in
5093600 closed it or it only shows on a live grow rather than a dumped one.

## The panes, their widths, and being deafened (branch `work/agent-ui`, 2026-12-24)

- **The servers have a width of their own.** `grid::rail_cells` / `grid::rail_setting` and
  `RAIL_SET` beside the other two lists, `app.rail_width`, saved as `ui.rail_width` and read
  back at start. `<` and `>` resize whichever list the keys are in, the servers included, and
  `alt+left` / `alt+right` do the same without moving the keys.
- **`H` hides the list the keys are in and brings it back.** Once it has gone the notice says
  which digit brings it back (`the channels hidden, 2 brings them back`), because the keys
  have fallen to the conversation by then and `H` there answers for the conversation. The
  conversation is never hidden
  (the key says so rather than doing nothing), and when the list under the keys goes, the keys
  fall to the conversation. `Grid::without` gives the hidden pane's width to the conversation
  rather than to the window's proportions, and `1`-`4` bring a pane back as they jump into it,
  because keys in a pane nobody can see are keys in the dark.
- **`alt+m` deafens and undeafens.** The flag lives in `ui.self_deaf`, a join carries it
  (`Command::JoinVoice` takes `self_mute`/`self_deaf` from it), and inside a call
  `Command::SetDeaf` sends the same voice-state frame again with the speakers shut - deafened
  is muted as well, because Discord refuses the other way round. The line over the panes says
  `\u{2716} deafened` at its far end, next to a version that is out.

The servers' width is also a settings row, `servers wide`, which cycles 18, 24, 30 and 36 and
says the columns it came to, and the lists hidden with `H` are written to `ui.hidden`, so they
stay away next start (the conversation is masked out of that number, never stored as hidden).
`--deafened` draws a dumped frame as a deafened account, which is how the mark is checked
without a call.

The servers' edge can be dragged the way the other two can: one column inside its right border
starts the drag, the distance from the rail's left edge is the width, and letting go writes it
down (`ui.rail_width`), so all three lists are set the same three ways - key, row, and hand.

A drag is checked in a frame the way a key is: `--drag rail+6`, `channels-4` or `members+3` takes
that list's edge, moves it the columns named and lets go before the frame is printed, through the
same `run::drag` and `handle_mouse` a real hand goes through. Until that flag existed a drag could
only be unit-tested, because `--press` stages keys and a drag is not a key. Nothing in the
interface now needs a mouse to be seen in a frame.

Still rough: a pane hidden at one window width is hidden at every width.

## The line over the panes, and what a cut row costs (branch `work/agent-ui`, 2026-12-24)

### One header row

`ui/head.rs` draws one row over the four panes, the width of the window. Left: `janem` and
the build's version. Right: a version newer than this one (`0.2.0 is out`), and the room for
the deafened mark when there is a key for it.

- The version is compared against `[workspace.package] version` in `Cargo.toml` on `main`,
  read once at start by `janem_discord::update::latest` (6 second patience; nothing is said
  when it cannot be read). Nothing is tagged or released for this, so the manifest is the
  only thing that is asked. A version bumped there is what makes a running client say so.
- `--latest 0.2.0` on a dumped frame draws the notice without a network.
- `ui::main` lays the window out as header, panes, status. `Regions` are unchanged, so
  everything that reads them is one row lower than it was.

Between the two ends, in the room they leave, the middle says where the keys are: the
server and the channel in it, or just the channel in the direct messages (`ui/head.rs`
`place`). It is fitted to that room and only dropped when there is almost none of it, so
40x12 still reads `janem 0.1.0 hack club / general`.

Still rough: the header says nothing about the account, and nothing about a call while one
is going (the strip over the conversation names the call and how to leave it). The account is
not missing from the screen, only from this row: the foot of the window opens with the
account it is signed in as, which is the button that switches accounts.

### Cuts that keep the part that matters

- A field on the sign-in screen takes its label column from a third of the width (ten cells
  at the smallest size, sixteen on a normal one), so 30x10 shows an address rather than the
  last eleven cells of it, and a value that lost its start begins with a mark.
- The files popup is named by its folder from the end (`ui/text.rs` `fit_path`), so a long
  path keeps the folder it is in.
- A list keeps no rows open for a whole-line that is not being read: only the row under the
  cursor decides how many rows the saying under the list takes. A short card no longer ends
  in blanks that belonged to a row nobody was on.

## Motion: what moves, and where it is decided

Every movement is a number asked of `Motion` (`crates/janem-tui/src/motion.rs`) by name on the
frame it is drawn. None of them holds a key back, all of them start from what is on screen, and
with motion off in the settings the finished screen is drawn at once.

| what | how long | where |
| --- | --- | --- |
| a popup that is closed folds back the way it came while the room brightens | 130 ms | `ui/popup.rs` `Leaving` and `leave`, `ui.rs` `paint` |
| the box grows and shrinks a row at a time | 120 ms | `ui.rs` `conversation`, `ui/write.rs` `least` |
| a light runs along the top of the box when a message goes out | 520 ms | `ui/talk.rs` `settle` fires `sent`, `ui/write.rs` `composer` |
| the row the keys left keeps some of their colour | 300 ms | `paint.rs` `long_list`, the `keyed:` track |
| the thumb of a long list is bright while the list goes by | 900 ms | `paint.rs` `long_list` and `thumb` |
| an opened section, folder or server comes down row by row | 260 ms | `motion.rs` `unfold`, `ui/side.rs` |
| the title of a pane takes on and loses the accent with the keys | 90 and 260 ms | `ui/side.rs` `title`, `ui/talk.rs` `header` |
| a new reaction, or one more of one, is bright | 520 ms | `ui/talk.rs` `fresh` |
| who is typing, the count of what is below, and a changed connection fade in | 200 to 320 ms | `ui/talk.rs`, `ui/status.rs` |
| rows of a side list slide to a new place when a section is shut or opened, or the order changes | 190 ms | `paint.rs` `long_list`, the `at:` track |
| a row that has gone is drawn where it was while it fades | 190 ms | `paint.rs` `long_list`, the `gone:` track |
| a message that has gone is drawn where it was while it fades | 190 ms | `ui/talk.rs` `messages`, `Memory::rows` and `Memory::going` |
| a popup that takes the place of another starts from its size | 170 ms | `ui/popup.rs` `Leaving::start` |
| a light goes down the side of the list the keys came to | 520 ms | `ui/side.rs` `edge` |
| the bar of a poll moves when somebody votes | 480 ms | `ui/talk.rs` `bar_now` |
| the lines across a conversation are drawn out when it is opened | 520 ms | `ui/talk.rs` `rule` |
| the people of a server and the posts of a forum come in one after another | 260 ms | `ui/side.rs` `members`, `ui/forum.rs` `grid` |
| the words of a sign-in step come in, and what was refused shakes | 130 and 520 ms | `ui/login.rs` `lines` and `draw` |
| the picture viewer fades in | 200 ms | `ui.rs` `paint` |
| a notice slides in from the right edge and fades out over its last quarter second | 200 ms in, 250 ms out | `ui/talk.rs` `notice` |

The row the keys are on never slides or fades, and scrolling is not a move: a row's place is its
place in the list and not on the screen.

`janem --dump-frame 100x24 --overlay settings --after 40` draws the popup 40 ms after it was
opened, and `--closing` draws it on its way out. `--composer` with `--after` shows the box growing, and
`--press "z"` presses keys first: `--focus channels --press z --after 30` is a section being shut.

`--press` runs the key and keeps whatever the key did to the app itself. A key that only
starts something, by returning an action for the run loop (copying, jumping to a message,
picking a line in the palette), is not run by a dump, so its notice cannot be seen in a
frame that way: `--notice said|done|wrong` draws the card itself, and a test is what covers
the rest.

Half a page in a side list is half of that list now, not a fixed ten rows: the key asks the
list's own height for it (`run::half_a_page`), so it moves the same part of the screen at
every size. That was the fourth rough line here and it is not one any more.

A row that has gone is drawn for the moment it takes to leave, in the lists (eda30af).
`paint::long_list` keeps what each list drew last frame - the row's key, the screen row it was on,
and its words as their own (`Vec<(String, Style)>`, because `Row` borrows) - and a key that was
drawn and is not drawn now is fired for 190 ms and drawn where it was, under the rows that are
still there, veiled toward the paper by `Motion::fired`. Two guards: a list that scrolled drew
other rows rather than fewer, and a list that changed all at once - another channel's people - is
not rows leaving one after another, so neither fades anything. With motion off the row goes at
once, which is what off means. `--dump-frame 80x24 --focus channels --press z --after 40` draws
general, help and showcase where they were while voice and lounge slide up, and `--after 300` has
them gone.

A message that has gone is drawn for the moment it takes to leave too (11855be). `ui/talk.rs`
`messages` keeps the screen rows each message was drawn on in `Memory::rows`, and a message whose id
is no longer in the snapshot keeps the lines `Memory::laid` already had for it, fired for 190 ms and
drawn where it was, under everything still there, veiled toward the paper - the recipe the lists got
in eda30af. A channel that changed is not a message going, so nothing fades across a switch. A frame
cannot show this one: deleting goes through the run loop, which `--press` does not run, so the proof
is `a_message_that_is_deleted_is_drawn_for_the_moment_it_takes_to_leave`, which draws the screen,
takes the last message off the snapshot and draws again, then lets the moment pass.

Still rough, though reading it on 2026-12-25 found no way for it to happen: while the box grows the
newest line was said to sit under it for a frame or two. `ui.rs` `conversation` lays the window out
every frame with the box's own animated height (`motion.to("strip", ...)`, floored at
`write::least`), and `ui/write.rs` `composer` draws only inside the rows it was given, so the
conversation and the box cannot disagree about where the box starts. A dump could not show it
either (`--state long --composer ... --after 40` and `--after 90`). If it is ever seen again it is
worth a frame, because nothing in the layout explains it.

The line that says who is typing fits itself now. It used to be written clipped at the pane edge, so
a conversation whose typers have long names ended on "and" with nothing after it; when the whole
sentence does not fit, the first name is kept and the rest become a count instead
(`a-server-with-a-... and 2 more are typing`). `--dump-frame 80x24 --state long` and `140x40` draw
it; at 40x12 the conversation is not on screen, so there is no line to fit.

## The card that says something happened (branch `work/agent-ui`, 2026-12-25)

`ui/talk.rs` `notice` draws it: a small card under the header at the right-hand edge of the
conversation, sliding in and fading out by itself after `NOTICE_LIFE`. It covers the oldest
thing on screen rather than the newest, so what a person is reading is never what is covered.

The edge of the card says what kind of news it is. `App::done`, `App::wrong` and a plain
`app.notice = Some(..)` set `App::notice_kind` to `Notice::Done`, `Notice::Wrong` or
`Notice::Said`, and the edge is drawn in that kind's colour: info, danger, accent. A place
that only ever carries bad news says so with `wrong`, so a failure and a success do not look
the same. `--notice said|done|wrong` dumps a frame with a card up, and turns motion off first
so the frame is the card at rest and not the card still arriving.

A window too small for the card still says the news, in two steps down. With no room for a
card, it goes on one line over the top of the conversation, cut to what fits. With no room
for that either, or with the conversation not on screen at all, it goes in the foot of the
window (`ui/talk.rs` `notice_in_foot`), which is drawn at every size. Checked on 2026-12-25:
`--dump-frame 140x40 --notice wrong` draws the card and the foot keeps its keys,
`--dump-frame 60x18` and `80x10` draw the one line, `--dump-frame 40x12` draws it in the foot.

The foot keeps the way to the keys while it says the news: the news takes what it needs from
the left, cut to the room that leaves, and `? keys` stays at the far end. At 40x12 it reads
` that did not work               ? keys`.

The card takes the mouse with it: the draw writes its rect into `Regions::notice_card`,
`App::on_notice` answers whether a point is on it, and `mouse_event` returns at once for a
click there, so a click on the card is not a click on a message nobody can see (989c653).

Still rough: the foot is one row, so at those sizes the news costs the rest of the hints for
the few seconds it is up.

## Popups and small windows

- The line of a popup that is typed in is the foot of its card, under a line joined to both sides
  (`paint.rs` `shelf`, `ui/popup.rs` `typing_line`), where it was a second box inside the first.
- A prompt asks for what its title names, `type your bio`, and not always for a status.
- A card about a message is as wide as the pane when the pane is under 54 cells (`shape`).
- Keys that do not fit go whole, `esc` and `q` last (`ui/text.rs` `fit_keys`), in popups and on the
  sign-in screen, whose rows end in dots where they are cut. A cut never leaves a comma behind.

These three were rough and are not any more: a list keeps no rows for a row nobody is on, the files
popup is named by its folder from the end, and the field on the sign-in screen gives its label a
third of the width. See the section on cuts below for what each one is now.

## What landed, and where it is decided

All of it is on your own member card, the card that opens on `full profile` for the
account you are signed in as. Nothing new was drawn anywhere else.

| piece | commit | what it added |
| --- | --- | --- |
| your own card can set the picture on it | 55dd2d6 | a row, a prompt, a file read, and a data uri on PATCH /users/@me |
| your own card can change your pronouns | fef1d4a | a row and a prompt over the pronouns call that already existed |
| your own card can set your nickname here | 58e4a7d | a row and a prompt, only drawn while a server is open |
| your own card can set the pronouns this server shows | 439948f | a row, a prompt, and a new call to PATCH /guilds/{guild}/members/@me |
| the docs say what the card can change now | 7352a43 | parity.md and roadmap.md, no code |
| a prompt about a server answers for that server | a6fc390 | the nickname and the server pronouns go to the server the card was opened in, not to whichever one the rail has moved to |
| every prompt says what an answer looks like | b9ee39c | a hint in the prompt's own line: 190 characters for the bio, 32 for a name and a nickname, 40 for pronouns, the picture's path |
| a refused answer stays in its prompt | 313fd67 | an empty name and a path that does not open reopen the prompt with the reason in its line, instead of a notice at the bottom |
| the picture is shown before it is sent | d0196e6 | the viewer opens on the picture, enter sends it, esc keeps the one that is there, and the file keys do nothing while it is a question |
| the card's prompt can be dumped | c36b87b | the brief says how, and that `--overlay picture --press enter` is the refusal |

The other UI since f944e65 is not described here; it is the owner's own work and lives in
his commits (scenery, sharp pictures, the rail, the lists, the login screen). This file is
only about the profile editing rows.

## The card, row by row

The rows are built in `profile_items(app: &App)` in `crates/janem-tui/src/app.rs`, drawn by
the popup renderer in `crates/janem-tui/src/ui/popup.rs`, opened by `pick_profile` in
`crates/janem-tui/src/run.rs`, and the answers to the prompts are read in `pick_prompt` in the
same file. The line numbers that used to be here had drifted by thousands, so they are gone:
search for the names.

The card is one list. For the account's own card the rows are, in this order:

1. `dm`
2. `@handle` - the account's own handle, and only when it is not the name it shows (75454d0)
3. `start a group dm` - `pick people, then start it`
4. `mention`
5. `full profile` - `bio, servers you share, your note`
6. `copy user id` - `for a report or a link`
7. `joined 2024-02-11`
8. `change your bio` - `empty clears it`
9. `change your name` - `across discord`
10. `change your picture` - `no picture`, or `a picture is set` (11fe0ff)
11. `change your pronouns` - `empty clears them`
12. `change your nickname here` - the nickname this server has, or `the name on your account`
    (only while a server is open; since 3690853 the row shows the value rather than the rule)
13. `change your pronouns here` - `empty clears them` (only while a server is open)

Rows 8 to 13 are the ones the profile work added. Rows 12 and 13 are skipped entirely when no
server is open, so the card is the same list whether or not you are in one.

Two of the six field rows show their state now (the picture's and the nickname's) and the rest
still show their rule, because the bio, the pronouns and the name on the account are not on the
`Snapshot`: `MemberRow` carries the nickname and the avatar hash off the member object, and the
bio and pronouns only arrive with a profile fetch (`Ask::Person`, which reads
`/user_profile/bio` and `/user_profile/pronouns`). Putting that profile on the snapshot when the
card is opened is the next piece, and it is a fetch through all four layers rather than a slice:
`rest.rs` has the profile call, `client.rs` needs a command for it, `adapter.rs` needs to land it
on the snapshot, and `profile_items` reads it.

### What each row does

Every row opens a one-line prompt on `enter`, and the prompt is the same overlay the bio
and thread-rename prompts use (`OverlayKind::Prompt`). `enter` in the prompt commits the
answer, `esc` closes it and sends nothing.

| row | prompt title | empty answer | cap | what it sends |
| --- | --- | --- | --- | --- |
| change your bio | `your bio` | clears the bio | 190 chars | `PATCH /users/@me` `{bio}` |
| change your name | `your name across discord` | refused: notice `a name cannot be empty`, nothing sent | 32 chars | `PATCH /users/@me` `{global_name}` |
| change your picture | `the path to your picture` | refused: notice `a picture needs a path` | - | `PATCH /users/@me` `{avatar: data uri}` |
| change your pronouns | `your pronouns` | clears them | 40 chars | `PATCH /users/@me/profile` `{pronouns}` |
| change your nickname here | `your nickname here` | puts the account's name back | 32 chars, refused with the count past it | `PATCH /guilds/{guild}/members/@me` `{nick}` |
| change your pronouns here | `your pronouns here` | clears them | 40 chars | `PATCH /guilds/{guild}/members/@me` `{pronouns}` |

The picture row is the only one that reads the disk. `App::avatar_data_uri(path)` in
`crates/janem-tui/src/app.rs` reads the file, takes the shape from the file's own
extension (png, jpg, jpeg, gif, webp) and returns `data:<type>;base64,<bytes>`. An
extension it does not know says `that is not a png, a jpeg, a gif or a webp`; a file that
does not open says `could not read that picture: <reason>`; an empty file says `that
picture is empty`. Nothing is sent in any of those cases.

### The files that implement it

- `crates/janem-tui/src/app.rs`: `profile_items` (the rows), the prompt openers
  `bio_prompt`, `rename_self_prompt`, `avatar_prompt`, `pronouns_prompt`,
  `nickname_prompt`, `guild_pronouns_prompt`, the flags they set (`editing_bio`,
  `renaming_self`, `editing_avatar`, `editing_pronouns`, `editing_nickname`,
  `editing_guild_pronouns`), and `App::avatar_data_uri`.
- `crates/janem-tui/src/run.rs`: `pick_profile` (which row was picked), `pick_prompt` (what
  the typed answer becomes), the `Action` variants `EditBio`, `EditAvatar`,
  `EditPronouns`, `Nickname`, `GuildPronouns`, and the tests.
- `crates/janem/src/main.rs`: turns each `Action` into a `Command`, and is where "not
  connected yet" is said.
- `crates/janem-discord/src/rest.rs`: `edit_bio`, `edit_avatar`, `edit_pronouns`,
  `nickname`, `guild_pronouns`, and `guild_profile` for the profile a server shows. They are
  named rather than numbered here because the numbers drift with every commit above them.
- `crates/janem-discord/src/client.rs`: the `Command` variants and the handlers that call
  those.

### Tests that cover it

In `crates/janem-tui/src/run.rs`:

- `your_own_card_can_change_your_bio_and_an_empty_answer_clears_it` (around 7684)
- `your_own_card_can_change_the_picture_on_it` (7724): a path that does not open says why
  and sends nothing; a four-byte png becomes `data:image/png;base64,AQIDBA==`
- `your_own_card_can_change_the_pronouns_on_it` (7775)
- `your_own_card_can_change_your_nickname_in_this_server` (7815)
- `your_own_card_can_change_the_pronouns_this_server_shows` (7856)
- `your_own_card_can_change_the_name_discord_shows` (7896)

Every one of them asserts the row is on the card, that `enter` opens the prompt, and that
the answer becomes the right action.

## What is rough, row by row

Honest, in the order it will bite a rework. The two that sent the wrong thing to Discord - the
prompt flag and the sign-out confirm - were found by reading on 2026-12-25 and fixed the same
night in db8e2b0; what is left below is the rest:

- **The card is a menu, not a form.** The inventory's shape is a profile popup with Global
  and Guild tabs where each field is edited in place, with `j/k` between fields and `s` to
  save. The two halves are here: tab switches between them (`app.card_here`, and the rows of
  one are never on the screen with the rows of the other), so which rows are the account's
  and which this server keeps for you is answered rather than left to be guessed.
  `--overlay profile-you` draws the account half - `change your bio`, `change your name`
  (with the name beside it), `change your picture`, `change your pronouns`, `sign out` - and
  `--overlay profile-you --press 'tab'` draws the server half - `nickname` (with the nickname
  this server shows), `pronouns` (with what an empty answer does), `sign out`. What is still
  a menu rather than a form is the editing itself, and that part is now done: every field row
  is typed into where it sits (`App::nickname_in_place`, `name_in_place`, `bio_in_place`,
  `pronouns_in_place`, `picture_in_place`), enter saves the field, esc puts the card back and
  leaves the value that was there. `j/k` walk the rows while nothing is being typed into.

  `j/k` and `s` cannot also be commands *inside* a field: a bio with a `j`, a path with an `s`
  and a name with a `k` all have to be typeable, so while a field is open every letter is a
  letter and the only ways out are enter and esc. That is why the inventory's "j/k between
  fields, s to save" reads as "j/k between fields when you are on the card, enter to save"
  here. `a_field_keeps_its_letters_rather_than_reading_them_as_commands` and
  `j_and_k_walk_the_cards_rows_when_nothing_is_being_typed_into` hold that down.
- **The picture row takes a typed path, and shows the picture before it sends it** (since
  this list was written). A path that reads opens the viewer on the picture, and the viewer's
  own line says `esc keeps the one there   enter sends it`: enter is what sends it, esc sends
  nothing and keeps the picture that is there. While it is up, the viewer's file keys - save, copy
  the link, open it elsewhere, the next file - do nothing, because the picture has not been sent
  yet; zoom still works, since looking closer is how a picture is judged. A path that does not read stays in the prompt
  with the reason. There is still no file picker and no paste, and nothing is previewed while
  the path is being typed, only before it is sent.
  `--dump-frame 80x24 --overlay avatar-preview` draws it; at 40x12 the line keeps
  `enter sends it` and gives up the rest.
- **The prompts say what an answer looks like now.** Each of the six carries a hint in the
  popup's hint row - 190 characters for the bio and what an empty line does, 32 for a name
  and a nickname, 40 for pronouns, the picture's path - so the row's description is no longer
  the only place the rule is written.
- **The lengths are Discord's, except the pronouns' 40, which comes from outside Discord's
  docs.** Usernames 2 to 32 and nicknames 1 to 32 are on
  docs.discord.com/developers/resources/user ("Usernames and Nicknames"), which is what the name
  and the nickname rows cap at. The bio's 190 is on Discord's own Custom Profiles article ("The
  About Me section can contain ... up to 190 characters", read 2026-12-25). Discord's public
  developer docs never mention pronouns; the 40 is from the unofficial API reference at
  docs.discord.food/resources/user, where the user object, the profile metadata object and both
  PATCH endpoints all say max 40, and the community limit tables agree. One of those tables claims
  the bio went to 300 in September 2026; Discord's own article and the unofficial reference both
  still say 190, so 190 stands. A length is checked before the call now (d6c494d): an answer
  past the cap comes back with the count rather than being cut.
- **Nothing is optimistically applied.** Every one of these waits for the gateway to send
  the change back, so the card behind the prompt shows the old value until the round trip
  lands. That is deliberate (one answer, from one place) but it looks like nothing happened
  for a moment.
- **A refused answer is said in the prompt** (since this list was written, `run::again`): an
  empty name, a picture path that does not open, and since d6c494d an answer longer than
  Discord takes - the bio's 190, the pronouns' and the server pronouns' 40, the nickname's and
  the name's 32 - all reopen the prompt with what was typed and the reason in its own line, so
  it is fixed where it was written rather than found again on the card. The frames are
  `--overlay bio --press` 240 letters and `enter`, at 80x24 and 140x40. A call that fails after the answer was accepted is still a one-line notice, since
  there is no field left to put it against.
- **None of it has been run against a live account.** The picture, pronoun, nickname and
  guild-pronoun calls have unit tests and the shapes Discord documents, and nothing more.
  The account route is not something that can be smoke-tested.
- **The guild rows read the server the card was opened in** (fixed since this list was
  written, commit in `app.rs` `prompt_guild`): the prompt remembers its server when it opens,
  so moving the rail before the answer no longer sends the nickname or the server pronouns
  to the server you moved to. The test is `a_nickname_goes_to_the_server_the_card_was_opened_in`.
- **A prompt left with `esc` used to keep its flag, and the next answer went to it** (found by
  reading and fixed in db8e2b0, with a test per flag). Each prompt sets a flag on `App` when it
  opens - `editing_bio`, `editing_avatar`, `editing_pronouns`, `editing_nickname`,
  `editing_guild_pronouns`, `renaming_self`, and for the two that are not on the card,
  `filtering_channels` and `naming_folder` - and `pick_prompt` reads them in a fixed order and
  takes the first one that is set. Nothing clears one when the prompt is closed without an
  answer: the dismiss branch of `key_press` (the `Binding::Dismiss` arm, and the `q` arm just
  above it) calls `App::close_overlay`, and `close_overlay` only drops
  the overlay. So `esc` on the bio prompt and then an answer to any later prompt - the palette's
  `custom status` row (the `"custom status"` arm of `pick_settings` in `run.rs`), a thread rename,
  the channel filter - is sent as a bio:
  `PATCH /users/@me {bio}` with the words that belonged somewhere else, and the thing that was
  being answered is not done. The keys to do it by hand: open your own card, `change your bio`,
  `esc`, then the palette's `custom status`, type, `enter`. The
  same holds for the other five, and `filtering_channels` is read before all of them, so a filter
  left with `esc` eats every prompt after it. The flags cannot simply be cleared in
  `close_overlay`, because `pick_overlay` closes the overlay before it calls `pick_prompt`; what
  is needed is one place that forgets the pending prompt on every close that is not a pick, and
  a test per flag: open it, `esc` it, open another prompt, answer, and the action is the other
  prompt's. There is one precedent and it does not generalise:
  `a_prompt_closed_without_an_answer_does_not_rename_a_thread_later` covers the
  thread rename, and it passes only because `open_overlay` clears `renaming_thread` and
  `rename_thread_prompt` sets it again afterwards. The other six flags have no such clearing, so
  that test is the template for the missing ones, not evidence that they are covered.

  The fix as it landed, kept here because a new box that is put away has to be added to it:

  ```rust
  // app.rs, beside close_overlay. not in close_overlay itself, because pick_overlay
  // closes the overlay before it calls pick_prompt: an answered box still has to know
  // what it was for
  pub fn forget_pending(&mut self) {
      self.filtering_channels = false;
      self.naming_folder = None;
      self.editing_bio = false;
      self.editing_avatar = false;
      self.editing_guild_pronouns = false;
      self.editing_nickname = false;
      self.editing_pronouns = false;
      self.renaming_self = false;
      self.renaming_thread = None;
      self.prompt_guild = None;
      // the sign-out row is armed by its first press, and a list that goes away puts
      // its question away with it
      self.confirm_signout = false;
  }
  ```

  called from the three places a box is put away rather than answered: the `q` arm and the
  dismiss arm (`esc`) of `key_press`, and the click outside the popup in `handle_mouse`, each
  just before its `close_overlay()`.
- **The sign-out confirm used to stay armed after `esc`, the same way** (fixed in db8e2b0). `ask_to_sign_out`
  sets `confirm_signout` on the first press and clears it only on the second, so closing the card
  - or the settings list, which offers the same row - between the two presses leaves it armed:
  the next single press on that row signs out without asking, and the row's own description in
  the other list says "press enter again and the session is forgotten" the moment it opens. It
  is the same class as the flags above and belongs in the same fix: the confirm is another thing
  that has to be forgotten when the box that asked for it goes.

## The card says what things are, and a value too long for its column (branch `work/agent-ui`, 2026-12-26)

Your own card is a list of things you can change, and most of its rows used to say what an
empty answer does rather than what the thing is: "empty clears them" on both pronouns rows,
and nothing at all about the bio or the nickname. This stretch made the rows say the value.

- **the bio row says the bio** (7dfeec7, all of it since this stretch): `app.rs` `profile_items`,
  from `app.me_bio`, which arrives on `ClientEvent::OwnProfile` after the profile fetch. The
  whole bio on one line, its own line breaks kept apart by `·` rather than dropped - the first
  line alone meant a second line was on nobody's screen - and "no bio" when there is none or it
  is blank. At 80x24 the card reads `the homelab box, mostly · a second line…`.
- **the name and nickname prompts start on what they change** (77c29c8): `rename_self_prompt`
  and `nickname_prompt` open with the current value in the box, so the prompt is an edit and
  not a retype. A nickname that is not set opens empty, since an empty answer is what clears it.
- **a value with more to say than its column goes under its label** (b431a2d, narrowed in
  99406c2): `ui/popup.rs` `rows`, the `VALUE_FLOOR` constant and `is_value`. The label column
  is six tenths of the card at most and now never leaves a value fewer than fourteen columns;
  a value that still does not fit is not cut - it is drawn on the line under its label at the
  width of the card. Before this the bio read "the homelab box..." at both 80x24 and 140x40.

  It is only the card's own field rows that do this (`OverlayKind::Profile` and a label that
  starts `change your `). The first version did it for every description that did not fit,
  and a frame showed the cost: three hints went under their labels as well, the card grew from
  fifteen rows to eighteen, and `sign out` fell off the bottom at 80x24. A row that says what
  a command is about keeps its hint cut short beside the label, and the row under the list
  still says the cursor's row whole (`a_popup_says_the_whole_of_a_row_that_is_cut`).
- **the pronouns row says the pronouns** (c94667f): `model::Profile::pronouns` (forty
  characters, absent when none is set or the profile is private, from the profile object in
  docs.discord.food/resources/user), carried on `ClientEvent::OwnProfile` beside the bio, and
  the row says them or "none set". The rule about an empty answer stays in the prompt's hint.

- **the server's own pronouns row says what that server shows** (7821d43): `rest::guild_profile`
  fetches `/users/{me}/profile?guild_id=`, `ClientEvent::OwnGuildProfile` carries the answer with
  the server that gave it, and the card shows it for that server alone - "none set" when the
  server shows none, and what an empty answer does when no server has answered yet. No frame:
  the value arrives after a round trip a dump cannot make, so the test is the proof.
- **both pronouns prompts start on what they change** (this stretch): `pronouns_prompt` starts the
  box on `app.me_pronouns`, and `guild_pronouns_prompt` on `app.me_guild_pronouns` when the answer
  was for the server the card was opened in, so an answer is an edit rather than a retype. An
  empty answer still clears them. The frame is in
  `the_pronouns_prompts_start_on_what_they_change`, which draws the box at 80x24 with he/him in it.

Still rough:

- **the card is a menu, not a form** (POPUP-018). Every row is a thing to press, and the values
  beside them are read-only; there is no place on the card to type in.
- **the dev profile will not link on this machine, but the release one does.** `cargo build`
  dies with `rustc-LLVM ERROR: out of memory` while linking, three times over; the test profile
  compiles fine. `cargo build -j 1 --release -p janem` linked in 15m59s (2026-12-26), and
  `target/release/janem.exe --dump-frame ...` prints the same frames the debug binary would, so
  a card frame is `--overlay profile-you` again. The test route
  (`run::tests::the_card_at_both_sizes_says_what_the_bio_and_the_nickname_are`) still exists for
  the things a dump cannot do: the box prefilled from a fetch, and anything that needs a round
  trip first.

## The room a deleted message gives back (branch `work/agent-ui`, 2026-12-26)

When the last message in a conversation is deleted, its rows are held while it fades and then
given back. The window used to take all of them up on one frame: `settle` clamped the chase to
the new bottom, so the conversation above dropped by the three rows the message held at once.
It does not move at all now. When the room comes back, `Memory.hold` keeps the window where it
stood, even though that is past the end of the conversation, so the rows the message gave back
are the blank ones under it; the hold lets go when something lands (the new message takes the
blank rows and nothing above it moves) or when the pane is scrolled up past where it stood.
`Memory.stood` carries the frame's own window start from one frame to the next, because the
anchor may be the message that has just gone.

The test is `a_message_that_is_leaving_does_not_move_the_one_above_it`: it draws a frame every
16ms through the whole fade and asserts the message above holds its row on every frame, then
lands a new message and asserts the rows above still hold while the new one fills the gap. It
reads 3, 3, ..., 3 for the whole fade.

The hold also lets go when the pane is scrolled up to read history (`window()` clears
`memory.top` at the bottom and sets it when the window is above the floor, so it is a reliable
"at the bottom" signal), so the gap is not a lid on the conversation. The test scrolls up at the
end and asserts the message above is no longer where it stood.

Still rough: a pane that nobody touches keeps the blank rows, which is the point, but nothing
says so on screen.

And a bigger one, found by writing the test for the middle case: **the rows a message gives back
are held at the end of the conversation, not where the message was.** For the last message those
are the same place and everything above holds still. For a message taken out of the middle they
are not: everything under it slides up into the gap on the first frame, and the blank rows appear
at the bottom instead. `a_message_deleted_out_of_the_middle_does_not_move_what_is_under_it` is the
frame-by-frame proof and is `#[ignore]`d until this is fixed. The fix is to keep the leaving
message in the layout at its own place - drawn veiled, from `memory.going`, where the pieces are
laid out - rather than drawing it at a remembered row and holding air at the end.

## A message deleted out of the middle still moves what is under it

The newest case is right: a message that goes keeps its rows at the end of the conversation
and the window stays where it stood (`talk.rs`, `hold` and `released`). A message taken out
of the middle is not. Its rows are given back as air at the end of the conversation, so
everything under it slides up by the rows it took plus the air that separated it.

What is known about the fix, from four traced attempts:

- The rows have to go back where the message stood, found by the message that came after it.
  A remembered line number from the last frame is not usable: by the time the frame is built
  the message is out of the list and the number points past the end (traced: a splice at 27
  into a 25-row list).
- The count is not just the message's lines. When the message under it was grouped with it,
  the one under becomes the first of its group, loses the air above it and gains a hang, so
  the hole has to cover that air too. Sizing the hole as the successor's previous start minus
  its current start covers both.
- The hole has to outlive the 190 ms fade. If it closes when the fade ends the rows under it
  move then instead, which the test catches.
- Still open: with all of that in place the rows come out one short on the deletion frame.
  The place and the count are right on paper (the going message stood at piece 12, the
  message after it stood at 27 before and 27 after), and the frame shows the leaving line
  drawn on the row of the message under it, so the row is being lost after the hole goes in,
  in the window or in the veil's remembered row. The work is saved as a patch, not committed.
- The test is `a_message_deleted_out_of_the_middle_does_not_move_what_is_under_it` in
  `ui.rs`, ignored with that diagnosis.

## The card's two halves

Your own card (`OverlayKind::Profile`, built by `app.rs` `profile_items`) is a form with two
halves: `app.card_here` is false for the account's own fields (bio, name, picture, pronouns)
and true for the ones this server keeps (nickname, pronouns here). `tab` in `run.rs` asks the
other half and keeps the cursor where it was; the box's title says which half is open and its
hint says tab does it. Sign out is on both, because the way out is not a field of either.
Somebody else's card is unchanged: one card, no halves, no title.

The rows on the server half are named "nickname" and "pronouns" rather than "change your
nickname here": the box already says which half it is, and the long name was being cut to
"change your nicknam…" by the value column (`ui/popup.rs` `rows`), which is worse than a
short name. That is why the card also asks `rows` for two extra columns of label room.

Frames: `janem --dump-frame 80x24 --overlay profile-you` and the same with `--press tab`,
at 80x24 and 140x40, both read. Still to do on this item (roadmap "next" 1 and 2): editing
each field where it sits rather than through a prompt, a picture pasted into the card, and
signing out from the card (which the row already does).

## The line in a popup is typed in, not only appended to (branch `work/agent-ui`, 2026-12-26)

Every popup with a line in it took a letter at the end of what was there and took a backspace off
the end, so a typo three words back was the whole line retyped. The caret is real now: `Overlay::at`
holds where it sits in `Overlay::query`, counted in characters, with the end stored as no caret at
all the way the composer keeps `composer_at`. `Overlay::type_at_cursor`, `erase_before`, `erase_at`
and `move_cursor` do the editing.

- The arrows, home and end walk the line in every popup that has one (`OverlayKind::filters`), and
  delete takes out the character under the caret rather than the one behind it.
- Home and end no longer jump the list to its first or last row in those popups. A card with no line
  in it, a menu, and the action rows still do.
- `ui/popup.rs` `typing_line` draws the block where the caret is instead of at the end of the text,
  so a correction is visible while it is made. `a_filter_is_corrected_where_the_caret_is` covers it.

What is rough:

- The caret counts characters rather than what a character looks like, so an emoji in a filter takes
  several presses to walk past, where the composer's own cursor walks it whole.
- `--press` in a dump can reach the caret (`--press 'g e n r a l left left left e'`), but the block
  is a background colour, so a plain `--dump-frame` shows where the letters landed rather than the
  block itself. `dump_frame_ansi` carries the colour.


A line longer than the card was one of the rough ones here and is not any more: `typing_line` used
to show the end of the line and draw the caret in the dropped part at the left edge, and now it drops
the front only as far as the caret needs, so the block is always among the letters being edited
(`ui/popup.rs`, 9caa505, tested by
`a_line_longer_than_the_card_is_dropped_from_the_front_and_not_from_the_caret`).


## A name picked out of a list goes back to it (branch `work/agent-ui`, 2026-12-26)

Picking somebody out of a list opened their actions and forgot the list, so a name read out of
"who reacted", or out of the people list, was the end of that list: putting the actions away went
back to the message and the list had to be found again. `App::back_to` holds the list a person was
picked out of. `open_person` puts it there, and `close_overlay` puts that list back on the row the
keys were on when the actions are dismissed. Picking an action is a decision, so `pick_overlay`
drops the memory first and the list does not come back over what the pick opened.

What is rough:

- The list comes back as it was rather than as it now is: somebody blocked from their own action row
  is still listed where they were until the list is opened again. read on 31 Dec, and it needs a live
  check before anything is changed: a list built from the snapshot is rebuilt whenever the snapshot is
  (`run.rs` 947-976, which covers the inbox, the thread list, the switcher and the pins, and keeps the
  cursor and the typed filter), but the list put back by `close_overlay` is restored whole from
  `back_to` and never rebuilt. the two lists a person is picked out of are the "who reacted" list, which
  comes from `app.reactors`, and the people list, which comes from the snapshot's members, and neither
  of those drops a blocked person today. whether either should - a person who did react did react, and
  discord keeps a blocked person in a server's member list - is the part that needs a live look rather
  than a guess, so the row is written down here instead of being changed blind.
- One level only. A list opened from a card that was itself opened from a list remembers the one it
  was opened from, not the whole way back.
- The card a prompt was opened from has its own way back (`card_return`), which this does not touch,
  so a prompt opened from a card still returns to the card rather than to a list behind it.


## A gif search that came back with nothing can be asked again (branch `work/agent-ui`, 2026-12-26)

`gif_enter` searched when the words were new and sent the gif under the cursor when they were not,
so a search that came back empty, or that failed on the way home, left a picker with no rows where
enter did nothing at all. Enter now asks the same question again in that case, and the picker says
so under the list instead of the old "type to search".

What is rough:

- It is enter rather than a key of its own. A person who does not read the line under the list will
  press esc and open the picker again, which also works and asks for what is trending instead.
- The words asked for again are the ones on the line, not the ones that failed: typing over them
  before pressing enter asks the new words, which is what the line is for.


## The rows about somebody are one key each (branch `work/agent-ui`, 2026-12-26)

The list that opens on somebody - message them, ignore them, block them - had no keys, so the only
way to a row was to walk down it. Every row is numbered now, one to nine, and a yes or a no keeps
its own letter. The digits already ran a row in that list; nothing was there to run.

What is rough:

- The numbers are positions in the list, not a fixed meaning: the row that is third is three
  because it is third, and a person with fewer things about them has a shorter list.
- Past nine there is no key, because a two-digit key in a list read with the letters around it is
  a guess about what the next press will do.


## The coverage list checked against the code (branch `work/agent-ui`, 2026-12-26)

Two rows of `docs/concord-coverage.md` were older than the code and would have sent a rework after
something that is already there:

- POPUP-021 said a digit votes at once and nothing else. On a poll that takes several answers a
  second digit adds a vote instead of replacing the first (`janem-discord/src/state.rs`, `votes`),
  a digit on an answer already picked takes that vote back, and the line of an answer you picked
  ends "- your vote" (`janem-tui/src/adapter.rs`). What is still missing is only the tick-then-send
  list.
- POPUP-033 said the downloads list is a list of names. Each row says where the file went, why it
  failed, or that it is still fetching, and enter opens the row under the cursor. What is missing
  is how far a fetch has got while it is still running, which needs the fetch itself to report
  progress rather than only its end.

Rows that were checked and left alone: POPUP-025 (the caret moves in the line now, `Overlay::at`),
POPUP-028 (an empty gif search is asked again with enter), POPUP-022 (a name picked out of a list
goes back to it), GUILD-004g (the rows about somebody are numbered).


## The search box can ask the whole server (branch `work/agent-ui`, 2026-12-26)

The box asked the channel being read, as the words were typed, and nothing else. Tab turns it to the
server: the title says "search everywhere", the line under it says enter asks the whole server, and
enter sends the same `Ask::Search` that `/find` sends, so the answer arrives as the list of what was
found. Typing no longer asks anything while it is on, because a search across a server for every
letter is a request per letter.

The channel the box was opened on is kept on `App::search_channel`, because the box is closed by the
time the ask goes out.

What is rough:

- The ask carries the channel it was opened from even when the search is across the server, so the
  box has to have been opened on a channel rather than on a category with nothing loaded. When
  there is no channel to name, the box says so rather than asking.
- Tab is the whole of the scope control: there is no row that says which scope is on, so the title
  is the only place it is written.
- The results of a server search land in the "found" list, not in the search box, so the box closes
  and the list opens over the channel that was being read.


## The downloads list can be emptied of what is done (branch `work/agent-ui`, 2026-12-26)

The list only grows while janem is open, and a row that is saved or failed has said all it is going
to say. Delete takes those off, and says how many went. A row still being fetched stays, because it
is still news. The box's line says what the key does, and with nothing finished to clear the notice
says so rather than the key doing nothing at all.

What is rough:

- Delete was the same key that takes a mention off the inbox, so it meant "off this list" in two
  places with two different lifetimes. it is fixed (9a686b2): this list's key is its own,
  `clear_finished` under `[scope.downloads]`, so it can be moved off delete without touching the
  inbox's, and the file says so. `the_downloads_delete_belongs_to_the_downloads_list` holds it.
- What was fetched is not deleted from the disk, only from the list. The path on the row is the only
  way back to the file.


## A search box opened again remembers the server (branch `work/agent-ui`, 2026-12-26)

The scope lives on the app rather than on the box, so the box was rebuilt saying "search in #general"
while it was still asking the whole server. It says "search everywhere" when that is what it will do,
and tab turns it back. Found while reading the code after landing the scope itself.

What is rough:

- The found list does not say where it looked: a server-wide search and a channel search both open
  the same list under the title "found".


## The found list says where it looked (branch `work/agent-ui`, 2026-12-26)

A search across the whole server and a search of one channel both opened the same list under the
title "found", so a hit from another channel read as a hit in the one underneath. A server search
titles the list "found in this server". The scope is cleared when the box is opened again, because a
search that has not been asked yet has not looked anywhere.

What is rough:

- Only the server says anything: a channel search leaves the plain "found", because the channel is
  the one already on screen behind the list.
- The scope is the words "this server" rather than the server's name, so a list left open while the
  rail moves still says "this server" about the one it was asked from.


## A thread row says what was last said in it (branch `work/agent-ui`, 2026-12-26)

The thread list and the switcher gave a thread a name and the channel it hangs off, so a list of
threads read as a list of names. `ThreadRow` carries the words of its newest message now, filled by
the adapter from the cache, and the row says them after where it hangs off. The id it already
carried stays, because the list is sorted by it and a snowflake sorts without a clock.

What is rough:

- A thread whose newest message is not in the cache says nothing, so a list read before the channel
  has been loaded reads as names again.


## A name typed in letters that are apart is still found (branch `work/agent-ui`, 2026-12-26)

The switcher looked for each word as one piece, so "gnrl" found nothing where "general" was the
channel wanted. A word that is not in the name in one piece is looked for in its letters now, and
those hits come after every name that holds the word whole, so a closer match never sits under a
looser one. The search box's own list does not do this; it is the switcher's filter.

What is rough:

- Letters that are apart match in order only, so "lareneg" finds nothing. That is the rule, not a
  bug, but nothing on screen says it.
- The letters are matched against the name and not the place a row lives, so a thread is not found
  by the channel it hangs off unless the word is in its own name.


## A test that loses its attribute is caught by the suite (branch `work/agent-ui`, 2026-12-26)

Inserting a test above another test's `fn` line takes the `#[test]` that sat above it: the new test
ends up with two attributes, the old one with none, and the old one stops running without anything
failing. That happened eight times in one night of work here, and one of them was reported as landed
while it was not running at all.

`run::tests::every_test_in_this_file_keeps_its_attribute` reads `run.rs` with `include_str!` and
fails when a function written as a test - no arguments, nothing given back, at the top of the tests
module - has a blank line above it rather than an attribute. The suite count moved from 700 to 709
when the eight came back and the guard arrived, which is the number that says they are running.

What is rough:

- The guard reads one file. The other crates' tests are not counted this way, and a sweep of the
  whole tree is a PowerShell one-liner rather than something the suite does.
- A test declared with an attribute other than `#[test]` is not counted, so a `#[tokio::test]`
  written above another test's `fn` line would still take its attribute silently.


## The thread preview is not cut before the row sees it (branch `work/agent-ui`, 2026-12-26)

The adapter cut the words of a thread's newest message at 60 characters before the row was built, so
a card wider than that could not show more of them however much room it had. The row carries the
whole sentence now and the card fits what it has room for.

What is rough:

- Nothing changed on the screen at 80x24 or 140x40, which is what taught the lesson: the card's own
  fitting was the cut all along, so the cap only mattered for a card wider than 140 columns. What
  the row does with words that do not fit beside it is the next section.


## How a picture per row goes in the people list

Built in 7e4dae6 and b707dec: two rows to a person where the pane is 18 cells or wider, a
three cell block with their first letter on both rows, the name after the dot, and what they
are doing on the second row cut at a whole word. The first of the three ways below is the one
that was taken - two line rows - and the letters stay where the pane is too narrow rather
than the row folding back to one line. It has been seen on a screen since: `--focus members`
at 140x40 and 80x24 draws the three cell block, the status dot and the name down the pane
under its owner / maintainer / bot / online / offline headings, with the doing line on the
second row when somebody has one (0921efb). What is still missing is the picture itself: the
block holds a letter, which is the sharp pass.

Read out of the tree rather than guessed at, because the machine was too loaded to build. Every piece
of it already exists; nothing new has to be invented, and the work is the row rather than the picture.

WHERE THE PICTURE COMES FROM. `MemberRow` already carries `avatar: Option<String>`, the hash discord
gave the account. `sharp::face_url("<id>/<hash>")` turns that and the id into
`https://cdn.discordapp.com/avatars/<id>/<hash>.png?size=80` and answers nothing for anything that is
not shaped like one, so a name with a slash in it cannot become a URL. `MessageRow` carries the same
string as `face`, so a message's face and a member's face would be the same request for the same
account.

HOW IT IS CACHED. Three layers, all of them already there. `Sharp::small(url)` remembers, per URL,
whether the picture is `Wanted`, `Here(path)` or `Gone`, and asks for a wanted one exactly once.
`Sharp::ask()` hands out one wanted URL per tick and `Sharp::here(url, path)` records what came back.
On disk it lives in the store's `media_dir()` under a filename made from the URL (`client::small`),
written the first time and never again, and `Gone` means a face that is not to be had is not asked
for a second time. `client::small` only ever asks `cdn.discordapp.com` and returns nothing for
anything else, so a hostile URL cannot become a fetch.

HOW IT IS DRAWN. A face is `FACE = (3, 2)`: three cells wide, two rows tall. `Sharp::face(url, tile)`
gives back a number, and the number rides in the cells the way a picture's does - `Rendered::marked`
puts it in each cell's underline colour as `Color::Rgb(high, low, row)` - so the sharp pass swaps the
tile for the picture once it is on disk, without the row knowing when that happened. Until then the
row draws what it draws today: the two letters on a coloured tile.

WHAT HAPPENS WHEN IT IS MISSING. `face_url` answering nothing, `Sharp::on()` being off (tests), or
`Small::Gone` all leave the letters. Nothing waits, nothing blanks, no row changes height because a
fetch failed.

WHAT IT COSTS. One small picture per visible member with a face, one at a time, 80 pixels square.
Nothing is fetched for a row that is not drawn, because the mark is only made while drawing. A page
of thirty people is thirty files in the same media directory faces and emoji already use.

THE PART THAT IS A DECISION RATHER THAN CODE. A member row is one line today, and a face is two. Two
lines per member halves how many fit in the pane, and the member list is already the tightest one
there is - it has the "18 more, n loads them" row for exactly that reason. Three ways to go, and
somebody has to pick: a member row two lines tall whenever the pane is at least, say, 24 columns and
the picture is here; a one-line block of the picture's average colour for narrow panes, which needs a
new one-row plate in `sharp`; or pictures only in the people list (the popup) and not in the member
pane, which is the list that has room.

THE TESTS THIS WOULD WANT. A member with a hash draws a block three cells wide and two rows tall, with
the number in its cells, and a member with no hash draws the letters. `face_url` is asked for once and
`Gone` stops the second ask. A frame at 80x24, 140x40 and 60x18 with a member who has a picture and
one who does not, so the two heights can be looked at side by side.

## The mute row says whether the quiet is on (branch `work/agent-ui`, 2026-12-26)

The row that opens the mute lengths read "mute for" whether or not the channel was muted, and the
lengths themselves cannot say which one holds: the cache keeps whether something is muted and not
how long for, so no length can honestly claim to be the one. The row says "mute for (muted now)"
when the quiet is on, the way the news levels say "(now)", and "unmute" is beside it either way.

A quiet of a set length says when it ends now: the cache was already keeping discord's end time, so
`Standing` carries it (`muted_until`, in milliseconds) and the row reads "mute for (until 9:42 pm)".
The dump's conversation is muted until half past the hour, so a frame has one to show.

What is rough:

- A quiet that lasts until it is turned off says "(muted now)", which is true and less useful than a
  time. There is no end to print.
- The dump's end time is thirty minutes from whenever the dump is taken, so the picture shows a
  different clock every time. That is the fixture being honest about a clock, not the row.
- The `--dump-frame` picture of this row is outstanding: the release build was still linking when the
  work was committed, and the test that draws the frame and looks for the words is the only check on
  it so far.

## The rooms somebody can be moved to are a step of their own (branch `work/agent-ui`, 2026-12-26)

The list about a call had a row for every room in the server - "move agneya to study", "move agneya to
the desk" - so a server with six voice channels put six rows in the list before anything else. One
row, "move agneya", opens the rooms now, and the room they are already in is left out. `move_rows`
builds them from the person the keys are on, the same way `mute_rows` and `news_rows` do.

The rows about somebody in a call are built before the channel's own number is asked for: they are
about the person, not about the channel, and a channel whose id is not a number used to hide them.

What is rough:

- `disconnect agneya` is its own row above "move agneya" and stays that way: one drops the call and
  the other does not, and folding them together would put a destructive choice inside a list of
  places. That is a decision, not a gap.
- The rooms list is every voice channel in the server, so a server with twenty of them is a long
  step with no filter box. Nobody has asked for one yet.

## The call card closes on the key it says it does (branch `work/agent-ui`, 2026-12-26)

The card that shows how loud each person in a call is says "esc close" in its own hint, and escape
did nothing: `call_audio_key` knew the volume, mute and leave keys and answered every other key with
nothing, so the box stayed up over everything. It asks the keymap for the dismiss key first now, so
escape closes it, and a rebound key closes it too.

What is rough:

- Nothing else in that card was checked against its hint. The hint is a line of text and no test
  compares it to what the keys do.

## A thread's levels are a step of their own (branch `work/agent-ui`, 2026-12-26)

"tell me everything here", "tell me mentions only" and "tell me nothing" were three flat rows of the
list about a thread or a post. One row, "tell me when it moves", opens them now, with the level that
holds marked "(now)", and escape goes back to the thread's own list. `about_here` is the one place
that works out which thread or post the keys are on, and both the list and the step read it, so the
second step cannot drift from the first.

What is rough:

- "tell me when it moves" is the same row over a thread and over a forum post, where "tell me when
  this post moves" would read better. Nobody has decided whether a post should be called one.
- The row says nothing on screen about the level that holds: the "(now)" is inside the step, so the
  first list looks the same whatever the thread is set to. The server's rows have the same gap.


## The news levels are a step of their own (branch `work/agent-ui`, 2026-12-26)

"notify me of everything", "mentions only" and "nothing" were three flat rows of the server's list.
One row, "notify me", opens them now, and the level discord holds says "(now)" beside it. `news_rows`
builds them, and escape goes back to the server's list the way it does from the mute lengths.

What is rough:

- The mute lengths do not say which one holds, and they cannot: the cache keeps whether something is
  muted and not how long for, so the row that opens them says "(muted now)" instead. Keeping the end
  time would let the row say when the quiet ends, which is what a reader wants.
- The thread's own levels ("tell me everything here" and the rest) are still flat in the list the
  thread's rows come from. They are the same shape and could take the same step.


## Escape from a second list goes back a step (branch `work/agent-ui`, 2026-12-26)

A second list opened from a row of the first one put itself away with escape like any other box, so
the list it came from was lost and the row had to be walked to again. `close_overlay` already put
back the list something was picked out of; what it did not put back was that list's own rows, so a
list restored that way would have picked out of the second list's rows. `App::back_chores` holds them
now, `pick_overlay` keeps them as it dispatches, and a restored list of rows gets its own back. This
is the shape every second-step list takes: the mute lengths are the first, the news levels next.

What is rough:

- One step of history, not a stack. A list opened from a list opened from a list would come back to
  the second one only.
- The cursor comes back on the row that was picked, not where it was before: the row is the thing
  the person was last looking at, which reads right here and would not in every list.


## The mute lengths are a step of their own (branch `work/agent-ui`, 2026-12-26)

The do-what list carried six "mute for ..." rows and an "unmute", so seven of its rows were the same
decision at different lengths and everything else sat under them. One row, "mute for", opens the
lengths in the same box now, titled "mute for": 15 minutes, 1, 3, 8 and 24 hours, until unmuted. The
list is built by `mute_rows` about whatever the keys are on - the server when the rail has them, the
channel otherwise - so the second step does not need to remember what the first one was about.

What is rough:

- It is the same box twice rather than a menu beside a menu. Escape from the lengths goes back to the
  list the row came from, which is the next section.
- "unmute" is still offered when nothing is known about the channel, because `as_it_stands` leaves
  rows in when the standing is missing. That is the old rule and it reads oddly next to one row that
  always opens.
- The news levels are a step of their own now: `news_rows` builds "everything", "mentions only" and
  "nothing" behind the one row, with the level that holds marked "(now)", and a test holds that the
  first list does not carry them. This bullet said the opposite until 30 Dec.


## A post is called a post when it is deleted (branch `work/agent-ui`, 2026-12-26)

A post in a forum is a thread underneath, and the do-what list called it one: "delete the thread"
over something the person thinks of as a post. `chores` knows when the keys are on a post, and the
row says "delete the post" there. The question that follows it says the same words, because it is
built from the row.

What is rough:

- Only that row changed. "close the thread", "lock" and "pin in the forum" still say thread where a
  reader might expect post, and nobody has decided which of those are wrong.
- The list's title names the channel, which for a forum is the forum's own name only when the
  channel list was read from discord. A dump of the forum fixture reads "do what to general",
  because the fixture leaves the channel's name as it found it.


## A shut post says so on its tile (branch `work/agent-ui`, 2026-12-26)

A forum tile drew its title, its picture and its tags, and nothing said a post was locked or closed,
so a post nobody could write in looked like any other. The tile's last row says "locked", "closed" or
"closed and locked" before the tags now, in the quiet colour, with the tags cut to what the mark
leaves. It reads `App::standings` by the post's id, the same map the do-what list reads.

A pinned post says "pinned" the same way, and a post that is both says "pinned, locked".

What is rough:

- The marks and the tags share one row, so a narrow tile shows the marks and cuts the tags. The
  marks are what stay because they are the thing a reader cannot find out any other way.
- Two marks and a tag in a 60 column tile leaves room for very little tag: the row is cut at the
  tile's edge rather than wrapped.
- The dump's `--forum` fixture pins the first post and locks the second so a frame has both to
  show; the snapshot itself carries no standings.


## Four coverage rows were older than the code (branch `work/agent-ui`, 2026-12-26)

Read against the source rather than taken on trust:

- CHAN-005h said "mark as read" was only offered when something was unread. `chores` pushes it for
  every channel that is not a category, and `as_it_stands` has no arm that takes it away.
- GUILD-004c and CHAN-006 said three hours was missing from the mute lengths. It went in with the
  rest of them earlier tonight, in the one closure both lists are built from.
- POPUP-025 said ctrl+c did not quit janem while the switcher was open. `handle_key` answers it
  before the box, the leader window or the chord is looked at, and a test holds it there.

The coverage doc says what the code does now; nothing in this commit changes the program.


## The rows about a person name the person (branch `work/agent-ui`, 2026-12-26)

`open_person` builds the rows about somebody - message them, ignore them, block them - and titled the
box "do what" like every other list. It names the person now: "do what to agneya". `open_person` is
public and exported so a dump can open it the way the app does, and the dump's row-actions fixture
used to write three person rows out by hand; it calls the real opener now, so a frame of that list is
the list a person sees rather than a copy of it.

What is rough:

- ~~The dump takes the first person in the member list, which in the demo snapshot is the account
  holder, so its frame reads "do what to aarav".~~ Fixed in d5a8da7: the fixture takes the first
  person who is not the account holder, and falls back to the first one only when there is nobody
  else. A person's own rows are a real list; they are just a duller thing to look at than somebody
  else's, which is why the frame shows somebody else.
- The title shows what the row showed: a row carrying a nickname gives a card that says the nickname,
  and a row carrying a username gives the username. That is the decision, not an accident - the card is
  about the person as they appear in that list, and a name that changes between the row and the card is
  the surprise.


## The do-what list says what it is about (branch `work/agent-ui`, 2026-12-26)

The same rows mean different things over a server, a channel and a thread, and the box was titled
"do what" over all of them. `open_chores` names its subject now: the thread being read, or the server
when the rail has the keys, or the channel. It reads "do what to sleepy" over a conversation and
"do what to hack club" over the rail.

What is rough:

- The rows about a person name the person too, from `open_person`, which is the next section.
- ~~The title is one line and the hint sits beside it, so a long channel name pushes the hint onto a
  line of its own in a narrow card.~~ That is the design, not a leftover: `ui/popup.rs` shares the
  row while the two fit and gives the keys one of their own when they do not (`stacked`), so the
  narrow card is the case working rather than failing.

For whoever dumps frames: the demo snapshot's channel ids are letters ("c1"), and the channel rows
are built from the numeric id, so a dump with the keys on a server channel says "there is nothing to
do to this". The conversation state is the one to dump for those rows.


## A list longer than nine says what its numbers are for (branch `work/agent-ui`, 2026-12-26)

The row numbers in this list run one to nine, so the tenth row carried no number and looked like it
could not be picked. The box says "1 to 9 pick" in front of what enter and escape do when the list
is longer than nine, and says nothing extra when it is not.

What is rough:

- ~~The tenth row is still picked by walking to it and pressing enter, which is one key more than the
  rows above it.~~ Fixed in c6b7a86: the tenth row carries nought, the key a poll's last answer already
  takes, and the hint says "1 to 9 pick, 0 the tenth". Two digits would have needed a second keypress
  of its own; this needed none.
- The line is the widest this box draws: at 60 columns it takes the whole width under the title and
  there is no room left for anything else to be said there.


## The mute lengths include three hours (branch `work/agent-ui`, 2026-12-26)

The quieting rows went 15 minutes, an hour, 8 hours, a day, until unmuted. Three hours is in the
list now, between an hour and 8 hours, on the channel and on the server both.

What is rough:

- ~~The list is ten rows on a conversation, and the numbers beside them stop at nine.~~ The tenth row
  carries nought since c6b7a86, so all ten are one key away.
- There is no submenu, and that is the decision rather than a gap: discord puts the lengths behind one
  row and janem spreads them out flat. Every menu in janem is flat, and one nested submenu would be the
  only exception in the app; in a keyboard TUI the flat list is also fewer presses. Recorded here so it
  does not come back as a bug.


## A conversation row says whether it closes or leaves (branch `work/agent-ui`, 2026-12-26)

Closing a direct message and leaving a group are one call to discord, so the row said "close the dm,
or leave the group" and made the reader work out which applied. `chores` reads the party of the
conversation being read now: more than one other person in it and the row says "leave the group",
otherwise "close the dm". It still asks before it does it.

What is rough:

- The count is of the party, which is the recipients of the conversation, so a group of two people
  and the account holder reads as a group and a one-to-one reads as a dm. A conversation discord
  has told us nothing about reads as a dm.
- The demo fixture for a dm listed the account holder among its recipients, which made the first
  frame of this read "leave the group" about a one-to-one conversation. It lists only the other
  person now.


## A preview that does not fit beside the row is said under it (branch `work/agent-ui`, 2026-12-26)

`list_rows` in `ui/popup.rs` already knew how to say a value under its label, which the member card
used for a long line. A thread row's preview goes the same way now when it is wider than half the
card: the words are wrapped under the name over up to three lines rather than cut to one. At 60x18
the whole sentence reads over four wrapped lines inside the card; at 80x24 over three; at 140x40 and
200x50 over two. A preview that fits beside the name is still said there.

What is rough:

- Three lines is the cap. A preview longer than that in a narrow card still stops without the rest
  of the sentence and without saying there is more.
- A list mixes the two placements, so two rows can be different heights for no reason a reader can
  see. Whether every preview should go under the name is a design call nobody has made.

## A picture per person in the list of people

landed on `work/agent-ui`. the list of people is two rows to a person when the pane is 18
cells or wider: a three cell block on both rows with their first letter in it, the presence
dot and then the name, and what they are doing on the second row beside the lower half of
the block. under 18 cells it draws exactly as it did, one row and no block.

the block is marked the way a message's face is marked - its six cells carry the picture's
number in their underline colour - so the sharp pass puts the real avatar in once the frame
is done. until then, and for anybody with no avatar, the letter stays. nothing waits, and no
row changes height when a picture lands.

the block has no ground of its own. a filled box round every person in a pane drawn on one
ground reads as a column of boxes, and the test that says nothing is filled but the panels
holds it to that.

not verified on a screen. the release binary on this machine is older than the mute-until
change and the machine is out of paging file (os error 1455 while linking the debug test
binary), so nothing since 6e4f730 has been seen in a frame. the suite last ran 722 of 723,
the one failure being the doing-line assertion this change then moved to three cells of
indent; that rerun could not link.

### and the doing line gives way at a word

in the same list, what somebody is doing is now cut at a word boundary rather than in the
middle of one, and if the verb is all that fits the verb goes and the thing itself is shown:
"playing Rocket League" in a ten cell pane is "Rocket...", not "playing..." and not
"playing Rocket Le". a word cut in half reads as a fault in the drawing, and the verb on its
own says nothing.

## The question says what it is about

leaving a server, leaving a group and closing a dm all asked "leave the server?" with the
name nowhere in it, and the two answers were "no" and "yes, leave the server". the question
now carries the name of the thing: "leave the server Wintergarden?", "leave the group the
homelab?". a question with no name in it is the one people answer without looking, and it
was the only confirm in the app that named nothing - blocking already said "block wren".

the name comes from the row that is selected, not from the action, because the action
carries an id and the id is not what anybody calls the place.


## The right button works on people too

a right click on a message opened its list of actions and a right click on a person did
nothing at all - the handler stepped over the member pane on purpose, because there was no
menu to open there. there is one now: the same list enter opens on a person, reached without
having to put the keys on them first.

what a double click does has not changed. on a message it replies, which is what it was
written to do, and the code says so where it happens. the coverage row now says that plainly
instead of listing it as missing.



## A list over a form, without the form going away (planned, not built)

Discord keeps the card on screen under the list you open from it: you pick a colour and the
card is still there behind it when the list closes. janem does not. `App.overlay` is one
slot, so opening a list from the profile card replaces the card, and the card comes back
afterwards only because `App.card_return` remembers which row it was on and `return_to_card`
reopens it. The form is gone while the list is up, and escape from the list closes to
nothing rather than to the form.

What is already there to build on:

- `App::open_overlay` sets the one slot. `App::return_to_card` reopens `OverlayKind::Profile`
  and puts the cursor back on `card_return`'s row, so the coming-back half works.
- what is behind a popup is already dimmed by the frame: `sharp.rs` takes the paper and how
  far a popup has dimmed the room, and `App` keeps how far (`app.rs` "how far a popup has
  dimmed what is behind it, this frame"). So a form drawn under a list does not need a new
  way of being quiet; it needs to be drawn.
- the prompts that a form opens are one run of them: `app.rs` 2944 to 3102, the picture, the
  pronouns, the nickname and the name, each `open_overlay(OverlayKind::Prompt)`.

The shape that fits: an `under: Option<Box<Overlay>>` on `App`, set when a list is opened
from a form and cleared when the list closes. The frame draws `under` first with the room
dimmed, then the list over it. Escape pops back to `under` instead of closing to nothing,
and picking a row pops back and applies the choice, which is what `return_to_card` does
today with less on the screen.

That is a change to the one-slot assumption, so it is worth doing when the machine can build
and a frame can be looked at: three overlays in the app already assume they are alone.



### and a list opened from a form comes back to the form

escape from the colours, the theme, a choice or the looks puts the list away and leaves the
form somebody was in - the settings or the card - rather than closing to the room. it is the
same `back_to` slot the person menu already used, opened up to the lists a form opens, and
the row filter in `close_overlay` widened to match.

what it is not: the form is not drawn behind the list. the two boxes are the same size and
sit in the same place, so drawing the settings under the colours changes nothing anybody can
see, and drawing it in the other cases - a list under a person's card - would put a list
behind a card. the plan section above is still the plan for that half.


### the settings list says which part you are in

twenty six rows in one column with nothing to say where one part of them ends and the next
begins. the rows were already sorted into groups - `settings_group` in `tui/app.rs` says which
group each label is in and where that group comes - but nothing told the box where a group
starts, so it drew one flat list.

it says now. the settings overlay fills `Overlay::groups`, the same field the switcher uses
for its "here" and "people" headings, and the box draws a name over the first row of each
group: you, look, messages, sound and alerts, keys, about. nothing is added to the list of
rows, so the keys never land on a heading and the count is still 26.

the first attempt added heading rows to the list instead, and they all fell into "about",
because `settings_group` has no case for them and sorts what it does not know to the end.
that is what a frame is for: it built, it passed its tests, and it was wrong.


## One click opens, unless it is told not to

a click on a server, a channel or a person opened it, always, and the coverage doc called
that out as a setting Discord has and janem did not. There is one now, in the settings under
"messages": with it on a click goes in, which is what janem always did; with it off the first
click only puts the cursor on the row and the second click, or enter, opens it.

The second click is the double click that already replies to a message, so the two fit
without another timer: the first click picks, the second does what enter does there.

It is `settings.one_click`, true by default so nothing changes for anybody who does not go
looking, and it is read from the config file as `one_click`.


## It opens on the server you were in

Nothing kept which server was open: every run started on the first one in the rail. Now
`ui.last_guild` is written whenever a channel is opened in a server - the same moment the
channel itself is remembered - and the first time the list of servers arrives, the app opens
on the one that was saved. It is asked once and only once, so a server that is no longer in
the list leaves the cursor where it was instead of dragging it back all run.

Two things worth knowing. The restore lives in the refresh loop, so a frame dump never runs
it: this one is held up by its test, not by a picture. And remembering happens when a channel
is opened rather than the instant the rail is stepped through, which is what the channel
memory already did, and it means stepping through servers without opening anything does not
count as being in them.


## The debug box shows the log

The log is a file, written only when `JANEM_LOG` names one, and the box that says what janem
thinks did not mention it. It does now: after the facts it lists the last eight lines, read
once as the box opens rather than on every frame. With nothing being written it says so, and
with a file that cannot be read it says that instead of failing to open.

The lines are the ones `discord/diary.rs` already takes care to write plainly: nothing
somebody said, no name, no long number.


## The bars that breathe were already there

SHELL-013 said loading was not drawn. It is: `nothing_said` in `tui/ui/talk.rs` draws seven
bars of uneven length, each a little out of step with the one above, breathing on
`motion.breath`, whenever the connection is not ready and the channel has nothing in it. The
row was written from the outside - nothing on a normal screen shows it, because the only
state that draws it is a conversation that is empty *and* not connected.

What was missing was a way to look at it, so there is one now: `--state loading` in the dump
fixture empties the conversation and puts the connection back to reconnecting. Framed at
80x24, the seven bars are there.


## Offline is a state, not an ending

SHELL-006 said janem did not stay open and say it was offline. It does all of that already: the
foot carries `offline: <reason>` in the danger colour, the conversation says
`offline - nothing new will arrive`, the people list says `presence is old` rather than drawing
stale dots as if they were live, and a send keeps the words in the box and says it is not
connected. Framed at 80x24 from `--state offline`.

What was genuinely missing was a test that the window keeps its contents and its keys when the
connection goes, which is the first half of the row and the half a person would notice. It is
there now, and it failed first on the wrong assertion: `j` in the message list does not move
`message_index` in that fixture, so the test now checks that tab still moves the focus, which is
what "not stuck" actually means.

the frame is from `--state offline`, and since 1 Jan that is a state a real run reaches:
`ConnectionState::Offline` is set when no connection has got through for five minutes
(`OFFLINE_AFTER` in `client.rs`, arriving on the gateway's `Disconnected` signal as
`failing_for`, dd6bb17). the retrying does not stop when it says offline, and a connection that
gets through puts it straight back to ready. so the two strings above and this frame are drawn
from something a person can be in, and nothing on the drawing side had to change for it.


## A mute with no end time read as no mute

`standing()` keeps a mute as `Option<Option<DateTime>>`: the outer one is whether the channel is
in the list at all, the inner one is when the quiet ends, and an inner `None` means until it is
undone. It was read with `.copied().flatten()`, which collapses "muted until I say otherwise"
into "not muted" - so the ordinary mute, the one with no timer, came back as `muted: false`
while `is_unread` correctly kept the channel quiet. The row that shows a mute, and anything else
asking `standing()`, disagreed with the list beside it.

Found by running `cargo test --workspace` for the first time since the examples broke: the
discord crate had a failing test for it that nothing was running.


## The form is drawn under the list, and the narrow case is not settled

A list opened from the settings or the card already kept the form: `App.back_to` holds it, and
`close_overlay` puts it back, so escape returns to the form. What it did not do was *show* it -
the frame drew one overlay, the list, and the form was invisible until the list closed.

Now the frame draws `back_to` first, dimmed a further step, then the list over it, and the list
is a box over the form rather than a drawer across it, so the form shows round it. At 140x40
that reads: the colour list in the middle, the settings rows still there below it.

The pick had to change as well. `pick_overlay` closes the overlay before it dispatches, so by
the time the settings row opened the colour list there was nothing left to keep; the form is
now kept there, by the same rule `open_overlay` already used for a list opened without a pick.

**Not settled:** at 80x24 the pane is too narrow for a list beside a form. The list sits over
it, the form's edge shows down the right, and two stray border glyphs are left at the far right
that I have not accounted for. The frame is in `fU80e.txt`. Whoever picks this up should either
make the narrow case a plain drawer again or work out what is drawing at the right edge.


## The narrow case, settled

The two glyphs at the right of the 80x24 frame were the form's outline drawn one column past
the list's: both boxes were nearly the same size, so the frame showed two outlines a column
apart, which reads as a border gone wrong. The form is only drawn now when the list is a box
beside it rather than a drawer across the pane, so a narrow terminal gets one clean box and a
wide one gets the form under the list. Framed at 60x18, 80x24, 140x40 and 200x50.


## The talk key is pressed in the app now, and GUILD-005 was already there

POPUP-015 said the talk key could only be changed by editing `keymap.toml`. There is a `talk key`
row in the settings now: it opens a box that says what the key is, takes the next key pressed as
the answer, and writes the keys back to `keymap.toml` through `Keymap::save`. The file is still
the one place the keys are kept; it is just no longer the only way to change one. Escape leaves
it as it was. Nothing else can be reached while the box is asking, because the key that is
pressed is taken before it can do anything else.

GUILD-005 was already done and the row said absent. The level is discord's rather than the
config's - `apply_quiet` and `take_level` read it back, `Chore::ServerNews` writes it, and
"notify me" lists everything, mentions only and nothing with the one that holds marked "(now)".
`the_news_levels_are_a_step_of_their_own` had been testing it all along.

**Not done:** no frame of the asking box yet. The dump's press sequence to land on the row is
not right - the settings list is longer than the box, and the row sits under "keys" near the
bottom, so counting `j` presses by hand has twice landed on the wrong row. The test proves the
behaviour; the picture is owed.


## The key that closes a box cannot be taken away

An empty list in `keymap.toml` turns an action off, which is right for anything except the key
that closes a box: a file with `dismiss = []` left a client where a popup could not be put away.
That one is put back, with a warning that says why, and a key that fires two bindings is still
named in a warning rather than left to win quietly.

## The talk key refuses a key that is taken

Pressing a key that already does something as the talk key would leave both jobs on one key,
and the second one silently - a talk key that also moves the list costs a conversation. It is
refused now, with a notice that says so, and the key that was there stays. The test presses
the key, checks the refusal and checks that the list still moves on the same key.

## The viewer was already full screen

POPUP-016 asked for a full screen toggle. There is nothing to toggle: `draw_picture` is handed the
frame's own area rather than the pane, so a picture already covers the window, with the status
line left alone so the connection and the clock stay readable. Framed at 80x24 with
`--overlay viewer`. z is the fit/zoom toggle and was already bound.

## A pin asks first

Pinning a message put it at the top of the channel for everybody in it and said so afterwards.
It asks now: the row opens the same question the other destructive rows use, with no under the
cursor and the action held until it is answered. Unpinning puts it back and still goes straight
through, because undoing something does not need a question.

## The asking box, corrected

The last paragraph here said the talk-key box did not survive a frame and that the tick was
closing it. That was wrong, and it was wrong because of how I read the dump: the box is drawn
in the bottom rows of a 40-line frame and I was printing rows 15 to 30. The box was there the
whole time. There is no tick problem and no owner flag needed.

It reads, at 140x40: `the talk key   press a key   esc keeps it`, a line under it holding
`ctrl+t`, and at 80x24 the same. The hint was one word too long for a narrow terminal - it read
`press the key you want   esc keeps the one there` and the front of it was cut at 80 columns,
leaving only the escape half, which reads as if escape were the only thing to do. It is
`press a key   esc keeps it` now, and both sizes show all of it.


## The arrows were already the movement

SHELL-018 said the arrows were not the fixed movement and that ctrl+n and ctrl+p were not other
actions. Both halves are the other way round in the code: `MoveDown` and `MoveUp` are on down
and up in the defaults, and inside a line being typed in the arrows walk the suggestions, so
they move wherever the keys are. ctrl+n opens the settings and ctrl+p the switcher, so neither
is a second way to move.

Three tests had been covering it: the two arrow tests in `run.rs`, and the keymap's own
defaults test, which asserts down is `MoveDown`.

Left alone: SHELL-013a still reads absent, with the note "there is no such figure to keep
still", which reads like a verdict rather than work. It should be judged against the inventory
line before it is called either way.


## q puts a list away

`q` is the quit key, and it was quitting with a popup open too - a stray q over a list ended the
session. A list that takes no letters now closes on q instead, and a box that takes them (the
search box, a prompt, the gif picker) keeps the letter for what is being typed.

This is the "q to close" half of POPUP-001. What is left of that row is the dimmed rows and
leaving out what does not apply.


## A faint row is two kinds, and says which

POPUP-001 and GUILD-008 both wanted rows that cannot be picked to stay in the list, faint, rather
than disappear. There are two reasons a row is faint and the notice now names which: "that is what
it already is" for a row that would change nothing, and "only a moderator can do that to this
thread" for a row the account may not use at all. `why_not` decides the second, asking only about
the thread under the keys; `as_it_stands` carries the reason out of the row list, `App::dim_chores`
holds the words and the reason together, and `pick_chore` gives that reason as the notice.

A faint row is still reachable with the cursor, so it can be read before it is refused. The
faintness is a colour, and a text frame prints characters only, so it is proven by tests that read
the drawn cell and the reason (`a_dimmed_row_can_be_read_but_not_picked`,
`a_row_the_account_may_not_use_is_offered_dimmed_with_the_reason`, and the style test in
`ui/popup.rs`), not by a dump.


## The thread list says how much, who, and what people made of it

CHAN-012 wanted the tags, the reactions and both counts on a thread row. A thread channel carries
`message_count` and `member_count`, which the model used to throw away; it keeps them now, and the
row says them between where the thread lives and what was last said in it: "unread in #general, 14
messages, 3 people, 4 reactions. the homelab box is back up, finally, moved to the other switch".
A post in a forum also says its tags by name, resolved out of the forum's own tag list, in
brackets: "tagged [ship it]". The reactions are the newest message's, summed across emoji, from the
message the row already reads for its last words.

Two things a frame taught here. The counts ran straight on into the last words when the row
wrapped, because two spaces vanish at a wrap, so the facts now end in a full stop. And the tags
needed brackets for the same reason: without them "tagged ship it a card from a bot" read as one
tag.


## Keys: w, x, and a chord, and what the letters cost

Following the thread under the keys is `w` (the row that says "tell me when it moves"), hushing the
server or channel is `x` (it opens the same lengths the row list opens), and closing the thread is
`ctrl+x t`. Three things worth knowing before adding another key:

1. the plain alphabet is full. m is mute, h is half a page, b is back, z folds, c is the composer.
   the keymap refuses a duplicate loudly, which is how each of those was found.
2. a leader letter is not a key of its own. `every_binding_has_a_default_key` wants a plain key or a
   chord, so a binding that only lives in the leader window counts as unreachable.
3. a chord needs naming twice: once in the `chords` table in `Keymap::defaults`, and once in the
   chord dispatch in `run.rs`, which answers "has no chord yet" until it is given an arm.

The keys overlay is a list you type into, so the frame that shows any of this is the overlay with
the words typed: `--overlay keymap --press 'c l o s e'` shows "ctrl+x t  close the thread under the
keys".


## Your own card has a chord of its own (branch `work/agent-ui`, 2026-12-28)

Your card was reachable only from your own row in the member list. It is `ctrl+x p` now: a chord,
because the plain alphabet is full. It opens the same card `enter` opens on yourself - the cursor is
put on the member the account is, the keys move to the member list, and `Action::OwnProfile` asks for
the profile the way that path asks for it, so the bio and the pronouns are there rather than empty.

A server that has not said which member you are says so in the notice rather than opening somebody
else's card. That is the one case a click cannot reach, because a click always has a row under it.

Three places had to learn the binding, and the second one was found by a test rather than by me: the
`chords` table in `Keymap::defaults`, the chord dispatch in `run.rs` (which answers "has no chord
yet" without its arm), and the palette, where `the_palette_lists_every_action_the_keymap_offers`
refused to pass until the row was there.

The frame is the keys overlay typed into: `--overlay keymap --press 'c a r d'` reads

    you
    ctrl+x p    your own card, and...

and the card it opens is `--overlay profile-you`, framed at 80x24 and 140x40.


## A poll is ticked in a list (branch `work/agent-ui`, 2026-12-28)

A poll that takes several answers had nowhere to tick them: the digits voted one at a time. The
answers are a list of their own now, `OverlayKind::Poll`, opened from `vote on the poll` in the
message's actions.

space ticks the row under the cursor and the list stays up, because the ticks are the point and one
press should not put it away. The tick is drawn on the row - `[x] ship it`, `[ ] ship it later` -
rather than described, since the tick is the whole of the state. The last row counts what is ticked
and says `send 2 votes`; sending it is one command per answer, because discord takes a vote on one
answer at a time and a poll that takes several counts them all.

Two things are decided in the code rather than on the screen. The list starts with nothing ticked,
so an answer ticked for an earlier poll cannot ride along with this one. And the list built for a
message with no poll says so, rather than offering an empty list to tick.

The frame is `--overlay poll` at 80x24 and 140x40: the dump state carries no poll, so that branch
gives the message under the cursor three answers and ticks two of them, which is what puts the rows
and the count on the screen together.


## The card's picture prompt takes a pasted path (branch `work/agent-ui`, 2026-12-28)

POPUP-018 was stale. Its three missing pieces were all there: the card is a form with two halves and
`tab` asks the other one, `sign out` is a row of it, and the picture prompt takes a pasted path. What
was missing was the proof, and the line that mattered is that a prompt is a box a paste lands on:
`OverlayKind::filters` includes `Prompt`, so a paste puts the path on the prompt's line rather than
dropping it, and the line break a copy leaves behind is taken off by `run.rs` `paste`.

What cannot be pasted is the picture itself. The terminal clipboard carries text - `clipboard.rs` is
osc 52 - so a picture reaches the card as the path to one, which is what the prompt answers with and
what `App::avatar_data_uri` reads. That is a limit of the clipboard rather than a missing piece, and
it is written into the row so nobody looks for it again.

The test is `a_pasted_path_lands_on_the_picture_prompt_and_is_the_one_that_is_read`: it opens the
prompt the card's `change your picture` opens, pastes a path that does not open, and checks that the
path landed on the line without the line break, and that the prompt asks again with that path still
on the line to correct. A first run of it asserted the notice instead and failed: the reason is drawn
in the box by `again`, not in the notice, so the test was asking the wrong part of the screen.

There is no frame for this: a dump cannot paste, so the proof is the test.


## A channel's threads hang under it (branch `work/agent-ui`, 2026-12-28)

A channel with threads said only that it had them, in the badge on its row: the count without the
conversations. `ui/side.rs` `channel_list` draws the threads under their channel now, the way it
already draws the people sitting in a voice channel under that one.

Three things were decided while drawing them.

1. They are branches, not rows the keys land on (`Row { inert: true }`, the same shape the air
   between sections uses). The thread list is where a thread is picked from, and a branch that took
   a step would make walking the channels slower for something nobody pointed the cursor at.
2. Three at most, and `and N more` past that. A list of nine threads under one channel stops being a
   list of channels.
3. The unread colour is on the branch, so a thread that moved says so where it hangs rather than
   only in the count above it.

CHAN-001 stays partial: a branch cannot be opened yet. Making one openable means the cursor has to
be able to sit on it, which is the step that was deliberately left out of this one.


## A branch is not a step, and T is every thread (branch `work/agent-ui`, 2026-12-28)

Two ways of getting from a channel to the threads hanging under it were tried and both were thrown
away. They are written down so the next hand does not spend the same hours.

1. **Stepping onto a branch with j and k.** Down from a channel was its first branch, and up from a
   branch was the channel. Four tests said no at once: `somebody_who_is_writing_can_still_go_somewhere`
   and `what_is_in_the_box_never_follows_into_another_channel` expect one press of j to reach the next
   channel, and the mock has a thread under every text channel, so every walk became two presses.
   `no_key_is_silent_in_any_state` caught the other half: a step that lands on a branch returns
   nothing, and a key that does nothing silently is what that test exists to stop.
2. **`T` narrowed to the channel under the keys in the channel list.**
   `the_thread_browser_lists_every_thread_and_says_where_each_one_lives` says what the key means:
   every thread in the server, from wherever it is pressed. Narrowing it by where the cursor happens
   to be makes one key mean two things.

What stays: the branches are drawn (`69b3fd4`), and the header's thread count still opens the list
narrowed to the channel being read - a narrowed list belongs on a number that names one channel, not
on a key that means all of them.

What is still open on CHAN-001: a branch that opens its own thread. The shape that is left is a click
on the branch, the way a click on a person sitting in a voice channel joins that call: the branches
are rows, and a click is the thing that does not cost the keys their speed.


## A branch opens its thread on a click (branch `work/agent-ui`, 2026-12-28)

The branches were drawn and nothing could be done with them. A click on one opens the thread it is,
the way a click on a forum's post reads the post and a click on somebody sitting in a voice channel
joins that call: a thread is a channel of its own, so opening one is `Action::SelectChannel` with the
thread's id.

The branches get a table of their own, `App.thread_rows`, built in the same shape as
`App.channel_rows`: a row is where the branch was drawn, and the click handler asks the branches
first because a branch has no entry in the channels' table at all. That order is the whole of it - a
branch row that fell through to the channel table would open the channel it hangs off, which is the
wrong conversation by one level.

The keys keep their speed. j still reaches the next channel in one press, which is what four tests
said when stepping onto a branch with j and k was tried earlier tonight; that attempt and the `T`
one are written up above. A click is the gesture that costs the keys nothing.

The test is `a_click_on_a_thread_branch_opens_that_thread`: it draws the frame, reads the row the
table put the branch on, clicks it, and checks the action is that thread. There is no frame for the
click itself; what the frame shows is the branch, which `69b3fd4` already framed at 80x24 and 140x40.


## The keymap has scopes (branch `work/agent-ui`, 2026-12-28)

An overlay's own keys were read inline in `run.rs`, with `if kind == OverlayKind::Inbox` in front of
them, so the keymap could not list them and the file could not move them. They carry a scope now:
`Binding::scopes()` names the overlays a binding belongs to, `OverlayKind::scope()` names the overlay,
and `Keymap::lookup_in_scope` reads a key only while that overlay is open. The same key can mean
something else out in the lists, which is what a scope is for.

The first one is `ForgetRow`: delete in the inbox, which used to be an arm in the overlay's key
match. It is a binding now, with `&["inbox"]` as its scope, a plain `Delete` for its key, and the
dispatch it had before.

Two things about the file. A scoped binding is written in its overlay's own table -
`[scope.inbox]` then `forget_row = ["delete"]` - and not among the keys that work everywhere, because
a key that only fires with a list open would be a lie in that table. `from_toml` reads that table back
and refuses a binding filed under an overlay it does not belong to, so a typo is said out loud rather
than silently doing nothing.

The scope lives on the binding (`&'static [&'static str]`) rather than in a map inside the keymap,
because which overlay a key belongs to is a property of the binding: a new scoped key is one line, not
two places to keep in step.

What is not done: the rest of the inline overlay keys - the poll list's space, the profile's tab - are
still arms in the overlay's key match. They become scoped bindings the same way, one at a time.


## The poll's space belongs to the poll's list (branch `work/agent-ui`, 2026-12-28)

The second of the inline overlay keys to get a scope. Space ticks an answer in the poll's list and the
list stays up, and everywhere else it is still the leader window - which is why it could not be a
plain key: the plain alphabet and space are both spoken for.

Three things had to move with it.

1. `lookup` skips the bindings that have a scope. Without that, a scoped key answers for the shared
   key it shares: `lookup(space)` found the poll's tick before the leader, and five leader tests said
   so at once. A scoped key is read through its overlay's scope and nowhere else, and now the code
   says exactly that.
2. The file writes it under `[scope.poll]`, beside the inbox's delete, so both scoped keys are in one
   place and neither appears among the keys that work everywhere.
3. `conflicts()` no longer calls a scoped key a clash with the key it shares, because inside its
   overlay the scoped one is asked first and outside it is not read at all.

The test is `the_polls_space_belongs_to_the_polls_list`: the scope reads it, another overlay does not,
the file writes it under the poll's table, space out in the lists is still the leader, and
`conflicts()` is empty with the two of them on one key.

What is left inline: the profile card's `tab`. It is next, and it needs the same treatment.


## The card's tab belongs to your own card (branch `work/agent-ui`, 2026-12-28)

The last of the inline overlay keys to get a scope. Tab asks the other half of your own card - the
account's fields, or the ones this server keeps for you - and out in the lists it is still the pane
key, which is why it could not be a plain key.

The "is this my card" test stays in the guard of the key arm rather than inside it, so somebody
else's card keeps tab for the pane key it always was: only your own card reads the scoped one. That
is the shape to copy for any scoped key whose meaning depends on what is on screen - the scope says
where the key lives, the guard says when it applies.

With this, no overlay key is read inline any more: the inbox's delete, the poll list's space and this
one are bindings with scopes, listed by the keymap, moved by the file, and written under
`[scope.inbox]`, `[scope.poll]` and `[scope.profile]`. The keys that stay inline are the ones that are
not keys at all - a letter typed into a search box, a mouse row - and those belong where they are.

The test is `the_cards_tab_belongs_to_your_own_card`: the card's scope reads it, another overlay does
not, tab out in the lists is still the pane key, `conflicts()` is empty with the two of them on one
key, and the file writes it under the card's table.


## Four rows that cannot be started from their own note (branch `work/agent-ui`, 2026-12-28)

These are the rows nobody should pick up cold. Each one looks small in `docs/concord-coverage.md` and
is not, and the reason is in the spec or the code rather than in the note.

**CHAN-022, "a search over servers with a star".** The spec's row for go-anywhere (`ui-spec.md` 254)
describes searching channels and servers by name, and says the rows keep the rail's glyphs; it says
nothing about a star, and nothing in `app.rs` mentions one. The requirement cannot be read out of the
artifacts here, so it needs his words before it is work: what the star is (a favourite? the unread
mark? a wildcard?) decides whether this is a filter, a glyph or a scope.

**CHAN-008, "both work and leaving asks first. missing: they are one row".** Both halves work today;
which two rows should become one is not in the spec, and the chores list builds its server section
from `chores()` in `run.rs`, so a guess would rearrange a list he uses.

**CHAN-009, "only for somebody in a call, with the permission. missing: the second step".** Same
shape: the first step exists and the second is not described anywhere I can read. The spec's own line
for a call is "a call takes enter twice" (`ui-spec.md` 204), which is a different thing.

**CHAN-003, pictures in the people list.** Not ambiguous, just bigger than it reads: nothing fetches a
member's avatar. `media.rs` can turn an image into half blocks that fit a width and a height
(`media::half_blocks`, the pure part at 268), so the drawing is nearly free once the bytes are here -
the work is fetching and caching one small picture per person, and the sharp pass that draws it when
the frame rests. That is a window of its own, and it is why the row is marked for the sharp pass.

CHAN-005f is the same kind of thing and is written up where it belongs: the pins list is what the
spec asks for (`ui-spec.md` 479), and reading pins as a conversation to scroll is an addition beyond
it, so it is a feature to choose rather than a gap to close.


## The count of the threads past the third opens them (branch `work/agent-ui`, 2026-12-28)

A channel with more than three threads draws three branches and a row that says `and N more`. That row
was inert, like the branches were before `e8d32ff`. A click on it now opens the channel's threads,
narrowed to it - the same list a click on the count in the header opens, through the same
`App.threads_channel`, and it asks the server for them the way that click does.

It gets a table of its own, `App.more_rows`, built the way the branches' is, because the row is
neither a channel nor a thread: it is a count, and a click on it asks a question about the channel it
sits under. The click handler asks the branches, then the count, then the channels, so each row opens
the thing it names rather than the thing above it.

The test is `a_click_on_the_and_more_row_opens_that_channels_threads`: it gives a channel four
threads, draws the frame, reads the row the table put the count on, clicks it, and checks that the
list opened narrowed to that channel and that the server was asked for its threads.


## A call's own write asks first (branch `work/agent-ui`, 2026-12-28)

Disconnecting somebody from a call, and moving them to another room, went straight out. They are the
same class as leaving a server or deleting a thread - a write that is hard to undo - so they ask first
through `ask_first`, the confirm every one of those already used. His decision: a call is not special,
the second step is the standard one.

The question names what it is about without extra work: the row is already `disconnect <name>`, and
`ask_first` builds its title from the row's words, so the box reads `disconnect sleepy?` rather than a
question about nothing in particular.

The test is `disconnecting_somebody_from_a_call_asks_first`: the row opens the question rather than
sending anything, the question offers `yes, disconnect sleepy`, and yes is the action it was asking
about.


## The class of writes that ask first is named once (branch `work/agent-ui`, 2026-12-28)

The confirm that stands in front of a hard-to-undo write was reached by a list in `pick_chore` naming
each member: leaving a server, closing a channel, deleting a thread, blocking somebody, and - since
`6569c02` - taking somebody out of a call or moving them to another room. Every new member meant
editing that list, and a caller that forgot it sent the write straight out.

The class is named once now, on the action itself: `Action::asks_first` says whether a write cannot be
taken back by pressing the same key again, and `pick_chore` asks it instead of listing the members. A
new member of the class is one line in that match and nothing else, which is his decision of
2026-12-28: the class carried once, named for what it covers, rather than a row per member.

The test is `the_class_of_writes_that_ask_first_is_named_once`: each member of the class says yes, and
a mute and a pin - which can be taken back - say no. That second half is the part worth keeping, since
a class that swallows everything is not a class.

## A room the account may not view is listed, drawn quiet and stepped over (branch `work/agent-ui`, 2026-12-28)

`discord/state.rs` has always known a channel the account may not look into: `look` puts it in a hidden
set, and three places drop it - the channel list, the unread list and the read path. Dropping it is right
for all three and wrong for the one place that draws the list, because a list that leaves a room out says
it is not there, and somebody then hunts for a room that is right there.

So the set can be asked about: `Cache::closed(id)` for one channel, `Cache::closed_channels(guild)` for a
guild's, in the same position order `channels` lists the readable ones. The adapter carries that onto
`ChannelRow.closed`, `ui/side.rs` draws the row in the faint colour with a `⊘` at the end of it, and
`side::glyph` answers shut before it answers what kind of room it is, so the mark holds wherever a row is
drawn, a search row included - the rule CHAN-022 settled for the star.

The keys step over it: `step_channel`'s filter and `App::passed_over`, which is the mover j and k go
through, so a shut room is never a step. Frame: `--state shut` marks the mock's showcase shut, and the dump
at 80x24 and 140x40 shows it in the rail with the mark on its row, its thread branch still under it and the
rest of the screen unchanged. A text frame cannot show the faint colour; that is in the code and in no dump.

Enter is refused too. `Binding::Open` dispatches to `go_in` for the channels pane, and `go_in` says
"<name> is shut to this account" rather than opening an empty room; `selected_channel_action` refuses the same
row for any other caller. The test is `enter_on_a_shut_room_says_so_instead_of_opening_it`, which holds the
cursor on the shut row, presses enter, and checks the notice and that the room that was open stays open.

## A server's questions: asked, drawn, and not yet answered (branch `work/agent-ui`, 2026-12-28)

`GET /guilds/{id}/onboarding` is asked once per server, when the server is opened, and the answer goes
into the cache (`Cache::keep_onboarding`, `onboarding`, `owes_onboarding`). Only a question the server
insists on holds the box shut: a server whose questions may all be skipped never blocks a write.

`OverlayKind::Onboarding` draws them - each question, with "(must answer)" when the server says so, and
the answers under it. The compose key opens that screen instead of a box that could only refuse what was
typed into it, which is where the frame is: `--state questions --press i` at 80x24 and 140x40.

Answering is not built, and the reason is worth keeping: discord documents no endpoint for a member's
answers. `PUT /guilds/{id}/onboarding` is Modify Guild Onboarding, needs MANAGE_GUILD and MANAGE_ROLES,
and edits the server's configuration rather than recording what one member chose. What discord's own
client does is grant the roles an option carries, opt into the channels it carries, and set the member's
COMPLETED_ONBOARDING flag. Answering has to be built from those three, in that order, with the picker
that chooses them.

## Leaving a server: asked first, then sent (branch `work/agent-ui`, 2026-12-28)

"leave the server" was a row in the row-actions list over a server and nothing else, so the only way to
it was to open the list and walk down. It has a chord of its own now, `ctrl+x l` (`Binding::LeaveServer`,
`run::ask_to_leave`). The chord works from any pane and leaves the server the rail is on, which is the
server that list was about.

It asks first, and the question is its own: the delete's confirmation with different words. The box is
titled `leave <server>`, its hint says `y leaves it   esc stays`, and the two rows are `no, stay in it`
(nothing happens) and `yes, leave it` (needs an invitation). Only the yes sends `Chore::LeaveGuild`. The
question is held in `App::leaving_server`, and every answer takes it, so a leave prompt put away with esc
cannot be read as the answer to a delete that opens later; the delete clears it in turn.

Frames: `--state ready --overlay leave-confirm` at 80x24 and 140x40, and `--overlay keymap --press
'l e a v e'` at 140x40 for the row in the keys list. A text frame cannot prove a colour; what it proves is
the wording, the two rows, the keys on them and the line under the title.

What this does not do: it does not treat a server this account owns differently (discord asks an owner to
delete rather than leave, and this row is offered either way), and the cursor lands on `no` by position
rather than by anything that would keep it there if the rows were ever reordered.

The server's news has a key of the same kind: `ctrl+x n` sends `Chore::ServerNews` with the level the
row in that list would send, which is off when the standing says only mentions and everything otherwise,
and says in the status line which way it went. It is one key for both directions because the row it stands
for is one row that says which way it stands. Frames: `--overlay keymap --press 'n e w s'` at 80x24 and
140x40, where the row reads whole at 140 and is cut at 80 like every other long description in that list.

A thread's lock is the same shape and the opposite case: the list offered lock and unlock as two rows for
one state, so `ctrl+x k` is one key for both (`run::toggle_thread_lock`). It reads the standing the rows
read and sends `Chore::Lock(thread, !locked)`, saying which way it went in the status line, and says "open
a thread first" when the keys are on no thread. Frame: `--overlay keymap --press 'l o c k'` at 80x24 and
140x40.

Deleting a thread is the second question, and the one that had to be built with care: `ctrl+x d`
(`run::ask_to_delete_thread`) asks the same confirmation, titled `delete <the thread>`, with the yes
sending `Chore::DeleteThread`. It is held in `App::deleting_thread`, and every opener now calls
`forget_questions` first, so three questions - a message, a server, a thread - can never be read as each
other's answer. Frames: `--state ready --overlay delete-thread-confirm` at 80x24 and 140x40, where the box
reads "delete the homelab box", "y deletes it   esc keeps it", "no, keep it" and "yes, delete   it goes for
everyone", and `--overlay keymap --press 'd e l e t e'` at 80x24 and 140x40 for the row.

What is still a list and not a key: pin in the forum, which needs a pinned flag on a post row that the rows
do not carry, and moving a member between rooms, which is the "move <name>" step of the call's list.
A thread's quiet lengths are the third kind of key: the four rows were durations, so `ctrl+x q`
(`run::open_quiet_lengths`) opens them in the box the hush key opens its lengths in, titled "close after",
with the four durations discord's own thread settings offer and the row's number as its key. Frames:
`--state ready --overlay quiet-lengths` at 80x24 and 140x40, and `--overlay keymap --press 'q u i e t'` at
both sizes.

The server's news levels are the fourth kind: the "notify me" step was a list, so `ctrl+x s`
(`run::open_server_levels`) opens the rows the list already builds in a box titled "notify me", with the
level that holds marked "(now)". `ctrl+x n` stays the one-key toggle and this is the list behind it.
Frames: `--state ready --overlay server-levels` at 80x24 and 140x40, where the box reads "everything",
"mentions only", "nothing" with 1 to 3 beside them, and `--overlay keymap --press 'n e w s'` at both sizes,
which shows `ctrl+x n` and `ctrl+x s` as the two rows about one thing.

The call's own moderation row is the fifth: `ctrl+x m` (`run::server_mute_under_keys`) server mutes the
person the keys are on, reading the hush state the row reads, asking for `permission::MUTE` the way the row
does, and saying which way it went. It says "the keys are on nobody in a call" when there is no one under
the cursor, and "you cannot mute people here" when the permission is not held. Frames: `--overlay keymap
--press 'm u t e'` at 80x24 and 140x40, where the row reads whole at 140 and is cut at 80 like the other
long ones. Deafening is the row beside it and the same shape: `ctrl+x e` (`run::server_deafen_under_keys`), asking
for `permission::DEAFEN` and saying "deafening" or "undeafening", or "you cannot deafen people here" when
the permission is not held. Frame: `--overlay keymap --press 'd e a f e n'` at 80x24 and 140x40, where the
row reads "server deafen the person under the keys" whole at 140 and is cut at 80. Disconnect is the third and the only one that goes one way: `ctrl+x o` (`run::disconnect_under_keys`),
asking for `permission::MOVE` and sending `Chore::Move(guild, user, None)`, with the status line naming who
it took out and "you cannot move people here" when the permission is not held. Frame: `--overlay keymap
--press 'd i s c o'` at 80x24 and 140x40.

Ringing a call again is a dm's row, so `ctrl+x g` (`run::ring_again`) rings the conversation being read and
only while this account is in that call: a call nobody is in is one to start, not one to ring, and the line
says "you are not in that call" otherwise. Frame: `--overlay keymap --press 'r i n g'` at 80x24 and 140x40.
A thread's paces are the fourth kind of list key: `ctrl+x b` (`run::open_pace_lengths`) opens no wait
through an hour in a box titled "slow mode", each row the chore for that many seconds. `b` and not `c`,
because `ctrl+x c` already copies a channel's id - the keymap's own uniqueness test caught that on the first
run. Frames: `--state ready --overlay pace-lengths` at 80x24 and 140x40, and `--overlay keymap --press
's l o w'` at both sizes.

The lists themselves now teach the key. Every row in a channel's, a server's or a thread's list that a key
can stand for carries that key in the column beside its words (`run::key_beside`, which maps the row's own
`Action` back to its `Binding` and draws that binding's chord), so the list is not only a menu: it says what
to type next time. `--overlay row-actions` at 80x24 and 140x40 reads `mark as read  ctrl+x r`, `closed
threads  ctrl+x h`, `unmute  x`, and leaves `mute for` and `notify me` blank because those open a list of
their own rather than doing one thing. The key goes in the description column and not into the row's words,
because the words are what the dim reasons and five of the tests match on; `run::tests::a_row_says_the_key_that_does_it`
holds both halves, the channel's list and the server's.

Pinning a post in its forum is the last of them, and it turned out to be a row that already existed with no key
beside it: `Chore::PinPost` was in the list and in the client, and a post row already carried `pinned`, so
`ctrl+x f` (`run::pin_post_under_keys`) is the whole of the work. It reads the pin the row reads and turns it
over: "pinning the post", or "taking the pin off", and "open a thread first" out where there is no post under
the keys. `f` because the letters either side of it are spoken for and it is the one left that says what it
does. Frame: `--overlay keymap --press 'p i n'` at 80x24 and 140x40, and the row says `ctrl+x f` beside
"pin in the forum" the way every other row in that list now does.

Moving a member between rooms was the last row with no key. The row was already there and already opened the
rooms (`move <name>`), so `ctrl+x v` (`run::open_move_rooms`) opens the same box the row does, titled "move to",
with the rooms that are not the one being read and nobody else's: the person is the one the keys are on in the
call being read, the way the mute and disconnect rows read them. Out of a call it says "there is nobody in a
call here to move" instead of opening an empty box. `v` because every letter that spells move is taken (m is a
server mute, o the disconnect, e the deafen) and it is the one left of the word.

Every row of the keys overlay now fits its words in the column at 140x40. Seventeen descriptions ran past the
box and ended in an ellipsis, the longest of them the two rows added tonight ("pin the post under the keys in
its forum, or take the pin off" is 61 cells in a column that holds about 44), so each was cut down to what it
has to say: "pin the post in its forum, or unpin it", "move this person to another room", "lock the thread, or
open it again", "hush the server or channel under the keys". At 80x24 the column is half that wide and the long
ones still end in an ellipsis, which is what a 80-column terminal does to a sentence, not a description that
was left too long. Frames: `--overlay keymap` at 140x40, where page one of the list ends no row in an ellipsis,
and `--overlay keymap --press 'm o v e'` at 140x40 for the row that was longest.

A thread's own list is the one that shows the column at its best, and it can be framed now: `--overlay
thread-rows` opens the list a thread's rows come from, and at 80x24 and 140x40 every row that a key can do says
which key: `follow this thread  w`, `stop following  w`, `close the thread  ctrl+x t`, `lock  ctrl+x k`,
`unlock  ctrl+x k`, `pin in the forum  ctrl+x f`, `unpin from the forum  ctrl+x f`, `delete the thread
ctrl+x d`, the four quiet lengths `ctrl+x q`, the five paces `ctrl+x b`. `reopen the thread` and `tell me when
it moves` are blank, and both are right to be: the first is a write of its own that no key does (the close key
only closes), and the second is a step that opens the news levels.

One correction came out of that frame. The `unmute` row had been drawing `x` beside it, because its chore is a
hush and the hush binding is the one the mapping reached for, but `x` opens the list of lengths: it does not
unmute anybody, and a row that says a key which does something else is worse than a row with a blank column.
The hush rows have no key beside them now.

The move box now says whose move it is: `move agneya to`, not `move to`, taken from the person the keys are on
in the call. The rooms alone never said who was going. Frames: `--overlay move-rooms` at 60x18, 80x24 and
140x40, where the title reads whole at every one of them and the room rows keep their numbers at 60 (the hint
line under the title is dropped at 60, which is what that box does with a short width).

A thread's news levels have a key now: `ctrl+x i` (`run::open_thread_news`) opens the same "notify me" box
the `tell me when it moves` row opens, one level down from the server's own `ctrl+x s`. `i` because the letters
either side are taken and the news it opens is the server's `s` one level down.

And the two rows that open a list rather than doing one thing now say the key that opens the same list:
`tell me when it moves  ctrl+x i` and `mute for  x`. `key_beside` looks those two up by the row's words,
because a row that opens a box has no action to map; it is the same word lookup the row list already uses to
decide what a picked row opens, so the two cannot drift apart. `reopen the thread` stays blank, and so does the channel's
`notify me`, because the same words open two different lists: on the rail they open the server's levels, which
`ctrl+x s` does, and on a channel they open the channel's own levels, which have no key yet. So the lookup
reads the focus the way the opener does, and the row says `ctrl+x s` on the rail and nothing on a channel.

`ctrl+x s` itself now follows the keys too: on the rail it opens the server's levels, in a channel that
channel's own, which is the same choice the row makes, so the key and the row cannot disagree. Frames:
`--overlay server-levels --focus servers` and `--overlay server-levels --focus channels` at 80x24 and 140x40,
and `--overlay row-actions --focus channels` at 80x24 for `notify me  ctrl+x s`.

The three level rows inside that box carry no key, and the frame is why: `ctrl+x n` turns the news off and back
on, which is not the same as picking "mentions only", so a level row that named it would be naming a key that
does something else. The channel's levels had no key to begin with.

The last row in the server's list without a key was `recent mentions`, and it has one now: `ctrl+x u`
(`Binding::MentionsInbox`) hands the client the same question the row hands it, `Ask::Mentions(None)`, so the key
and the row cannot ask different things. `u` because every letter of the word is taken and it is the one left
that is not already a chord. Frames: `--overlay row-actions --focus servers` at 80x24 and 140x40 for `recent
mentions  ctrl+x u` beside `notify me  ctrl+x s`, and `--overlay keymap --press 'm e n t'` at 140x40 where the
row reads `ctrl+x u   the mentions that came in while you were away` whole.

The acknowledge row's key is plain `A`, and it now says so in the row list (`mark the server read   A`), and
says what it did in the status line: pressing it clears the badges and leaves "marking the server read" behind,
the way every other key that changes something says what it changed. Before this it cleared the badges in
silence. Frames: `--overlay row-actions --focus servers` at 80x24 and 60x18 for the row, and `--state ready
--press 'A'` at 80x24 and 140x40 for the line.

Two more keys that changed something in silence now say what they did: `ctrl+x r` leaves "marking the channel
read" and `ctrl+x t` leaves "closing the thread". They are the same shape as the acknowledge key's line.

Those two are the first changes on this branch that are not frame-proven, and the reason is worth writing down:
`--press` splits its argument on spaces and maps each word to one key, so it cannot press a chord. `--press 'A'`
works because `A` is one key; there is no spelling of `ctrl+x r` it understands. Both lines are proven by a test rather than a
frame: `run::tests::a_chord_says_what_it_did` presses `ctrl+x` and then `r` the way a terminal reports them and
holds both lines, the prefix's "ctrl+x then a letter, ? lists the keys" and the letter's "marking the channel
read".

The dump is the half that is missing, and the test is what shows it: the same two keys in the same order set the
line in-process, so the chord mechanism is fine and `--press` is what fails to press one. `--press 'ctrl+x r'`
draws a frame with no line at all, `--press 'ctrl+x'` on its own draws one with no "then a letter" either, and
`--press 'ctrl+x+r'` is rejected outright with "there is no key called ctrl" because the plus is also how a
modifier is spelled. Until that is fixed, a chord's on-screen result is proven by test and not by frame, and the
rows say so.

That is the standing rule from here, and it is not to be relitigated: a plain key's effect is frame-proven, and
a chord's effect is test-proven until the dump can press one. Nobody claims a chord frame they do not have, and
nobody spends another window teaching `--press` a chord.

## POPUP-030: the thread form, first slice built

The thread's four properties are each reached a different way today: the name through `OverlayKind::ThreadEdit`'s
"rename", the tags through the forum's tag rows, the slow mode through `run::open_pace_lengths`, the quiet time
through `run::open_quiet_lengths`. POPUP-030 wants one form with a field for each, each in place of the one
before.

The shape it will take, so the next window builds rather than decides:

- `run::open_thread_form(app)` needs an open thread and fills `app.chores` with four rows and a title "this
  thread": `the name` with the thread's name beside it, `the tags` (only in a forum, with how many are worn
  beside it), `the slow mode` with the pace beside it, `the quiet time` with the quiet beside it. It opens
  `OverlayKind::RowActions` the way every other list does.
- Picking a row is a match in `pick_chore` on those four labels: `the name` calls the same
  `app.rename_thread_prompt` the ThreadEdit "rename" row calls, `the tags` fills the list with the tag rows the
  forum's own rows use, `the slow mode` and `the quiet time` hand off to the two openers by name.
- One row in the thread's list, `everything about this thread`, opens the form, so it is reachable from the list
  a person already has open. No new key.
- A dump name, `thread-form`, opens it the way the chord would, for the 80x24 and 140x40 frames.

The four rows say their current value in the description column, which is the same column the key beside a row
uses, so a field with no key is a field with its value there instead.

Built so far: the form itself and three of its four fields. `run::open_thread_form` opens a box titled "this
thread" with `the name`, `the slow mode` and `the quiet time`, and `pick_chore` hands each of them to the same
function the separate rows and keys use, so nothing is changed by a second path. `everything about this thread`
is the first row of a thread's own list and opens the form, which is how it is reached without a key. Frames:
`--overlay thread-form` at 80x24 and 140x40 for the box, `--overlay thread-rows` at 80x24 for the row that opens
it.

The name says its value in the description column: `--overlay thread-form` at 60x18, 80x24, 140x40 and 200x50
all read `the name  the homelab box`. A dump that wants a value in that column has to open the fixture's own
thread, because the form reads its values back out of the snapshot by the thread's id, and a dump that writes
out an id the snapshot does not have draws an empty column that proves nothing.

The slow mode and the quiet time say theirs too. `Standing` already carries `pace` (seconds) and `quiet`
(minutes, `None` for never), so the form reads them out of `app.standings` by the thread's id and says them in
the same column a key would sit in, in the words the two length lists offer. The dump puts a pace and a quiet
in for the thread it opens, the way the dms state puts in its quiet. `--overlay thread-form` at 60x18, 80x24
and 140x40 reads `10 seconds` and `after a day` beside the two rows, with the row numbers still in the right
column.

The tags row is in too. It is there only for a post in a forum (`in_a_forum`: the thread carries tags, or the
channel it hangs off is a forum), because a thread anywhere else has no tags for the row to say. Its value is
the tags the thread carries, joined by commas, read out of the snapshot the way the name is; picking it opens
the forum's own tag rows through `open_thread_tags`, the same "tag it X" / "take off the tag X" list a post's
row opens, and says where the tags are changed when the thread is read without its forum open, rather than
opening an empty box. The dump opens the fixture's forum post (`how do i ship a card`, carrying `ship it`) so
the frame has the row: `--overlay thread-form` at 60x18, 80x24 and 140x40 reads all four rows, `the name`,
`the tags`, `the slow mode`, `the quiet time`, with `ship it`, `10 seconds` and `after a day` beside them and
the numbers 1 to 4 still in the right column.

The tag rows are reachable from a thread read on its own too. What broke it was `tag_chores` reading the tags
off `app.all_posts`, the forum's own post list, which a thread opened on its own never opened; the tags now
come from `tags_of`, which takes the post when the forum's list has it and the snapshot's thread row when it
does not. The tag list in hand belongs to the forum that was opened, so it is used only when the snapshot says
the thread hangs off that same forum, and a thread whose forum is not in hand still gets the notice rather
than another forum's tags. Frames: `--overlay thread-tags` at 80x24 and 140x40, where the forum's post list is
emptied on purpose and the box reads `take off the tag ship it` / `tag it help` under the title `the tags`.

POPUP-030 is done: one form, four fields, each with its value in the description column, reached from
`everything about this thread` in the thread's own list, with no new key.

Frames: `--overlay thread-rows` at 80x24 and 140x40 for `tell me when it moves  ctrl+x i`, `--overlay
row-actions` at 80x24 for `mute for  x` beside `mark as read  ctrl+x r`, `--overlay row-actions --focus
servers` at 80x24 and 140x40 for `notify me  ctrl+x s` beside `leave the server  ctrl+x l`, `--overlay
row-actions --focus channels` at 80x24 where the same row is blank, and `--overlay keymap --press 'n e w s'` at
140x40, where the row reads `ctrl+x i   the news levels for the thread under the keys` whole.

The description column was also read at the two reflow sizes the action lists are read at: `--overlay
thread-rows` at 60x18 and 200x50. At 60 the box is 38 cells wide, the words and the key both fit and no row
runs into its neighbour; at 200 the column keeps its place with room to spare. Nothing needed changing for the
reflow. Frames: `--overlay move-rooms`
at 80x24 and 140x40, where the box reads "move to" over `study` and `the desk` with the call's own room left
out, and `--overlay keymap --press 'm o v e'` at both sizes for the chord and its words.

The three fields for the three questions are the one shape worth changing: they want to be one enum the
day a fourth question is added.


## where the form is now (29 Dec, branch `work/agent-ui`)

the card is being turned into a form whose fields are edited where they sit, rather than in a
prompt of their own. the row buffer is `app.card_edit` and the row it belongs to is
`app.card_field`; `ui/popup.rs` draws the buffer on the row whose label matches. keys: letters
and backspace go into the field, enter sends it the way the prompt would, esc puts the card back.

frame-proven on the branch:

- `nickname` - typed into its row (`App::nickname_in_place`).
- `change your name` - the same shape (`App::name_in_place`), starting on the name the account
  has. `--overlay profile-name --press 'x y'` at 80x24 and 140x40 (74d4d1d).
- `change your bio` - the same shape (`App::bio_in_place`), starting on the bio that is there,
  and an empty field clears it. `--overlay profile-bio --press 'x y'` at 80x24 and 140x40
  (daf8bba).

written but not yet through the gate (this machine only compiles between 4am and 9am):

- `change your pronouns` - `App::pronouns_in_place`, fixture `profile-pronouns`, the pronouns
  test rewritten to the in-place shape, and
  `a_prompt_from_the_card_gives_the_card_back_on_that_row` now proves its esc half on the
  picture row and its answer half on the bio field, because the bio and the pronouns no longer
  open a prompt at all.
- `change your picture` - still a prompt (`App::avatar_prompt`) with its preview step. it goes
  last because, once it is in place, the card has no plain prompt row left for that card-return
  test to open.


## written, waiting on the gate (30 Dec, branch `work/agent-ui`)

- the header names the call the account is in: `App::call_label` says the room and whether the
  screen is going out with it, `ui/head.rs` puts it at the far end beside the deafened mark, and
  `--in-call` draws a dumped frame in that state.
- a line longer than a typed card scrolls to keep the caret in it, instead of always showing its
  end and drawing a caret in the dropped part at the left edge.
- the caret in a typed line walks and erases a whole emoji rather than half of one, through
  `Overlay::whole_at` and unicode-segmentation, the way the composer's cursor already did.
- the room a deleted message leaves is held where it stood rather than at the end of the
  conversation, so a message taken out of the middle no longer slides everything under it up.
  `a_message_deleted_out_of_the_middle_does_not_move_what_is_under_it` is un-ignored and is the
  proof.
- `ctrl+x y` calls the settings parts down one side at any width and puts the headings back.

none of it has been through a suite or a frame yet; the 4am window takes them in that order.


## calls made on the night of 30 Dec, with the reason

- **a value under the label or beside it**: mixed, as it is. a value that fits beside the name is
  read faster there, and Discord's own member and thread rows do the same; only one that does not
  fit goes under. two rows of different heights is the cost, and it is the smaller one.
- **a forum post is called "it", the same as a thread**: Discord's own menu says "this post" over a
  post, and following it would need a second label - and every list looks a row up by its words, so a
  second label is a second key in three places. consistency inside janem wins: one word, right about
  the thread and vague about the post, recorded in the code where the row is built.
- **the tenth row keeps no number**: two digits would need a second keypress or a timeout, and
  either one makes the first nine slower to reach than they are now. the box says "1 to 9 pick" and
  the tenth row is walked to, which is one key more and never wrong.
- **the settings parts column stays behind `ctrl+x y`**: a card wide enough already names its parts
  down one side; the chord is how the other shapes are tried without resizing the terminal. if it
  turns out to read better as the only shape, the chord's condition is one line in `ui/popup.rs`.


## Where the gate stands, 31 Dec

The suite could not link on this machine for most of the night: rustc-LLVM ran out of memory at the test
binary's link (rustc exit 0xc0000409, STATUS_STACK_BUFFER_OVERRUN) after a clean type-check, with link.exe
and with rust-lld alike. Plain `cargo build -p janem` linked fine the whole time; it is only the test
binaries. The repo now carries the two flags that got it through once, in `.cargo/config.toml` for
`cfg(windows)`: `-C prefer-dynamic -C debuginfo=0`, with the reason written above them.

On a quiet box those flags linked it and the suite ran: **802 passed, 4 failed, 0 ignored**, in 2.99s. On a
loaded box (other builds running) the same flags died the same way, so they lower the peak rather than
remove the limit. The page file is 3000 initial / 6000 max, allocated 6000, peak 2660, on a 15.3 GB machine;
raising it is the real fix, and one build at a time is what makes it fit today.

The four red tests, all of them from that night's own work:

- `run::tests::a_filter_is_corrected_where_the_caret_is` and
  `run::tests::an_emoji_in_a_typed_line_is_one_thing_to_walk_and_to_take_out` - the caret in a typed line.
  Fixed in 7dd878b and **green by running them**: a move longer than one thing is made of whole things, so a
  key that means the end of the line lands on it, and backspace on a boundary takes out the whole thing that
  ends there instead of nothing.
- `ui::tests::a_message_that_is_leaving_does_not_move_the_one_above_it` - the room a deleted message leaves.
  Fixed in 09cde5d and **green by running it**: the place a message stood was only known on the frame it went,
  so from the second frame of the fade no air went in and the conversation above dropped by the rows it held.
- `ui::tests::a_message_deleted_out_of_the_middle_does_not_move_what_is_under_it` - the same room, taken out of
  the middle. Two bugs of its own, both fixed and **waiting on the gate**: the test was measuring the deleted
  message's own rows (a thirteen-row reply against one line of body, 7648c69), and the window eased a row or
  two during the fade because the pieces under the message change while it fades (49086bd pins the window for
  the whole of a leave).

The first whole-workspace run this branch has ever had, on head 7648c69: **janem-tui 805 passed, 1 failed,
0 ignored; janem 2 passed; janem-discord 327 passed, 1 ignored.** The one failure is the middle-delete test
above. Before f15c326 the run could not compile at all - the bin's test target used `serde_json` and the crate
never depended on it.

Waiting on the gate, in the order they are queued: the frames for the call mark in the header, the settings
parts column, the scrolled caret and the person list; then RemoveReaction, which is written (1cd72a1) and has
never been compiled.

## RemoveReaction, and why it was dead

`Command::RemoveReaction` was handled by the client and sent by nothing. Every pick in the reactions list was
an `AddReaction`, so picking an emoji that was already there added it again - the app arguing with a screen
that already said it was there. Discord has carried `Reaction.me` all along; the tui dropped it on the way in,
because `MessageRow` kept the reactions as text and a count with no room for whose they were.

Now `MessageRow.reactions_mine` keeps the flag in the same order as the reactions it draws, filled in
`adapter::message_row` and cleared with the rest when a message's words are folded away. `reacted_with` answers
whether the account made a given one, `pick_reaction` returns `Action::Unreact` for one of those and
`Action::React` for anybody else's, and `main.rs` sends `Command::RemoveReaction` for it. The reactions list
says which are yours ("yours, on this message"), so the row says what the key will do before it is pressed.


## Which keys are not in the keymap file (31 Dec, branch `work/agent-ui`)

read on 31 Dec to answer "every binding remappable" honestly. `run.rs` has 80 `KeyCode::` uses in the
production half and 816 in the tests, and the production ones that fire without asking the keymap fall
into four groups. none of them is a letter typed into a box, and none of them is a shared action.

- the sign-in screen (`run.rs` 1548-1568): enter, esc, up, down, tab, backspace, `q`, `j`, `k` and the
  digits, all read by `login_key`. the screen is up before there is a keymap in hand, so its keys
  cannot come from a file the client has not read yet.
- the box's own motion (`run.rs` 2702-2765): up and down move a line, left and right a character, home
  and end, delete and backspace. `keymap.rs`'s opening note says these stay fixed on purpose, "because
  changing them would break typing", and the four box keys that are in the file - send, newline, take a
  suggestion, walk one - are the four that do not move the cursor.
- one overlay's own keys, hardcoded rather than scoped. three of them are moved now: delete in the
  downloads list (`ClearFinished`, 9a686b2), tab narrowing the thread list, the inbox and the search box
  (`Narrow`, d88b4bb), and delete in the answers list, which turned out to be the inbox's own key read
  in a second list rather than a key of its own (`ForgetRow`, 50a3dd7), and tab between the two answers
  of a question (`AnswerNext`, b6d2286), which walks a question rather than a list and now says so in the
  file. what is left of that group is the digits, and the next note is about them.
- the digits are not a key a file can name, and that is a decision rather than an omission: in the
  reactions list a digit means "the row with this number", so its meaning is the number itself and not
  an action that one binding could carry. the reference's own keymap has no numbered-row action either,
  and the answers list has no digit of its own (a poll is voted on out in the conversation, which is a
  number key on the message, not in a list). nothing is left to move here, and that is why it is written
  down: so nobody goes looking for a binding to move.
- the leader window's own esc and enter (`run.rs` 1805-1821), which are the window's keys rather than an
  action's.

the one worth doing first is the downloads list's delete: it is the same key as the inbox's forget with a
different lifetime behind it (the inbox row is told to discord, a download row is only taken off the
list), which is the roughness already written down under "the downloads list can be emptied of what is
done". a scope of its own settles both at once - it can be moved off delete, and the file says so.
done (9a686b2): `clear_finished` in `[scope.downloads]`, with
`the_downloads_delete_belongs_to_the_downloads_list` holding the reading and the file's own table.


## The lines that name a key read it from the file (31 Dec, branch `work/agent-ui`)

six lines spelled tab out by hand: the card's "tab the other half", the inbox's "tab for everywhere" and
"tab for one server", the thread list's "tab for the server", and the search box's two lines, which are
written once in `app.rs` and once in `run.rs`. moving tab off narrowing, or off the card's other half,
would have left a line telling somebody to press a key that does nothing there. each now asks the keymap
for that binding's first key (`first_label`), so the line and the key cannot disagree, and with the
defaults the words come out exactly as they were, which is why no frame moves. the test
`the_line_that_names_the_narrowing_key_reads_it_from_the_file` moves narrowing to `ctrl+y` in the file
and reads the inbox's own title back (0cb553c).

the last three are done as well (7519c13): the two pane notices that say "tab goes round to the first"
(`PaneNext` and `PanePrev`, the second naming `shift+tab`) and the forum's "a post here needs a tag, tab
picks one" (`Complete`, which is the key that walks a forum's tags while a post is being written). with
the defaults every one of these lines reads exactly as it did before.

the last one on that list was already done before this reading, and the note that said it was still to
do was mine and wrong: the line above the box that names the keys that take and walk a suggestion reads
all three from the file (`ui/write.rs`, `Complete`, `SuggestNext` and `SuggestPrev`). so no line on the
list spells a key out any more.


## The tests the docs name, checked against the tree (31 Dec, branch `work/agent-ui`)

a doc that says "tested by" is only worth what the name is worth, so every name in these files that
reads like a test was looked up in the source. two were wrong. `the_defaults_are_what_the_help_says`,
cited by `SHELL-018`, did not exist at all: it is written now (ccb98e1) and holds that every binding the
file gives a key has a line in the key help naming that key, so a default cannot end up being a key
nobody can find. `the_news_levels_a_step_of_their_own` was a typo for the test that is there,
`the_news_levels_are_a_step_of_their_own`, and is corrected. the names this check could compare were
the ones written in backticks, and beyond these two none of them came back missing; a test named
without backticks was not checked.


## Rows of the pile read against the code again (31 Dec, branch `work/agent-ui`)

the pile's rule is that a row carries either a test name or a frame recipe, so each of these was opened
and checked rather than trusted. nothing here was compiled or framed tonight, so this is reading, not
proof.

- `SHELL-012` (the notice card) was the one row with neither a test nor a frame recipe: it cited three
  commits and nothing else. it has a test now (`a_notice_is_a_card_when_there_is_room_and_none_when_there
  _is_not`, f466ecb) holding that the card is drawn where there is room and not drawn where there is not,
  and the row says plainly that the card's width being its longest line plus two edges and two cells of
  padding, and the words the one-line fallback keeps, are read in the code and not yet held.
- `SHELL-013` (the bars that breathe) holds as written: `ui/talk.rs` `nothing_said` draws seven bars from
  `[0.1, 0.62, 0.38, 0.0, 0.08, 0.5, 0.7]`, each lit by `motion.breath`, and only while the connection is
  not `Ready`. the `loading` dump state its frame recipe names is in `bin/main.rs`.
- `POPUP-017` holds: `discord/ask.rs` has `person_rows` and the ask is answered as a list that walks.

- `POPUP-016` holds: the viewer's `draw_picture` takes the whole frame and gives back only the status line, so
  there is no full screen to toggle into, and `z` is `ZoomToggle`'s default with `viewer_key` walking the files,
  saving, opening and copying the link.
- `SHELL-015` holds: `one_click` is a settings field that starts on, `run.rs` consults it where a click on a row
  is turned into an open, `bin/main.rs` reads it from `[ui] one_click`, and `one_click_opening_is_a_setting_and_the_row_says_which_way_it_is`
  holds the setting and its row. the row named a frame and no test; it names the test now.
- `POPUP-020` holds: the reactions list pins with `ctrl+f` (`PinEmoji`'s default in `keymap.rs`), a digit takes the
  reaction on that row through `pick_reaction`, a digit past the end says "that row is not there", and
  `a_digit_gives_the_reaction_on_that_row` is the test the row names.
- `SHELL-014` holds, and this one was checked down to the tests rather than to their names: `run::open_message`
  is what the enter arm and the double click both call, and `a_double_click_on_a_message_opens_it_the_way_enter_does`
  compares the two by the action they return and by what is on screen, on the same message, from an app nobody
  had clicked in - which is the only way that test means anything.
one thing that reading turned up about the pile rather than in it: a fair number of rows point at a place
by line number (`run.rs` 3239, `popup.rs` 59, and the tests "at 9385 and 17749"). those numbers were true
when the row was written and drift with every commit - tonight's work moved several of them by forty lines
- so a row that needs to point at a place should name the function or the test, which do not move. the
numbers already there are left as they were written rather than chased, and no row should gain a new one.


## Where the gate stands, 1 Jan

Two runs, both one attempt, `CARGO_BUILD_JOBS=1` and `CARGO_PROFILE_DEV_DEBUG=0`, nothing else of
ours running.

**04:45, `cargo test --workspace`: failed at the link, exit 101.** Every crate compiled, the
whole workspace, with no rustc error anywhere in the log. The janem bin's test target then died
linking: rustc exit `0xc0000409`, `STATUS_STACK_BUFFER_OVERRUN`, on a command line ending
`-C prefer-dynamic -C debuginfo=0` (its externs are main.rs's: ratatui, image, janem_discord,
toml, tracing, tokio). There is no `test result:` line in that log, so nothing ran. Free memory
at the start of that run: **1460 MB of 15677**, and nothing of ours running.

**06:30, `cargo test -p janem-discord`: passed, exit 0.** The crate's own tests, one binary, no
workspace and no bin test target:

```
test result: ok. 334 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 3.05s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

(the second is the doc-tests). Free memory at the start of that run: **1328 MB of 15677**, less
than the run that failed.

So the crate compiles, links and runs its 334 tests on 1.3 GB, and the workspace run dies at one
link on 1.4 GB. That makes the failure a peak in a single link rather than the tree or a code
error: the bin's test target is the one that pulls ratatui and image in, and it is the one that
goes over. It is not an empty target that could be switched off for free either: `crates/janem/src/main.rs`
holds one `#[cfg(test)]` module (main.rs:2820-2858) with two tests,
`a_session_opens_from_a_thread_that_is_no_runtimes` and `a_client_starts_with_what_the_screen_says`,
so `test = false` on that bin would cost those two.

Still unproven after tonight: the `janem-tui` suite and the workspace as a whole. Nothing else
ran, and no flag was changed between the two runs.

## The message actions list offers what the account cannot use (found 1 January, not fixed)

There are two action lists in this interface and they keep different standards.

The row list - "do what", `chores` in `run.rs:8180`, opened as `OverlayKind::RowActions` - offers a
row this account may not use **faint, with the reason it cannot be picked**, and says that reason
when somebody tries it (`run.rs:8554`). Its own comment states the rule: "a row this account may not
use is not dropped here: it is offered faint with the reason". Tests hold it there:
`a_row_the_account_may_not_use_is_offered_dimmed_with_the_reason` and
`a_row_that_would_change_nothing_is_offered_dimmed`.

The message actions list - `action_items` in `app.rs:2169`, opened as `OverlayKind::Actions` - does
neither. A pin row the account may not use is removed outright (`items.retain` at `app.rs:2205`), so
it disappears rather than explaining itself. And "edit" and "delete" stay in the list on somebody
else's message with "yours only" in the description column: that is small print, not a reason. Pick
one and discord refuses it, so the person learns from a failure notice what the list could have told
them before they pressed the key.

The shape of the fix is to give `action_items` the same form as the chores: a row that carries its
reason, `dim_chores` filled for the Actions overlay the way it is for the row list (`app.rs:5443`),
and the pick saying why rather than sending something that will be refused. Not written tonight,
because it changes what the list does when it is picked rather than only what it draws.

### and one hazard in the same card

**this is a live bug, not a hazard.** `profile_items` (`app.rs:1173`) puts the person's own display
name in as the first row's label, in the same list as the fixed labels - "dm", "start a group dm",
"mention", "full profile", "copy user id", "friend, ignore or block", "change your bio", "change
your name", "nickname", "pronouns", and "sign out" (`app.rs:1318`) - and `pick_profile`
(`run.rs:6898`) decides what to do by comparing `item.label` to those words, "sign out" first of
all (`run.rs:6902`).

so a nickname that is one of those words makes the name row do that thing. your own nickname in a
server where somebody else has Manage Nicknames can be set to "sign out": your card's first row is
then your name, labelled "sign out", and enter on it signs you out. a member nicknamed "dm" gets a
card whose first row opens a direct message instead of doing nothing. it is not destructive - the
worst is being signed out, and the sign-in is a screen away - but it is the wrong row doing an
action, which is the class of thing this file has been careful about everywhere else.

## The loop drains the backend before it reads a key (found 1 January, capped in a5c4e4c)

The interface's loop is not a `select!`: there is none anywhere in `janem-tui`. It is a poll loop in
`run.rs` - `event::poll` (`run.rs:9181`), then `live.pump(app)` (`run.rs:9320`), then a second poll
that asks whether anything is worth hurrying for (`run.rs:9425`), then the wait for a key
(`run.rs:9464`) and `event::read` (`run.rs:9470`).

So when a key and a client event are ready at the same moment, **the events go first**: everything
the backend has queued is folded in before the key is read. `pump` drains with
`while let Ok(event) = self.events.try_recv()` (`run.rs:150`), which never blocks and never yields, so
the key is delayed by however long the queue takes and never lost. A burst is already gathered up
rather than drawn - `GATHER` is 300 ms and the non-conversation changes only set `stale` - so a busy
server does not redraw per event.

That drain was unbounded until 1 January. It is now capped: `pump` takes at most `Live::A_TURN`
(256, `run.rs:82`) events per turn and leaves the rest in the channel, where the next turn comes back
for it (`run.rs:155`). At a frame every 16 ms that is sixteen thousand events a second, so no burst
that a person could cause is held up, and a reconnect replaying ten thousand no longer locks the keys
out for the length of the replay. The test is `a_burst_is_taken_a_turn_at_a_time`: a burst of
`A_TURN + 5` gives 256 on the first pump and all of them by the second, which is the half that
matters - a cap that dropped the remainder would be worse than the drain it replaced.

a note for whoever adds a `ClientEvent` variant: the event pump in `run.rs` ends with `_ => self.dirty = true`
(`run.rs:779`). most events need only a redraw, because the cache already has the change, so that is the
right default - but it means a new variant compiles without anybody deciding what it should do. if the
answer is "just redraw", nothing is needed; if it is anything else, the arm has to be written, and the
compiler will not ask.

it is in the people list too: `pick_people` (`run.rs:7064`) asks whether the picked row's label is
"start the group dm" before it treats the row as a person, and that list's rows are names as well.

the shape of the fix: the row that carries a person's name should not also be a word that runs
something. either the name row carries no action and the picks compare against a key that is not
the label (the way the inbox carries `channel:message` in the description), or the labels are made
unambiguous by marking them (`app.rs:1148` already has a notion of which row is "you"). the file
knows the pattern it is missing: the "now" rows at `app.rs:1199` are labelled "now" on purpose,
with a comment saying a row's words are what a row does, and the doing line goes in the
description.

## A card field takes a control chord as a letter (found 1 January, not fixed)

Typing into a field on your own profile card - the nickname, the bio, the pronouns, what you are
playing - is handled before everything else in `handle_key` (`run.rs:1601`), and its letter arm is
`KeyCode::Char(ch) if !ch.is_control()` (`run.rs:1605`). It does not look at the modifiers. The
composer's letter arm does: `key.modifiers.is_empty()` (`run.rs:1916`). So in a card field, a chord
that would be a word move in the box arrives as the letter it is on - ctrl+A puts an "a" in the
bio, ctrl+Z a "z" - and ctrl+backspace deletes one character rather than a word, because the field
has no word-wise editing at all.

**Fixed in 6a4a7aa**, and not quite the shape written here: the arm now refuses `CONTROL | ALT`
rather than "modifiers empty", because shift has to keep working or a capital and a shifted mark
cannot be typed at all - and that expression is the one the rest of the file already uses
(`run.rs:1699`). What is still open is the second half: whether the card deserves the same
ctrl+left / ctrl+backspace word moves the box has. That is a decision about how much editing a
four-field card should have, and it is not written.

## `ui/talk.rs` - the conversation pane, read 2 january

1,708 lines and **no tests at all**, and it is the file that decides what a conversation looks
like: where the window sits, what a message's row is made of, what a day rule says, what a fade
does to the rows around it. Read: `Memory` and `half_page`, the entry `messages()`, `window`,
`floor`, `settle`, `rule`, `new_since`, `nothing_said`, `stale`, `grouped`, `lines_of` and
`grounded`. Not read line by line: the fade-and-pin assembly in the middle (`talk.rs:272-742`),
`extras`/`files`/`pictures`/`reactions` (`talk.rs:1219-1500`), and the last two hundred lines.

**no defect found in what was read.** the hard parts are handled on purpose and the comments say
why: the window is remembered against a message rather than a line number, so history loading above
is not a scroll; a message that goes keeps its rows where it stood, and the window is pinned for the
whole of a fade so the conversation under it does not slide; a jump of many screens is shown as the
last screen of itself rather than the whole jump in one frame; `half_page` walks through a message
taller than the window before it leaves it, and the wrap on the up direction is deliberate and
guarded by `next > last`.

**what could be tested without a terminal, and is not.** `floor`, `half_page`, `settle`, `grouped`
and `new_since` are arithmetic over `(pieces, spans, opens, height)` and over message rows. None of
them needs a `Buffer`, and every one of them has the property that a wrong answer is a row in the
wrong place on screen. `half_page` in particular is the only way to read the end of a message taller
than the pane, and nothing checks it. A test that lays out three messages of known heights and asks
where half a page from the middle one lands would cost twenty lines and would hold the one piece of
this file that can be held without drawing anything.

**two small things, neither a defect.** `stale` counts a long reconnect in seconds and never changes
unit (`talk.rs:1022-1026`): after two minutes it reads "reconnecting for 137s", where `barred.rs`'s
`left()` already does the minutes-and-hours version. And `window` computes `height - 1`
(`talk.rs:801`) with no guard for a zero-height pane - the layout gives the pane `Constraint::Min(3)`
and `draw` refuses a terminal below its minimum, so I could not find a way to reach it; it is noted
because it is the one subtraction in the file that would panic rather than draw something wrong.

## write.rs, forum.rs, head.rs, status.rs - the four drawing modules with nothing behind them

Read in full on work/agent-ui. Line numbers are from before this pass. Each got the saturating
arithmetic it was missing and one test that draws it in a pane narrower than the screen gate
allows (24x9 for Main, ui.rs:112-120), which is the size nothing had ever drawn them at:
every_size_draws_with_every_pane_and_every_popup (ui.rs:463) sweeps eighteen sizes, but below
24x9 the screen is a needs-at-least card, so the composer, the header, the foot and the forum
grid have only ever been drawn at 25 columns or wider.

write.rs (452 lines, no tests) - 1327a41
- count waited for its margin with most - 200 (176-179). A limit under 200, which only a
  server's own message limit can set, panicked in debug and wrapped to about 1.8e19 in
  release, and the count never appeared. It saturates now, and
  a_limit_smaller_than_the_margin_still_counts sets the limit to 120 and asserts the row says
  150/120, 30 over.
- the banner took its row with field.height - 1 (226). Saturates.
- the suggestion list placed itself with area.x + column.text - 1 (404). Saturates.
- the cursor was put at input.x + column with nothing checking it was inside the box (369). A
  row can be a cell wider than the box when a wide character does not fit one, so the column is
  held to input.width - 1.
- the rest of the file already saturated (216, 252, 271, 322, 357, 394, 395) or is guarded by a
  width test first (245, 414, 424).
- height (18) and least (28) are arithmetic on column.measure, which Column::of floors at 10,
  and draft_rows floors its width at 1, so neither can be asked for zero.

forum.rs (168 lines, no tests)
- the tile's animation index was index - (first * columns) (71). It cannot go under, because the
  rows before first are skipped and so index >= first * columns, but the multiply was in
  sixteen bits and the safety was in the loop rather than in the sum. saturating_sub over
  usize now.
- everything else saturates already (22, 27, 31, 44, 68, 104, 107, 158), and tall is at least
  8, which is what keeps tall - 2 (69) and inside.bottom() - 1 (161) honest.
- a pane shorter than a tile draws no tile at all (the break at 56) rather than half of one,
  which is right, and the new test pins it.

head.rs (81 lines, no tests)
- nothing underflowed here. The one sum that could overflow was began + wide + 4 and + 6 (52,
  58), two span widths each as long as a voice state or a version string; they are
  saturating_add now, and wide + 1 (53) with them.
- the order things give way in is right and needs no change: the middle first (59, spare > 8),
  then the version (22, area.width >= 24), then the marks (52).

status.rs (190 lines, no tests)
- the theme button's end was from + cell_width(&name) as u16 - 1 (46). name is never empty, so
  it could not go under, but the end is from + saturating_sub(1) now, and the test asserts
  from < to < width, which is the invariant a click depends on.
- the keys give way a whole one at a time and keep ? keys last (61-73), and used + wide + 2 <=
  area.width (65) is in usize, so a narrow line is already honest.

Tests added and not yet run: the_box_in_a_narrow_pane_draws_and_does_not_fall_over and
a_limit_smaller_than_the_margin_still_counts (write.rs), the_tiles_in_a_narrow_pane_draws_and_
does_not_fall_over (forum.rs), the_line_over_the_panes_draws_in_a_narrow_window (head.rs),
the_foot_line_draws_in_a_narrow_window (status.rs). Nothing in this pass was compiled.

## The list's first three items were already done

Correcting my own inventory: grid.rs has four tests (196-261), notify.rs has ten (160-252) and
outside.rs has six (278-345). The next list called all three "no tests" from a count that was
never taken, so the first thing this pass did was read them and find the work already there.
What they needed:

- grid.rs: nothing. Every subtraction already saturates (126, 155, 156, 158, 159), the one
  bare subtraction of a constant is `TALK_LEAST - 8` against a const (150), and
  a_very_narrow_window_shows_what_the_keys_are_in_and_nothing_else walks every width from 24
  to 59 with all four panes focused.
- notify.rs: nothing. It is escape-sequence building with no arithmetic on a width at all, and
  its tests already cover the three ways a name could break a sequence.
- outside.rs: nothing. It is processes and files; the only subtraction is inside a test.

## ui.rs: the two subtractions on a pane's foot

The interface owner's file, and two places in it that assumed a pane taller than the thing
standing at its foot. Both saturate now, which is arithmetic only and no change to any
picture at any size the gate allows.

- 1992, in the test that walks a conversation until the pane is full: `area.bottom() -
  write::height(...)` is how it finds the row the box starts on. A terminal too short for the
  box panicked there rather than failing an assertion.
- 406-407, in preview: the picture card is placed at `area.right() - wide - 3` and
  `area.bottom() - tall - 4`. It cannot go under today, because wide and tall are held under
  what the pane can take at 401 and a card smaller than ten by three is not drawn at all. It
  is written so that a change to that holding cannot turn into a panic here.

Not changed and worth a look by whoever owns the picture: 1526 in the layout test does
`row(height - 4)` over a ladder of sizes, so a ladder that ever gains a height under four
panics instead of failing an assertion.

## looks.rs - five tests, and the numbers they were written against

fa2c239. The file is thirteen recipes of colours and no arithmetic beyond `hex`, so the tests
are the claims the file makes in prose rather than a cramped window:

- every look is found by its own name, whatever way it is written, and no two share one; the
  two the picker recommends (LIGHT, DARK) are both in ALL.
- the inks are as dark as each other and the glazes as light, which the file says in a comment.
  Measured before writing the threshold: the eight inks sit between 0.1001 and 0.1281 relative
  luminance, 1.28x apart, so the test asks for under 1.5x - a shade either way is taste, twice
  as light is a name that will not be read. The glazes are 1.007x apart and the test asks for
  1.1x.
- every look can be read on its own paper, at the ratios the thirteen actually reach: text
  10.9:1 at its worst, a faint word 5.07:1, the accent 5.08:1, a focused line 3.53:1. The test
  asks for 7, 4.5, 4.5 and 3. These are the floors of the real set, not a guess: a fourteenth
  look with a pretty accent that cannot be read on its own paper is the failure this catches.
- the signs are ON_LIGHT on light paper and ON_DARK on dark, all thirteen.
- a token is the colour the recipe names, the five surfaces are the terminal's own, and
  `hex(0x1f6785)` is Rgb(31, 103, 133).

What I could not assert: I expected the inks to be a ramp, with a faint word further from the
paper than the text. All thirteen are the other way, so the ramp is not a rule of this file and
there is no test for it.

## scenery/canvas.rs - a panic on a pane resized to nothing, and six tests

1cd8831. `Canvas::new((0, n))` or `((n, 0))` reached `share` with a row width of zero and then
`chunks_mut(0)`, which panics - a pane dragged to nothing with scenery on is a crash in the
middle of a frame, not a layout opinion. It returns an empty canvas now and `cell` answers
`None` for one. Six tests over the pure parts:

- `rgb` out of a number and `bytes` back into it, including a colour off the end of its range
  clamping rather than wrapping.
- `mix` at nought, a half, one, and past both ends.
- `noise`, `cloud` and `chance` inside nought and one over a 40 by 40 walk of the plane, and
  the same place giving the same number twice. cloud's weights add to one, which is what keeps
  its top at one; a weight changed without the others is a scene brighter than white. Checked
  against a separate implementation before writing the assertion: the walk reaches 0.0086 to
  0.9899 for noise and 0.075 to 0.889 for cloud, so the bounds have room.
- every one of the 255 patterns of eight dots has a character. The octant glyph is found by
  counting past the patterns the block skips, and the fallback for a pattern that lands nowhere
  is a space - a blank cell in the middle of a picture. The test is that no pattern but the
  empty one takes the fallback, plus the sixteen quarter blocks being the ones written down.
- `Cell::like` within three, and the paper showing through being a difference.
- a canvas with nothing on it draws nothing, a dot laid on it is a cell with ink, and a dot
  outside the canvas is not painted and does not fall over.

Still untested and the last of the three: scenery/scenes.rs (1,483 lines).

## scenery/scenes.rs - the last file in the crate with no tests

7a5261f. 1,483 lines and thirteen scenes, each a function of the time and of where there is
room. The entry point is `paint(canvas, world, scene, t)`, so the tests are over all thirteen
at once rather than one scene at a time:

- every scene paints an eight by six pane, a one by one pane, and a pane with no cells. The
  first two are a scenery pane squeezed into a corner; the third is a window being dragged.
- the same scene at the same moment paints the same picture twice, from a fresh World each
  time. Anything in a scene that came from somewhere other than its own arithmetic would be a
  frame that never settles.
- at least twelve of the thirteen draw something in a forty by twenty pane. A scene that drew
  nothing at all would pass the other two tests, so this is the one that says the tests are
  looking at a picture.

One guard was needed to make the first test honest: `paint` returns before any scene runs when
the canvas has no dots. Without it, `Cracks`, `Veins` and `Mango` reach `Canvas::once`, which
calls `share` with a row width of zero and divides by it - the same shape as the `chunks_mut(0)`
panic fixed in canvas.rs, one layer up. `share` itself still divides by the width it is given
and is only safe because nothing reaches it with a zero now; if a fourth caller appears, that is
where to look.

The three files that had no tests now have five, six and three, and the crate has no file left
without one. Nothing in any of them has been compiled: the window for a build has not come, so
every test in this pass is written and unrun, and no suite result is claimed anywhere in these
notes.

## The sweep for unguarded subtraction: side.rs, paint.rs, login.rs

Started as the next read, with the question the two scenery panics came from: a subtraction,
a division or an index on a value that came from a window size.

side.rs, every bare subtraction in the file and the guard that makes it safe:

- 70, body(): the title row is `grid::title(height)`, which is `1.min(height)` or 2, so never
  more than the height it is taken from.
- 987 and 1045: both inside a height test (`inner.height > 3`, `inner.height > 5`).
- 1054, `(row - first) / 2`: the rows come from `first..owners.len()`.
- 1058, `owners[row - 1]`: after `row > 0`.
- 702 and 713, `row - offset`: the items come from a walk that starts at the offset.
- 435, `area.right() - 1`: channels() returns at 421 when the width is zero.

Two in side.rs are not settled yet and are where the next read starts:

- 337, `area.right() - 1` in guilds(). There is no width guard in the region I read, and
  ui.rs:318 calls it with columns[0] - a rect with no width when Grid::of gives the rail none,
  which it does between sixty and seventy-one columns with the keys in the conversation. If
  guilds() does not return early the way channels() does, this is the same panic as the two in
  scenery.
- 310, `let room = 2 - paint::width_of(&left);` - a subtraction on the width of the spans
  already in the row, in the branch where the rail is initials. If left is ever three cells
  wide this panics in debug. The lines above it have to be read before it is called a bug.

paint.rs is clean. outline() intersects with the buffer and returns below two cells wide or
tall before its `- 1` (140-146), so frame() and everything that goes through it is safe there.
shelf()'s `card.bottom() - y` needs `y` inside the card, which every caller I saw satisfies.

login.rs has the most bare subtractions in the crate - 326, 333, 347, 405, 483, 487, 496, 497,
512, 515 - and it is drawn behind its own gate of thirty by ten, so the question is narrower:
what a thirty-wide login screen does to `area.width - wide - 3` at 487, and whether the squeeze
at 326 can ask for more rows than the screen has. That is the read after side.rs.

## The two open questions in side.rs, settled, and login.rs at the gate

Both were arithmetic I had not read enough to call. Neither is a bug.

- side.rs:337, `area.right() - 1` in guilds(): guilds() returns at 248 when the width is zero,
  the same way channels() does at 421. A rail with no width is a rail that is not drawn, so
  nothing reaches the subtraction. Safe.
- side.rs:310, `2 - paint::width_of(&left)`: the caret is `Option<char>` and the only values it
  is ever given are the two folder arrows (182), one cell each, and in the initials branch it
  is the only thing pushed into `left` (296 pushes nothing when short). So the width there is
  nought or one and the subtraction cannot go under. Safe, and it is worth saying why: the
  safety is a property of the two characters, not of the code around them.

login.rs is safe at its gate, and every one of its ten subtractions has a reason:

- 487, `area.width - wide - 3`: only in the beside case, and place() only returns a beside
  place when `size.0 + 3 + BESIDE <= area.width` (453). The subtraction is the BESIDE the fit
  check already reserved.
- 496 and 497: `across` is `wide + 3 + beside` in the beside case, where beside is
  `min(area.width - wide - 3, 40)`, so it lands inside the width; in the stacked case it is
  `wide`, and the stacked fit check is `size.0 <= area.width`. The height is `high` plus
  `under`, and the stacked check is `size.1 + 8 <= area.height` with under being exactly 8;
  `above` is only added when named, which needs `area.height >= high + name_rows + 4` (490).
- 326, `area.height - 2 - name_rows - gap * 2`: the login screen is drawn behind a gate of
  thirty by ten (ui.rs:113), and at ten rows the sum is seven. It would go under only if the
  gate were lowered to under three rows.
- 333, 347, 483, 512, 515: 333 divides a width that is either `NAME_WIDTH` (only when the width
  is `NAME_WIDTH + 6`) or `wide` (`min(50, width - 4)`); the rest subtract a constant from a
  bottom that the gate keeps at ten rows.

So: paint.rs clean, side.rs clean, login.rs clean. The three panics tonight were all in the
scenery, and all three were the same thing - a canvas with no dots in it.

The zero-cell pane is now asserted in the scenes test as well: after every one of the thirteen
scenes paints a canvas with no cells, the canvas is still empty and still answers None for its
one cell. That is the tripwire for a fourth caller of `share`: `share` still divides by the row
width it is given, and the only thing keeping that safe is that nothing reaches it with a zero.

## paint.rs - the file every other drawing module goes through

Read in full. Five tests, and they cover the two colour helpers and the window arithmetic, which
are the parts with a rule to state. What the read added:

- `long_list` is handed `(rows, first, total)`: a page of rows, where that page starts in the
  whole list, and how long the whole list is. It then asks `offset()` where the list is scrolled
  to, and both of its subtractions assumed `first <= offset`. It is true today by a coincidence
  of two calls: the only caller with a page (side.rs's member list, 1051 and 1108) works out
  `first` with `offset()` immediately before handing it over, with the same selected row, total
  and height, so the second call returns the same number. Nothing in the signature says so, and
  a caller that computed its page a frame earlier would subtract past zero. Both are
  `saturating_sub` now, and `a_page_of_a_list_that_starts_past_the_scroll_does_not_fall_over`
  is the tripwire: a page starting at five with the list scrolled to nought, which is the panic
  the arithmetic used to be one caller away from.
- `thumb` takes `area.right() - 1` with no guard of its own, and is safe only because its one
  caller returns at 382 when the width is under three. Left alone, since the guard is four lines
  above the call and the function is private.
- `window()` clamps the cursor into the rows it is given, and its own test walks three totals by
  three heights by every selected row, which is the right shape for it.

Nothing else in the file can go under: `write` clamps its end to the buffer, `fill`, `tint` and
`veil` go through `intersection`, and `outline` returns below two cells wide or tall.

## side.rs read to the end: nothing to fix

1,341 lines, seven tests, and the three classes the night's panics came from, checked one by one.

Subtraction: every bare subtraction is either guarded (70 through `grid::title`, 987 and 1045
inside a height test, 702 and 713 inside `row < offset || row >= offset + height`, 1058 after
`row > 0`, 435 after the width test at 421, 337 after the width test at 248) or provably safe
(310, the caret, which is one cell). Division: 49 is a float, 89 divides by `count.max(1)`, 832
by three, 1054 by two on a row that came from a walk starting at `first`. Indexing: `edge()`
walks `area.top()..area.bottom()` at a column inside the area, and the face tiles are guarded by
`top + FACE.1 > inner.bottom()` before any cell is written, with `inner.width >= 18` covering
the other axis.

So the answer for side.rs is the least interesting one: it is careful already. Nothing changed
in it tonight.

What is left in the crate after this pass, by lines and tests: run.rs 22,875 and 498; app.rs
8,081 and 26; ui.rs 3,441 and 117; keymap.rs 2,001 and 21; adapter.rs 1,381 and 20; talk.rs
1,829 and 7; side.rs 1,341 and 7. The next read is talk.rs's drawing, which is the one file in
the drawing set whose direct buffer indexing has not been checked.

## adapter.rs - the string arithmetic, checked

1,381 lines and twenty tests, and a different class from the cell counts: a panic here would be
a byte boundary in the middle of somebody's name rather than a subtraction below zero. Every
slice in the file, and why it holds:

- 902-905, `shorten`: the cut comes from `char_indices().nth(max)`, so it is a character
  boundary by construction, and `max` past the end is the None arm rather than a panic.
- 968, `split_at(at)`: `at` is where `find("<t:")` landed.
- 971, `from[3..end]`: `from` begins with `<t:`, so its first three bytes are `<`, `t` and `:`
  and the first `>` cannot be at an index below three - the earliest is `"<t:>"`, which gives an
  empty slice and no timestamp, which is the arm that already exists for it.
- 997, `&from[end + 1..]`: `end` is the byte index of a one-byte `>`.
- 1001, `&from[3..]`: three bytes that are known to be there.

Indexing: the only `[0]` in the file's production code is `people[0]` at 335 and 336, and the
match arm above it is `if people.len() == 1`. Everything else that indexes a number is a test.

Arithmetic: one subtraction, `card.truncate(most - 1)` at 788, and `most` is `24` or `8` from
the line above it, so it cannot go under today. It is `saturating_sub` now and the ellipsis is
only pushed when there is a row for it - the same shape as everything else tonight, and the
honest description is defensive rather than a fix. The divisions are a constant, a float, and a
`count / total` in floating point, which is infinity rather than a panic.

So adapter.rs is careful too, and the only change in it is one token.

## app.rs, first pass: the index arithmetic

8,081 lines and 26 tests, which is the worst tests-per-line in the crate (311 lines a test) and
the file where the state that everything draws from lives. The read so far is the arithmetic
that picks a row, because that is the family the highlight bug came from - the cursor clamped
against the row count rather than the filtered list.

What is already careful:

- every `len() - 1` in the production code is `saturating_sub` (2546, 2563, 4285, 5271, 5300),
  and the two bare ones (7484, 7603) are in tests.
- `focus_next` (6707-6716) does `(current + order.len() - 1) % order.len()`, and `order` is the
  four-pane array literal in the same function, so the length is a constant and cannot be zero.
- 5300, `(on - usize::from(on > at))`, only subtracts when `on` is greater than `at`, so it
  cannot go under.
- the index fields are `usize` and every assignment I found either comes from a `position()`
  that has already failed to `None` (6693-6699) or from a `saturating_sub` of a length.

What is not settled, and is the shape of the next pass: whether each assignment keeps the index
inside the list it points into. `self.message_index = index` (3837) and `self.channel_index = at`
(6020, 6038, 6441, 6454, 6547, 6681, 6699) take a number from a caller that has filtered, folded
or re-ordered a list, and the invariant is that the number is still in range afterwards. Reading
twenty-six functions to check that by eye is the wrong tool: the right one is a property test -
build the mock snapshot, drive every movement and every filter change, and assert after each
that the index is inside the list it names, including the empty list, the one-row list and the
list that shrank under the cursor. That is the next pass on this file and it needs a build to
be worth writing.

## The highlight invariant, as a property: 6a4fa2a and 090264c

The bug that was fixed earlier tonight in words - "the highlight was clamped against the row
count rather than the filtered list, so a shrunk list left the cursor past the end" - is one
instance of an invariant, and the invariant is now a test at both levels.

`Overlay` (app.rs, impl at 2344): three list lengths by six filters, and after each filter a
clamp, five moves in both directions, first and last. Every time: the highlight is below the
filtered length, or the list has no rows. The old test at 8069 checks one clamp on one shrink;
this checks the state after every way the list or the cursor can change. A second test takes the
cursor to the last row, filters everything away, and asserts the highlight lands on row nought
and stays there through moves and a `select_last`.

`App` (impl at 3092): the same walk for all four panes, twelve moves each including both ends
and a zero, then the same walk on a list with nothing in it. What is asserted is where the
cursor ended up, not that the clamp ran - which matters because `move_selection` clamps first
and then calls `skip_hidden` to step over folded rows, so a clamp that ran is not the same thing
as a cursor that is in range.

Both are the class of fault that survives a green build: nothing panics, nothing fails to
compile, and the symptom only appears when a person shrinks a window or types into a filter.

## app.rs: the channel index, and the one that can be nought on an empty list

Five assignments, and the question each one had to answer is whether the number is inside
`snapshot.channels` when it lands:

- 6020 (`open_thread_by_id`), 6038 (`settle_jump`), 6441 and 6454 (the fold toggle): every one
  comes from `channels.iter().position(...)`, so it is an index into that list by construction.
- 6681 (`restore_remembered_channel` and its neighbours): a chain of `position()`s ending
  `.unwrap_or(0)`. This is the only one that can set the cursor to nought on a list with nothing
  in it, which is what a server with no channels you can see looks like for a frame. Its only
  consumer is `unfold_row(0)`, and `unfold_row` returns early when `section_of(index)` gives
  nothing - so the empty list is safe by one `Option` rather than by the assignment. Worth
  knowing that is where the safety lives.

`skip_hidden` (6529-6549), which is the one that runs *after* the clamp: it returns on an empty
list, walks while the row is passed over with both ends checked, falls back to walking the other
way when the walk runs off, and only assigns when the result is in range. It also subtracts in
`isize` rather than `usize`, so the fallback cannot go under.

So the App's indices are all either `position()` results or guarded consumers. The invariant is
still worth the property test that now exists, because the *next* assignment added is the one
nobody will check by hand.

## post_index, and run.rs's tail

`post_index` (6582) is clamped inside the branch that guards it: the forum path returns before
the clamp when there are no posts, and the clamp is `(index + delta).clamp(0, len - 1)`. Nothing
to change.

The assignment at 6681 is now safe where it is written as well as where it is used. It was safe
only because `unfold_row` returns early when `section_of(index)` gives nothing, two hundred lines
away - and safety that depends on a distant early return is safety a refactor removes silently.
`restore_remembered_channel` now returns before it touches the cursor when the channel list is
empty, so the invariant holds at the assignment rather than at the consumer. Two lines, and the
comment says why.

run.rs's tail: the production code ends at 9613 and everything after it - 13,262 lines - is the
test module. So the file that looked like 22,875 lines with 498 tests is 9,613 lines of code with
498 tests, which is the best-covered file in the crate rather than the worst. That is worth
knowing before anyone ranks it again: the ratio that made it look thin was counting its tests as
code. The tail itself - `each_file`, `typing_in` and the action dispatch above them - has no
arithmetic on a window at all; it compares a composer length and an elapsed time, and both are
usize comparisons.


## A thread that is deleted while it is open (found, not patched)

`App::thread_open` is set when a thread is entered (`run.rs:281`, `6767`, `7723`, `8505`) and
cleared on the three ways out that exist: escape (`run.rs:4341`), going somewhere else
(`run.rs:6489`), and the two moves at `7133`/`7158`/`7800`. Nothing clears it when the thread
itself is deleted.

A deletion reaches the app only through the cache and the next snapshot rebuild; run.rs has no
`THREAD_DELETE` arm of its own. The test that sends one (`run.rs:20296`) asserts the post list
and `reading_channel()`, which is `thread_open` first and the channel underneath second - and it
deletes a post that is *not* the open one, so the open thread is never the thing that goes.

What follows if it does go: `App::composer_channel` (`app.rs:5999`) prefers `thread_open`, so
every message typed afterwards is addressed to a thread that no longer exists, and the pane
keeps drawing the thread's last known messages under a title for a thread the server has
forgotten. The refusal from discord is the first sign, and it reads as a send that failed
rather than a thread that is gone.

**Fix shape, and why it is not patched here.** Close it where the rebuild happens, when the open
thread is absent from the cache *and* it was there on the previous frame. The second half is the
whole of it: a plain "absent means deleted" in the per-frame pump would close every thread the
instant it was opened, because a thread that has just been entered has not been written to the
cache yet. That needs the previous frame's answer kept somewhere (the snapshot or one field on
`App`), which is a change to the pump, and the pump is the one place a guess without a build is
not worth making.

The test to write with it: extend the fixture at `run.rs:20238` - it already has a guild with
two threads, a `hear`, and a `turn` - set `app.thread_open = Some(("30".to_owned(),
"first".to_owned()))`, send `THREAD_DELETE` for `30`, turn once, and assert `thread_open` is
`None` and `composer_channel()` is the channel the thread hung off.


## `scenery/mod.rs::settle` indexes the frame buffer with the patch's own coordinates

`settle` (`scenery/mod.rs:287`) takes `free` and `page`, the per-frame buffers for the size the
terminal is now, and reads them at every home's patch - and the patch was worked out for the
size the terminal was when the home was placed. Three of the four places that read the buffers
do not clamp the way the rest of the file does:

- `295`: `(y..y + h).all(|row| (row * columns + x..row * columns + x + w).all(|at| free[at] || page[at]))`
  - neither `y + h` nor `x + w` is clamped, so a terminal that got shorter or narrower than the
  patch panics on the index. This is the one that runs for every home on every frame.
- `316` and `337`: `row * columns + x.saturating_sub(2)..row * columns + (x + w + 2).min(columns)`
  - the end is clamped and the start is not, so a patch past the right edge gives a **reversed
  range**, which panics before the slice is even taken.
- `325`: `page[(y + h / 2) * columns + x + w / 2]` - nothing clamped, and it is the one read that
  is not inside a `.get`.

The same class as the canvas and `long_list` panics fixed earlier tonight: safe while the size
only ever grows, a crash the first time the window is dragged smaller with a backdrop up.

**Fix shape, and the one judgement in it.** Clamp in the closure that turns a patch into cells,
using copies of `size.0` and `size.1` taken before the loop (the closure captures nothing today,
which is why it can be called while `self.homes` is borrowed mutably):

    let (columns, rows) = (self.size.0, self.size.1);
    let cells = |patch: &Patch| {
        let (x, y) = ((patch.x as usize / 2).min(columns.saturating_sub(1)),
                      (patch.y as usize / 4).min(rows.saturating_sub(1)));
        ((x), (y),
         (patch.w as usize / 2).min(columns.saturating_sub(x)),
         (patch.h as usize / 4).min(rows.saturating_sub(y)))
    };

and then a home whose patch is entirely off the buffer has to be treated as **leaving**, not as
having room: with the clamps alone its ranges come out empty, `.all()` on an empty range is
`true`, and `home.leaving` stays `false`, so an off-screen home would keep its slot for ever and
the room count would drift. So the `295` line becomes

    home.leaving |= x >= columns || y >= rows || !(...);

which also makes the ranges well formed before they are built. Not applied here because it is
four sites of geometry in the frame that draws under everything, and nothing has been compiled
since 06:30 - the first thing to do with the window, ahead of items 15 and 9, because a panic is
a crash and this one is reachable by dragging the window.


## Item 9, fixed: a row does what it says only when the card built it to do something

Two sites, both found by the same question: what decides which row was picked?

- **The profile card** (`run.rs:6912`, fixed in `ad59192`). `pick_profile` matched on the label,
  and the card's first row is the person's own name - so a member called "sign out" signed the
  account out, and one called "dm" opened a direct message. The rule the card already states for
  its "now" rows ("never the row's own words, because what a row does goes by those",
  `app.rs:1199-1204`) could not be applied to the name row, which is the card's heading. It did
  not have to be: every row the card builds to *do* something carries `key: Some("enter")`
  (`app.rs:1207-1325`), and the rows that are the person's own words carry their status mark or
  nothing. So `pick_profile` now returns `Action::None` unless the picked row carries that key.
  Test: `a_member_named_sign_out_does_not_sign_the_account_out`.
- **The people list** (`run.rs:7077`, fixed in `1264881`). `pick_people` decided "start the group
  dm" by the label, and the member rows are labels too - so a member with that name started a
  group dm with whoever was already picked. Here every row carries `key: None`, so the key cannot
  separate them; the row that starts it is the **last** one the list builds (`app.rs:1993`), so
  it is now found by its place: the picked row's position in the unfiltered list, compared with
  the list's length. Test: `a_member_named_start_the_group_dm_is_a_member`.

The general shape, for the next card anybody writes: a row that does something is identified by
something the card put there for that purpose - a key, or a place - never by the words it shows,
because half of those words came from discord.


### `settle`, made mechanical

Verified against the tree at `d205f9a`: **every one of the four reads takes its coordinates from
the `cells` closure** (`scenery/mod.rs:289-292`), so clamping inside that closure fixes all four
at once and nothing else in the function has to change shape.

- `295` - `(y..y + h).all(|row| (row * columns + x..row * columns + x + w).all(...))`
- `316-317` - `row * columns + x.saturating_sub(2)..row * columns + (x + w + 2).min(columns)`,
  then `left[there].fill(false)`. With `x` clamped under `columns` the start can no longer pass
  the end, which is the reversed-range panic.
- `325` - `page[(y + h / 2) * columns + x + w / 2]`, inside the `inside` closure.
- `336-337` - the same two lines again for a home that has just been placed.

The clamp makes `x < columns` and `y < rows` always true, so every range built from them is well
formed and inside the buffer. The `leaving` guard at `295` is still needed for the reason above:
an off-buffer home has empty ranges, `.all()` on an empty range is `true`, and without the guard
it would count as having room for ever.

The test to write with it: place a home by calling `settle` at one size, then call it again with
`size` and the two buffers cut to a smaller size, and assert it returns without panicking and
that the home is marked leaving.


### Correction: that panic is not reachable, and this entry said it was

Reading the caller (`scenery/mod.rs:360-370`) settles it against the claim made above. On a size
change the whole `World` is replaced:

    let same = self.size == size && self.look == Some(look);
    if !same || clock.is_none() {
        *self = Self { look: Some(look), size, still, born, ..Self::default() };
        passed = 1000.0;
    }

`Self::default()` has `homes: Vec::new()`, and `homes` is only ever pushed in `settle` itself
(`343`), never restored from anywhere. So a resize empties the homes before `settle` runs, every
home in the loop was placed at the current size, and the buffers are built from that same size.
The four unclamped reads cannot be handed a buffer smaller than the patches were placed in, and
**dragging the window does not reach them**.

So the clamp is insurance, not a repair - the same category as `5fed7da`'s two guards and
`50a3258`'s budget. It is still worth taking, for one reason: the reset is what keeps it safe,
and the reset is also the thing somebody will want to change the moment they want the scenery to
keep its fish through a resize. Taking the clamp now means that change cannot become a panic.

It does not outrank the gate, and it should not have been put in front of the dave run.


## Named gap: a list opened from the settings replaces the form on screen (found 2 January)

The one red test left in `janem-tui`, and it is a UI owner's decision, not a bug I should settle.

`run::a_list_opened_from_the_settings_is_drawn_over_them` (`run.rs:10300`) opens the settings,
picks "single colours", and asserts the frame contains both "single colours" and "settings" - its
comment says "both are on the screen at once, which is the whole of it: the list does not take
the form away, it sits over it", and "the title is the one part of the form that is always above
it". The frame at 140x40 in `run1.out.txt` contains "single colours" and **no part of the form at
all**, title included.

The code is deliberate and says so. `ui.rs:167-182` keeps the form on screen under a list only
when the thing underneath is a **Profile card**:

    if let Some(under) = &app.back_to
        && !popup::shape(app, overlay.kind, area).1
        && under.kind == crate::app::OverlayKind::Profile

with the reason given in the comment above it: the settings are a **drawer**, laid out as one
with its parts down one side, so drawing it in a list's box puts its own edges beside the list's
and "the two outlines on the same cells read as a border gone wrong - which is the stray corners
SHELL-016b is about". So today a list opened from the settings takes the screen, and dismissing
it brings the form back (`back_to`), which is what the last assertion in that test checks and
passes.

Two ways out, and they are the UI owner's:

1. keep the form on screen under the list, which means solving the double-outline problem the
   comment names - the form's edges would have to give way where the list's box sits over it;
2. say plainly that a list from the settings replaces the form, and change that test and the
   sentence in this document at line 1751 ("is a box over the form rather than a drawer across
   it, so the form shows round it") to match, because that sentence is only true of the Profile
   card today.

Until one of those happens the test stays red. It is not to be deleted or weakened: it is the
only thing holding the question open.

## Are the two popup fixes reachable? (read at 6639341)

The question was whether `ea06401` (the title given the room it needs) and `3addf96` (the typing
line, and the caret past the end of the card) are drawn by anything but their own tests.

They are. `ui/popup.rs:70-90` is where a popup's width is decided, and `shape` floors nothing: in
the drawer case the card is `area.right() - pane.x` whenever the pane is narrower than 66, so the
card is exactly as wide as the pane. The comment at 311-313 says the same in words - every width
in there is a subtraction from the one before it, and "a card narrower than what the rows inside
it ask for is what a small terminal gives: each step saturates". Any title longer than the card,
or any line typed past its end, lands in that arithmetic at any window size.

What is *not* reachable through the interface is the extreme case the picture-card test uses:
`ui.rs:112-116` refuses to draw the interface at all below 24x9 on the main screen and says
"needs at least 24x9" instead, so a three-column card is a unit test of the drawing function
rather than a screen. That distinction is worth keeping: a test at three columns proves the
arithmetic saturates, not that somebody will see it. The two fixes above are the ones with a user
behind them.

## `ui/forum.rs`, read line by line (no build: the 09:00 window is closed)

Read end to end, 201 lines, at `614b6de`. Three things, all from the arithmetic rather than from a
frame: nothing here was compiled or drawn, so each is a finding to verify, not a fix to apply.

**1. A pane shorter than one tile draws no posts at all, and reads as an empty forum.**
`grid` (`ui/forum.rs:13`) works out `tall` (8 rows at a narrow tile), then `visible`, then draws
each tile and does `if tile.bottom() > grid.bottom() { break; }` (`:57`). In a pane of fewer than
eight rows the very first tile fails that test and the loop breaks before drawing anything. The
sidebar still shows a post under the cursor and Enter still opens it, so the screen says the forum
is empty while the list beside it says otherwise. The test that covers this case,
`the_tiles_in_a_narrow_pane_draw_and_do_not_fall_over`, draws into `Rect::new(0, 0, 20, 3)` and then
asserts only that the buffer's area is unchanged: it proves nothing panicked, not that the pane says
anything. The fix shape is to clip the first tile to the pane rather than drop it, or to draw the
newest post as a single row when there is no room for a tile.

**2. A post with tags and no marks loses three columns of tag text.**
`:152` computes `let kept = spans.iter().map(...).sum::<usize>() + 3;` and then only pushes the
three-space separator `if !spans.is_empty()` (`:155`). For a post that is neither pinned, closed nor
locked, `spans` is empty, so `kept` is 3 while nothing occupies those columns: `left` at `:158` is
three cells short and the tags are cut for a separator that was never drawn.

**3. The empty-forum line is centred by characters, not cells.**
`:20` does `area.width.saturating_sub(said.chars().count() as u16) / 2`, while everything else in
the file measures with `cell_width`. The sentence carries a key label, so a label with a wide glyph
puts the line off centre by one cell per glyph. `ui/text.rs` opens with "everything here counts
cells rather than letters, because a terminal does", and this is the one line in the file that does
not.

Not findings, checked and dropped: the grid's `columns` cannot be zero (`clamp(1, ...)` then
`.min(posts.len())`, and an empty list returns early), and the tile highlight cannot point at a
different post than Enter opens, because `sift_posts` (`app.rs:5976`) replaces `snapshot.posts`
itself and every caller that can shrink it resets or clamps `post_index` afterwards (`run.rs:1118`,
`:4130`, `:8608`).


## `ui/text.rs`, read line by line (no build: the window is closed)

195 lines at `97bc44c`. This is the module every screen measures with, and its own opening line is
the rule the whole interface is held to: cells, not letters.

**1. Six functions, one test, and the test is about `wrap`.**
`fit`, `fit_keys`, `fit_tail`, `fit_path`, `wrap_kept` and `draft_rows` have nothing holding them.
The single test, `a_word_wider_than_the_line_goes_on_under_itself`, covers `wrap` alone. `fit` is
the one every row in the client goes through: it cuts a title to a width, prefers a word boundary,
and appends the ellipsis. A change to it is a change to every list on every screen, and nothing
would say so. If one test is written into this module, it is `fit` at widths 0, 1, 2, 3 and a width
that lands exactly on a word boundary.

**2. `fit_tail` counts letters where the rest of the file counts cells.**
`:72` tests `text.chars().count() <= room`, and `:79` subtracts `kept` (the extension's
`chars().count()`) from `room`. Every other function here uses `cell_width`. A file name with a
wide character in it therefore comes back wider than the room it was given, which is the one thing
the module exists to prevent. The fix is to make both of those `cell_width`.

**3. `fit_keys` promises whole keys and does not always keep the promise.**
`:56` removes parts until the joined hint fits, never removing a part that starts with `esc` or
`q `, and when every part is one of those it removes the last. Then `:60` calls `fit` on what is
left, which can still cut the final key mid-word with an ellipsis. The promise in the doc comment
("whole ones only") is true while more than one part remains and false at the end. Either the last
step should be to drop parts until it fits with none cut, or the comment should say the tail may be
cut.

Not findings, checked and dropped: `fit`'s `out.truncate(out.trim_end_matches(..).len())` is sound
because the trimmed value is a prefix of `out` and its byte length is therefore a boundary; the
`width - 1` arithmetic in `fit` and `fit_path` cannot underflow for any `width >= 1` because both
functions return early at 0; and `wrap`'s handling of a word wider than the line is right, including
the leading-space case, which is what its one test is about.


## `ui/grid.rs`, read line by line (no build: the window is closed)

262 lines at `5b0d898`. This is the best-tested file in the interface and it should be the model
for anything rewritten: four tests, one of which sweeps every window from 60 to 600 across all four
focuses and three widths, and another that walks the narrow-window range 24 to 60 asserting the
columns still sum to the window. Nothing here needs fixing. Two notes for whoever reads it next.

**1. The comment promises 40 and the test allows 32.** `TALK_LEAST` is 40 and its comment says the
conversation "keeps at least this much whatever the lists were dragged to". The third test asserts
`(32..=TALK_MOST).contains(&talk)`. In the branch that matters the give-back in `Grid::of` does hold
40, so the comment is true of the code as written; the slack in the test is what would let a
regression to 32 pass. If the invariant is 40, the test should say 40.

**2. The narrow branch is a different layout, not a smaller one.** Under `TWO_FROM` (60) `Grid::of`
returns one pane at a time and the other three widths are zero, so every sum-to-the-window
assertion has to be read as "the panes that exist sum to the window". The second test says that
correctly (`widest == 1`). Anything that draws assuming four panes should be checked against it,
because at 24 to 59 columns three of them are zero-width rather than absent.

The four steps of narrowing are worth keeping exactly as they are: people, then the servers' names,
then the servers. The first test walks that order at every width from 60 to 500 and would catch a
regression that moved one step out of order.


## `ui/head.rs` and `ui/status.rs`, read line by line (no build: the window is closed)

113 and 220 lines at `3f200d1`.

**1. The status line names several keys in words instead of reading them from the keymap.**
`hint` (`ui/status.rs:159`) is the one place in the client that says which keys work right now, and
its strings mix both ways of knowing a key: some come from `app.keymap.keys_label(Binding::...)`,
and several are typed out by hand â€” `[/] pick  m mute  +/- vol  s share` in the call line (`:181`),
`j/k pick a post`, `esc back` in the forum line (`:188`), `i type`, `esc channels` in the messages
line (`:203`). `keymap.rs` exists so that "the keymap screen and the help are one table"; a rebound
key is named wrongly here, and the status line is the one that is on screen all the time. The fix
is mechanical: name every one of those through `keys_label`/`first_label` the way the neighbouring
ones already are, and let the line give up whole keys at a time as it already does.

**2. The head's right-hand end has no test, and it is the end with the arithmetic.**
`draw` (`ui/head.rs:18`) puts "N is out", "deafened" and the call label at the far end and decides
whether they fit with `both = began + wide` and `area.width > both + 4`. The test covers the name
and the version at 20 and 8 columns and nothing else. Two spans at once, at a width where they
nearly fit, is the case that can put the right end over the name â€” the same shape as the message
link test that asserted a distinction the code did not make. A test at the width where
`both + 4 == area.width` and at one column less would hold it.

**3. The head's doc comment says the place is drawn "in the middle"; it is drawn after the name.**
`:57` puts it at `area.x + 1 + began + 2`, so the spare room is used as a width rather than as
space either side. That is a reasonable choice â€” a centred place would move as the version string
changes length â€” but the comment reads as a promise about position, and the next person will
believe it.

Not findings, checked and dropped: the status line's `look_button` cannot be a stale hit region.
`ui.rs:302` sets a fresh `Regions { look_button: None, notice_card: None, .. }` at the top of every
frame, so a line that draws no button leaves none behind. That suspicion was worth having, because
`status.rs` only ever sets the field and never clears it.


## `ui/write.rs`, read line by line (no build: the window is closed)

529 lines at `e1b1448`. The composer: the strip that is typed on, the banner over it that says
what enter will do, the count, and the suggestion list. Two tests, both about narrow boxes.

**1. The sent-flash writes a row it has not checked is inside the area.**
`composer` (`ui/write.rs:246`) draws a light along the top edge of the box when a message has just
gone: `if sent < 1.0 && field.width > 4 { for x in field.left()..field.right() { let cell = &mut
buf[(x, field.y)]; ... } }`. `field.y` is `area.y + 1` whenever a banner is up (`:238`), and the
guard only checks the width. In a box of one row the banner takes the only row, `field.height`
becomes 0, and that index is outside the buffer. The file's own test draws exactly that box
(`Rect::new(0, 0, 20, 1)`) and passes because the flash is not in flight: `motion.fired` returns
1.0 when nothing is animating. A message sent and then a window resized to a one-row composer, in
the same few hundred milliseconds, is the case that panics. The guard is `field.height > 0`.

**2. Ten things compete for one banner row and their order is the whole design.**
`banner` (`:52`) returns the first of: over the limit, editing, held files, a command's next
argument, the suggestion keys, why this channel cannot be written in, slow mode, posting a forum
post, replying, and the thread. The comment explains the first three and the rest follow by
implication. Nothing tests the order, and it is the kind of thing a tidy-up reorders. A test that
sets two of them at once and asserts which sentence wins would hold it.

**3. `count`'s 28 is a magic number the test had to reverse-engineer.**
`count` (`:175`) only says the sentence ("30 over", "12 left") when `area.width > cell_width(&said)
+ 28`, and the second test's own comment records that it first asked for forty columns and was
wrong. A named constant beside the function would save the next person that derivation.

Not findings, checked and dropped: the suggestion list cannot underflow (`wide` is capped at
`area.width - 4`, and a pane too short for a list returns before `area.bottom() - up`), the cursor
column cannot fall outside the strip because it is clamped to `input.width - 1`, and `height`'s
`clamp(3, 10)` and `least`'s `3 + banner` cannot disagree because the layout reserves `least`.

## `ui/talk.rs`, read line by line (no build: the window is closed)

1,846 lines at `6ce4a3f`, the largest file in the interface and the one that decides what a
conversation looks like. Eight tests, all at `:1714`, and they hold the layout rather than the
drawing: the floor, half a page through a message taller than the window, half a page between
short messages and its stop at both ends, the window never settling past the end of the
conversation, grouping (never across a missing clock, never for the first in a channel), the
sentence that counts what is new, and a narrow pane drawing without falling over.

**What it is for.** `messages` (`:236`) is the whole pane: it turns the snapshot into `Piece`s,
hands them to `window` (`:765`) which decides the line at the top, hands that to `settle`
(`:874`) which eases the drawn position toward it, and then draws. Everything else is one of
those three or one line of the drawing: `rule` `:936`, `nothing_said` `:965`, `stale` `:1023`,
`lines_of` `:1071`, `extras` `:1222`, `files` `:1291`, `pictures` `:1311`, `reactions` `:1477`,
`typing` `:1504`, `notice` `:1568`, `notice_in_foot` `:1639`, `call_strip` `:1678`.

**What it may call.** `app.talk` (the `Memory` cell, `:22`: channel, newest, anchor, top, height,
lengths, laid, rows, spots, going, reserved, released, stood, hold), `app.motion` by string key
(`gone:talk:{id}`, `said:{id}`, `landed:{id}`, `ruled:{showing}`, `page:{channel}`, `below`,
`typing`, `bar:{id}:{at}`, `chip:{id}:{name}`, `sent`, `stir`), `paint::{write,tint,veil,mix,frame}`,
`markdown::{spoken,plain,card_line,lines_after,lines_open}`, `crate::media` and `crate::sharp` for
pictures and emoji, and `app.regions` for the notice card's mouse target.

**What a row can be.** `Piece` (`:209`) is `Air`, `Rule(words, token)` (a day, or the line that
says how much is new), `Said(index, said)` and `Line(index, lines, at)`. A message is one `Said`
per line of its head plus one `Line` per line of its body; `spans[index]` is the range of pieces
it occupies and `opens[index]` is where its first line starts, which is what `window` moves by.

**1. `extras` measures the poll bar on one string and draws another.** `widest` (`:1227`) is taken
from `message.extras` as they are, and the loop under it (`:1235`) draws
`markdown::card_line(line, open)` instead. `card_line` replaces a hidden run with `covered(...)`,
and `covered` (`markdown.rs:170`) writes `░` - one of the two characters `full` (`:1226`) looks
for - and writes one per cell, so a wide character in a spoiler becomes two. A poll option that
hides something before its bar therefore gets the mask found as its bar, and `name` is measured on
the covered string against a `widest` measured on the raw one: `widest + 2 - cell_width(name)`
(`:1273`) is an unclamped subtraction. Debug build, that panics; release, it draws a line of
spaces and a broken bar. The fix is to compute `widest` inside the loop over the `card_line`
output, and to make `:1273` saturating.

**2. The call strip's keys are the only copy of them, and they are typed in.** `call_strip`
(`:1690`) draws `"m mute  v leave"` as a literal, while the rest of the file asks
`app.keymap.keys_label(...)` for every other key it names (`:713`, `:842`, `:1006`, `:1184`,
`:1322`, `:1357`, `:1401`, `:1658`). `Binding::VoiceMute` is `m` and `Binding::Voice` is `v` by
default (`keymap.rs:1070-1071`) and both are rebindable. The comment above it says this is the
only place the keys for leaving a call are written down, which is exactly why the literal is the
wrong thing to write there: after a rebind the only copy is wrong. `keys_label(Binding::VoiceMute)`
and `keys_label(Binding::Voice)` are the fix.

**3. `fresh`'s `known` is always true, so its other half is dead.** `fresh` (`:1468`) is given
`known` to tell a chip on a message that was already here (animate it in from none) from a chip on
one that has arrived with its reactions already on it (do not). Its only call site (`:1492`) passes
`true`. So every reaction chip on a message that lands already carrying reactions - a page of
history, a resume after a reconnect - plays the grow-in it was written to skip. Either pass whether
the id was in `memory.newest`/`memory.rows` last frame, or drop the parameter and the sentence in
the comment that describes it.

Not findings, checked and dropped: `window`'s `height - 1` (`:804`) and `inner.width -
column.text` (`:730`) cannot underflow, because `conversation` (`ui.rs:345`) gives the pane
`Constraint::Min(3)` and `Column::of` (`ui.rs:91`) fixes `text` at 2 and floors `measure` at 10;
`floor` (`:746`) and `fits` (`:805`) subtract only between monotonic values; the fold at `:850`
leaves `memory.lengths` at the unfolded length, which is what the half-page branch at `:788`
wants; `memory.rows` records only messages with a row on screen, so a message that goes while
scrolled off holds no air, which is right; and the `going`/`released`/`hold` bookkeeping
(`:437`-`:522`) puts the room a message gave back where it stood rather than at the end, which is
the fix for the jump the comment above it describes.

## `ui/side.rs`, read line by line (no build: the window is closed)

1,341 lines at `465f654`. The three lists either side of the conversation: the servers
(`guilds`, `:246`, with the folder walk in `rail`, `:123`), the channels of the open server or a
forum's posts (`channels`, `:420`, `channel_list`, `:438`, `posts`, `:807`), and the people
(`members`, `:968`). Seven tests at `:1166`, and they hold: the folder marker's colour read off a
drawn cell, the presence dot on a dm row (and a count winning over it), `plain`/`spoken`, the face
marks in `members` counted on the buffer, a nameless folder's label, and two that are really
`paint::list` tests living in this module (a row drawn for the moment it takes to leave, and a
swapped list fading nothing).

**What it is for.** Each list is one function that builds `Row`s, hands them to `paint::list` or
`paint::long_list`, and then records where they landed for the mouse. The shared pieces are
`title` (`:17`), `edge` (`:38`, the divider, which also carries the pull and the scroll thumb),
`holds` (`:63`, whether the keys are in this list), `body` (`:68`) and `landed` (`:74`).

**What it may call.** `app.motion` by string key - `title:{pane:?}`, `edge:{pane:?}`,
`badge:{key}`, `folder:{id}`, `open:{section}`, `loud:{id}`, `people:{guild}` - plus
`motion.unfold`, `motion.to` and `motion.cycle`; `paint::{fill,write,list,long_list,offset,mix,
legible,quiet,width_of,frame}`; `super::{fit,person,tint,wrap,grid::title,grid::initials}`; and
`crate::sharp` for the face block. It writes six mouse tables: `guild_rows`, `channel_rows`,
`thread_rows`, `more_rows`, `post_rows` and `member_rows`.

**What a row is.** `Row { left, right, key, quiet, inert, heading, veiled }`. `inert` rows are
drawn but the keys never land on them (spacers, headings, thread branches, the people in a call);
`veiled` is the unfold animation's share; `quiet` is the open channel or the open server. The
tables are keyed by the thing clicked, not by the row: `landed` (`:74`) is given an owner per row
and returns one place per *item*, which is why a folder row owns its first server (`:340`) and a
voice channel owns its participants (`:673`).

**1. Two key letters are typed into the text and a third is asked for properly.** `channel_list`
tells an empty list `"pick a server, h moves there"` (`:683`) and `call` writes `"f filter on"` /
`"f filter off"` (`:773`), while `members` asks `app.keymap.keys_label(Binding::MembersMore)`
(`:1033`). Both literals are right for the default keymap - `h` is `PanePrev`'s first key
(`keymap.rs:1006`) and `f` is `NoiseFilter`'s (`keymap.rs:1088`), and the servers are the pane
before the channels (`app.rs:6714`) - but both are rebindable, and these are the only two places
in the file that would not follow a rebind. `keys_label(Binding::PanePrev)` and
`keys_label(Binding::NoiseFilter)` are the fix.

**2. Five width tests count characters where the rest of the file counts cells.** `guilds`
decides whether a count gives way with `paint::width_of(&right) + name.chars().count() >= base`
(`:324`); a thread branch's room is `width - mark.chars().count()` (`:623`); `activity` (`:933`)
compares `line.chars().count()` to the width three times (`:934`, `:941`, `:951`); and `members`
decides whether the "n more" row fits with `long.chars().count() > width + 1` (`:1036`). A name,
a thread title or a song in CJK or emoji is two cells per character, so each of these reads it at
half its width: a name gets cut a column short, an activity line keeps a word it has no room for.
`paint::width_of` is already imported and used a few lines from each of them. Cosmetic, not a
crash.

**3. `call`'s `under` is always zero.** `call` (`:736`) indents its rows by `under` and subtracts
it from the name's room (`:753`), and its only caller passes `0` (`:655`). The indent exists for a
call nested under something that never happened. Same shape as `fresh`'s `known` in `talk.rs`:
either give it a caller that uses it or drop it.

Not findings, checked and dropped: the `under - 1` at `:270` cannot underflow because `rail`
pushes a folder's children directly after the folder row and never a child on its own;
`2 - paint::width_of(&left)` at `:310` cannot underflow in the short rail because `left` holds at
most the one-cell caret there (the `"  "` indent is only pushed when `!short`); an open folder's
row is kept out of the keys' walk by `walk`'s `!entry.inside.is_empty()` filter (`:225`) while a
closed one keeps the server being read (`:229`), which is the pair of behaviours the comments
claim; an open folder repeating its children's counts is deliberate (`:180`); `landed`'s
`item - offset` is guarded by `skip` and `take`; `members`' `area.bottom() - 1` (`:1045`) is
inside `if inner.height > 5`; and the face block's bounds are guarded twice, by `faces =
inner.width >= 18` (`:994`) and by `top + FACE.1 > inner.bottom()` (`:1117`).

One coverage gap worth naming rather than fixing: nothing tests `channel_list`'s row building -
the fold, the filter that keeps a category only while something under it survives, the three
thread branches and the "and N more" row, or the voice participants drawn under their channel.
That is the bulk of the file and it is only ever exercised by eye.

## `ui/login.rs`, read line by line (no build: the window is closed)

849 lines at `dd9227f`, and the best-covered file of the set: ten tests at `:582`, one of which
draws fourteen different steps at twelve sizes and asserts the words each of them must say
(`every_step_says_what_it_is_and_how_to_leave_it_at_every_size`, `:695`), one that reads the code
back off the cells the way a camera would (`scanned`, `:779`), one that walks the refused-password
shake frame by frame and then asserts it comes to rest (`:724`), and one that asserts no password
is ever on the screen at any size (`:750`).

**What it is for.** The first screen: five glazed tiles for the name (`name`, `:535`, drawing from
`NAME`/`LETTERS` with the j's dot hopping while something is waited for), then the step. A step is
`step` (`:130`) building `Block`s of `Line`s - `Words`, a numbered `Row`, or a `Field` - which
`lines` (`:356`) draws and fades in one row at a time. A QR step is the exception and goes to
`scan` (`:464`), which places a code (`place`, `:444`, trying margins 4, 3, 2 and beside-then-under)
and draws it two squares to a cell (`squares_of`, `:519`).

**What it may call.** `janem_discord::sign_in::{About, Doing, MfaMethod, QrCode, Step, Way}` and
`SignIn` for everything it displays, `app.motion` by key (`refused:{why}`, `login:{at}`,
`step:{step:?}:{at}`, `login:dot`, plus `cycle` for the dot's hop and the voice-style breath),
`paint::{fill,write,keys,veil,outline,BLACK}`, `super::{cell_width,fit,wrap,grid}`, and
`write::sentence` / `text::fit_keys`. It reads no `keymap` at all.

**What a row can be.** `Line` (`:70`) is `Words(Vec<Span>)`, `Row(number, words, here)` or
`Field(label, text, here)`, and a `Block(u8, Vec<Line>)` carries how soon it goes when there is no
room: `squeeze` (`:291`) drops weight 4 first and weight 0 never, which is what keeps the step's
title and its keys on a 30x10 terminal.

**1. Five subtractions are unguarded and each is safe only because of a guard in another
function.** `:326` `area.height - 2 - name_rows - gap * 2` is safe because `paint` (`ui.rs:116`)
returns before `login::draw` is ever called under 30x10. `:333` `area.width - NAME_WIDTH` is safe
because `big` (`:309`) already requires `width >= NAME_WIDTH + 6`. `:405` `area.right() - x` in
`field` is safe because `least`'s 30 columns make `(area.width / 3).clamp(10, 16)` always land
inside. `:496` and `:497` in `scan` are safe because `place` (`:444`) refuses any size that does
not fit. `:512` `at.bottom() - 2` is safe because the `under` case reserves eight rows and the
`beside` case puts the code at `card.y + 1`. Every one of them is correct today. Each is a debug
panic waiting for the day somebody lowers `least`, relaxes `big`, or lets `place` return a size it
has not checked - and none of them is on the screen the person is looking at when it happens.

**2. The legend is literal and the handler is a fixed match, so they agree.** The key lines in
`step` are literals (`:166-169`, `:188`, `:220`, `:237`, `:258`, `:279`, and `"esc stop"` from
`back`, `:151`) and this file never reads the keymap. That is right rather than wrong: the keys are
a fixed match in `run.rs:1567-1588` (`enter`, `esc`, up/down, `tab`/`backtab`, `q`, `j`/`k`,
digits for the numbered rows), which is the one screen where nothing has been configured yet. Two
small drifts to know about rather than fix: the handler also takes the arrow keys where the legend
says `j/k`, and it takes a digit to pick a way in where the legend says nothing about digits - the
rows carry their numbers, so it is discoverable, and neither is wrong today.

Not findings, checked and dropped: `veil` intersects its rect with `buf.area` (`paint.rs:203`), so
the `width: area.width + 1` row at `:392` cannot write past the buffer; `name` bounds-checks its
own cells (`:570`) because it is the one thing here drawn at an absolute place rather than into a
`Rect`; `squares_of` writes without a check but its card comes from `place` and `left`/`top` are
derived from the same size; `field`'s `(area.width / 3).clamp(10, 16)` explains the 16 in its
comment and the 10 is the label's own width, which is where the two constants belong; and the
small-window test's "scan a code with your…" comes from `wrap`, so a cut line is dotted rather
than chopped.

## `ui.rs`, read line by line (no build: the window is closed)

3,441 lines at `3a68ff4`, but only 440 of them are drawing: ten functions. The other three
thousand are 129 tests, which is where most of the janem-tui suite's 864 comes from.

**What it is for.** `draw` (`:100`) is the frame: motion begins, the picture pass is told whether
pictures are on, `paint` draws, the sharp pass collects the cells that are marked for a picture,
motion ends. `paint` (`:109`) holds the least-size guard (30x10 signing in, 24x9 after), dispatches
to `login::draw` or `main`, fades a screen up the first time it is seen (`dawn`), and then does the
overlay work: the room goes quiet behind a popup (`hush`), a form stays visible under the list
opened from it, the picture viewer draws itself and is kept as a page, and a popup on its way out
folds away (`popup::leave`). `main` (`:260`) lays the header, the four columns, the status line and
the foot, writes `app.regions`, and calls `preview` and `scene`. `conversation` (`:345`) lays the
conversation pane's five rows and calls into `talk` and `write`. `scene` (`:223`) runs the look's
scenery behind everything. `preview` (`:388`) draws a watched share.

**What it may call.** The nine submodules, `paint::{fill,write,frame,veil,legible,mix}`, the theme's
tokens and grounds, `app.motion` by key (`dawn`, `hush`, `viewer`, `scene:{look}`, and the four
glides `rail`, `channels`, `members`, `strip`), `crate::scenery`, and `app.world` for the scene.

**What it owns.** `app.regions` - `window`, `rail`, `channels`, `messages`, `members`, `composer`,
`header_threads`, `notice_card`, `look_button` - plus `message_rows`, `popup_area`, `list_offsets`,
`hush`, `scene_at` and `scene_clock`. Every other module reads those to know where things are.

**1. A passing test's comment says it proves a defect the code has since fixed.** The doc comment
on `a_message_deleted_out_of_the_middle_does_not_move_what_is_under_it` (`:689`) reads "it does
move, and this test is the proof of it ... left ignored rather than deleted so the defect has a
frame-by-frame test waiting for it". The test is not ignored - there is no `#[ignore]` anywhere in
`janem-tui/src` - and its assertions (`:753`-`:764`) require that no row moves. It passes at this
head, so the paragraph is describing a bug that the `pinned`/`held` work in `talk.rs` has already
fixed. The risk is the next reader: a comment that calls a green test a known failure is how a good
test gets deleted, or how somebody spends an evening chasing a defect that is gone. It needs
rewriting to say what the test now holds, which is that the window is pinned for the whole of a
leave so a delete out of the middle cannot shuffle what is under it.

**2. Two of the frame tests print on every run.** `a_message_that_is_leaving_does_not_move_the_one
_above_it` (`:615`) and the test above both call `eprintln!` with whole frames - six of them in the
second (`:639`, `:642`, `:650`, `:662`, `:663`, `:678`). They were scaffolding for finding the step
where a row moved, and they stayed. The gate's output is what a person reads when something breaks,
and 864 passing tests should not each be carrying a frame dump.

Not findings, checked and dropped: `preview`'s card cannot write outside the buffer - the comment
at `:405` says why and the arithmetic agrees, `x` lands at most on `right - 3` and `y` on
`bottom - 3` - and its two `tone` divisions are both floored below `len`, so the `.get` cannot miss;
`main`'s `rail + index + members` (`:292`) can sum past `main.width` while three glides are
mid-flight after a resize, but `saturating_sub` then makes the conversation zero wide and every
column is intersected with `main`, so the frame clips rather than panics, and the raw add needs a
65,000-column terminal to overflow; `grid::Grid::of` (`grid.rs:155`) hands back any overage from
lists dragged wider than the window before `ui.rs` ever sees the numbers; `Column::of` floors
`measure` at 10, which is what keeps every subtraction downstream of it in `talk` and `write` safe.

## Every finding in one place, worst first

Ten files read line by line with no build since 09:00. This is the whole list, so it can be handed
over without reading the four thousand lines above. Nothing here has been compiled.

1. **`popup.rs:693` - an infinite loop that freezes the client.** `draw_picture`'s key-fitting
   loop refuses to remove either of its last two keys and then asks again, so a card narrower than
   them spins forever. The avatar preview has exactly two keys and 42 cells of them, so setting a
   profile picture on any terminal under about 42 columns hangs with no message and no way out.
   **Fixed in `3a68ff4`** (`else { break; }`) with a test at `:1224`; unverified until the 04:00
   build.
2. **`talk.rs:1273` - an unclamped subtraction between two different measurements.** `extras`
   measures `widest` on the raw extras line and `name` on the `markdown::card_line` output;
   `card_line` swaps a hidden run for `covered(...)`, which writes `░` (one of the two characters
   the poll bar is found by) one per cell. A poll option hiding a wide character under a spoiler
   gets the mask found as its bar and `widest + 2 - cell_width(name)` goes negative: a debug panic,
   a line of junk in release. Fix: measure inside the `card_line` loop and saturate.
3. **`login.rs:326`, `:333`, `:405`, `:496`, `:497`, `:512` - five subtractions that are safe only
   because of a guard in another function.** `paint`'s least-size early return, `big`, `place` and
   `least`'s 30 columns are each holding one of them up. Correct today; a debug panic the day any
   of those guards moves, on a screen somebody is looking at.
4. **Key letters typed into on-screen text: `talk.rs:1690`, `side.rs:683`, `side.rs:773`,
   `popup.rs:1152`, `:1155`, `:1159`, `:1163`.** Six places tell a person which key to press
   without asking the keymap. Every one is right for the default keys and wrong after a rebind -
   and the rest of all three files uses `keys_label`, so the pattern is already understood. Two of
   them (`popup.rs`'s) need a signature change because `empty_line` is given no `App`.
5. **Width tests in characters instead of cells: `side.rs:324`, `:623`, `:934`, `:941`, `:951`,
   `:1036`.** A name, a thread title or an activity line in CJK or emoji is two cells a character
   and each of these reads it at half its width, so it is cut a column short or keeps a word it has
   no room for. Cosmetic.
6. **`ui.rs:689` - a green test whose comment says it is a known failure.** Seven lines describing
   a defect that has been fixed, on a test that is not ignored and passes. Rewrite the comment.
7. **Parameters with one hardcoded value at every call site: `talk.rs:1468` (`fresh`'s `known`),
   `side.rs:736` (`call`'s `under`).** Both have a branch that can never run. Either give them a
   caller that varies them or delete the branch and the sentence describing it.
8. **Coverage gaps worth naming.** `side.rs`'s `channel_list` row building - the fold, the filter,
   the three thread branches, the "and N more" row, the voice participants - is untested and only
   ever checked by eye. `talk.rs`'s draw pass is covered only by "a narrow pane draws and does not
   fall over"; its layout is well covered. `popup.rs`'s narrow-card test returns before the part
   that broke, which is why item 1 had no test.
9. **`ui.rs:615` and `:699` print whole frames with `eprintln!` on every run**, green or not.

The one red in the suite is not on this list and is not a defect to fix by reading: `run.rs:10331`
`a_list_opened_from_the_settings_is_drawn_over_them` is the named open question about which of two
drawings is right, and it stays red and unedited until the interface's owner decides.


## `ui/popup.rs`, read line by line (no build: the window is closed)

1,281 lines at `6b37778`. Every popup: the drawer that stands on the status line and grows out of
the composer (`draw`, `:233`), the card that opens beside a message or a person (`place`, `:131`),
and the picture viewer that takes the whole pane (`draw_picture`, `:554`). Five tests at `:1174`.

**What it is for.** `shape` (`:70`) decides how wide a popup is and whether it is a drawer; `rows`
(`:738`) turns the filtered items into `Row`s plus the mouse table, the selected row, how many
lines the cut row needs and what it says whole; `place` puts the card on the screen; `draw` builds
the whole card on a page buffer of its own and then hands it to `Leaving::lay` (`:188`), which lays
only as many rows on the screen as the open animation has reached, from the bottom up for a drawer
and from the top down for a card. `leave` (`:218`) folds the last page away again.

**What it may call.** `app.motion` by key (`popup:{kind:?}`, `leaving`, plus `enter`/`on`),
`paint::{fill,write,frame,shelf,veil,keys,list,width_of,THUMB}`, `super::{cell_width,fit,person,
plate,wrap,side::presence}`, `text::{fit_keys,fit_path}`, `app.regions` and `app.popup_area` for
the mouse, and `app.popup_rows` for what a click on a row opens.

**What a popup can be.** `OverlayKind` decides almost everything: whether it is about a message
(`about_a_message`, `:41`), whether its descriptions are plumbing rather than words (`hidden`,
`:707`), whether a row destroys something (`destroys`, `:1020`), and what an empty one says
(`empty_line`, `:1146`). `Leaving` carries the page, the card, the kind, how open it started
(`start`, so one popup replacing another starts from the other's size), how many of its rows are
there from the first frame (`fixed`) and which way it grows.

**1. The hint-fitting loop can spin forever.** `draw_picture` gives way from the middle until the
keys fit: `while hints.len() > 1 && cell_width(&hints.join("  ")) + 4 > card.width as usize { if
hints.len() > 2 { hints.remove(hints.len() - 2); } }` (`:693`). With two hints left the guard
refuses to remove either and the condition is unchanged, so the loop never ends. The avatar preview
reaches it every time: `sending` builds exactly two hints (`:672`), `"esc keeps the one there"` and
`"enter sends it"`, which is 42 cells with the margins - so setting a picture on any terminal
narrower than about 42 columns freezes the client with no message and no way out. The ordinary
viewer only escapes because its two survivors (`y link`, `esc closes`) come to 22 cells and the
main screen is never narrower than 24. The intent is in the comment - the way out is the last to
go - and the fix is the `else { break; }` the `if` was missing. Fixed here, with `a_card_too_narrow_for_its_last_two_keys_stops_rather_than_spinning` beside the other picture-card test - unverified, because the first build is at 04:00.

**2. `empty_line` has three key letters typed into it and no way to ask.** `:1155` says `"no
threads here, M on a message starts one"`, `:1159` says `"nobody is in the call, v joins a voice
channel"`, and `:1152`/`:1163` say `enter`. The first two are `Binding::NewThread` and
`Binding::Voice`, both rebindable; the function is `pub(super) fn empty_line(kind, scope)` and is
given no `App`, so it cannot look either up. This is the third file with the same shape
(`side.rs:683`, `side.rs:773`, `talk.rs:1690`) and the one where the fix is a signature change
rather than a substitution: pass the keymap, or the two labels, from the two call sites
(`:257` and the palette's own).

**3. The test that looks like it covers the picture card's edges returns before the part that
breaks.** `a_picture_card_narrower_than_its_own_edges_draws` (`:1210`) draws a 3x4 card, which is
honest about the subtraction it was written for - but a 3-wide card fails `inner.width < 4` at
`:605` and `draw_picture` returns there, so nothing after that line is exercised at any size by
any test. That is why finding 1 has no coverage. A test at 24x10 with `pending_avatar` set would
both draw and catch it.

Not findings, checked and dropped: `Leaving::lay`'s `clamp((fixed + 2).min(tall), tall)` cannot
panic because the low bound is itself clamped to `tall`, and its row copies stay inside the page
because `from` is `tall - shown + row` and `row < shown`; the card is only laid when
`card.intersection(area) == card` (`:222`), so its writes are inside the buffer; the scroll thumb
is written at `list.right()`, which is `wide - 1` and so still the last column of the sheet rather
than one past it; `typing_line`'s caret column is clamped to `end - 1` and its dropped-prefix loop
clamps its own range, so a line longer than the card cannot index past it; and the `short`/`most`
arithmetic cannot leave the keys row outside the page because `head` and `foot` alone make `tall`
at least three.







# What the backend offers that nothing calls yet

Written at `8b68517`, after a night of backend work that no interface has been written
against. Every command below exists in `janem_discord::Command`, is dispatched, and has a
test of its own in `crates/janem-discord/src/client.rs` - and none of them is sent by
anything in `janem-tui` or `janem`. Nothing here has been compiled: the first build is
04:00, and the tests have never been run.

The point of this list is that the compiler will not ask for any of it. `run.rs`'s event
pump ends with `_ => self.dirty = true`, so every new event below arrives, redraws, and
does nothing until somebody writes the arm. That is the one place a screen can look
current when it is not.

## Administration

| command | answers with | what the screen needs |
| --- | --- | --- |
| `KickMember { guild_id, user_id, reason }` | `CommandOk` | a member row action behind a confirm, with a reason field |
| `BanMember { guild_id, user_id, seconds, reason }` | `CommandOk` | the same, plus the delete-history window |
| `UnbanMember { guild_id, user_id }` | `CommandOk` | a row in the ban drawer |
| `ListBans { guild_id }` | `ListBans { bans }` | a drawer; each row has a user and a reason |
| `TimeOutMember { guild_id, user_id, seconds, reason }` | `CommandOk` | a duration picker; `None` lifts it |
| `ListRoles { guild_id }` | `Roles { roles }` | a role screen |
| `MemberRole { guild_id, user_id, role_id, on }` | `CommandOk` | a checkbox per role on a member |
| `RoleEdit { guild_id, role_id, edit }` | `RoleChanged { role }` | the permission bitfield editor; `edit` names only what changed |
| `DeleteRole { guild_id, role_id }` | `CommandOk` | a confirm |
| `ChannelEdit { guild_id, channel_id, edit }` | `ChannelChanged { channel }` | a channel screen; `edit` covers name, topic, position, nsfw, slowmode |
| `DeleteChannel { guild_id, channel_id }` | `CommandOk` | a confirm naming the channel |
| `ReorderChannels { guild_id, positions }` | `CommandOk` | drag, or a pair of keys |
| `SetPermission { channel_id, overwrite }` / `ClearPermission` | `CommandOk` | the overwrite editor |
| `EditGuild { guild_id, edit }` | `GuildChanged` | a settings drawer |
| `WelcomeScreen` / `EditWelcomeScreen` | `WelcomeScreen { screen }` | the list is the whole list: a channel left out is taken off |
| `AuditLog { guild_id, before, limit }` | `AuditLog { entries }` | a drawer; `model::audit_action` names the numbers, and its numbers are now checked against discord's table |
| `AutoModRules` / `AutoModRule` / `DeleteAutoModRule` | `AutoModRules { rules }` / `CommandOk` | a rules screen |
| `Webhooks { channel_id, guild_id }` | `Webhooks { webhooks }` | a webhook screen. the list never carries a token |
| `WebhookCreate { channel_id, name, avatar }` | `WebhookUrl { webhook, url }` | **the url is the credential.** it prints `<redacted>`; the pump copies `url.expose()` to the clipboard and drops it |
| `EditWebhook` / `DeleteWebhook` | `WebhookChanged` / `CommandOk` | the same screen |
| `EmojiCreate` / `EmojiEdit` / `EmojiDelete` | `CommandOk` | an emoji screen; the gateway announces the change and the cache is already updated |
| `StickerCreate` / `StickerEdit` / `StickerDelete` | `StickerChanged { sticker }` | a sticker screen. these answer with the sticker because `GUILD_STICKERS_UPDATE` is not handled - if it is, they can shrink to `CommandOk` |
| `InvitePreview { code }` | `InvitePreview { invite }` | a prompt to paste a link into; `rest::invite_code` takes a link or a bare code |
| `AcceptInvite { code }` | `CommandOk` | the same prompt; the server arrives as `GuildAdded` |
| `Invites { channel_id }` | `Invites { invites }` | a channel's invites, with `uses` |
| `RevokeInvite { code }` | `CommandOk` | a row action |
| `BoostSlots` / `Boost { guild_id, slot }` | `BoostSlots { slots }` / `CommandOk` | a boost row offering only slots where `in_use()` is false |
| `ScheduledEvents { guild_id }` | `ScheduledEvents { events }` | a row in the channel list |
| `ScheduledEventCreate` / `ScheduledEventEdit` / `ScheduledEventDelete` | `ScheduledEventChanged { event }` / `CommandOk` | a start-time picker. calling one off is `status: 4`, not a delete |

## Conversation

| command | answers with | what the screen needs |
| --- | --- | --- |
| `SendPoll { channel_id, question, answers, hours, multiselect }` | `CommandOk { message }` | a composer; the bounds are checked in the crate |
| `ForwardMessage { channel_id, message_id, from }` | `CommandOk { message }` | a "forward to" drawer; `from` is the original's channel, not the destination |
| `BurstReaction { channel_id, message_id, emoji }` | `CommandOk` | a second key on a message; it never toggles |
| `CustomStatus { text, emoji, expires_at }` | `CommandOk` | a row in the settings drawer; `None, None` clears it |

## The two that are easy to get wrong

`WebhookUrl` is the only event that carries a credential. `SecretUrl` prints `<redacted>`
from `Debug`, `Display` and `Serialize`, and the string is reached only through
`expose()`. Copy it, then let the value drop.

`model::Reaction` now carries `count_details`, `burst_colors`, `me_burst` and `burst`, and
`burst_count()` and `only_bursts()` answer the two questions a reaction row asks. A burst
drawn the same as an ordinary reaction is two different things drawn as one.
