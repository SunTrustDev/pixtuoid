//! The building's walls, kept and drawn again only when they change.

use super::ink::{LINE, LINE_H, Rect, boxed, fill, greyed, ring, stamp, text_w, trimmed, write};
use super::plan::{BAND_H, BASEMENT_H, PILLAR_W, Plan, Room, SHAFT_W, SLAB_H, Stature, Storey};
use super::sky::DENSITY;
use crate::atmosphere::SkyTones;
use crate::pack::{OfficeArt, Piece, densest_frame};
use crate::render_scale::RenderScale;
use crate::sprite::{Rgb, RgbBuffer};
use crate::theme::Theme;

/// Where the shell lets the sky through: no colour it draws in.
const CLEAR: Rgb = Rgb { r: 1, g: 254, b: 2 };

/// How far a room's wall goes from the office's own to its zone's colour.
const WALL_HUE: f32 = 0.42;
/// How far its band does, from the plate a name sits on.
const BAND_HUE: f32 = 0.3;
/// How far its name goes from its zone's colour to white.
const NAME_LIFT: f32 = 0.45;
/// How far an open floor's wall loses its colour, beside the rooms'.
const HALL_GREY: f32 = 0.2;
/// The rows of a room's skirting.
const SKIRT_H: i32 = 2;
/// The least columns of an open floor furnished.
const HALL_MIN_W: i32 = 44;
/// The columns a window of it takes, its frame included, and those between
/// two, where a plant stands.
const PANE: (i32, i32) = (28, 26);
const SHAFT_BACK: Rgb = Rgb::from_u32(0x1b_1e2c);
const CABLE: Rgb = Rgb::from_u32(0x4c_5268);
const EARTH: Rgb = Rgb::from_u32(0x4a_3a30);
const KERB: Rgb = Rgb::from_u32(0x8c_8c98);
const CELLAR: Rgb = Rgb::from_u32(0x2a_3042);
const CELLAR_FLOOR: Rgb = Rgb::from_u32(0x3c_4458);

/// The colours the hour gives the outside of the building.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Outer {
    wall: Rgb,
    slab: Rgb,
    earth: Rgb,
    kerb: Rgb,
}

impl Outer {
    fn of(tones: &SkyTones, theme: &Theme) -> Self {
        let lit = |c: Rgb| {
            (tones.object_wash.iter()).fold(c, |c, &(tint, strength)| c.mix(tint, strength))
        };
        Self {
            wall: lit(theme.office.room_wall_trim_light),
            slab: lit(theme.office.room_wall_trim_light.ramp(2)),
            earth: lit(EARTH),
            kerb: lit(KERB),
        }
    }
}

/// The building's walls as last drawn, clear where the sky shows.
#[derive(Debug, Default)]
pub(super) struct Shell {
    drawn: Option<(Plan, Outer, &'static str, RgbBuffer)>,
}

impl Shell {
    /// Bring it to `plan` under `tones`: whether any of it changed.
    pub(super) fn update(
        &mut self,
        plan: &Plan,
        tones: &SkyTones,
        (pack, theme): (&OfficeArt, &Theme),
    ) -> bool {
        let outer = Outer::of(tones, theme);
        if (self.drawn.as_ref())
            .is_some_and(|(was, under, of, _)| was == plan && *under == outer && *of == theme.name)
        {
            return false;
        }
        let size = |v: i32| u16::try_from(v).unwrap_or(0);
        let mut buf = RgbBuffer::filled(size(plan.size.0), size(plan.size.1), CLEAR);
        paint(&mut buf, plan, outer, (pack, theme));
        self.drawn = Some((plan.clone(), outer, theme.name, buf));
        true
    }

    /// It over `sky`, onto `to`.
    pub(super) fn over(&self, sky: &RgbBuffer, to: &mut RgbBuffer) {
        let Some((.., shell)) = &self.drawn else {
            return;
        };
        let pixels = sky.as_slice().iter().zip(shell.as_slice());
        for (to, (&sky, &wall)) in to.as_mut_slice().iter_mut().zip(pixels) {
            *to = if wall == CLEAR { sky } else { wall };
        }
    }

