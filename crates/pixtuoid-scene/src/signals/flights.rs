//! Messages on their way: a paper plane from who wrote to who reads, and the
//! letter it leaves on their desk.

use std::sync::{Arc, LazyLock};
use std::time::SystemTime;

use pixtuoid_core::AgentId;
use pixtuoid_core::signals::Talk;

use super::marks::Workplace;
use super::{DENSITY, Stamp, View, art, epoch_ms};
use crate::display::{Layer, PieceKind, Span};
use crate::layout::Facing;
use crate::sim::SimFrame;
use crate::sprite::Frame;

/// How long the shortest and the longest flight take.
const FLIGHT_MS: (u64, u64) = (1_500, 3_000);
/// What each art pixel of the way adds to the shortest.
const MS_PER_PX: f32 = 2.6;
/// How long a letter lies on the desk it reached.
const LETTER_MS: u64 = 20_000;
/// The most planes in the air at once.
const MAX_FLYING: usize = 6;
/// The most letters one desk shows.
const MAX_LETTERS: usize = 3;

/// Queue this family's pieces.
pub(crate) fn push(view: &View<'_>, order: &mut Vec<(Span, PieceKind)>) {
    let talks = &view.frame.signals.talks;
    if talks.is_empty() {
        return;
    }
    let now = epoch_ms(view.timing.now);
    let mut read: Vec<(AgentId, usize)> = Vec::new();
    for (nth, talk) in talks.iter().enumerate() {
        let Some(since) = now.checked_sub(talk.at_ms) else {
            continue;
        };
        if since >= FLIGHT_MS.1 + LETTER_MS {
            continue;
        }
        let Some(flight) = Flight::of(talk, view) else {
            continue;
        };
        if since < flight.takes_ms {
            if flies(talks, nth) {
                order.extend(flight.pieces(since));
            }
            continue;
        }
        let lies = since - flight.takes_ms < LETTER_MS;
        let Some(desk) = flight.desk.filter(|_| lies) else {
            continue;
        };
        let under = match read.iter_mut().find(|(who, _)| *who == talk.to) {
            Some((_, letters)) => {
                *letters += 1;
                *letters - 1
            }
            None => {
                read.push((talk.to, 1));
                0
            }
        };
        if under < MAX_LETTERS {
            order.extend(letter(&desk, under));
        }
    }
}

/// Whether it moves between beats at `now`: while a plane that shows here may
/// be in the air.
pub(crate) fn moves(frame: &SimFrame, now: SystemTime) -> bool {
    let now = epoch_ms(now);
    let here = |id: AgentId| frame.agents.iter().any(|agent| agent.agent_id == id);
    frame.signals.talks.iter().any(|talk| {
        (now.checked_sub(talk.at_ms)).is_some_and(|since| since < FLIGHT_MS.1)
            && (here(talk.from) || here(talk.to))
    })
}

/// Whether the `nth` of `talks` is flown: one sent while [`MAX_FLYING`] are up
/// is only a letter where it lands. Decided from the times alone, so a plane
/// never appears or vanishes on its way.
fn flies(talks: &[Talk], nth: usize) -> bool {
    let mut up: Vec<u64> = Vec::with_capacity(MAX_FLYING);
    // Every flight is taken for the longest, since how far each goes changes as
    // people walk.
    for (i, talk) in talks.iter().enumerate().take(nth + 1) {
        up.retain(|&at| at + FLIGHT_MS.1 > talk.at_ms);
        let takes_off = up.len() < MAX_FLYING;
        if i == nth {
            return takes_off;
        }
        if takes_off {
            up.push(talk.at_ms);
        }
    }
    false
}

/// A place a plane leaves or reaches, in art pixels: the point on the floor
/// under it, and how high over that it is held.
#[derive(Clone, Copy)]
struct Stop {
    x: f32,
    floor: f32,
    height: f32,
}

/// One message's way.
struct Flight {
    from: Stop,
    to: Stop,
    takes_ms: u64,
    /// The highest row it may fly over: the wall and its board stay clear.
    ceiling: f32,
    /// The reader's desk; `None` for one elsewhere.
    desk: Option<Workplace>,
}

/// How high a hand throws from, a letter lies and a plane crosses the
/// elevator's door, over the floor there.
const HAND_H: f32 = 22.0;
const DOOR_H: f32 = 30.0;
/// How far the arc rises over the straight way, and what each pixel of the way
/// adds to it.
const ARC: f32 = 22.0;
const ARC_PER_PX: f32 = 0.09;

