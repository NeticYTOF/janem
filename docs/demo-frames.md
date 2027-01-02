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

**A monospace font will not have every glyph.** This is the one that made the first
pictures unusable, so it is worth being exact. The scenery is drawn from U+1CD00 to
U+1CEFF and U+1FB00 to U+1FBFF - the Legacy Computing blocks - and DejaVu Sans Mono has
neither, so 74 of the frame's 163 distinct characters came out as outlined boxes. GNU
Unifont 16.0.04's upper-plane build has them; that is what the pictures were drawn with.
Decide coverage by reading the font's character table, not by guessing at ranges: draw
each cell with the first font whose table has its codepoint. `docs/ui-handoff.md` has the
same constraint written for the interface, with the two ways out.

## Turning the dump into a PNG

The dump is a grid of cells, each one `SGR glyph`, so a renderer is a short loop: walk the
row, update the current colours on each escape, and take one cell per non-escape
character; then draw each cell's background and its glyph at a fixed cell size. Nine by
eighteen pixels at font size 14 gives a readable picture at 140x40 and at 180x50.

One character is one cell, always. The obvious refinement - advancing two columns for a
codepoint Python calls wide - is wrong here and cost a whole round of pictures: the
scenery's codepoints are unassigned in Python's tables, which reports them as fullwidth,
so every scenery cell counted double and pushed the tail of each row off the picture.
Names went missing at the right edge and a stray character appeared in the corner, which
looked exactly like a layout bug in the app. It was not. The dump's own row length is the
truth: every row of a 140x40 frame is exactly 140 characters.

The four demo frames were made that way, from `140x40` and `180x50`, of `--screen main`
and `--screen login`, all with `--look creme --scenery`.
