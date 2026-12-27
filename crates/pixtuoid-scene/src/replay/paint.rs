//! What the replay lays over the office: the timeline while it plays, the day in
//! numbers once it is over. Set in the large look's face, for a picture of a
//! pixel to each of its own.

use std::time::{Duration, SystemTime};

use super::toll::Summary;
use super::{Mix, Replay};
use crate::cutaway::{Canvas, GridInk, large_cell, paint_ink, paint_large_grid};
use crate::display::cells::CellGrid;
use crate::display::text::cells;
use crate::look::Dim;
use crate::pack::OfficeArt;
use crate::sprite::{Rgb, RgbBuffer};
use crate::theme::Theme;

/// The line round everything laid over the office.
const OUTLINE: Rgb = Rgb::from_u32(0x001a_1a2e);

/// Between a panel and the picture's edge.
const MARGIN: i32 = 4;
/// Between a panel's edge and what it holds.
const PAD: i32 = 8;
/// How many times its own size the clock and the card's numbers are set.
const BIG: i32 = 2;

/// How tall the timeline's bar is, its outline aside.
const BAR_H: i32 = 14;
/// How far the playhead reaches past the bar, up and down.
const HEAD_REACH: i32 = 4;
/// The playhead's width.
const HEAD_W: i32 = 3;
/// A release's flag: its pole's height over the bar, and its cloth.
const POLE_H: i32 = 10;
const CLOTH: (i32, i32) = (7, 5);
/// What the day still to come is dimmed to on the bar.
const TO_COME: f32 = 0.4;
/// The fewest of the bar's rows a wait shows in: one among many at work would
/// else round to none.
const WAIT_ROWS: i32 = 3;

/// The minutes the clock may step by: the fewest that keep each reading up for
/// [`READING`], since a number that changes every frame is a blur.
const CLOCK_STEPS: [u64; 6] = [1, 2, 5, 10, 15, 30];
const READING: Duration = Duration::from_millis(500);
const MINUTE_MS: u64 = Duration::from_mins(1).as_millis() as u64;
const HOUR_MINS: u64 = 60;

/// The pause mark blinks on and off this often.
const BLINK: Duration = Duration::from_millis(800);
/// The mark of a held or a running replay, a pair of bars or a triangle.
const MARK: (i32, i32) = (12, 14);
/// How wide each of the pair is.
const PAUSE_BAR_W: i32 = 4;

/// The closing card's width, at most.
const CARD_W: i32 = 480;
/// Between the card's blocks, and between its lines.
const BLOCK_GAP: i32 = 14;
const LINE_GAP: i32 = 4;
/// What the office behind the card is dimmed to.
const BEHIND_CARD: f32 = 0.45;

const NOBODY: &str = "Nobody was in the office that day.";
const TITLE: &str = "The day in numbers";

pub(super) fn paint(
    replay: &Replay,
    buf: &mut RgbBuffer,
    theme: &Theme,
    pack: &OfficeArt,
    now: SystemTime,
) {
    let mut sheet = Sheet {
        size: (i32::from(buf.width()), i32::from(buf.height())),
        inks: Inks::of(theme),
        buf,
        pack,
    };
    if replay.over() {
        sheet.card(replay);
    } else {
        sheet.timeline(replay, now);
    }
}

struct Inks {
    plate: Rgb,
    title: Rgb,
    text: Rgb,
    faint: Rgb,
    work: Rgb,
    user: Rgb,
    nothing: Rgb,
    nobody: Rgb,
    release: Rgb,
}

impl Inks {
    fn of(theme: &Theme) -> Self {
        let ui = &theme.ui;
        Self {
            plate: ui.tooltip_bg,
            title: ui.tooltip_title,
            text: ui.tooltip_text,
            faint: ui.tooltip_dim,
            work: ui.label_running,
            user: ui.label_requires_action,
            nothing: ui.label_idle,
            nobody: ui.tooltip_bg.ramp(1),
            release: ui.neon_star,
        }
    }
}

/// A picture being laid over.
struct Sheet<'a> {
    buf: &'a mut RgbBuffer,
    size: (i32, i32),
    inks: Inks,
    pack: &'a OfficeArt,
}

/// The large face's cell.
fn cell() -> (i32, i32) {
    let cell = large_cell();
    (i32::from(cell.w), i32::from(cell.h))
}

/// `text`'s width set `side` times its size.
fn width(text: &str, side: i32) -> i32 {
    i32::from(cells(text)) * cell().0 * side
}