impl Flight {
    /// `talk`'s way over this floor; `None` when neither end is on it.
    fn of(talk: &Talk, view: &View<'_>) -> Option<Self> {
        let (frame, office) = (view.frame, view.office);
        if talk.from == talk.to {
            return None;
        }
        let slot = |id: AgentId| frame.agents.iter().find(|agent| agent.agent_id == id);
        let (writer, reader) = (slot(talk.from), slot(talk.to));
        if writer.is_none() && reader.is_none() {
            return None;
        }
        let art = |v: u16| f32::from(v) * f32::from(DENSITY);
        let door = office.layout.door_rect();
        let elevator = Stop {
            x: art(door.x) + art(door.width) / 2.0,
            floor: art(door.y + door.height),
            height: DOOR_H,
        };
        let desk = |of: Option<&pixtuoid_core::AgentSlot>| {
            of.and_then(|agent| Workplace::of(agent, office))
        };
        let at_desk = |desk: Workplace| {
            let (x, y) = desk.letter_at(0);
            let floor = art(desk.row + 1);
            let y = y as f32 + f32::from(LETTER.height()) / 2.0;
            Stop {
                x: x as f32 + f32::from(LETTER.width()) / 2.0,
                floor,
                height: floor - y,
            }
        };
        let standing = |id: AgentId| {
            let c = (frame.characters.iter()).find(|c| frame.agents[c.agent_idx].agent_id == id)?;
            Some(Stop {
                x: art(c.top_left.x) + art(crate::layout::CHARACTER_SPRITE_W) / 2.0,
                floor: art(c.sort_row + 1),
                height: HAND_H,
            })
        };
        let from = match writer {
            Some(_) => standing(talk.from).or_else(|| desk(writer).map(at_desk))?,
            None => elevator,
        };
        let desk = desk(reader);
        let to = match reader {
            Some(_) => desk.map(at_desk).or_else(|| standing(talk.to))?,
            None => elevator,
        };
        let way = libm::hypotf(to.x - from.x, to.floor - from.floor);
        let top = |stop: Stop| stop.floor - stop.height;
        Some(Self {
            from,
            to,
            takes_ms: (FLIGHT_MS.0 + (way * MS_PER_PX) as u64).min(FLIGHT_MS.1),
            ceiling: (art(office.layout.wall_band_h()))
                .min(top(from))
                .min(top(to)),
            desk,
        })
    }

    /// Where it is `on` of the way there: its point on the floor and its height.
    fn at(&self, on: f32) -> Stop {
        let between = |a: f32, b: f32| a + (b - a) * on;
        let way = libm::hypotf(self.to.x - self.from.x, self.to.floor - self.from.floor);
        let floor = between(self.from.floor, self.to.floor);
        let height = between(self.from.height, self.to.height)
            + (ARC + way * ARC_PER_PX) * 4.0 * on * (1.0 - on);
        Stop {
            x: between(self.from.x, self.to.x),
            floor,
            height: height.min(floor - self.ceiling),
        }
    }

    /// The plane and its shadow `since` ms after it took off.
    fn pieces(&self, since: u64) -> impl Iterator<Item = (Span, PieceKind)> {
        /// How far ahead a plane looks to point where it goes.
        const AHEAD: f32 = 0.05;
        let on = since as f32 / self.takes_ms as f32;
        let (here, next) = (self.at(on), self.at(on + AHEAD));
        let heading = (
            next.x - here.x,
            (next.floor - next.height) - (here.floor - here.height),
        );
        let plane = &PLANES[octant(heading)];
        let row = (here.floor / f32::from(DENSITY)) as u16;
        [
            // Under everything that stands, on the floor alone.
            centred(&SHADOW, (here.x, here.floor), (0, Layer::Over), false),
            // White in a dark room too: what it carries is worth a look.
            centred(
                plane,
                (here.x, here.floor - here.height),
                (row, Layer::Over),
                true,
            ),
        ]
        .into_iter()
        .flatten()
    }
}

/// `art` centred on art pixel `(x, y)`.
fn centred(
    art: &Arc<Frame>,
    (x, y): (f32, f32),
    row: (u16, Layer),
    glows: bool,
) -> Option<(Span, PieceKind)> {
    let at = (
        x.round() as i32 - i32::from(art.width()) / 2,
        y.round() as i32 - i32::from(art.height()) / 2,
    );
    Stamp::piece(art, at, row, glows)
}

