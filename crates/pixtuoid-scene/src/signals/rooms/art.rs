//! The art of server racks, trophies and grown offices, each piece drawn once
//! and shared by every frame.

use std::sync::{Arc, LazyLock};

use pixtuoid_core::signals::{RunKind, WinKind};
use pixtuoid_core::state::ZONE_HUES;

use super::{ARCADE_FOOT_W, CABINET, Rack, SHELF_H, SHELF_PLACES};
use crate::display::zone_hue;
use crate::signals::{DENSITY, art};
use crate::sprite::{Frame, Pixel, Rgb};

/// The line round everything.
const LINE: u32 = 0x001a_1a2e;

/// Every piece but the rack units.
pub(super) struct Art {
    pub(super) cabinet: Arc<Frame>,
    /// By places, one first.
    pub(super) shelves: Vec<Arc<Frame>>,
    cup: Arc<Frame>,
    medal: Arc<Frame>,
    ribbon: Arc<Frame>,
    /// Large, then small.
    pub(super) sparkles: [Arc<Frame>; 2],
    pub(super) small_plant: Arc<Frame>,
    pub(super) big_plant: Arc<Frame>,
    pub(super) coffee: Arc<Frame>,
    pub(super) books: Arc<Frame>,
    pub(super) lights: Arc<Frame>,
    /// By [`Zone::hue`](pixtuoid_core::state::Zone::hue), as are the strips.
    pub(super) neons: Vec<Arc<Frame>>,
    pub(super) strips: Vec<Arc<Frame>>,
    pub(super) arcade: Arc<Frame>,
    /// What its screen and marquee show, one after the other.
    pub(super) games: [Arc<Frame>; 2],
}

pub(super) static ART: LazyLock<Art> = LazyLock::new(|| Art {
    cabinet: cabinet(),
    shelves: (1..=SHELF_PLACES).map(shelf).collect(),
    cup: art(CUP, INKS),
    medal: art(MEDAL, INKS),
    ribbon: art(RIBBON, INKS),
    sparkles: [art(BIG_SPARKLE, INKS), art(SMALL_SPARKLE, INKS)],
    small_plant: art(SMALL_PLANT, INKS),
    big_plant: art(BIG_PLANT, INKS),
    coffee: art(COFFEE, INKS),
    books: art(BOOKS, INKS),
    lights: lights(),
    neons: (0..ZONE_HUES).map(neon).collect(),
    strips: (0..ZONE_HUES).map(strip).collect(),
    arcade: arcade(),
    games: [game(0), game(1)],
});

/// What `kind` of win stands on the trophy shelf: a gold cup, a silver medal or
/// a small framed ribbon.
pub(crate) fn trophy(kind: WinKind) -> Arc<Frame> {
    Arc::clone(match kind {
        WinKind::Release => &ART.cup,
        WinKind::Merge => &ART.medal,
        WinKind::Push => &ART.ribbon,
    })
}

/// A canvas to draw plain shapes on.
struct Canvas {
    w: u16,
    h: u16,
    px: Vec<Pixel>,
}

impl Canvas {
    fn new(w: u16, h: u16) -> Self {
        Self {
            w,
            h,
            px: vec![None; usize::from(w) * usize::from(h)],
        }
    }

    /// Fill `w`x`h` from `(x, y)`, what lies outside left out.
    fn fill(&mut self, (x, y): (u16, u16), (w, h): (u16, u16), ink: impl Into<Ink>) -> &mut Self {
        let ink = Some(ink.into().0);
        for row in y..(y + h).min(self.h) {
            for col in x..(x + w).min(self.w) {
                self.px[usize::from(row) * usize::from(self.w) + usize::from(col)] = ink;
            }
        }
        self
    }

    /// Lay `rows` from `(x, y)`: each `#` in `ink`.
    fn stencil(&mut self, rows: &[&str], (x, y): (u16, u16), ink: impl Into<Ink>) -> &mut Self {
        let ink = ink.into().0;
        for (dy, row) in (0..).zip(rows) {
            for (dx, _) in (0..).zip(row.chars()).filter(|&(_, c)| c == '#') {
                self.fill((x + dx, y + dy), (1, 1), ink);
            }
        }
        self
    }

