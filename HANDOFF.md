# janem UI: handoff

> **Update, 2026-12-23. Read this first; it overrides what is below where they differ.**
>
> - The work described below was committed as `f944e65`. The newer work in this note is committed on top of it.
> - `scenery.rs` is now `scenery/`: `canvas.rs` (RGB dots, soft shapes, two colours to a cell),
>   `scenes.rs` (the twelve scenes), `mod.rs` (`World`: homes that persist, distance from words,
>   what was last sent). Section 5 describes the old one-colour engine. No braille any more: the
>   fallback (`theme.coarse`) is quarter blocks.
> - The owner's rulings on gold: **marble** keeps its thread-fine veins (`threads`), solid ones
>   were turned down there; **kintsugi** has solid poured veins (`seams`), and angular shards with a
>   brown halo were turned down. They like both as they are now.
> - `run.rs` has `Pace`: 16.67 ms deadlines from short sleeps (a console poll on Windows is only
>   good to about 16 ms), waiting keys dealt with before the next frame, every other frame if a
>   frame costs over 14 ms. Measured in Windows Terminal at 130x36: 60 fps, 2 to 3 ms a frame.
> - `theme::Dissolve` crossfades themes in the run loop only; dumps and tests never see it.
> - With no look in `theme.toml` (or `look = "random"`) every start is a random look.
>   `Look::LIGHT` (marble) and `Look::DARK` (kintsugi) are only labels in the list. Dumps and tests still start in creme.
> - Tools: `cargo run --release --example pace -p janem-tui -- 130x36` (cost of a frame) and
>   `--example look -- koi 130x36 9 [bare|looks|menu|login]` (cells as text, for making a picture).
> - Driven live in a hidden `conhost.exe` (WriteConsoleInput, SetWindowPos on its window): F2, `C`,
>   `esc`, 80 keys at once, and resizing from 50x15 to 170x44 all work; about 10% of one core.
> - Things only move into the scenery after the page has been still for 0.35 s (`World::quiet`), and
>   a group never paints outside its own place (`Canvas::within`).
> - **Polish round after `3f24857`** (committed as `7f768ee`):
>   - Sizes: 24x9 is the least (sign-in 30x10). Below 60 columns one pane shows at a time
>     (`TWO_FROM` in `ui/grid.rs`); panes too thin to draw are skipped; popups go `short`.
>   - Scenes grow with the window (`scenes::zoom`, 1 to 2.6).
>   - A message landing stirs the scene: `motion.fire("stir", ..)` runs `App::scene_clock` faster.
>   - The main screen fades in over 0.7 s ("dawn"). Each launch gets its own arrangement and
>     starting time, set in `run()`; tests and dumps stay fixed.
>   - Big windows share the painting between cores (`canvas::share`). 240x60 is 5 to 11 ms a frame;
>     400x110 is 10 to 20 ms, so most looks may drop to 30 fps there. The first
>     marble or kintsugi frame works out the stone: 10 ms at 130x36, about 95 ms at 400x110.
> - **Places, not patterns** (after `7f768ee`): rain is a wet street of houses whose windows go on
>   and off (`street`), sakura has a snowy mountain over cherry trees (`valley`), tide has the moon's
>   road on the water and a lantern boat (`boat`), matcha has misty hills (`misty`), aurora has firs.
>   `Canvas::mist` fades a foot to what was behind it; `wash_below` skips the empty sky.
> - **Signing in** (after `0a5e12d`): the owner had "sign in with discord" (the webview window) removed.
>   Three ways are left: QR code, password, token. No `wry`, `tao` or `login` feature any more.
>   `start_backend` must enter its runtime before `Client::spawn`: without that janem panicked
>   the moment any real session opened. A test in `main.rs` holds it.
>   `JANEM_PACE=<file>` writes one line a second of frame times and counts, with no names or content.
> - **Real data** (first live session): lists are read with `model::each`, which leaves out the one
>   thing it cannot read; before, one odd field lost every server. Channels inside a server do not
>   say which server they are in. `Cache::look` hides what the account may not see. People come from
>   gateway op 14 (`gateway::look_at`) and op 8, threads from READY and THREAD_LIST_SYNC: the REST
>   lists for both are for bots. `JANEM_LOG=<file>` writes what failed, with no content, names or ids.
> - **Flow** (same session): `go_in` is enter on a channel, `App::land` picks the channel in a server
>   just moved to, and the run loop's `look` asks for what the screen wants after news as well as keys
>   (it used to ask only after a key). `c` is the themes outside a call. `Message::open_up` gives
>   forwards, bot cards and notices their words. Files are fetched without the token.
> - **Big accounts** (after `22278d4`). Measure with
>   `cargo run --release --example weigh -p janem-tui [-- huge]`; the mock is far too small to show any of it.
>   - `store.rs` reads a channel's file from its end (`tail`), leaves out what it already has
>     (`append_page`) and cuts a file over 32 MB back to its newest 16 MB. It used to read the
>     whole file for every message, and add a page of duplicates every time a channel was opened.
>   - `Cache` keeps messages in id order. The channel being read may hold 5 times
>     `messages_per_channel`, the last 40 opened hold it once, others 100 (`Cache::open`, `room`).
>     The setting used to be written and never read. A server that is left takes its data with it.
>   - `Live` rebuilds at once for what is being read or was just moved to, and gathers the rest
>     for 0.3 s. Members are rebuilt only when `Cache::crowd` changes, and every 2 s at most over 1000.
>   - `talk.rs` keeps each message as laid out (`Memory::laid`), keyed by a hash of everything it
>     is drawn from. **Anything new that `lines_of` reads has to go into that hash.**
>   - The people pane makes only the rows that show (`paint::long_list`). `person()` walks all the
>     members, so do not call it in a loop: look the member up once and use `tint`.
>   - Decoded pictures are kept up to about 30 MB, oldest look let go first.
>   - The owner wants it lean without fighting over the last megabyte.
> - Still not tried: `janem translucent`, a live Discord session, and the crossfade by eye.

