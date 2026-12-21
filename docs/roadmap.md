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
- login: a window janem owns, on discord's own login page, the session taken out of
  the page janem owns and written to windows credential manager, then the window
  closes. no token box, no pasted secret, no reading another program's cookies, and
  the session never appears in a file, a log or a frame.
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

## next

1. editable settings: theme, presence and notification choices changed from the
   screen, with the file staying the truth behind it.
2. embeds, stickers and polls. the gif picker is done.
3. message translation.
4. forums.
5. slash commands.
6. mouse: click, double click, right click, drag to resize panes.
7. voice: done, with the audio and dave flags. joining, sending, receiving, the
   encrypted exchange, a mute and a volume per person, who is talking, and the device
   picker are all in, and the honest gap is that none of it has been in a real call yet.

8. screen share: done in code, with the video flag. what it took, in order: the
   gateway's stream ops for creating and deleting a stream, which discord does not
   document, read from a working client (`@xijulian/discord-video-stream` on jsdelivr)
   rather than remembered; a second voice connection for the share, which speaks a later
   protocol version and identifies with the call's own session id; a capture path that
   grabs a screen and scales it; an h264 encoder; the rtp shape video travels in, sealed
   with the counter nonce rather than the audio one; a frame clock; and on the other side
   the inverse of all of it, ending in a small bordered preview in a cell grid.

   what is left of it: a real call, since nothing here has met one; a faster encoder
   preset, because a fifth of a second a frame is a few frames a second; a key to make
   the preview big instead of small; and video calls, which are a camera rather than a
   screen and share every wire the share already uses.

## deliberately out of scope for now

- the RPC bridge that lets other programs drive the client.
- a token box. The window is the login; a field for a pasted session token is the
  thing this design exists to avoid.