/// Which of [`PLANES`] points along `(dx, dy)` on the screen.
fn octant((dx, dy): (f32, f32)) -> usize {
    let turns = libm::atan2f(dy, dx) / std::f32::consts::TAU;
    ((turns * PLANES.len() as f32).round() as i32).rem_euclid(PLANES.len() as i32) as usize
}

const PAPER: [(char, u32); 5] = [
    ('o', 0x001a_1a2e),
    ('w', 0x00fb_faf4),
    ('m', 0x00d9_dbe6),
    ('s', 0x00a9_adc2),
    ('r', 0x00d8_4a3e),
];

/// The plane flying north: its lit wing west of the fold.
const NORTH: [&str; 15] = [
    "......o......", //
    ".....owo.....", //
    ".....owo.....", //
    "....owsmo....", //
    "....owsmo....", //
    "...owwsmmo...", //
    "...owwsmmo...", //
    "..owwwsmmmo..", //
    "..owwwsmmmo..", //
    ".owwwwsmmmmo.", //
    ".owwwwsmmmmo.", //
    "owwwwosommmmo", //
    "owwwo.o.ommmo", //
    "owoo.....oomo", //
    "oo.........oo", //
];
/// Flying north-east: its lit wing the upper one.
const NORTH_EAST: [&str; 13] = [
    "...........oo", //
    "........ooowo", //
    ".....ooowwso.", //
    "..ooowwwwsmo.", //
    "oowwwwwwsmo..", //
    ".oowwwwsmmo..", //
    "...oowsmmo...", //
    ".....osmmo...", //
    ".....oommmo..", //
    "......ommo...", //
    "......ommo...", //
    ".......omo...", //
    ".......oo....", //
];

/// `frame`'s pixels where `from` says each comes from.
fn turned(frame: &Frame, (w, h): (u16, u16), from: impl Fn(u16, u16) -> (u16, u16)) -> Frame {
    let pixels = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (x, y) = from(x, y);
            frame.get(x, y).copied().flatten()
        })
        .collect();
    Frame::from_pixels(w, h, pixels)
}

/// The plane at each heading, clockwise from east as the screen turns.
static PLANES: LazyLock<[Arc<Frame>; 8]> = LazyLock::new(|| {
    let north = art(&NORTH, &PAPER);
    let north_east = art(&NORTH_EAST, &PAPER);
    let (w, h) = (north.width(), north.height());
    // The lit wing stays the upper one.
    let east = turned(&north, (h, w), |x, y| (y, h - 1 - x));
    let south = turned(&north, (w, h), |x, y| (x, h - 1 - y));
    let (dw, dh) = (north_east.width(), north_east.height());
    let south_east = turned(&north_east, (dw, dh), |x, y| (x, dh - 1 - y));
    let (west, south_west, north_west) = (
        east.mirror_horizontal(),
        south_east.mirror_horizontal(),
        north_east.mirror_horizontal(),
    );
    [
        Arc::new(east),
        Arc::new(south_east),
        Arc::new(south),
        Arc::new(south_west),
        Arc::new(west),
        Arc::new(north_west),
        north,
        north_east,
    ]
});

/// A plane's shadow: every other pixel, the floor showing between.
static SHADOW: LazyLock<Arc<Frame>> = LazyLock::new(|| {
    art(
        &[
            "...x.x.x...", //
            ".x.x.x.x.x.", //
            "x.x.x.x.x.x", //
            ".x.x.x.x.x.", //
            "...x.x.x...", //
        ],
        &[('x', 0x0017_1420)],
    )
});

static LETTER: LazyLock<Arc<Frame>> = LazyLock::new(|| {
    art(
        &[
            "ooooooooooooo", //
            "omwwwwwwwwwmo", //
            "owmwwwwwwwmwo", //
            "owwmwwwwwmwwo", //
            "owwwmrrrmwwwo", //
            "owwwwrrrwwwwo", //
            "owwwwwwwwwwwo", //
            "ossssssssssso", //
            "ooooooooooooo", //
        ],
        &PAPER,
    )
});
/// Where the first letter lies on a desk's art: before the monitor on one that
/// faces the viewer, west of its sitter on the other.
const LETTER_SOUTH: (i32, i32) = (12, 15);
const LETTER_NORTH: (i32, i32) = (1, 22);
/// How far each next letter lies off the last.
const LETTER_STEP: (i32, i32) = (2, -2);

