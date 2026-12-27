//! The monster's art: its three sizes, what flies off it, its boss bar and its
//! grave. Each file is a sheet of `@<name> <x> <y>` pieces, a character a
//! pixel; a pose holds only what differs from `@rest`, laid at `(x, y)`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use crate::cutaway::text::{LEFTMOST_PIXEL, glyph, large_glyph};
use crate::display::text::{ADVANCE, clusters};
use crate::sprite::{Frame, Rgb};
use crate::theme::Theme;

/// What every sheet is drawn in, but [`ZONE_INKS`].
const INKS: &[(char, u32)] = &[
    ('k', OUTLINE),
    ('d', 0x4c_8a2a),
    ('m', 0x86_c832),
    ('l', 0xc8_f060),
    ('D', 0x5a_2478),
    ('M', 0x8f_3fb4),
    ('L', 0xc8_78e6),
    ('b', 0xc0_9a4e),
    ('B', 0xf0_d684),
    ('r', 0x7a_1830),
    ('p', 0xe8_587a),
    ('t', 0xff_f6dc),
    ('T', 0xc8_b89a),
    ('y', 0xff_f06a),
    ('Y', 0xff_9a2e),
    ('o', 0xff_7a2a),
    ('w', WHITE),
    ('s', 0x5c_6070),
    ('S', 0x8f_95a5),
    ('Z', 0xc4_c9d4),
    ('e', 0x3a_2620),
    ('E', 0x5e_3d2c),
    ('h', 0x24_130f),
    ('u', 0xa8_8a70),
    ('U', 0xd9_c0a0),
    ('V', 0xf4_e6cc),
    ('g', 0x3f_8f3a),
    ('G', 0x7b_d050),
];

const OUTLINE: u32 = 0x1a_1a2e;
const WHITE: u32 = 0xff_ffff;
/// How far to white a body goes the instant it is struck, but its outline.
const LIT: f32 = 0.6;

/// The keys drawn in the zone's colour, and how far up its ramp each is.
const ZONE_INKS: [(char, i8); 3] = [('1', -5), ('2', 0), ('3', 4)];

/// The keys an eye shines in, whatever the hour.
const EYE_KEYS: [char; 2] = ['y', 'Y'];

/// A pixel of a pose that `@rest` draws.
const AS_AT_REST: char = ' ';

/// How grown a monster is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Growth {
    Small,
    Medium,
    Large,
}

/// The tries a [`Growth::Medium`] and a [`Growth::Large`] bug has withstood.
const GROWS_AT: (u32, u32) = (6, 10);

impl Growth {
    pub(super) fn of(tries: u32) -> Self {
        match tries {
            t if t >= GROWS_AT.1 => Self::Large,
            t if t >= GROWS_AT.0 => Self::Medium,
            _ => Self::Small,
        }
    }

    fn sheet(self) -> &'static str {
        match self {
            Self::Small => include_str!("small.txt"),
            Self::Medium => include_str!("medium.txt"),
            Self::Large => include_str!("large.txt"),
        }
    }

    /// Its art's size, in art pixels.
    pub(super) fn size(self) -> (u16, u16) {
        match self {
            Self::Small => (40, 32),
            Self::Medium => (64, 48),
            Self::Large => (88, 64),
        }
    }

    /// The rows of it, from its top, that stand out of a burrow.
    pub(super) fn out_of_burrow(self) -> u16 {
        match self {
            Self::Small => 24,
            Self::Medium => 36,
            Self::Large => 46,
        }
    }

    /// The row its breath folds away, under its face and over its feet.
    fn waist(self) -> u16 {
        match self {
            Self::Small => 28,
            Self::Medium => 40,
            Self::Large => 53,
        }
    }

    pub(super) fn shade(self) -> Bit {
        match self {
            Self::Small => Bit::ShadeSmall,
            Self::Medium => Bit::ShadeMedium,
            Self::Large => Bit::ShadeLarge,
        }
    }

    /// Its burrow behind it, and the rubble before it.
    pub(super) fn burrow(self) -> (Bit, Bit) {
        match self {
            Self::Small => (Bit::HoleSmall, Bit::RimSmall),
            Self::Medium => (Bit::HoleMedium, Bit::RimMedium),
            Self::Large => (Bit::HoleLarge, Bit::RimLarge),
        }
    }
}

