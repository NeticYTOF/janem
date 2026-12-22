//! Drawing. Every widget here reads from [`App`] and writes to the frame; nothing
//! in this file talks to the network, holds a lock or formats anything the
//! backend already formatted.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, BorderType, Clear, List, ListItem, Paragraph};

use crate::app::{
    App, Connection, LoginState, MessageRow, Overlay, OverlayKind, Pane, Screen,
};
use crate::theme::{Theme, Token};

/// the avatar colours, picked per author so a user keeps one colour
const AVATAR_HUES: [Color; 8] = [
    Color::Rgb(0x6f, 0xa8, 0xd9),
    Color::Rgb(0x8f, 0xb8, 0x6f),
    Color::Rgb(0xd9, 0x8f, 0x6f),
    Color::Rgb(0xb0, 0x8f, 0xd9),
    Color::Rgb(0xd9, 0x6f, 0x9c),
    Color::Rgb(0xe3, 0xa4, 0x4b),
    Color::Rgb(0x6f, 0xd9, 0xc4),
    Color::Rgb(0xa8, 0xa8, 0xb8),
];

/// draw the whole interface
pub fn draw(frame: &mut Frame, app: &App) {
    let theme = &app.theme;
    let area = frame.area();

    frame.render_widget(Block::default().style(Style::default().bg(theme.color(Token::Bg))), area);

    if area.width < 40 || area.height < 12 {
        let message = format!(
            "janem needs at least 40x12, this terminal is {}x{}",
            area.width, area.height
        );
        frame.render_widget(
            Paragraph::new(message)
                .style(Style::default().fg(theme.color(Token::Danger)))
                .centered(),
            area,
        );
        return;
    }

    match &app.screen {
        Screen::Login(state) => draw_login(frame, app, state, area),
        Screen::Main => {
            if area.width < 60 || area.height < 20 {
                let message = format!(
                    "janem needs at least 60x20, this terminal is {}x{}",
                    area.width, area.height
                );
                frame.render_widget(
                    Paragraph::new(message)
                        .style(Style::default().fg(theme.color(Token::Danger)))
                        .centered(),
                    area,
                );
                return;
            }
            draw_main(frame, app, area);
        }
    }

    // the preview goes over the panes but under a popup, and never over the status line
    if matches!(app.screen, Screen::Main) {
        let above_status = Rect { height: area.height.saturating_sub(1), ..area };
        draw_preview(frame, app, above_status);
    }

    if let Some(overlay) = &app.overlay {
        draw_overlay(frame, app, overlay, area);
    }
}


/// the small bordered picture of a share being watched.
///
/// a terminal cell is not a pixel, so this is the share's brightness at block size,
/// inside a frame that says whose it is and that it is a preview. it sits over the
/// message area on purpose: it is the thing being watched, and it goes away when the
/// share does.
fn draw_preview(frame: &mut Frame, app: &App, area: Rect) {
    let Some(preview) = &app.preview else { return };
    if preview.columns == 0 || preview.rows == 0 || preview.blocks.is_empty() {
        return;
    }
    // big is most of the screen; small is the corner it normally lives in
    let (want_width, want_height) = if app.preview_big {
        (
            preview.columns as u16 * 2,
            (preview.rows as u16 * 2).max(area.height.saturating_sub(4)),
        )
    } else {
        (preview.columns as u16 + 2, preview.rows as u16 + 2)
    };
    let width = want_width.min(area.width.saturating_sub(2));
    let height = want_height.min(area.height.saturating_sub(2));
    if width < 12 || height < 5 {
        return;
    }
    let box_area = Rect {
        x: area.x + area.width.saturating_sub(width + 1),
        y: area.y + area.height.saturating_sub(height + 1),
        width,
        height,
    };
    frame.render_widget(Clear, box_area);

    let title = format!(" preview: {} ", preview.name);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(Span::styled(title, app.theme.style(Token::Muted)))
        .border_style(app.theme.style(Token::BorderFocus))
        .style(Style::default().bg(app.theme.color(Token::Overlay)));
    let inner = block.inner(box_area);
    frame.render_widget(block, box_area);

    // ten steps from dark to bright, which is all a cell can show
    const RAMP: [char; 10] = [' ', '.', ':', '-', '=', '+', '*', '#', '%', '@'];
    let lines: Vec<Line> = preview
        .blocks
        .iter()
        .take(inner.height as usize)
        .map(|row| {
            let text: String = row
                .iter()
                .take(inner.width as usize)
                .map(|brightness| {
                    let step = (usize::from(*brightness) * (RAMP.len() - 1)) / 100;
                    RAMP[step.min(RAMP.len() - 1)]
                })
                .collect();
            Line::from(Span::styled(text, app.theme.style(Token::Text)))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// the client itself
fn draw_main(frame: &mut Frame, app: &App, area: Rect) {
    let rows = Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).split(area);
    let main = rows[0];
    let status = rows[1];

    let rail_width = if main.width >= 100 { 18 } else { 3 };
    // the channel list keeps the width it was dragged to, within reason
    let channel_width = if main.width >= 60 {
        app.channel_width.get().clamp(12, 40).min(main.width / 2)
    } else {
        0
    };
    // the member list keeps the width it was set to, within reason. on a narrow screen
    // it is not worth a column of the conversation until someone asks for it, so there
    // it appears only while the cursor is in it
    let member_width = if main.width >= 110 {
        app.member_width.get().clamp(14, 40).min(main.width / 3)
    } else if app.focus == Pane::Members && main.width >= 60 {
        16
    } else {
        0
    };

    let columns = Layout::horizontal([
        Constraint::Length(rail_width),
        Constraint::Length(channel_width),
        Constraint::Min(30),
        Constraint::Length(member_width),
    ])
    .split(main);

    // the mouse needs to know where these went, so the draw pass writes them down
    app.regions.set(crate::app::Regions {
        rail: columns[0],
        channels: columns[1],
        messages: columns[2],
        members: columns[3],
        // filled in by the header when it draws a count, so a frame with none leaves it
        // empty rather than pointing at where the last one was
        header_threads: None,
    });

    draw_guilds(frame, app, columns[0]);
    draw_channels(frame, app, columns[1]);
    draw_conversation(frame, app, columns[2]);
    if member_width > 0 {
        draw_members(frame, app, columns[3]);
    }
    draw_status(frame, app, status);
}

/// a forum's posts, in place of the channel list
///
/// the forum's own name is the heading, so the pane says where the list came from,
/// and the post being read is the selected row
fn draw_posts(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let focused = app.focus == Pane::Channels;
    let block = pane_block(theme, "", focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some((_, name)) = &app.forum else {
        return;
    };
    let mut items: Vec<ListItem> = Vec::with_capacity(app.snapshot.posts.len() + 1);
    // the heading says when the list is narrowed, so a short list is never a mystery
    let filtered = app
        .post_filter
        .as_ref()
        .and_then(|id| {
            app.forum_tag_list
                .iter()
                .find(|(known, _)| known == id)
                .map(|(_, name)| name.clone())
        })
        // a narrow pane has to hold the forum and the tag, so this stays short
        .map(|tag| format!("# {name} · {tag}"))
        .unwrap_or_else(|| format!("# {name}"));
    items.push(ListItem::new(Line::from(Span::styled(
        fit(&filtered, inner.width as usize),
        theme.dim(Token::Faint).add_modifier(Modifier::BOLD),
    ))));
    for (index, post) in app.snapshot.posts.iter().enumerate() {
        let selected = index == app.post_index && focused;
        let marker = if selected { theme.icons.selection } else { "  " };
        // the tags go after the title, because a tag is what tells one post from
        // another at a glance and a forum without them is just a list of titles
        let tagged = if post.tags.is_empty() {
            fit(&post.title, (inner.width as usize).saturating_sub(3))
        } else {
            let tags = post.tags.join(", ");
            let room = (inner.width as usize).saturating_sub(3 + tags.chars().count() + 1);
            format!("{} {tags}", fit(&post.title, room.max(4)))
        };
        let spans = vec![
            Span::raw(" "),
            Span::styled(marker.to_owned(), theme.style(Token::Accent)),
            Span::styled(
                tagged,
                if selected {
                    theme.bold(Token::TextStrong)
                } else {
                    theme.style(Token::Text)
                },
            ),
        ];
        let line = Line::from(spans);
        items.push(if selected {
            ListItem::new(line).style(Style::default().bg(theme.color(Token::SurfaceAlt)))
        } else {
            ListItem::new(line)
        });
    }
    // the list scrolls with the selection, so walking a forum of thirty posts keeps
    // the row the keys are on in view instead of the first screenful for ever. the
    // heading is the first row, so the post under the cursor is one past its index
    let rows = inner.height as usize;
    let selected = (app.post_index + 1).min(items.len().saturating_sub(1));
    let mut state = ratatui::widgets::ListState::default();
    state.select(Some(selected));
    if rows > 0 && selected + 1 > rows {
        *state.offset_mut() = selected + 1 - rows;
    }
    frame.render_stateful_widget(List::new(items), inner, &mut state);
}

fn pane_block<'a>(theme: &Theme, title: &'a str, focused: bool) -> Block<'a> {
    let border_color = if focused {
        theme.color(Token::BorderFocus)
    } else {
        theme.color(Token::Border)
    };
    Block::default()
        .borders(Borders::RIGHT)
        .border_type(BorderType::Plain)
        .border_style(Style::default().fg(border_color))
        .title(Span::styled(
            title,
            if focused {
                theme.bold(Token::Accent)
            } else {
                theme.dim(Token::Muted)
            },
        ))
        .style(Style::default().bg(theme.color(Token::Surface)))
}

fn draw_guilds(frame: &mut Frame, app: &App, area: Rect) {
    if area.width == 0 {
        return;
    }
    let theme = &app.theme;
    let focused = app.focus == Pane::Guilds;
    let block = pane_block(theme, "", focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let wide = area.width >= 10;
    let items: Vec<ListItem> = app
        .snapshot
        .guilds
        .iter()
        .enumerate()
        .map(|(index, guild)| {
            let selected = index == app.guild_index;
            let marker = if selected { theme.icons.selection } else { "  " };
            let name = if wide {
                fit(&guild.name, inner.width as usize - 4)
            } else {
                guild.name.chars().take(1).collect::<String>().to_uppercase()
            };
            let mut spans = vec![Span::styled(
                format!("{marker}{name}"),
                if selected {
                    theme.bold(Token::Accent)
                } else if guild.unread > 0 {
                    theme.style(Token::Unread)
                } else {
                    theme.dim(Token::Muted)
                },
            )];
            if guild.mentions > 0 {
                spans.push(Span::styled(
                    format!(" {}", guild.mentions),
                    theme.bold(Token::Danger),
                ));
            } else if guild.id == "dm" && guild.unread > 0 {
                // a dm is a person waiting, not a channel with chatter, so its count
                // is worth a number: a coloured word does not say whether it is one
                // person or four
                spans.push(Span::styled(
                    format!(" {}", guild.unread),
                    theme.bold(Token::Unread),
                ));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();

    // the list scrolls with the selection, so a rail longer than the screen keeps the
    // server the keys are on in view
    let mut state = ratatui::widgets::ListState::default();
    state.select(Some(app.guild_index.min(items.len().saturating_sub(1))));
    frame.render_stateful_widget(List::new(items), inner, &mut state);
}

/// a forum's posts as tiles, in the main pane
///
/// each tile is a title and its tags, the selected one in the focus colour. the list
/// in the sidebar stays the thing the keys walk, so this cannot get out of step with
/// what enter will open
fn draw_post_grid(frame: &mut Frame, app: &App, area: Rect, focused: bool) {
    let theme = &app.theme;
    let name = app
        .forum
        .as_ref()
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| "posts".to_owned());
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(area);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!("# {name}"), theme.bold(Token::TextStrong)),
            Span::styled(
                format!("  {} posts", app.snapshot.posts.len()),
                theme.dim(Token::Faint),
            ),
        ])),
        rows[0],
    );
    if app.snapshot.posts.is_empty() {
        frame.render_widget(
            Paragraph::new("no posts yet, M starts one")
                .style(theme.dim(Token::Faint))
                .centered(),
            rows[1],
        );
        return;
    }
    let grid = rows[1];
    // the grid fills the width it was given rather than leaving a strip of nothing on
    // the right of a wide terminal: as many tiles as fit at a readable size, at most
    // four, and each one takes an equal share of the row
    let gap = 1u16;
    let narrowest = 26u16;
    // no more columns than there are posts, so two posts on a wide screen are two big
    // tiles rather than two small ones and a strip of nothing
    let columns = ((grid.width + gap) / (narrowest + gap))
        .clamp(1, 4)
        .min(app.snapshot.posts.len().max(1) as u16);
    let tile_width = (grid.width.saturating_sub(gap * columns.saturating_sub(1))) / columns;
    // a wider tile gets taller, because the picture is the point of a media channel and
    // four rows of it on a big screen is a stamp rather than a thumbnail
    let tile_height = if tile_width >= 34 { 11 } else { 8 };
    let visible = ((grid.height + gap) / (tile_height + gap)).max(1);
    // the grid scrolls with the selection, so walking a forum of thirty posts keeps
    // showing the one the keys are on rather than the first row forever
    let selected_row = app.post_index as u16 / columns;
    let first_row = if selected_row + 1 > visible {
        selected_row + 1 - visible
    } else {
        0
    };
    for (index, post) in app.snapshot.posts.iter().enumerate() {
        let column = index as u16 % columns;
        let row = index as u16 / columns;
        if row < first_row {
            continue;
        }
        let row = row - first_row;
        let x = grid.x + column * (tile_width + gap);
        let y = grid.y + row * (tile_height + gap);
        if y + tile_height > grid.bottom() || x >= grid.right() {
            break;
        }
        let tile = Rect {
            x,
            y,
            width: tile_width.min(grid.right().saturating_sub(x)),
            height: tile_height,
        };
        let selected = index == app.post_index && focused;
        let border = if selected {
            theme.color(Token::BorderFocus)
        } else {
            theme.color(Token::Border)
        };
        let box_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(border))
            .style(Style::default().bg(if selected {
                theme.color(Token::SurfaceAlt)
            } else {
                theme.color(Token::Surface)
            }));
        let inside = box_block.inner(tile);
        frame.render_widget(box_block, tile);
        if inside.width == 0 || inside.height == 0 {
            continue;
        }
        // the title takes at most two rows, so the picture under it has somewhere to
        // go whatever the title's length
        let title_rows = 2u16.min(inside.height);
        let mut text: Vec<Line> = wrap(&post.title, inside.width as usize)
            .into_iter()
            .take(title_rows as usize)
            .map(|line| {
                Line::from(Span::styled(
                    line,
                    if selected {
                        theme.bold(Token::TextStrong)
                    } else {
                        theme.style(Token::Text)
                    },
                ))
            })
            .collect();
        // the picture the post carries, drawn in what is left of the tile
        if let Some(preview) = app.post_previews.get(&post.id) {
            let picture_rows = inside.height.saturating_sub(title_rows);
            match &preview.path {
                Some(path) if picture_rows > 0 => {
                    let rendered = {
                        let mut cache = app.media.borrow_mut();
                        cache.get(path, inside.width, picture_rows).cloned()
                    };
                    match rendered {
                        Some(image) => text.extend(image.lines()),
                        None => text.push(Line::from(Span::styled(
                            fit("[picture]", inside.width as usize),
                            theme.dim(Token::Faint),
                        ))),
                    }
                }
                None if preview.url.is_some() => text.push(Line::from(Span::styled(
                    fit("loading the picture", inside.width as usize),
                    theme.dim(Token::Faint),
                ))),
                _ => {}
            }
        }
        // a post with no picture is not an empty frame: it gets the first of what it
        // said, which is what tells one text post from another
        if app
            .post_previews
            .get(&post.id)
            .map(|preview| preview.url.is_none())
            .unwrap_or(true)
        {
            let said = crate::markdown::plain(
                &app.post_previews
                    .get(&post.id)
                    .map(|preview| preview.text.clone())
                    .unwrap_or_default(),
            );
            // a tag row is worth keeping, so the words stop one row short of the
            // bottom when the post has tags: the tag is how a post is found again
            let keep_for_tags = if post.tags.is_empty() { 0 } else { 1 };
            let room = inside.height.saturating_sub(keep_for_tags);
            if !said.trim().is_empty() {
                for line in wrap(&said, inside.width as usize) {
                    if (text.len() as u16) >= room {
                        break;
                    }
                    text.push(Line::from(Span::styled(line, theme.dim(Token::Muted))));
                }
            }
        }
        // the tags go on the last row the title and picture did not use, so a tile
        // with tags cannot push either out
        if !post.tags.is_empty() && (text.len() as u16) < inside.height {
            text.push(Line::from(Span::styled(
                post.tags.join(", "),
                theme.dim(Token::Faint),
            )));
        }
        frame.render_widget(Paragraph::new(text), inside);
    }
}

