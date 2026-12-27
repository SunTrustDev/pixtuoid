//! The live office in a page: the lines `pixtuoid web` streams, rebuilt by
//! [`RemoteOffice`] and drawn by the engine every painter shares, floors,
//! tooltips and pets included.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use wasm_bindgen::prelude::*;

use pixtuoid_core::remote::RemoteOffice;
use pixtuoid_core::signals::Signals;
use pixtuoid_core::state::{ActivityState, MAX_FLOORS, SceneState};
use pixtuoid_scene::anim::Motion;
use pixtuoid_scene::building::Building;
use pixtuoid_scene::display::cells::CellGrid;
use pixtuoid_scene::display::zone_hue;
use pixtuoid_scene::floor::{Conditions, FloorInputs, OfficeSession, PetInputs};
use pixtuoid_scene::hit::{HitAction, SceneHit};
use pixtuoid_scene::layout::{Bounds, Size, Viewport};
use pixtuoid_scene::look::{Dim, LookKind, RenderInputs, WorldText};
use pixtuoid_scene::pack::{OfficeArt, PackError, load_bundled_pack};
use pixtuoid_scene::pet::{Pet, PetKind};
use pixtuoid_scene::render_scale::PixelFit;
use pixtuoid_scene::replay::Replay;
use pixtuoid_scene::screen::{Screen, ScreenClock};
use pixtuoid_scene::sky::WeatherPolicy;
use pixtuoid_scene::theme::{ALL_THEMES, NORMAL, Theme, theme_by_name};

use crate::pick::{Pick, Rgba};

/// The live office, one per page.
#[wasm_bindgen]
#[derive(Debug)]
pub struct LiveOffice {
    remote: RemoteOffice,
    session: OfficeSession,
    pets: Vec<Pet>,
    /// As `Office::rgba`.
    rgba: Vec<u8>,
    theme: &'static Theme,
    fit: PixelFit,
    motion: Motion,
    weather: WeatherPolicy,
    text: WorldText,
    /// Whether the page has lost the server, which dims the office.
    offline: bool,
    /// The units the desks were last laid out for.
    caps_units: Option<(u16, u16)>,
    screen: Screen<(u16, u16), ()>,
    pack: Arc<OfficeArt>,
    /// The agent a remote control has picked.
    pick: Pick,
    building: Building,
    /// Whether the whole company shows in place of one floor.
    whole: bool,
    /// The day playing back in place of the live office.
    replay: Option<Replay>,
    capacities: [usize; MAX_FLOORS],
}

