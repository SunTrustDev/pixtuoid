//! The agent a remote control has picked: moved from one to the next, framed in
//! the office, and its card opened by it. All of it is drawn into the frame,
//! so a screen that shows only pictures shows it.

use pixtuoid_core::AgentId;
use pixtuoid_core::state::{ActivityState, SceneState};
use pixtuoid_scene::cutaway::{Canvas, GridInk, large_cell, paint_large_grid};
use pixtuoid_scene::display::cells::{CARD_SHADOW, CellGrid};
use pixtuoid_scene::hit::HoverTarget;
use pixtuoid_scene::layout::Bounds;
use pixtuoid_scene::look::Hits;
use pixtuoid_scene::pack::OfficeArt;
use pixtuoid_scene::sprite::Rgb;
use pixtuoid_scene::theme::Theme;

/// How much farther an agent off the way pressed counts than one along it.
const OFF_AXIS: i32 = 2;
/// Layout units a pointer may miss an agent by: a remote's moves in steps.
const REACH: i32 = 2;
/// Frame pixels between a picked agent and the corners round it.
const CORNER_GAP: i32 = 4;
/// A corner's arm and its thickness, in frame pixels.
const CORNER: (i32, i32) = (12, 3);
/// Frame pixels between the card and the frame's edges.
const CARD_MARGIN: i32 = 8;

/// What a press of OK does while a card is open.
const CARD_HINT: &str = "OK: open on the PC";

/// A box in frame pixels: its left, top, right and bottom, the last two past it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PxBox(i32, i32, i32, i32);

impl PxBox {
    fn of(b: Bounds, scale: i32) -> Self {
        let (x, y) = (i32::from(b.x) * scale, i32::from(b.y) * scale);
        Self(
            x,
            y,
            x + i32::from(b.width) * scale,
            y + i32::from(b.height) * scale,
        )
    }

    fn around(self, other: Self) -> Self {
        Self(
            self.0.min(other.0),
            self.1.min(other.1),
            self.2.max(other.2),
            self.3.max(other.3),
        )
    }

    fn grown(self, by: i32) -> Self {
        Self(self.0 - by, self.1 - by, self.2 + by, self.3 + by)
    }

    fn centre(self) -> (i32, i32) {
        (self.0.midpoint(self.2), self.1.midpoint(self.3))
    }

    fn holds(self, (x, y): (i32, i32)) -> bool {
        (self.0..self.2).contains(&x) && (self.1..self.3).contains(&y)
    }
}

/// Who is picked, and what is open on them.
#[derive(Debug, Default)]
pub(crate) struct Pick {
    /// Whether the remote is picking at all.
    on: bool,
    agent: Option<AgentId>,
    /// Where they were last, in layout units, for whom to pick once they leave.
    at: (i32, i32),
    card: bool,
    /// What the card says in its hint's place, until this ms.
    note: Option<(String, f64)>,
    /// Where the card was drawn.
    card_box: Option<PxBox>,
}

/// Each agent the frame shows and the middle of their box, in layout units.
fn agents(hits: &Hits) -> Vec<(AgentId, (i32, i32))> {
    hits.figures()
        .filter_map(|(target, at)| match target {
            HoverTarget::Agent(id) => Some((*id, PxBox::of(at, 1).centre())),
            HoverTarget::Pet(_) | HoverTarget::Mascot(_) => None,
        })
        .collect()
}

impl Pick {
    pub(crate) fn agent(&self) -> Option<AgentId> {
        self.agent.filter(|_| self.on)
    }

    pub(crate) fn card_open(&self) -> bool {
        self.agent().is_some() && self.card
    }