    fn done(&mut self) -> Arc<Frame> {
        Arc::new(Frame::from_pixels(
            self.w,
            self.h,
            std::mem::take(&mut self.px),
        ))
    }
}

struct Ink(Rgb);

impl From<u32> for Ink {
    fn from(hex: u32) -> Self {
        Self(Rgb::from_u32(hex))
    }
}

impl From<Rgb> for Ink {
    fn from(rgb: Rgb) -> Self {
        Self(rgb)
    }
}

// ---- server racks

/// How many steps a running unit's bar fills in, one an art pixel.
pub(crate) const FILL_MAX: u8 = 12;
/// How many looks a rack unit goes through, a running one's lights changing
/// place and a failed one's burning half of them.
pub(super) const RACK_PHASES: u64 = 4;
/// A rack unit's size.
const UNIT: (u16, u16) = (26, 12);

/// Where rack unit `nth` from the top sits in its cabinet.
pub(super) const fn bay(nth: u16) -> (i32, i32) {
    const FIRST: i32 = 5;
    (3, FIRST + (nth as i32) * (UNIT.1 as i32 + 1))
}

/// Every rack unit's looks, by [`index`].
static RACKS: LazyLock<Vec<Arc<Frame>>> = LazyLock::new(|| {
    let runs = [RunKind::Build, RunKind::Test]
        .into_iter()
        .flat_map(|kind| (0..=FILL_MAX).map(move |fill| Rack::Running { kind, fill }));
    [Rack::Idle, Rack::Passed, Rack::Failed]
        .into_iter()
        .chain(runs)
        .flat_map(|state| (0..RACK_PHASES).map(move |phase| draw_rack(state, phase)))
        .collect()
});

/// `state`'s place in [`RACKS`], in states.
fn index(state: Rack) -> usize {
    match state {
        Rack::Idle => 0,
        Rack::Passed => 1,
        Rack::Failed => 2,
        Rack::Running { kind, fill } => {
            let kinds = match kind {
                RunKind::Build => 0,
                RunKind::Test => usize::from(FILL_MAX) + 1,
            };
            3 + kinds + usize::from(fill.min(FILL_MAX))
        }
    }
}

/// One rack unit as it shows `state`, in look `phase` of an endless loop.
pub(crate) fn rack(state: Rack, phase: u64) -> Arc<Frame> {
    let looks = RACK_PHASES as usize;
    let look = (phase % RACK_PHASES) as usize;
    Arc::clone(&RACKS[index(state) * looks + look])
}

const CHECK: &[&str] = &[
    "........##",
    ".......##.",
    "##....##..",
    ".##..##...",
    "..####....",
    "...##.....",
];
const CROSS: &[&str] = &[
    "##....##", ".##..##.", "..####..", "..####..", ".##..##.", "##....##",
];

/// One unit's inks: its face, its two lights, and its bar or sign.
struct UnitInks {
    face: u32,
    lights: [u32; 2],
    sign: u32,
}