Written 2026-12-23 for a session that knows nothing. Read all of it before changing anything.

---

## 0. Read this first

- **Everything from the current round of work is uncommitted.** It sits in the working tree of
  branch `ui/claude-pass-6`, mixed with an **earlier, also uncommitted** piece of work (the
  four-way sign-in screen). Do not `git checkout .`, `git restore`, `git stash drop` or `git clean`.
  Three source files are untracked (`backdrop.rs`, `looks.rs`, `scenery.rs`) and would be gone.
- Commit or push only when the owner asks. Never commit to `main`.
- State when written: `cargo test --workspace` = **209 passed, 1 ignored** (janem-discord),
  **464 passed** (janem-tui), 0 failed. `cargo build` clean.
- The owner had not yet replied to the last round of screenshots. Their last complaint was
  "some of them look worse now like the koi etc", which was then reworked (section 5.6).

---

## 1. The project

`janem` is a Discord client that runs in a terminal. Rust 2024, ratatui 0.30, crossterm 0.29.
Repo root: `C:\Github Code etc v2\janem`. Remote `origin` = github.com/NeticYTOF/janem.
The owner works on Windows 11 with Windows Terminal (tested on 1.25) and writes casually and
briefly, often with typos. Judge intent, not spelling.

Three crates:

| crate | what it is |
| --- | --- |
| `crates/janem-discord` | backend: gateway, REST, rate limits, cache, store, voice, sign-in |
| `crates/janem-tui` | the interface: draws, takes keys, sends commands. No network |
| `crates/janem` | the binary: CLI, config, sessions, wires the two together |

**The reference client** is Concord v2.8.0 (commit 79cc3c4) at
`C:\Github Code etc v2\concord-reference`. The owner wants janem to work like Concord "but
better and no bugs". Concord is **GPL-3.0**: read it as a specification, never copy its code,
strings or constants wholesale, never commit it into janem. It is read only.

Other docs in `docs/`: `ui-spec.md` (the interface spec), `keys.md`, `backend.md` (the
Command/ClientEvent contract), `architecture.md`, `roadmap.md`, `parity.md`,
`keymap-diff.md` (Concord actions vs janem keys, with remaining gaps).

---

## 2. Design direction and why

### 2.1 What the owner asked for, verbatim, in order (this round)

1. "i want u to completely redesign this ui to match ...concord-reference i want everything to
   be like concords but better and no bugs i want the ui to be extremely beautiful with multiple
   themes including a transparent terminal and it shud be theemes not liek diff colors the bg is
   always translucent sorry i had said transparent earlier but tis supposed to be translucent and
   the themes shud be like extremely beautiful themes modeled arounfd nature water these themes
   should also have animations"
2. "i want to have a extremely handmade look as possible like there shoudl be atheme where ui is
   creme and its colourful also another theme wheree bg is translucent white with gold veins and
   many like this and they shoudl look extreemly good also i want extremely good user experience
   esasy to understand and navigate ui for humans"
3. "but only for janem btw" (translucency must not affect the rest of their terminal)
4. "check and show screenshots"
5. "ok that looks good but the lighter themes fsr look wierd also for the veins in the gold and
   stuff theyre not solid enough and i want mire animations darker themes look good af i wnat u
   to refine and make ui 100x better"
6. "make the patterns a lil bit mroe detailed the fish the eins etc each font shud be kinda
   smaller and more detailed also i want it so that they are not disruptve and dont make it ahrd
   to understand which it already is just make it better"
7. "also make it easier to switch themes and yeah make them more detailed intricate and better
   also non translucent bg is fine"
8. "some of them look worse now like the koi etc so yeah make it better"

### 2.2 What that means in practice

- A theme is **a place** (paper, inks, line style, ornament, moving scenery), not a palette swap.
  Nature and water. Handmade feel.
- **Readability beats decoration.** Item 6 is explicit: the art must not be disruptive, and the
  UI was already hard to understand. Scenery lives only in empty space.
- **Solid, crisp shapes.** Dotted or fragmented art reads as dirt, especially on light paper.
- **Detail must stay legible.** A shape that no longer reads as a fish is worse than a plain one.
- Dark themes were liked ("look good af"). Do not regress them while fixing light ones.
- Translucency was asked for first, then relaxed: an opaque background is acceptable (item 7).
- "font ... smaller": janem cannot change the terminal's font size. It was answered with finer
  block art and by telling the owner about Ctrl and -.

### 2.3 Earlier history (why the layout is what it is)

Six passes came before, each from a written brief. Owner verdicts drove them.