    /// Whether the sky shows at `(x, y)`.
    pub(super) fn open_at(&self, x: u16, y: u16) -> bool {
        (self.drawn.as_ref()).is_some_and(|(.., shell)| {
            x < shell.width() && y < shell.height() && shell.get(x, y) == CLEAR
        })
    }
}

fn paint(buf: &mut RgbBuffer, plan: &Plan, outer: Outer, art: (&OfficeArt, &Theme)) {
    let tower = plan.tower;
    let street = plan.street();
    let ground = Rect::new(0, street, plan.size.0, plan.size.1 - street);
    fill(buf, ground, outer.earth);
    fill(
        buf,
        Rect {
            h: SLAB_H,
            ..ground
        },
        outer.kerb,
    );
    fill(
        buf,
        Rect {
            y: street + SLAB_H,
            h: 1,
            ..ground
        },
        LINE,
    );
    let cellar = Rect::new(tower.x, street, tower.w, BASEMENT_H);
    boxed(buf, cellar, outer.wall);
    let room = Rect::new(
        cellar.x + SLAB_H,
        cellar.y + SLAB_H,
        cellar.w - 2 * SLAB_H,
        cellar.h - 2 * SLAB_H,
    );
    boxed(buf, room, CELLAR);
    let floor = Rect {
        y: room.bottom() - SLAB_H,
        h: SLAB_H,
        ..room
    };
    fill(buf, floor, CELLAR_FLOOR);

    boxed(
        buf,
        Rect {
            h: tower.h + 1,
            ..tower
        },
        outer.wall,
    );
    for storey in &plan.storeys {
        storey_walls(buf, plan, storey, outer, art);
    }
    // The roof's edge, a little wider than the walls under it.
    let eaves = Rect::new(tower.x - 3, tower.y - SLAB_H, tower.w + 6, SLAB_H + 1);
    boxed(buf, eaves, outer.slab);
}

fn storey_walls(
    buf: &mut RgbBuffer,
    plan: &Plan,
    storey: &Storey,
    outer: Outer,
    (pack, theme): (&OfficeArt, &Theme),
) {
    let at = storey.at;
    let inside = Rect::new(
        at.x + PILLAR_W,
        at.y,
        at.w - PILLAR_W - SHAFT_W,
        at.h - SLAB_H,
    );
    let hall_x = storey.rooms.last().map_or(inside.x, |room| room.at.right());
    let hall = Rect {
        x: hall_x,
        w: inside.right() - hall_x,
        ..inside
    };
    open_floor(buf, hall, plan.fit.stature, (pack, theme));
    for room in &storey.rooms {
        room_walls(buf, room, plan.fit.name_over, theme);
    }

    let shaft = Rect::new(at.right() - SHAFT_W, at.y, SHAFT_W - SLAB_H, at.h);
    fill(buf, shaft, SHAFT_BACK);
    fill(buf, Rect { w: 1, ..shaft }, LINE);
    fill(
        buf,
        Rect {
            x: shaft.right() - 1,
            w: 1,
            ..shaft
        },
        LINE,
    );
    for cable in [shaft.w / 3, shaft.w * 2 / 3] {
        fill(
            buf,
            Rect {
                x: shaft.x + cable,
                w: 1,
                ..shaft
            },
            CABLE,
        );
    }

    let slab = Rect {
        y: inside.bottom(),
        h: SLAB_H,
        w: at.w - SHAFT_W,
        ..at
    };
    fill(buf, slab, outer.slab);
    fill(buf, Rect { h: 1, ..slab }, LINE);

    let name = format!("F{}", storey.floor + 1);
    let x = at.x + (PILLAR_W - text_w(&name)) / 2;
    let y = at.y + (at.h - SLAB_H - LINE_H) / 2;
    write(buf, (x, y), &name, theme.ui.tooltip_title);
}

fn room_walls(buf: &mut RgbBuffer, room: &Room, name_over: bool, theme: &Theme) {
    let wall = theme.surface.wall.mix(room.hue, WALL_HUE);
    boxed(buf, room.at, wall);
    let inside = room.at.inset(1);
    lit_wall(buf, inside, wall);
    let band = if name_over {
        Rect {
            h: BAND_H,
            ..inside
        }
    } else {
        Rect {
            w: text_w(&room.name) + 6,
            y: inside.y + (inside.h - BAND_H) / 2,
            h: BAND_H,
            ..inside
        }
    };
    fill(buf, band, theme.ui.tooltip_bg.mix(room.hue, BAND_HUE));
    if name_over {
        let foot = Rect {
            y: band.bottom(),
            h: 1,
            ..band
        };
        fill(buf, foot, LINE);
    }
    let ink = room.hue.mix(crate::composite::WHITE, NAME_LIFT);
    write(buf, (band.x + 3, band.y + 1), &room.name, ink);
}

/// A wall inside: its skirting, and a floor's shade at its foot.
fn lit_wall(buf: &mut RgbBuffer, at: Rect, wall: Rgb) {
    fill(buf, at, wall);
    let skirt = Rect {
        y: at.bottom() - SKIRT_H,
        h: SKIRT_H,
        ..at
    };
    fill(buf, skirt, wall.ramp(-3));
}

/// The part of a storey no room takes: windows on the sky, and what an office
/// keeps in its halls.
fn open_floor(
    buf: &mut RgbBuffer,
    at: Rect,
    stature: Stature,
    (pack, theme): (&OfficeArt, &Theme),
) {
    if at.w <= 0 {
        return;
    }
    let wall = greyed(theme.surface.wall.ramp(1), HALL_GREY);
    boxed(buf, at, wall);
    lit_wall(buf, at.inset(1), wall);
    if at.w < HALL_MIN_W {
        return;
    }
    let (pane_w, gap) = PANE;
    let count = (at.w - gap) / (pane_w + gap);
    let left = at.x + i32::midpoint(at.w - count * (pane_w + gap), gap);
    let pane_h = at.h * 3 / 5;
    for nth in 0..count {
        let pane = Rect::new(left + nth * (pane_w + gap), at.y + at.h / 6, pane_w, pane_h);
        fill(buf, pane, CLEAR);
        ring(buf, pane, 1, LINE);
        let mullion = Rect {
            x: pane.x + pane.w / 2,
            w: 1,
            ..pane
        };
        fill(buf, mullion, LINE);
    }
    if stature == Stature::Half {
        return;
    }
    let scale = RenderScale::from(DENSITY);
    let hall = [Piece::PlantTall, Piece::WaterCooler, Piece::Plant];
    for (nth, piece) in (0..=count).zip(hall.into_iter().cycle()) {
        let thing = trimmed(densest_frame(pack, piece, 0, scale).frame);
        let (w, h) = (i32::from(thing.width()), i32::from(thing.height()));
        let x = left - gap / 2 - w / 2 + nth * (pane_w + gap);
        let fits = x > at.x && x + w < at.right() && h < at.h;
        // Every other gap, so the hall stays a hall.
        if fits && nth % 2 == 1 {
            stamp(buf, &thing, (x, at.bottom() - h));
        }
    }
}