fn draw_channels(frame: &mut Frame, app: &App, area: Rect) {
    if area.width == 0 {
        return;
    }
    if app.forum.is_some() {
        draw_posts(frame, app, area);
        return;
    }
    let theme = &app.theme;
    let focused = app.focus == Pane::Channels;
    let block = pane_block(theme, "", focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut items: Vec<ListItem> = Vec::new();
    // where the channel the keys are on lands in the list, which is not its own index:
    // a category and the people in a call take rows of their own
    let mut selected_item = None;
    // which channel each row belongs to, so a click can be answered with the channel
    // that is drawn there rather than with a list index that counts headings and hidden
    // rows as if they were channels
    let mut drawn: Vec<usize> = Vec::new();
    for (index, channel) in app.snapshot.channels.iter().enumerate() {
        let start = items.len();
        'rows: {
            let selected = index == app.channel_index && focused;
            // a folded category is one row standing in for what is under it, so the rows
            // it hides are not drawn at all
            if app.hidden_by_fold(index) {
                break 'rows;
            }
            if channel.is_category {
                let folded = app.folded(&channel.id);
                let (mentions, unread) = app.section_counts(index);
                // a shut category carries the thread marker as well as the count, so the
                // name leaves room for both rather than being cut off by them
                let threads_waiting = if folded {
                    app.section_unread_threads(index)
                } else {
                    0
                };
                let thread_badge = thread_badge(theme, threads_waiting);
                // the marker takes two cells and the name sits between it and what rides
                // after it: the count with a space before it, or the dot when there is no
                // count, and the badge, whose own leading space is part of it. counting
                // that space twice cut the name of a category with room to spare
                let tail = if mentions > 0 {
                    1 + mentions.to_string().len()
                } else if unread {
                    1 + theme.icons.unread.chars().count()
                } else {
                    0
                };
                let name = fit(
                    &channel.name,
                    (inner.width as usize)
                        .saturating_sub(2 + tail + thread_badge.chars().count()),
                );
                let mut spans = vec![
                    Span::styled(
                        if folded { "\u{25b8} " } else { "\u{25be} " }.to_owned(),
                        theme.dim(Token::Faint),
                    ),
                    Span::styled(
                        name,
                        if selected {
                            theme.bold(Token::TextStrong)
                        } else {
                            theme.dim(Token::Faint).add_modifier(Modifier::BOLD)
                        },
                    ),
                ];
                // what is inside a shut category is still waiting, so the count rides on
                // the row that stands in for it: a fold must never hide a mention
                if mentions > 0 {
                    spans.push(Span::styled(
                        format!(" {mentions}"),
                        theme.bold(Token::Danger),
                    ));
                } else if unread {
                    spans.push(Span::styled(
                        format!(" {}", theme.icons.unread),
                        theme.style(Token::Unread),
                    ));
                }
                // and a thread waiting inside a shut category rides here too, so folding
                // one away does not make it invisible. only when it is shut: an open
                // category's channel rows carry the marker themselves, and two markers for
                // one thread is noise
                if !thread_badge.is_empty() {
                    spans.push(Span::styled(thread_badge, theme.style(Token::Unread)));
                }
                let line = Line::from(spans);
                if selected {
                    selected_item = Some(items.len());
                    items.push(
                        ListItem::new(line)
                            .style(Style::default().bg(theme.color(Token::SurfaceAlt))),
                    );
                } else {
                    items.push(ListItem::new(line));
                }
                break 'rows;
            }
            let glyph = if channel.is_voice {
                theme.icons.voice_channel
            } else {
                theme.icons.text_channel
            };
            let marker = if selected { theme.icons.selection } else { "  " };
            // the same room rule as a category row: the marker and the type glyph are
            // fixed, the badge and the count or dot are not, and a name fitted as if they
            // were not there pushes them off the end of the row
            let thread_badge = thread_badge(theme, app.channel_unread_threads(&channel.id));
            let (tail, tail_style) = if channel.mentions > 0 {
                (format!(" {}", channel.mentions), theme.bold(Token::Danger))
            } else if channel.unread {
                (
                    format!(" {}", theme.icons.unread),
                    theme.style(Token::Unread),
                )
            } else {
                (String::new(), theme.style(Token::Unread))
            };
            let name_width = (inner.width as usize).saturating_sub(
                4 + thread_badge.chars().count() + tail.chars().count(),
            );
            let mut spans = vec![
                Span::styled(marker.to_owned(), theme.style(Token::Accent)),
                Span::styled(format!("{glyph} "), theme.dim(Token::Faint)),
                Span::styled(
                    fit(&channel.name, name_width),
                    if selected {
                        theme.bold(Token::TextStrong)
                    } else if channel.unread {
                        theme.bold(Token::Unread)
                    } else {
                        theme.style(Token::Muted)
                    },
                ),
            ];
            // a thread that has gone on without you is a thing to know about while
            // looking at the channel it hangs off, so the row carries the thread glyph
            if !thread_badge.is_empty() {
                spans.push(Span::styled(thread_badge, theme.style(Token::Unread)));
            }
            if !tail.is_empty() {
                spans.push(Span::styled(tail, tail_style));
            }
            let line = Line::from(spans);
            if selected {
                selected_item = Some(items.len());
                items.push(
                    ListItem::new(line).style(Style::default().bg(theme.color(Token::SurfaceAlt))),
                );
            } else {
                items.push(ListItem::new(line));
            }
        }

        // the people in the call sit under the channel they are in, indented, so a
        // voice channel with people in it looks occupied at a glance
        if channel.is_voice && app.voice.as_deref() == Some(channel.id.as_str()) {
            for (position, member) in app.voice_members.iter().enumerate() {
                // the person the keys act on is marked, so a key press is never a guess
                let picked = position == app.voice_index;
                let marker = if picked { theme.icons.selection } else { "  " };
                let mut spans = vec![
                    Span::styled(" ".to_owned(), theme.style(Token::Faint)),
                    Span::styled(marker.to_owned(), theme.style(Token::Accent)),
                    // a filled dot for someone talking, a hollow one for someone quiet,
                    // so a call can be read at a glance with the sound off
                    Span::styled(
                        if member.speaking { "\u{25cf} " } else { "\u{25cb} " }.to_owned(),
                        if member.speaking {
                            theme.style(Token::Accent)
                        } else {
                            theme.dim(Token::Faint)
                        },
                    ),
                    Span::styled(
                        fit(&member.name, (inner.width as usize).saturating_sub(6)),
                        if picked {
                            theme.bold(Token::TextStrong)
                        } else {
                            theme.style(Token::Muted)
                        },
                    ),
                ];
                if member.muted || member.local_muted {
                    spans.push(Span::styled(" muted".to_owned(), theme.dim(Token::Faint)));
                }
                if member.deaf {
                    spans.push(Span::styled(" deaf".to_owned(), theme.dim(Token::Faint)));
                }
                if member.gain != 100 {
                    spans.push(Span::styled(
                        format!(" {}%", member.gain),
                        theme.dim(Token::Faint),
                    ));
                }
                items.push(ListItem::new(Line::from(spans)));
            }
            // the filter is the one part of a call with no sound of its own, so the
            // channel says whether it is on rather than leaving it to be guessed
            items.push(ListItem::new(Line::from(vec![
                Span::styled("     ".to_owned(), theme.style(Token::Faint)),
                Span::styled(
                    if app.settings.noise_suppression {
                        "f filter on"
                    } else {
                        "f filter off"
                    }
                    .to_owned(),
                    theme.dim(Token::Faint),
                ),
            ])));
            // the camera gets its own line rather than riding along: the sidebar is
            // narrow, and a second thing on the same line is a thing that gets clipped
            if app.camera {
                items.push(ListItem::new(Line::from(vec![
                    Span::styled("     ".to_owned(), theme.style(Token::Faint)),
                    Span::styled("camera on".to_owned(), theme.dim(Token::Faint)),
                ])));
            }
        } else if channel.is_voice {
            // a voice channel other people are sitting in says who, so a server with
            // four of them is not four blank lines
            if let Some((_, people)) =
                app.snapshot.voice_rooms.iter().find(|(id, _)| id == &channel.id)
            {
                for person in people {
                    let mut spans = vec![
                        Span::styled("     ".to_owned(), theme.style(Token::Faint)),
                        Span::styled(
                            fit(&person.name, (inner.width as usize).saturating_sub(10)),
                            theme.style(Token::Muted),
                        ),
                    ];
                    if person.muted {
                        spans.push(Span::styled(" muted".to_owned(), theme.dim(Token::Faint)));
                    }
                    if person.deaf {
                        spans.push(Span::styled(" deaf".to_owned(), theme.dim(Token::Faint)));
                    }
                    items.push(ListItem::new(Line::from(spans)));
                }
            }
        }
        // every row this channel drew belongs to it: its own line, the people sitting in
        // it, the filter and the camera. a click on any of them means this channel
        for _ in start..items.len() {
            drawn.push(index);
        }
    }

    // the list scrolls with the selection, so a server with more channels than the pane
    // keeps the channel the keys are on in view
    let mut state = ratatui::widgets::ListState::default();
    if let Some(selected) = selected_item {
        state.select(Some(selected));
    }
    frame.render_stateful_widget(List::new(items), inner, &mut state);

    // where each channel ended up on screen. the list scrolled itself to keep the
    // selection in view, so the offset comes from the state the widget just filled in
    let offset = state.offset() as isize;
    let mut rows: Vec<Option<(u16, u16)>> = vec![None; app.snapshot.channels.len()];
    for (item, channel) in drawn.iter().enumerate() {
        let row = item as isize - offset;
        if row < 0 || row >= inner.height as isize {
            continue;
        }
        let y = inner.y + row as u16;
        rows[*channel] = Some((y, y));
    }
    *app.channel_rows.borrow_mut() = rows;
}