impl Workplace {
    /// Where the letter on `under` others lies, in art pixels.
    fn letter_at(&self, under: usize) -> (i32, i32) {
        let (x, y) = if self.facing == Facing::North {
            LETTER_NORTH
        } else {
            LETTER_SOUTH
        };
        let n = under as i32;
        (
            self.at.0 + x + LETTER_STEP.0 * n,
            self.at.1 + y + LETTER_STEP.1 * n,
        )
    }
}

fn letter(desk: &Workplace, under: usize) -> Option<(Span, PieceKind)> {
    Stamp::piece(
        &LETTER,
        desk.letter_at(under),
        (desk.row, Layer::Over),
        false,
    )
}

#[cfg(test)]
mod tests {
    use pixtuoid_core::signals::Signals;

    use super::super::marks::tests::{NOW_MS, Staged, at};
    use super::*;

    fn talk(from: AgentId, to: AgentId, at_ms: u64) -> Talk {
        Talk {
            id: at_ms,
            from,
            to,
            at_ms,
            text: String::new(),
        }
    }

    fn said(office: &mut Staged, talks: Vec<Talk>) {
        office.frame.signals = Arc::new(Signals {
            talks,
            ..Default::default()
        });
    }

    fn count(office: &Staged, now: u64) -> usize {
        office.drawn(push, now).len()
    }

    #[test]
    fn a_plane_flies_lands_as_a_letter_and_is_cleared_away() {
        let mut office = Staged::new(4);
        let sent = talk(office.id(0), office.id(3), NOW_MS);
        said(&mut office, vec![sent]);
        assert_eq!(count(&office, NOW_MS - 1), 0);
        assert_eq!(count(&office, NOW_MS + 1), 2, "a plane and its shadow");
        assert!(moves(&office.frame, at(NOW_MS + 1)));
        let landed = NOW_MS + FLIGHT_MS.1;
        assert_eq!(count(&office, landed), 1, "a letter");
        assert!(!moves(&office.frame, at(landed)));
        assert_eq!(count(&office, landed + LETTER_MS), 0);
    }

    #[test]
    fn one_end_elsewhere_flies_by_the_elevator_and_two_not_at_all() {
        let mut office = Staged::new(1);
        let away = AgentId::from_transcript_path("/away.jsonl");
        let further = AgentId::from_transcript_path("/further.jsonl");
        let here = office.id(0);
        for (from, to, flying, landed) in [
            (here, away, 2, 0),
            (away, here, 2, 1),
            (away, further, 0, 0),
        ] {
            said(&mut office, vec![talk(from, to, NOW_MS)]);
            assert_eq!(count(&office, NOW_MS + 1), flying);
            assert_eq!(moves(&office.frame, at(NOW_MS + 1)), flying > 0);
            assert_eq!(count(&office, NOW_MS + FLIGHT_MS.1), landed);
        }
    }

    #[test]
    fn no_more_than_six_fly_and_none_vanishes_on_its_way() {
        let mut office = Staged::new(2);
        let (a, b) = (office.id(0), office.id(1));
        let talks: Vec<Talk> = (0..20).map(|n| talk(a, b, NOW_MS + n * 100)).collect();
        said(&mut office, talks.clone());
        for ms in (0..FLIGHT_MS.1).step_by(100) {
            let up = (0..talks.len())
                .filter(|&n| flies(&talks, n))
                .filter(|&n| {
                    let since = (NOW_MS + ms).checked_sub(talks[n].at_ms);
                    since.is_some_and(|since| since < FLIGHT_MS.1)
                })
                .count();
            assert!(up <= MAX_FLYING, "{up} at {ms}");
        }
        // Whoever comes later changes nothing for one already up.
        assert!((1..=talks.len()).all(|n| flies(&talks[..n], 0)));
    }

    #[test]
    fn a_plane_points_where_it_goes() {
        let tip = |heading: (f32, f32)| {
            let art = &PLANES[octant(heading)];
            let (w, h) = (f32::from(art.width()), f32::from(art.height()));
            // Its fold runs nose to tail, so its lit and shaded wings balance
            // round it and its mass lies behind the middle.
            let (mut n, mut x, mut y) = (0.0, 0.0, 0.0);
            for row in 0..art.height() {
                for col in 0..art.width() {
                    if art.get(col, row).copied().flatten().is_some() {
                        (n, x, y) = (n + 1.0, x + f32::from(col), y + f32::from(row));
                    }
                }
            }
            ((w - 1.0) / 2.0 - x / n, (h - 1.0) / 2.0 - y / n)
        };
        for heading in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
            let (x, y) = tip(heading);
            assert!(x * heading.0 + y * heading.1 > 0.0, "{heading:?}: {x} {y}");
        }
    }
}
