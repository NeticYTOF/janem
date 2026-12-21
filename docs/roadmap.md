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

8. screen share, which is what is left of voice. what it needs, in order: the gateway's
   stream ops for creating, deleting and watching a stream, which discord does not
   document publicly, so they are read from a working client rather than remembered: the
   `@xijulian/discord-video-stream` library on jsdelivr has the opcodes in one file and
   the connection in another, and that is the reference for the wire shape the same way
   the concord checkout is the reference for the interface. then a video capture path
   that pulls frames from a window or a screen on windows; a vp8 or h264 encoder, which
   is already proven to build here, and the rtp packet shape video travels in, which is
   the same socket and the same transport sealing the audio uses; and the dave frame
   transform for video, which davey already offers as a media type, so an encrypted call
   can carry a screen too.

   the shape of the work is the same as audio was: a capture side, an encode side, a
   send loop on a frame clock, a receive side that decodes and draws, and a key to stop.
   the difference is that video is drawn rather than played, so the terminal has to
   decide what a screen share looks like in a cell grid, and the honest answer is a
   small picture with a border and a note that this is a preview, not a viewer.

## deliberately out of scope for now

- the RPC bridge that lets other programs drive the client.
- a token box. The window is the login; a field for a pasted session token is the
  thing this design exists to avoid.
