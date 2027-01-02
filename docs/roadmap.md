# roadmap

## the reference

The parity target is a checkout of the reference client kept outside this project,
at `C:\Github Code etc v2\concord-reference`, on version 2.8.0, commit 79cc3c4.

It is read only. It is never edited, never committed, never copied into this repo
and never appears in janem's git history. It is there to answer "what does the
reference actually do here", and janem's own implementation is written from that
answer, not lifted from it. `parity.md` carries the feature list; when a feature is
modelled on something in the reference, that entry says what the reference does and
what janem does differently.

## done

- workspace, crate split, docs skeleton, readme in his voice
- login: a code scanned with a phone, an email and password, or a pasted token. the session
  is written to windows credential manager and never appears in a file, a log or a frame.
- backend: config, errors, ids, models, gateway with resume and heartbeat jitter,
  rest with per route buckets, rate limits, cache, local store, search, probe,
  attachment fetch.
- interface: five region frame, message list with markdown, code, emoji, replies,
  edits and images as half blocks, composer with autocomplete and multiline,
  overlays for actions, reactions, members, pins, inbox, search, settings and keys,
  member cards with dm and mention, direct messages, threads, uploads, store first
  history and member paging.
- keys are a file: `keymap.toml` written with every default on first start, read at
  start, reloadable from settings, and drawn into the help and the palette from that
  same file. `keys.md` owns it.
- render harness: `janem --dump-frame WxH --overlay name` draws one frame into a
  test backend and prints it, so every screen is checked at 100x30, 140x40 and
  180x50 without a terminal.
- forums with tags: a forum lists its posts, `M` writes one, tab picks the forum's
  tags, `F` narrows the list to one tag, and each post shows its tags after its title.
- the mouse: a click lands on the message under the pointer even when it takes several
  rows, a double click replies, a right click opens that message's actions, and a drag
  on the channel list's edge resizes it.
- sign out from settings, two presses, and the last channel read in each server kept in
  the config so opening a server goes back to it.
- multiple accounts: one session per account in the platform's store, a list in settings
  with the one in use marked, a switch that closes the connection before the other
  session is read, and a last row that signs in to a new account.
- the leader window: `space` opens a short list of single letters, each running an
  action, with the letters living in a `[leader_chords]` table in the keymap file so a
  bad name is reported rather than silently dead. `enter` runs the row under the cursor.
- a dead-end pass: every list that can be empty says why in one line instead of drawing
  an empty box, including when a filter is what emptied it, and every key that cannot
  work where it was pressed says what it needs instead of doing nothing quietly. the
  empty lists are checked across seven lists at 100x30, 140x40 and 180x50.
- sending a sticker: `G` opens the picker with the server's own stickers first and then
  discord's packs, and `enter` sends the one under the cursor. the picker says it is
  loading rather than opening blank, and an id is never shown on screen: the row carries
  the line and the id is looked up from it.
- an editable theme: settings lists every colour the interface uses with what it is set
  to now, and picking one opens the palette, sets it live, writes it into the theme file
  as a `[color]` line with the rest of the file left alone, and comes back to the list.
  the file stays the truth: it is what is read at the next start.
- push to talk: `ctrl+t` holds the microphone open where the terminal reports key
  releases, and toggles it where it does not. while shut, the sender throws the captured
  sound away and sends encoded silence, so the call stays up and nobody hears him, and
  the status line says which it is.
- desktop notifications: a mention or a dm in a channel that is not the one being read,
  or anything at all while the terminal has lost focus, goes out as OSC 9 or OSC 777
  with the bell as the fallback, wrapped for tmux. the inbox that was already there on
  start is history and stays quiet, and each message pops up once. on and off from
  settings, written to the ui table.

## next

1. the profile card as a form rather than a menu: global and server tabs, each field edited
   where it sits, and `s` to save. The guild pronouns and the nickname are on the card, and the
   picture is shown in the viewer before it is sent, so what is left of that item is the shape.
2. pasting a picture into the card rather than typing a path, and signing out from the card.

## deliberately out of scope for now

- letting other programs drive the client. what they are playing is passed on, and that is all.
- a sign-in window on discord's own page. It was built and taken out: the three ways in
  the terminal cover it.