fn draw_rack(state: Rack, phase: u64) -> Arc<Frame> {
    const DARK: u32 = 0x0010_1220;
    const FACE: u32 = 0x002c_3048;
    const OFF: u32 = 0x0045_4b68;
    const STANDBY: u32 = 0x00b0_7a30;
    let swapped = !phase.is_multiple_of(2);
    let lit = phase < RACK_PHASES / 2;
    let turned = |[a, b]: [u32; 2]| if swapped { [b, a] } else { [a, b] };
    let inks = match state {
        Rack::Idle => UnitInks {
            face: FACE,
            lights: [STANDBY, DARK],
            sign: DARK,
        },
        Rack::Running {
            kind: RunKind::Build,
            ..
        } => UnitInks {
            face: 0x0017_4250,
            lights: turned([0x0040_ffe0, 0x001c_7890]),
            sign: 0x0030_e0d0,
        },
        Rack::Running {
            kind: RunKind::Test,
            ..
        } => UnitInks {
            face: 0x003c_2c66,
            lights: turned([0x00ff_ffff, 0x0078_50d8]),
            sign: 0x00c0_a0ff,
        },
        Rack::Passed => UnitInks {
            face: 0x0018_6038,
            lights: [0x0058_f080; 2],
            sign: 0x0078_ff98,
        },
        Rack::Failed if lit => UnitInks {
            face: 0x0098_1c2c,
            lights: [0x00ff_5a50; 2],
            sign: 0x00ff_e0d0,
        },
        Rack::Failed => UnitInks {
            face: 0x0042_1828,
            lights: [0x0070_2430; 2],
            sign: 0x00c0_4048,
        },
    };
    let (w, h) = UNIT;
    let mut c = Canvas::new(w, h);
    c.fill((0, 0), (w, h), LINE)
        .fill((1, 1), (w - 2, h - 2), inks.face)
        .fill((1, 1), (w - 2, 1), Rgb::from_u32(inks.face).ramp(1));
    let light = if state == Rack::Idle { (2, 2) } else { (3, 6) };
    let bar = u16::from(FILL_MAX);
    for (x, ink) in [3, 7].into_iter().zip(inks.lights) {
        c.fill((x, 3), light, ink);
    }
    match state {
        Rack::Idle => {
            for y in [4, 7] {
                c.fill((11, y), (bar, 1), OFF);
            }
        }
        Rack::Running { fill, .. } => {
            c.fill((11, 3), (bar + 1, 6), DARK)
                .fill((11, 3), (u16::from(fill) + 1, 6), inks.sign);
        }
        Rack::Passed => {
            c.stencil(CHECK, (13, 3), inks.sign);
        }
        Rack::Failed => {
            c.stencil(CROSS, (14, 3), inks.sign);
        }
    }
    c.done()
}

fn cabinet() -> Arc<Frame> {
    let (w, h) = (CABINET.0 * DENSITY, CABINET.1 * DENSITY);
    Canvas::new(w, h)
        .fill((1, 0), (w - 2, h), LINE)
        .fill((0, 1), (w, h - 2), LINE)
        .fill((1, 1), (w - 2, h - 2), 0x0030_344c)
        .fill((1, 1), (w - 2, 3), 0x006a_7196)
        .fill((1, 3), (w - 2, 1), 0x004a_5072)
        .fill((w - 3, 4), (2, h - 6), 0x0022_2538)
        .fill((1, h - 2), (w - 2, 1), 0x0022_2538)
        .done()
}

// ---- trophies

/// A trophy's place on the shelf, as wide as it is high.
pub(super) const SLOT: u16 = 20;
/// How far the shelf's ends reach past its places, and the board's depth.
const SIDE: u16 = 2;
const BOARD: u16 = 4;
const _: () = assert!(SLOT + BOARD == SHELF_H * DENSITY);

/// The width of a shelf of `places`, whole units.
pub(super) const fn shelf_width(places: u16) -> u16 {
    places * SLOT + 2 * SIDE
}

/// The left of the shelf's `nth` place, and the row past a trophy's foot there.
pub(super) fn place(nth: u16) -> (i32, i32) {
    (i32::from(SIDE + nth * SLOT), i32::from(SLOT))
}

fn shelf(places: u16) -> Arc<Frame> {
    const WOOD: u32 = 0x00a0_5e30;
    const WOOD_LIT: u32 = 0x00d8_9050;
    let w = shelf_width(places);
    Canvas::new(w, SLOT + BOARD)
        .fill((0, SLOT), (w, BOARD), LINE)
        .fill((1, SLOT), (w - 2, 1), WOOD_LIT)
        .fill((1, SLOT + 1), (w - 2, BOARD - 2), WOOD)
        .done()
}

// ---- offices that grow

