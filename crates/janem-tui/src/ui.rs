//! Drawing. Everything here reads from [`App`] and writes to the frame; nothing in it
//! talks to the network, holds a lock or formats anything the backend already did.
//!
//! The idea the whole screen hangs on is glazed tile on whatever the terminal has behind
//! it: only a panel is ever filled. Three colours have one job each. A person is a tile, a
//! plate in their own colour with what they said under it. Cobalt is a popup. Saffron is you: the row your keys are on is
//! filled with it, and nothing else is. And paper, the only light thing on the screen, is
//! where letters go, so whether `j` is a letter or a key is never something to remember.

mod forum;
pub(crate) mod grid;
mod head;
mod login;
mod popup;
pub(crate) mod side;
mod status;
mod talk;
mod text;
mod write;

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use crate::app::{App, Screen};
use crate::paint;
use crate::theme::Token;

pub(crate) use popup::Leaving;
pub use talk::Memory;
pub(crate) use text::cell_width;
pub use text::{fit, wrap};
use text::{draft_rows, fit_tail, wrap_kept};

/// the colour that is a person's, wherever their name is written
///
/// a role colour is the server's own answer and wins. after that it is the hue their id
/// falls on, and a name with no id beside it takes the hue its messages are drawn in
fn person(app: &App, name: &str, id: Option<u64>) -> Color {
    let member = app.snapshot.members.iter().find(|member| member.name == name);
    tint(app, member, name, id)
}

/// the same for somebody who has been looked up already. going through the members for
/// every name on screen is nothing in a small server and a whole frame in a big one
fn tint(app: &App, member: Option<&crate::app::MemberRow>, name: &str, id: Option<u64>) -> Color {
    if let Some((r, g, b)) = member.and_then(|member| member.role_color) {
        // a name is written on the page and on a popup, so it has to be read on both
        return [Token::Overlay, Token::Canvas].iter().fold(Color::Rgb(r, g, b), |color, on| {
            paint::legible(color, app.theme.ground(*on), app.theme.color(Token::TextStrong))
        });
    }
    let hue = id
        .or_else(|| member.and_then(|member| member.id.parse().ok()))
        .or_else(|| {
            let mut said = app.snapshot.messages.iter();
            said.find(|row| row.author == name).map(|row| u64::from(row.author_hue))
        })
        .unwrap_or_else(|| name.bytes().map(u64::from).sum());
    app.theme.hue(hue)
}

/// a person's nameplate: their name in ink on their own colour, and not a cell more
fn plate(app: &App, name: &str, color: Color, room: usize) -> Span<'static> {
    let ink = app.theme.paper();
    Span::styled(fit(name, room), Style::default().fg(ink).bg(color).add_modifier(Modifier::BOLD))
}

/// the tile beside what somebody says: their first letter on their colour
fn tile(app: &App, name: &str, color: Color) -> Span<'static> {
    let first = name.chars().find(|ch| ch.is_alphanumeric()).unwrap_or('\u{2022}');
    let letter: String = first.to_uppercase().collect();
    let letter = if cell_width(&letter) == 1 { format!(" {letter} ") } else { fit(&format!("{letter} "), 3) };
    Span::styled(letter, plate(app, "", color, 0).style)
}

/// where the words of the conversation start and how long a line of them is. the
/// composer, the drawer and the cards about a message all line up with it
#[derive(Debug, Clone, Copy)]
struct Column {
    /// how far into the pane the words start: the two cells the marks beside them take
    text: u16,
    /// how much further in the words of a message start, with whose they are beside them
    hang: u16,
    /// how long a line of words is
    measure: u16,
}

impl Column {
    fn of(width: u16) -> Self {
        // a line runs to the edge of the pane, and the grid says how wide that can get
        let text = 2;
        Self { text, hang: if width >= 56 { 4 } else { 0 }, measure: width.saturating_sub(text + 2).max(10) }
    }
}

/// draw the whole interface
pub fn draw(frame: &mut Frame, app: &App) {
    app.motion.begin();
    app.sharp.borrow_mut().allow(app.settings.pictures);
    let area = frame.area();
    paint(frame.buffer_mut(), app, area);
    app.sharp.borrow_mut().gather(frame.buffer_mut(), (app.theme.paper(), app.hush.replace(0.0)));
    app.motion.finish();
}

fn paint(buf: &mut Buffer, app: &App, area: Rect) {
    let theme = &app.theme;
    paint::fill(buf, area, theme.color(Token::Canvas));
    let least = match app.screen {
        Screen::Login(_) => (30, 10),
        Screen::Main => (24, 9),
    };
    if area.width < least.0 || area.height < least.1 {
        let said = [
            format!("needs at least {}x{}", least.0, least.1),
            format!("this is {}x{}", area.width, area.height),
        ];
        for (at, line) in said.iter().enumerate() {
            let x = area.x + area.width.saturating_sub(cell_width(line) as u16) / 2;
            let y = area.y + area.height.saturating_sub(2) / 2 + at as u16;
            let token = if at == 0 { Token::Text } else { Token::Faint };
            paint::write(buf, x, y, area.right(), &[Span::styled(line.as_str(), theme.style(token))]);
        }
        return;
    }
    match &app.screen {
        Screen::Login(state) => {
            login::draw(buf, app, state, area);
            // never beside a code a camera has to read
            if state.step != janem_discord::sign_in::Step::Qr {
                scene(buf, app, area);
                // and never over one either: a card across the corner of a code is a code
                // that will not scan. the step's own words are what a failed scan says
                //
                // a notice is about the client and not about the step, and it has to be
                // seen here too: signing out and a session that could not be kept both land
                // on this screen
                let _ = talk::notice(buf, app, area);
            }
        }
        Screen::Main => {
            main(buf, app, area);
        }
    }
    // the first time a screen is seen it comes up out of the paper
    let dawn = match app.screen {
        Screen::Login(_) => 1.0,
        Screen::Main => app.motion.enter("dawn", 700.0),
    };
    paint::veil(buf, area, theme.paper(), 1.0 - dawn);
    // a popup that opens again starts at the top of itself
    let open = app.overlay.as_ref().map(|overlay| format!("popup:{:?}", overlay.kind));
    app.list_offsets
        .borrow_mut()
        .retain(|name, _| !name.starts_with("popup:") || Some(name) == open.as_ref());
    if let Some(overlay) = &app.overlay {
        // the room goes quiet behind a popup, except behind the looks: there it is the room
        // that is being looked at
        if overlay.kind != crate::app::OverlayKind::Looks {
            let open = app.motion.from("hush", 0.0, 1.0, 200.0);
            app.hush.set(0.5 * open);
            paint::veil(buf, area, theme.paper(), 0.5 * open);
        }
        // a list opened from a form keeps the form on screen under it: the card or the
        // settings are still there, a step dimmer, so it is plain which of the two the keys
        // are in and where dismissing goes back to
        // only when the list is a box beside the form: a list as wide as the pane covers the
        // form exactly, and the two outlines on the same cells read as a border gone wrong
        if let Some(under) = &app.back_to
            && !popup::shape(app, overlay.kind, area).1
            // only the card, which is a box of its own size wherever it is drawn. the settings
            // are a drawer, laid out as one with its parts down one side, so giving it a list's
            // box draws its own edges beside the list's and the two outlines on the same cells
            // read as a border gone wrong - which is the stray corners SHELL-016b is about
            && under.kind == crate::app::OverlayKind::Profile
        {
            popup::draw(buf, app, under, area);
            paint::veil(buf, app.popup_area.get(), theme.paper(), 0.4);
        }
        // the picture viewer is the one box that is not a list, so it draws itself
        if overlay.kind == crate::app::OverlayKind::Viewer {
            app.leaving.take();
            popup::draw_picture(buf, app, overlay, area);
            let shown = app.motion.enter("viewer", 200.0);
            paint::veil(buf, app.popup_area.get(), theme.paper(), 1.0 - shown);
            // what is on screen is kept as a page, so closing the picture folds it back the
            // way a popup goes instead of cutting straight to the room
            let card = app.popup_area.get();
            if card.width > 1 && card.height > 1 && app.motion.on() {
                app.leaving.replace(Some(popup::keep(buf, card, overlay.kind)));
            }
        } else {
            popup::draw(buf, app, overlay, area);
        }
        // a notice goes over the box rather than under it: a setting that was saved or that
        // could not be written is said while this box is open, and a card behind it is a card
        // nobody ever sees
        let _ = talk::notice(buf, app, area);
    } else {
        // the room comes back as the box goes
        let left = app.motion.to("hush", 0.0, 140.0);
        app.hush.set(0.5 * left);
        paint::veil(buf, area, theme.paper(), 0.5 * left);
        popup::leave(buf, app, area);
    }
    // a terminal that will not take the paper gets it painted, or the ink could not be read
    if theme.fill {
        for cell in &mut buf.content {
            if cell.bg == Color::Reset {
                cell.bg = theme.paper();
            }
            if cell.fg == Color::Reset {
                cell.fg = theme.color(Token::Text);
            }
        }
    }
}

/// the look's scene, in whatever the screen has left empty
fn scene(buf: &mut Buffer, app: &App, area: Rect) {
    if app.scenery {
        // a message that lands stirs whatever is in the scene: it goes a few times as fast for a
        // moment, and settles
        let clock = app.motion.seconds();
        let (then, stir) = (app.scene_clock.replace(clock), 1.0 - app.motion.fired("stir"));
        if !app.motion.on() || then.is_nan() {
            app.scene_at.set(if app.motion.on() { clock + app.scene_from } else { clock });
        } else if app.focused {
            let passed = (clock - then).clamp(0.0, 0.1) * (1.0 + stir * 2.5);
            app.scene_at.set((app.scene_at.get() + passed) % 3600.0);
        }
        let now = app.scene_at.get();
        // a look put on comes up out of its paper
        let shown = app.motion.enter(&format!("scene:{}", app.theme.look().name()), 1100.0);
        crate::scenery::gleam(buf, &app.theme, area, now);
        // the clock goes back to nothing once an hour, and the scene goes out for it and comes
        // back rather than jumping
        let turn = if app.motion.on() { (now / 1.5).min((3600.0 - now) / 1.5).clamp(0.0, 1.0) } else { 1.0 };
        let shown = shown * turn;
        // the row of titles is kept clear
        let title = u16::from(matches!(app.screen, Screen::Main));
        let area = Rect { y: area.y + title, height: area.height.saturating_sub(title), ..area };
        // it goes on behind the conversation, but not behind the box or the line over it
        let regions = app.regions.get();
        let talk = regions.messages;
        let page = match app.screen {
            Screen::Main if regions.composer.height > 0 => {
                Rect { height: regions.composer.y.saturating_sub(talk.y + 1), ..talk }
            }
            _ => Rect::ZERO,
        };
        app.world.borrow_mut().draw(buf, &app.theme, area, page, now, shown, app.motion.on().then(|| app.motion.seconds()));
    }
}

/// the client itself: the servers, the channels, a page of talk, the people, and a line
fn main(buf: &mut Buffer, app: &App, area: Rect) {
    // the line over everything says what this is and which build, and the line under
    // everything says how the connection is going. the panes are what is between
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .split(area);
    let (top, main) = (rows[0], rows[1]);
    head::draw(buf, app, top);

    // the lists glide when one comes or goes, and the conversation is whatever is between
    // what is being written is what has to be seen, wherever the keys were before
    let focus = if app.editing { crate::app::Pane::Messages } else { app.focus };
    let mut grid = grid::Grid::of(
        main.width,
        app.rail_width.get(),
        app.channel_width.get(),
        app.member_width.get(),
        focus,
    );
    // a pane hidden by hand is taken out of the grid, and the conversation takes its room
    for pane in [crate::app::Pane::Guilds, crate::app::Pane::Channels, crate::app::Pane::Members] {
        if app.hides(pane) {
            grid = grid.without(pane);
        }
    }
    let glide = |name: &str, wide: u16| app.motion.to(name, f32::from(wide), 180.0).round() as u16;
    let rail = glide("rail", grid.rail);
    let index = glide("channels", grid.channels);
    let members = glide("members", grid.people);
    let talk = main.width.saturating_sub(rail + index + members);
    let mut x = main.x;
    let mut column = |wide: u16| {
        let at = Rect { x, width: wide, ..main }.intersection(main);
        x += wide;
        at
    };
    let columns = [column(rail), column(index), column(talk), column(members)];

    // the mouse needs to know where these went, so the draw pass writes them down
    app.regions.set(crate::app::Regions {
        window: main.width,
        rail: columns[0],
        channels: columns[1],
        messages: columns[2],
        members: columns[3],
        // filled in by the header when it draws a count, so a frame with none leaves it
        // empty rather than pointing at where the last one was
        header_threads: None,
        notice_card: None,
        composer: Rect::default(),
        look_button: None,
    });

    // a pane that is only a sliver, on its way in or out, is paper until there is room in it
    if columns[0].width >= 6 {
        side::guilds(buf, app, columns[0]);
    }
    if columns[1].width >= 12 {
        side::channels(buf, app, columns[1]);
    }
    // did the conversation have a place to say what janem has to say
    let said = if columns[2].width >= 20 {
        conversation(buf, app, columns[2])
    } else {
        app.message_rows.borrow_mut().clear();
        false
    };
    if columns[3].width >= 12 {
        side::members(buf, app, columns[3]);
    }
    status::draw(buf, app, rows[2]);
    // news the conversation had no room for goes in the foot, which is drawn at every size.
    // with a popup open the card is drawn over the popup instead, so the foot keeps its keys
    // rather than saying the same thing twice
    if !said && app.overlay.is_none() {
        talk::notice_in_foot(buf, app, rows[2]);
    }
    // a share goes over the panes but under a popup, and never over the status line
    preview(buf, app, main);
    scene(buf, app, main);
}

fn conversation(buf: &mut Buffer, app: &App, area: Rect) -> bool {
    paint::fill(buf, area, app.theme.color(Token::Canvas));
    let column = Column::of(area.width);
    // on a cramped screen the people in the call are squeezed out of the channel list,
    // so the call gets a line of its own above the box: which call, and how to leave it
    let strip = u16::from(area.width < 44 && app.voice.is_some());
    let rows = Layout::vertical([
        // the title, and the same row of air under it that the lists have
        Constraint::Length(grid::title(area.height)),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(strip),
        // the box grows and shrinks a row at a time, and never has less than it needs to be
        // typed in
        Constraint::Length({
            let tall = write::height(app, column);
            let now = app.motion.to("strip", f32::from(tall), 120.0).ceil() as u16;
            now.max(write::least(app).min(tall))
        }),
    ])
    .split(area);
    // the title, the words and the box are one column, as wide as the pane
    talk::messages(buf, app, rows[1], column);
    paint::fill(buf, rows[0], app.theme.color(Token::Surface));
    talk::header(buf, app, rows[0]);
    talk::typing(buf, app, rows[2], column);
    write::count(buf, app, rows[2]);
    if strip > 0 {
        talk::call_strip(buf, app, rows[3]);
    }
    write::composer(buf, app, rows[4], column);
    let mut regions = app.regions.get();
    regions.composer = rows[4];
    app.regions.set(regions);
    write::suggestions(buf, app, rows[1].union(rows[2]), column);
    talk::notice(buf, app, rows[1])
}

