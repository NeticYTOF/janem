# roadmap

## done

- workspace, crate split, docs skeleton
- readme in his voice

## next

1. backend: config, errors, models, gateway, rest, rate limits, cache, events,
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
- password and QR login. A token is one field; the other two drag in captchas.