#[wasm_bindgen]
impl LiveOffice {
    /// An empty office, dimmed until its first line.
    ///
    /// # Errors
    ///
    /// If the bundled sprite pack fails to parse.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Result<LiveOffice, JsError> {
        Self::on_screen(super::page_clock()).map_err(|e| JsError::new(&format!("{e:#}")))
    }

    /// Take one line the server streamed, at `now_ms` (`Date.now()`).
    ///
    /// # Errors
    ///
    /// If the line is another wire version's or malformed.
    pub fn apply(&mut self, line: &str, now_ms: f64) -> Result<(), JsError> {
        self.remote
            .apply(line.as_bytes(), pixtuoid_scene::anim::from_epoch_ms(now_ms))
            .map_err(|e| JsError::new(&e.to_string()))
    }

    /// Take what the server told beside its lines: a [`Signals`] as JSON.
    ///
    /// # Errors
    ///
    /// If it is malformed.
    pub fn set_signals(&mut self, json: &str) -> Result<(), JsError> {
        let signals: Signals =
            serde_json::from_str(json).map_err(|e| JsError::new(&e.to_string()))?;
        self.remote.set_signals(signals);
        Ok(())
    }

    /// Whether the page has lost the server.
    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    /// Hold every loop still, for a reader who asked for reduced motion.
    pub fn set_still(&mut self, still: bool) {
        self.motion = if still { Motion::Still } else { Motion::Full };
    }

    /// As `Office::set_theme`.
    pub fn set_theme(&mut self, name: &str) {
        if let Some(theme) = theme_by_name(name) {
            self.theme = theme;
        }
    }

    /// Whether the names are set to be read from across a room.
    pub fn set_large_names(&mut self, large: bool) {
        self.text = if large {
            WorldText::BakedLarge
        } else {
            WorldText::Baked
        };
    }

    /// Every theme's name.
    pub fn themes() -> Vec<String> {
        ALL_THEMES.iter().map(|t| t.name.to_owned()).collect()
    }

    /// As `Office::fit`, aiming `framing` units tall: more units, more desks.
    pub fn fit(&self, px_w: u32, px_h: u32, framing: u32) -> Vec<u32> {
        super::fit_surface(self.fit.density(), (framing.max(1), 1), (px_w, px_h))
    }

    /// Frame pixels per layout unit.
    pub fn scale(&self) -> u32 {
        u32::from(self.fit.scale().get())
    }

    /// As `Office::step`.
    pub fn step(&mut self, now_ms: f64, w: u32, h: u32) -> bool {
        let now = pixtuoid_scene::anim::from_epoch_ms(now_ms);
        let max = self.fit.scale().logical(u16::MAX);
        let unit = |n: u32| u16::try_from(n).unwrap_or(u16::MAX).clamp(1, max);
        let units = (unit(w), unit(h));
        let viewport = Viewport::full(units.0, units.1);
        if self.caps_units != Some(units) {
            let desks = std::array::from_fn::<_, MAX_FLOORS, _>(|floor| {
                let seed = pixtuoid_scene::floor::floor_seed(floor);
                pixtuoid_scene::floor::floor_capacity(viewport, seed)
            });
            self.remote.set_capacities(desks, now);
            if let Some(replay) = &mut self.replay {
                replay.set_capacities(desks, now);
            }
            self.capacities = desks;
            self.caps_units = Some(units);
        }
        let scale = self.fit.scale();
        let px = (scale.to_buffer(units.0), scale.to_buffer(units.1));
        if let Some(replay) = &mut self.replay {
            replay.advance(now);
        }
        let scene = (self.replay.as_ref()).map_or_else(|| self.remote.scene(), Replay::scene);
        if self.whole {
            // The basement stands above a replay's timeline, not behind it.
            let foot = (self.replay.as_ref())
                .map_or(0, Replay::covers)
                .min(px.1 / 2);
            let shown = (px.0, px.1 - foot);
            self.building
                .set_offline(self.offline && self.replay.is_none());
            let mut picture = self.building.draw(scene, self.theme, now, shown).clone();
            if let Some(replay) = &self.replay {
                let street = picture.get(0, shown.1 - 1);
                let mut pixels = picture.as_slice().to_vec();
                pixels.resize(usize::from(px.0) * usize::from(px.1), street);
                picture = pixtuoid_scene::sprite::RgbBuffer::from_pixels(px.0, px.1, pixels);
                replay.paint(&mut picture, self.theme, &self.pack, now);
            }
            self.screen.blank(px);
            super::expand_rgba(&mut self.rgba, &picture);
            self.screen.landed();
            return true;
        }
        // The page plays no sound, so the frame's audio intent goes nowhere.
        let _ = self.session.render(
            self.fit.look(LookKind::Cutaway, self.text),
            RenderInputs {
                world: FloorInputs {
                    scene,
                    now,
                    conditions: Conditions {
                        weather: self.weather,
                        motion: self.motion,
                        // A day gone by needs no server.
                        offline: self.offline && self.replay.is_none(),
                    },
                    pets: PetInputs::default(),
                },
                theme: self.theme,
                viewport,
                gateway: pixtuoid_scene::tally::office_gateway(scene),
                debug_walkable: false,
                dim: Dim::NONE,
            },
            &self.pets,
            self.theme.surface.bg_fallback,
        );
        let Some(picture) = self.session.picture() else {
            self.screen.blank(px);
            let bg = self.theme.surface.bg_fallback;
            let blank = pixtuoid_scene::sprite::RgbBuffer::filled(px.0, px.1, bg);
            super::expand_rgba(&mut self.rgba, &blank);
            self.screen.landed();
            return true;
        };
        if !self.screen.admit(&picture, px, (), None).written() {
            return false;
        }
        if let Some(replay) = &self.replay {
            let mut played = picture.pixels().clone();
            replay.paint(&mut played, self.theme, &self.pack, now);
            super::expand_rgba(&mut self.rgba, &played);
            self.screen.landed();
            return true;
        }
        super::expand_rgba(&mut self.rgba, picture.pixels());
        if let Some(hits) = picture.hits() {
            self.pick.follow(hits);
            let card = (self.pick.agent().filter(|_| self.pick.card_open()))
                .and_then(|id| pixtuoid_scene::tooltip::agent(scene, id, now))
                .map(|tip| tip.card(self.theme));
            let mut canvas = Rgba {
                px: &mut self.rgba,
                w: px.0,
            };
            self.pick.paint(
                &mut canvas,
                (px.0, px.1, scale.get()),
                hits,
                card,
                (self.theme, &self.pack, now_ms),
            );
        }
        self.screen.landed();
        true
    }

    /// How long after `now_ms` the office next needs a frame by itself, in ms;
    /// 0 while something moves.
    pub fn until_next_paint(&self, now_ms: f64) -> f64 {
        if self.whole || self.replay.is_some() {
            return 0.0;
        }
        self.session
            .until_next_paint(pixtuoid_scene::anim::from_epoch_ms(now_ms))
            .map_or(0.0, |wait: Duration| wait.as_secs_f64() * 1_000.0)
    }

    /// As `Office::frame_ptr`.
    pub fn frame_ptr(&self) -> *const u8 {
        self.rgba.as_ptr()
    }

    /// As `Office::frame_len`.
    pub fn frame_len(&self) -> usize {
        self.rgba.len()
    }

    /// The floor showing, from 0.
    pub fn floor(&self) -> usize {
        self.session.nav().current()
    }

    /// How many floors the agents fill.
    pub fn floors(&self) -> usize {
        self.session.n_floors()
    }

    /// Slide to `floor`.
    pub fn go_to(&mut self, floor: usize, now_ms: f64) {
        self.session
            .navigate(floor, pixtuoid_scene::anim::from_epoch_ms(now_ms));
    }

    /// The office's `[requires action, running, idle]` agents.
    pub fn tally(&self) -> Vec<usize> {
        let counts = pixtuoid_scene::tally::scene_stats(self.remote.scene());
        vec![counts.requires_action, counts.running, counts.idle]
    }

    /// Each floor anyone sits on, from the top, as JSON
    /// `[{"floor","projects":[{"name","color","agents","running","waiting"}…]}…]`.
    pub fn directory(&self) -> String {
        serde_json::to_string(&directory(self.scene_shown())).unwrap_or_default()
    }

    /// What the thing at unit `(x, y)` of the frame on screen says of itself,
    /// as JSON `{"bg","ink","act","rows":[[{"text","color","bold"}…]…]}`, `act`
    /// whether a click there does something; `None` over the bare office.
    pub fn tooltip(&self, x: u16, y: u16, now_ms: f64) -> Option<String> {
        let now = pixtuoid_scene::anim::from_epoch_ms(now_ms);
        let hit = self.hit(x, y)?;
        let pets = self.session.showing_pets(&self.pets, now);
        let act = hit.action(pets.petting).is_some();
        let rows = pixtuoid_scene::tooltip::for_hit(hit, self.scene_shown(), now, pets)
            .map(|tip| rows(&tip.card(self.theme)))
            .unwrap_or_default();
        serde_json::to_string(&Tip {
            bg: self.theme.ui.tooltip_bg.to_string(),
            ink: self.theme.ui.tooltip_text.to_string(),
            act,
            rows,
        })
        .ok()
    }

    /// The agent at unit `(x, y)`, whose terminal a click asks the server for:
    /// its id in decimal, which a JS number would round.
    pub fn agent_at(&self, x: u16, y: u16) -> Option<String> {
        match self.hit(x, y)?.action(None)? {
            HitAction::Focus(id) => Some(id.raw().to_string()),
            HitAction::Pet(_) | HitAction::Open(_) => None,
        }
    }

    /// Show the whole company, the floor showing picked, or that floor again.
    pub fn show_building(&mut self, whole: bool) {
        if whole && !self.whole {
            self.building.select(self.session.nav().current());
        }
        self.whole = whole;
    }

    /// Whether the whole company shows.
    pub fn building_shown(&self) -> bool {
        self.whole
    }

    /// Pick the next floor with anyone on it, `up` or down; whether there was one.
    pub fn steer_building(&mut self, up: bool) -> bool {
        let scene = (self.replay.as_ref()).map_or_else(|| self.remote.scene(), Replay::scene);
        self.building.steer(up, scene)
    }

    /// Go into the picked floor.
    pub fn enter_building(&mut self, now_ms: f64) {
        self.whole = false;
        // One under way when the building came up never got to land.
        self.session.cancel_slide();
        self.go_to(self.building.selected(), now_ms);
    }

    /// The agent who waits for the user and is to be seen to first, as
    /// [`agent_at`](Self::agent_at) names one.
    pub fn first_in_line(&self, now_ms: f64) -> Option<String> {
        let now = pixtuoid_scene::anim::from_epoch_ms(now_ms);
        let id = pixtuoid_scene::building::first_in_line(self.remote.scene(), now)?;
        Some(id.raw().to_string())
    }

    /// Go from the whole company to whoever is first in line, picked and their
    /// card open; whether anybody is.
    pub fn go_to_first(&mut self, now_ms: f64) -> bool {
        let now = pixtuoid_scene::anim::from_epoch_ms(now_ms);
        let scene = self.remote.scene();
        let first = pixtuoid_scene::building::first_in_line(scene, now)
            .and_then(|id| Some((id, scene.agents.get(&id)?.desk?.floor)));
        let Some((id, floor)) = first else {
            return false;
        };
        self.building.select(floor);
        self.enter_building(now_ms);
        self.pick.open_on(id);
        true
    }

    /// The floor at pixel `(x, y)` of the whole company's picture.
    pub fn building_at(&mut self, x: u16, y: u16, pick: bool) -> Option<usize> {
        let floor = self.building.floor_at(x, y)?;
        if pick {
            self.building.select(floor);
        }
        Some(floor)
    }

    /// Play `json`, a [`Day`](pixtuoid_core::signals::Day), over `length_ms`.
    ///
    /// # Errors
    ///
    /// If it is malformed.
    pub fn play_day(&mut self, json: &str, now_ms: f64, length_ms: f64) -> Result<(), JsError> {
        let day = serde_json::from_str(json).map_err(|e| JsError::new(&e.to_string()))?;
        self.pick.let_go();
        self.replay = Some(Replay::new(
            day,
            self.capacities,
            pixtuoid_scene::anim::from_epoch_ms(now_ms),
            Duration::from_secs_f64((length_ms / 1_000.0).max(1.0)),
        ));
        Ok(())
    }

    /// Back to the live office.
    pub fn stop_day(&mut self) {
        self.replay = None;
    }

    /// Whether a day plays, or shows its closing card.
    pub fn day_shown(&self) -> bool {
        self.replay.is_some()
    }

    /// Whether the day playing is over.
    pub fn day_over(&self) -> bool {
        self.replay.as_ref().is_some_and(Replay::over)
    }

    /// Hold the day playing, or go on.
    pub fn pause_day(&mut self, paused: bool, now_ms: f64) {
        if let Some(replay) = &mut self.replay {
            replay.pause(paused, pixtuoid_scene::anim::from_epoch_ms(now_ms));
        }
    }

    /// Jump by a share of the day playing, -1 to 1.
    pub fn seek_day(&mut self, by: f32, now_ms: f64) {
        if let Some(replay) = &mut self.replay {
            replay.seek(by, pixtuoid_scene::anim::from_epoch_ms(now_ms));
        }
    }

    /// Move a remote control's pick `(dx, dy)`'s way, or start picking.
    /// Whether it took the press: false when nobody on the floor is that way.
    pub fn steer(&mut self, dx: i32, dy: i32) -> bool {
        let Some(hits) = self.screen.shown().and_then(|shown| shown.hits()) else {
            // Between floors: whoever the slide lands by is picked then.
            return true;
        };
        let scene = (self.replay.as_ref()).map_or_else(|| self.remote.scene(), Replay::scene);
        self.pick.steer((dx, dy), hits, scene)
    }

    /// Pick the agent whose figure or name is at unit `(x, y)`; whether there
    /// is one.
    pub fn pick_at(&mut self, x: u16, y: u16) -> bool {
        let hits = self.screen.shown().and_then(|shown| shown.hits());
        hits.is_some_and(|hits| self.pick.choose((x, y), hits))
    }

    /// The picked agent, as [`agent_at`](Self::agent_at) names one.
    pub fn picked(&self) -> Option<String> {
        self.pick.agent().map(|id| id.raw().to_string())
    }

    /// Open or close the picked agent's card.
    pub fn open_card(&mut self, open: bool) {
        self.pick.open_card(open);
    }

    /// Whether the picked agent's card is open.
    pub fn card_open(&self) -> bool {
        self.pick.card_open()
    }

    /// Whether the open card covers unit `(x, y)`.
    pub fn card_at(&self, x: u16, y: u16) -> bool {
        self.pick.card_at((x, y), self.fit.scale().get())
    }

    /// Say `note` at the card's foot until `until_ms`.
    pub fn say(&mut self, note: String, until_ms: f64) {
        self.pick.say(note, until_ms);
    }

    /// Stop picking.
    pub fn let_go(&mut self) {
        self.pick.let_go();
    }

    /// Which way the elevator's sign at unit `(x, y)` goes: 1 up, by its left
    /// arrow, -1 down, by its right; 0 off the elevator.
    pub fn lift_at(&self, x: u16, y: u16) -> i32 {
        let Some(hits) = self.screen.shown().and_then(|shown| shown.hits()) else {
            return 0;
        };
        let (door, w) = (hits.layout().door, pixtuoid_scene::layout::ELEVATOR_W);
        if !(door.x..door.x + w).contains(&x) || !(door.y..door.y + w).contains(&y) {
            0
        } else if x < door.x + w / 2 {
            1
        } else {
            -1
        }
    }

    /// Do what a click at unit `(x, y)` does by itself; the page to open, for
    /// one that opens one. An agent's is [`agent_at`](Self::agent_at)'s.
    pub fn click(&mut self, x: u16, y: u16, now_ms: f64) -> Option<String> {
        let now = pixtuoid_scene::anim::from_epoch_ms(now_ms);
        let petting = self.session.showing_pets(&self.pets, now).petting;
        match self.hit(x, y)?.action(petting)? {
            HitAction::Pet(kind) => {
                self.session.pet(kind, now);
                None
            }
            HitAction::Open(url) => Some(url.to_owned()),
            HitAction::Focus(_) => None,
        }
    }
}