impl Sheet<'_> {
    fn fill(&mut self, (x, y): (i32, i32), (w, h): (i32, i32), ink: Rgb) {
        for y in y..y + h {
            for x in x..x + w {
                self.buf.set(x, y, ink);
            }
        }
    }

    /// A plate with a dark line round it and its corners off.
    fn plate(&mut self, (x, y): (i32, i32), (w, h): (i32, i32)) {
        self.fill((x + 1, y), (w - 2, h), OUTLINE);
        self.fill((x, y + 1), (w, h - 2), OUTLINE);
        self.fill((x + 1, y + 1), (w - 2, h - 2), self.inks.plate);
    }

    fn write(&mut self, at: (i32, i32), text: &str, ink: Rgb) {
        let mut line = CellGrid::new(cells(text), 1);
        line.put((0, 0), text, Some(ink), false);
        let ink = GridInk {
            text: ink,
            halo: None,
            shadow: None,
        };
        paint_large_grid(self.buf, &line, at, self.pack, ink);
    }

    /// `text`, digits and Latin letters, [`BIG`].
    fn write_big(&mut self, (mut x, y): (i32, i32), text: &str, ink: Rgb) {
        for c in text.chars() {
            let symbol = c.encode_utf8(&mut [0; 4]).to_owned();
            if let Some(rows) = crate::cutaway::text::large_glyph(&symbol) {
                paint_ink(self.buf, &rows, (x, y), BIG, ink);
            }
            x += width(&symbol, BIG);
        }
    }

    fn timeline(&mut self, replay: &Replay, now: SystemTime) {
        let (w, h) = self.size;
        let clock_h = cell().1 * BIG;
        let clock = clock(replay);
        let plate_h = clock_h + PAD;
        let top = h - MARGIN - plate_h;
        self.plate((MARGIN, top), (w - 2 * MARGIN, plate_h));

        let left = MARGIN + PAD;
        let clock_w = width(&clock, BIG);
        self.write_big((left, top + PAD / 2), &clock, self.inks.title);

        let mark = (left + clock_w + PAD, top + (plate_h - MARK.1) / 2);
        self.mark(mark, replay.paused, now);
        let from = mark.0 + MARK.0 + PAD + PAD / 2;
        let bar_w = w - MARGIN - PAD - from;
        if bar_w <= 0 {
            return;
        }
        // Low on its plate: the flags stand over it.
        let bar_y = top + plate_h - PAD - HEAD_REACH - BAR_H;
        self.fill((from - 1, bar_y - 1), (bar_w + 2, BAR_H + 2), OUTLINE);
        let share = |at: Duration| at.as_secs_f64() / replay.length.as_secs_f64();
        let across = |at: Duration| (share(at) * f64::from(bar_w)) as i32;
        let head = across(replay.elapsed);
        self.bar(replay, (from, bar_y), (bar_w, head));

        for &at in &replay.releases {
            let x = across(at);
            self.flag((from + x.min(bar_w - 1), bar_y), x <= head);
        }

        let (x, y) = (from + head - HEAD_W / 2, bar_y - HEAD_REACH);
        let tall = BAR_H + 2 * HEAD_REACH;
        self.fill((x - 1, y - 1), (HEAD_W + 2, tall + 2), OUTLINE);
        self.fill((x, y), (HEAD_W, tall), self.inks.title);
    }

    /// The mark that says whether the replay runs: lit and blinking while it is
    /// held.
    fn mark(&mut self, (x, y): (i32, i32), paused: bool, now: SystemTime) {
        let (w, h) = MARK;
        if paused {
            let lit = (now.duration_since(SystemTime::UNIX_EPOCH))
                .is_ok_and(|t| (t.as_millis() / BLINK.as_millis()).is_multiple_of(2));
            let ink = if lit {
                self.inks.title
            } else {
                self.inks.faint
            };
            for x in [x, x + w - PAUSE_BAR_W] {
                self.fill((x, y), (PAUSE_BAR_W, h), ink);
            }
            return;
        }
        for column in 0..w {
            let off = column * h / (2 * w);
            self.fill((x + column, y + off), (1, h - 2 * off), self.inks.faint);
        }
    }

    /// The bar's columns: how the office's agents split between work, at the
    /// foot, and their two waits, over it.
    fn bar(&mut self, replay: &Replay, (x, y): (i32, i32), (w, head): (i32, i32)) {
        let length = replay.length.as_secs_f64();
        let mut mixes = Columns::new(&replay.mixes, length / f64::from(w));
        for column in 0..w {
            let inks = [&self.inks.user, &self.inks.nothing, &self.inks.work].map(|ink| {
                let seen = if column <= head { 1.0 } else { TO_COME };
                Dim::from_brightness(seen).of(*ink)
            });
            let Some([work, user, nothing]) = mixes.next() else {
                self.fill((x + column, y), (1, BAR_H), self.inks.nobody);
                continue;
            };
            let rows = |part: f64| {
                let rows = (part * f64::from(BAR_H)).round() as i32;
                if part > 0.0 { rows.max(WAIT_ROWS) } else { 0 }
            };
            let (user, nothing) = (rows(user), rows(nothing));
            // Where all wait, the two share the bar between them.
            let nothing = if work > 0.0 {
                nothing.min(BAR_H - user)
            } else {
                BAR_H - user.min(BAR_H)
            };
            let mut top = y;
            for (ink, tall) in inks.into_iter().zip([user, nothing, BAR_H]) {
                let tall = tall.min(y + BAR_H - top);
                self.fill((x + column, top), (1, tall), ink);
                top += tall;
            }
        }
    }

    /// A release's flag, its pole's foot on `(x, bar)`.
    fn flag(&mut self, (x, bar): (i32, i32), raised: bool) {
        let seen = Dim::from_brightness(if raised { 1.0 } else { TO_COME });
        let (pole, cloth) = (seen.of(self.inks.title), seen.of(self.inks.release));
        self.fill((x, bar - POLE_H), (1, POLE_H), pole);
        self.fill((x + 1, bar - POLE_H), CLOTH, cloth);
    }

    fn card(&mut self, replay: &Replay) {
        Dim::from_brightness(BEHIND_CARD).apply(self.buf);
        let day = crate::localclock::local_time(at_ms(replay.day.from_ms));
        let day = day.strftime("%a %-d %b").to_string();
        let summary = &replay.summary;
        let (_, line) = cell();
        let block = BIG * line + LINE_GAP + line;
        let foot = if replay.nobody_came() {
            line
        } else {
            2 * block + 2 * BLOCK_GAP + 1 + BLOCK_GAP + self.lost_lines(summary)
        };
        let tall = 2 * BLOCK_GAP + line + BLOCK_GAP + foot;
        let wide = CARD_W.min(self.size.0 - 2 * MARGIN);
        let at = ((self.size.0 - wide) / 2, ((self.size.1 - tall) / 2).max(0));
        self.plate(at, (wide, tall));

        let (left, right) = (at.0 + 2 * PAD, at.0 + wide - 2 * PAD);
        let mut y = at.1 + BLOCK_GAP;
        self.write((left, y), TITLE, self.inks.title);
        if !replay.nobody_came() {
            self.write((right - width(&day, 1), y), &day, self.inks.faint);
        }
        y += line + BLOCK_GAP;
        if replay.nobody_came() {
            self.write((left, y), NOBODY, self.inks.text);
            return;
        }

        let agents = (summary.agents.to_string(), "agents", self.inks.title);
        let worked = (spent(summary.total.work), "worked", self.inks.work);
        let shipped = (summary.shipped.to_string(), "shipped", self.inks.release);
        self.figures((left, y), right - left, &[agents, worked, shipped]);
        y += block + BLOCK_GAP;
        let user = (spent(summary.total.user), "waiting for you", self.inks.user);
        let nothing = (
            spent(summary.total.nothing),
            "waiting for nothing",
            self.inks.nothing,
        );
        self.figures((left, y), right - left, &[user, nothing]);
        y += block + BLOCK_GAP;
        self.fill((left, y), (right - left, 1), self.inks.faint);
        y += 1 + BLOCK_GAP;
        self.losses((left, y), right, summary);
    }

    /// Numbers side by side in `wide`, what each counts under it.
    fn figures(&mut self, (x, y): (i32, i32), wide: i32, figures: &[(String, &str, Rgb)]) {
        let (_, line) = cell();
        let column = wide / i32::try_from(figures.len().max(1)).unwrap_or(1);
        for (x, (number, what, ink)) in (x..).step_by(column.unsigned_abs() as usize).zip(figures) {
            self.write_big((x, y), number, *ink);
            self.write((x, y + BIG * line + LINE_GAP), what, self.inks.text);
        }
    }

    /// How tall [`losses`](Self::losses) stands.
    fn lost_lines(&self, summary: &Summary) -> i32 {
        let lines = 1 + summary.losers.len() + usize::from(summary.slowest().is_some());
        let lines = i32::try_from(lines).unwrap_or(0);
        lines * (cell().1 + LINE_GAP) - LINE_GAP
    }

    /// Who lost the most, and in which project the most was lost.
    fn losses(&mut self, (left, mut y): (i32, i32), right: i32, summary: &Summary) {
        let next = cell().1 + LINE_GAP;
        let Some((project, lost)) = summary.slowest() else {
            self.write((left, y), "Nobody lost any time.", self.inks.text);
            return;
        };
        self.write((left, y), "Lost the most", self.inks.faint);
        y += next;
        for loser in &summary.losers {
            let name = (loser.name.as_str(), loser.project.as_str());
            self.loss((left, y), right, name, loser.toll.lost());
            y += next;
        }
        self.loss((left, y), right, ("All of", project), lost);
    }

    /// One line: whose loss, in what project, and how long.
    fn loss(&mut self, (left, y): (i32, i32), right: i32, (who, project): (&str, &str), ms: u64) {
        let lost = spent(ms);
        let lost_at = right - width(&lost, 1);
        self.write((lost_at, y), &lost, self.inks.title);
        let (cell, _) = cell();
        let room = (lost_at - left) / cell - 1;
        let who = cut(who, room);
        self.write((left, y), &who, self.inks.text);
        let after = i32::from(cells(&who)) + 1;
        let project = cut(project, room - after);
        self.write((left + after * cell, y), &project, self.inks.faint);
    }
}