fn draw_conversation(frame: &mut Frame, app: &App, area: Rect) {
    // on a cramped screen the channel list takes half the width and the people in the
    // call are squeezed into it, so the call gets a line of its own above the box:
    // which call, who is in it, and how to get out
    let call_strip = area.width < 40 && app.voice.is_some();
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(if call_strip { 1 } else { 0 }),
        Constraint::Length(composer_height(app, area.width)),
    ])
    .split(area);

    draw_header(frame, app, rows[0]);
    draw_messages(frame, app, rows[1]);
    draw_typing(frame, app, rows[2]);
    if call_strip {
        draw_call_strip(frame, app, rows[3]);
    }
    draw_composer(frame, app, rows[4]);
    draw_autocomplete(frame, app, rows[1]);
}

/// the one line a narrow screen gets about the call it is sitting in
///
/// the channel list holds this on a wide screen, and it is the only place the keys
/// for leaving a call are written down, so a narrow screen needs its own copy
fn draw_call_strip(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let name = app
        .voice
        .as_ref()
        .and_then(|id| app.snapshot.channels.iter().find(|channel| &channel.id == id))
        .map(|channel| channel.name.clone())
        .unwrap_or_else(|| "call".to_owned());
    // the way out comes straight after the name, because a line this short can end up
    // clipped and the thing it can least afford to lose is how to leave
    let head = format!(" {}{name} ", theme.icons.voice_channel);
    let keys = "m mute  v leave";
    let mut spans = vec![
        Span::styled(head.clone(), theme.style(Token::Ok)),
        Span::styled(keys.to_owned(), theme.dim(Token::Muted)),
    ];
    let mut used = head.chars().count() + keys.chars().count();
    let mut extras: Vec<(&str, Style)> = Vec::new();
    if app.mic_open {
        extras.push(("  mic open", theme.style(Token::Ok)));
    }
    if app.sharing {
        extras.push(("  sharing", theme.dim(Token::Info)));
    }
    if app.camera {
        extras.push(("  camera on", theme.dim(Token::Info)));
    }
    for (text, style) in extras {
        if used + text.chars().count() <= area.width as usize {
            used += text.chars().count();
            spans.push(Span::styled(text, style));
        }
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(theme.color(Token::SurfaceAlt))),
        area,
    );
}

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    // a thread is a channel with a parent, and the header says so, so nobody wonders
    // why the message list changed under them
    let (icon, name) = match &app.thread_open {
        Some((_, name)) => (theme.icons.thread.to_owned(), name.clone()),
        None => (theme.icons.text_channel.to_owned(), app.snapshot.channel_name.clone()),
    };
    let mut spans = vec![
        Span::styled(icon + " ", theme.dim(Token::Faint)),
        Span::styled(name, theme.bold(Token::TextStrong)),
    ];
    // a thread is a channel with a parent, so the header says which channel it hangs
    // off: a message list that changed under the reader should say why
    let mut where_it_is = 0;
    if let Some((_, parent)) = &app.snapshot.thread_parent {
        let suffix = format!("  in #{parent}");
        where_it_is = suffix.chars().count();
        spans.push(Span::styled(suffix, theme.dim(Token::Faint)));
    }
    // what the channel holds that is not a message: the threads under it, and how many
    // of those have gone on without you. the rail's marker says one is waiting; this
    // says how many there are at all, which is the question the channel is open for.
    // inside a thread the count would be about the parent channel, so it is left off
    let threads_here = if app.thread_open.is_some() {
        String::new()
    } else {
        let id = app.reading_channel().unwrap_or_default();
        let all = app.snapshot.threads.iter().filter(|t| t.parent_id == id).count();
        let waiting = app.channel_unread_threads(&id) as usize;
        match (all, waiting) {
            (0, _) => String::new(),
            (1, 0) => format!("{} 1 thread", theme.icons.thread),
            (1, _) => format!("{} 1 thread, unread", theme.icons.thread),
            (n, 0) => format!("{} {n} threads", theme.icons.thread),
            (n, w) => format!("{} {n} threads, {w} unread", theme.icons.thread),
        }
    };
    let right = threads_here.chars().count();
    if let Some(topic) = &app.snapshot.channel_topic {
        let used = app.snapshot.channel_name.len() + 3 + where_it_is;
        let room = (area.width as usize).saturating_sub(used + 2 + if right > 0 { right + 2 } else { 0 });
        if room > 8 {
            spans.push(Span::styled(
                format!("  {}", fit(topic, room)),
                theme.dim(Token::Muted),
            ));
        }
    }
    if right > 0 {
        // the count sits at the right edge, where the header's asides live, and the gap
        // between it and the topic is what is left of the line
        let left: usize = spans.iter().map(|span| span.content.chars().count()).sum();
        // one cell of air between the count and the pane's edge, the same gap the topic
        // keeps from it
        let gap = (area.width as usize).saturating_sub(left + right + 1).max(1);
        // where it landed, so a click on it can be answered rather than landing on the
        // conversation underneath
        let mut regions = app.regions.get();
        let from = area.x as usize + left + gap;
        regions.header_threads = Some((
            area.y,
            from as u16,
            (from + right).saturating_sub(1) as u16,
        ));
        app.regions.set(regions);
        spans.push(Span::styled(" ".repeat(gap), theme.dim(Token::Muted)));
        spans.push(Span::styled(
            threads_here,
            theme.dim(Token::Unread),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans))
            .style(Style::default().bg(theme.color(Token::Surface))),
        area,
    );
}

fn draw_typing(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let text = if app.snapshot.typing.is_empty() {
        String::new()
    } else {
        format!(" {}", app.snapshot.typing.join(", "))
    };
    frame.render_widget(
        Paragraph::new(text).style(
            Style::default()
                .fg(theme.color(Token::Muted))
                .bg(theme.color(Token::Surface))
                .add_modifier(Modifier::ITALIC),
        ),
        area,
    );
}

/// the rows that draw a message's pictures side by side
///
/// a picture that has not been drawn yet keeps its column, so the ones beside it do
/// not jump about as they arrive
fn picture_rows(
    images: &[Option<crate::media::Rendered>],
    names: &[String],
    room: u16,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let rows = images
        .iter()
        .filter_map(|image| image.as_ref())
        .map(|image| image.lines().len())
        .max()
        .unwrap_or(0);
    let mut out = Vec::new();
    for row in 0..rows {
        let mut spans = vec![Span::raw("          ")];
        for (index, image) in images.iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw(" "));
            }
            match image {
                Some(image) => match image.lines().get(row) {
                    Some(line) => spans.extend(line.spans.iter().cloned()),
                    // a shorter picture leaves its columns empty rather than pulling
                    // the next one left and breaking the row
                    None => spans.push(Span::raw(" ".repeat(image.width as usize))),
                },
                None => spans.push(Span::styled(
                    fit(
                        &format!("[{}]", names.get(index).cloned().unwrap_or_default()),
                        room as usize,
                    ),
                    theme.dim(Token::Faint),
                )),
            }
        }
        out.push(Line::from(spans));
    }
    out
}

fn composer_height(app: &App, width: u16) -> u16 {
    // a line that wraps takes more than one row, so the box grows with what is
    // actually drawn rather than with the newlines in the text
    let width = (width as usize).max(1);
    let lines: usize = app
        .composer
        .lines()
        .map(|line| wrap(line, width).len())
        .sum::<usize>()
        .max(1);
    let banner = u16::from(composer_banner(app).is_some());
    (lines as u16 + banner + 2).clamp(3, 10)
}

/// what the command being typed wants next
///
/// the words after the name pick the option: a word with no space after it is the one
/// being filled in, and once it is followed by a space the next option is the one
/// coming. a name still being typed is left to the autocomplete, which is already
/// listing the names it could be
fn command_hint(app: &App) -> Option<String> {
    let rest = app.composer.strip_prefix('/')?;
    let at = rest.find(char::is_whitespace)?;
    let name = &rest[..at];
    let args = rest[at..].trim_start();
    let command = app
        .snapshot
        .commands
        .iter()
        .find(|command| command.name.eq_ignore_ascii_case(name))?;
    let wanted = command.wanted_next(args)?;
    Some(format!("/{} takes {wanted}", command.name))
}

/// what the composer is doing, when it is doing more than sending
fn composer_banner(app: &App) -> Option<String> {
    // a message past the limit is the one thing that stops the next enter, so it is said
    // before anything else the box is doing, including an edit that will not save
    let counted = app.composer.chars().count();
    if counted > crate::app::MESSAGE_LIMIT {
        return Some(format!(
            "{} over - enter will not send it",
            counted - crate::app::MESSAGE_LIMIT
        ));
    }
    if app.edit_target.is_some() {
        return Some("editing this message - enter saves, esc cancels".to_owned());
    }
    // held files are the one thing on screen that will go out on the next enter, so
    // they are named with the key that drops them as well as the one that sends them.
    // one file is named; more than one is counted, because the banner is a single line
    // and a list of names would push the keys off the end of it, and the picker marks
    // the files themselves
    if !app.pending_files.is_empty() {
        // the size sits beside the name, because a file's weight is the one thing that
        // decides whether it will go, and a wait followed by a refusal is the worst way
        // to find that out
        let size: u64 = app
            .pending_files
            .iter()
            .map(|path| std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0))
            .sum();
        let weighed = janem_discord::size_words(size);
        return Some(if app.pending_files.len() == 1 {
            let name = crate::app::name_of(&app.pending_files[0]);
            // a long name gives way rather than pushing the keys off the line, and it
            // gives way in the middle so the extension is still on screen
            format!("{} {weighed} - enter sends, esc drops", fit_tail(&name, 24))
        } else {
            format!(
                "{} files, {weighed} - enter sends, esc drops",
                app.pending_files.len()
            )
        });
    }
    // a command with more to it than a name says what it is still asking for, so the
    // order of its options and the words a choice will take are never a guess
    if let Some(hint) = command_hint(app) {
        return Some(hint);
    }
    // a suggestion list is a list, so the line says which keys take the one picked and
    // which walk it, and those come from the file as well
    if app.autocomplete.is_some() {
        return Some(format!(
            "{} takes the one picked, {} and {} walk it",
            app.keymap.keys_label(crate::keymap::Binding::Complete),
            app.keymap.keys_label(crate::keymap::Binding::SuggestNext),
            app.keymap.keys_label(crate::keymap::Binding::SuggestPrev),
        ));
    }
    // a channel with a slow mode is worth knowing about before the send that waits,
    // because a box that refuses for no visible reason looks broken
    if let Some(row) = app.selected_channel() {
        // a hold that came from discord's own rate limit counts down even in a channel
        // with no slow mode of its own, because that is the wait that will be enforced
        if let Some(wait) = crate::app::slow_mode_wait(app, &row.id) {
            // the wait is named for what caused it: a channel with no slow mode of its
            // own that says "slow mode" is a sentence about the wrong thing
            return Some(if crate::app::rate_limited(app, &row.id) {
                format!("discord is holding this channel for {wait}s")
            } else {
                format!("slow mode: {wait}s left before the next message")
            });
        }
        if row.slow_mode > 0 {
            return Some(format!("slow mode: one message every {}s", row.slow_mode));
        }
    }
    if let Some(forum) = &app.posting {
        let name = app
            .snapshot
            .channels
            .iter()
            .find(|channel| &channel.id == forum)
            .map(|channel| channel.name.clone())
            .unwrap_or_else(|| "this forum".to_owned());
        let chosen: Vec<String> = app
            .post_tags
            .iter()
            .filter_map(|id| {
                app.forum_tag_list
                    .iter()
                    .find(|(known, _)| known == id)
                    .map(|(_, name)| name.clone())
            })
            .collect();
        // the tags come first after the forum, because the banner is drawn at the
        // composer's width and a long sentence would push the part that changes off the
        // end. the title rule is in the notice that started the post.
        let tagged = if chosen.is_empty() {
            "tab picks tags".to_owned()
        } else {
            format!("tags: {}", chosen.join(", "))
        };
        return Some(format!("posting in {} - {}", fit(&name, 14), fit(&tagged, 26)));
    }
    if let Some((_, author)) = &app.reply_to {
        return Some(format!("replying to {} - enter sends, esc cancels", fit(author, 16)));
    }
    // a thread is a channel of its own with the parent's messages out of sight, so the
    // line says which one a message would answer in
    app.thread_open.as_ref().map(|(_, name)| match &app.snapshot.thread_parent {
        // the thread's name and the channel it hangs off, so the line says where the
        // words go as well as what they answer, the same place the header names
        // the composer is 56 cells at its narrowest, and the thread's name matters more
        // than a reminder that enter sends, which the placeholder below already says: so
        // the line names the thread, the channel it hangs off, and the way out
        Some((_, parent)) => format!("{} in #{} - esc leaves", fit(name, 18), fit(parent, 16)),
        None => format!("into {} - enter sends here, esc leaves", fit(name, 18)),
    })
}

