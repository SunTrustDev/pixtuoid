//! The live office in a page: the lines `pixtuoid web` streams, rebuilt by
//! [`RemoteOffice`] and drawn by the engine every painter shares, floors,
//! tooltips and pets included.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;
use wasm_bindgen::prelude::*;

use pixtuoid_core::remote::RemoteOffice;
use pixtuoid_core::state::{ActivityState, MAX_FLOORS, SceneState};
use pixtuoid_scene::anim::Motion;
use pixtuoid_scene::display::cells::CellGrid;
use pixtuoid_scene::display::zone_hue;
use pixtuoid_scene::floor::{Conditions, FloorInputs, OfficeSession, PetInputs};
use pixtuoid_scene::hit::{HitAction, SceneHit};
use pixtuoid_scene::layout::{Bounds, Size, Viewport};
use pixtuoid_scene::look::{Dim, LookKind, RenderInputs, WorldText};
use pixtuoid_scene::pack::{PackError, load_bundled_pack};
use pixtuoid_scene::pet::{Pet, PetKind};
use pixtuoid_scene::render_scale::PixelFit;
use pixtuoid_scene::screen::{Screen, ScreenClock};
use pixtuoid_scene::sky::WeatherPolicy;
use pixtuoid_scene::theme::{ALL_THEMES, NORMAL, Theme, theme_by_name};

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
    /// Whether the page has lost the server, which dims the office.
    offline: bool,
    /// The units the desks were last laid out for.
    caps_units: Option<(u16, u16)>,
    screen: Screen<(u16, u16), ()>,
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
            self.caps_units = Some(units);
        }
        let scene = self.remote.scene();
        // The page plays no sound, so the frame's audio intent goes nowhere.
        let _ = self.session.render(
            self.fit.look(LookKind::Cutaway, WorldText::Baked),
            RenderInputs {
                world: FloorInputs {
                    scene,
                    now,
                    conditions: Conditions {
                        weather: self.weather,
                        motion: self.motion,
                        offline: self.offline,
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
        let scale = self.fit.scale();
        let px = (scale.to_buffer(units.0), scale.to_buffer(units.1));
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
        super::expand_rgba(&mut self.rgba, picture.pixels());
        self.screen.landed();
        true
    }

    /// How long after `now_ms` the office next needs a frame by itself, in ms;
    /// 0 while something moves.
    pub fn until_next_paint(&self, now_ms: f64) -> f64 {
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
        serde_json::to_string(&directory(self.remote.scene())).unwrap_or_default()
    }

    /// Who stands on the frame on screen and where their badge hangs, in
    /// units, for a host that writes the names in its own type, as JSON
    /// `[{"id","name","project","lead","state","since_ms","x","y","w","h"}…]`,
    /// `state` one of `idle`, `running` and `waiting`; empty during a slide.
    pub fn people(&self, now_ms: f64) -> String {
        serde_json::to_string(&self.on_frame(now_ms)).unwrap_or_default()
    }

    /// What the thing at unit `(x, y)` of the frame on screen says of itself,
    /// as JSON `{"bg","ink","act","rows":[[{"text","color","bold"}…]…]}`, `act`
    /// whether a click there does something; `None` over the bare office.
    pub fn tooltip(&self, x: u16, y: u16, now_ms: f64) -> Option<String> {
        let now = pixtuoid_scene::anim::from_epoch_ms(now_ms);
        let hit = self.hit(x, y)?;
        let pets = self.session.showing_pets(&self.pets, now);
        let act = hit.action(pets.petting).is_some();
        let rows = pixtuoid_scene::tooltip::for_hit(hit, self.remote.scene(), now, pets)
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
    fn on_frame(&self, now_ms: f64) -> Vec<Person> {
        let now = pixtuoid_scene::anim::from_epoch_ms(now_ms);
        let scene = self.remote.scene();
        let Some(hits) = self.screen.shown().and_then(|shown| shown.hits()) else {
            return Vec::new();
        };
        (scene.agents.values())
            .filter_map(|slot| {
                let plate = hits.badge(&slot.agent_id)?;
                let since = now.duration_since(slot.state_started_at);
                Some(Person {
                    id: slot.agent_id.raw().to_string(),
                    name: slot.label.to_string(),
                    project: scene.project_of(slot).map(|project| project.to_string()),
                    lead: slot.parent_id.is_none(),
                    state: match slot.state {
                        ActivityState::Idle => "idle",
                        ActivityState::Running { .. } => "running",
                        ActivityState::RequiresAction { .. } => "waiting",
                    },
                    since_ms: since.map_or(0, |held| {
                        u64::try_from(held.as_millis()).unwrap_or(u64::MAX)
                    }),
                    x: plate.x,
                    y: plate.y,
                    w: plate.width,
                    h: plate.height,
                })
            })
            .collect()
    }

    fn on_screen(clock: ScreenClock) -> Result<Self, PackError> {
        #[cfg(target_arch = "wasm32")]
        pixtuoid_scene::localclock::read_viewer_offset_with(super::page_offset);
        let pack = std::sync::Arc::new(load_bundled_pack()?);
        let density = pack.max_density_variant();
        Ok(Self {
            // Desks come from the page's own layout, on the first `step`.
            remote: RemoteOffice::new([0; MAX_FLOORS]),
            session: OfficeSession::new(pack),
            pets: PetKind::ALL.iter().copied().map(Pet::defaulted).collect(),
            rgba: Vec::new(),
            theme: &NORMAL,
            fit: PixelFit::at_least_density(density.get(), density, Size { w: 0, h: 0 }),
            motion: Motion::Full,
            weather: WeatherPolicy::Clock,
            offline: true,
            caps_units: None,
            screen: Screen::on(clock),
        })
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
struct Person {
    id: String,
    name: String,
    project: Option<String>,
    lead: bool,
    state: &'static str,
    since_ms: u64,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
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

        let people = office.on_frame(NOW_MS + 5_000.0);
        let [person] = people.as_slice() else {
            panic!("one agent, {} badges", people.len());
        };
        assert_eq!(person.name, "om·Fix the build");
        assert!(person.lead);
        assert_eq!((person.state, person.since_ms), ("idle", 5_000));
        assert!(person.w > 0 && person.x + person.w <= 240);
        let _: SystemTime = now;
    }
}