/// How a monster holds itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, strum::IntoStaticStr, strum::VariantArray)]
#[strum(serialize_all = "snake_case")]
pub(super) enum Pose {
    /// It looks ahead.
    Rest,
    /// It looks to the viewer's left.
    Left,
    /// It looks to the viewer's right.
    Right,
    Blink,
    Roar,
    Hurt,
    Laugh,
}

/// Which picture of a monster to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Body {
    pub(super) growth: Growth,
    pub(super) pose: Pose,
    /// Breathed out: a row lower.
    pub(super) low: bool,
    /// Only [`Growth::out_of_burrow`] of it.
    pub(super) burrowed: bool,
    /// Pale from a blow.
    pub(super) lit: bool,
}

/// What a [`Body`] is drawn with: all but the eyes, and the eyes.
pub(super) type Drawn = (Arc<Frame>, Arc<Frame>);

/// Everything drawn beside a monster, by its name in `bits.txt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, strum::IntoStaticStr, strum::VariantArray)]
#[strum(serialize_all = "snake_case")]
pub(super) enum Bit {
    ShadeSmall,
    ShadeMedium,
    ShadeLarge,
    ShadeTomb,
    HoleSmall,
    HoleMedium,
    HoleLarge,
    RimSmall,
    RimMedium,
    RimLarge,
    SparkA,
    SparkB,
    SparkC,
    DustA,
    DustB,
    DustC,
    BoomA,
    BoomB,
    BoomC,
    BoomD,
    CoinA,
    CoinB,
    CoinC,
    ChipZone,
    ChipBody,
    ChipShell,
    Plus,
    ShakeWest,
    ShakeEast,
    Tomb,
}

/// One piece of a sheet: where it is laid, and its rows.
struct Laid {
    at: (usize, usize),
    rows: Vec<&'static str>,
}

/// `sheet`'s piece called `name`.
fn piece(sheet: &'static str, name: &str) -> Option<Laid> {
    let mut lines = sheet.lines();
    let at = lines.by_ref().find_map(|line| {
        let mut head = line.strip_prefix('@')?.split(' ');
        (head.next()? == name).then_some(())?;
        let mut number = || head.next()?.parse().ok();
        Some((number()?, number()?))
    })?;
    let rows = lines.take_while(|line| !line.starts_with('@')).collect();
    Some(Laid { at, rows })
}

thread_local! {
    // Bounded by their keys: every body and bit there is.
    static BODIES: RefCell<HashMap<Body, Drawn>> = RefCell::default();
    static BITS: RefCell<HashMap<(Bit, Rgb), Arc<Frame>>> = RefCell::default();
    static BARS: RefCell<Vec<(Bar, Arc<Frame>)>> = RefCell::default();
}

/// `body`'s art.
pub(super) fn body(body: Body) -> Drawn {
    BODIES.with_borrow_mut(|drawn| {
        let (all, eyes) = drawn.entry(body).or_insert_with(|| draw_body(body));
        (Arc::clone(all), Arc::clone(eyes))
    })
}

fn draw_body(body: Body) -> Drawn {
    let Body { growth, .. } = body;
    let (w, h) = growth.size();
    let (cols, rows) = (usize::from(w), usize::from(h));
    let mut keys = vec!['.'; cols * rows];
    for pose in [Pose::Rest, body.pose] {
        let Some(laid) = piece(growth.sheet(), pose.into()) else {
            continue;
        };
        for (y, row) in laid.rows.iter().enumerate() {
            for (x, key) in row.chars().enumerate().filter(|(_, k)| *k != AS_AT_REST) {
                if let Some(at) = keys.get_mut((laid.at.1 + y) * cols + laid.at.0 + x) {
                    *at = key;
                }
            }
        }
    }
    if body.low {
        let waist = usize::from(growth.waist());
        keys.copy_within(..waist * cols, cols);
        keys[..cols].fill('.');
    }
    let shown = if body.burrowed {
        growth.out_of_burrow()
    } else {
        h
    };
    keys.truncate(usize::from(shown) * cols);
    let ink = |key: char| {
        let hex = INKS.iter().find(|(k, _)| *k == key)?.1;
        let ink = Rgb::from_u32(hex);
        let lit = body.lit && hex != OUTLINE;
        Some(if lit {
            ink.mix(Rgb::from_u32(WHITE), LIT)
        } else {
            ink
        })
    };
    let of = |keep: &dyn Fn(char) -> bool| {
        let pixels = keys.iter().map(|&k| ink(k).filter(|_| keep(k))).collect();
        Arc::new(Frame::from_pixels(w, shown, pixels))
    };
    let shines = |key: char| EYE_KEYS.contains(&key);
    (of(&|key| !shines(key)), of(&shines))
}