| pass | branch | outcome |
| --- | --- | --- |
| 1 | `ui/claude-pass-1` | "the people are the colour": pine-green tonal planes, no boxes. Rejected: "the existing design is absolutely shit. Nothing in the current UI is sacred" |
| 2 | `ui/claude-pass-2` | "glazed tile on ink": cobalt, saffron, ivory; server rail removed |
| 3 | `ui/claude-pass-3` | hardening every size; open on a whole message; unmistakable selection |
| 4 | `ui/claude-pass-4` | rejected "Holy shit taht looks bad": became four proportional Concord columns, no centring |
| 5 | `ui/claude-pass-5` | Concord row density; terminal's own background, only panels filled |
| 6 | `ui/claude-pass-6` | current branch: start at top, readable dim text, three ways to sign in |

Passes 1 to 5 are in `main` (head d9b8de3, same as `origin/main`). Pass 6 has three commits
ahead of main: `7f438db`, `88f7bdd`, `38d7937`. The themes work sits uncommitted on top.

---

## 3. Decisions: taken and rejected

### 3.1 Taken, and still standing

**Layout (from passes 3 to 6, keep):**
- Four touching columns: servers about 12%, channels 16%, conversation the rest, people 12%.
- Narrowing drops things in a fixed order: people below 110 columns, server names become
  initials below 92, rail hidden below 72. A hidden pane returns while the cursor is in it.
