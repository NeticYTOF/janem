//! janem terminal interface.
//!
//! This crate draws and nothing else. It sends commands to the backend and renders
//! from backend events plus its own view state. Every screen, colour and key lives
//! here, so the whole interface can be replaced without touching the backend.
//! `docs/ui-spec.md` is the spec this crate is meant to satisfy.

#![forbid(unsafe_code)]

pub mod adapter;
pub mod app;
pub mod backdrop;
pub mod clipboard;
pub mod emoji;
pub mod icons;
pub mod keymap;
pub mod looks;
pub mod markdown;
pub mod media;
pub mod motion;
pub mod notify;
pub mod outside;
pub mod paint;
pub mod plain;
pub mod run;
pub mod scenery;
pub mod sharp;
pub mod syntax;
pub mod theme;
pub mod ui;

use unicode_width::UnicodeWidthStr;

pub use app::{
    App, Autocomplete, Choice, Connection, Overlay, OverlayKind, Pane, Screen, Settings,
    Snapshot,
};
pub use keymap::{Binding, Key, Keymap, Loaded};
pub use run::{Action, Live, Outcome, handle_key, handle_mouse, open_person, run, suggest};
pub use looks::Look;
pub use theme::{Theme, Token};

/// render one frame into an offscreen buffer and return it as text.
///
/// This is how the interface is checked without a terminal: every screen is drawn
/// at a given size and the buffer is read back, so a layout bug shows up as a
/// wrong character rather than as a screenshot nobody looked at.
pub fn dump_frame(app: &App, width: u16, height: u16) -> String {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = ratatui::Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| ui::draw(frame, app))
        .expect("draw into the test backend");

    let buffer = terminal.backend().buffer();
    let area = *buffer.area();
    let mut out = String::with_capacity((area.width as usize + 1) * area.height as usize);
    for y in 0..area.height {
        let mut line = String::new();
        let mut covered = 0;
        for x in 0..area.width {
            let symbol = buffer[(x, y)].symbol();
            if x >= covered {
                line.push_str(if symbol.is_empty() { " " } else { symbol });
                covered = x + (symbol.width() as u16).max(1);
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// render one frame and return the same buffer with ansi colour escapes, so the
/// dump can be inspected for colour as well as layout
pub fn dump_frame_ansi(app: &App, width: u16, height: u16) -> String {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = ratatui::Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| ui::draw(frame, app))
        .expect("draw into the test backend");

    let buffer = terminal.backend().buffer();
    let area = *buffer.area();
    let mut out = String::new();
    for y in 0..area.height {
        let mut covered = 0;
        for x in 0..area.width {
            let cell = &buffer[(x, y)];
            // the cell a wide letter runs over is not a cell of its own in a terminal
            if x < covered {
                continue;
            }
            covered = x + (cell.symbol().width() as u16).max(1);
            let style = cell.style();
            let mut codes: Vec<String> = Vec::new();
            // the modifiers come too, because a reversed cell is how the composer
            // shows where the next letter lands and the dump has to be able to show it
            for (modifier, code) in [
                (ratatui::style::Modifier::REVERSED, "7"),
                (ratatui::style::Modifier::BOLD, "1"),
                (ratatui::style::Modifier::ITALIC, "3"),
                (ratatui::style::Modifier::DIM, "2"),
                (ratatui::style::Modifier::UNDERLINED, "4"),
                (ratatui::style::Modifier::CROSSED_OUT, "9"),
            ] {
                if style.add_modifier.contains(modifier) {
                    codes.push(code.to_owned());
                }
            }
            // every colour that is not the terminal's own is written, a named one included,
            // so a dump with no background in it is a frame with no background in it
            codes.extend(style.fg.and_then(|color| sgr(color, 38, 30)));
            codes.extend(style.bg.and_then(|color| sgr(color, 48, 40)));
            if codes.is_empty() {
                out.push_str(cell.symbol());
            } else {
                out.push_str(&format!("\u{1b}[{}m{}\u{1b}[0m", codes.join(";"), cell.symbol()));
            }
        }
        out.push('\n');
    }
    out
}

/// a colour as an escape writes it: `long` starts one with numbers, `short` is the first of
/// the eight named ones. the terminal's own colour is no escape at all
fn sgr(color: ratatui::style::Color, long: u8, short: u8) -> Option<String> {
    use ratatui::style::Color::*;
    let named = [
        Black, Red, Green, Yellow, Blue, Magenta, Cyan, Gray, DarkGray, LightRed, LightGreen,
        LightYellow, LightBlue, LightMagenta, LightCyan, White,
    ];
    match color {
        Reset => None,
        Rgb(r, g, b) => Some(format!("{long};2;{r};{g};{b}")),
        Indexed(at) => Some(format!("{long};5;{at}")),
        named_one => {
            let at = named.iter().position(|name| *name == named_one)? as u8;
            Some((if at < 8 { short + at } else { short + 52 + at }).to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_draws_at_the_specs_smallest_size() {
        let mut app = App::new(Theme::default());
        app.snapshot = app::mock_snapshot();
        app.enter_main();
        let text = dump_frame(&app, 100, 30);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 30);
        assert!(text.contains("general"), "{text}");
        assert!(text.contains("agneya"), "{text}");
        assert!(text.contains("general  ship"), "{text}");
    }

    #[test]
    fn a_dumped_row_is_as_wide_as_the_screen_with_wide_letters_in_it() {
        let mut app = App::new(Theme::default());
        app.snapshot = app::mock_snapshot();
        app.enter_main();
        app.snapshot.channel_name = "\u{65e5}\u{672c}\u{8a9e}".to_owned();
        let frame = dump_frame(&app, 140, 40);
        // the line over the panes comes first, so the titles are the line under it
        let top = frame.lines().nth(1).unwrap();
        assert!(top.contains("\u{65e5}\u{672c}\u{8a9e}"), "{top}");
        let edge = |row: &str| row[..row.rfind('\u{2502}').unwrap()].width();
        assert_eq!(edge(top), edge(frame.lines().nth(2).unwrap()), "{frame}");
    }

    #[test]
    fn a_folder_stands_for_the_servers_inside_it() {
        let mut app = App::new(Theme::default());
        app.snapshot = app::mock_snapshot();
        app.enter_main();
        // one folder of two servers, one server on its own, and one the folders do not
        // mention at all
        app.folders = vec![
            app::FolderRow {
                id: Some("1".to_owned()),
                name: Some("work".to_owned()),
                color: Some(3_447_003),
                guilds: vec!["1".to_owned(), "2".to_owned()],
            },
            app::FolderRow {
                id: None,
                name: None,
                color: None,
                guilds: vec!["3".to_owned()],
            },
        ];
        app.closed_folders = app.folders.iter().filter_map(|folder| folder.id.clone()).collect();
        let frame = dump_frame(&app, 100, 30);
        // the folder is a row of its own and the servers inside it are behind it
        assert!(frame.contains("work"), "{frame}");
        assert!(!frame.contains("hack c"), "a grouped server kept its own row:\n{frame}");
        assert!(!frame.contains("loadout"), "a grouped server kept its own row:\n{frame}");
        // a server the folders do not mention still has its own row
        assert!(frame.contains("shipyard"), "{frame}");
    }

    #[test]
    fn a_list_over_a_narrow_screen_keeps_off_the_server_rail() {
        let mut app = App::new(Theme::default());
        app.snapshot = app::mock_snapshot();
        app.enter_main();
        app.open_overlay(OverlayKind::Threads);
        let frame = dump_frame(&app, 80, 24);
        // a list hung over the middle of a narrow screen would sit on the rail, which at
        // this width is initials: every one of them is still there, whole, and so is the
        // channel list beside it
        for server in ["dm", "hc", "lo", "id", "sh"] {
            assert!(frame.lines().any(|line| line.chars().skip(2).take(2).eq(server.chars())), "{frame}");
        }
        assert!(frame.contains("off-topic"), "{frame}");
    }

    #[test]
    fn the_login_card_draws_its_whole_pitch() {
        let app = App::new(Theme::default());
        let text = dump_frame(&app, 100, 30);
        assert!(text.contains("scan a code with your phone"), "{text}");
        assert!(text.contains("a discord client that lives in your terminal"), "{text}");
        assert!(text.contains("password") && text.contains("paste a token"), "{text}");
    }

    #[test]
    fn a_failed_login_says_what_happened_and_what_to_do() {
        let mut app = App::new(Theme::default());
        app.screen = Screen::Login(janem_discord::SignIn::failed("discord said the password was wrong"));
        let text = dump_frame(&app, 100, 30);
        assert!(text.contains("password was wrong"), "{text}");
        assert!(text.contains("try again"), "{text}");
    }

    #[test]
    fn every_overlay_draws_its_title_and_shows_how_to_close() {
        for kind in [
            OverlayKind::Palette,
            OverlayKind::Switcher,
            OverlayKind::Actions,
            OverlayKind::Reactions,
            OverlayKind::Profile,
            OverlayKind::Settings,
            OverlayKind::Keymap,
            OverlayKind::Confirm,
        ] {
            let mut app = App::new(Theme::default());
            app.snapshot = app::mock_snapshot();
            app.enter_main();
            app.open_overlay(kind);
            let text = dump_frame(&app, 140, 40);
            assert!(text.contains(kind.title()), "{kind:?} missing its title:\n{text}");
            assert!(text.contains("esc"), "{kind:?} does not show how to close:\n{text}");
        }
    }

    #[test]
    fn a_list_longer_than_the_box_scrolls_to_the_selected_row() {
        let mut app = App::new(Theme::default());
        app.snapshot = app::mock_snapshot();
        app.enter_main();
        app.open_overlay(OverlayKind::Keymap);
        // the top of the list, in a box too short for all of it
        let top = dump_frame(&app, 100, 30);
        assert!(top.contains("j / down"), "{top}");
        assert!(!top.contains("keymap.toml"), "{top}");

        // the last row, which is only on screen once the list has scrolled
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = overlay.items.len() - 1;
        }
        let bottom = dump_frame(&app, 100, 30);
        assert!(bottom.contains("keymap.toml"), "{bottom}");
        assert!(!bottom.contains("j / down"), "{bottom}");
    }

    #[test]
    fn a_forum_draws_its_posts_in_place_of_the_channel_list() {
        let mut app = App::new(Theme::default());
        app.snapshot = app::mock_snapshot();
        app.enter_main();
        app.focus = Pane::Channels;
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        let text = dump_frame(&app, 140, 40);
        assert!(text.contains("\u{2261} showcase"), "{text}");
        // the pane is narrow, so a long title is cut between two words, not hidden, and
        // a post that carries a tag shows it after the title
        assert!(text.contains("my fan is"), "{text}");
        assert!(text.contains("help"), "{text}");
        assert!(text.contains("which keyboard"), "{text}");
        // the channel list it replaced is gone
        assert!(!text.contains("off-topic"), "{text}");
    }


    #[test]
    fn the_composer_says_which_tags_the_post_will_carry() {
        let mut app = App::new(Theme::default());
        app.snapshot = app::mock_snapshot();
        app.enter_main();
        app.focus = Pane::Channels;
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.posting = Some("c3".to_owned());
        app.forum_tag_list = vec![
            ("1".to_owned(), "art".to_owned()),
            ("2".to_owned(), "music".to_owned()),
        ];
        app.post_tags = vec!["1".to_owned()];
        app.composer = "my fan is loud".to_owned();

        let text = dump_frame(&app, 100, 30);
        println!("{text}");
        assert!(
            text.contains("posting in showcase"),
            "the banner names the forum: {text}"
        );
        assert!(text.contains("tags: art"), "and the tags: {text}");
    }


    #[test]
    fn a_filtered_forum_says_which_tag_it_is_showing() {
        let mut app = App::new(Theme::default());
        app.snapshot = app::mock_snapshot();
        app.enter_main();
        app.focus = Pane::Channels;
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.forum_tag_list = vec![("1".to_owned(), "help".to_owned())];
        app.post_filter = Some("1".to_owned());
        let text = dump_frame(&app, 100, 30);
        println!("{text}");
        assert!(
            text.contains("\u{2261} showcase · help"),
            "the heading names the filter: {text}"
        );
    }


    #[test]
    fn a_big_share_takes_most_of_the_screen() {
        let mut app = App::new(Theme::default());
        app.snapshot = app::mock_snapshot();
        app.enter_main();
        app.voice = Some("c6".to_owned());
        app.preview = Some(app::Preview {
            name: "rohan".to_owned(),
            columns: 34,
            rows: 12,
            blocks: (0..12u32)
                .map(|_| (0..34u32).map(|x| ((x * 100) / 33).min(100) as u8).collect())
                .collect(),
        });
        app.preview_big = true;
        let text = dump_frame(&app, 140, 40);
        println!("{text}");
        assert!(text.contains("preview: rohan"));
        let widest = text.lines().map(|line| line.matches('\u{2580}').count()).max();
        assert!(widest > Some(68), "a big share is wide: {widest:?}");
    }

    #[test]
    fn a_tiny_terminal_gets_one_clear_message() {
        let app = App::new(Theme::default());
        let text = dump_frame(&app, 30, 8);
        assert!(text.contains("30x10"), "{text}");
    }
}
