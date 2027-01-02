//! The grid the whole window is laid out on, at every width.
//!
//! Four columns that touch: the servers, the channels, the conversation and the people.
//! The three lists each have a share of the window and the conversation has the rest, so a
//! bigger window is the same picture drawn bigger. A window too narrow for all four loses
//! one thing at a time and always in the same order: the people go, then the servers
//! shrink to initials, then the servers go.

use crate::app::Pane;

/// the narrowest window with room for the people
const PEOPLE_FROM: u16 = 110;
/// the narrowest window where the servers are written out
const NAMES_FROM: u16 = 92;
/// the narrowest window with the servers in it at all
const RAIL_FROM: u16 = 72;
/// the narrowest window with two things side by side. under it there is one at a time, the
/// one the keys are in, the way a phone shows it
const TWO_FROM: u16 = 60;
/// how wide the servers are as initials: an edge, two letters, and a count of two digits
const INITIALS: u16 = 8;
/// how wide the people are when they are called up in a window too narrow to keep them
const CALLED: u16 = 18;
/// the conversation keeps at least this much whatever the lists were dragged to
const TALK_LEAST: u16 = 40;
/// and it stops growing here. past it the lists take the extra, in their own proportions,
/// so there is never a column of nothing
const TALK_MOST: u16 = 260;

/// what a list's width is set to when nobody has touched it, in the config's own numbers
pub const CHANNELS_SET: u16 = 23;
pub const PEOPLE_SET: u16 = 24;
pub const RAIL_SET: u16 = 18;

/// how wide each column is
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Grid {
    pub rail: u16,
    pub channels: u16,
    pub talk: u16,
    pub people: u16,
}

/// how many rows a pane's title takes: with a row of air under it when the window is tall
/// enough to have one to spare. every pane asks this, so their first rows line up
pub(super) fn title(height: u16) -> u16 {
    if height >= 24 { 2 } else { 1.min(height) }
}

/// whether the servers are initials rather than names at this width of theirs
pub(super) fn initials(rail: u16) -> bool {
    rail <= INITIALS
}

fn share(window: u16, percent: u32, least: u16) -> u16 {
    (((u32::from(window) * percent + 50) / 100) as u16).max(least)
}

/// how wide the channels are in this window when nobody has dragged them
fn channels_share(window: u16) -> u16 {
    share(window, 16, CHANNELS_SET)
}

/// how wide the people are in this window when nobody has dragged them
fn people_share(window: u16) -> u16 {
    share(window, 12, CALLED)
}

/// a width that was set, in cells of this window
///
/// what is kept is a share and not a count of cells, so a list that was widened on a
/// laptop is as much wider on a big screen. before the first frame there is no window, and
/// the number stands for itself
fn cells(set: u16, untouched: u16, share: u16) -> u16 {
    ((u32::from(set) * u32::from(share) + u32::from(untouched) / 2) / u32::from(untouched)) as u16
}

/// the setting that puts a list's edge at this many cells
fn setting(cells: u16, untouched: u16, share: u16) -> u16 {
    ((u32::from(cells) * u32::from(untouched) + u32::from(share) / 2) / u32::from(share)) as u16
}

pub(crate) fn channel_cells(set: u16, window: u16) -> u16 {
    if window == 0 { set } else { cells(set, CHANNELS_SET, channels_share(window)).max(12) }
}

pub(crate) fn channel_setting(cells: u16, window: u16) -> u16 {
    let set = if window == 0 { cells } else { setting(cells, CHANNELS_SET, channels_share(window)) };
    set.clamp(12, 40)
}

pub(crate) fn people_cells(set: u16, window: u16) -> u16 {
    if window == 0 { set } else { cells(set, PEOPLE_SET, people_share(window)).max(14) }
}

pub(crate) fn people_setting(cells: u16, window: u16) -> u16 {
    let set = if window == 0 { cells } else { setting(cells, PEOPLE_SET, people_share(window)) };
    set.clamp(14, 40)
}

/// how wide the servers are in this window when nobody has set them
fn rail_share(window: u16) -> u16 {
    share(window, 15, RAIL_SET)
}

pub(crate) fn rail_cells(set: u16, window: u16) -> u16 {
    if window == 0 { set } else { cells(set, RAIL_SET, rail_share(window)).max(8) }
}

/// the setting that puts the servers' edge at this many cells, which a drag needs
pub(crate) fn rail_setting(cells: u16, window: u16) -> u16 {
    let set = if window == 0 { cells } else { setting(cells, RAIL_SET, rail_share(window)) };
    set.clamp(8, 40)
}