- Conversation stops growing at 260 columns.
- One row per list entry. Name and clock on one row, words below, one blank row between
  authors. Same author within 7 minutes groups. A three-line message is 5 rows (Concord's).
- Short history starts at the top of the pane. Long history keeps the newest in view.
- The pane opens on the start of a message, never the tail of one.
- Below 60x20 one line says the terminal is too small.
- Saved `channel_width` / `member_width` are shares of the window, not cell counts.

**Themes (this round):**
- 12 looks, default `creme`. Each has its own paper, inks, stroke, mark and scene.
- No look fills the window. The paper is requested from the terminal with OSC 10/11/12 and
  returned with OSC 110/111/112. A filled cell is opaque in every terminal, so filling would
  kill see-through. Only filled: selected row, nameplates, cursor.
- `fill = true` in theme.toml (and automatically on Apple Terminal, linux console, dumb)
  paints the paper instead.
- `janem translucent [--remove]` writes a Windows Terminal **fragment** profile named janem,
  so no other profile changes ("only for janem").
- Scenery is drawn in octant blocks (2x4 per cell), braille as fallback.
- Scenery needs clearance: nothing beside it, no word within 3 columns or 1 row.
- Creatures and plants are placed **whole** inside empty rectangles ("patches").
- One colour per creature. A cell has only one foreground, so mixed colours turn to blotches.
- Pane dividers and title/date rules are the same plain thin line in every look. The look's
  own stroke is used on cards only (composer, popups, notice, picked message, forum tiles).
- Theme switching: F2 next look, `C` picker with live preview, click the name on the status line.

### 3.2 Rejected or abandoned (do not reintroduce without a reason)

| rejected | why |
| --- | --- |
| centring a capped column (84 or 100 cells) | owner: "a narrow layout with padding" |
| painted window background | hides the terminal, fights translucency |
| 16-cell author gutter | Concord puts name over words; owner said source wins |
| half-block top/bottom edges on fields ("slabs") | removed when fills went |
| dimming behind popups | needs a known background |
| the terminal `DIM` modifier | made text illegible |
| fixed hue table in `ui.rs` | replaced by per-look `INKS` (light) / `GLAZES` (dark) |
| fully transparent background | owner corrected to "translucent" |
| braille scenery | separate dots; veins never solid, light themes looked dirty |
| sextant blocks (2x3) | first solid version; too coarse, replaced by octants |
| heavy stroke on pane dividers and rules | competed with text |
| pigment wash on rules | noise |
| scenery clipped cell by cell around text | chopped creatures into fragments |
| scales, fin rays, petal gaps, leaf midribs cut out of shapes | broke shapes into noise |
| two colours in one creature (patches on koi, flower hearts, white lily flower on pad) | colour bleeds per cell, read as blobs |
| top-down koi with a spine following an ellipse | curled into commas, unreadable; replaced by side view |
| loose 2x2 petals and drifting specks | looked like dirt |
| small fish in lagoon | blobs |
| lily pads drawn as ringed discs with radial veins | read as the letter "e" |
| filled ocean wave bands | messy blocks; now three thin swells |
| brighter aurora curtains (fade 0.5) | too loud (note: current value is 0.45 on dark) |
| settings rows named "look" and "theme" | confusing; now "theme" and "single colours" |
| horizontal card lines through the spaces of a picked message | only draw them on blank rows |
| popup composite that inherited the bg beneath it | left orange patches; copy is opaque now |
| own PNG renderer for judging looks | font fallback artefacts and cannot draw octants; screenshot the real terminal |

---

## 4. The theme system

### 4.1 Where it lives

`crates/janem-tui/src/looks.rs` holds everything a look is made of: one `Recipe` block per
`Look`. Adding a look = adding one block (plus `Look::ALL`, the enum, and a `Scene` if new:
a test requires unique scene, paper and mark per look).

Recipe fields: `name, about, light, scene, stroke, mark, paper, inks[4] (text, strong, muted,
faint), accent, accent_dim, lines[2] (border, focus), signs[5] (ok, warn, danger, info, code),
pigments[5]` (the ring used for lines and scenery).

Shared: `ON_LIGHT = [2f7337, 855200, b3202f, 1c6a86, 7a3e8e]`,
`ON_DARK = [85e1a4, f6c177, ff9d9d, 8bd5e8, cfe3b0]`,
`INKS = [1f6785, 3f702a, a8345a, 0b6b63, a33f18, 6b46a8, 7c5010, 4a5a73]`,
`GLAZES = [b0d2f0, b8d993, f6c1c9, 91dcd0, f8c2b1, d7c8f0, ddccaf, c7cfdc]`.

### 4.2 The twelve

| look | mark | stroke | scene | paper | text / strong / muted / faint | accent / dim | border / focus | pigments |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| creme | ✿ | Stitch | Garden | fbf3e0 | 3b2f2a 241a17 6b574c 75604f | bb3a22 d98a5b | d0a467 ae7530 | e4572e eea220 2a9d8f 3d6fb4 d65a8c |
| marble | ◆ | Inlay | Veins | fbfaf6 | 2e2b28 171513 5f584e 6f6659 | 85590c c9a24a | c99f3e a5761a | d4a52a b8892b e8c766 9a6c14 cfae5e |
| porcelain | ❖ | Double | Seigaiha | f3f7fc | 16294d 0b1a38 46597d 566a8e | 1f4fa8 6f93d1 | 86a9de 2f62b0 | 1f4fa8 3f74c9 7ba3e0 2a5cb4 9dbbe8 |
| sakura | ❀ | Brush | Petals | fdf0f2 | 43262f 2a141b 74505c 835c68 | b02c5c dd86a4 | db93a8 b8466f | e87fa0 c75b7f f09ab3 a8657a e3a0a8 |
| matcha | ❧ | Brush | Bamboo | f1f5e4 | 2b3a24 182312 53654a 5b6c50 | 456b1e 93b35f | 9bb766 567a28 | 6f9a3c 4a7321 93b85a b98a3e 5d8a4e |
| dusk | ☼ | Plain | Hills | fdeadb | 40263a 2a1426 74506a 7d576f | a93c2c dd8a6c | db9a78 b75645 | e8825a d9638a 9b5fb0 6d5aa8 eda24f |
| koi | ◉ | Plain | Pond | 0b211f | dcece4 f4fbf6 a3c4b8 8fb3a6 | ff9a5c b8683a | 24504a 3f8574 | 2f8f74 58b893 ff8a4c 8fd6b8 e8a76a |
| tide | ≈ | Plain | Ocean | 0a1530 | dbe6f7 f5f9ff a4b8da 92a8cd | 8fd3ff 4a7fae | 2a4076 4a78b8 | 2b6cb8 4a90d9 7fd0e8 a9dcf5 e9d9a4 |
| rain | ❍ | Dash | Rainfall | 161c26 | dbe3ec f6f9fc a9b8c8 97a8ba | f2b872 a97c4a | 3a4a5e 5f7f9f | 5f7f9f 86a8c8 b4cfe6 6d90b2 f2b872 |
| aurora | ✦ | Plain | Curtains | 0b1026 | dfe6f8 f7f9ff a9b4d8 98a4cb | 6ff0b4 3f9a78 | 2e3968 5a6fc0 | 3fe0a0 58b7f0 a77bf3 e07bd8 6ff0b4 |
| lagoon | ◌ | Dots | Glow | 04131f | d3ecf2 effcff 93bcc8 82adba | 4ff2e0 2a9a94 | 1b506e 2b8fa8 | 1fb5c9 4ff2e0 7a8cff c77bf0 8ff5e6 |
| kintsugi | ✧ | Seam | Cracks | 15131a | ede6da fffaf0 bfb4a2 ada18e | e8b84a 96742c | 463f4a 9a7a3a | e8b84a f6dc94 c9973a a8782a e0a848 |

The first six are light, the last six dark. All light looks use ON_LIGHT and INKS.

### 4.3 Theme (`theme.rs`)

`Theme { look, colors[20], asked: overrides, pub fill, pub coarse, pub icons }`.
`Theme::of(look)`, `wear(look)` (keeps overrides, icons, fill, coarse), `look()`, `paper()`,
`ground(plane)`, `pigment(at)` (blends round the ring, `at` wraps at 1.0), `hue(n)`,
`set(token, color)` (remembers an override).

`Surface, Canvas, SurfaceAlt, Overlay, MentionBg` are `Color::Reset` in every look.

`theme.toml` (next to config, `%APPDATA%\janem\theme.toml`):

```toml
look = "koi"
fill = false
icons = "nerd"        # or "unicode"
[color]
accent = "#00ff00"    # any token; hex or an ansi name
```

A theme file with `[color]` entries overrides every look. No theme.toml existed on the
owner's machine when this was written (`config.toml` and `keymap.toml` do).

Contrast tests (on each look's paper): text, strong, unread >= 9; other words and all hues
>= 4.5; border >= 1.3; border_focus and accent_dim >= 2.

### 4.4 Lines (`paint.rs`)

`hand(stroke, at)` gives (horizontal, vertical, 4 corners):

| stroke | along | down | corners |
| --- | --- | --- | --- |
| Plain | ─ | │ | rounded |
| Stitch | ╍ | ╏ | rounded |
| Inlay | ━ | ┃ | ◆ |
| Double | ═ | ║ | ╔╗╚╝ |
| Brush | ━ for 6 of every 9, then ─ | │ | rounded |
| Dash | ┄ | ┆ | rounded |
| Dots | ┈ | ┊ | ∘ |
| Seam | mix of ─ ━ ╌ | ┃ | ✧ |

`outline()` draws it, washing the colour 20% with pigment. `frame()` clears a card and marks
its blank cells `fg = Color::Indexed(0)` **so scenery stays outside cards** (scenery only
draws where symbol " ", fg Reset, bg Reset). `upright()` is always `│`; `rule()` always `─`.

### 4.5 Paper and translucency (`backdrop.rs`)

`wear(theme)` builds OSC 10/11/12; `GIVE_BACK` resets; `send()` writes; `deaf(program, term)`
and `deaf_here()`; `fine(windows_terminal, program, term)` and `fine_here()` (octant support:
WT_SESSION set, TERM_PROGRAM WezTerm/ghostty, or TERM containing kitty/ghostty);
`profile(program)` JSON (opacity 78, acrylic) and `profile_path()` =
`%LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments\janem\janem.json`.

The run loop sends the paper only when it changes, clears its memory after the external editor,
and gives colours back on exit. `theme.coarse` and `theme.fill` are set once in `run()`.

**OSC 11 was verified to work in real Windows Terminal. `janem translucent` has never been run.**
It needs every Terminal window closed before the profile appears.

---

## 5. The scenery system (`scenery.rs`)

### 5.1 Pipeline

`ui.rs::scene()` runs when `app.scenery` is on: after the main panes (and on the sign-in
screen, except the QR step). Popups are drawn afterwards, over it. The status line is excluded.

1. Time: `app.scene_at = motion.seconds()` only while the window is focused (freezes otherwise).
   With motion off, `seconds()` is always 4.0.
2. `shown = motion.enter("scene:<look>", 1100ms)`: a new look fades up out of its paper.
3. `scenery::draw(buf, theme, area, seconds, shown)`:
   - build the **free mask**: cell is bare and `clear()` (direct neighbours bare; within +/-3
     columns and +/-1 row nothing but blank or line glyphs);
   - `scene()` paints onto a `Canvas`;
   - copy free cells to the buffer as octants (or braille if `coarse`), then the stars.
4. `scenery::gleam()`: a band of light (half-width 14, 46 cells/s, slanted, pause off-screen)
   brightens any box-drawing glyph or ◆ ✧ ∘ with no bg.

Run loop: when scenery is on, focused and motion on, the poll wait is capped at **40ms**
(otherwise `motion.wait()` = 16ms moving, 80ms resting).

### 5.2 Canvas

- Units are **blocks**: 2 across, 4 down per cell. In Windows Terminal a block is about
  4.5 x 4.75 px. `ROUND = 0.95` scales y radii so circles look round.
- One `Ink { pigment, tone }` per cell (last write wins). `tone > 0` fades to paper,
  `tone < 0` mixes toward white.
- Primitives: `dot, line, stroke (tapered), oval, hollow (erase ellipse), cut (erase a line),
  triangle, arc, star (a glyph in a cell)`.
- `patches(min_w_cells, min_h_cells, max_n)`: greedy largest empty rectangles from the free
  mask (width capped at 3x min, height at 3x min, ties go to the lower one, 2 columns / 1 row
  gap between patches). Returns `Patch {x,y,w,h}` in blocks. **Recomputed every frame.**
- `chance(a, b)` is a deterministic hash (stable layout between frames). `count(w, apart)`.
- `twinkle()` draws `·✧✦` stars.
- `block(bits)` maps 8 bits to Unicode: 16 quadrant chars, 10 odd ones, and 230 octants from
  U+1CD00 (computed by skipping the excluded patterns). Bit 0 = top left, 1 = top right, and
  so on row by row. All 256 were screenshot-verified in the owner's terminal.

### 5.3 Fade per scene (0 = full colour)

Veins 0.14, Pond 0.22, Cracks 0.28, other light looks 0.30, other dark looks 0.45.

### 5.4 The twelve scenes as they are now

| scene | placement | what is drawn |
| --- | --- | --- |
| Garden (creme) | patches(8,4,8) | flowers and tulips on stems with a leaf along each patch floor; a butterfly in up to 3 tall patches |
| Veins (marble) | whole field, 2 veins | swelling gold vein at 12% and 58% height, a paler companion thread, forked hairs, a travelling glint with ✦ |
| Seigaiha (porcelain) | whole field, bottom | three rows of overlapping concentric scallops rising and falling; a few stars |
| Petals (sakura) | patches(10,5,7) | the top-right-most patch at least 36 blocks wide gets a bough with blossoms; others get whole falling blossoms |
| Bamboo (matcha) | patches(9,4,8) | jointed canes rooted on the patch floor, three narrow leaves per joint, swaying |
| Hills (dusk) | patches(12,5,6), rotating by index | striped sun over a ridge; three birds; a cloud |
| Pond (koi) | patches(16,5,6), alternating | a side-view koi swimming to and fro; or a flat lily pad with a notch, flat ripples, lotus bud |
| Ocean (tide) | patches(12,4,8) + stars | crescent moon in the biggest; three thin rolling swells with white curls |
| Rainfall (rain) | whole field | clouds at top, slanted drops, rings where they land |
| Curtains (aurora) | whole field | three wavy bands with rays fading downward, a mountain ridge, stars |
| Glow (lagoon) | patches(8,5,6) | one pulsing jellyfish with trailing arms per patch; twinkling motes |
| Cracks (kintsugi) | whole field, 3 cracks | jagged gold seams with branches, a bright pulse running down, sparkles |

### 5.5 Koi anatomy (the shape that took three tries)

`koi()`: side view, heading flips at each end of travel; belly and dorsal fin triangles
(faded), two forked tail lobes that beat, body = oval (8 x 4.6 blocks) plus a triangle to the
tail root, eye = hollow, gill = dotted arc cut. Colours rotate orange / cream / gold.
Needs a patch at least 16 cells by 5 rows.

### 5.6 Lessons that cost iterations

1. Whole shapes or nothing. 2. One colour per object. 3. A few large negative-space details
(eye, gill, notch) survive; many tiny ones become noise. 4. Side-on silhouettes read, top-down
ones do not. 5. Judge only by real-terminal screenshots.

### 5.7 Tests

In `scenery.rs`: every look draws more than 40 non-blank cells, differs between t=1.0 and 2.7,
and leaves ` hello there ` untouched; all 256 block patterns are distinct; any window size is
safe. Nothing tests clearance distance or patch placement directly.

---

## 6. File map

### `crates/janem-tui/src/`

| file (approx lines) | owns |
| --- | --- |
| `lib.rs` (345) | module list, `dump_frame`, `dump_frame_ansi`, exports (`Look`, `backdrop`, `looks`, `scenery`) and frame tests |
| `run.rs` (10900) | terminal setup, event loop, paper sending, frame timing, key and mouse handling (`key_press`, `mouse_event`, `login_key`), dispatch, most behaviour tests |
| `app.rs` (5150) | all view state, overlays and their items, settings rows, `preview_look/keep_look/next_look/toggle_scenery`, mock snapshot |
| `keymap.rs` (1490) | `Binding` (77), defaults, keymap.toml load/save, labels |
| `adapter.rs` (800) | backend cache to drawable rows; the only file that knows both sides |
| `ui.rs` (2450) | top of the draw pass, person colours, preview card, `scene()`, `theme.fill` pass, most layout/readability tests |
| `ui/grid.rs` | column widths and breakpoints |
| `ui/side.rs` | servers, channels, forum posts, people, pane titles, dividers |
| `ui/talk.rs` | header, messages, attachments, reactions, typing, notice card, scroll anchoring, `picked_card()` |
| `ui/write.rs` | composer and autocomplete suggestions |
| `ui/popup.rs` | every overlay: drawers and anchored cards, theme swatches |
| `ui/login.rs` | the sign-in screens and QR drawing |
| `ui/status.rs` | bottom line: connection, call, clickable theme name (width >= 100, no overlay), key hints |
| `ui/forum.rs` | forum post tiles |
| `ui/text.rs` | cell-aware fit and wrap |
| `looks.rs` | the 12 recipes (new, untracked) |
| `scenery.rs` | scenes, canvas, gleam (new, untracked) |
| `backdrop.rs` | OSC paper, terminal capability, WT profile (new, untracked) |
| `theme.rs` | tokens, Theme, theme.toml, colour parsing |
| `paint.rs` | colour maths, contrast, fills, strokes, frames, lists, key hints. **Its module doc still talks about half-cell slabs; stale** |
| `motion.rs` | the animation clock; off by default so dumps and tests are stable |
| `markdown.rs`, `syntax.rs` | message markdown and code highlighting |
| `media.rs` | images as half blocks |
| `icons.rs`, `emoji.rs`, `clipboard.rs`, `notify.rs`, `outside.rs` | glyph sets, emoji, clipboard, notifications and window title, editor and link opening |

`examples/film.rs` steps animation frames by hand (scenery is off there).

### `crates/janem/src/main.rs`
CLI, config, accounts and sessions, the outer loop around the TUI, dump fixtures.

### `crates/janem-discord/src/`
`client, gateway, rest, ratelimit, state, store, model, ids, config, error, search, gifs,
voice*`, and sign-in: `sign_in.rs` (one state machine), `login_driver.rs`,
`password_login.rs`, `qr_login.rs`, `auth.rs`.

---

## 7. Exact state of the working tree

`git status` (plus this file, `HANDOFF.md`, untracked):

```
 M README.md
 M crates/janem-discord/src/sign_in.rs
 M crates/janem-tui/examples/film.rs
 M crates/janem-tui/src/{app,keymap,lib,motion,paint,run,theme,ui}.rs
 M crates/janem-tui/src/ui/{forum,login,popup,side,status,talk,write}.rs
 M crates/janem/src/main.rs
 M docs/keys.md
 M docs/ui-spec.md
?? crates/janem-tui/src/backdrop.rs
?? crates/janem-tui/src/looks.rs
?? crates/janem-tui/src/scenery.rs
```

21 tracked files changed, about +1760 / -580, plus about 1300 new lines in the three new files.

### 7.1 Work A: the ways to sign in (pass 6 part 3, older, unfinished)

Commit `38d7937` added the backend state machine. The **UI and binary side is uncommitted**:
`sign_in.rs` (`adding` flag, `SignIn::over`), `ui/login.rs` (rewritten, +700), `run.rs`
(`login_key`, `Action::SignIn`, `login_answer`, `LoginDriver`, paste), `app.rs`
(`Screen::Login(SignIn)` replaces `LoginState`), `lib.rs`, `examples/film.rs`, `main.rs`
(`open_session`, `Outcome::SignedIn`, `login_fixture` with ~22 `--login-state` names).

The ways: QR code (first), email/phone + password (TOTP or SMS MFA), pasted token.
Pass 6 rules: password masked, never logged or kept; wrong MFA code returns to the same step;
failures shown as a line, never a panic; every path tested without network; no secrets in
fixtures; follow Concord's flows (`src/tui/login/*`, `src/discord/password_auth.rs`,
`qr_auth.rs`) with janem's own look. The QR keeps fixed black on white in every theme.

That session ended mid-check. It had decoded the QR from rendered frames at 60x20, 80x24,
100x30 and 140x40 with an independent reader and was fixing a label cut at 40 columns. It
never wrote a final report. No live sign-in by any new path is known to have happened.

### 7.2 Work B: themes, scenery, switching (this round)

Everything in sections 4 and 5, plus:
- `keymap.rs`: `Binding::Looks` (`C`, "looks") and `Binding::NextLook` (`f2`, "next_look").
  F2 also works while typing (handled in `run.rs` before the composer; skipped if rebound to a
  plain character).
- `app.rs`: `OverlayKind::Looks` (title "themes"), old colour overlay titled "single colours",
  fields `scenery`, `scene_at`, `look_before`, `Regions.look_button`; settings rows "theme",
  "scenery", "single colours"; palette entries "change the theme", "next theme".
- `main.rs`: `--look <name>`, `--scenery`, `translucent [--remove]`, `--overlay themes`,
  theme file read from the default path, `ui.scenery` config flag (default true).
- `motion.rs`: `seconds()`.
- Docs: README theme paragraph, `ui-spec.md` themes section, `keys.md`.

A and B overlap in `run.rs`, `app.rs`, `lib.rs`, `main.rs`, `ui/login.rs`, so splitting them into
two commits needs `git add -p` style care (interactive flags are unavailable to Claude Code;
committing them together with an honest message is the simple option, if the owner agrees).

---

## 8. Build, run, test

Needs the MSVC Rust toolchain (rust-version 1.90). No C libraries.

```sh
cargo build                                    # target/debug/janem.exe
cargo build --release
cargo build --release --features audio         # voice (compiles opus)
cargo test --workspace                         # about 15s once built
cargo test -p janem-tui                        # just the interface
cargo clippy --workspace --all-targets
cargo run -- tui --mock                        # the real UI, fake data, no account
cargo run -- tui                               # real Discord
cargo run -- probe                             # backend only, prints events
cargo run --example film -p janem-tui -- popup 100x30 40 6
```

Dump one frame (mock data, no terminal):

```sh
target/debug/janem.exe --dump-frame 130x36 --look koi --scenery [--ansi]
target/debug/janem.exe --dump-frame 100x30 --overlay themes
target/debug/janem.exe --dump-frame 100x30 --screen login --login-state qr
```

`--help` lists every dump flag. Send stderr elsewhere so warnings never land in a frame.
Git Bash rewrites arguments starting with `/`; use `MSYS_NO_PATHCONV=1` for `--composer "/re"`.

Config folder `%APPDATA%\janem\`: `config.toml` (ui keys include `motion`, `scenery`,
`channel_width`, `member_width`, `folded`, `notifications`), `keymap.toml`, `theme.toml`.
**Mock runs use these real files**, and F2 or the picker in a mock run writes `theme.toml`.
Sessions live in Windows Credential Manager.

Clippy: warnings only (janem-discord 22, janem-tui 33 lib). Nearly all pre-existing style lints
("collapsible if" etc.). In new code: `scenery.rs` has a `needless_range_loop` and an
`is_multiple_of` suggestion.

### 8.1 Seeing the real thing (the only reliable way to judge looks)

The helper scripts lived in a temp folder, so here they are. Save outside the repo.
They open **real Windows Terminal windows that take focus**; the owner's keystrokes can land
in them (it happened once), so warn them.

`shoot.ps1` (one screenshot per look):

```powershell
param([string]$Exe,[string]$Out,[string[]]$Looks)
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class W {
 [StructLayout(LayoutKind.Sequential)] public struct R { public int l,t,r,b; }
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c,string n);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out R r);
 [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h,IntPtr dc,uint f);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,uint m,IntPtr w,IntPtr l);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