/// `text` in `room` cells, its end cut off with an ellipsis where it is longer.
fn cut(text: &str, room: i32) -> String {
    let room = u16::try_from(room).unwrap_or(0);
    if cells(text) <= room {
        return text.to_owned();
    }
    let Some(kept) = room.checked_sub(1) else {
        return String::new();
    };
    let mut used = 0;
    let mut cut: String = crate::display::text::clusters(text)
        .take_while(|&(_, n)| {
            used += n;
            used <= kept
        })
        .map(|(cluster, _)| cluster)
        .collect();
    cut.push('…');
    cut
}

/// `ms` as hours and minutes, or minutes alone under an hour.
fn spent(ms: u64) -> String {
    let mins = ms / MINUTE_MS;
    match (mins / HOUR_MINS, mins % HOUR_MINS) {
        (0, mins) => format!("{mins}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, mins) => format!("{hours}h {mins}m"),
    }
}

fn at_ms(ms: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(ms)
}

/// The day's time showing, as the viewer's clock reads it, in whole
/// [`CLOCK_STEPS`].
fn clock(replay: &Replay) -> String {
    let day = replay.day.to_ms.saturating_sub(replay.day.from_ms) as f64 / MINUTE_MS as f64;
    let in_a_reading = day * READING.as_secs_f64() / replay.length.as_secs_f64();
    let step = (CLOCK_STEPS.into_iter())
        .find(|&step| step as f64 >= in_a_reading)
        .unwrap_or(HOUR_MINS);
    let local = crate::localclock::local_time(at_ms(replay.moment()));
    let minute = u64::from(local.minute().unsigned_abs());
    format!("{:02}:{:02}", local.hour(), minute - minute % step)
}

/// The bar's columns, each as wide in seconds: what share of the agents did
/// what over it, `None` where most of it had nobody at anything.
struct Columns<'a> {
    mixes: std::iter::Peekable<std::slice::Iter<'a, Mix>>,
    wide: f64,
    at: f64,
}