/// what a row says about unread threads: nothing, the glyph, or the glyph and how many
///
/// one thread and four threads are different reasons to open a channel, so the count is
/// there when there is more than one to count
fn thread_badge(theme: &Theme, waiting: u32) -> String {
    match waiting {
        0 => String::new(),
        1 => format!(" {}", theme.icons.thread),
        n => format!(" {}{n}", theme.icons.thread),
    }
}

fn draw_messages(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let focused = app.focus == Pane::Messages;
    let block = Block::default().style(Style::default().bg(theme.color(Token::Surface)));
    let mut inner = block.inner(area);
    frame.render_widget(block, area);

    // a forum or media channel with nothing open shows its posts as tiles: a channel
    // of pictures is looked at rather than read down a list, and the sidebar keeps the
    // one line per post that the keys already walk
    if app.forum.is_some() && app.snapshot.messages.is_empty() {
        draw_post_grid(frame, app, inner, focused);
        return;
    }

    if app.snapshot.messages.is_empty() {
        frame.render_widget(
            Paragraph::new("no messages yet, say something").style(theme.dim(Token::Faint)).centered(),
            inner,
        );
        return;
    }

    // while the connection is down the list below is only what janem had, and a list
    // that says nothing about that reads as if nothing has been said since. the line is
    // here rather than only in the status line because this is where the eyes are, and
    // it takes its row out of the list rather than covering the top message
    if let Some(said) = stale_line(app) {
        if inner.height > 1 {
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(said, theme.style(Token::Warn)))),
                Rect {
                    x: inner.x + 1,
                    y: inner.y,
                    width: inner.width.saturating_sub(1),
                    height: 1,
                },
            );
            inner = Rect {
                x: inner.x,
                y: inner.y + 1,
                width: inner.width,
                height: inner.height - 1,
            };
        }
    }

    let width = inner.width as usize;
    // where the divider goes: the message just after the newest one this channel had
    // when it was last left, when that message is still in the list
    let mark_at = app.first_unread();
    let mut lines: Vec<Line> = Vec::new();
    // where each message starts and ends in line space, so the rows it lands on can be
    // worked out once the scroll is known
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(app.snapshot.messages.len());
    // a conversation read across midnight stops being a wall of clocks when the day
    // changes: a line says which day the messages under it belong to
    let mut day_shown: Option<String> = None;
    for (index, message) in app.snapshot.messages.iter().enumerate() {
        if let Some(day) = message.at.map(|at| crate::app::day_label(at, app.now)) {
            if !day.is_empty() && day_shown.as_deref() != Some(day.as_str()) {
                lines.push(Line::from(Span::styled(
                    format!("\u{2500}\u{2500} {day} "),
                    theme.style(Token::Accent),
                )));
            }
            if !day.is_empty() {
                day_shown = Some(day);
            }
        }
        // the line where what arrived since the last visit starts, drawn once
        if mark_at == Some(index) {
            // how much is new and who said the newest of it, because "something new"
            // and "three things from agneya" are different reasons to read up
            let fresh = app.snapshot.messages.len().saturating_sub(index);
            let last = app
                .snapshot
                .messages
                .last()
                .map(|row| row.author.clone())
                .unwrap_or_default();
            let said = if app.unread_beyond_page() {
                // the page does not hold the message the reader stopped at, so what is
                // new is at least this much and a number would be a guess
                format!("\u{2500}\u{2500} more new than this page holds, {last} last ")
            } else if fresh == 1 {
                format!("\u{2500}\u{2500} one new message from {last} ")
            } else {
                format!("\u{2500}\u{2500} {fresh} new since you were last here, {last} last ")
            };
            lines.push(Line::from(Span::styled(said, theme.style(Token::Accent))));
        }
        let selected = index == app.message_index && focused;
        let together = grouped(index, app);
        let editing = app.edit_target.as_deref() == Some(message.id.as_str());
        let start = lines.len();
        lines.extend(message_lines(theme, message, width, selected, editing, &app.media, together));
        spans.push((start, lines.len().saturating_sub(1)));
        // a gap is what makes a new message look new, so a message that belongs with the
        // one above it does not get one
        if !together {
            lines.push(Line::from(""));
        }
    }

    // when the cursor is up in the history the bottom row is given to a line that says
    // how much is below it, so a channel that has grown under the window is not silent
    // about it, and the key that goes there is named rather than remembered
    let below = app.below();
    let counted = below > 0 && inner.height > 1;
    let height = if counted {
        inner.height as usize - 1
    } else {
        inner.height as usize
    };
    let total = lines.len();
    // the window follows the cursor. with the cursor on the newest message it sits at
    // the bottom, the way every chat client does, and walking up the list brings the
    // window up to the message under the cursor, with a line or two of what came before
    // it. without this the window never moved, so a message above it could be picked
    // with the keys and never be seen
    let bottom = total.saturating_sub(height);
    let mut skip = bottom;
    if let Some((start, end)) = spans.get(app.message_index).copied() {
        if start < skip {
            skip = start.saturating_sub(2);
        } else if end >= skip + height {
            skip = (end + 1).saturating_sub(height);
        }
        skip = skip.min(bottom);
    }
    // which messages are on screen: the window starts at the skip, so a message is
    // visible when its own lines reach past it
    let on_screen: Vec<usize> = spans
        .iter()
        .enumerate()
        .filter(|(_, (start, end))| *end >= skip && *start < total)
        .map(|(index, _)| index)
        .collect();
    *app.visible_messages.borrow_mut() = on_screen;
    let mut visible: Vec<Line> = lines.into_iter().skip(skip).collect();
    // newest sits at the bottom, like every chat client ever
    let pad = height.saturating_sub(visible.len());
    while visible.len() < height {
        visible.insert(0, Line::from(""));
    }

    // the rows a click can land on, in the coordinates the mouse reports
    let rows: Vec<(u16, u16)> = spans
        .iter()
        .map(|(start, end)| {
            let top = inner.y as usize + pad + start.saturating_sub(skip);
            let bottom = inner.y as usize + pad + end.saturating_sub(skip);
            (top as u16, bottom as u16)
        })
        .collect();
    *app.message_rows.borrow_mut() = rows;
    let padded = Rect {
        x: inner.x + 1,
        y: inner.y,
        width: inner.width.saturating_sub(1),
        height: height as u16,
    };
    frame.render_widget(Paragraph::new(visible), padded);

    if counted {
        let said = format!(
            "{} more below - {} goes to the newest",
            below,
            app.keymap.keys_label(crate::keymap::Binding::Newest)
        );
        let at = Rect {
            x: inner.x + 1,
            y: inner.y + inner.height - 1,
            width: inner.width.saturating_sub(1),
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(fit(&said, at.width as usize)).style(theme.dim(Token::Muted)),
            at,
        );
    }
}

/// what the member list says about its dots while the connection is down
///
/// a presence dot is a claim about somebody else right now, so it is the one thing in
/// the lists that is actively misleading when it is old. an unread count is a count of
/// what already arrived, which stays true whether or not the socket is up.
///
/// the words depend on how wide the pane is, because a member list beside a wide
/// conversation is roomy and the same list on a small terminal is sixteen columns
fn presence_note(app: &App, width: usize) -> Option<&'static str> {
    match &app.snapshot.connection {
        Connection::Reconnecting { .. } | Connection::Offline { .. } => Some(if width >= 17 {
            "presence is old"
        } else {
            "dots are old"
        }),
        _ => None,
    }
}

/// what the pane says while the connection is down, if anything
///
/// the status line names the state; this says what the state means for the messages
/// below, which is a different sentence and the one somebody reading needs. it stays
/// short because the pane is narrow on a small terminal
fn stale_line(app: &App) -> Option<String> {
    let waited = app
        .reconnecting_since
        .map(|since| since.elapsed().as_secs())
        .unwrap_or(0);
    let head = if waited >= 5 {
        format!("reconnecting for {waited}s")
    } else {
        "reconnecting".to_owned()
    };
    match &app.snapshot.connection {
        Connection::Reconnecting { resumable: true } => {
            Some(format!("{head} - the list may be behind"))
        }
        // a fresh session means the events in the gap are gone for good, which is a
        // different thing to tell someone than "wait a moment"
        Connection::Reconnecting { resumable: false } => {
            Some(format!("{head} - some will not arrive"))
        }
        Connection::Offline { .. } => Some("offline - nothing new will arrive".to_owned()),
        _ => None,
    }
}

/// whether a message belongs to the one above it: same person, close in time, and
/// neither of them the first in the channel
///
/// five minutes is the rule every chat client settled on. two messages with no clock
/// to compare are never grouped, because guessing would put words under the wrong name
fn grouped(index: usize, app: &App) -> bool {
    let Some(message) = app.snapshot.messages.get(index) else {
        return false;
    };
    let Some(before) = index.checked_sub(1).and_then(|at| app.snapshot.messages.get(at)) else {
        return false;
    };
    if message.author != before.author {
        return false;
    }
    // a message that starts a thread or answers another one is its own thing even when
    // the same person wrote it a moment ago
    if message.thread_id.is_some() || message.reply_to.is_some() {
        return false;
    }
    match (before.at, message.at) {
        (Some(before), Some(now)) => now >= before && now - before <= 300,
        _ => false,
    }
}