"@
[W]::SetProcessDPIAware() | Out-Null
foreach($look in $Looks -split ',') {
  $title = "janem-shot-$look"
  Start-Process wt.exe -ArgumentList "-w new --size 130,36 new-tab --title $title --suppressApplicationTitle `"$Exe`" --look $look tui --mock"
  $h=[IntPtr]::Zero
  for($i=0;$i -lt 40 -and $h -eq [IntPtr]::Zero;$i++){ Start-Sleep -Milliseconds 250; $h=[W]::FindWindow([NullString]::Value,$title) }
  if($h -eq [IntPtr]::Zero){ "no window for $look"; continue }
  Start-Sleep -Seconds 3
  $r=New-Object W+R; [W]::GetWindowRect($h,[ref]$r) | Out-Null
  $bmp=New-Object Drawing.Bitmap(($r.r-$r.l),($r.b-$r.t))
  $g=[Drawing.Graphics]::FromImage($bmp); $dc=$g.GetHdc()
  [W]::PrintWindow($h,$dc,2) | Out-Null
  $g.ReleaseHdc($dc); $bmp.Save("$Out\$look.png"); $g.Dispose(); $bmp.Dispose()
  [W]::PostMessage($h,0x10,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null   # close only this window
  Start-Sleep -Milliseconds 800
}
```

```sh
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w shoot.ps1)" \
  -Exe "$(cygpath -w "$PWD/target/debug/janem.exe")" -Out "<windows folder>" -Looks "koi,creme"
```

`[NullString]::Value` matters: PowerShell passes `$null` as "" and FindWindow finds nothing.
To check animation, take several captures about 700ms apart before closing. Close only windows
you opened. Latest screenshots are in `%USERPROFILE%\Pictures\janem-screenshots\v2\` (all 12
looks; the parent folder holds older braille-era shots).

---

## 9. The acceptance bar

### 9.1 From `docs/ui-spec.md`, "convenience first" (outranks layout preference)
1. A new person signs in and sends a message without reading anything.
2. No dead ends: every error says what happened and what to do, in words.
3. Every list reachable without knowing a command; `esc` closes every overlay.
4. The common action is one key, shown where the action is.
5. Sensible defaults; config is never required.
6. Never make anyone retype what the app knows.
7. The app does the work.

### 9.2 From the owner
Extremely beautiful, handmade, nature and water, animated; easy to understand and navigate;
nothing disruptive; detailed but recognisable; Concord's behaviour, "but better and no bugs";
translucency (if any) for janem only.

### 9.3 Mechanical
- `cargo test --workspace` green. Change a test only on purpose and say why.
- Every word at >= 3:1 on every look's paper (test), theme tokens to the numbers in 4.3,
  dim words >= 3:1 on #808080 and #c0c0c0.
- Nothing filled except the accent row, nameplates, cursor (test).
- Looks right at 80x24, 100x30, 120x34, 140x40, 160x44, 200x56, 240x60, 320x90, 400x110.
- Judged by looking at frames, at more than one size; looks judged in the real terminal.
- Say plainly what was not verified.

Test traps: many tests assert exact row text (e.g. a name and clock contiguous), so new
glyphs beside words break them. `ui.rs` / `run.rs` helpers trim `│` (`\u{2502}`) from panes.

---

## 10. What is left

### 10.1 Unverified (do these before claiming anything works)
- **Animation has never been watched.** Only stills, plus a test that frames differ.
- **F2 and clicking the theme name have never been tried in a running terminal.**
- `janem translucent` never run. Braille fallback and `fill` path never seen.
- Nothing from this round tried against live Discord. No new sign-in path tried live.
- Theme screenshots were only at 130x36. No look has been checked at the size ladder with
  scenery on. Popups with the new strokes were last viewed before the scenery rewrite.
- creme/sakura retaken at the end; marble, kintsugi, porcelain, aurora, rain, koi, lagoon
  shots predate only changes that do not touch their scenes.

### 10.2 Known weak art (author's own judgement from the last screenshots)
- **aurora**: field-based, sliced by the text margin, reads as dripping bars. Best candidate
  to move to patches.
- **kintsugi** and **rain**: fragmented by the margin; porcelain waves only show at the bottom.
- **creme** butterflies still read as blocks.
- **sakura** blossoms look like squarish rings; the bough is flat.
- **dusk** birds read as squiggles, ridges as cloud banks.
- Creatures **jump** when messages scroll, the typing line appears or panes resize, because
  patches are recomputed each frame. Could be fixed by caching patches per layout or pinning
  to side panels (offered to the owner, unanswered).
- Koi flip direction instantly at each end.

### 10.3 Performance (rough, noisy measurement)
Ten release `--dump-frame` runs with and without `--scenery`: no measurable difference at
130x36 and 240x60; at 400x110 up to about 30ms extra per frame (koi). That is close to the
40ms budget. `patches()` is the likely cost; `clear()` checks up to 21 cells per cell. Profile
before adding more, and consider caching the free mask and patches.

### 10.4 Docs that are stale
- `ui-spec.md` says message lines are never longer than 84 cells (untrue since pass 4).
- `ui-spec.md` `## motion` does not mention scenery, gleam or the 40ms tick; `## mouse` and the
  status line row do not mention the clickable theme name.
- `paint.rs` module doc mentions half-cell slabs.

### 10.5 Older open items
- `crates/janem/src/main.rs` around line 785 still has `Action::OpenUrl` doing
  `cmd /C start "" <url>`, flagged in pass 3 as command injection via `&` in a link. The TUI
  run loop now handles `OpenUrl` itself (`outside::open`, no shell) and `continue`s, so this arm
  **appears unreachable**. Verify and delete it.
- `docs/keymap-diff.md`: about two dozen lower-priority Concord actions with no janem equivalent.
- Pass 6 asked for comparison with `%USERPROFILE%\.instinct\concord-shots\concord_*.png`; those
  files do not exist (only `main-window.png`, `markdown.png`), so it was skipped.
- Two other git worktrees exist, not part of this work; leave them alone:
  `%USERPROFILE%\.instinct\wt-pass6` (detached) and `%USERPROFILE%\janem-backend` (`work/friends`).

### 10.6 Suggested order
1. Show the owner the current screenshots, or have them run `cargo run -- tui --mock`, and get
   a reaction before more art changes.
2. Try F2, the click, the picker and animation live.
3. Fix aurora, then butterflies, blossoms, dusk; stabilise creature positions.
4. Measure frame time at large sizes.
5. Update the stale docs; finish checking the sign-in screens.
6. With the owner's go-ahead, commit on `ui/claude-pass-6`. Commit messages are short lowercase
   sentences, ending with the `Co-Authored-By:` line the session specifies.