/// How far apart two bulbs hang on a string, and how many a piece of it holds.
const BULB_PITCH: u16 = 10;
const BULBS: [u32; 4] = [0x00ff_d860, 0x00ff_7a6a, 0x0070_e0a0, 0x0078_b8ff];

fn lights() -> Arc<Frame> {
    let w = BULB_PITCH * BULBS.len() as u16;
    let mut c = Canvas::new(w, 5);
    c.fill((0, 0), (w, 1), 0x0024_3a34);
    for (i, bulb) in (0..).zip(BULBS) {
        let x = i * BULB_PITCH + 3;
        c.fill((x, 1), (4, 3), bulb)
            .fill((x + 1, 1), (2, 4), bulb)
            .fill((x + 1, 1), (1, 1), 0x00ff_ffff);
    }
    c.done()
}

fn neon(hue: usize) -> Arc<Frame> {
    const TILE: u16 = 14;
    const GLOW: f32 = 0.7;
    const CORE: f32 = 0.35;
    let ink = zone_hue(hue);
    let back = Rgb::from_u32(0x000e_0e1c);
    let mut c = Canvas::new(TILE, TILE);
    c.fill((0, 0), (TILE, TILE), LINE)
        .fill((1, 1), (TILE - 2, TILE - 2), ink.mix(back, GLOW));
    if let Some(emblem) = EMBLEMS.get(hue) {
        c.stencil(emblem, (3, 3), ink.mix(Rgb::from_u32(0x00ff_ffff), CORE));
    }
    c.done()
}

/// The light under a desk's edge, a desk's front wide.
fn strip(hue: usize) -> Arc<Frame> {
    let w = crate::layout::desk_furniture_def().visual.w * DENSITY - 2;
    let ink = zone_hue(hue);
    Canvas::new(w, 2)
        .fill((0, 0), (w, 1), ink.mix(Rgb::from_u32(0x00ff_ffff), 0.45))
        .fill((0, 1), (w, 1), ink)
        .done()
}

/// The arcade cabinet's size, on a foot a unit narrower on each side.
const ARCADE: (u16, u16) = ((ARCADE_FOOT_W + 2) * DENSITY, 12 * DENSITY);
/// Where its marquee and screen glow on it, and their size.
pub(super) const GAME_AT: (i32, i32) = (4, 3);
const GAME: (u16, u16) = (24, 24);

fn arcade() -> Arc<Frame> {
    const SIDE: u32 = 0x007a_2f8f;
    const SIDE_LIT: u32 = 0x00b0_55c4;
    const SIDE_DARK: u32 = 0x004c_1c60;
    let (w, h) = ARCADE;
    Canvas::new(w, h)
        // The head and the deck stand out over the body.
        .fill((0, 0), (w, 29), LINE)
        .fill((1, 1), (w - 2, 27), SIDE)
        .fill((1, 1), (2, 27), SIDE_LIT)
        .fill((w - 3, 1), (2, 27), SIDE_DARK)
        .fill((0, 28), (w, 8), LINE)
        .fill((1, 29), (w - 2, 6), 0x0034_3850)
        .fill((1, 29), (w - 2, 1), 0x0060_6688)
        // A stick and three buttons.
        .fill((6, 28), (2, 5), 0x00c8_ccd8)
        .fill((5, 26), (4, 3), 0x00ff_4a4a)
        .fill((14, 31), (3, 3), 0x00ff_d860)
        .fill((19, 31), (3, 3), 0x0070_e0a0)
        .fill((24, 31), (3, 3), 0x0078_b8ff)
        .fill((3, 36), (w - 6, h - 36), LINE)
        .fill((4, 36), (w - 8, h - 38), SIDE_DARK)
        .fill((4, 36), (2, h - 38), SIDE)
        // The coin door.
        .fill((12, 38), (8, 6), LINE)
        .fill((13, 39), (6, 4), 0x0048_4c64)
        .fill((15, 40), (2, 2), 0x00ff_a030)
        .done()
}