    /// Move to the nearest agent `(dx, dy)`'s way, or start picking: with one
    /// waiting for the user, else the first from the top left. Whether it took
    /// the press: false when nobody is that way.
    pub(crate) fn steer(&mut self, (dx, dy): (i32, i32), hits: &Hits, scene: &SceneState) -> bool {
        let shown = agents(hits);
        let Some(from) = self.agent() else {
            let waits = |id: &AgentId| {
                scene
                    .agents
                    .get(id)
                    .is_some_and(|a| matches!(a.state, ActivityState::RequiresAction { .. }))
            };
            let first = shown
                .into_iter()
                .min_by_key(|(id, (x, y))| (!waits(id), *y, *x));
            self.on = true;
            self.take(first);
            return first.is_some();
        };
        let next = shown
            .into_iter()
            .filter(|(id, _)| *id != from)
            .filter_map(|(id, (x, y))| {
                let (ox, oy) = (x - self.at.0, y - self.at.1);
                let (along, off) = (ox * dx + oy * dy, (ox * dy).abs() + (oy * dx).abs());
                // Only what lies more that way than aside.
                (along > 0 && along >= off / OFF_AXIS)
                    .then_some((along + OFF_AXIS * off, (id, (x, y))))
            })
            .min_by_key(|(far, (_, at))| (*far, *at))
            .map(|(_, agent)| agent);
        if next.is_some() {
            self.take(next);
        }
        next.is_some()
    }

    /// Pick the agent whose figure or name is at unit `(x, y)`, give or take
    /// [`REACH`], the nearest of several; whether there is one.
    pub(crate) fn choose(&mut self, (x, y): (u16, u16), hits: &Hits) -> bool {
        let point = (i32::from(x), i32::from(y));
        let near = |&(id, (ax, ay)): &(AgentId, (i32, i32))| {
            let figure = hits
                .figures()
                .find(|(target, _)| matches!(target, HoverTarget::Agent(a) if *a == id))
                .map(|(_, at)| at);
            (figure.into_iter().chain(hits.badge(&id)))
                .map(|b| PxBox::of(b, 1))
                .reduce(PxBox::around)
                .is_some_and(|b| b.grown(REACH).holds(point))
                .then(|| (ax - point.0).pow(2) + (ay - point.1).pow(2))
        };
        let found = agents(hits)
            .into_iter()
            .filter_map(|agent| Some((near(&agent)?, agent)))
            .min_by_key(|(far, (_, at))| (*far, *at))
            .map(|(_, agent)| agent);
        if found.is_some() {
            self.on = true;
            self.take(found);
        }
        found.is_some()
    }

    /// Pick `agent`, wherever it sits, its card open: the floor it is on comes up
    /// next.
    pub(crate) fn open_on(&mut self, agent: AgentId) {
        self.let_go();
        self.on = true;
        self.agent = Some(agent);
        self.card = true;
    }

    fn take(&mut self, agent: Option<(AgentId, (i32, i32))>) {
        if self.agent != agent.map(|(id, _)| id) {
            self.note = None;
        }
        self.agent = agent.map(|(id, _)| id);
        self.at = agent.map_or(self.at, |(_, at)| at);
    }

    pub(crate) fn open_card(&mut self, open: bool) {
        self.card = open;
        self.note = None;
    }

    pub(crate) fn say(&mut self, note: String, until_ms: f64) {
        self.note = Some((note, until_ms));
    }

    pub(crate) fn let_go(&mut self) {
        *self = Self::default();
    }

    /// Whether the card was drawn over unit `(x, y)`.
    pub(crate) fn card_at(&self, (x, y): (u16, u16), scale: u16) -> bool {
        let px = |n: u16| i32::from(n) * i32::from(scale);
        self.card_box.is_some_and(|b| b.holds((px(x), px(y))))
    }

    /// Follow the picked agent into the frame `hits` answers for: one who left
    /// the floor gives way to whoever is nearest, their card closed.
    pub(crate) fn follow(&mut self, hits: &Hits) {
        if !self.on {
            return;
        }
        let shown = agents(hits);
        if let Some(same) = shown.iter().find(|(id, _)| Some(*id) == self.agent) {
            self.at = same.1;
            return;
        }
        self.card = false;
        let far = |(x, y): (i32, i32)| (x - self.at.0).pow(2) + (y - self.at.1).pow(2);
        let nearest = shown.into_iter().min_by_key(|&(_, at)| (far(at), at));
        self.take(nearest);
    }