impl LiveOffice {
    fn on_screen(clock: ScreenClock) -> Result<Self, PackError> {
        #[cfg(target_arch = "wasm32")]
        pixtuoid_scene::localclock::read_viewer_offset_with(super::page_offset);
        let pack = Arc::new(load_bundled_pack()?);
        let density = pack.max_density_variant();
        Ok(Self {
            // Desks come from the page's own layout, on the first `step`.
            remote: RemoteOffice::new([0; MAX_FLOORS]),
            session: OfficeSession::new(pack.clone()),
            building: Building::new(pack.clone()),
            whole: false,
            replay: None,
            capacities: [0; MAX_FLOORS],
            pets: PetKind::ALL.iter().copied().map(Pet::defaulted).collect(),
            rgba: Vec::new(),
            theme: &NORMAL,
            fit: PixelFit::at_least_density(density.get(), density, Size { w: 0, h: 0 }),
            motion: Motion::Full,
            weather: WeatherPolicy::Clock,
            text: WorldText::Baked,
            offline: true,
            caps_units: None,
            screen: Screen::on(clock),
            pack,
            pick: Pick::default(),
        })
    }

    /// The scene on screen: the live one, or that of the day playing.
    fn scene_shown(&self) -> &pixtuoid_core::SceneState {
        (self.replay.as_ref()).map_or_else(|| self.remote.scene(), Replay::scene)
    }