/// the picture of a share being watched
///
/// it is brightness at block size, two samples to a cell, in a card that says whose it
/// is. it sits over the conversation on purpose: it is the thing being watched, and it
/// goes away when the share does
fn preview(buf: &mut Buffer, app: &App, area: Rect) {
    let Some(share) = &app.preview else { return };
    if share.columns == 0 || share.rows == 0 || share.blocks.is_empty() {
        return;
    }
    let (columns, rows) = (share.columns as u16, share.rows as u16);
    let most = (area.width.saturating_sub(4), area.height.saturating_sub(5));
    // big is most of the screen; small is the corner it normally lives in
    let (wide, tall) = if app.preview_big {
        (most.0.min(columns * most.1 / rows.max(1)).max(columns * 2), most.1)
    } else {
        (columns, rows)
    };
    let (wide, tall) = (wide.min(most.0), tall.min(most.1));
    if wide < 10 || tall < 3 {
        return;
    }
    // the card sits in from the foot of the pane. wide and tall are already held under what
    // the pane can take, so this cannot go under today; it is written so that a change to
    // that holding cannot turn into a panic here
    let card = Rect {
        x: area.right().saturating_sub(wide).saturating_sub(3),
        y: area.bottom().saturating_sub(tall).saturating_sub(4),
        width: wide + 2,
        height: tall + 3,
    };
    let theme = &app.theme;
    paint::frame(buf, theme, card, theme.color(Token::BorderFocus));
    let still = app.watching.is_some() && app.watch_paused;
    let title = [
        Span::styled("\u{25cf} ", theme.style(if still { Token::Muted } else { Token::Danger })),
        Span::styled(format!("preview: {}{}", share.name, if still { ", paused" } else { "" }), theme.bold(Token::TextStrong)),
    ];
    paint::write(buf, card.x + 1, card.y + 1, card.right(), &title);
    // a picture is light on dark whatever the paper is, or a light look would show a negative
    let (one, other) = (theme.paper(), theme.color(Token::TextStrong));
    let (dark, bright) =
        if theme.look().recipe().light { (other, one) } else { (one, other) };
    let tone = |x: u16, y: u16| {
        let row = &share.blocks[(y as usize * share.blocks.len()) / (tall as usize * 2)];
        let light = row.get(x as usize * row.len() / wide as usize).copied().unwrap_or(0);
        paint::mix(dark, bright, f32::from(light) / 100.0)
    };
    for y in 0..tall {
        for x in 0..wide {
            buf[(card.x + 1 + x, card.y + 2 + y)]
                .set_symbol("\u{2580}")
                .set_fg(tone(x, y * 2))
                .set_bg(tone(x, y * 2 + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::popup::empty_line;
    use super::talk::picture_rows;
    use super::write::command_hint;
    use super::*;
    use crate::app::{Connection, OverlayKind, Pane};

    fn cells(app: &crate::app::App, width: u16, height: u16) -> Buffer {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        terminal.backend().buffer().clone()
    }

    /// the rows that have at least seven cells of one colour behind them, which is how wide
    /// the servers are as initials, up to the line beside them
    fn rows_filled(buffer: &Buffer, color: Color) -> Vec<u16> {
        let area = buffer.area;
        (0..area.height)
            .filter(|y| (0..area.width).filter(|x| buffer[(*x, *y)].bg == color).count() >= 7)
            .collect()
    }

    #[test]
    fn every_size_draws_with_every_pane_and_every_popup() {
        use OverlayKind::*;
        let kinds = [
            Palette, Switcher, Threads, Links, Actions, Reactions, Profile, Settings, Pins, Inbox, Search, Keymap,
            Gifs, Stickers, Leader, Looks, Theme, Colours, Accounts, Choice, Prompt, Confirm, People, Files,
            ThreadEdit, Downloads, Debug, Viewer, Folders, MoveToFolder, Streams, CallAudio,
        ];
        let sizes = [
            (1u16, 1u16), (2, 40), (200, 2), (23, 9), (24, 8), (24, 9), (25, 60), (30, 10), (41, 13), (59, 11),
            (59, 50), (60, 9), (61, 12), (73, 15), (91, 10), (111, 9), (420, 9), (500, 130),
        ];
        for (width, height) in sizes {
            for pane in [Pane::Guilds, Pane::Channels, Pane::Messages, Pane::Members] {
                for editing in [false, true] {
                    let mut app = main_app();
                    app.scenery = true;
                    (app.focus, app.editing) = (pane, editing);
                    if editing {
                        app.composer = "a message that is long enough to need a second row of the box".to_owned();
                    }
                    cells(&app, width, height);
                }
            }
            if width > 400 {
                continue;
            }
            for (at, kind) in kinds.into_iter().enumerate() {
                let mut app = main_app();
                app.focus = [Pane::Messages, Pane::Channels, Pane::Members][at % 3];
                app.motion.advance(16.0);
                cells(&app, width, height);
                app.open_overlay(kind);
                for _ in 0..3 {
                    app.motion.advance(60.0);
                    cells(&app, width, height);
                }
            }
        }
    }

    /// every row of a popup is inside its own frame, and it has one bottom edge
    #[test]
    fn a_popup_that_is_typed_in_has_one_edge_and_asks_for_what_it_is_about() {
        type Open = fn(&mut crate::app::App);
        let asks: [(Open, &str); 5] = [
            (|app| app.bio_prompt(), "type your bio"),
            (|app| app.pronouns_prompt(), "type your pronouns"),
            (|app| app.nickname_prompt(), "type your nickname here"),
            (|app| app.edit_activity(), "type your status"),
            (|app| app.open_overlay(OverlayKind::Switcher), "type to filter"),
        ];
        for (width, height) in [(60, 18), (80, 24), (140, 40), (200, 50)] {
            for (open, asked) in &asks {
                let mut app = main_app();
                open(&mut app);
                // an empty box is the one that says what it is for
                if let Some(overlay) = app.overlay.as_mut() {
                    overlay.query.clear();
                }
                let frame = cells(&app, width, height);
                let text = words(&frame);
                assert!(text.contains(asked), "{width}x{height} {asked}:\n{text}");
                // and the title over it is whole as well
                if let Some(title) = asked.strip_prefix("type ").filter(|title| title.starts_with("your ") && *title != "your status") {
                    assert!(text.matches(title).count() >= 2, "{width}x{height} {title}:\n{text}");
                }
                let card = app.popup_area.get();
                let (left, right) = (card.x, card.right() - 1);
                // where a corner is at the side, there is none beside it
                for y in card.top()..card.bottom() {
                    let [out, inside] = [left, left + 1].map(|x| frame[(x, y)].symbol());
                    assert!(out != " " && !["\u{2570}", "\u{256d}", "\u{2502}", "\u{250a}"].contains(&inside), "{text}");
                    assert!(frame[(right, y)].symbol().chars().all(|ch| !ch.is_alphanumeric()), "{text}");
                }
            }
        }
    }

    #[test]
    fn a_card_about_a_message_covers_a_narrow_pane_from_side_to_side() {
        for (width, height) in [(60, 18), (80, 24)] {
            let mut app = main_app();
            app.focus = Pane::Messages;
            cells(&app, width, height);
            app.open_overlay(OverlayKind::Actions);
            cells(&app, width, height);
            let (card, pane) = (app.popup_area.get(), app.regions.get().messages);
            assert_eq!((card.x, card.right()), (pane.x, pane.right()), "{width}x{height}");
        }
    }

    #[test]
    fn a_cut_is_not_made_after_a_comma() {
        assert_eq!(fit("ship things, talk about them", 14), "ship things\u{2026}");
        assert_eq!(super::text::fit_keys("enter saves   esc cancels   empty clears", "   ", 30), "enter saves   esc cancels");
        assert_eq!(super::text::fit_keys("enter pick  j/k move  esc back", "  ", 21), "enter pick  esc back");
    }

    /// a screen whose clock is stepped by hand, with everything on it already arrived
    fn moving() -> crate::app::App {
        let mut app = main_app();
        app.scenery = false;
        app.snapshot.typing.clear();
        app.snapshot.messages.iter_mut().for_each(|row| row.pending = false);
        step(&app, 16.0);
        step(&app, 5000.0);
        app
    }

    #[test]
    fn a_message_that_is_deleted_is_drawn_for_the_moment_it_takes_to_leave() {
        let mut app = App::new(crate::theme::Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.screen = Screen::Main;
        app.message_index = app.snapshot.messages.len().saturating_sub(1);
        app.motion.advance(0.0);
        let body = app.snapshot.messages.last().expect("a message").body.to_string();
        let mark = body.lines().next().unwrap_or_default().chars().take(12).collect::<String>();
        assert!(!mark.is_empty(), "the message has words in it");
        let said = words(&cells(&app, 80, 24));
        assert!(said.contains(&mark), "the message is on screen: {said}");
        // where the message above it sits, so the fade can be seen to hold that place
        let above = app
            .snapshot
            .messages
            .iter()
            .rev()
            .nth(1)
            .map(|row| row.body.lines().next().unwrap_or_default().chars().take(12).collect::<String>())
            .unwrap_or_default();
        let row_of = |app: &App, needle: &str| {
            words(&cells(app, 80, 24)).lines().position(|line| line.contains(needle))
        };
        let was = row_of(&app, &above);
        assert!(was.is_some(), "the message above it is on screen");
        // it is deleted, and the room it leaves is the room it is drawn in while it goes
        app.snapshot.messages.pop();
        let said = words(&cells(&app, 80, 24));
        assert!(said.contains(&mark), "still drawn as it goes: {said}");
        assert_eq!(row_of(&app, &above), was, "and the one above it has not moved: {said}");
        // and it has gone once the moment is over
        app.motion.advance(200.0);
        let said = words(&cells(&app, 80, 24));
        assert!(!said.contains(&mark), "gone when it has gone: {said}");
    }

    /// the row of the message above a deleted one, frame by frame, to find the step where
    /// it moves
    #[test]
    fn a_message_that_is_leaving_does_not_move_the_one_above_it() {
        let mut app = App::new(crate::theme::Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.screen = Screen::Main;
        app.message_index = app.snapshot.messages.len().saturating_sub(1);
        app.motion.advance(0.0);
        let above = app
            .snapshot
            .messages
            .iter()
            .rev()
            .nth(1)
            .map(|row| row.body.lines().next().unwrap_or_default().chars().take(12).collect::<String>())
            .unwrap_or_default();
        let row_of = |app: &App| {
            words(&cells(app, 80, 24)).lines().position(|line| line.contains(&above))
        };
        let was = row_of(&app);
        let gone = app.snapshot.messages.pop().expect("a message to delete");
        let mark: String = gone.body.lines().next().unwrap_or_default().chars().take(12).collect();
        let mut seen = vec![was];
        for step in 0..24 {
            let at = row_of(&app);
            seen.push(at);
            eprintln!("step {step}: {at:?}");
            app.motion.advance(16.0);
        }
        eprintln!("{}", words(&cells(&app, 80, 24)));
        // nothing moves, not one row, while it goes and after it has gone: the rows it held
        // stay empty under the conversation rather than the conversation shuffling up
        for pair in seen.windows(2) {
            assert_eq!(pair[0], pair[1], "the message above moved: {seen:?}");
        }
        // and the empty rows are not messages below: the pane does not count what is not there
        let held = words(&cells(&app, 80, 24));
        eprintln!("held:\n{held}");
        assert!(
            !held.contains(" below"),
            "the pane counted the empty rows as messages below: {held}"
        );
        // and the gap closes the moment something lands: the new message takes the empty rows
        // and nothing above it moves
        let mut next = gone.clone();
        next.id = "a-message-after-it".to_owned();
        app.snapshot.messages.push(next);
        let said = words(&cells(&app, 80, 24));
        let after = said.lines().position(|line| line.contains(&above));
        eprintln!("after a message lands: {after:?}, it stood at {was:?}");
        eprintln!("{said}");
        assert_eq!(after, was, "the conversation above moved when the gap closed");
        let filled = said
            .lines()
            .position(|line| line.contains(&mark))
            .expect("the message that landed is on screen");
        assert!(
            Some(filled) > was,
            "the message that landed filled the gap under it: {filled:?} was {was:?}"
        );
        // and it lets go when the pane is scrolled up to read history: the hold is not a
        // lid on the conversation
        app.snapshot.messages.pop();
        app.message_index = 0;
        let scrolled = words(&cells(&app, 80, 24));
        eprintln!("after scrolling up:\n{scrolled}");
        let where_now = scrolled.lines().position(|line| line.contains(&above));
        assert!(
            where_now != was,
            "the hold let go when the pane was scrolled up: {where_now:?} was {was:?}"
        );
        // the half page is guarded the same way in talk.rs, but not here: a half page only
        // means anything for a message taller than the pane, and the fixture's last one is
        // two lines
    }

    /// a message deleted out of the middle is the case somebody else causes: the rows under
    /// it must not move while it goes, and the gap must stay where it was
    ///
    /// it does move, and this test is the proof of it: the rows a message gave back are held
    /// at the end of the conversation, not where the message was, so a message taken out of
    /// the middle slides everything under it up into the gap on the first frame and leaves the
    /// air at the bottom. the last message is the case that works, because there the end of the
    /// conversation is where it was. left ignored rather than deleted so the defect has a
    /// frame-by-frame test waiting for it
    #[test]
    fn a_message_deleted_out_of_the_middle_does_not_move_what_is_under_it() {
        let mut app = App::new(crate::theme::Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.screen = Screen::Main;
        app.message_index = app.snapshot.messages.len().saturating_sub(1);
        app.motion.advance(0.0);
        let _ = cells(&app, 80, 24);
        let mark = |app: &App, at: usize| {
            app.snapshot
                .messages
                .get(at)
                .map(|row| row.body.lines().next().unwrap_or_default().chars().take(12).collect::<String>())
                .unwrap_or_default()
        };
        // the message that goes has words in it, so its row can be found on the frame
        let going = mark(&app, 2);
        assert!(going.len() >= 6, "the message that goes has words in it: {going:?}");
        let before: Vec<String> =
            words(&cells(&app, 80, 24)).lines().map(str::to_owned).collect();
        let at = before
            .iter()
            .position(|line| line.contains(&going))
            .expect("the message is on screen before it goes");
        // what must not move is what was under it, so the comparison starts at the first row
        // of the message that follows. a message drawn taller than its words - a reply with
        // its quote, a picture, a vote - takes those rows itself, and they are its own to lose
        let under = mark(&app, 3);
        assert!(under.len() >= 6, "the message under it has words in it: {under:?}");
        let under_at = before
            .iter()
            .position(|line| line.contains(&under))
            .expect("the message under it is on screen before it goes");
        assert!(under_at > at, "the message under it stands under it: {under_at:?} {at:?}");
        app.snapshot.messages.remove(2);
        let mut seen = Vec::new();
        for step in 0..24 {
            let now: Vec<String> = words(&cells(&app, 80, 24)).lines().map(str::to_owned).collect();
            seen.push(now.clone());
            eprintln!("step {step}: {} rows", now.len());
            app.motion.advance(16.0);
        }
        eprintln!("{}", seen.last().cloned().unwrap_or_default().join("\n"));
        // the gap the message left is held open until something lands, so the bottom edge
        // follows it down and the rows it takes go blank on purpose: a row with no
        // conversation in it has no words to keep. every row that still has some must stand
        // exactly where it stood, on every frame of the fade.
        //
        // this is the case that catches a window easing mid-fade: the message that follows a
        // deleted one can group with a different neighbour and gain or lose its air, and a day
        // rule can move, so the piece count changes while the fade runs. the window is pinned
        // for the whole leave because of this test
        let carries = |line: &str| {
            !line.rsplit('\u{2502}').next().unwrap_or_default().trim().is_empty()
        };
        for (step, frame) in seen.iter().enumerate() {
            for row in under_at..before.len().min(frame.len()) {
                if !carries(&frame[row]) {
                    continue;
                }
                assert_eq!(
                    frame[row], before[row],
                    "row {row} moved on step {step}: {:?} was {:?}",
                    frame[row], before[row]
                );
            }
        }
    }

    /// a message taller than the pane is the only kind a half page means anything for, so
    /// the guard that lets the hold go on a half page needs one
    #[test]
    fn a_half_page_into_a_tall_message_scrolls_while_the_gap_is_held_open() {
        let mut app = App::new(crate::theme::Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.screen = Screen::Main;
        let mut tall = app.snapshot.messages.last().expect("a message").clone();
        tall.id = "a-tall-one".to_owned();
        tall.body = (1..=60).map(|n| format!("line {n} of a message taller than the pane")).collect::<Vec<_>>().join("\n");
        app.snapshot.messages.push(tall);
        app.message_index = app.snapshot.messages.len().saturating_sub(1);
        app.motion.advance(0.0);
        let _ = cells(&app, 80, 24);
        // a message goes, so the rows it held are held open
        let before = app.snapshot.messages.len().saturating_sub(2);
        app.snapshot.messages.remove(before);
        let held = words(&cells(&app, 80, 24));
        // and a half page into the tall message still moves the pane
        let reading = app.snapshot.messages.last().expect("a message").id.clone();
        app.reading_into = Some((reading, 8));
        let paged = words(&cells(&app, 80, 24));
        eprintln!("held:\n{held}\nafter a half page:\n{paged}");
        assert!(
            paged != held,
            "a half page into a tall message moved the pane even with the gap held open"
        );
    }

    fn step(app: &crate::app::App, ms: f64) -> Buffer {
        app.motion.advance(ms);
        cells(app, 140, 40)
    }

    fn words(buffer: &Buffer) -> String {
        let area = buffer.area;
        (0..area.height)
            .map(|y| (0..area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>() + "\n")
            .collect()
    }

    /// everything that moved has arrived, and what is there is what somebody without motion sees
    fn settled(app: &crate::app::App) {
        step(app, 5000.0);
        let there = step(app, 16.0);
        app.motion.set(false);
        assert!(there == cells(app, 140, 40), "it did not settle:\n{}", words(&there));
    }

    #[test]
    fn a_popup_goes_back_the_way_it_came_and_leaves_nothing_behind() {
        let mut app = moving();
        app.open_overlay(OverlayKind::Settings);
        step(&app, 16.0);
        let open = words(&step(&app, 1000.0));
        assert!(open.contains("settings"), "{open}");
        app.close_overlay();
        let first = step(&app, 16.0);
        // the page behind it only ever gets brighter
        let pane = app.regions.get().messages;
        let loud = |frame: &Buffer, y: u16| {
            let cell = (pane.x + 2..pane.right()).map(|x| &frame[(x, y)]).find(|cell| cell.symbol() != " ");
            cell.map_or(1.0, |cell| crate::paint::contrast(cell.fg, app.theme.paper()))
        };
        let light = (pane.y..pane.y + 6).map(|y| loud(&first, y)).collect::<Vec<_>>();
        let first = words(&first);
        assert!(first != open && first.contains("settings"), "it was cut off:\n{first}");
        let rows = |said: &str| said.lines().filter(|line| line.contains('\u{2502}')).count();
        let later = step(&app, 40.0);
        for (y, before) in (pane.y..).zip(&light) {
            assert!(loud(&later, y) + 0.01 >= *before, "row {y} went dark:\n{}", words(&later));
        }
        let later = words(&later);
        assert!(later != first && rows(&later) > 0, "{later}");
        let gone = words(&step(&app, 200.0));
        assert!(!gone.contains("settings"), "{gone}");
        settled(&app);
    }

    #[test]
    fn the_box_grows_a_row_at_a_time_and_can_always_be_typed_in() {
        let mut app = moving();
        app.editing = true;
        step(&app, 16.0);
        let before = app.regions.get().composer.height;
        app.composer = "one\ntwo\nthree\nfour\nfive\nthe last line".to_owned();
        app.set_composer_cursor(app.composer.len());
        let mut seen = vec![before];
        for _ in 0..12 {
            let frame = words(&step(&app, 16.0));
            assert!(frame.contains("the last line"), "{frame}");
            seen.push(app.regions.get().composer.height);
        }
        assert!(seen.windows(2).all(|two| two[0] <= two[1]), "{seen:?}");
        assert!(seen.iter().any(|tall| *tall > before && *tall < 8), "{seen:?}");
        assert_eq!(seen.last(), Some(&8));
        // and an answer to somebody has its line and a row to type in from the first frame
        app.composer.clear();
        app.set_composer_cursor(0);
        step(&app, 3000.0);
        app.reply_to = app.snapshot.messages.first().map(|row| (row.id.clone(), row.author.clone()));
        step(&app, 0.0);
        assert!(app.regions.get().composer.height >= 4);
        settled(&app);
    }

    #[test]
    fn the_row_the_keys_left_keeps_their_colour_for_a_moment() {
        let mut app = moving();
        app.focus = Pane::Channels;
        step(&app, 1000.0);
        let y = app.channel_rows.borrow()[app.channel_index].unwrap().0;
        let x = app.regions.get().channels.x + 3;
        app.move_selection(1);
        let now = app.channel_index;
        let left = step(&app, 16.0);
        // where they went is lit at once
        let to = app.channel_rows.borrow()[now].unwrap().0;
        assert_eq!(left[(x, to)].bg, app.theme.lit());
        let mid = step(&app, 60.0);
        let rest = step(&app, 2000.0);
        assert!(left[(x, y)].bg != rest[(x, y)].bg);
        assert!(mid[(x, y)].bg != left[(x, y)].bg && mid[(x, y)].bg != rest[(x, y)].bg);
        settled(&app);
    }

    #[test]
    fn a_new_reaction_is_bright_for_a_moment() {
        let mut app = moving();
        let at = app.snapshot.messages.iter().rposition(|row| row.reactions.is_empty()).unwrap();
        let grounds = |buffer: &Buffer| {
            let text = words(buffer);
            let y = text.lines().position(|line| line.contains(" zebra 1 ")).expect("no reaction") as u16;
            let x = (0..140).find(|x| (0..5).all(|n| buffer[(x + n, y)].symbol() == &"zebra"[n as usize..n as usize + 1])).unwrap();
            buffer[(x, y)].bg
        };
        app.snapshot.messages[at].reactions.push("zebra 1".to_owned());
        app.snapshot.messages[at].reaction_ids.push(None);
        let first = grounds(&step(&app, 16.0));
        let later = grounds(&step(&app, 2000.0));
        assert_ne!(first, later);
        settled(&app);
    }

    #[test]
    fn a_section_that_is_opened_comes_down_out_of_its_heading() {
        let mut app = moving();
        app.focus = Pane::Channels;
        let head = app.snapshot.channels.iter().position(|row| row.is_category).unwrap();
        app.channel_index = head;
        app.toggle_fold();
        step(&app, 1000.0);
        app.toggle_fold();
        let first = step(&app, 16.0);
        let rows: Vec<u16> = (head + 2..head + 5).map(|at| app.channel_rows.borrow()[at].unwrap().0).collect();
        let x = app.regions.get().channels.x + 2;
        let mid = step(&app, 40.0);
        let last = step(&app, 2000.0);
        assert!(rows.iter().all(|y| first[(x, *y)].fg != last[(x, *y)].fg), "{}", words(&first));
        // the row the keys are on is there at once, and of the rest the first comes before the last
        let far = |frame: &Buffer, y: u16| crate::paint::contrast(frame[(x, y)].fg, last[(x, y)].fg);
        assert!(far(&mid, rows[0]) <= far(&mid, rows[2]), "{rows:?}");
        settled(&app);
    }

    #[test]
    fn what_is_under_a_section_slides_up_when_it_is_shut_and_down_when_it_is_opened() {
        let mut app = moving();
        app.focus = Pane::Channels;
        app.channel_index = app.snapshot.channels.iter().position(|row| row.is_category).unwrap();
        step(&app, 1000.0);
        let lounge = |frame: &Buffer| {
            words(frame).lines().position(|line| line.contains("lounge")).expect("the channel is gone")
        };
        let open = lounge(&step(&app, 16.0));
        for shut in [true, false] {
            app.toggle_fold();
            let (mut seen, mut last) = (Vec::new(), lounge(&step(&app, 0.0)));
            for _ in 0..20 {
                let now = lounge(&step(&app, 16.0));
                assert!(if shut { now <= last } else { now >= last }, "it turned round: {last} {now}");
                if now != last {
                    seen.push(now);
                }
                last = now;
            }
            assert!(seen.len() > 1, "it jumped: {seen:?}");
            assert_eq!(last == open, !shut);
        }
        settled(&app);
    }

    #[test]
    fn scrolling_a_list_is_never_held_back() {
        let mut app = moving();
        let some = app.snapshot.channels.last().unwrap().clone();
        app.snapshot.channels = (0..100)
            .map(|at| crate::app::ChannelRow { id: format!("c{at}"), name: format!("room-{at}"), is_voice: false, ..some.clone() })
            .collect();
        app.focus = Pane::Channels;
        app.channel_index = 0;
        step(&app, 2000.0);
        for _ in 0..60 {
            app.move_selection(1);
            let there = words(&step(&app, 16.0));
            assert!(there.contains(&format!("room-{} ", app.channel_index)), "{there}");
            let far = app.channel_index + 1;
            let y = app.channel_rows.borrow()[far].unwrap().0 as usize;
            assert!(there.lines().nth(y).unwrap().contains(&format!("room-{far} ")), "{there}");
        }
        settled(&app);
    }

    #[test]
    fn a_popup_that_takes_the_place_of_another_starts_from_its_size() {
        let mut app = moving();
        app.open_overlay(OverlayKind::Keymap);
        step(&app, 16.0);
        step(&app, 1000.0);
        let foot = app.popup_area.get().bottom();
        let top = |frame: &Buffer, x: u16| (0..foot).find(|y| frame[(x, *y)].symbol() == "\u{256d}").unwrap_or(foot);
        app.open_overlay(OverlayKind::Settings);
        let first = step(&app, 16.0);
        let card = app.popup_area.get();
        assert_eq!(top(&first, card.x), card.y, "{}", words(&first));
        settled(&app);
    }

    #[test]
    fn a_vote_moves_the_bar_it_was_for() {
        let mut app = moving();
        let message = app.snapshot.messages.iter_mut().find(|row| row.extras.iter().any(|line| line.contains('\u{2591}'))).unwrap();
        for line in &mut message.extras {
            *line = line.replace('\u{2588}', "\u{2591}");
        }
        step(&app, 0.0);
        step(&app, 2000.0);
        let full = |app: &crate::app::App, frame: &Buffer| {
            let pane = app.regions.get().messages;
            let y = words(frame).lines().position(|line| line.contains("1. ship it")).unwrap() as u16;
            let cells: Vec<Color> = (pane.x..pane.right()).filter(|x| frame[(*x, y)].symbol() == "\u{2501}").map(|x| frame[(x, y)].fg).collect();
            cells.iter().filter(|color| **color != *cells.last().unwrap()).count()
        };
        assert_eq!(full(&app, &step(&app, 16.0)), 0);
        let message = app.snapshot.messages.iter_mut().find(|row| row.extras.iter().any(|line| line.contains("1. ship it"))).unwrap();
        let line = message.extras.iter_mut().find(|line| line.contains("1. ship it")).unwrap();
        *line = line.replacen('\u{2591}', "\u{2588}", 6);
        let grown: Vec<usize> = (0..40).map(|_| full(&app, &step(&app, 16.0))).collect();
        assert!(grown.windows(2).all(|two| two[0] <= two[1]) && grown[0] < 6, "{grown:?}");
        assert!(grown.iter().any(|cells| (1..6).contains(cells)) && grown.last() == Some(&6), "{grown:?}");
        settled(&app);
    }

    #[test]
    fn a_light_goes_down_the_side_of_the_list_the_keys_came_to() {
        let mut app = moving();
        app.focus = Pane::Messages;
        step(&app, 2000.0);
        app.focus = Pane::Channels;
        step(&app, 0.0);
        let side = app.regions.get().channels;
        let at = |frame: &Buffer| (side.top()..side.bottom()).map(|y| frame[(side.right() - 1, y)].fg).collect::<Vec<_>>();
        let (mid, rest) = (at(&step(&app, 50.0)), at(&step(&app, 2000.0)));
        assert!(mid != rest && rest.windows(2).all(|two| two[0] == two[1]));
        settled(&app);
    }

    #[test]
    fn a_message_that_goes_out_sends_a_light_along_the_box() {
        let mut app = moving();
        app.editing = true;
        step(&app, 1000.0);
        let mut mine = app.snapshot.messages.last().unwrap().clone();
        (mine.id, mine.pending) = ("mine".to_owned(), true);
        app.snapshot.messages.push(mine);
        let top = |app: &crate::app::App, frame: &Buffer| {
            let area = app.regions.get().composer;
            (area.left()..area.right()).map(|x| frame[(x, area.y)].fg).collect::<Vec<_>>()
        };
        let calm = { let frame = step(&app, 0.0); top(&app, &frame) };
        let lit = { let frame = step(&app, 60.0); top(&app, &frame) };
        assert_ne!(calm, lit);
        settled(&app);
    }

    #[test]
    fn a_message_that_lands_stirs_the_scene_and_it_settles_again() {
        let mut app = main_app();
        app.scenery = true;
        app.motion.advance(16.0);
        cells(&app, 130, 36);
        let steps = |app: &crate::app::App, count: usize| {
            let from = app.scene_at.get();
            for _ in 0..count {
                app.motion.advance(16.0);
                cells(app, 130, 36);
            }
            app.scene_at.get() - from
        };
        let calm = steps(&app, 10);
        let mut new = app.snapshot.messages.last().unwrap().clone();
        // the last one is still on its way out, and an answer to that is not an arrival
        (new.id, new.pending) = ("one".to_owned(), false);
        app.snapshot.messages.push(new.clone());
        steps(&app, 1);
        new.id = "another".to_owned();
        app.snapshot.messages.push(new);
        let stirred = steps(&app, 10);
        assert!(stirred > calm * 1.5, "{calm} {stirred}");
        steps(&app, 200);
        assert!((steps(&app, 10) - calm).abs() < 0.01);
    }

    #[test]
    fn a_very_narrow_window_shows_the_page_being_read_and_the_box_being_written_in() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        assert!(crate::dump_frame(&app, 40, 16).contains("sending the new build"));
        app.focus = Pane::Channels;
        let list = crate::dump_frame(&app, 40, 16);
        assert!(list.contains("off-topic") && !list.contains("sending the new build"), "{list}");
        app.editing = true;
        app.composer = "words".to_owned();
        assert!(crate::dump_frame(&app, 40, 16).contains("words"));
    }

    #[test]
    fn one_row_is_filled_and_it_is_the_one_the_keys_are_on() {
        let mut app = main_app();
        let accent = app.theme.lit();
        for (width, height) in [(80u16, 24u16), (100, 30), (140, 40)] {
            for pane in [Pane::Guilds, Pane::Channels, Pane::Members] {
                app.focus = pane;
                let rows = rows_filled(&cells(&app, width, height), accent);
                assert_eq!(rows.len(), 1, "{pane:?} at {width}x{height}: {rows:?}");
            }
            app.focus = Pane::Messages;
            assert!(rows_filled(&cells(&app, width, height), accent).is_empty());
        }
    }

    /// the sizes every screen is looked at
    const LADDER: [(u16, u16); 9] = [
        (80, 24), (100, 30), (120, 34), (140, 40), (160, 44), (200, 56), (240, 60), (320, 90), (400, 110),
    ];

    #[test]
    fn nothing_is_filled_but_the_panels() {
        for (width, height) in LADDER {
            for focus in [Pane::Guilds, Pane::Channels, Pane::Messages, Pane::Members] {
                let mut app = main_app();
                app.focus = focus;
                let buffer = cells(&app, width, height);
                let at = app.regions.get();
                let info = app.theme.color(Token::Info);
                let grounds = [
                    app.theme.lit(),
                    app.theme.near(),
                    // a reaction, and a card or code
                    app.theme.wash(info, info, 0.18),
                    app.theme.wash(info, app.theme.color(Token::Faint), 0.09),
                ];
                for y in 0..height {
                    for x in 0..width {
                        let cell = &buffer[(x, y)];
                        let talk = (at.messages.x..at.messages.right()).contains(&x);
                        let name = talk && cell.fg == app.theme.paper();
                        assert!(
                            cell.bg == Color::Reset || grounds.contains(&cell.bg) || name,
                            "{width}x{height} {focus:?}: ({x}, {y}) is filled with {:?}",
                            cell.bg
                        );
                    }
                }
                // and what is not a panel is most of the screen by far
                let bare = buffer.content.iter().filter(|cell| cell.bg == Color::Reset).count();
                assert!(bare * 10 > buffer.content.len() * 6, "{width}x{height} {focus:?}: {bare}");
            }
        }
    }

    /// the words, found on the frame rather than in the table of tokens, because what is
    /// drawn with a token can be mixed with something else on the way
    #[test]
    fn every_word_on_the_screen_reads_on_the_paper_of_every_look() {
        use crate::paint::contrast;
        for look in crate::Look::ALL {
            let mut app = main_app();
            app.theme.wear(look);
            app.scenery = true;
            app.snapshot.messages[0].mentions_me = false;
            // a role somebody picked on a dark page, which is the hardest heading there is
            app.snapshot.members[0].role_color = Some((0x20, 0x30, 0x90));
            for (width, height) in LADDER {
                let buffer = cells(&app, width, height);
                for y in 0..height {
                    for x in 0..width {
                        let cell = &buffer[(x, y)];
                        let letter = cell.symbol().chars().all(char::is_alphanumeric);
                        // somebody who is out is faded on purpose, and held to less
                        if cell.bg != Color::Reset || !letter {
                            continue;
                        }
                        let ratio = contrast(cell.fg, app.theme.paper());
                        assert!(
                            ratio >= 3.0,
                            "{} {width}x{height} ({x}, {y}) {:?} is {ratio:.2}",
                            look.name(),
                            cell.symbol()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_word_on_a_wash_reads_in_every_look() {
        use crate::paint::contrast;
        for look in crate::Look::ALL {
            for (focus, popup) in [
                (Pane::Channels, None),
                (Pane::Messages, None),
                (Pane::Members, None),
                (Pane::Messages, Some(OverlayKind::Settings)),
                (Pane::Messages, Some(OverlayKind::Actions)),
            ] {
                let mut app = main_app();
                app.theme.wear(look);
                app.focus = focus;
                app.message_index = 2;
                if let Some(kind) = popup {
                    app.open_overlay(kind);
                }
                let buffer = cells(&app, 120, 40);
                let card = app.popup_area.get();
                for (at, cell) in buffer.content.iter().enumerate() {
                    let (x, y) = buffer.pos_of(at);
                    let letter = cell.symbol().chars().all(char::is_alphanumeric);
                    // the page behind a popup is quiet on purpose
                    let behind = popup.is_some() && !card.contains((x, y).into());
                    if cell.bg == Color::Reset || !letter || behind {
                        continue;
                    }
                    let ratio = contrast(cell.fg, cell.bg);
                    assert!(ratio >= 3.5, "{} {focus:?} ({x}, {y}) {:?} is {ratio:.2}", look.name(), cell.symbol());
                }
            }
        }
    }

    #[test]
    fn the_box_lights_up_only_while_letters_are_letters() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        for (width, height) in [(80u16, 24u16), (100, 30), (140, 40)] {
            for editing in [false, true] {
                app.editing = editing;
                let frame = crate::dump_frame(&app, width, height);
                assert_eq!(frame.contains("writing"), editing, "{frame}");
                let buffer = cells(&app, width, height);
                let lit = buffer.content.iter().any(|cell| cell.bg == app.theme.color(Token::Accent));
                assert_eq!(lit, editing, "{width}x{height}: the cursor is there while typing only");
            }
        }
    }

    #[test]
    fn a_message_takes_five_rows_and_a_list_takes_one_to_an_entry() {
        let mut app = main_app();
        let row = |id: &str, author: &str, body: &str, at: i64| {
            let mut row = app.snapshot.messages[1].clone();
            (row.id, row.author, row.body, row.at) = (id.into(), author.into(), body.into(), Some(at));
            row
        };
        let messages = vec![
            row("a", "agneya", "one\ntwo\nthree", 1_000),
            row("b", "aarav", "an answer", 1_010),
            row("c", "aarav", "and a second thing", 1_020),
            row("d", "agneya", "```\ncode\n```", 1_030),
            row("e", "aarav", "the end", 1_040),
        ];
        app.snapshot.messages = messages;
        app.message_index = 4;
        for (width, height) in LADDER {
            let _ = cells(&app, width, height);
            let at = app.regions.get();
            let tops: Vec<u16> = app.message_rows.borrow().iter().map(|(top, _)| *top).collect();
            // plate, three lines and one row of air; then a plate and a line; then a line
            // that follows straight on, with its air; then a plate, code and air
            let steps: Vec<u16> = tops.windows(2).map(|pair| pair[1] - pair[0]).collect();
            assert_eq!(steps, [5, 2, 2, 3], "{width}x{height}");

            // the title is one row, with a row of air under it when there is room
            let top = grid::title(at.channels.height) - 1;
            let channels: Vec<u16> =
                app.channel_rows.borrow().iter().flatten().map(|(top, _)| *top).collect();
            // every entry is the row after the one before it, with one row of air over a heading.
            // the last is a call, which owns the rows of the two people sitting in it as well
            // these are screen rows, and the panes start under the line over them
            assert_eq!(channels, [1, 2, 3, 4, 5, 7, 8 + 2].map(|row| row + top + at.channels.y), "{width}x{height}");

            // the people the same, but each of them is two rows now, since a picture is two rows
            // tall, so a heading and its air add two more
            let people: Vec<u16> =
                app.member_rows.borrow().iter().flatten().map(|(top, _)| *top).collect();
            if at.members.width > 0 {
                assert_eq!(people[0], at.members.y + 2 + top, "{width}x{height}");
                assert_eq!(people, [2, 6, 10, 14, 16, 20].map(|row| row + top + at.members.y), "{width}x{height} {people:?}");
            }
        }
    }

    /// the first row of the conversation that has anything on it
    fn first_said(app: &App, width: u16, height: u16) -> String {
        let text = pane(app, width, height, |regions| regions.messages);
        text.lines().skip(1).find(|row| !row.trim().is_empty()).unwrap_or_default().to_owned()
    }

    #[test]
    fn the_conversation_opens_on_a_whole_message_and_not_on_the_tail_of_one() {
        // this used to lock the opposite: a message cut by the top of the window kept its
        // plate and lost its first words, which read as somebody saying "it:"
        let app = main_app();
        let top = first_said(&app, 80, 24);
        assert!(top.contains("agneya 9:44 pm"), "{top}");

        // at every size, whatever the first row is, it is the start of something
        for height in 20..=44 {
            for width in [60u16, 70, 80, 90, 100, 120, 140] {
                for index in 0..4 {
                    let mut app = main_app();
                    app.message_index = index;
                    let top = first_said(&app, width, height);
                    let starts = ["agneya", "aarav", "yesterday", "today"];
                    assert!(
                        starts.iter().any(|start| top.contains(start)),
                        "{width}x{height} on message {index} opens on {top:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_message_too_tall_for_the_window_shows_its_start_and_its_end() {
        for tall in [2usize, 3] {
            let mut app = main_app();
            app.snapshot.messages[tall].body =
                (0..40).map(|line| format!("line {line} of it")).collect::<Vec<_>>().join("\n\n");
            app.snapshot.messages[tall].pending = false;
            for (width, height) in [(80u16, 24u16), (100, 30)] {
                let frame = crate::dump_frame(&app, width, height);
                let top = first_said(&app, width, height);
                assert!(top.contains("9:4"), "{frame}");
                assert!(frame.contains("line 0 of it"), "{frame}");
                assert!(frame.contains("more lines"), "{frame}");
                assert!(!frame.contains("line 20 of it"), "{frame}");
            }
            let frame = crate::dump_frame(&app, 80, 24);
            // the newest message is whole, or as much of it as can be
            assert!(
                frame.contains(if tall == 3 { "line 39 of it" } else { "sending the new" }),
                "{frame}"
            );
        }
    }

    #[test]
    fn the_window_stays_still_while_the_cursor_walks_inside_it() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        let template = app.snapshot.messages[1].clone();
        app.snapshot.messages = (0..40)
            .map(|at| {
                let mut row = template.clone();
                row.id = format!("m{at}");
                row.body = format!("number {at}.");
                row.at = Some(at * 1000);
                row
            })
            .collect();
        app.message_index = 39;
        let _ = crate::dump_frame(&app, 100, 30);
        let shown = |app: &App| {
            let frame = crate::dump_frame(app, 100, 30);
            (0..40).filter(|at| frame.contains(&format!("number {at}."))).collect::<Vec<_>>()
        };
        let at_rest = shown(&app);
        app.message_index = 38;
        assert_eq!(shown(&app), at_rest, "one step moved the whole window");
        app.message_index = at_rest[0] as usize - 1;
        let moved = shown(&app);
        assert!(moved.contains(&(at_rest[0] - 1)), "{moved:?}");
        app.message_index += 1;
        assert_eq!(shown(&app), moved);
    }

    #[test]
    fn one_channel_is_selected_and_a_heading_never_looks_like_it() {
        for (width, height) in [(80u16, 24u16), (100, 30), (140, 40)] {
            for focus in [Pane::Channels, Pane::Messages] {
                let mut app = main_app();
                app.focus = focus;
                let accent = app.theme.color(Token::Accent);
                let plane = app.theme.color(Token::Surface);
                let look = |app: &App| {
                    let buffer = cells(app, width, height);
                    let list = app.regions.get().channels;
                    (list.top()..list.bottom())
                        .map(|y| {
                            let row: String =
                                (list.left()..list.right()).map(|x| buffer[(x, y)].symbol()).collect();
                            (row, buffer[(list.x, y)].clone(), buffer[(list.x + 4, y)].clone())
                        })
                        .collect::<Vec<_>>()
                };
                // whatever is on it, one row is lit or has the edge, and it is the channel
                let rows = look(&app);
                let marked: Vec<&String> = rows
                    .iter()
                    .filter(|(_, edge, cell)| edge.fg == accent || cell.bg != plane)
                    .map(|(row, _, _)| row)
                    .collect();
                assert_eq!(marked.len(), 1, "{width}x{height} {focus:?}: {marked:?}");
                assert!(marked[0].contains("general"), "{marked:?}");
                // and a heading the keys are on is lit, but is never the filled row
                app.toggle_fold();
                app.focus = Pane::Channels;
                let rows = look(&app);
                let (_, edge, cell) =
                    rows.iter().find(|(row, _, _)| row.contains("text channels")).expect("the heading");
                assert_eq!(edge.fg, accent);
                assert_ne!(cell.bg, accent);
            }
        }
    }

    #[test]
    fn a_popup_says_the_whole_of_a_row_that_is_cut() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        let at = app.overlay.as_ref().unwrap().items.iter().position(|item| item.label == "motion");
        app.overlay.as_mut().unwrap().selected = at.expect("the motion row");
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains("lists glide and popups open"), "{frame}");
        assert!(frame.contains("\u{2501}\u{25cf} on"), "the switch is thrown: {frame}");
        // and a row that fits is not said twice
        let version = app.overlay.as_ref().unwrap().items.iter().position(|item| item.label == "version");
        app.overlay.as_mut().unwrap().selected = version.expect("the version row");
        let frame = crate::dump_frame(&app, 80, 24);
        // the line over the panes says the version too, so only the rows under it count
        let body: String = frame.lines().skip(1).collect::<Vec<_>>().join("\n");
        assert_eq!(body.matches("0.1.0").count(), 1, "{frame}");
    }

    #[test]
    fn a_long_list_of_servers_leaves_the_channels_room() {
        let mut app = main_app();
        for at in 0..40 {
            let mut row = app.snapshot.guilds[2].clone();
            row.id = format!("70{at}");
            row.name = format!("server-{at}");
            app.snapshot.guilds.push(row);
        }
        app.guild_index = app.snapshot.guilds.len() - 1;
        for focus in [Pane::Guilds, Pane::Channels] {
            app.focus = focus;
            let frame = crate::dump_frame(&app, 80, 24);
            assert!(frame.contains("server-39"), "the open server is off the screen:\n{frame}");
            assert!(app.regions.get().channels.height >= 8, "{frame}");
        }
    }

    #[test]
    fn a_list_with_nothing_in_it_says_why() {
        let mut app = main_app();
        // every list that can be empty at some point, at every size it is checked at
        let empty = [
            OverlayKind::Inbox,
            OverlayKind::Pins,
            OverlayKind::Search,
            OverlayKind::Switcher,
            OverlayKind::Accounts,
            OverlayKind::Theme,
            OverlayKind::Leader,
        ];
        for kind in empty {
            app.snapshot.inbox.clear();
            app.snapshot.pins.clear();
            app.snapshot.search_results.clear();
            app.snapshot.channels.clear();
            app.snapshot.guilds.clear();
            app.settings.accounts.clear();
            app.open_overlay(kind);
            if let Some(overlay) = &mut app.overlay {
                overlay.items.clear();
            }
            for (width, height) in [(100u16, 30u16), (140, 40), (180, 50)] {
                let frame = crate::dump_frame(&app, width, height);
                if kind == OverlayKind::Inbox && width == 100 {
                    println!("{frame}");
                }
                // the sentence wraps inside a narrow box, so the first two words are
                // what can be looked for on one line
                let said = empty_line(kind, app.search_scope);
                let fragment: Vec<&str> = said.split_whitespace().take(2).collect();
                let fragment = fragment.join(" ");
                assert!(
                    frame.contains(&fragment),
                    "{kind:?} at {width}x{height} should say {said:?}:\n{frame}"
                );
            }
        }
    }

    #[test]
    fn a_wider_channel_list_pushes_the_conversation_to_the_right() {
        let app = main_app();
        let starts = |set: u16| {
            app.channel_width.set(set);
            let frame = crate::dump_frame(&app, 100, 30);
            let at = app.regions.get().messages;
            assert_eq!(at.right(), 100, "the conversation still ends at the edge\n{frame}");
            at.x
        };
        assert!(starts(40) > starts(12), "a wider list should take more of the screen");
    }

    #[test]
    fn a_narrow_command_list_never_shows_half_a_group_name() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Palette);
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains("ctrl+p"), "{frame}");
        assert!(!frame.contains("compo\u{2026}") && !frame.contains("chann\u{2026}"), "{frame}");
    }

    #[test]
    fn the_header_the_words_and_the_box_are_one_column_against_the_people() {
        let app = main_app();
        for (width, height) in LADDER {
            let buffer = cells(&app, width, height);
            let at = app.regions.get();
            // the four panes touch, and between them they are the whole window
            assert_eq!(at.rail.right(), at.channels.x);
            assert_eq!(at.channels.right(), at.messages.x);
            assert_eq!(at.messages.right(), at.members.x);
            assert_eq!(at.members.right(), width);
            let row = |y: u16| -> String {
                (at.messages.x..at.messages.right()).map(|x| buffer[(x, y)].symbol()).collect()
            };
            // the tiles start where the box's words do, then the name, and its clock beside it
            let clocks: Vec<String> =
                (0..height).map(&row).filter(|row| row.contains("9:4")).collect();
            assert!(!clocks.is_empty(), "{width}x{height}");
            for row in clocks {
                let said: String = row.chars().skip(2).collect();
                let beside = [" A  agneya  9:4", " A  aarav  9:4", "agneya 9:4", "aarav 9:4"].iter().any(|head| said.starts_with(head));
                assert!(beside, "{width}x{height}: {row:?}");
            }
            // the box is as wide as the pane, edge to edge
            let rim = row(height - 4);
            assert!(rim.starts_with('\u{256d}') && rim.ends_with('\u{256e}'), "{width}x{height}: {rim:?}");
            // and a line runs all the way down between one pane and the next
            for x in [at.channels.right() - 1, at.members.x] {
                assert!(x >= width || (1..at.channels.bottom()).all(|y| buffer[(x, y)].symbol() == "\u{2502}"));
            }
        }
    }

    #[test]
    fn the_people_in_the_call_sit_under_their_channel() {
        let mut app = main_app();
        app.voice = Some("c6".to_owned());
        app.voice_members = vec![
            crate::app::VoiceRow {
                speaking: true,
                ..crate::app::VoiceRow::new("1".into(), "aarav".into(), false, false)
            },
            crate::app::VoiceRow {
                gain: 60,
                ..crate::app::VoiceRow::new("2".into(), "sam".into(), true, false)
            },
        ];
        // every size the interface is checked at, so the rows cannot be right at one
        // width and wrong at another
        for (width, height) in [(100u16, 30u16), (140, 40), (180, 50)] {
            let frame = crate::dump_frame(&app, width, height);
            println!("{width}x{height}\n{frame}");
            assert!(frame.contains("aarav"), "{width}x{height}\n{frame}");
            assert!(frame.contains("sam muted"), "{width}x{height}\n{frame}");
            assert!(frame.contains("60%"), "{width}x{height}\n{frame}");
            // the person talking has a filled dot, the quiet one a hollow dot
            assert!(frame.contains("\u{25cf} aarav"), "{width}x{height}\n{frame}");
            assert!(frame.contains("\u{25cb} sam"), "{width}x{height}\n{frame}");
        }
        let frame = crate::dump_frame(&app, 100, 30);
        // they sit below the channel they are in, never above it
        let lounge = frame.lines().position(|line| line.contains("lounge")).expect("the channel");
        // sam appears only in the sidebar, so his row is the one to measure
        let member = frame.lines().position(|line| line.contains("sam muted")).expect("the member");
        assert!(member > lounge, "{frame}");
        // and the filter the microphone runs is said out loud under them, because it
        // is the one part of a call with no sound of its own
        assert!(frame.contains("f filter on"), "{frame}");
        // the camera is the other thing nobody can check by listening, so it says when
        // it is on and says nothing when it is not
        assert!(!frame.contains("camera on"), "{frame}");
        let mut on = main_app();
        on.voice = Some("c6".to_owned());
        on.camera = true;
        let frame = crate::dump_frame(&on, 100, 30);
        assert!(frame.contains("camera on"), "{frame}");
    }

    #[test]
    fn the_status_line_says_where_the_join_has_got_to() {
        let mut app = main_app();
        app.voice = Some("c6".to_owned());
        app.voice_state = "voice: handshaking".to_owned();
        let frame = crate::dump_frame(&app, 140, 40);
        assert!(frame.contains("handshaking"), "{frame}");

        // the "voice:" prefix is the state machine's own words, not the reader's
        assert!(!frame.contains("voice: handshaking"), "{frame}");

        // out of a call there is nothing to say, so the line stays as it was
        app.voice = None;
        let frame = crate::dump_frame(&app, 140, 40);
        assert!(!frame.contains("handshaking"), "{frame}");
    }

    #[test]
    fn a_slow_channel_says_so_above_the_box() {
        let mut app = main_app();
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category && !row.is_voice)
            .expect("a text channel");
        app.snapshot.channels[app.channel_index].slow_mode = 30;
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("slow mode: one message every 30s"),
            "the box does not say the channel is slow:\n{frame}"
        );

        // and with a message just sent, it counts the wait down
        let channel = app.selected_channel().expect("a channel").id.clone();
        app.last_sent.insert(channel.clone(), std::time::Instant::now());
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("slow mode: 30s left") || frame.contains("slow mode: 29s left"),
            "the wait is not counted:\n{frame}");

        // a hold that came from discord's own rate limit counts down even where the
        // channel has no slow mode of its own, and it is named for what it is rather
        // than called a slow mode the channel does not have
        app.snapshot.channels[app.channel_index].slow_mode = 0;
        app.last_sent.clear();
        app.hold_channel(&channel, 5);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("discord is holding this channel for 5s")
                || frame.contains("discord is holding this channel for 4s"),
            "a rate limit hold is not shown:\n{frame}"
        );
    }

    #[test]
    fn a_wide_screen_names_the_keys_people_reach_for() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        let wide = crate::dump_frame(&app, 140, 40);
        assert!(wide.contains(" open"), "the wide hint does not name open:\n{wide}");
        assert!(wide.contains(" reply"), "{wide}");
        assert!(wide.contains(" react"), "{wide}");

        // and a narrow one gives up the keys nobody has to be told, and still says what can
        // be done to the message the cursor is on
        let narrow = crate::dump_frame(&app, 100, 30);
        assert!(narrow.contains("i type  R reply  r react  enter more"), "{narrow}");
    }

    #[test]
    fn the_bottom_line_says_how_the_connection_is_and_never_a_number() {
        let mut app = main_app();
        app.snapshot.latency_ms = Some(38);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("38ms"), "the bottom line is no place for a number nobody asked for:\n{frame}");

        // the number was a measurement of a socket that is not there any more
        app.snapshot.connection = Connection::Reconnecting { resumable: true };
        app.reconnecting_since =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(42));
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("38ms"), "a stale number is left off:\n{frame}");
        assert!(frame.contains("reconnecting for 42s"), "{frame}");

        app.snapshot.connection = Connection::Offline {
            reason: "the token expired".to_owned(),
        };
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("38ms"), "{frame}");
    }

    #[test]
    fn a_call_that_cannot_carry_sound_says_so() {
        let mut app = main_app();
        app.voice = Some("700".to_owned());
        app.voice_state = "voice: connected, 2 in the call".to_owned();
        app.mic_open = true;
        // the build that carries sound says what the microphone is doing
        app.voice_sound = true;
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("mic open"), "{frame}");
        assert!(!frame.contains("no sound"), "{frame}");

        // and one that cannot says that instead of claiming a microphone it cannot use
        app.voice_sound = false;
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("no sound in this build"), "{frame}");
        assert!(!frame.contains("mic open"), "{frame}");
    }

    #[test]
    fn the_member_list_says_its_dots_are_old() {
        let mut app = main_app();
        app.snapshot.connection = Connection::Reconnecting { resumable: true };
        let frame = crate::dump_frame(&app, 140, 40);
        assert!(frame.contains("presence is old"), "{frame}");

        // the same list pulled in to fourteen columns has shorter words rather than ones
        // cut off in the middle
        app.member_width.set(14);
        app.snapshot.connection = Connection::Offline {
            reason: "the token expired".to_owned(),
        };
        let frame = crate::dump_frame(&app, 120, 30);
        assert!(frame.contains("dots are old"), "{frame}");
        assert!(!frame.contains("presence is o"), "cut in half:\n{frame}");

        // and a ready one says nothing, with the first member back on the top row
        app.snapshot.connection = Connection::Ready;
        let frame = crate::dump_frame(&app, 120, 30);
        assert!(!frame.contains("dots are old"), "{frame}");
        assert!(!frame.contains("presence is old"), "{frame}");
    }

    #[test]
    fn the_list_says_whether_it_is_behind() {
        let mut app = main_app();
        app.snapshot.connection = Connection::Reconnecting { resumable: true };
        app.reconnecting_since =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(42));
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("reconnecting for 42s - the list may be behind"),
            "{frame}"
        );

        // a reconnect that cannot resume says the messages in the gap will not turn up
        app.snapshot.connection = Connection::Reconnecting { resumable: false };
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("some will not arrive"), "{frame}");

        // and offline says the list will not move at all
        app.snapshot.connection = Connection::Offline {
            reason: "the token expired".to_owned(),
        };
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("offline - nothing new will arrive"), "{frame}");

        // a ready connection has no such line, and the top row is a message again
        app.snapshot.connection = Connection::Ready;
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("nothing new will arrive"), "{frame}");
        assert!(!frame.contains("the list may be behind"), "{frame}");
    }

    #[test]
    fn the_status_line_says_how_long_the_reconnect_has_been_going() {
        let mut app = main_app();
        app.snapshot.connection = Connection::Reconnecting { resumable: true };
        // a blip gets no number, since a two second hiccup with a count on it reads
        // like something that needs watching
        app.reconnecting_since = Some(std::time::Instant::now());
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("reconnecting"), "{frame}");
        assert!(!frame.contains("reconnecting for"), "{frame}");

        // an outage counts, because that is the thing a person wants to know
        app.reconnecting_since =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(42));
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("reconnecting for 42s"), "{frame}");
        assert!(!frame.contains("missed"), "{frame}");

        // and one that cannot resume says what that means, since the difference between
        // a blip and a gap is exactly this flag
        app.snapshot.connection = Connection::Reconnecting { resumable: false };
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("some events were missed"), "{frame}");

        // the backend's own reason for stopping is on the line, not just the word
        app.snapshot.connection = Connection::Offline {
            reason: "the token expired".to_owned(),
        };
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("offline: the token expired"), "{frame}");
    }

    #[test]
    fn the_channel_list_names_the_way_in_and_the_call_on_a_wide_screen() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        let wide = crate::dump_frame(&app, 140, 40);
        assert!(wide.contains("enter write here") && wide.contains("  f2"), "{wide}");
        // a narrow screen keeps the short hint, since the long one would be cut off
        // before the keys that matter
        let narrow = crate::dump_frame(&app, 100, 30);
        assert!(narrow.contains("enter write here") && narrow.contains("? keys"), "{narrow}");
        assert!(!narrow.contains(" join voice"), "{narrow}");
    }

    #[test]
    fn the_rail_says_how_many_dms_are_waiting() {
        let mut app = main_app();
        app.focus = Pane::Guilds;
        app.snapshot.guilds[0].unread = 2;
        let rail = |app: &App| pane(app, 100, 30, |regions| regions.rail);
        let row = row_with(&rail(&app), "dms");
        assert!(row.contains("dms 2"), "the count is not beside the name: {row:?}");

        // and a server keeps the quiet colour rather than a number, because a count of
        // unread channels in a server is noise
        app.snapshot.guilds[0].unread = 0;
        app.snapshot.guilds[1].unread = 4;
        // the name is fitted to the rail, so the row is found by its first word
        let row = row_with(&rail(&app), "hack");
        assert!(!row.is_empty() && !row.contains('4'), "a server row grew a number: {row:?}");

        // and with the keys elsewhere the names stay names, fitted with an ellipsis:
        // "hc" is not a server anybody recognises, and the count keeps its place
        app.focus = Pane::Channels;
        app.snapshot.guilds[0].unread = 2;
        // after the edge that says it is the one that is open
        assert_eq!(row_with(&rail(&app), "dms").trim_start_matches(['\u{258c}', ' ']), "dms 2");
        assert!(
            row_with(&rail(&app), "hack").starts_with("hack"),
            "a server name is fitted, not cut to two letters"
        );
    }

    #[test]
    fn the_rail_says_when_a_dm_is_waiting() {
        let mut app = main_app();
        // the adapter counts the unread dms into this row; the rail has to draw it
        app.snapshot.guilds[0].unread = 2;
        let frame = crate::dump_frame(&app, 100, 30);
        let rail: Vec<&str> = frame.lines().filter(|line| line.contains(" dm")).collect();
        assert!(
            rail.iter().any(|line| line.contains('2')),
            "the dm row does not show its count:\n{frame}"
        );
    }

    #[test]
    fn a_narrow_screen_still_shows_the_call_it_is_in() {
        let mut app = main_app();
        app.voice = Some("c6".to_owned());
        app.voice_members =
            vec![crate::app::VoiceRow::new("1".into(), "aarav".into(), false, false)];
        let narrow = crate::dump_frame(&app, 60, 24);
        assert!(narrow.contains("lounge"), "{narrow}");
        assert!(narrow.contains("mic open"), "{narrow}");
        assert!(narrow.contains("m mute"), "{narrow}");
        assert!(narrow.contains("v leave"), "{narrow}");

        // a wide screen has the channel list to say this, so it is not said twice
        let wide = crate::dump_frame(&app, 120, 30);
        assert!(!wide.contains("m mute  v leave"), "{wide}");
    }

    #[test]
    fn a_message_with_more_pictures_than_are_drawn_says_so() {
        let mut app = main_app();
        app.snapshot.messages[1].medias = (0..6).map(|at| format!("mock/{at}.png")).collect();
        // one row taller than the usual dump: the line over the panes takes one, and this is
        // about what a message says about its pictures, not about what fits
        let frame = crate::dump_frame(&app, 100, 31);
        assert!(frame.contains("and 2 more pictures, o opens the message"), "{frame}");

        // four or fewer says nothing, because nothing is missing
        app.snapshot.messages[1].medias = (0..4).map(|at| format!("mock/{at}.png")).collect();
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("more pictures"), "{frame}");
    }

    #[test]
    fn every_file_on_a_message_is_named() {
        let mut app = main_app();
        app.snapshot.messages[1].attachments =
            vec!["first.png (1.4 MB)".to_owned(), "second.zip (812 KB)".to_owned()];
        let frame = crate::dump_frame(&app, 100, 34);
        assert!(frame.contains("first.png (1.4 MB)"), "{frame}");
        assert!(frame.contains("second.zip (812 KB)"), "{frame}");
        // one line each, in the order they were sent
        let first = frame.lines().position(|line| line.contains("first.png")).expect("first");
        let second = frame.lines().position(|line| line.contains("second.zip")).expect("second");
        assert!(first < second, "{frame}");
    }

    #[test]
    fn a_grouped_message_says_when_it_was_said_while_the_cursor_is_on_it() {
        let mut app = main_app();
        let mut first = app.snapshot.messages[1].clone();
        first.id = "m8".into();
        first.body = "the backup job was failing".into();
        first.at = Some(1_000);
        let mut second = app.snapshot.messages[1].clone();
        second.id = "m9".into();
        second.body = "and it ran again last night".into();
        second.time = "9:43 pm".into();
        second.at = Some(1_180);
        app.snapshot.messages = vec![first, second];
        app.message_index = 1;

        let frame = crate::dump_frame(&app, 100, 30);
        // neither the name nor the time is repeated while the keys are somewhere else
        assert!(!frame.contains("9:43 pm"), "{frame}");
        app.focus = Pane::Messages;
        let frame = crate::dump_frame(&app, 100, 30);
        // and the time is on the line the message starts on once the cursor is there
        let line = frame
            .lines()
            .find(|line| line.contains("and it ran again last night"))
            .expect("the grouped message");
        assert!(line.contains("9:43 pm"), "the clock should be on the line: {line}");
        assert!(
            line.find("9:43 pm") > line.find("and it ran"),
            "the clock is at the end: {line}"
        );
        assert!(!line.contains("aarav"), "and the name is still not repeated: {line}");
    }

    /// the row under the title and its air: where the conversation area starts
    const FIRST: u16 = 2;

    #[test]
    fn a_short_conversation_starts_on_the_first_row_and_the_rest_is_empty_under_it() {
        for (width, height) in [(200u16, 56u16), (240, 60), (320, 90), (400, 110)] {
            let mut app = main_app();
            let at_rest = pane(&app, width, height, |regions| regions.messages);
            let first = at_rest.lines().nth(usize::from(FIRST)).unwrap_or_default();
            assert!(first.contains("yesterday"), "{width}x{height} opens on {first:?}");
            // the plate goes straight under the rule, and nothing moves as the cursor walks
            let rows = app.message_rows.borrow().clone();
            assert_eq!(rows[0].0, FIRST + 1 + app.regions.get().messages.y, "{width}x{height}");
            assert!(rows.windows(2).all(|pair| pair[1].0 > pair[0].1), "{width}x{height}: {rows:?}");
            app.focus = Pane::Messages;
            for index in 0..rows.len() {
                app.message_index = index;
                let _ = cells(&app, width, height);
                assert_eq!(*app.message_rows.borrow(), rows, "{width}x{height} on {index}");
            }

            // with the clocks gone there is no day to say, so the first plate is the first row
            for message in &mut app.snapshot.messages {
                message.at = None;
            }
            let _ = cells(&app, width, height);
            assert_eq!(app.message_rows.borrow()[0].0, FIRST + app.regions.get().messages.y, "{width}x{height}");

            // and the line over what is new goes between two messages without moving the first
            let channel = app.snapshot.channels.iter().position(|row| !row.is_category && !row.is_voice);
            app.channel_index = channel.expect("a text channel");
            let channel = app.reading_channel().expect("a channel is being read");
            app.read_marks.insert(channel, app.snapshot.messages[0].id.clone());
            let ruled = pane(&app, width, height, |regions| regions.messages);
            let rule = ruled.lines().position(|row| row.contains("new since")).expect("the rule");
            let rows = app.message_rows.borrow().clone();
            let down = app.regions.get().messages.y;
            assert_eq!((rows[0].0, rows[1].0), (FIRST + down, rule as u16 + 1 + down), "{width}x{height}");
        }
    }

    #[test]
    fn a_long_conversation_keeps_the_newest_message_at_the_bottom() {
        let mut app = main_app();
        let template = app.snapshot.messages[1].clone();
        let day = 86_400;
        app.now = 1_800_000_000;
        app.snapshot.typing.clear();
        let now = app.now;
        let said = |count: i64| -> Vec<crate::app::MessageRow> {
            (0..count)
                .map(|at| {
                    let mut row = template.clone();
                    (row.id, row.body) = (format!("m{at}"), format!("number {at}."));
                    // the last two are today, and everything before them is yesterday
                    row.at = Some(if at + 2 < count { now - day + at * 1000 % 9_000 } else { now });
                    row
                })
                .collect()
        };
        for (width, height) in LADDER {
            // one message at a time, over the edge between a short history and a long one
            let mut before: Option<(u16, u16)> = None;
            let mut filled = false;
            for count in 2..=i64::from(height) {
                app.snapshot.messages = said(count);
                app.message_index = count as usize - 1;
                let text = pane(&app, width, height, |regions| regions.messages);
                let newest = *app.message_rows.borrow().last().expect("a message");
                assert!(text.contains(&format!("number {}.", count - 1)), "{width}x{height}");
                assert_eq!(text.matches("today").count(), 1, "{width}x{height} with {count}");
                // the newest only ever moves down, until the pane is full, and then it stays
                if let Some(before) = before {
                    assert!(newest.1 >= before.1, "{width}x{height} with {count}: {newest:?}");
                    filled |= newest == before;
                }
                before = Some(newest);
            }
            assert!(filled, "{width}x{height} never filled");
            // full, there is nothing between the newest message and the row people type on
            let area = app.regions.get().messages;
            // the box is at the foot of the pane, and a pane shorter than the box is a
            // terminal too short to have one rather than a subtraction to trust
            let box_top =
                area.bottom().saturating_sub(super::write::height(&app, super::Column::of(area.width)));
            assert_eq!(before.expect("a message").1 + 2, box_top, "{width}x{height}");
        }
    }

    #[test]
    fn a_divider_says_where_the_new_messages_start() {
        let mut app = main_app();
        // the cursor starts on a category, which is not a channel with messages
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category && !row.is_voice)
            .expect("a text channel");
        let channel = app.reading_channel().expect("a channel is being read");
        // reading got as far as the second message last time
        app.read_marks.insert(channel, app.snapshot.messages[1].id.clone());
        let frame = crate::dump_frame(&app, 100, 30);
        assert_eq!(
            frame.matches("new since you were last here").count(),
            1,
            "one divider, drawn once\n{frame}"
        );
        // and it sits above the newest message rather than at the top
        // it says how many arrived and who said the newest of them, because "three
        // things from agneya" is a different reason to read up than "something new"
        assert!(frame.contains("2 new since you were last here"), "{frame}");
        assert!(frame.contains("aarav last"), "the newest author is named:\n{frame}");
        let divider = frame.lines().position(|line| line.contains("new since")).expect("the divider");
        let newest = frame
            .lines()
            .position(|line| line.contains("sending the new build"))
            .expect("the newest message");
        assert!(divider < newest, "the divider should come before what is new\n{frame}");
    }

    #[test]
    fn a_channel_with_nothing_new_has_no_divider() {
        let mut app = main_app();
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category && !row.is_voice)
            .expect("a text channel");
        let channel = app.reading_channel().expect("a channel is being read");
        app.read_marks.insert(channel, app.snapshot.messages.last().expect("messages").id.clone());
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("new since"), "{frame}");

        // and nothing at all for a channel never visited
        app.read_marks.clear();
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("new since"), "{frame}");
    }

    #[test]
    fn two_messages_from_one_person_a_moment_apart_share_one_name() {
        let mut app = main_app();
        // two messages from the same person, three minutes apart
        let mut first = app.snapshot.messages[1].clone();
        first.id = "m8".into();
        first.body = "the backup job was failing".into();
        first.at = Some(1_000);
        let mut second = app.snapshot.messages[1].clone();
        second.id = "m9".into();
        second.body = "and it ran again last night".into();
        second.at = Some(1_180);
        app.snapshot.messages = vec![first, second];
        app.message_index = 1;

        let frame = crate::dump_frame(&app, 100, 30);
        let once = frame.matches("aarav").count();
        assert!(frame.contains("and it ran again last night"), "{frame}");
        assert!(frame.contains("the backup job was failing"), "{frame}");

        // seven minutes is still one breath, and a reply is part of it
        app.snapshot.messages[1].at = Some(1_000 + 420);
        app.snapshot.messages[1].reply_to = Some(("m8".into(), "aarav".into()));
        let frame = crate::dump_frame(&app, 100, 30);
        assert_eq!(frame.matches("aarav  9:4").count(), 1, "{frame}");
        app.snapshot.messages[1].reply_to = None;

        // the same two, any longer apart, are two messages again
        app.snapshot.messages[1].at = Some(1_000 + 421);
        let frame = crate::dump_frame(&app, 100, 30);
        assert_eq!(
            frame.matches("aarav").count(),
            once + 1,
            "a name belongs on the first message of a group only\n{frame}"
        );
    }

    #[test]
    fn a_narrow_screen_shows_the_member_list_when_the_cursor_is_in_it() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        let frame = crate::dump_frame(&app, 100, 30);
        assert_eq!(
            app.regions.get().members.width,
            0,
            "a hundred columns is not enough for three panes\n{frame}"
        );

        // the cursor can still walk into it, and then it is there
        app.focus = Pane::Members;
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(app.regions.get().members.width >= 14, "the member list should appear\n{frame}");
        assert!(frame.contains("orry"), "and say who is in the channel\n{frame}");
    }

    #[test]
    fn a_voice_channel_you_are_not_in_says_who_is_sitting_in_it() {
        let app = main_app();
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("lounge"), "{frame}");
        // the room rows are indented under the channel, so the name is found there and
        // not in a message body that happens to say the same thing
        assert!(
            frame.contains("\u{2502}    orry"),
            "the room does not say who is sitting in it:\n{frame}"
        );
        assert!(frame.contains("someone muted"), "a muted person is not marked:\n{frame}");

        // and when you are in that call, the call's own list is what draws, so the same
        // people are not listed twice
        let mut app = main_app();
        app.voice = Some("c6".into());
        app.voice_members =
            vec![crate::app::VoiceRow::new("1".into(), "agneya".into(), false, false)];
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("     orry"), "the room is drawn twice:\n{frame}");
        assert!(frame.contains("agneya"), "{frame}");
    }

    #[test]
    fn nobody_is_listed_when_he_is_not_in_a_call() {
        let app = main_app();
        let frame = crate::dump_frame(&app, 100, 30);
        // the call's own rows are what a call adds under the channel: the filter and the
        // camera. somebody sitting in a voice channel you are not in is a different row
        // and is drawn either way
        assert!(!frame.contains("filter on"), "{frame}");
        assert!(!frame.contains("camera on"), "{frame}");
    }


    #[test]
    fn wrapping_breaks_on_words_and_keeps_every_word() {
        let lines = wrap("the quick brown fox jumps over the lazy dog", 12);
        assert!(lines.iter().all(|line| line.len() <= 12), "{lines:?}");
        assert_eq!(lines.join(" "), "the quick brown fox jumps over the lazy dog");
    }

    #[test]
    fn a_forum_with_nothing_open_shows_its_posts_as_tiles() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.snapshot.messages.clear();
        for (width, height) in [(100u16, 30u16), (140, 40), (180, 50)] {
            let frame = crate::dump_frame(&app, width, height);
            assert!(
                frame.contains("\u{2261} showcase  2 posts"),
                "{width}x{height} says how many posts there are:\n{frame}"
            );
            // the first post's title is in the sidebar row and again in its tile
            assert!(
                frame.matches("my fan").count() >= 2,
                "{width}x{height} draws the title in a tile as well:\n{frame}"
            );
            assert!(
                frame.contains("help"),
                "{width}x{height} keeps the tags:\n{frame}"
            );
        }
    }

    #[test]
    fn a_post_with_no_picture_shows_what_it_said() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.snapshot.messages.clear();
        let post = app.snapshot.posts[1].id.clone();
        app.post_previews.insert(
            post.clone(),
            crate::app::PostPreview {
                message: "m9".to_owned(),
                url: None,
                path: None,
                filename: None,
                text: "i have a **keychron k2** and it is fine, the switches are the thing"
                    .to_owned(),
            },
        );
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("keychron"), "a text post shows its words:\n{frame}");
        // the markers are the conversation's business, not the tile's
        assert!(!frame.contains("**"), "the tile drew the asterisks:\n{frame}");

        // a long post fills the tile but not the tag row: the tag is how the post is
        // found again, so it keeps its row
        app.snapshot.posts[1].tags = vec!["help".to_owned()];
        app.post_previews.insert(
            post,
            crate::app::PostPreview {
                message: "m9".to_owned(),
                url: None,
                path: None,
                filename: None,
                text: "i have a keychron k2 and it is fine ".repeat(40),
            },
        );
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("help"), "the tag row was eaten by the text:\n{frame}");
    }

    #[test]
    fn a_post_tile_says_what_its_picture_is_doing() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.snapshot.messages.clear();
        let post = app.snapshot.posts[0].id.clone();
        app.post_previews.insert(
            post.clone(),
            crate::app::PostPreview {
                message: "m9".to_owned(),
                url: Some("https://cdn.discordapp.com/x.png".to_owned()),
                path: None,
                filename: Some("x.png".to_owned()),
                text: "which keyboard should i buy".to_owned(),
            },
        );
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("loading the picture"),
            "a tile whose picture is on its way says so:\n{frame}"
        );
        // and one that cannot be drawn leaves a word rather than a gap
        app.post_previews.insert(
            post,
            crate::app::PostPreview {
                message: "m9".to_owned(),
                url: None,
                path: Some("no/such/file.png".to_owned()),
                filename: None,
                text: String::new(),
            },
        );
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("[picture]"), "{frame}");
    }

    #[test]
    fn a_forum_names_the_keys_that_belong_to_it() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.snapshot.messages.clear();
        app.focus = crate::app::Pane::Channels;
        let frame = crate::dump_frame(&app, 120, 30);
        assert!(
            frame.contains("j/k pick a post"),
            "the status line talks about posts, not channels:\n{frame}"
        );
        assert!(frame.contains("new post"), "{frame}");
        // and the tile side says where the keys are
        app.focus = crate::app::Pane::Messages;
        let frame = crate::dump_frame(&app, 120, 30);
        assert!(
            frame.contains("h goes to the list of posts"),
            "{frame}"
        );
    }

    #[test]
    fn the_post_grid_scrolls_to_keep_the_selected_tile_on_screen() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.snapshot.messages.clear();
        app.snapshot.posts = (0..30)
            .map(|index| crate::app::PostRow {
                id: format!("t{index}"),
                title: format!("post number {index}"),
                tags: Vec::new(),
            })
            .collect();
        app.post_index = 29;
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("post number 29"),
            "the selected post is drawn even at the end of the list:\n{frame}"
        );
        assert!(
            !frame.contains("post number 0"),
            "and the first row has scrolled away:\n{frame}"
        );
    }

    #[test]
    fn two_pictures_sit_side_by_side_on_the_same_rows() {
        let theme = crate::Theme::default();
        let picture = |shade: u8| crate::media::Rendered {
            rows: vec![
                vec![
                    (
                        ratatui::style::Color::Rgb(shade, 0, 0),
                        ratatui::style::Color::Rgb(shade, 0, 0),
                    );
                    4
                ];
                2
            ],
            width: 4,
            height: 2,
        };
        let names = vec!["one.png".to_owned(), "two.png".to_owned()];
        let lines = picture_rows(&[Some(picture(10)), Some(picture(20))], &[], &names, 8, &theme);
        assert_eq!(lines.len(), 2, "both pictures are two rows tall");
        let text: String = lines[0].spans.iter().map(|span| span.content.to_string()).collect();
        assert_eq!(
            text.trim().chars().count(),
            9,
            "four blocks, a gap, four blocks: {text:?}"
        );
    }

    #[test]
    fn a_picture_that_is_not_drawn_yet_keeps_its_column() {
        let theme = crate::Theme::default();
        let ready = crate::media::Rendered {
            rows: vec![vec![(ratatui::style::Color::Rgb(1, 2, 3), ratatui::style::Color::Rgb(1, 2, 3)); 4]; 2],
            width: 4,
            height: 2,
        };
        let names = vec!["one.png".to_owned(), "two.png".to_owned()];
        let lines = picture_rows(&[Some(ready), None], &[], &names, 12, &theme);
        let text: String = lines[0].spans.iter().map(|span| span.content.to_string()).collect();
        assert!(text.contains("[two.png]"), "the empty one says which: {text:?}");
        // and the drawn one is still its own four cells wide
        assert!(text.trim_start().chars().take(4).all(|ch| ch == '\u{2580}'), "{text:?}");
    }

    #[test]
    fn the_box_scrolls_to_keep_the_cursor_inside_it() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        app.editing = true;
        let mut draft = String::new();
        for line in 1..=14 {
            draft.push_str(&format!("line {line}\n"));
        }
        draft.push_str("the last line");
        app.composer = draft;
        app.composer_at = None;
        // the box holds ten rows, so a draft of fifteen shows the end of it, where the
        // cursor is, rather than the beginning with the cursor below the box
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("the last line"), "the cursor's line is not shown:\n{frame}");
        assert!(frame.contains("line 14"), "{frame}");
        assert!(!frame.contains("line 5"), "the box did not scroll:\n{frame}");

        // and walking the cursor back up brings the top of the draft back
        let at = app.composer.find("line 5").expect("line five") + 6;
        app.composer_at = Some(app.composer[..at].chars().count());
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("line 5"), "{frame}");
        assert!(frame.contains("line 2"), "{frame}");
        assert!(!frame.contains("line 14"), "the box did not scroll up:\n{frame}");
        assert!(!frame.contains("the last line"), "the box did not scroll up:\n{frame}");
    }

    #[test]
    fn a_line_of_the_draft_wraps_at_a_space_and_keeps_every_space() {
        // prose breaks between words
        let rows = draft_rows("the quick brown fox jumps over the lazy dog", 12);
        assert!(rows.iter().all(|row| cell_width(row) <= 12), "{rows:?}");
        assert_eq!(rows.join(""), "the quick brown fox jumps over the lazy dog");
        // a word too long for a row is broken rather than pushing the box sideways
        let rows = draft_rows("supercalifragilisticexpialidocious", 8);
        assert!(rows.len() > 1, "{rows:?}");
        assert!(rows.iter().all(|row| cell_width(row) <= 8), "{rows:?}");
        // a run of spaces is kept, because what is typed is what is sent
        let rows = draft_rows("a  b", 40);
        assert_eq!(rows, vec!["a  b".to_owned()]);
        // and an empty line is still a row
        assert_eq!(draft_rows("", 10), vec![String::new()]);
    }

    #[test]
    fn the_drawn_box_keeps_every_letter_wherever_the_cursor_is() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        app.composer = "on it".to_owned();
        for at in 0..=app.composer.chars().count() {
            app.set_composer_cursor(at);
            let frame = crate::dump_frame(&app, 100, 30);
            assert!(
                frame.contains("on it"),
                "the whole line reads at cursor {at}:\n{frame}"
            );
        }
        // and a cursor at the very end still has a cell to sit in
        app.set_composer_cursor(5);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("on it"), "{frame}");
    }

    /// what one pane says: the frame cut down to its columns, with the run of spaces
    /// between a name and the count at the far edge of its row closed up to one
    fn pane(app: &App, width: u16, height: u16, of: fn(crate::app::Regions) -> Rect) -> String {
        let frame = crate::dump_frame(app, width, height);
        let area = of(app.regions.get());
        frame
            .lines()
            .skip(area.y as usize)
            .take(area.height as usize)
            .map(|line| {
                let row: String =
                    line.chars().skip(area.x as usize).take(area.width as usize).collect();
                // the line down the side of a list is not part of what the row says
                let row = row.trim_end_matches(['\u{2502}', '\u{2502}', '\u{252c}']);
                row.split_whitespace().collect::<Vec<_>>().join(" ") + "\n"
            })
            .collect()
    }

    fn sidebar(app: &App) -> String {
        pane(app, 100, 30, |regions| regions.channels)
    }

    fn row_with(text: &str, needle: &str) -> String {
        text.lines().find(|line| line.contains(needle)).unwrap_or_default().to_owned()
    }

    fn main_app() -> crate::app::App {
        let mut app = crate::app::App::new(crate::Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.enter_main();
        app
    }

    #[test]
    fn the_composer_says_when_it_is_editing() {
        let mut app = main_app();
        app.snapshot.me = "aarav".into();
        app.start_edit("42".into(), "old words".into());
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("editing this message"), "the banner is missing");
        assert!(frame.contains("old words"), "the body being edited is missing");
        assert_eq!(frame.lines().count(), 30, "the frame is the size asked for");
    }

    #[test]
    fn the_composer_says_when_it_is_replying() {
        let mut app = main_app();
        app.reply_to = Some(("42".into(), "agneya".into()));
        app.composer = "on it".into();
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("replying to agneya"), "the reply banner is missing");
        assert!(frame.contains("on it"));
    }

    #[test]
    fn the_member_list_says_when_it_is_showing_only_some_of_the_server() {
        let mut app = main_app();
        let frame = crate::dump_frame(&app, 140, 40);
        let left = app.snapshot.member_count as usize - app.snapshot.members.len();
        assert!(left > 0, "the mock server is bigger than its page of people");
        // the count comes first and the key follows in brackets: the other way round
        // read like a typo, which is what the frames showed at 140 columns
        assert!(
            frame.contains(&format!("{left} more (n)")),
            "the list looks complete when it is not:\n{frame}"
        );
        // and in words once the pane is wide enough for them
        let frame = crate::dump_frame(&app, 200, 56);
        assert!(frame.contains(&format!("{left} more, n loads them")), "{frame}");
        // when everybody is there, the row goes
        app.snapshot.member_count = app.snapshot.members.len() as u32;
        let frame = crate::dump_frame(&app, 140, 40);
        assert!(!frame.contains("loads them"), "{frame}");
    }

    #[test]
    fn the_member_list_says_which_role_each_person_is_under() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Members;
        let frame = crate::dump_frame(&app, 140, 40);
        // the highest role decides the heading, and the server's own order decides which
        // heading comes first
        assert!(frame.contains("owner 1"), "no heading for the highest role:\n{frame}");
        assert!(frame.contains("maintainer 1"), "{frame}");
        assert!(frame.contains("bot 1"), "{frame}");
        assert!(frame.contains("online 2"), "no heading for the people with no role:\n{frame}");
        assert!(frame.contains("offline 1"), "no heading for the people who are out:\n{frame}");

        let lines: Vec<&str> = frame.lines().collect();
        let owner = lines
            .iter()
            .position(|line| line.contains("owner 1"))
            .expect("the owner heading");
        let maintainer = lines
            .iter()
            .position(|line| line.contains("maintainer 1"))
            .expect("the maintainer heading");
        assert!(owner < maintainer, "the roles are not in the server's order:\n{frame}");
        assert!(
            lines[owner + 1].contains("aarav"),
            "the heading is not above the person it belongs to:\n{frame}"
        );
        let offline = lines
            .iter()
            .position(|line| line.contains("offline 1"))
            .expect("the offline heading");
        assert!(lines[offline + 1].contains("gone"), "{frame}");
    }

    #[test]
    fn a_folded_category_stands_in_for_its_channels_and_carries_their_mentions() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Channels;
        // # help carries the mentions in the mock, so a fold that hides it has to say so
        let at = app
            .snapshot
            .channels
            .iter()
            .position(|row| row.name == "help")
            .expect("the mock has a help channel");
        app.channel_index = at;
        let before = sidebar(&app);
        assert!(
            row_with(&before, "help").trim_end().ends_with('2'),
            "the channel is listed to begin with:\n{before}"
        );

        app.toggle_fold();
        let frame = sidebar(&app);
        assert!(
            row_with(&frame, "\u{25b8} text channels").trim_end().ends_with(" 2"),
            "the folded category does not carry the mention count:\n{frame}"
        );
        assert!(!frame.contains("help"), "the hidden channel is still listed:\n{frame}");
        // the channel that was open stays open: a fold is about the list, not about what
        // is being read
        assert!(crate::dump_frame(&app, 100, 30).contains("# general  ship things"), "{frame}");

        // and opening it again brings the rows back
        app.toggle_fold();
        let frame = sidebar(&app);
        assert!(row_with(&frame, "help").trim_end().ends_with('2'), "{frame}");
        assert!(frame.contains("text channels") && !frame.contains('\u{25b8}'), "{frame}");
    }

    #[test]
    fn the_list_says_how_much_is_below_when_the_cursor_is_up_in_the_history() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        app.message_index = 0;
        let frame = crate::dump_frame(&app, 100, 30);
        let below = app.snapshot.messages.len() - 1;
        assert!(
            frame.contains(&format!("{below} more below - end goes to the newest")),
            "the line under the list is missing:\n{frame}"
        );
        // on the newest message there is nothing below it, so the line goes away and the
        // list gets its row back
        app.message_index = app.snapshot.messages.len() - 1;
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("more below"), "{frame}");
    }

    #[test]
    fn every_banner_fits_the_box_at_the_widths_people_use() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        app.snapshot.me = "aarav".into();
        let (id, body) = app.last_mine().expect("the mock has a message from aarav");
        app.start_edit(id, body);
        // 120 columns is the narrow one: the member list takes a fifth of the window
        // and leaves the box 56 wide, which is where the editing line used to lose its
        // last word
        for (width, height) in [(100u16, 30u16), (120, 30), (140, 40)] {
            let frame = crate::dump_frame(&app, width, height);
            assert!(
                frame.contains("editing this message - enter saves, esc cancels"),
                "the banner is cut at {width} columns:\n{frame}"
            );
        }

        // a name too long for the line gives way, and the keys stay whole
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        app.reply_to = Some(("42".into(), "someone with a very long name".into()));
        let frame = crate::dump_frame(&app, 120, 30);
        assert!(frame.contains("enter sends, esc cancels"), "{frame}");
        assert!(!frame.contains("someone with a very long name"), "{frame}");

        // and a held file keeps its extension when its name is cut
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        app.pending_files =
            vec!["C:\\shots\\a-really-long-file-name-for-a-screenshot.png".to_owned()];
        let frame = crate::dump_frame(&app, 120, 30);
        assert!(frame.contains("enter sends, esc drops"), "{frame}");
        assert!(frame.contains("\u{2026}.png"), "the extension is gone:\n{frame}");
    }

    #[test]
    fn the_message_being_edited_carries_a_bar_beside_every_line_of_it() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        app.snapshot.me = "aarav".into();
        let (id, body) = app.last_mine().expect("the mock has a message from aarav");
        app.start_edit(id, body);
        let frame = crate::dump_frame(&app, 100, 30);
        // the line that is always the person's colour turns to the colour of the cursor
        // for as long as the message is open, down every row of it, and the header says
        // why where the clock is
        let accent = app.theme.color(Token::Accent);
        let marked = |app: &App| {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
            terminal.draw(|frame| draw(frame, app)).unwrap();
            let x = app.regions.get().messages.x + 1;
            let rows = app.message_rows.borrow().clone();
            rows.iter()
                .map(|(top, bottom)| {
                    *top <= *bottom
                        && (*top..=*bottom)
                            .all(|y| terminal.backend().buffer()[(x, y)].fg == accent)
                })
                .collect::<Vec<bool>>()
        };
        let editing = app.message_index;
        let bars = marked(&app);
        assert!(bars[editing], "the edited message is not marked:\n{frame}");
        assert_eq!(bars.iter().filter(|bar| **bar).count(), 1, "another one is marked too");
        assert!(row_with(&frame, "9:45 pm").contains("editing"), "{frame}");
        // and the bar goes when the edit does
        app.cancel_edit();
        assert!(!marked(&app)[editing]);
    }

    #[test]
    fn the_box_counts_down_to_the_limit_and_says_how_far_over_it_is() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        // far from the limit the border stays bare, because a count nobody needs is noise
        app.composer = "a".repeat(crate::app::MESSAGE_LIMIT - 400);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("/2000"), "the count showed too early:\n{frame}");
        // close to it the count says how much room is left
        app.composer = "a".repeat(crate::app::MESSAGE_LIMIT - 15);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("1985/2000, 15 left"),
            "the count is missing:\n{frame}"
        );
        // past it, how far over, and the line above the box says the send stops
        app.composer = "a".repeat(crate::app::MESSAGE_LIMIT + 7);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("2007/2000, 7 over"),
            "the overage is missing:\n{frame}"
        );
        assert!(
            frame.contains("7 over - enter will not send it"),
            "the banner does not say the send stops:\n{frame}"
        );
        // a narrow box still carries the count, and the short form is what it falls
        // back to when the sentence does not fit the border
        let frame = crate::dump_frame(&app, 60, 20);
        assert!(
            frame.contains("2007/2000"),
            "the count is gone when it is narrow:\n{frame}"
        );
    }

    #[test]
    fn the_composer_names_what_a_command_asks_for_next() {
        let mut app = main_app();
        // a name still being typed is the autocomplete's job, so this line stays quiet
        app.composer = "/rem".into();
        assert_eq!(command_hint(&app), None);
        // a finished name says what the first thing it asks for is
        app.composer = "/remind ".into();
        assert_eq!(command_hint(&app).as_deref(), Some("/remind takes what"));
        // a word still being typed belongs to that same thing
        app.composer = "/remind ship".into();
        assert_eq!(command_hint(&app).as_deref(), Some("/remind takes what"));
        // a finished word moves on, and a choice names the words it will take
        app.composer = "/remind ship ".into();
        assert_eq!(
            command_hint(&app).as_deref(),
            Some("/remind takes when: now, later")
        );
        // nothing left to say once every one of them has its word
        app.composer = "/remind ship it now".into();
        assert_eq!(command_hint(&app), None);
        // and a command that asks for nothing says nothing
        app.composer = "/ping ".into();
        assert_eq!(command_hint(&app), None);
    }

    #[test]
    fn a_command_that_is_a_menu_is_asked_one_level_at_a_time() {
        let mut app = main_app();
        // the menu itself is what the first word is picking from
        app.composer = "/thread ".into();
        assert_eq!(
            command_hint(&app).as_deref(),
            Some("/thread takes one of add, list")
        );
        // a word still being typed is that pick, so the menu is still the answer
        app.composer = "/thread ad".into();
        assert_eq!(
            command_hint(&app).as_deref(),
            Some("/thread takes one of add, list")
        );
        // a finished subcommand name moves on to what it holds
        app.composer = "/thread add ".into();
        assert_eq!(command_hint(&app).as_deref(), Some("/thread takes title"));
        app.composer = "/thread add fan ".into();
        assert_eq!(command_hint(&app).as_deref(), Some("/thread takes private"));
        // a subcommand with nothing inside it has nothing left to ask for
        app.composer = "/thread list ".into();
        assert_eq!(command_hint(&app), None);
    }


    #[test]
    fn the_header_says_how_many_threads_the_channel_holds() {
        let mut app = main_app();
        let glyph = app.theme.icons.thread;
        // the cursor on the channel being read, which is where it sits in a session
        let at = app
            .snapshot
            .channels
            .iter()
            .position(|channel| channel.name == "general")
            .expect("the fixture has a general channel");
        app.channel_index = at;
        // general holds one thread and it is waiting: the rail's marker says something is
        // waiting, the header says what the channel holds at all
        let frame = crate::dump_frame(&app, 100, 30);
        let header = frame
            .lines()
            .find(|line| line.contains("# general  "))
            .unwrap_or_default()
            .to_owned();
        assert!(
            header.contains(&format!("{glyph} 1 thread, unread")),
            "{header}"
        );

        // a channel with no threads says nothing about them rather than saying zero
        let at = app
            .snapshot
            .channels
            .iter()
            .position(|channel| channel.name == "help")
            .expect("the fixture has a help channel");
        app.channel_index = at;
        let frame = crate::dump_frame(&app, 100, 30);
        let header = frame
            .lines()
            .find(|line| line.contains("# help  "))
            .unwrap_or_default()
            .to_owned();
        assert!(!header.contains("thread"), "{header}");

        // and inside a thread the count would be about the channel underneath, so it is
        // left off
        app.thread_open = Some((
            "900000000000000001".to_owned(),
            "the homelab box".to_owned(),
        ));
        let frame = crate::dump_frame(&app, 100, 30);
        let header = frame
            .lines()
            .find(|line| line.contains("the homelab box"))
            .unwrap_or_default()
            .to_owned();
        assert!(!header.contains("threads"), "{header}");
    }

    #[test]
    fn a_channel_with_more_than_one_unread_thread_says_how_many() {
        let mut app = main_app();
        // a row has one mark, and the channel's own news would come before its threads'
        for row in &mut app.snapshot.channels {
            (row.unread, row.mentions) = (false, 0);
        }
        // a second unread thread under the same channel
        let mut second = app.snapshot.threads[0].clone();
        second.id = "900000000000000003".into();
        second.name = "the switch again".into();
        app.snapshot.threads.push(second);
        let glyph = app.theme.icons.thread;
        let wanted = format!("{glyph}2");

        let row = row_with(&sidebar(&app), "general");
        assert!(row.contains(&wanted), "{row}");

        // and a shut category counts them the same way
        app.settings.folded.push("c0".to_owned());
        app.channel_index = 0;
        let folded = crate::dump_frame(&app, 100, 30);
        // the shut category's own row, found by its marker: its name is fitted to the
        // width and gives way to the badges, so the name is not a stable thing to look for
        let row = folded
            .lines()
            .find(|line| line.contains("\u{25b8}"))
            .unwrap_or_default()
            .to_owned();
        assert!(row.contains(&wanted), "{row}");
        // the count rides beside the marker rather than on top of the name: a category
        // that had room for both keeps its whole name
        assert!(row.contains("text channels"), "{row}");
    }

    #[test]
    fn a_failure_and_a_success_are_not_the_same_news() {
        let mut app = main_app();
        app.wrong("that did not work");
        assert_eq!(app.notice_kind, crate::app::Notice::Wrong);
        app.done("that worked");
        assert_eq!(app.notice_kind, crate::app::Notice::Done);
        app.notice = Some("just news".to_owned());
        app.age_notices();
        assert_eq!(app.notice_kind, crate::app::Notice::Done, "a notice keeps its kind");
        // and the two kinds are drawn in colours of their own, which the frame shows
        assert_ne!(
            app.theme.color(Token::Danger),
            app.theme.color(Token::Info),
            "a failure and a success must not share a colour"
        );
    }

    #[test]
    fn a_window_too_short_for_the_card_says_the_news_on_one_line() {
        // a card needs three rows and a small window has none to give. the news then goes
        // on one line over the top of the conversation, because news said nowhere is
        // worse than news that covers the oldest line for the few seconds it is up
        let mut app = main_app();
        app.wrong("that did not work");
        app.motion.set(false);
        let area = Rect::new(0, 0, 60, 2);
        let mut buf = Buffer::empty(area);
        talk::notice(&mut buf, &app, area);
        let said: String = buf.content.iter().map(|cell| cell.symbol()).collect();
        assert!(said.contains("that did not work"), "the news was said nowhere: {said:?}");
    }

    #[test]
    fn a_drawn_notice_card_is_written_down_for_the_mouse() {
        let mut app = main_app();
        app.wrong("that did not work");
        app.motion.set(false);
        let _ = cells(&app, 80, 24);
        assert!(app.regions.get().notice_card.is_some(), "the mouse does not know where it is");
    }

    #[test]
    fn every_popup_draws_its_card_at_a_small_window() {
        // a popup that draws nothing is a popup nobody can see, and 40x12 is small enough
        // that a card has to be shaped to fit rather than laid out the wide way
        use OverlayKind::*;
        let kinds = [
            Inbox, Pins, Search, Threads, Keymap, Folders, Downloads, Accounts, Reactions, Colours,
            Switcher, Streams, CallAudio, Palette, Settings, Gifs, Stickers, Leader, Profile,
        ];
        for kind in kinds {
            let mut app = main_app();
            app.open_overlay(kind);
            app.motion.set(false);
            let drawn = cells(&app, 40, 12);
            let said: String = drawn.content.iter().map(|cell| cell.symbol()).collect();
            assert!(said.contains('\u{256d}'), "{kind:?} drew no card at 40x12");
        }
    }

    #[test]
    fn a_notice_is_drawn_over_a_popup_rather_than_behind_it() {
        // settings are saved with that box open, and at 80x24 the box covers the whole of
        // the corner the card sits in, so a card behind it is a card nobody sees
        let mut app = main_app();
        app.open_overlay(crate::app::OverlayKind::Settings);
        app.wrong("that did not work");
        app.motion.set(false);
        let drawn = cells(&app, 80, 24);
        let said: String = drawn.content.iter().map(|cell| cell.symbol()).collect();
        assert!(said.contains("that did not work"), "the box covered the news");
        assert_eq!(said.matches("that did not work").count(), 1, "the news was said twice");
    }

    #[test]
    fn a_filter_that_matches_nothing_says_so() {
        // the server has channels, the filter just does not match any of them, and saying
        // there are none would send somebody looking for a server to pick
        let mut app = main_app();
        app.channel_filter = Some("zzzz".to_owned());
        let drawn = cells(&app, 80, 24);
        let said: String = drawn.content.iter().map(|cell| cell.symbol()).collect();
        // the pane is narrow, so the line is wrapped and the two halves are not one run
        assert!(said.contains("nothing here"), "the list said something else: {said:?}");
        assert!(said.contains("matches zzzz"), "the filter is not named: {said:?}");
        assert!(!said.contains("no channels here yet"), "it said the server has none");
    }

    #[test]
    fn a_notice_too_long_for_the_card_ends_in_a_mark_that_there_is_more() {
        let mut app = main_app();
        app.notice = Some(
            "one two three four five six seven eight nine ten eleven twelve thirteen fourteen \
             fifteen sixteen seventeen eighteen nineteen twenty"
                .to_owned(),
        );
        app.motion.set(false);
        let area = Rect::new(0, 0, 40, 8);
        let mut buf = Buffer::empty(area);
        talk::notice(&mut buf, &app, area);
        let said: String = buf.content.iter().map(|cell| cell.symbol()).collect();
        assert!(said.contains('\u{2026}'), "the card stopped without saying there was more: {said:?}");
    }

    #[test]
    fn a_window_with_no_room_for_the_conversation_says_the_news_in_its_foot() {
        // 40x12 with the keys on the servers: the conversation is not drawn at all, so the
        // foot of the window is the only place left to say what happened
        let mut app = main_app();
        app.wrong("that did not work");
        app.motion.set(false);
        let drawn = cells(&app, 40, 12);
        let said: String = drawn.content.iter().map(|cell| cell.symbol()).collect();
        assert!(said.contains("that did not work"), "the news was said nowhere");
        // and the way to the keys stays in the foot, because that is where it is looked for
        assert!(said.contains("keys"), "the foot lost the way to the keys");
        // and the dot that says how the connection is going is not covered by the news
        assert!(said.contains('\u{25cf}'), "the foot lost the connection dot");
    }

    #[test]
    fn a_long_channel_name_still_shows_the_thread_badge() {
        let mut app = main_app();
        // a row has one mark, and the channel's own news would come before its threads'
        for row in &mut app.snapshot.channels {
            (row.unread, row.mentions) = (false, 0);
        }
        let glyph = app.theme.icons.thread;
        let at = app
            .snapshot
            .channels
            .iter()
            .position(|channel| channel.name == "general")
            .expect("the fixture has a general channel");
        app.snapshot.channels[at].name = "a-name-far-too-long-for-the-rail-to-hold".into();

        let frame = crate::dump_frame(&app, 100, 30);
        // the header over the panes names the channel too, so this looks below it
        let row = frame
            .lines()
            .skip(1)
            .find(|line| line.contains(" a-name"))
            .unwrap_or_default()
            .to_owned();
        // the name gives way with a cut, and the badge that says why the channel matters
        // is still on the row rather than off the end of it
        assert!(row.contains('\u{2026}'), "{row}");
        assert!(row.contains(glyph), "{row}");
    }

    #[test]
    fn a_folded_category_says_when_a_thread_inside_it_is_unread() {
        let mut app = main_app();
        // a row has one mark, and the channel's own news would come before its threads'
        for row in &mut app.snapshot.channels {
            (row.unread, row.mentions) = (false, 0);
        }
        let glyph = app.theme.icons.thread;
        // the category the unread thread hangs under, shut
        app.settings.folded.push("c0".to_owned());
        app.channel_index = 0;
        let frame = sidebar(&app);
        // the shut category's row, found by its marker rather than by a name that the
        // width can cut
        let row = frame
            .lines()
            .find(|line| line.contains("\u{25b8}"))
            .unwrap_or_default()
            .to_owned();
        // the fold carries the marker, and the rows it stands in for are not drawn
        assert!(row.contains(glyph), "{row}");
        assert!(!frame.contains("general"), "{frame}");

        // opened again, the channel row carries it and the category does not: two
        // markers for one thread would be noise
        app.settings.folded.clear();
        let open = sidebar(&app);
        let row = open
            .lines()
            .find(|line| line.contains("text channels"))
            .unwrap_or_default()
            .to_owned();
        assert!(!row.contains(glyph), "{row}");
        assert!(open.contains("general"), "{open}");
    }

    #[test]
    fn a_group_dm_says_it_is_one_where_a_person_shows_whether_they_are_around() {
        let mut app = main_app();
        let mut group = app.snapshot.dms[0].clone();
        group.id = "900000000000000009".to_owned();
        group.name = "agneya, orry".to_owned();
        group.is_group = true;
        // a group is nobody in particular, so there is no presence to show for it
        group.around = None;
        app.snapshot.dms.push(group);
        app.snapshot.channels = app.snapshot.dms.clone();
        app.guild_index = 0;
        let rail = sidebar(&app);
        let glyph = app.theme.icons.group_channel;
        let row = row_with(&rail, "agneya, orry");
        assert!(row.contains(glyph), "the group's own mark is not on its row: {row}");
        // and a one to one dm is not marked as one
        let person = row_with(&rail, "sleepy");
        assert!(!person.contains(glyph), "{person}");
    }

    #[test]
    fn a_channel_row_marks_a_thread_under_it_that_is_unread() {
        let mut app = main_app();
        // a row has one mark, and the channel's own news would come before its threads'
        for row in &mut app.snapshot.channels {
            (row.unread, row.mentions) = (false, 0);
        }
        let glyph = app.theme.icons.thread;
        let rail_row = |text: &str| row_with(text, "general");
        let before = sidebar(&app);
        assert!(rail_row(&before).contains(glyph), "{before}");

        // reading the thread takes the marker off the channel it hangs off
        let thread = app.snapshot.threads[0].clone();
        app.thread_open = Some((thread.id.clone(), thread.name.clone()));
        let newest = app.snapshot.messages.last().expect("messages").id.clone();
        app.acked.insert(format!("{}:{newest}", thread.id));
        app.keep_acked();
        let after = sidebar(&app);
        assert!(!rail_row(&after).contains(glyph), "AFTER:{after}");
    }

    #[test]
    fn reading_a_channel_takes_its_mentions_off_the_server_row() {
        let mut app = main_app();
        // a server is selected, so its rail row is the sum of its channels
        app.guild_index = 1;
        let index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("a channel");
        app.channel_index = index;
        app.snapshot.channels[index].unread = true;
        app.snapshot.channels[index].mentions = 2;
        app.snapshot.guilds[1].mentions = 5;
        let channel = app.reading_channel().expect("a channel");
        let newest = app.snapshot.messages.last().expect("messages").id.clone();
        app.acked.insert(format!("{channel}:{newest}"));
        app.keep_acked();

        // the count on the server row is what the channels still hold, and this one holds
        // nothing now
        let left: u32 = app.snapshot.channels.iter().map(|row| row.mentions).sum();
        assert_eq!(app.snapshot.guilds[1].mentions, left);
        assert!(!app.snapshot.channels[index].unread);
    }

    #[test]
    fn reading_a_dm_clears_it_in_the_list_the_switcher_offers() {
        let mut app = main_app();
        // the dm list is selected, and its rows are the dms
        app.guild_index = 0;
        let dm = app.snapshot.dms[0].clone();
        app.snapshot.channels = vec![dm.clone()];
        app.channel_index = 0;
        app.snapshot.dms[0].unread = true;
        app.snapshot.dms[0].mentions = 2;
        app.snapshot.guilds[0].unread = 1;
        let newest = app.snapshot.messages.last().expect("messages").id.clone();
        app.acked.insert(format!("{}:{newest}", dm.id));
        app.keep_acked();

        // the row in the switcher's list stops saying unread
        assert!(!app.snapshot.dms[0].unread);
        assert_eq!(app.snapshot.dms[0].mentions, 0);
        // and the dms row on the rail stops counting it
        assert_eq!(app.snapshot.guilds[0].unread, 0);
    }

    #[test]
    fn a_channel_that_was_acked_stays_read_on_screen() {
        let mut app = main_app();
        let first = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("a channel");
        app.channel_index = first;
        let channel = app.reading_channel().expect("a channel");
        let newest = app.snapshot.messages.last().expect("messages").id.clone();
        let index = app
            .snapshot
            .channels
            .iter()
            .position(|row| row.id == channel)
            .expect("the row");
        // an unread channel is bold and a read one is not, which is all that says so
        let bold = |app: &App| {
            let buffer = cells(app, 100, 30);
            let list = app.regions.get().channels;
            let y = app.channel_rows.borrow()[index].expect("the row is on screen").0;
            buffer[(list.x + 2, y)].modifier.contains(Modifier::BOLD)
        };
        // the rail's own row for the channel, not the header above the messages
        let rail_row = |text: &str| row_with(text, "general");

        // the server has not answered the ack yet, so the row still counts mentions
        app.snapshot.channels[index].unread = true;
        app.snapshot.channels[index].mentions = 3;
        let before = sidebar(&app);
        assert!(rail_row(&before).contains(" 3"), "{before}");

        // the ack for that message is already out, so the count comes off and stays off
        app.acked.insert(format!("{channel}:{newest}"));
        app.keep_acked();
        let after = sidebar(&app);
        assert!(!rail_row(&after).contains(" 3"), "{after}");
        assert_eq!(app.snapshot.channels[index].mentions, 0);

        // being unread with nothing for you in it goes the same way
        app.snapshot.channels[index].unread = true;
        app.snapshot.channels[index].mentions = 0;
        app.focus = crate::app::Pane::Messages;
        assert!(bold(&app));
        app.keep_acked();
        assert!(!bold(&app));

        // something newer arrives: it is unread until that is acked too
        let mut newer = app.snapshot.messages.last().expect("messages").clone();
        newer.id = "brand-new".into();
        app.snapshot.messages.push(newer);
        app.snapshot.channels[index].unread = true;
        app.keep_acked();
        assert!(
            app.snapshot.channels[index].unread,
            "a newer message is unread again"
        );
    }

    #[test]
    fn a_page_that_does_not_hold_the_mark_says_more_is_new() {
        let mut app = main_app();
        let first = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("a channel");
        app.channel_index = first;
        let channel = app.reading_channel().expect("a channel");
        // ids that sort like snowflakes, so a mark below them is older than the page
        for (index, row) in app.snapshot.messages.iter_mut().enumerate() {
            row.id = format!("{}", 1000 + index);
        }
        app.read_marks.insert(channel, "1".to_owned());
        app.message_index = 0;
        let frame = crate::dump_frame(&app, 100, 30);
        // no number, because the page does not hold the message the reader stopped at
        assert!(
            frame.contains("more new than this page holds"),
            "{frame}"
        );
        assert!(!frame.contains("new since you were last here"), "{frame}");
    }

    #[test]
    fn a_thread_says_where_the_words_go_and_how_to_leave() {
        let mut app = main_app();
        app.snapshot.thread_parent = Some(("100".into(), "general".into()));
        app.thread_open = Some(("900000000000000001".into(), "the homelab box".into()));
        let frame = crate::dump_frame(&app, 100, 30);
        // the line above the box names the thread, the channel it hangs off and the way out
        assert!(
            frame.contains("the homelab box in #general - esc leaves"),
            "{frame}"
        );
        // and the placeholder says the same place rather than the channel underneath
        let glyph = app.theme.icons.thread;
        assert!(
            frame.contains(&format!("message {glyph} the homelab box, i to type")),
            "{frame}"
        );
    }

    #[test]
    fn a_thread_header_says_which_channel_it_hangs_off() {
        let mut app = main_app();
        app.snapshot.thread_parent = Some(("100".into(), "general".into()));
        app.thread_open = Some(("900000000000000001".into(), "the homelab box".into()));
        let frame = crate::dump_frame(&app, 100, 30);
        // the thread's own name, then where it lives
        assert!(frame.contains("the homelab box  in #general"), "{frame}");
    }

    #[test]
    fn the_search_box_says_which_channel_it_searched() {
        let mut app = main_app();
        let name = app.snapshot.channel_name.clone();
        assert!(!name.is_empty(), "the test app reads a named channel");
        app.open_overlay(OverlayKind::Search);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains(&format!("search in #{name}")), "{frame}");
    }

    #[test]
    fn the_pins_list_says_which_channel_it_is_for() {
        let mut app = main_app();
        let name = app.snapshot.channel_name.clone();
        assert!(!name.is_empty(), "the test app reads a named channel");
        app.open_overlay(OverlayKind::Pins);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains(&format!("pinned in #{name}")), "{frame}");
    }

    #[test]
    fn a_popup_hint_names_the_keys_the_file_gave_it() {
        let mut app = main_app();
        app.keymap.set(
            crate::keymap::Binding::Open,
            vec![crate::keymap::Key::plain(crossterm::event::KeyCode::Char('x'))],
        );
        app.open_overlay(OverlayKind::Pins);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("x pick   esc close"), "{frame}");
    }

    #[test]
    fn the_conversation_says_which_day_it_is() {
        let mut app = main_app();
        app.now = 1_800_000_000;
        // two messages, one from the day before the other
        let mut older = app.snapshot.messages[0].clone();
        older.at = Some(app.now - 86_400);
        let mut newer = app.snapshot.messages[1].clone();
        newer.id = "m98".into();
        newer.at = Some(app.now);
        app.snapshot.messages = vec![older, newer];
        app.message_index = 1;
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("yesterday"), "{frame}");
        assert!(frame.contains("today"), "{frame}");
        // the day comes before the message it belongs to
        let yesterday = frame.find("yesterday").expect("yesterday");
        let today = frame.find("today").expect("today");
        assert!(yesterday < today, "the days are out of order:\n{frame}");
    }

    #[test]
    fn a_channel_list_longer_than_the_pane_keeps_the_cursor_in_view() {
        let mut app = main_app();
        let template = app
            .snapshot
            .channels
            .iter()
            .find(|row| !row.is_category && !row.is_voice)
            .cloned()
            .expect("a text channel");
        for at in 0..30 {
            let mut row = template.clone();
            row.id = format!("90{at:02}");
            row.name = format!("channel-{at}");
            app.snapshot.channels.push(row);
        }
        app.focus = Pane::Channels;
        app.channel_index = app.snapshot.channels.len() - 1;
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("channel-29"),
            "the cursor walked off the screen:\n{frame}"
        );
        assert!(
            !frame.contains("text channels"),
            "the top of the list should have scrolled away:\n{frame}"
        );
    }

    #[test]
    fn a_member_list_longer_than_the_pane_keeps_the_cursor_in_view() {
        let mut app = main_app();
        let template = app.snapshot.members.first().cloned().expect("a member");
        for at in 0..40 {
            let mut row = template.clone();
            row.id = format!("80{at:02}");
            row.name = format!("person-{at}");
            app.snapshot.members.push(row);
        }
        app.focus = Pane::Members;
        app.member_index = app.snapshot.members.len() - 1;
        let frame = crate::dump_frame(&app, 140, 40);
        assert!(
            frame.contains("person-39"),
            "the cursor walked off the screen:\n{frame}"
        );
        assert!(
            !frame.contains("BOT"),
            "the top of the list should have scrolled away:\n{frame}"
        );
    }

    #[test]
    fn the_list_scrolls_up_to_the_message_under_the_cursor() {
        let mut app = main_app();
        // in a window this short, the first message is far above the bottom
        app.message_index = 0;
        let frame = crate::dump_frame(&app, 60, 20);
        // the line wraps at this width, so the words are checked in two pieces
        assert!(frame.contains("the homelab box is"), "{frame}");
        assert!(frame.contains("back up, finally"), "{frame}");
        // and with the cursor on the newest message the window is at the bottom
        app.message_index = app.snapshot.messages.len() - 1;
        let frame = crate::dump_frame(&app, 60, 20);
        assert!(frame.contains("sending the new build"), "{frame}");
        assert!(!frame.contains("the homelab box is"), "{frame}");
    }

    #[test]
    fn the_composer_says_which_thread_it_answers_in() {
        let mut app = main_app();
        app.thread_open = Some(("900000000000000001".into(), "the fan".into()));
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("into the fan - enter sends here, esc leaves"),
            "{frame}"
        );
        // a reply inside the thread still says what it is answering, and the thread line
        // is what is left when nothing else is happening
        app.reply_to = Some(("42".into(), "agneya".into()));
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("replying to agneya"), "{frame}");
    }

    #[test]
    fn a_jump_that_could_not_land_says_so_on_screen() {
        let mut app = main_app();
        app.notice = Some("that message is further back than the messages loaded".to_owned());
        let frame = crate::dump_frame(&app, 130, 30);
        assert!(frame.contains("further back than the messages loaded"), "{frame}");
    }

    #[test]
    fn the_frame_shows_what_the_command_wants() {
        let mut app = main_app();
        app.composer = "/remind ship ".into();
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("/remind takes when: now, later"),
            "the banner is missing:\n{frame}"
        );
    }


    #[test]
    fn a_watched_share_draws_a_bordered_preview() {
        let mut app = crate::app::App::new(crate::theme::Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.enter_main();
        app.voice = Some("c6".to_owned());
        // a picture that is dark on the left and bright on the right, thirty by ten
        let blocks = (0..10u32)
            .map(|_| (0..30u32).map(|x| ((x * 100) / 29).min(100) as u8).collect())
            .collect();
        app.preview = Some(crate::app::Preview {
            name: "rohan".to_owned(),
            columns: 30,
            rows: 10,
            blocks,
        });
        let frame = crate::dump_frame(&app, 100, 30);
        println!("{frame}");

        assert!(
            frame.contains("preview: rohan"),
            "the box says whose share it is"
        );
        // the share is light and dark cells rather than letters, so it is the colours that
        // are read back: dark at the left of the picture, bright at the right of it
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal.draw(|frame| draw(frame, &app)).unwrap();
        let buffer = terminal.backend().buffer();
        let y = frame.lines().position(|line| line.contains("preview: rohan")).unwrap() as u16 + 3;
        let light = |x: u16| paint::contrast(buffer[(x, y)].fg, Color::Rgb(0, 0, 0));
        let picture: Vec<u16> = (60..100).filter(|x| buffer[(*x, y)].symbol() == "\u{2580}").collect();
        assert_eq!(picture.len(), 30, "the whole picture is drawn");
        assert!(light(picture[29]) > light(picture[0]) * 5.0);
    }

    #[test]
    fn fitting_cuts_with_an_ellipsis() {
        // a name that is exactly as wide as the room has nothing cut off it
        assert_eq!(fit("general", 7), "general");
        assert_eq!(fit("general", 20), "general");
        assert_eq!(fit("general", 5), "gene\u{2026}");
        assert_eq!(fit("general", 0), "");
    }

    #[test]
    fn a_long_file_name_keeps_its_extension_when_it_is_cut() {
        assert_eq!(fit_tail("shot.png", 24), "shot.png");
        let cut = fit_tail("a-really-long-file-name-for-a-screenshot.png", 24);
        assert_eq!(cut.chars().count(), 24, "{cut}");
        assert!(cut.ends_with(".png"), "{cut}");
        assert!(cut.starts_with("a-really-long-file"), "{cut}");
        // a dot at the front is a hidden file, not an extension to keep
        let hidden = fit_tail(".gitignore-and-then-some-more", 12);
        assert_eq!(hidden.chars().count(), 12, "{hidden}");
        assert!(hidden.ends_with("\u{2026}"), "{hidden}");
        // a name with no extension at all is cut the ordinary way
        assert_eq!(fit_tail("averylongnamewithnodots", 10).chars().count(), 10);
    }

    #[test]
    fn a_narrow_conversation_keeps_the_keys_it_names() {
        let mut app = main_app();
        // the member list open at 80 columns is the narrowest the conversation gets
        app.focus = crate::app::Pane::Members;
        app.message_index = 0;
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains("more below - end"), "{frame}");
        assert!(frame.contains("i to type"), "{frame}");
    }
}