impl<'a> Columns<'a> {
    fn new(mixes: &'a [Mix], wide: f64) -> Self {
        Self {
            mixes: mixes.iter().peekable(),
            wide,
            at: 0.0,
        }
    }

    fn next(&mut self) -> Option<[f64; 3]> {
        let end = self.at + self.wide;
        let mut agents = [0.0; 3];
        let mut somebody = 0.0;
        while let Some(mix) = self.mixes.peek() {
            let took = mix.until.min(end) - self.at;
            if took > 0.0 {
                for (sum, n) in agents.iter_mut().zip(mix.agents) {
                    *sum += took * f64::from(n);
                }
                if mix.agents != [0; 3] {
                    somebody += took;
                }
                self.at += took;
            }
            if mix.until > end {
                break;
            }
            self.mixes.next();
        }
        self.at = end;
        let all: f64 = agents.iter().sum();
        (2.0 * somebody >= self.wide && all > 0.0).then(|| agents.map(|sum| sum / all))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_is_what_most_did_over_it_and_dark_with_nobody() {
        let mix = |until, agents| Mix { until, agents };
        let mixes = [
            mix(0.75, [0, 0, 0]),
            mix(1.5, [3, 1, 0]),
            mix(2.0, [0, 0, 4]),
            mix(3.0, [0, 0, 1]),
        ];
        let mut columns = Columns::new(&mixes, 1.0);
        assert_eq!(columns.next(), None);
        assert_eq!(columns.next(), Some([0.375, 0.125, 0.5]));
        assert_eq!(columns.next(), Some([0.0, 0.0, 1.0]));
        assert_eq!(columns.next(), None, "past the last change");
    }

    #[test]
    fn a_long_name_is_cut_to_its_room() {
        assert_eq!(cut("FleetArt", 8), "FleetArt");
        assert_eq!(cut("FleetArtist", 8), "FleetAr…");
        assert_eq!(cut("FleetArt", 0), "");
    }

    #[test]
    fn time_spent_reads_in_hours_and_minutes() {
        let mins = |n: u64| spent(n * MINUTE_MS);
        assert_eq!(
            [mins(0), mins(42), mins(120), mins(200)],
            ["0m", "42m", "2h", "3h 20m"]
        );
    }
}
