# Making a picture of janem without a terminal

How the four frames in this conversation's demo were made, so the next one takes two
minutes instead of twenty. Nothing here builds anything: the binary does the drawing.

## The binary

`target\debug\janem.exe`, built 30 December 2026 at 05:00, is the newest runnable janem.
There is a release build from 26 December. Nothing built since 30 December exists as a
binary, so a demo shows the interface as of that build, not the current tree.

`target\debug\examples\look.exe` also exists (built 2 January 08:45) and prints the same
kind of frame, but it fails to start with `0xC0000135` - a missing DLL - while `janem.exe`
runs. Use `janem.exe --dump-frame`.

## The command

```
janem.exe --dump-frame 140x40 --look creme --scenery --screen main --ansi > frame.ans
```

- `--dump-frame WxH` draws one frame of **mock state** and exits. Mock state is the whole
  point and the whole limit: made-up servers, made-up people, no account touched. There is
  no flag that dumps a real session.
- `--look` takes creme, marble, porcelain, sakura, matcha, dusk, koi, tide, rain, aurora,
  lagoon, kintsugi or mango.
- `--scenery` draws the look's background; without it the frame is plain.
- `--screen main` or `--screen login`, and `--login-state` picks one of about twenty
  login states: idle, token, token-checking, token-refused, password, password-checking,
  password-refused, mfa, mfa-texting, code-app, code-text, code-refused, qr-fetching, qr,
  qr-expired, qr-scanned, qr-cancelled, saving.
- `--overlay Palette` (or Switcher, Threads, Links, Actions, Reactions, Profile, Pins,
  Inbox, Search, Keymap, Gifs, Stickers, Leader, Theme, Colours, Accounts, Choice, Prompt,
  Confirm, People, Files, ThreadEdit, Downloads, Debug, Folders, MoveToFolder, Streams,
  CallAudio) opens a popup in the dumped frame.
- `--folders`, `--open-folder`, `--channel-filter`, `--search`, `--posting`,
  `--viewer-zoom` set up the rest.
- `--ansi` prints per-cell truecolour escapes, `1;38;2;R;G;B` for the foreground and
  `48;2;R;G;B` for the background. Without it the frame is plain text with no colours.

## Two traps, both hit on the first attempt

**Do not redirect through PowerShell.** `& janem.exe ... > frame.ans` in PowerShell 5.1
decodes the exe's UTF-8 output with the console codepage and re-encodes it as UTF-16, which
turns every box-drawing character and emoji into mojibake before the file is written. Use
`cmd /c "janem.exe ... > frame.ans"` so the bytes land untouched, and read them back as
UTF-8.

**A monospace font will not have every glyph.** DejaVu Sans Mono covers the box drawing
but not the scenery's block characters, so those cells come out as outlined boxes. They
are a fault of the drawing font, not of janem. A font with wider coverage fixes it.

## Turning the dump into a PNG

The dump is a grid of cells, each one `SGR glyph`, so a renderer is a short loop: walk the
row, update the current colours on each escape, and take one cell per non-escape
character; then draw each cell's background and its glyph at a fixed cell size. Nine by
eighteen pixels at font size 14 gives a readable picture at 140x40 and at 180x50.

The four demo frames were made that way, from `140x40` and `180x50`, of `--screen main`
and `--screen login`, all with `--look creme --scenery`.