fn message_lines<'a>(
    theme: &Theme,
    message: &MessageRow,
    width: usize,
    selected: bool,
    // true when the box below is changing this message, which is marked down its whole
    // height so the history says which one it is and not only the banner
    editing: bool,
    media: &std::cell::RefCell<crate::media::ImageCache>,
    // true when the message above is the same person's, close in time: the name and
    // the clock are already on screen, so only the body is drawn
    grouped: bool,
) -> Vec<Line<'a>> {
    let avatar_color = AVATAR_HUES[(message.author_hue as usize) % AVATAR_HUES.len()];
    let background = if selected { Some(theme.color(Token::SurfaceAlt)) } else { None };
    let body_width = width.saturating_sub(12).max(10);

    // the bar sits in the first column of every line of the message, so it reads as one
    // block being worked on rather than a label on the first line
    let mark = if editing { "\u{258e}" } else { " " };
    let lead = |theme: &Theme| -> Vec<Span<'static>> {
        vec![
            Span::styled(mark.to_owned(), theme.style(Token::Accent)),
            Span::raw("         "),
        ]
    };

    let mut header = vec![
        Span::styled(mark.to_owned(), theme.style(Token::Accent)),
        Span::styled(format!("{} ", message.initials), Style::default().fg(Color::Black).bg(avatar_color)),
        Span::raw(" "),
        Span::styled(message.author.clone(), theme.bold(Token::TextStrong)),
        Span::raw(" "),
        Span::styled(message.time.clone(), theme.dim(Token::Muted)),
    ];
    if message.edited {
        header.push(Span::styled(format!(" {}", theme.icons.edited), theme.dim(Token::Faint)));
    }
    if message.pending {
        header.push(Span::styled(format!(" {}", theme.icons.pending), theme.dim(Token::Faint)));
    }
    if message.failed {
        header.push(Span::styled(format!(" {}", theme.icons.failed), theme.style(Token::Danger)));
    }

    // a grouped message drops its own header, and the body keeps the same indent it
    // would have had, so it lines up under the message it belongs to
    let mut lines: Vec<Line> = if grouped { Vec::new() } else { vec![Line::from(header)] };
    // a grouped message has no header of its own, so its clock goes in the gutter where
    // the avatar would be: the time a thing was said is worth keeping even when the name
    // is not repeated
    let mut gutter = "         ".to_owned();
    if grouped {
        gutter = format!("{:>8} ", message.time);
    }
    // who a reply answers, above the body it belongs to: the message itself is one
    // keypress away in the actions list, and this is what says there is one
    if let Some((_, author)) = &message.reply_to {
        let mut spans = lead(theme);
        spans.push(Span::styled(
            format!("\u{21a9} replying to {author}"),
            theme.dim(Token::Faint),
        ));
        lines.push(Line::from(spans));
    }
    for (at, line) in crate::markdown::lines(&message.body, theme, body_width).into_iter().enumerate() {
        let mut spans = if at == 0 && grouped {
            vec![
                Span::styled(mark.to_owned(), theme.style(Token::Accent)),
                Span::styled(gutter.clone(), theme.dim(Token::Faint)),
            ]
        } else {
            lead(theme)
        };
        spans.extend(line.spans);
        lines.push(Line::from(spans));
    }
    // an embed, a sticker or a poll sits under the body, dimmer than it, because it
    // is context for what was said rather than what was said
    for extra in &message.extras {
        for line in wrap_kept(extra, body_width) {
            let mut spans = lead(theme);
            spans.push(Span::styled(line, theme.dim(Token::Muted)));
            lines.push(Line::from(spans));
        }
    }
    for attachment in &message.attachments {
        // a long file name wraps under its own icon rather than running off the edge
        for (index, line) in wrap(attachment, body_width.saturating_sub(2))
            .into_iter()
            .enumerate()
        {
            let mut spans = lead(theme);
            if index == 0 {
                spans.push(Span::styled(
                    format!("{} ", theme.icons.attachment),
                    theme.style(Token::Info),
                ));
            } else {
                spans.push(Span::raw("  "));
            }
            spans.push(Span::styled(line, theme.style(Token::Info)));
            lines.push(Line::from(spans));
        }
    }
    if !message.medias.is_empty() {
        // the pictures go under the attachment line in a row, so a post of four
        // screenshots reads as four pictures rather than one and a promise of more
        let count = message.medias.len().min(4);
        let gap = 1u16;
        let room = ((body_width as u16)
            .saturating_sub(gap * (count as u16).saturating_sub(1))
            / count as u16)
            .clamp(8, 48);
        // never more than ten rows: a picture should sit in the conversation, not be it
        let tall = 10.min((room / 2).max(3));
        let (rendered, why): (Vec<Option<crate::media::Rendered>>, Vec<String>) = {
            let mut cache = media.borrow_mut();
            let rendered = message
                .medias
                .iter()
                .take(count)
                .map(|path| cache.get(path, room, tall).cloned())
                .collect();
            // the reason is read in the same breath as the miss, so a picture that is
            // not on screen can say why rather than shrugging at the reader
            let why = message
                .medias
                .iter()
                .take(count)
                .map(|path| cache.why(path).unwrap_or("not drawn yet").to_owned())
                .collect();
            (rendered, why)
        };
        let name = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
        let rows = rendered
            .iter()
            .filter_map(|image| image.as_ref())
            .map(|image| image.lines().len())
            .max()
            .unwrap_or(0);
        if rows == 0 {
            // nothing is drawn yet: say what each picture is and how to open it,
            // rather than leaving the message looking like it carried no pictures
            for (path, why) in message.medias.iter().take(count).zip(why.iter()) {
                let said =
                    crate::media::placeholder(&name(path), &format!("{why}, o opens it"));
                for line in wrap(&said, body_width) {
                    lines.push(Line::from(vec![
                        Span::raw("          "),
                        Span::styled(line, theme.dim(Token::Faint)),
                    ]));
                }
            }
        } else {
            let names: Vec<String> = message
                .medias
                .iter()
                .take(count)
                .map(|path| name(path))
                .collect();
            lines.extend(picture_rows(&rendered, &names, room, theme));
        }
        // the cap is four pictures, so a message with more says how many it did not
        // draw rather than looking like it carried four
        let left = message.medias.len().saturating_sub(count);
        if left > 0 {
            lines.push(Line::from(vec![
                Span::raw("          "),
                Span::styled(
                    format!(
                        "and {left} more {}, o opens the message",
                        if left == 1 { "picture" } else { "pictures" }
                    ),
                    theme.dim(Token::Faint),
                ),
            ]));
        }
    }
    if !message.reactions.is_empty() {
        let mut spans = vec![Span::raw("          ")];
        for reaction in &message.reactions {
            spans.push(Span::styled(
                format!(" {reaction} "),
                Style::default().bg(theme.color(Token::SurfaceAlt)).fg(theme.color(Token::Text)),
            ));
            spans.push(Span::raw(" "));
        }
        lines.push(Line::from(spans));
    }

    if let Some(bg) = background {
        lines = lines
            .into_iter()
            .map(|line| {
                let style = Style::default().bg(bg);
                Line::from(line.spans.into_iter().map(|span| span.patch_style(style)).collect::<Vec<_>>())
            })
            .collect();
    }
    if message.mentions_me {
        lines[0].spans.insert(
            0,
            Span::styled(" ", Style::default().bg(theme.color(Token::Accent))),
        );
    }
    lines
}

/// the suggestion box, drawn over the bottom of the conversation so it never
/// pushes the layout around
fn draw_autocomplete(frame: &mut Frame, app: &App, area: Rect) {
    let Some(autocomplete) = &app.autocomplete else {
        return;
    };
    let theme = &app.theme;
    let rows = autocomplete.items.len() as u16 + 2;
    let width = autocomplete
        .items
        .iter()
        .map(|(label, _)| label.chars().count() as u16 + 6)
        .max()
        .unwrap_or(20)
        .clamp(20, 44)
        .min(area.width.saturating_sub(4));
    if area.height < rows + 4 || width < 10 {
        return;
    }
    let popup = Rect {
        x: area.x + 11,
        y: area.y + area.height.saturating_sub(rows + 3),
        width,
        height: rows,
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.color(Token::BorderFocus)))
        .style(Style::default().bg(theme.color(Token::SurfaceAlt)))
        .title(Span::styled(
            // a box offering the values of one option says which one it is filling in,
            // rather than looking like a command name being typed
            match &autocomplete.title {
                Some(title) => format!(" {title} "),
                None => format!(" {}{} ", autocomplete.trigger, autocomplete.query),
            },
            theme.dim(Token::Muted),
        ));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let lines: Vec<Line> = autocomplete
        .items
        .iter()
        .enumerate()
        .map(|(index, (label, _))| {
            let chosen = index == autocomplete.selected;
            let style = if chosen {
                Style::default()
                    .bg(theme.color(Token::Accent))
                    .fg(theme.color(Token::Bg))
            } else {
                theme.style(Token::Text)
            };
            // pad to the full width so the message behind never shows through the box
            let text = format!(
                " {}{}",
                if chosen { ">" } else { " " },
                fit(label, inner.width as usize - 2)
            );
            let padded = format!("{text:<width$}", width = inner.width as usize);
            Line::from(Span::styled(padded, style))
        })
        .collect();
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(theme.color(Token::SurfaceAlt))),
        inner,
    );
}

fn draw_composer(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let focused = app.focus == Pane::Messages;
    let block = Block::default()
        .borders(Borders::TOP)
        .border_style(Style::default().fg(if focused {
            theme.color(Token::BorderFocus)
        } else {
            theme.color(Token::Border)
        }))
        .style(Style::default().bg(theme.color(Token::SurfaceAlt)));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    // a message has a limit and discord refuses what is over it, so the count appears
    // on the border before the send rather than in an error after it, and it says what
    // the numbers mean: how much room is left, or how far past the line the box is
    let counted = app.composer.chars().count();
    if counted > crate::app::MESSAGE_LIMIT - 200 {
        let over = counted.saturating_sub(crate::app::MESSAGE_LIMIT);
        let style = if over > 0 {
            theme.bold(Token::Danger)
        } else {
            theme.dim(Token::Warn)
        };
        // the border is only as wide as the box, so the sentence gives way to the bare
        // count on a narrow window rather than being cut in half
        let plain = format!("{counted}/{}", crate::app::MESSAGE_LIMIT);
        let said = if over > 0 {
            format!("{plain}, {over} over")
        } else {
            format!("{plain}, {} left", crate::app::MESSAGE_LIMIT - counted)
        };
        let said = if area.width > said.chars().count() as u16 + 2 {
            said
        } else {
            plain
        };
        let wide = said.chars().count() as u16;
        if area.width > wide + 2 {
            let at = Rect {
                x: area.x + area.width - wide - 1,
                y: area.y,
                width: wide,
                height: 1,
            };
            frame.render_widget(Paragraph::new(Line::from(Span::styled(said, style))), at);
        }
    }

    // the line above the box says what enter will do, so nothing is a surprise
    let mut input = inner;
    if let Some(banner) = composer_banner(app) {
        let split = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(inner);
        // the box is narrow at some widths and a banner is one line, so a sentence too
        // long for it ends in an ellipsis instead of being cut through a word
        let said = fit(&banner, inner.width as usize);
        frame.render_widget(Paragraph::new(said).style(theme.style(Token::Info)), split[0]);
        input = split[1];
    }

    if app.composer.is_empty() {
        let placeholder = if app.pending_files.len() > 1 {
            "a line to go with the files, or enter to send them alone".to_owned()
        } else if !app.pending_files.is_empty() {
            "a line to go with the file, or enter to send it alone".to_owned()
        } else if app.snapshot.channel_name.is_empty() {
            "i to type".to_owned()
        } else if let Some((_, name)) = &app.thread_open {
            // the placeholder says the same place the header does, or the two lines
            // disagree about where a message goes
            format!("message {} {}, i to type", theme.icons.thread, name)
        } else {
            format!("message {}{}, i to type", theme.icons.text_channel, app.snapshot.channel_name)
        };
        frame.render_widget(
            Paragraph::new(placeholder)
                .style(theme.dim(Token::Faint).add_modifier(Modifier::ITALIC)),
            input,
        );
    } else {
        // the box wraps the draft itself instead of letting the paragraph do it, because
        // it has to know which row the cursor landed on to scroll to it, and one wrapper
        // means the drawing and the scrolling can never disagree
        let width = input.width.max(1) as usize;
        let at = app.composer_cursor_byte();
        let before = &app.composer[..at];
        let after = &app.composer[at..];
        let mut head: Vec<&str> = before.split('\n').collect();
        let tail: Vec<&str> = after.split('\n').collect();
        let prefix = head.pop().unwrap_or("");
        let first = tail.first().copied().unwrap_or("");

        let mut rows: Vec<String> = Vec::new();
        for line in &head {
            rows.extend(draft_rows(line, width));
        }
        // where the cursor sits in the wrapped text: the rows the draft takes up to the
        // cursor, and the column the last of them ended on
        let up_to = draft_rows(prefix, width);
        let mut row = rows.len() + up_to.len() - 1;
        let mut column = cell_width(up_to.last().map(String::as_str).unwrap_or(""));
        if column >= width {
            // the prefix filled its row exactly, so the cursor is on the next one
            row += 1;
            column = 0;
        }
        rows.extend(draft_rows(&format!("{prefix}{first}"), width));
        for line in tail.iter().skip(1) {
            rows.extend(draft_rows(line, width));
        }
        // a cursor at the very end of a full row sits on a row of its own
        if row >= rows.len() {
            rows.push(String::new());
        }

        // the box grows to ten rows and then stops, so a draft taller than that would put
        // the cursor below the last visible row while you type. it scrolls to the cursor
        let height = input.height as usize;
        let offset = if rows.len() > height {
            (row + 1).saturating_sub(height).min(rows.len() - height)
        } else {
            0
        };
        let shown: Vec<Line> = rows
            .iter()
            .enumerate()
            .skip(offset)
            .take(height)
            .map(|(index, text)| {
                if index == row {
                    cursor_row_line(text, column, focused, theme)
                } else {
                    Line::from(text.clone())
                }
            })
            .collect();
        frame.render_widget(
            Paragraph::new(shown).style(theme.style(Token::Text)),
            input,
        );
    }

}