    /// Draw the corners round the picked agent, and their `card` if it is open,
    /// on the half of the frame they are not in.
    pub(crate) fn paint(
        &mut self,
        canvas: &mut impl Canvas,
        (w, h, scale): (u16, u16, u16),
        hits: &Hits,
        card: Option<CellGrid>,
        (theme, pack, now_ms): (&Theme, &OfficeArt, f64),
    ) {
        self.card_box = None;
        let Some(agent) = self.agent() else { return };
        let scale = i32::from(scale);
        let figure = hits
            .figures()
            .find(|(target, _)| matches!(target, HoverTarget::Agent(id) if *id == agent));
        let Some((_, figure)) = figure else { return };
        let figure = PxBox::of(figure, scale);
        let shown = hits
            .badge(&agent)
            .map_or(figure, |badge| figure.around(PxBox::of(badge, scale)));
        corners(canvas, shown, (theme.ui.neon_brand, theme.ui.tooltip_bg));
        let Some(card) = card.filter(|_| self.card) else {
            return;
        };
        let note = (self.note.as_ref()).filter(|(_, until)| now_ms < *until);
        let hint = hint(
            note.map_or(CARD_HINT, |(text, _)| text),
            card.width(),
            theme,
        );
        let cell = large_cell();
        let size = (
            i32::from(card.width()) * i32::from(cell.w),
            i32::from(card.height() + hint.height()) * i32::from(cell.h),
        );
        let (w, h) = (i32::from(w), i32::from(h));
        let x = (figure.centre().0 - size.0 / 2)
            .min(w - size.0 - CARD_MARGIN)
            .max(CARD_MARGIN);
        let y = if figure.centre().1 < h / 2 {
            h - size.1 - CARD_MARGIN
        } else {
            CARD_MARGIN
        }
        .max(0);
        let ink = |shadow| GridInk {
            text: theme.ui.tooltip_text,
            halo: None,
            shadow,
        };
        paint_large_grid(canvas, &card, (x, y), pack, ink(Some(CARD_SHADOW)));
        let foot = y + i32::from(card.height()) * i32::from(cell.h);
        paint_large_grid(canvas, &hint, (x, foot), pack, ink(None));
        self.card_box = Some(PxBox(x, y, x + size.0, y + size.1));
    }
}

/// The line under a card `w` cells wide: `text` in its middle, on the brand's ink.
fn hint(text: &str, w: u16, theme: &Theme) -> CellGrid {
    let mut line = CellGrid::new(w, 1);
    for x in 0..w {
        if let Some(mut cell) = line.get(x, 0).cloned() {
            cell.bg = Some(theme.ui.neon_brand);
            line.set((x, 0), cell);
        }
    }
    let start = w.saturating_sub(pixtuoid_scene::display::text::cells(text)) / 2;
    line.put((start, 0), text, Some(theme.ui.tooltip_bg), true);
    line
}

/// A corner at each end of `b`, `ink` on an `edge` a pixel wider all round.
fn corners(canvas: &mut impl Canvas, b: PxBox, (ink, edge): (Rgb, Rgb)) {
    let (arm, thick) = CORNER;
    let (l, t) = (b.0 - CORNER_GAP - thick, b.1 - CORNER_GAP - thick);
    let (r, d) = (b.2 + CORNER_GAP, b.3 + CORNER_GAP);
    for (grow, rgb) in [(1, edge), (0, ink)] {
        for (x, x_arm) in [(l, l), (r, r + thick - arm)] {
            for (y, y_arm) in [(t, t), (d, d + thick - arm)] {
                for (x, y, w, h) in [(x_arm, y, arm, thick), (x, y_arm, thick, arm)] {
                    for py in y - grow..y + h + grow {
                        for px in x - grow..x + w + grow {
                            canvas.set(px, py, rgb);
                        }
                    }
                }
            }
        }
    }
}

/// A page's RGBA pixels, `w` wide, as a canvas.
pub(crate) struct Rgba<'a> {
    pub(crate) px: &'a mut [u8],
    pub(crate) w: u16,
}

impl Rgba<'_> {
    fn at(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        (x < usize::from(self.w)).then(|| (y * usize::from(self.w) + x) * 4)
    }
}

impl Canvas for Rgba<'_> {
    fn pixel(&self, x: i32, y: i32) -> Option<Rgb> {
        let at = self.at(x, y)?;
        match self.px.get(at..at + 3)? {
            &[r, g, b] => Some(Rgb { r, g, b }),
            _ => None,
        }
    }

    fn set(&mut self, x: i32, y: i32, rgb: Rgb) {
        if let Some(px) = self.at(x, y).and_then(|at| self.px.get_mut(at..at + 3)) {
            px.copy_from_slice(&[rgb.r, rgb.g, rgb.b]);
        }
    }
}
