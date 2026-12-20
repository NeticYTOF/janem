# roadmap

## done

- workspace, crate split, docs skeleton
- readme in his voice

## next

1. login: a window janem owns, on discord's own login page, capturing the session
   the page holds into the platform's secure storage, then closing itself. no
   token box, no pasted secret, no reading another program's cookies.
2. backend: config, errors, models, gateway, rest, rate limits, cache, events,
   store, probe. Everything in `backend.md`.
2. a live probe run against the real gateway with a real token, logging every
   dispatch type for an hour, to prove the parser covers what actually arrives.
3. the interface: frame, panes, message list, composer, status line, then the
   overlays one at a time, each with its empty, loading and error state drawn.
4. render harness: `janem --dump-frame 140x40` draws one frame into a test
   backend and prints it, so every screen can be checked at several sizes
   without a terminal.
5. persistence, notifications, search, threads, profile cards, uploads.

## deliberately out of scope for now

- voice. Concord carries a whole cpal/opus/h264 stack for it; that is a second
  project, not a feature.
- the RPC bridge that lets other programs drive the client.
- a token box. The window is the login; a field for a pasted session token is the
  thing this design exists to avoid.