fn draw_members(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let focused = app.focus == Pane::Members;
    let block = Block::default()
        .borders(Borders::LEFT)
        .border_style(Style::default().fg(if focused {
            theme.color(Token::BorderFocus)
        } else {
            theme.color(Token::Border)
        }))
        .style(Style::default().bg(theme.color(Token::Surface)));
    let mut inner = block.inner(area);
    frame.render_widget(block, area);

    // the dots below are the last thing discord said about each person, and while the
    // connection is down that is not the same as now. the row says so rather than the
    // dots being dimmed, because dimming every dot reads as everyone leaving
    if let Some(said) = presence_note(app, inner.width as usize) {
        if inner.height > 3 {
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(said, theme.style(Token::Warn)))),
                Rect {
                    x: inner.x + 1,
                    y: inner.y,
                    width: inner.width.saturating_sub(1),
                    height: 1,
                },
            );
            inner = Rect {
                x: inner.x,
                y: inner.y + 1,
                width: inner.width,
                height: inner.height - 1,
            };
        }
    }

    // discord groups the people who are around under their highest role and the rest
    // under ONLINE, with everyone who is out under OFFLINE whatever their roles are. the
    // members arrive sorted that way, so a heading only changes when the group does
    let mut items: Vec<ListItem> = Vec::new();
    // which person each row belongs to, so a click lands on the person drawn there
    let mut drawn: Vec<usize> = Vec::new();
    let mut selected_item = None;
    let mut group: Option<(bool, String)> = None;
    for (index, member) in app.snapshot.members.iter().enumerate() {
        let start = items.len();
        let here = member.status != "offline";
        let role = member.roles.first().cloned().unwrap_or_default();
        let key = (here, role.clone());
        if group.as_ref() != Some(&key) {
            group = Some(key);
            // how many people are in this group: the run of the list that shares it
            let count = app
                .snapshot
                .members
                .iter()
                .skip(index)
                .take_while(|other| {
                    (other.status != "offline") == here
                        && other.roles.first().cloned().unwrap_or_default() == role
                })
                .count();
            let label = if !here {
                "OFFLINE".to_owned()
            } else if role.is_empty() {
                "ONLINE".to_owned()
            } else {
                role.clone()
            };
            // a role heading wears the role's own colour, which is the one thing that
            // tells two roles apart at a glance
            let style = match (here, member.role_color) {
                (true, Some((r, g, b))) if !role.is_empty() => {
                    Style::default().fg(Color::Rgb(r, g, b)).add_modifier(Modifier::BOLD)
                }
                _ => theme.dim(Token::Faint).add_modifier(Modifier::BOLD),
            };
            if count > 0 {
                items.push(ListItem::new(Line::from(vec![
                    Span::styled(fit(&label, inner.width as usize - 4), style),
                    Span::styled(format!(" {count}"), theme.dim(Token::Faint)),
                ])));
            }
        }
        {
            let (glyph, color) = match member.status.as_str() {
                "online" => (theme.icons.online, Token::Ok),
                "idle" => (theme.icons.idle, Token::Warn),
                "dnd" => (theme.icons.dnd, Token::Danger),
                _ => (theme.icons.offline, Token::Faint),
            };
            let name_style = match member.role_color {
                Some((r, g, b)) => Style::default().fg(Color::Rgb(r, g, b)),
                None => theme.style(Token::Text),
            };
            let mut spans = vec![
                Span::styled(format!("{glyph} "), theme.style(color)),
                Span::styled(fit(&member.name, inner.width as usize - 5), name_style),
            ];
            if member.bot {
                spans.push(Span::styled(format!(" {}", theme.icons.bot), theme.dim(Token::Info)));
            }
            let line = Line::from(spans);
            if index == app.member_index {
                selected_item = Some(items.len());
            }
            let item = ListItem::new(line);
            if index == app.member_index && focused {
                items.push(
                    item.style(Style::default().bg(theme.color(Token::SurfaceAlt))),
                );
            } else {
                items.push(item);
            }
        }
        for _ in start..items.len() {
            drawn.push(index);
        }
    }

    // the list scrolls with the selection, so a server of two hundred people keeps the
    // person the keys are on in view. the selection is the row the person landed on,
    // which is not their index once a heading is in the list above them
    // the server is usually bigger than the page of people the gateway has sent, and a
    // list that looks complete when it is not is the thing this row exists to stop
    let shown = app.snapshot.members.len();
    let total = app.snapshot.member_count as usize;
    if total > shown {
        items.push(ListItem::new(Line::from(Span::styled(
            fit(
                &format!(
                    "{} more, {} loads them",
                    total - shown,
                    app.keymap.keys_label(crate::keymap::Binding::MembersMore)
                ),
                inner.width as usize,
            ),
            theme.dim(Token::Faint),
        ))));
    }

    let mut state = ratatui::widgets::ListState::default();
    state.select(selected_item.or_else(|| Some(items.len().saturating_sub(1))));
    frame.render_stateful_widget(List::new(items), inner, &mut state);

    let offset = state.offset() as isize;
    let mut rows: Vec<Option<(u16, u16)>> = vec![None; app.snapshot.members.len()];
    for (item, member) in drawn.iter().enumerate() {
        let row = item as isize - offset;
        if row < 0 || row >= inner.height as isize {
            continue;
        }
        let y = inner.y + row as u16;
        rows[*member] = Some((y, y));
    }
    *app.member_rows.borrow_mut() = rows;
}

fn draw_status(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let (label, color) = match &app.snapshot.connection {
        Connection::Ready => ("ready".to_owned(), Token::Ok),
        Connection::Connecting => ("connecting".to_owned(), Token::Warn),
        // a reconnect that cannot resume means the events in between are gone, and a
        // count of how long it has been going is the difference between a blip and an
        // outage. the count only appears once it is worth reading, so a two second
        // hiccup does not flash a number
        Connection::Reconnecting { resumable } => {
            let waited = app
                .reconnecting_since
                .map(|since| since.elapsed().as_secs())
                .unwrap_or(0);
            let mut said = if waited >= 5 {
                format!("reconnecting for {waited}s")
            } else {
                "reconnecting".to_owned()
            };
            if !resumable {
                said.push_str(", some events were missed");
            }
            (said, Token::Warn)
        }
        Connection::Offline { reason } if !reason.is_empty() => {
            (format!("offline: {reason}"), Token::Danger)
        }
        Connection::Offline { .. } => ("offline".to_owned(), Token::Danger),
        Connection::AuthFailed => ("auth failed".to_owned(), Token::Danger),
    };

    let mut spans = vec![
        Span::styled(format!(" {label} "), Style::default().fg(Color::Black).bg(theme.color(color))),
        Span::raw(" "),
        Span::styled(format!("#{}", app.snapshot.channel_name), theme.style(Token::Muted)),
    ];
    // the latency is a measurement of a socket that is not there while the connection
    // is down, so the number is left off rather than sitting beside "reconnecting for
    // 42s" as if it still meant something
    if matches!(app.snapshot.connection, Connection::Ready)
        && let Some(latency) = app.snapshot.latency_ms
    {
        spans.push(Span::styled(format!("  {latency}ms"), theme.dim(Token::Faint)));
    }
    if !app.snapshot.me.is_empty() {
        spans.push(Span::styled(format!("  {}", app.snapshot.me), theme.dim(Token::Faint)));
    }
    // in a call, whether the microphone is open is worth a word: a shut one is
    // silent, and silence with no explanation is the worst way to find out
    if app.voice.is_some() {
        // and so is where the join has got to, because asking to join, opening the
        // socket and handshaking can each take a moment and none of them looks like
        // anything on screen unless it is said
        let where_it_is = app.voice_state.strip_prefix("voice: ").unwrap_or(&app.voice_state);
        // once the call is up the count is the whole story, and "connected, 2 in the
        // call" on a line that already shows the call is two words of nothing
        let where_it_is = where_it_is.strip_prefix("connected, ").unwrap_or(where_it_is);
        if !where_it_is.is_empty() && where_it_is != "not in a call" {
            spans.push(Span::styled(format!("  {where_it_is}"), theme.dim(Token::Muted)));
        }
        // a build without sound says so instead of claiming a microphone state it
        // cannot act on: "mic open" over a call that sends nothing is a lie that costs
        // somebody a whole conversation
        if app.voice_sound {
            spans.push(Span::styled(
                if app.mic_open { "  mic open" } else { "  mic shut" },
                theme.style(if app.mic_open { Token::Ok } else { Token::Danger }),
            ));
        } else {
            spans.push(Span::styled("  no sound in this build", theme.style(Token::Warn)));
        }
    }
    if let Some(notice) = &app.notice {
        spans.push(Span::styled(format!("  {notice}"), theme.style(Token::Danger)));
    }
    let hint = match app.focus {
        Pane::Guilds => "j/k pick a server  h/l move  i type".to_owned(),
        // in a call the channel pane also drives the people in it, so the keys for
        // that are named here rather than hidden in the help overlay. the microphone's
        // state is here too, because a shut microphone that says nothing is the worst
        // way to find out
        Pane::Channels if !app.voice_members.is_empty() => format!(
            "[ ] pick  m mute  +/- vol  s share  {} talk  v leave",
            app.keymap.keys_label(crate::keymap::Binding::PushToTalk),
        ),
        // a forum's keys are its own: the list is posts, and the two things a person
        // wants from it are opening one and starting one
        Pane::Channels if app.forum.is_some() => format!(
            "j/k pick a post  enter opens it  {} new post  {} tag  esc back",
            app.keymap.keys_label(crate::keymap::Binding::ThreadNew),
            app.keymap.keys_label(crate::keymap::Binding::ForumFilter),
        ),
        // the two things a channel list is for beyond walking it are sending a file
        // to the channel and joining the call in it, and neither key was named here:
        // on a wide screen they are, since picking the channel and then hunting the
        // help overlay is two steps for one intention
        Pane::Channels if area.width >= 120 => format!(
            "j/k pick a channel  h/l move  i type  {} send a file  {} join voice",
            app.keymap.keys_label(crate::keymap::Binding::AttachFile),
            app.keymap.keys_label(crate::keymap::Binding::Voice),
        ),
        Pane::Channels => "j/k pick a channel  h/l move  i type".to_owned(),
        // the grid is a view of the list beside it, so the hint says where the keys
        // that walk it live rather than pretending the tiles are the thing
        Pane::Messages if app.forum.is_some() && app.snapshot.messages.is_empty() => {
            "the posts are in the list on the left, h moves there".to_owned()
        }
        // on a wide screen the three keys people reach for on a message are named,
        // because a key nobody is told about is a key nobody uses. on a narrow one the
        // short hint wins, since a clipped hint teaches nothing
        Pane::Messages if area.width >= 120 => format!(
            "j/k scroll  i type  {} open  {} reply  {} react  ? keys",
            app.keymap.keys_label(crate::keymap::Binding::OpenSelected),
            app.keymap.keys_label(crate::keymap::Binding::MessageReply),
            app.keymap.keys_label(crate::keymap::Binding::React),
        ),
        Pane::Messages => "j/k scroll  i type  ? keys".to_owned(),
        Pane::Members => "j/k pick a member  h/l move".to_owned(),
    };
    let used: usize = spans.iter().map(|s| s.content.chars().count()).sum();
    let room = (area.width as usize).saturating_sub(used + 1);
    if room > hint.len() {
        spans.push(Span::styled(format!("  {hint}"), theme.dim(Token::Faint)));
    }

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(theme.color(Token::Bg))),
        area,
    );
}

/// the sign-in card
fn draw_login(frame: &mut Frame, app: &App, state: &LoginState, area: Rect) {
    let theme = &app.theme;
    let width = 52u16.min(area.width.saturating_sub(2));
    let height = 12u16.min(area.height.saturating_sub(2));
    let card = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.color(Token::BorderFocus)))
        .style(Style::default().bg(theme.color(Token::Surface)));
    let inner = block.inner(card);
    frame.render_widget(ratatui::widgets::Clear, card);
    frame.render_widget(block, card);

    let mut lines: Vec<Line> = vec![
        Line::from(Span::styled(" janem", theme.bold(Token::Accent))),
        Line::from(Span::styled(" a discord client that lives in your terminal", theme.style(Token::Muted))),
        Line::from(""),
    ];

    match state {
        LoginState::Idle => {
            lines.push(Line::from(vec![
                Span::styled(" enter ", theme.bold(Token::Accent)),
                Span::styled(" sign in with discord", theme.style(Token::TextStrong)),
            ]));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                " a small window opens on discord's own login",
                theme.dim(Token::Muted),
            )));
            lines.push(Line::from(Span::styled(
                " page. sign in there, it closes itself after.",
                theme.dim(Token::Muted),
            )));
        }
        LoginState::Opening => {
            lines.push(Line::from(Span::styled(" opening the sign-in window", theme.style(Token::Text))));
        }
        LoginState::Waiting => {
            lines.push(Line::from(Span::styled(" waiting for you to finish signing in", theme.style(Token::Text))));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                " the window is titled discord, it closes itself",
                theme.dim(Token::Muted),
            )));
            lines.push(Line::from(Span::styled(" when it is done.", theme.dim(Token::Muted))));
        }
        LoginState::Capturing => {
            lines.push(Line::from(Span::styled(" saving your session", theme.style(Token::Text))));
        }
        LoginState::Failed(reason) => {
            lines.push(Line::from(Span::styled(
                format!(" {}", fit(reason, inner.width as usize - 2)),
                theme.style(Token::Danger),
            )));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled(" enter ", theme.bold(Token::Accent)),
                Span::styled(" try again", theme.style(Token::TextStrong)),
            ]));
        }
        LoginState::Blocked(reason) => {
            lines.push(Line::from(Span::styled(
                format!(" {}", fit(reason, inner.width as usize - 2)),
                theme.style(Token::Warn),
            )));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                " the window is still open, finish what discord",
                theme.dim(Token::Muted),
            )));
            lines.push(Line::from(Span::styled(" asked for there.", theme.dim(Token::Muted))));
        }
    }

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(" q  quit", theme.dim(Token::Faint))));
    frame.render_widget(Paragraph::new(lines), inner);
}