impl Grid {
    /// the columns of a window this wide, with the lists as they were set
    ///
    /// a list the keys are in is on screen whatever the width, because a cursor nobody can
    /// see is worse than a tight column
    pub fn of(window: u16, rail: u16, channels: u16, people: u16, focus: Pane) -> Self {
        if window < TWO_FROM {
            let none = Self { rail: 0, channels: 0, talk: 0, people: 0 };
            return match focus {
                // the servers bring their channels with them, which is what they are for
                Pane::Guilds => Self { rail: INITIALS, channels: window.saturating_sub(INITIALS), ..none },
                Pane::Channels => Self { channels: window, ..none },
                Pane::Messages => Self { talk: window, ..none },
                Pane::Members => Self { people: window, ..none },
            };
        }
        let mut rail = match window {
            NAMES_FROM.. => rail_cells(rail, window).max(18),
            RAIL_FROM.. => INITIALS,
            _ if focus == Pane::Guilds => INITIALS,
            _ => 0,
        };
        let mut people = match window {
            PEOPLE_FROM.. => people_cells(people, window),
            _ if focus == Pane::Members => CALLED,
            _ => 0,
        };
        let mut channels = channel_cells(channels, window);
        // people who were called up push the other lists out in the order they would have
        // gone in anyway, rather than squeezing the conversation to a ribbon
        if window < PEOPLE_FROM && people > 0 {
            if window < rail + channels + people + TALK_LEAST {
                rail = 0;
            }
            if window < channels + people + TALK_LEAST - 8 {
                channels = 0;
            }
        }
        // lists dragged wider than the window can afford give the difference back
        let over = (rail + channels + people + TALK_LEAST).saturating_sub(window);
        let give = over.min(channels.saturating_sub(12));
        channels -= give;
        people -= (over - give).min(people.saturating_sub(14));
        let mut talk = window.saturating_sub(rail + channels + people);
        if talk > TALK_MOST {
            let spare = talk - TALK_MOST;
            let (left, right) = (spare * 3 / 10, spare * 3 / 10);
            rail += left;
            people += right;
            channels += spare - left - right;
            talk = TALK_MOST;
        }
        Self { rail, channels, talk, people }
    }

    /// the same grid with one pane taken out of it, its width going to the conversation
    ///
    /// a pane hidden by hand is not a narrower window: the rest of the screen is what it
    /// would have been, which is why the width goes to the conversation and not to the
    /// proportions the window would give
    pub fn without(self, pane: Pane) -> Self {
        let Grid { rail, channels, talk, people } = self;
        match pane {
            Pane::Guilds if rail > 0 => Self { rail: 0, talk: talk + rail, ..self },
            Pane::Channels if channels > 0 => Self { channels: 0, talk: talk + channels, ..self },
            Pane::Members if people > 0 => Self { people: 0, talk: talk + people, ..self },
            _ => Self { rail, channels, talk, people },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(window: u16) -> Grid {
        Grid::of(window, RAIL_SET, CHANNELS_SET, PEOPLE_SET, Pane::Channels)
    }

    #[test]
    fn a_window_that_narrows_loses_one_thing_at_a_time_and_always_in_the_same_order() {
        // how much is left: the people, then the names of the servers, then the servers
        let stage = |window: u16| {
            let grid = at(window);
            match (grid.people > 0, grid.rail) {
                (true, rail) if !initials(rail) => 3,
                (false, rail) if !initials(rail) => 2,
                (false, INITIALS) => 1,
                (false, 0) => 0,
                _ => panic!("{window}: {grid:?} is not one of the four steps"),
            }
        };
        let mut last = stage(500);
        assert_eq!(last, 3);
        for window in (60..500).rev() {
            let now = stage(window);
            assert!(now == last || now + 1 == last, "{window} went from {last} to {now}");
            last = now;
        }
        assert_eq!(last, 0);
    }

    #[test]
    fn a_very_narrow_window_shows_what_the_keys_are_in_and_nothing_else() {
        for window in 24..TWO_FROM {
            for focus in [Pane::Guilds, Pane::Channels, Pane::Messages, Pane::Members] {
                let Grid { rail, channels, talk, people } = Grid::of(window, RAIL_SET, 40, 40, focus);
                assert_eq!(rail + channels + talk + people, window);
                let widest = [channels, talk, people].into_iter().filter(|wide| *wide > 0).count();
                assert_eq!(widest, 1, "{window} {focus:?}");
            }
        }
    }

    #[test]
    fn the_columns_fill_every_window_and_keep_their_proportions() {
        for window in 60..=600 {
            for focus in [Pane::Guilds, Pane::Channels, Pane::Messages, Pane::Members] {
                for (channels, people) in [(12, 14), (23, 24), (40, 40)] {
                    let grid = Grid::of(window, RAIL_SET, channels, people, focus);
                    let Grid { rail, channels, talk, people } = grid;
                    assert_eq!(rail + channels + talk + people, window, "{grid:?}");
                    assert!((32..=TALK_MOST).contains(&talk), "{window} {focus:?}: {grid:?}");
                }
            }
        }
        for window in [160u16, 200, 240, 320, 400] {
            let Grid { rail, channels, talk, people } = at(window);
            let near = |cells: u16, percent: u16| (cells * 100 / window).abs_diff(percent) <= 1;
            assert!(near(rail, 15) && near(channels, 16) && near(people, 12) && near(talk, 57));
        }
    }

    #[test]
    fn an_edge_that_is_dragged_lands_where_it_was_let_go() {
        for window in [80u16, 100, 140, 200, 400] {
            for wanted in [20u16, 24, 30] {
                let set = channel_setting(wanted, window);
                if set > 12 && set < 40 {
                    // a big window has more cells than the setting has steps
                    let step = channels_share(window) / CHANNELS_SET + 1;
                    assert!(channel_cells(set, window).abs_diff(wanted) <= step, "{window} {wanted}");
                }
            }
        }
    }
}