const INVADER: [&[&str]; 2] = [
    &[
        ".#.....#.",
        "..#...#..",
        ".#######.",
        "##.###.##",
        "#########",
        "#.#####.#",
        "#.#...#.#",
        "...#.#...",
    ],
    &[
        ".#.....#.",
        "#.#...#.#",
        "#.#####.#",
        "##.###.##",
        "#########",
        ".#######.",
        "..#...#..",
        ".#.....#.",
    ],
];

fn game(step: usize) -> Arc<Frame> {
    let (w, h) = GAME;
    let x = 5 + 4 * step as u16;
    Canvas::new(w, h)
        // The marquee, a gap of the cabinet's own, then the screen.
        .fill((0, 0), (w, 5), 0x00ff_c040)
        .fill((2, 2), (w - 4, 1), 0x00ff_f4c0)
        .fill((0, 5), (w, 2), LINE)
        .fill((0, 7), (w, h - 7), 0x0010_1838)
        .stencil(INVADER[step], (x, 9), 0x0060_ffa0)
        .fill((x + 3, 20), (3, 2), 0x00ff_ffff)
        .done()
}

/// The inks of the drawn pieces.
const INKS: &[(char, u32)] = &[
    ('k', LINE),
    // Gold.
    ('Y', 0x00ff_f0a0),
    ('y', 0x00ff_c838),
    ('g', 0x00c0_8020),
    // A cup's foot.
    ('B', 0x00a0_5c38),
    ('e', 0x0060_3420),
    // A ribbon's blue half.
    ('b', 0x0048_78d8),
    // Silver.
    ('S', 0x00ff_ffff),
    ('s', 0x00c4_ccdc),
    ('d', 0x0080_88a0),
    ('n', 0x0068_7090),
    // Leaves and pots.
    ('L', 0x0070_d070),
    ('l', 0x002e_8c50),
    ('O', 0x00e0_7a48),
    ('o', 0x00a8_4c30),
    // Reds and paper.
    ('r', 0x00d8_3c48),
    ('R', 0x00a0_2438),
    ('w', 0x00f4_e8c8),
    ('W', 0x00b0_8850),
    ('p', 0x00f8_f4e4),
    ('a', 0x0060_e0ff),
];

/// A gold cup on its foot.
const CUP: &[&str] = &[
    "..kkkkkkkkkkkkkk..",
    "..kYYyyyyyyyyggk..",
    "kkkYYyyyyyyyyggkkk",
    "kyykYYyyyyyyggkggk",
    "kykkYYyyyyyyggkkgk",
    "kykkYYyyyyyyggkkgk",
    "kyykYYyyyyyyggkggk",
    ".kykkYYyyyyggkkgk.",
    "..kkkkYyyyygkkkk..",
    ".....kYyyyygk.....",
    "......kYyygk......",
    ".......kYgk.......",
    "......kYyygk......",
    ".....kYyyyygk.....",
    "....kkkkkkkkkk....",
    "....keBBBBBeek....",
    "....keBBBBBeek....",
    "....kkkkkkkkkk....",
];

/// A silver medal with a star, on its ribbon.
const MEDAL: &[&str] = &[
    ".krrrk..kbbbk.",
    "..krrrkkbbbk..",
    "...krrrbbbk...",
    "....krrbbk....",
    "....kkkkkk....",
    "...kSSsssdk...",
    "..kSSssssddk..",
    ".kSSssnsssddk.",
    ".kSssnnnssddk.",
    ".kSsnnnnnsddk.",
    ".kSssnnnssddk.",
    ".kSssnsnssddk.",
    "..kSssssdddk..",
    "...kkddddkk...",
    ".....kkkk.....",
];

/// A rosette in a small frame.
const RIBBON: &[&str] = &[
    "kkkkkkkkkkkkkk",
    "kwwwwwwwwwwwwk",
    "kwppppppppppWk",
    "kwpppRRRRpppWk",
    "kwppRrrrrRppWk",
    "kwppRryyrRppWk",
    "kwppRryyrRppWk",
    "kwppRrrrrRppWk",
    "kwpppRRRRpppWk",
    "kwppprRRrpppWk",
    "kwppprpprpppWk",
    "kwppppppppppWk",
    "kWWWWWWWWWWWWk",
    "kkkkkkkkkkkkkk",
];

