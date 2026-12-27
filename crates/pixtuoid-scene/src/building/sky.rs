//! The sky and the city behind the building: the office's own outside, many
//! windows' worth of it, so it is painted a piece a frame and only the rain
//! moves on every beat.

use std::time::SystemTime;

use super::ink::LINE;
use super::shell::Shell;
use crate::anim::Motion;
use crate::atmosphere::{Moment, SkyTones};
use crate::clouds::{CloudCache, Clouds};
use crate::glass_weather::GlassWeather;
use crate::layout::{Size, WindowBay};
use crate::outside::{Outside, OutsideKey, Wall};
use crate::pack::OfficeArt;
use crate::sky::{Sky, WeatherPolicy};
use crate::sprite::RgbBuffer;
use crate::sprite::format::Density;
use crate::theme::Theme;

/// The office's art grid, which its city is drawn on.
pub(super) const DENSITY: Density = Density::new(crate::signals::DENSITY).expect("nonzero");
/// The columns, in units, a wall keeps west of its first window and east of
/// its last: a wall this much wider than the picture shows the sky across it.
const WALL_MARGIN: (u16, u16) = (3, 2);
/// The rows it keeps over its windows, and in all.
const WALL_TOP: u16 = 1;
const WALL_ROWS: u16 = 2;
/// About an office window's width, in units: the rain falls by the bay.
const BAY_W: u16 = 22;
/// The narrowest picture, in units, a wall that wide has its windows across.
const SKY_MIN_W: u16 = 2 * BAY_W;

/// How long one painting of the sky serves: the nearest cloud drifts about a
/// pixel in it, and a star or a lit window holds longer.
const SKY_MS: u64 = 2_000;
/// A clock further than this from the painting shown is another hour's, not
/// the next frame's: it is painted at once.
const LEAP_MS: u64 = 60_000;

/// The sky and the city.
#[derive(Debug)]
pub(super) struct Backdrop {
    clouds: CloudCache,
    /// What the sky shown was painted for.
    shown: Option<Shown>,
    painting: Option<Painting>,
    buf: RgbBuffer,
    /// The sky under way, bay by bay.
    next: RgbBuffer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    turn: u64,
    theme: &'static str,
}

/// A sky under way.
#[derive(Debug)]
struct Painting {
    shown: Shown,
    key: OutsideKey,
    outside: Option<Outside>,
    /// How many of its bays are laid.
    laid: usize,
}

impl Painting {
    /// Paint its next piece onto `to`; whether it is whole.
    fn step(
        &mut self,
        (pack, theme): (&OfficeArt, &Theme),
        clouds: &mut CloudCache,
        to: &mut RgbBuffer,
    ) -> bool {
        let Some(outside) = &self.outside else {
            if !Clouds::draw_missing(self.key.sky(), self.key.wall().deck(), DENSITY, clouds) {
                self.outside = Some(Outside::of(&self.key, pack, theme, clouds));
            }
            return false;
        };
        let bays = &self.key.wall().bays;
        if let Some(&bay) = bays.get(self.laid) {
            for (at, glass) in outside.dry(bay).every() {
                if let (Some(c), Some((x, y))) = (glass, on_picture(at)) {
                    to.put_checked(x, y, c);
                }
            }
            self.laid += 1;
        }
        self.laid >= bays.len()
    }
}

impl Backdrop {
    pub(super) fn new() -> Self {
        Self {
            clouds: CloudCache::default(),
            shown: None,
            painting: None,
            buf: RgbBuffer::filled(0, 0, LINE),
            next: RgbBuffer::filled(0, 0, LINE),
        }
    }

    pub(super) fn pixels(&self) -> &RgbBuffer {
        &self.buf
    }