/// `bit`'s art, in `zone`'s colour where it takes one.
pub(super) fn bit(bit: Bit, zone: Rgb) -> Arc<Frame> {
    BITS.with_borrow_mut(|drawn| {
        let art = drawn.entry((bit, zone)).or_insert_with(|| {
            let rows = piece(include_str!("bits.txt"), bit.into()).map_or(Vec::new(), |l| l.rows);
            let mut inks = INKS.to_vec();
            inks.extend(ZONE_INKS.map(|(key, level)| {
                let Rgb { r, g, b } = zone.ramp(level);
                (key, u32::from_be_bytes([0, r, g, b]))
            }));
            super::super::art(&rows, &inks)
        });
        Arc::clone(art)
    })
}

/// The boss bar over a monster: whose it is, and how it stands.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Bar {
    title: String,
    tries: u32,
    /// Columns of health left, then those the last blow took.
    health: u16,
    lost: u16,
    plate: Rgb,
    text: Rgb,
}

/// The cells of the large face a bar's title takes at most.
const TITLE_CELLS: u16 = 12;
/// The most tries a bar counts.
const TRIES_SHOWN: u32 = 99;
/// A large glyph's cell.
const CELL_W: u16 = crate::badge::LARGE_ZOOM * ADVANCE;
/// The bar's plate, in art pixels.
pub(super) const BAR_SIZE: (u16, u16) = (TITLE_CELLS * CELL_W + 2 * BAR_PAD, 32);
/// From the plate's edge to its text: its outline, its ring and a gap.
const BAR_PAD: u16 = 4;
/// The top rows of the title's line and of the count's.
const LINE_TOPS: (u16, u16) = (1, 15);
/// The health's trough inside its frame: its top row and its size.
const TROUGH: (u16, (u16, u16)) = (20, (66, 6));
/// How many bars are kept drawn: two monsters', through a blow.
const BARS_KEPT: usize = 16;

/// A trough's rows: a light, a body and a shade.
const HEALTH_INKS: [u32; 3] = [0xff_8a7a, 0xe8_3a48, 0x9a_1c3c];
const LOST_INK: u32 = 0xff_f06a;
const EMPTY_INK: u32 = 0x3a_2038;
const FRAME_INK: u32 = 0xff_f6dc;
const RING_INK: u32 = 0xc8_78e6;
const COUNT_INK: u32 = 0xff_9a2e;

impl Bar {
    /// The bar of the bug `title`, `health` and `lost` in thousandths.
    pub(super) fn new(title: &str, tries: u32, (health, lost): (u16, u16), theme: &Theme) -> Self {
        let columns = |share: u16| {
            let full = u32::from(super::FULL_HEALTH);
            u16::try_from(u32::from(share) * u32::from(TROUGH.1.0) / full).unwrap_or(0)
        };
        let left = columns(health);
        Self {
            title: fitted(title),
            tries: tries.min(TRIES_SHOWN),
            health: left,
            lost: columns(health.saturating_add(lost)).saturating_sub(left),
            plate: crate::badge::badge_plate_colour(theme),
            text: theme.ui.tooltip_text,
        }
    }

    /// It drawn, the last few kept.
    pub(super) fn art(self) -> Arc<Frame> {
        BARS.with_borrow_mut(|kept| {
            if let Some((_, art)) = kept.iter().find(|(bar, _)| *bar == self) {
                return Arc::clone(art);
            }
            let art = Arc::new(self.draw());
            if kept.len() == BARS_KEPT {
                kept.remove(0);
            }
            kept.push((self, Arc::clone(&art)));
            art
        })
    }

