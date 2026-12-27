//! The whole company on one screen: a cross-section of its office tower under
//! the hour's sky, each filled floor a storey, each project a room, each agent
//! at a desk of its own. It is read from a sofa for where trouble is, so only
//! what needs the user is loud.
//!
//! ```
//! use std::sync::Arc;
//! use std::time::SystemTime;
//!
//! use pixtuoid_core::SceneState;
//! use pixtuoid_scene::building::Building;
//!
//! let pack = pixtuoid_scene::pack::load_bundled_pack().expect("the bundled pack loads");
//! let mut building = Building::new(Arc::new(pack));
//! let theme = pixtuoid_scene::theme::theme_by_name("normal").expect("a bundled theme");
//! let picture = building.draw(&SceneState::uniform(8), theme, SystemTime::now(), (640, 360));
//! assert_eq!((picture.width(), picture.height()), (640, 360));
//! ```

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use pixtuoid_core::{AgentId, SceneState};

use crate::pack::OfficeArt;
use crate::sprite::RgbBuffer;
use crate::theme::Theme;

mod climbers;
mod ink;
mod live;
mod people;
mod plan;
mod shell;
mod sky;
#[cfg(test)]
mod tests;
mod turn;

pub use turn::first_in_line;

use live::{Counts, Elevator, Props};
use people::{Act, Mood, People, Sitter};
use plan::{Plan, Seating};
use shell::Shell;
use sky::Backdrop;
use turn::turns;

/// The company's building, drawn a picture at a time.
#[derive(Debug)]
pub struct Building {
    pack: Arc<OfficeArt>,
    selected: usize,
    seating: Seating,
    /// The width of the rooms' span in the last picture.
    span: i32,
    plan: Option<Plan>,
    backdrop: Backdrop,
    shell: Shell,
    /// The backdrop under the shell.
    still: RgbBuffer,
    people: People,
    props: Props,
    elevator: Elevator,
    picture: RgbBuffer,
    offline: bool,
}

impl Building {
    /// A building drawn with `pack`, its ground floor selected.
    pub fn new(pack: Arc<OfficeArt>) -> Self {
        let empty = || RgbBuffer::filled(0, 0, ink::LINE);
        Self {
            pack,
            selected: 0,
            seating: Seating::default(),
            span: 0,
            plan: None,
            backdrop: Backdrop::new(),
            shell: Shell::default(),
            still: empty(),
            people: People::new(),
            props: Props::new(),
            elevator: Elevator::default(),
            picture: empty(),
            offline: false,
        }
    }