    /// Bring it toward `now`, its street at row `street`: how the sky tints
    /// what stands under it, and whether any pixel changed.
    pub(super) fn update(
        &mut self,
        art: (&OfficeArt, &'static Theme),
        now: SystemTime,
        (px, street): ((u16, u16), i32),
    ) -> (SkyTones, bool) {
        let turn = crate::anim::epoch_ms(now) / SKY_MS;
        let asked = Shown {
            turn,
            theme: art.1.name,
        };
        let moment = moment(now, art.1);
        let resized = (self.buf.width(), self.buf.height()) != px;
        if resized {
            self.buf = RgbBuffer::filled(px.0, px.1, moment.look.glass_horizon);
            self.next = self.buf.clone();
            (self.shown, self.painting) = (None, None);
        }
        let units = units(px, street);
        if units.w < SKY_MIN_W || units.h == 0 {
            return (moment.look, resized);
        }
        let begin = || {
            let wall = Wall {
                span: 0..WALL_MARGIN.0 + units.w + WALL_MARGIN.1,
                band_h: units.h + WALL_ROWS,
                bays: bays(units.w),
                open: true,
            };
            Painting {
                shown: asked,
                key: OutsideKey::of(&moment, wall, DENSITY, GlassWeather::of(&moment)),
                outside: None,
                laid: 0,
            }
        };
        let leapt = self.shown.is_none_or(|shown| {
            shown.theme != asked.theme || shown.turn.abs_diff(turn) > LEAP_MS / SKY_MS
        });
        let (next, clouds) = (&mut self.next, &mut self.clouds);
        let done = if leapt {
            let mut whole = begin();
            while !whole.step(art, clouds, next) {}
            self.painting = None;
            Some(whole.shown)
        } else {
            if self.painting.is_none() && self.shown != Some(asked) {
                self.painting = Some(begin());
            }
            let whole = (self.painting).take_if(|painting| painting.step(art, clouds, next));
            whole.map(|painting| painting.shown)
        };
        let Some(done) = done else {
            return (moment.look, false);
        };
        std::mem::swap(&mut self.buf, &mut self.next);
        self.shown = Some(done);
        (moment.look, true)
    }

    /// What falls at `now`, onto `picture` where `shell` lets the sky through.
    pub(super) fn rain(
        &self,
        picture: &mut RgbBuffer,
        shell: &Shell,
        (now, theme): (SystemTime, &Theme),
        street: i32,
    ) {
        let px = (picture.width(), picture.height());
        let units = units(px, street);
        if units.w < SKY_MIN_W || units.h == 0 {
            return;
        }
        let weather = GlassWeather::of(&moment(now, theme));
        let d = DENSITY.get();
        for bay in bays(units.w) {
            let glass = Size {
                w: bay.w,
                h: units.h,
            };
            weather.falls(bay.idx, glass, DENSITY, |(dx, dy), over| {
                let at = (bay.x * d + dx, WALL_TOP * d + dy);
                if let Some((x, y)) = on_picture(at).filter(|&(x, y)| shell.open_at(x, y)) {
                    picture.put(x, y, over(picture.get(x, y), at));
                }
            });
        }
    }
}

/// The sky at `now`, on the beat its rain falls by. It holds no flash and no
/// firework: a painting that serves [`SKY_MS`] would freeze one.
fn moment(now: SystemTime, theme: &Theme) -> Moment {
    let sky = Sky::at(Motion::Still.timing(now), WeatherPolicy::Clock);
    Moment::resolve(sky, theme, 0.0, Motion::Full.timing(now))
}

/// The sky over the street of a picture `px` big, in units.
fn units(px: (u16, u16), street: i32) -> Size {
    let d = DENSITY.get();
    Size {
        w: px.0.div_ceil(d),
        h: u16::try_from(street).unwrap_or(0).div_ceil(d),
    }
}

/// Where cell `(x, y)` of the wall's grid is on the picture, unless it is off
/// its west or its top.
fn on_picture((x, y): (u16, u16)) -> Option<(u16, u16)> {
    let d = DENSITY.get();
    Some((
        x.checked_sub(WALL_MARGIN.0 * d)?,
        y.checked_sub(WALL_TOP * d)?,
    ))
}

/// The picture's `w` columns as bays about as wide as an office's windows.
fn bays(w: u16) -> Vec<WindowBay> {
    let count = (w / BAY_W).max(1);
    let (each, wider) = (w / count, w % count);
    let mut x = WALL_MARGIN.0;
    (0..count)
        .map(|idx| {
            let w = each + u16::from(idx < wider);
            let bay = WindowBay { x, w, idx };
            x += w;
            bay
        })
        .collect()
}