/// an overlay above whatever is behind it
fn draw_overlay(frame: &mut Frame, app: &App, overlay: &Overlay, area: Rect) {
    let theme = &app.theme;
    // a list that knows where it is says so in its title, which is how the file picker
    // names the folder it is showing
    let name = overlay.title.clone().unwrap_or_else(|| overlay.kind.title().to_owned());
    // an overlay is as tall as its content, up to a share of the screen, so a
    // short list never opens a mostly empty box
    // the filter row is part of the box, so it counts towards the height
    let takes_filter = matches!(
        overlay.kind,
        OverlayKind::Palette
            | OverlayKind::Switcher
            | OverlayKind::Keymap
            | OverlayKind::Prompt
            | OverlayKind::Search
            | OverlayKind::Files
            | OverlayKind::Threads
    );
    // the box is as tall as the rows it has, plus its two borders and the filter
    // line when it has one, so a two row list is a four row box instead of a tall
    // frame with the rows floating at the top
    // an empty list still needs one row, because the sentence that says why it is
    // empty is the point of the box
    let content_height = (overlay.filtered().len().max(1) as u16)
        .saturating_add(2)
        .saturating_add(u16::from(takes_filter));
    // the key list is the one overlay that is long on purpose, so it gets more of
    // the screen before it starts scrolling
    let share = if matches!(overlay.kind, OverlayKind::Keymap) { 8 } else { 6 };
    let max_height = ((area.height as u32 * share / 10).max(8)) as u16;
    let (width, height) = match overlay.kind {
        OverlayKind::Palette
        | OverlayKind::Switcher
        | OverlayKind::Keymap
        | OverlayKind::Settings
        | OverlayKind::Theme
        | OverlayKind::Gifs
        // a pin row, a search hit and an inbox row are an author and a sentence, so
        // they need the room a palette has
        | OverlayKind::Pins
        | OverlayKind::Search
        | OverlayKind::Threads
        | OverlayKind::Inbox
        | OverlayKind::Links => (
            ((area.width as u32 * 6 / 10).max(40)) as u16,
            content_height.min(max_height),
        ),
        // a choice list and a typed line both need room for a sentence
        OverlayKind::Choice
        | OverlayKind::Prompt
        | OverlayKind::Accounts
        | OverlayKind::Colours
        | OverlayKind::People
        | OverlayKind::Leader => {
            (56, content_height.min(max_height))
        }
        OverlayKind::Stickers
        | OverlayKind::Actions
        | OverlayKind::Reactions
        | OverlayKind::Profile => {
            (44, content_height.min(max_height))
        }
        // the file list needs room for names, which are longer than a sentence
        OverlayKind::Files => (60, content_height.min(max_height)),
        OverlayKind::Confirm => (44, content_height.max(6).min(max_height)),
    };
    // a prompt has no rows of its own, so it keeps enough height for the line being
    // typed and the sentence under it
    let height = if matches!(overlay.kind, OverlayKind::Prompt) {
        height.max(4)
    } else {
        height
    };
    let width = width.min(area.width.saturating_sub(2));
    let height = height.min(area.height.saturating_sub(2));
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };

    // how many rows the list itself gets, which is the box less its borders and the
    // filter line when it has one
    let inner = Rect {
        x: rect.x + 1,
        y: rect.y + 1,
        width: rect.width.saturating_sub(2),
        height: rect.height.saturating_sub(2),
    };
    let list_rows = inner.height.saturating_sub(u16::from(takes_filter)) as usize;
    let total = overlay.filtered().len();
    // a list longer than its box says where in itself it is, so a long palette does
    // not look like the whole palette
    let title = if total > list_rows && list_rows > 0 {
        let selected = overlay.selected.min(total.saturating_sub(1));
        let offset = if selected + 1 > list_rows {
            selected + 1 - list_rows
        } else {
            0
        };
        format!("{name}  {}-{} of {total}", offset + 1, offset + list_rows)
    } else {
        name.clone()
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.color(Token::BorderFocus)))
        .style(Style::default().bg(theme.color(Token::Overlay)))
        .title(Line::from(vec![
            Span::styled(" ", theme.style(Token::Muted)),
            Span::styled(title, theme.bold(Token::TextStrong)),
        ]))
        .title_bottom(
            Line::from(Span::styled(
                format!("{} ", overlay.kind.hint(&app.keymap)),
                theme.dim(Token::Faint),
            ))
            .alignment(ratatui::layout::Alignment::Right),
        );
    frame.render_widget(ratatui::widgets::Clear, rect);
    frame.render_widget(block, rect);

    let list_area = if takes_filter {
        let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(inner);
        let hint = match overlay.kind {
            OverlayKind::Prompt => " type your status",
            // search asks the server, so the box says what is being searched rather
            // than offering to filter what came back
            OverlayKind::Search => " type to search this channel",
            _ => " type to filter",
        };
        let text = if overlay.query.is_empty() {
            Span::styled(hint, theme.dim(Token::Faint))
        } else {
            Span::styled(format!(" {}", overlay.query), theme.style(Token::Text))
        };
        frame.render_widget(Paragraph::new(Line::from(text)), rows[0]);
        rows[1]
    } else {
        inner
    };

    let items: Vec<ListItem> = overlay
        .filtered()
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let selected = index == overlay.selected;
            let marker = if selected { theme.icons.selection } else { "  " };
            let mut spans = vec![
                Span::raw(" "),
                Span::styled(marker.to_owned(), theme.style(Token::Accent)),
                Span::styled(
                    fit(&item.label, (inner.width as usize).saturating_sub(18)),
                    if selected {
                        theme.bold(Token::TextStrong)
                    } else {
                        theme.style(Token::Text)
                    },
                ),
            ];
            if let Some(key) = &item.key {
                spans.push(Span::styled(format!("  {key}"), theme.dim(Token::Muted)));
            }
            // five lists keep the thing they act on in the description: a message id
            // to jump to, a url to send, a glyph to react with. it is read by the
            // code when the row is picked, not by anyone looking at the list
            let hidden = matches!(
                overlay.kind,
                OverlayKind::Search
                    | OverlayKind::Pins
                    | OverlayKind::Inbox
                    | OverlayKind::Gifs
                    | OverlayKind::Reactions
            );
            if let Some(description) = &item.description
                && !description.is_empty()
                && !hidden
            {
                // a description is cut with an ellipsis rather than by the edge of
                // the box, so a long url ends in three dots instead of mid word
                // the row so far: the marker and a space, the label, the key, and the
                // two spaces before this description
                let used = 3
                    + item
                        .label
                        .chars()
                        .count()
                        .min((inner.width as usize).saturating_sub(18))
                    + item.key.as_ref().map(|key| key.chars().count() + 2).unwrap_or(0)
                    + 2;
                let room = (inner.width as usize)
                    .saturating_sub(used)
                    .saturating_sub(1)
                    .max(8);
                spans.push(Span::styled(
                    format!("  {}", fit(description, room)),
                    theme.dim(Token::Faint),
                ));
            }
            let line = Line::from(spans);
            if selected {
                ListItem::new(line).style(Style::default().bg(theme.color(Token::SurfaceAlt)))
            } else {
                ListItem::new(line)
            }
        })
        .collect();

    // a list with nothing in it says why rather than leaving an empty box, because an
    // empty frame reads as a broken screen
    if items.is_empty() {
        let said = if overlay.query.is_empty()
            || matches!(overlay.kind, OverlayKind::Gifs | OverlayKind::Stickers)
        {
            empty_line(overlay.kind)
        } else {
            format!("nothing matches {}", overlay.query)
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(" {said}"),
                theme.dim(Token::Faint),
            )))
            .wrap(ratatui::widgets::Wrap { trim: false }),
            list_area,
        );
        return;
    }

    // the list scrolls with the selection, so a list longer than the box still
    // shows the row that is about to be picked
    let mut state = ratatui::widgets::ListState::default();
    let rows = list_area.height as usize;
    let selected = overlay.selected.min(items.len().saturating_sub(1));
    state.select(Some(selected));
    if rows > 0 && selected + 1 > rows {
        *state.offset_mut() = selected + 1 - rows;
    }
    frame.render_stateful_widget(List::new(items), list_area, &mut state);
}

/// what an empty list says, so a screen with nothing in it is never a blank box
fn empty_line(kind: OverlayKind) -> String {
    match kind {
        OverlayKind::Inbox => "nothing waiting: mentions and dms land here".to_owned(),
        OverlayKind::Pins => "nothing pinned in this channel".to_owned(),
        OverlayKind::Search => "nothing found yet, type to search this channel".to_owned(),
        OverlayKind::Gifs => "no gifs came back, type to search".to_owned(),
        OverlayKind::Stickers => "no stickers yet, they load in a moment".to_owned(),
        OverlayKind::Switcher => "no channels to go to yet".to_owned(),
        OverlayKind::Palette => "no commands match".to_owned(),
        OverlayKind::Keymap => "no keys match".to_owned(),
        OverlayKind::Reactions => "no emoji to react with".to_owned(),
        OverlayKind::Accounts => "no accounts saved, enter adds one".to_owned(),
        OverlayKind::Colours => "nothing to recolour yet, pick one in theme".to_owned(),
        OverlayKind::Theme => "no colours to change".to_owned(),
        OverlayKind::Leader => "no leader keys, they come from the keymap file".to_owned(),
        OverlayKind::Choice => "nothing to pick from".to_owned(),
        _ => "nothing here yet, esc closes this".to_owned(),
    }
}

/// cut a string to a width in cells, adding an ellipsis when it had to cut
/// a name cut short but for its extension, because that is the part of a file name that
/// says what kind of file will go up
fn fit_tail(text: &str, room: usize) -> String {
    if text.chars().count() <= room || room < 4 {
        return fit(text, room);
    }
    // a dot in the first character is a hidden file, not an extension
    let extension: String = match text.rfind('.') {
        Some(at) if at > 0 => text[at..].to_owned(),
        _ => String::new(),
    };
    let kept = extension.chars().count();
    if kept > room - 2 {
        return fit(text, room);
    }
    let head: String = text.chars().take(room - kept - 1).collect();
    format!("{head}\u{2026}{extension}")
}

pub fn fit(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > width.saturating_sub(1) {
            out.push('\u{2026}');
            return out;
        }
        out.push(ch);
        used += w;
    }
    out
}

/// wrap a line that has been laid out already, leaving it alone while it fits
///
/// a poll option is indented on purpose, and wrapping it would eat that
fn wrap_kept(text: &str, width: usize) -> Vec<String> {
    let used: usize = text
        .chars()
        .map(|c| unicode_width::UnicodeWidthChar::width(c).unwrap_or(0))
        .sum();
    if used <= width {
        return vec![text.to_owned()];
    }
    wrap(text, width)
}

/// how many cells a string takes on screen
fn cell_width(text: &str) -> usize {
    text.chars()
        .map(|ch| unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0))
        .sum()
}

/// the rows one line of the draft takes at this width, keeping every space
///
/// a word is broken only when it does not fit a row of its own, which is the rule every
/// text box follows: prose wraps between words and a pasted url wraps wherever it has to
fn draft_rows(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let wide = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + wide > width && !row.is_empty() {
            // break at the last space so a word is not cut when it does not have to be,
            // and keep the space on the row it ends
            match row.rfind(' ').filter(|at| *at > 0) {
                Some(at) => {
                    let rest = row[at + 1..].to_owned();
                    row.truncate(at + 1);
                    rows.push(std::mem::take(&mut row));
                    row = rest;
                }
                None => rows.push(std::mem::take(&mut row)),
            }
            used = cell_width(&row);
        }
        row.push(ch);
        used += wide;
    }
    rows.push(row);
    rows
}

/// one row of the draft with the cursor cell in it
///
/// the cursor is a reversed cell, so where the next letter lands is visible rather than
/// guessed at, and at the end of the text it is a reversed space
fn cursor_row_line<'a>(text: &str, column: usize, focused: bool, theme: &Theme) -> Line<'a> {
    let mut used = 0;
    let mut byte = text.len();
    for (at, ch) in text.char_indices() {
        if used >= column {
            byte = at;
            break;
        }
        used += unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
    }
    let (before, after) = text.split_at(byte.min(text.len()));
    let mut spans = vec![Span::raw(before.to_owned())];
    let mut chars = after.chars();
    match chars.next() {
        Some(under) => {
            if focused {
                spans.push(Span::styled(
                    under.to_string(),
                    theme.style(Token::Text).add_modifier(Modifier::REVERSED),
                ));
            } else {
                spans.push(Span::raw(under.to_string()));
            }
            spans.push(Span::raw(chars.collect::<String>()));
        }
        None => {
            if focused {
                spans.push(Span::styled(
                    " ",
                    theme.style(Token::Text).add_modifier(Modifier::REVERSED),
                ));
            }
        }
    }
    Line::from(spans)
}