    fn draw(&self) -> Frame {
        let (w, h) = BAR_SIZE;
        let mut canvas = Canvas {
            size: BAR_SIZE,
            pixels: vec![None; usize::from(w) * usize::from(h)],
        };
        // Its corners cut, as the office's art rounds them.
        canvas.fill((1, 0), (w - 2, h), Rgb::from_u32(OUTLINE));
        canvas.fill((0, 1), (w, h - 2), Rgb::from_u32(OUTLINE));
        canvas.fill((1, 1), (w - 2, h - 2), Rgb::from_u32(RING_INK));
        canvas.fill((2, 2), (w - 4, h - 4), self.plate);
        canvas.text((BAR_PAD, LINE_TOPS.0), &self.title, self.text);

        let (y, (tw, th)) = TROUGH;
        let x = BAR_PAD + 1;
        canvas.fill((x - 1, y - 1), (tw + 2, th + 2), Rgb::from_u32(FRAME_INK));
        canvas.fill((x, y), (tw, th), Rgb::from_u32(EMPTY_INK));
        for (tone, dy) in HEALTH_INKS.into_iter().zip((0..th).step_by(2)) {
            canvas.fill((x, y + dy), (self.health, 2), Rgb::from_u32(tone));
        }
        canvas.fill(
            (x + self.health, y),
            (self.lost, th),
            Rgb::from_u32(LOST_INK),
        );

        let count = format!("x{}", self.tries);
        let count_w = crate::display::text::cells(&count) * CELL_W;
        let at = (w - BAR_PAD - count_w, LINE_TOPS.1);
        canvas.text(at, &count, Rgb::from_u32(COUNT_INK));
        Frame::from_pixels(w, h, canvas.pixels)
    }
}

/// `title` in [`TITLE_CELLS`]: whole words, where it has them.
fn fitted(title: &str) -> String {
    let title = crate::display::text::one_line(title);
    let plate = crate::nameplate::Nameplate::bare(&title);
    let cut = plate.fit(TITLE_CELLS);
    let ends_a_word = title[cut.len()..].starts_with(' ') || cut.len() == title.len();
    let whole = match cut.rsplit_once(' ') {
        Some((words, _)) if !ends_a_word => words,
        _ => &cut,
    };
    whole.trim_end().to_owned()
}

struct Canvas {
    size: (u16, u16),
    pixels: Vec<Option<Rgb>>,
}

impl Canvas {
    fn fill(&mut self, (x, y): (u16, u16), (w, h): (u16, u16), ink: Rgb) {
        let cols = usize::from(self.size.0);
        for row in (self.pixels.chunks_exact_mut(cols))
            .skip(usize::from(y))
            .take(usize::from(h))
        {
            for px in row.iter_mut().skip(usize::from(x)).take(usize::from(w)) {
                *px = Some(ink);
            }
        }
    }

    /// `text` in the large face, a glyph it lacks in the small one doubled.
    fn text(&mut self, (mut x, y): (u16, u16), text: &str, ink: Rgb) {
        for (cluster, cells) in clusters(text) {
            if let Some(rows) = large_glyph(cluster) {
                self.rows((x, y), (&rows, 1), ink);
            } else if let Some(rows) = cluster.chars().next().and_then(glyph) {
                self.rows((x, y), (&rows, crate::badge::LARGE_ZOOM), ink);
            }
            x += cells * CELL_W;
        }
    }

    fn rows(&mut self, (x, y): (u16, u16), (rows, side): (&[u8], u16), ink: Rgb) {
        for (dy, bits) in (0u16..).zip(rows) {
            for dx in (0..u8::BITS as u16).filter(|dx| bits & (LEFTMOST_PIXEL >> dx) != 0) {
                self.fill((x + dx * side, y + dy * side), (side, side), ink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use strum::VariantArray;

    /// A misnamed or misdrawn piece would show as nothing.
    #[test]
    fn every_piece_is_on_its_sheet_at_its_size() {
        for growth in [Growth::Small, Growth::Medium, Growth::Large] {
            for &pose in Pose::VARIANTS {
                assert!(piece(growth.sheet(), pose.into()).is_some(), "{pose:?}");
            }
            let (_, h) = growth.size();
            let rest = piece(growth.sheet(), Pose::Rest.into()).expect("found above");
            assert_eq!(rest.rows.len(), usize::from(h), "{growth:?}");
        }
        for &b in Bit::VARIANTS {
            let art = bit(b, crate::display::zone_hue(0));
            assert!(art.as_slice().iter().any(Option::is_some), "{b:?}");
        }
    }

    #[test]
    fn a_long_title_is_cut_to_whole_words_where_it_has_them() {
        assert_eq!(fitted("parse lossy wire"), "parse lossy");
        assert_eq!(fitted("WalksAMinuteOverAPole timed out"), "WalksAMinute");
        assert_eq!(fitted("twelve chars and more"), "twelve chars");
    }
}