/// A glint, and a fainter one.
const BIG_SPARKLE: &[&str] = &[
    "...w...", "...w...", "..www..", "wwwwwww", "..www..", "...w...", "...w...",
];
/// As [`BIG_SPARKLE`].
const SMALL_SPARKLE: &[&str] = &["..y..", "..y..", "yywyy", "..y..", "..y.."];

/// A seedling.
const SMALL_PLANT: &[&str] = &[
    "...kk...", "..kLlkk.", "kkkLlkLk", "kLlklLlk", "kLLllLlk", ".klLLlk.", "kkkkkkkk", "kOOOoook",
    "kkOOOokk", ".kOOook.", ".kkkkkk.",
];

/// What it grows into.
const BIG_PLANT: &[&str] = &[
    "....kkk.....",
    "...kLLlk.kk.",
    ".kkkLllkkLlk",
    "kLlkkLlkLLlk",
    "kLLlkLlkLllk",
    ".kLLlLlLLlk.",
    "..kkLLlLlkk.",
    ".kkklLlLkLlk",
    "kLLlkLlkLLlk",
    "klLLLlLLLlk.",
    ".kklLLlLlk..",
    "...kkllkk...",
    "..kkkkkkkk..",
    "..kOOOoook..",
    "..kkOOOokk..",
    "...kOOook...",
    "...kOOook...",
    "...kkkkkk...",
];

/// A coffee machine, a cup under its spout.
const COFFEE: &[&str] = &[
    ".kkkkkk.", "kSSssssk", "kSrsaask", "kssssssk", "kddddddk", "kdkwwkdk", "kdkwwwdk", "kdkwwkdk",
    "kSSssssk", "kkkkkkkk",
];

/// Three books, upright.
const BOOKS: &[&str] = &[
    "kkk.....", "krkkkk..", "krkbbkkk", "krkbbkyk", "kwkbbkyk", "krkwwkyk", "krkbbkwk", "krkbbkyk",
    "krkbbkyk", "kkkkkkkk",
];

/// Each zone colour's emblem: a star, a bolt, a heart, a rocket, a crown, a
/// moon, a gem and a flame.
const EMBLEMS: [&[&str]; ZONE_HUES] = [
    &[
        "....#....",
        "....#....",
        "...###...",
        "#########",
        ".#######.",
        "..#####..",
        "..#####..",
        ".##...##.",
        ".#.....#.",
    ],
    &[
        "....###..",
        "...###...",
        "..###....",
        ".######..",
        "...###...",
        "..###....",
        "..##.....",
        ".##......",
        ".#.......",
    ],
    &[
        ".........",
        ".##...##.",
        "####.####",
        "#########",
        "#########",
        ".#######.",
        "..#####..",
        "...###...",
        "....#....",
    ],
    &[
        "....#....",
        "...###...",
        "...#.#...",
        "...###...",
        "..#####..",
        ".#######.",
        ".#.###.#.",
        "....#....",
        "...#.#...",
    ],
    &[
        ".........",
        "#...#...#",
        "##.###.##",
        "#########",
        "#########",
        ".#######.",
        ".........",
        ".#######.",
        ".........",
    ],
    &[
        "...###...",
        "..###....",
        ".###.....",
        ".###.....",
        ".###.....",
        ".####...#",
        "..#######",
        "...#####.",
        ".........",
    ],
    &[
        ".........",
        ".#######.",
        "##.#.#.##",
        "#########",
        ".#######.",
        "..#####..",
        "...###...",
        "....#....",
        ".........",
    ],
    &[
        "....#....",
        "...##....",
        "...###.#.",
        ".#.####..",
        ".#######.",
        ".#######.",
        ".###.###.",
        "..#...#..",
        "...###...",
    ],
];