    fn hit(&self, x: u16, y: u16) -> Option<SceneHit<'_>> {
        self.screen.shown()?.hit_at(Bounds {
            x,
            y,
            width: 1,
            height: 1,
        })
    }
}

#[derive(Serialize)]
struct FloorRow {
    floor: usize,
    projects: Vec<ProjectRow>,
}

#[derive(Serialize)]
struct ProjectRow {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    agents: usize,
    running: usize,
    waiting: usize,
}

fn directory(scene: &SceneState) -> Vec<FloorRow> {
    let mut floors: BTreeMap<usize, BTreeMap<String, ProjectRow>> = BTreeMap::new();
    for slot in scene.agents.values().filter(|s| s.exiting_at.is_none()) {
        let Some(desk) = slot.desk else { continue };
        let name = (scene.project_of(slot)).map_or_else(|| "Other".to_owned(), |p| p.to_string());
        let zone = scene.zones().iter().find(|zone| *zone.project == *name);
        let row = (floors.entry(desk.floor).or_default())
            .entry(name.clone())
            .or_insert_with(|| ProjectRow {
                name,
                color: zone.map(|zone| zone_hue(zone.hue).to_string()),
                agents: 0,
                running: 0,
                waiting: 0,
            });
        row.agents += 1;
        match slot.state {
            ActivityState::Running { .. } => row.running += 1,
            ActivityState::RequiresAction { .. } => row.waiting += 1,
            ActivityState::Idle => {}
        }
    }
    (floors.into_iter().rev())
        .map(|(floor, projects)| FloorRow {
            floor,
            projects: projects.into_values().collect(),
        })
        .collect()
}