    /// Whether what it draws is old, its office not answering: its sign says so.
    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    /// Draws the company at `px` buffer pixels (640x360 on the TV) and returns
    /// the picture. A selected storey that has emptied hands over to the
    /// nearest one with anyone in it.
    pub fn draw(
        &mut self,
        scene: &SceneState,
        theme: &'static Theme,
        now: SystemTime,
        px: (u16, u16),
    ) -> &RgbBuffer {
        let ms = crate::anim::epoch_ms(now);
        let nearest = (plan::filled(scene).into_iter()).min_by_key(|f| f.abs_diff(self.selected));
        self.selected = nearest.unwrap_or(self.selected);
        let plan = Plan::of(scene, &mut self.seating, &mut self.span, px);
        let art = (&*self.pack, theme);

        let street = plan.street();
        let (tones, sky_moved) = self.backdrop.update(art, now, (px, street));
        let walls_moved = self.shell.update(&plan, &tones, art);
        if sky_moved || walls_moved {
            if (self.still.width(), self.still.height()) != px {
                self.still = self.backdrop.pixels().clone();
            }
            self.shell.over(self.backdrop.pixels(), &mut self.still);
        }
        if (self.picture.width(), self.picture.height()) == px {
            (self.picture.as_mut_slice()).copy_from_slice(self.still.as_slice());
        } else {
            self.picture = self.still.clone();
        }
        let buf = &mut self.picture;
        self.backdrop.rain(buf, &self.shell, (now, theme), street);

        self.people.evict(scene);
        climbers::draw(buf, &plan, scene, now);
        self.elevator.draw(buf, &plan, self.selected, ms);
        live::server_room(buf, &plan, (scene, theme), ms);
        let mood = |id: AgentId| -> Option<Mood> {
            let agent = scene.agents.get(&id)?;
            Some(Mood::of(agent, scene.signals.agents.get(&id), theme, ms))
        };
        let (stature, name_over) = (plan.fit.stature, plan.fit.name_over);
        let turns = turns(scene, ms);
        let turn_of = |id: AgentId| turns.iter().find(|turn| turn.id == id).copied();
        // A light over one desk is its own: whoever sits beside it, on another
        // session or another project, keeps the room's.
        for room in plan.storeys.iter().flat_map(|storey| &storey.rooms) {
            for (id, x) in room.sitters() {
                let bay = room.bay(x, plan.fit);
                match (turn_of(id), mood(id)) {
                    (Some(turn), _) => {
                        let first = turns.first() == Some(&turn);
                        live::call(buf, bay, turn, first, ms);
                    }
                    (None, Some(mood)) if mood.act == Act::Forgotten => live::unlit(buf, bay),
                    (None, Some(mood)) if mood.lost => live::trouble(buf, bay),
                    _ => {}
                }
            }
        }
        let mut trays = BTreeMap::new();
        for room in plan.storeys.iter().flat_map(|storey| &storey.rooms) {
            let floor = room.at.bottom();
            let tray = stature.tray();
            for (id, x) in room.sitters() {
                let (Some(agent), Some(mood)) = (scene.agents.get(&id), mood(id)) else {
                    continue;
                };
                let sitter = Sitter {
                    agent,
                    mood,
                    stature,
                    at: (x, floor),
                };
                self.people.draw(buf, art, &sitter, ms);
                trays.insert(id, (x + tray.0, floor - tray.1));
                if mood.failing {
                    let vent = stature.vent();
                    let rise = live::smoke_room(room, name_over, (stature, floor));
                    let wide = if stature == plan::Stature::Full { 3 } else { 2 };
                    let ms = ms + id.raw() % 1_000;
                    live::smoke(buf, (x + vent.0, floor - vent.1), (rise, wide), ms);
                }
            }
            let calls = room.more.iter().any(|&id| turn_of(id).is_some());
            live::more(buf, room, theme, calls);
            let end = room.at.right() - ink::GLYPH_W;
            trays.extend(room.more.iter().map(|&id| (id, (end, floor - tray.1))));
        }
        let mut counts = Counts {
            offline: self.offline,
            ..Counts::default()
        };
        for id in plan::present(scene).map(|agent| agent.agent_id) {
            match mood(id) {
                Some(mood) if mood.stuck() => counts.stuck += 1,
                Some(Mood {
                    act: Act::Works(_) | Act::Waits,
                    ..
                }) => counts.working += 1,
                _ => {}
            }
        }
        let cups = live::cups(&scene.signals, now);
        let next = turns.first().and_then(|turn| {
            let project = scene.project_of(scene.agents.get(&turn.id)?);
            Some(live::Next {
                turn: *turn,
                project: plan::name_of(project.as_ref()).to_owned(),
                others: turns.len() - 1,
            })
        });
        live::roof(buf, &plan, (counts, next.as_ref(), cups), ms);
        live::chosen(buf, &plan, self.selected);
        (self.props).notes(buf, &scene.signals, &trays, ms);
        self.plan = Some(plan);
        &self.picture
    }

    /// Selects the next storey with anyone in it, `up` or down; whether there
    /// was one.
    pub fn steer(&mut self, up: bool, scene: &SceneState) -> bool {
        let filled = plan::filled(scene);
        let next = if up {
            filled.range(self.selected + 1..).next()
        } else {
            filled.range(..self.selected).next_back()
        };
        if let Some(&floor) = next {
            self.selected = floor;
        }
        next.is_some()
    }

    /// Selects storey `floor`, 0 the ground floor.
    pub fn select(&mut self, floor: usize) {
        self.selected = floor;
    }

    /// The storey selected.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The storey at pixel `(x, y)` of the last picture.
    pub fn floor_at(&self, x: u16, y: u16) -> Option<usize> {
        (self.plan.as_ref()?).floor_at(i32::from(x), i32::from(y))
    }
}