/// wrap a paragraph to a width in cells
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut used = 0;
    for word in text.split_whitespace() {
        let word_width: usize = word
            .chars()
            .map(|c| unicode_width::UnicodeWidthChar::width(c).unwrap_or(0))
            .sum();
        if used > 0 && used + 1 + word_width > width {
            lines.push(current.clone());
            current.clear();
            used = 0;
        }
        if used > 0 {
            current.push(' ');
            used += 1;
        }
        current.push_str(word);
        used += word_width;
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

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
                let said = empty_line(kind);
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
        let topic = |frame: &str| {
            frame
                .lines()
                .next()
                .and_then(|line| line.find("ship things"))
                .expect("the channel topic")
        };
        app.channel_width.set(12);
        let narrow = crate::dump_frame(&app, 100, 30);
        app.channel_width.set(40);
        let wide = crate::dump_frame(&app, 100, 30);
        assert!(
            topic(&wide) > topic(&narrow),
            "a wider list should take more of the screen
{narrow}
{wide}"
        );
        // and the conversation still fits: the topic is on the first line at both
        // widths rather than pushed off the edge
        assert!(topic(&narrow) < 100 && topic(&wide) < 100);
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

        // and a narrow one keeps the short hint rather than a clipped long one
        let narrow = crate::dump_frame(&app, 100, 30);
        assert!(narrow.contains("j/k scroll  i type  ? keys"), "{narrow}");
    }

    #[test]
    fn a_latency_is_not_shown_for_a_connection_that_is_down() {
        let mut app = main_app();
        app.snapshot.latency_ms = Some(38);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("38ms"), "a ready connection keeps its number:\n{frame}");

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

        // the same list on a small terminal is sixteen columns, so the words are
        // shorter rather than cut off in the middle of one
        app.focus = Pane::Members;
        app.snapshot.connection = Connection::Offline {
            reason: "the token expired".to_owned(),
        };
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("dots are old"), "{frame}");
        assert!(!frame.contains("presence is o"), "cut in half:\n{frame}");

        // and a ready one says nothing, with the first member back on the top row
        app.snapshot.connection = Connection::Ready;
        let frame = crate::dump_frame(&app, 100, 30);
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
    fn the_channel_list_names_the_file_and_the_call_on_a_wide_screen() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        let wide = crate::dump_frame(&app, 140, 40);
        assert!(
            wide.contains(" send a file"),
            "the channel hint does not say a file can be sent from it:
{wide}"
        );
        assert!(wide.contains(" join voice"), "{wide}");

        // a narrow screen keeps the short hint, since the long one would be cut off
        // before the keys that matter
        let narrow = crate::dump_frame(&app, 100, 30);
        assert!(narrow.contains("j/k pick a channel  h/l move  i type"), "{narrow}");
        assert!(!narrow.contains("send a file"), "the long hint on a narrow screen:
{narrow}");
    }

    #[test]
    fn the_rail_says_how_many_dms_are_waiting() {
        let mut app = main_app();
        app.snapshot.guilds[0].unread = 2;
        let frame = crate::dump_frame(&app, 100, 30);
        let row = frame
            .lines()
            .find(|line| line.contains("dms"))
            .expect("the dm row")
            .to_owned();
        assert!(row.contains("dms 2"), "the count is not beside the name: {row:?}");

        // and a server keeps the quiet colour rather than a number, because a count of
        // unread channels in a server is noise
        app.snapshot.guilds[0].unread = 0;
        app.snapshot.guilds[1].unread = 4;
        let frame = crate::dump_frame(&app, 100, 30);
        let row = frame
            .lines()
            .find(|line| line.contains("hack club"))
            .expect("the server row")
            .to_owned();
        // only the rail part of the line, since the row shares it with the conversation
        let rail = row.split('\u{2502}').next().unwrap_or(&row);
        assert!(!rail.contains('4'), "a server row grew a number: {row:?}");
    }

    #[test]
    fn the_rail_says_when_a_dm_is_waiting() {
        let mut app = main_app();
        // the adapter counts the unread dms into this row; the rail has to draw it
        app.snapshot.guilds[0].unread = 2;
        let frame = crate::dump_frame(&app, 100, 30);
        let rail: Vec<&str> = frame.lines().filter(|line| line.contains("dms")).collect();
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
        let frame = crate::dump_frame(&app, 100, 30);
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
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("first.png (1.4 MB)"), "{frame}");
        assert!(frame.contains("second.zip (812 KB)"), "{frame}");
        // one line each, in the order they were sent
        let first = frame.lines().position(|line| line.contains("first.png")).expect("first");
        let second = frame.lines().position(|line| line.contains("second.zip")).expect("second");
        assert!(first < second, "{frame}");
    }

    #[test]
    fn a_grouped_message_keeps_its_clock_in_the_gutter() {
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
        // the name is not repeated, but the time is, on the line the message starts on
        let line = frame
            .lines()
            .find(|line| line.contains("and it ran again last night"))
            .expect("the grouped message");
        assert!(line.contains("9:43 pm"), "the clock should be in the gutter: {line}");
        assert!(
            line.find("9:43 pm") < line.find("and it ran"),
            "the clock comes before the words: {line}"
        );
        assert!(!line.contains("aarav"), "and the name is still not repeated: {line}");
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

        // the same two, ten minutes apart, are two messages again
        app.snapshot.messages[1].at = Some(1_000 + 601);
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
            frame.contains("     orry"),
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
                frame.contains("# showcase  2 posts"),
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
            frame.contains("the posts are in the list on the left"),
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
        let lines = picture_rows(&[Some(picture(10)), Some(picture(20))], &names, 8, &theme);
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
        let lines = picture_rows(&[Some(ready), None], &names, 12, &theme);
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
        assert!(
            frame.contains(&format!("{left} more, n loads them")),
            "the list looks complete when it is not:\n{frame}"
        );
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
        assert!(frame.contains("ONLINE 2"), "no heading for the people with no role:\n{frame}");
        assert!(frame.contains("OFFLINE 1"), "no heading for the people who are out:\n{frame}");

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
            .position(|line| line.contains("OFFLINE 1"))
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
        let before = crate::dump_frame(&app, 100, 30);
        assert!(
            before.contains("# help 2"),
            "the channel is listed to begin with:\n{before}"
        );

        app.toggle_fold();
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("\u{25b8} TEXT CHANNELS 2"),
            "the folded category does not carry the mention count:\n{frame}"
        );
        assert!(!frame.contains("# help"), "the hidden channel is still listed:\n{frame}");
        // the channel that was open stays open: a fold is about the list, not about what
        // is being read
        assert!(frame.contains("# general  ship things"), "{frame}");

        // and opening it again brings the rows back
        app.toggle_fold();
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("# help 2"), "{frame}");
        assert!(frame.contains("\u{25be} TEXT CHANNELS"), "{frame}");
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
        // the bar takes the column the avatar sits in, so the name still lines up
        assert!(
            frame.contains("\u{258e}AA  aarav 9:45 pm"),
            "the edited message is not marked:\n{frame}"
        );
        // and it runs down the body, which keeps the indent under the name
        assert!(
            frame.contains("\u{258e}         sending the new build"),
            "the body is not marked:\n{frame}"
        );
        // no other message grows one
        assert!(
            !frame.contains("\u{258e}AA  aarav 9:42 pm"),
            "a message that is not being edited is marked:\n{frame}"
        );
        // and the bar goes when the edit does
        app.cancel_edit();
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("\u{258e}AA  aarav"), "{frame}");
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
        // a second unread thread under the same channel
        let mut second = app.snapshot.threads[0].clone();
        second.id = "900000000000000003".into();
        second.name = "the switch again".into();
        app.snapshot.threads.push(second);
        let glyph = app.theme.icons.thread;
        let wanted = format!("{glyph}2");

        let frame = crate::dump_frame(&app, 100, 30);
        let row = frame
            .lines()
            .find(|line| line.contains("  # general"))
            .unwrap_or_default()
            .to_owned();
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
        assert!(row.contains("TEXT CHANNELS"), "{row}");
    }

    #[test]
    fn a_long_channel_name_still_shows_the_thread_badge() {
        let mut app = main_app();
        let glyph = app.theme.icons.thread;
        let at = app
            .snapshot
            .channels
            .iter()
            .position(|channel| channel.name == "general")
            .expect("the fixture has a general channel");
        app.snapshot.channels[at].name = "a-name-far-too-long-for-the-rail-to-hold".into();

        let frame = crate::dump_frame(&app, 100, 30);
        let row = frame
            .lines()
            .find(|line| line.contains("  # a-name"))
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
        let glyph = app.theme.icons.thread;
        // the category the unread thread hangs under, shut
        app.settings.folded.push("c0".to_owned());
        app.channel_index = 0;
        let frame = crate::dump_frame(&app, 100, 30);
        // the shut category's row, found by its marker rather than by a name that the
        // width can cut
        let row = frame
            .lines()
            .find(|line| line.contains("\u{25b8}"))
            .unwrap_or_default()
            .to_owned();
        // the fold carries the marker, and the rows it stands in for are not drawn
        assert!(row.contains(glyph), "{row}");
        assert!(!frame.contains("  # general"), "{frame}");

        // opened again, the channel row carries it and the category does not: two
        // markers for one thread would be noise
        app.settings.folded.clear();
        let open = crate::dump_frame(&app, 100, 30);
        let row = open
            .lines()
            .find(|line| line.contains("\u{25be}"))
            .unwrap_or_default()
            .to_owned();
        assert!(!row.contains(glyph), "{row}");
        assert!(open.contains("  # general"), "{open}");
    }

    #[test]
    fn a_channel_row_marks_a_thread_under_it_that_is_unread() {
        let mut app = main_app();
        let glyph = app.theme.icons.thread;
        let rail_row = |frame: &str| {
            frame
                .lines()
                // the rail's row, which has a space before the hash; the header above the
                // messages starts right after its own border
                .find(|line| line.contains("  # general"))
                .unwrap_or_default()
                .to_owned()
        };
        let before = crate::dump_frame(&app, 100, 30);
        assert!(rail_row(&before).contains(glyph), "{before}");

        // reading the thread takes the marker off the channel it hangs off
        let thread = app.snapshot.threads[0].clone();
        app.thread_open = Some((thread.id.clone(), thread.name.clone()));
        let newest = app.snapshot.messages.last().expect("messages").id.clone();
        app.acked.insert(format!("{}:{newest}", thread.id));
        app.keep_acked();
        let after = crate::dump_frame(&app, 100, 30);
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
        let dot = Theme::default().icons.unread;
        // the rail's own row for the channel, not the header above the messages
        let rail_row = |frame: &str| {
            frame
                .lines()
                .find(|line| line.contains("❯ # general"))
                .unwrap_or_default()
                .to_owned()
        };

        // the server has not answered the ack yet, so the row still counts mentions
        app.snapshot.channels[index].unread = true;
        app.snapshot.channels[index].mentions = 3;
        let before = crate::dump_frame(&app, 100, 30);
        assert!(rail_row(&before).contains(" 3"), "{before}");

        // the ack for that message is already out, so the count comes off and stays off
        app.acked.insert(format!("{channel}:{newest}"));
        app.keep_acked();
        let after = crate::dump_frame(&app, 100, 30);
        assert!(!rail_row(&after).contains(" 3"), "{after}");
        assert_eq!(app.snapshot.channels[index].mentions, 0);

        // a dot with no mention count goes the same way
        app.snapshot.channels[index].unread = true;
        app.snapshot.channels[index].mentions = 0;
        let before = crate::dump_frame(&app, 100, 30);
        assert!(rail_row(&before).contains(dot), "{before}");
        app.keep_acked();
        let after = crate::dump_frame(&app, 100, 30);
        assert!(!rail_row(&after).contains(dot), "{after}");

        // something newer arrives: the dot belongs back until that is acked too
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
            !frame.contains("TEXT CHANNELS"),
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
        let frame = crate::dump_frame(&app, 100, 30);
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
        let boxed: Vec<&str> = frame.lines().filter(|line| line.contains('@')).collect();
        assert!(!boxed.is_empty(), "the bright side draws bright cells");
        let line = boxed[0];
        let at = line.find('@').expect("a bright cell");
        assert!(at > 60, "the bright side is on the right: {line}");
    }

    #[test]
    fn fitting_cuts_with_an_ellipsis() {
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
}