#[derive(Serialize)]
struct Tip {
    bg: String,
    ink: String,
    act: bool,
    rows: Vec<Vec<Run>>,
}

#[derive(Serialize)]
struct Run {
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    bold: bool,
}

/// `card`'s cells, each row's runs of one style joined.
fn rows(card: &CellGrid) -> Vec<Vec<Run>> {
    (0..card.height())
        .map(|y| {
            let mut runs: Vec<Run> = Vec::new();
            for cell in (0..card.width()).filter_map(|x| card.get(x, y)) {
                let color = cell.fg.map(|c| c.to_string());
                match runs.last_mut() {
                    Some(run) if run.color == color && run.bold == cell.bold => {
                        run.text.push_str(&cell.symbol);
                    }
                    _ => runs.push(Run {
                        text: cell.symbol.clone(),
                        color,
                        bold: cell.bold,
                    }),
                }
            }
            runs
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use pixtuoid_core::remote::{Machine, Os, encode_local};
    use pixtuoid_core::state::reducer::Reducer;
    use pixtuoid_core::{AgentEvent, AgentId, SceneState, Transport};
    use pixtuoid_scene::screen::ManualClock;

    use super::*;

    const NOW_MS: f64 = 1_800_000_000_000.0;

    /// An agent a server names is seated by the page's own layout, under the
    /// label the server gave it, and its tooltip says so.
    #[test]
    fn a_streamed_agent_sits_down_under_its_own_label() {
        let now = pixtuoid_scene::anim::from_epoch_ms(NOW_MS);
        let mut scene = SceneState::uniform(4);
        let agent_id = AgentId::from_parts("omp", "one");
        let mut reducer = Reducer::new();
        for event in [
            AgentEvent::SessionStart {
                agent_id,
                source: "omp".into(),
                session_id: "one".into(),
                cwd: "/work/repo".into(),
                parent_id: None,
            },
            AgentEvent::Rename {
                agent_id,
                label: "om·Fix the build".into(),
            },
        ] {
            reducer.apply(&mut scene, event, now, Transport::Hook);
        }
        let line = encode_local(&scene, &Machine::new("here", Os::Other), now).expect("encodes");

        let mut office =
            LiveOffice::on_screen(pixtuoid_scene::screen::monotonic()).expect("the pack parses");
        office
            .remote
            .apply(line.as_bytes(), now)
            .expect("its own line");
        assert!(office.step(NOW_MS, 240, 135));
        assert_eq!(office.floors(), 1);
        assert_eq!(office.tally(), [0, 0, 1]);
        let said = (0..240)
            .flat_map(|x| (0..135).map(move |y| (x, y)))
            .filter_map(|(x, y)| office.tooltip(x, y, NOW_MS))
            .any(|tip| tip.contains("Fix the build"));
        assert!(said, "no unit of the frame names the agent");
        let _: SystemTime = now;
    }

    /// An office on a TV's grid with `agents` sessions of one project in it.
    fn office_of(agents: &[&str]) -> (LiveOffice, ManualClock) {
        let clock = ManualClock::default();
        let mut office = LiveOffice::on_screen(clock.clock()).expect("the pack parses");
        office.set_large_names(true);
        stream(&mut office, &clock, agents, NOW_MS);
        (office, clock)
    }

    /// A step long enough after the last that no flash holds its frame back.
    fn step(office: &mut LiveOffice, clock: &ManualClock, now_ms: f64) {
        clock.advance(Duration::from_secs(1));
        assert!(office.step(now_ms, 160, 90), "written");
    }

    fn stream(office: &mut LiveOffice, clock: &ManualClock, agents: &[&str], now_ms: f64) {
        let now = pixtuoid_scene::anim::from_epoch_ms(now_ms);
        let mut scene = SceneState::uniform(12);
        let mut reducer = Reducer::new();
        for name in agents {
            let start = AgentEvent::SessionStart {
                agent_id: AgentId::from_parts("omp", name),
                source: "omp".into(),
                session_id: (*name).into(),
                cwd: "/work/repo".into(),
                parent_id: None,
            };
            reducer.apply(&mut scene, start, now, Transport::Hook);
        }
        let line = encode_local(&scene, &Machine::new("here", Os::Other), now).expect("encodes");
        office.remote.apply(line.as_bytes(), now).expect("its line");
        // Walked in from the elevator and seated.
        for step in 0..120 {
            clock.advance(Duration::from_secs(1));
            office.step(now_ms + f64::from(step) * 500.0, 160, 90);
        }
    }

    /// The remote walks through everybody on a floor and back, says so when
    /// nobody is farther that way, and the pick is the agent a click finds.
    #[test]
    fn the_arrows_reach_everyone_on_the_floor() {
        let (mut office, _) = office_of(&["a", "b", "c", "d"]);
        assert_eq!(office.picked(), None);
        assert!(office.steer(1, 0), "the first press starts picking");
        let mut seen = std::collections::BTreeSet::new();
        seen.extend(office.picked());
        for way in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
            for _ in 0..4 {
                if !office.steer(way.0, way.1) {
                    break;
                }
                seen.extend(office.picked());
            }
            assert!(!office.steer(way.0, way.1), "{way:?} ends at the edge");
        }
        assert_eq!(seen.len(), 4, "{seen:?}");
        office.let_go();
        assert_eq!(office.picked(), None);
        // Down from the wall over somebody's head: once a pointer meets their
        // name, it stays on them to their feet.
        let units = || (0..160).flat_map(|x| (0..90).map(move |y| (x, y)));
        let on: Vec<(u16, u16)> = units()
            .filter(|&(x, y)| office.agent_at(x, y).as_deref() == seen.first().map(String::as_str))
            .collect();
        let (first, last) = (on[0], on[on.len() - 1]);
        let middle = first.0.midpoint(last.0);
        let met: Vec<u16> = (0..=last.1)
            .filter(|&y| office.pick_at(middle, y))
            .collect();
        assert!(met[0] + 8 < first.1, "the name counts: {met:?}");
        assert_eq!(met.len(), usize::from(last.1 - met[0]) + 1, "{met:?}");
        assert!(!office.pick_at(0, 89), "nobody in the corner");
    }

    /// The card opens over the frame off the agent it is about, a pointer on
    /// it is told apart from the office, and it closes once they leave, the
    /// pick passing to whoever is still there.
    #[test]
    fn a_card_opens_on_the_picked_agent_and_closes_when_they_leave() {
        let (mut office, clock) = office_of(&["a", "b"]);
        let later = NOW_MS + 60_000.0;
        step(&mut office, &clock, later);
        assert!(office.steer(0, 0));
        let picked = office.picked().expect("someone");
        let bare = office.rgba.clone();
        office.open_card(true);
        step(&mut office, &clock, later);
        assert!(office.card_open());
        assert_ne!(office.rgba, bare, "the card is in the frame");
        let units = || (0..160).flat_map(|x| (0..90).map(move |y| (x, y)));
        assert!(units().any(|(x, y)| office.card_at(x, y)));
        let hidden = units().any(|(x, y)| {
            office.card_at(x, y) && office.agent_at(x, y).as_deref() == Some(picked.as_str())
        });
        assert!(!hidden, "it covers the agent it is about");

        let stays = ["a", "b"]
            .into_iter()
            .find(|name| AgentId::from_parts("omp", name).raw().to_string() != picked)
            .expect("the other");
        stream(&mut office, &clock, &[stays], later);
        assert!(!office.card_open());
        let left = AgentId::from_parts("omp", stays).raw().to_string();
        assert_eq!(office.picked(), Some(left));
    }
}
