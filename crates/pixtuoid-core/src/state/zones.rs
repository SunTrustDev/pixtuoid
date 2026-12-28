//! Seating by project: each project holds a zone of neighbouring desk pods, with
//! room to grow in, and its subagents sit by whoever dispatched them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::{AgentSlot, FloorDesk, MAX_FLOORS, SceneState};
use crate::id::AgentId;

/// Desks in a pod, the unit a zone is made of: a floor's desks are numbered pod
/// by pod.
pub const POD_DESKS: usize = 4;

/// The pods a project is given when its first agent arrives, on floors of
/// [`ROOMY_FLOOR`] pods; one on smaller floors, where a reserve would leave each
/// project alone on a floor.
const ZONE_PODS: usize = 2;
const ROOMY_FLOOR: usize = 4;

/// How many zone colours there are before one repeats.
pub const ZONE_HUES: usize = 8;

/// A pod of desks on one floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FloorPod {
    /// The floor, `0..MAX_FLOORS`.
    pub floor: usize,
    /// The pod's index on that floor.
    pub index: usize,
}

impl FloorPod {
    /// The pod `desk` stands in.
    pub fn of(desk: FloorDesk) -> Self {
        Self {
            floor: desk.floor,
            index: desk.index.0 / POD_DESKS,
        }
    }

    fn desks(self, capacities: &[usize; MAX_FLOORS]) -> impl Iterator<Item = FloorDesk> + use<> {
        let first = self.index * POD_DESKS;
        let end = capacities[self.floor].min(first + POD_DESKS);
        (first..end).map(move |index| FloorDesk::new(self.floor, index))
    }

    fn distance(self, other: Self) -> (usize, usize) {
        (
            self.floor.abs_diff(other.floor),
            self.index.abs_diff(other.index),
        )
    }
}

/// The desks a project holds, those it has yet to fill among them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zone {
    /// The project's name.
    #[serde(with = "super::arc_str_serde")]
    pub project: Arc<str>,
    /// Which of the [`ZONE_HUES`] colours it is drawn in.
    pub hue: usize,
    /// Its pods, in the order it took them.
    pub pods: Vec<FloorPod>,
}

/// The seating while it is worked out.
struct Seating<'a> {
    capacities: [usize; MAX_FLOORS],
    zones: &'a mut Vec<Zone>,
    /// Each project's agents that hold a desk or want one.
    sizes: BTreeMap<Arc<str>, usize>,
    taken: BTreeSet<FloorDesk>,
}

impl Seating<'_> {
    fn pods(&self, floor: usize) -> impl Iterator<Item = FloorPod> + use<> {
        (0..self.capacities[floor].div_ceil(POD_DESKS)).map(move |index| FloorPod { floor, index })
    }

    /// The fewest pods a project holds.
    fn reserve(&self) -> usize {
        let widest = self
            .capacities
            .iter()
            .max()
            .map_or(0, |desks| desks.div_ceil(POD_DESKS));
        if widest >= ROOMY_FLOOR { ZONE_PODS } else { 1 }
    }

    fn size(&self, project: &str) -> usize {
        self.sizes.get(project).copied().unwrap_or(0)
    }

    fn vacant(&self, pod: FloorPod) -> bool {
        pod.desks(&self.capacities)
            .all(|desk| !self.taken.contains(&desk))
    }

    /// Nobody sits there and no project with an agent holds it.
    fn free(&self, pod: FloorPod) -> bool {
        self.vacant(pod)
            && !self
                .zones
                .iter()
                .any(|zone| zone.pods.contains(&pod) && self.size(&zone.project) > 0)
    }

    fn zone(&self, project: &str) -> Option<&Zone> {
        self.zones.iter().find(|zone| *zone.project == *project)
    }

    /// Give `pods` to `project`, taking them from whoever held them.
    fn give(&mut self, project: &Arc<str>, pods: &[FloorPod]) {
        for zone in self.zones.iter_mut() {
            zone.pods.retain(|pod| !pods.contains(pod));
        }
        self.zones
            .retain(|zone| !zone.pods.is_empty() || zone.project == *project);
        if let Some(zone) = self.zones.iter_mut().find(|zone| zone.project == *project) {
            zone.pods.extend_from_slice(pods);
            return;
        }
        let hue = (0..ZONE_HUES)
            .find(|hue| self.zones.iter().all(|zone| zone.hue != *hue))
            .unwrap_or(self.zones.len() % ZONE_HUES);
        self.zones.push(Zone {
            project: Arc::clone(project),
            hue,
            pods: pods.to_vec(),
        });
    }

    /// The first `want` free pods in a row, on the first floor `on` allows that
    /// has them, all but a desk of them there; a floor smaller than that offers
    /// all it has.
    fn free_run(&self, want: usize, on: impl Fn(usize) -> bool) -> Option<Vec<FloorPod>> {
        (0..MAX_FLOORS)
            .filter(|&floor| on(floor))
            .find_map(|floor| {
                let pods: Vec<FloorPod> = self.pods(floor).collect();
                let want = want.min(pods.len()).max(1);
                pods.windows(want)
                    .find(|run| {
                        let desks = run.iter().flat_map(|pod| pod.desks(&self.capacities));
                        run.iter().all(|&pod| self.free(pod))
                            && desks.count() >= (want * POD_DESKS - 1).min(self.capacities[floor])
                    })
                    .map(<[_]>::to_vec)
            })
    }

    /// The nearest pod to `home` on its floor that `project` can have without
    /// moving anyone: a free one, else one a neighbour reserved and hasn't
    /// filled, the smallest neighbour's first.
    fn spare_beside(&self, project: &str, home: FloorPod) -> Option<FloorPod> {
        let near = |pod: &FloorPod| pod.distance(home);
        self.pods(home.floor)
            .filter(|&pod| self.free(pod))
            .min_by_key(near)
            .or_else(|| self.unfilled(project, |pod| pod.floor == home.floor, home))
    }

    fn unfilled(
        &self,
        project: &str,
        on: impl Fn(&FloorPod) -> bool,
        home: FloorPod,
    ) -> Option<FloorPod> {
        self.zones
            .iter()
            .filter(|zone| *zone.project != *project)
            .flat_map(|zone| zone.pods.iter().map(move |&pod| (zone, pod)))
            .filter(|(_, pod)| on(pod) && self.vacant(*pod))
            .min_by_key(|(zone, pod)| (self.size(&zone.project), pod.distance(home)))
            .map(|(_, pod)| pod)
    }

    /// The smallest project on `home`'s floor that is smaller than `project` and
    /// has somewhere else to go, with where it goes.
    fn makes_way(&self, project: &str, home: FloorPod) -> Option<(Arc<str>, Vec<FloorPod>)> {
        let mut others: Vec<&Zone> = (self.zones.iter())
            .filter(|zone| zone.pods.iter().any(|pod| pod.floor == home.floor))
            .filter(|zone| (1..self.size(project)).contains(&self.size(&zone.project)))
            .collect();
        others.sort_by_key(|zone| (self.size(&zone.project), Arc::clone(&zone.project)));
        others.into_iter().find_map(|zone| {
            let size = self.size(&zone.project);
            let fits = size.div_ceil(POD_DESKS);
            let elsewhere = |floor| floor != home.floor;
            let run = (self.free_run(fits.max(self.reserve()), elsewhere))
                .into_iter()
                .chain(self.free_run(fits, elsewhere))
                .find(|run| {
                    let desks = run.iter().flat_map(|pod| pod.desks(&self.capacities));
                    desks.count() >= size
                })?;
            Some((Arc::clone(&zone.project), run))
        })
    }

    /// Room for one more of `project`; the project that moved for it, a smaller
    /// one or itself, if one had to.
    fn grow(&mut self, project: &Arc<str>) -> Option<Arc<str>> {
        let Some(home) = self
            .zone(project)
            .and_then(|zone| zone.pods.first().copied())
        else {
            let want = self.size(project).div_ceil(POD_DESKS).max(self.reserve());
            let start = FloorPod { floor: 0, index: 0 };
            let pods = (self.free_run(want, |_| true))
                .or_else(|| self.free_run(1, |_| true))
                .or_else(|| self.unfilled(project, |_| true, start).map(|pod| vec![pod]));
            if let Some(pods) = pods {
                self.give(project, &pods);
            }
            return None;
        };
        if let Some(pod) = self.spare_beside(project, home) {
            self.give(project, &[pod]);
            return None;
        }
        if let Some((smaller, to)) = self.makes_way(project, home) {
            let left: Vec<FloorPod> = (self.zone(&smaller).into_iter())
                .flat_map(|zone| zone.pods.iter().copied())
                .collect();
            let next = (left.iter().copied())
                .filter(|pod| pod.floor == home.floor)
                .min_by_key(|pod| pod.distance(home));
            if let Some(zone) = self.zones.iter_mut().find(|zone| zone.project == smaller) {
                zone.pods.clear();
            }
            self.give(&smaller, &to);
            self.give(project, next.as_slice());
            return Some(smaller);
        }
        // Rather than split over two floors, all of it moves to one with room.
        let size = self.size(project);
        let whole = self
            .free_run(size.div_ceil(POD_DESKS), |_| true)
            .filter(|run| {
                let desks = run.iter().flat_map(|pod| pod.desks(&self.capacities));
                desks.count() >= size
            });
        if let Some(run) = whole {
            if let Some(zone) = self.zones.iter_mut().find(|zone| zone.project == *project) {
                zone.pods.clear();
            }
            self.give(project, &run);
            return Some(Arc::clone(project));
        }
        let pod = (self
            .free_run(1, |_| true)
            .and_then(|run| run.first().copied()))
        .or_else(|| self.unfilled(project, |_| true, home));
        if let Some(pod) = pod {
            self.give(project, &[pod]);
        }
        None
    }

    /// The free desk of `project`'s zone nearest `lead`'s; without a lead, one in
    /// its fullest pod with room, so a project's sessions sit together.
    fn desk(&self, project: &str, lead: Option<FloorDesk>) -> Option<FloorDesk> {
        let zone = self.zone(project)?;
        let free = |pod: FloorPod| {
            pod.desks(&self.capacities)
                .filter(|desk| !self.taken.contains(desk))
        };
        match lead {
            Some(lead) => (zone.pods.iter().flat_map(|&pod| free(pod))).min_by_key(|desk| {
                (
                    FloorPod::of(*desk).distance(FloorPod::of(lead)),
                    desk.index.0.abs_diff(lead.index.0),
                )
            }),
            None => {
                let sitting = |pod: FloorPod| {
                    pod.desks(&self.capacities)
                        .filter(|desk| self.taken.contains(desk))
                        .count()
                };
                (zone.pods.iter())
                    .filter_map(|&pod| Some((sitting(pod), free(pod).next()?)))
                    .min_by_key(|(sitting, _)| std::cmp::Reverse(*sitting))
                    .map(|(_, desk)| desk)
            }
        }
    }

    /// The first free desk no project holds, else the first free desk.
    fn any_desk(&self) -> Option<FloorDesk> {
        let free = |desk: &FloorDesk| !self.taken.contains(desk);
        let desks = || (0..MAX_FLOORS).flat_map(|floor| self.pods(floor));
        (desks().filter(|&pod| self.free(pod)))
            .chain(desks())
            .flat_map(|pod| pod.desks(&self.capacities))
            .find(free)
    }
}

impl SceneState {
    /// Each project's zone; none while no agent names its project.
    pub fn zones(&self) -> &[Zone] {
        &self.zones
    }

    /// Take `other`'s zones on `floor`: the per-floor projection's.
    #[doc(hidden)]
    pub fn clone_zones_from(&mut self, other: &Self, floor: usize) {
        self.zones = (other.zones.iter())
            .filter_map(|zone| {
                let pods: Vec<FloorPod> = (zone.pods.iter().copied())
                    .filter(|pod| pod.floor == floor)
                    .collect();
                (!pods.is_empty()).then(|| Zone {
                    pods,
                    ..zone.clone()
                })
            })
            .collect();
    }

    /// The project `slot` works for: its dispatcher's, whose errand it runs,
    /// else its own.
    pub fn project_of(&self, slot: &AgentSlot) -> Option<Arc<str>> {
        let mut project = slot.project.clone();
        let mut at = slot;
        // Links never close a cycle, but a peer's line is not ours to trust.
        for _ in 0..self.agents.len() {
            let Some(lead) = at.parent_id.and_then(|id| self.agents.get(&id)) else {
                break;
            };
            project = lead.project.clone().or(project);
            at = lead;
        }
        project
    }

    pub(super) fn seats_by_project(&self) -> bool {
        self.agents.values().any(|slot| slot.project.is_some())
    }

    /// [`Self::seat_unseated`] where agents name their project.
    pub(super) fn seat_projects(
        &mut self,
        holds: impl Fn(&AgentSlot) -> bool,
        arrival: impl Fn(&AgentSlot) -> Option<SystemTime>,
    ) {
        let projects: BTreeMap<AgentId, Arc<str>> = (self.agents.values())
            .filter_map(|slot| Some((slot.agent_id, self.project_of(slot)?)))
            .collect();
        let seated = |slot: &AgentSlot| slot.desk.is_some() && holds(slot);
        let mut sizes = BTreeMap::new();
        for slot in self.agents.values() {
            if (seated(slot) || slot.exiting_at.is_none())
                && let Some(project) = projects.get(&slot.agent_id)
            {
                *sizes.entry(Arc::clone(project)).or_insert(0) += 1;
            }
        }
        let mut waiting: Vec<(SystemTime, AgentId)> = (self.agents.values())
            .filter(|slot| slot.desk.is_none() && slot.claims_a_desk())
            .map(|slot| (slot.created_at, slot.agent_id))
            .collect();
        waiting.sort_unstable();

        let mut zones = std::mem::take(&mut self.zones);
        let mut seating = Seating {
            capacities: self.floor_capacities,
            taken: (self.agents.values())
                .filter(|slot| holds(slot))
                .filter_map(|slot| slot.desk)
                .collect(),
            zones: &mut zones,
            sizes,
        };
        // A zone that grew gives back what it no longer fills.
        let reserve = seating.reserve();
        for at in 0..seating.zones.len() {
            while let Some(&pod) = seating.zones[at]
                .pods
                .get(reserve..)
                .and_then(|extra| extra.iter().rfind(|&&pod| seating.vacant(pod)))
            {
                seating.zones[at].pods.retain(|&held| held != pod);
            }
        }

        let mut waiting = std::collections::VecDeque::from(waiting);
        while let Some((_, id)) = waiting.pop_front() {
            // A subagent can be read before its lead, who then sits by it.
            let lead = (self.agents[&id].parent_id)
                .and_then(|lead| self.agents.get(&lead)?.desk)
                .or_else(|| {
                    (self.agents.values())
                        .filter(|slot| slot.parent_id == Some(id))
                        .find_map(|slot| slot.desk)
                });
            let desk = projects.get(&id).and_then(|project| {
                seating.desk(project, lead).or_else(|| {
                    if let Some(moved) = seating.grow(project) {
                        for slot in self.agents.values_mut() {
                            if slot.exiting_at.is_none()
                                && projects.get(&slot.agent_id) == Some(&moved)
                                && let Some(left) = slot.desk.take()
                            {
                                seating.taken.remove(&left);
                                waiting.push_back((slot.created_at, slot.agent_id));
                            }
                        }
                    }
                    seating.desk(project, lead)
                })
            });
            let Some(desk) = desk.or_else(|| seating.any_desk()) else {
                continue;
            };
            seating.taken.insert(desk);
            if let Some(slot) = self.agents.get_mut(&id) {
                slot.desk = Some(desk);
                slot.arrived_at = arrival(slot);
            }
        }
        self.zones = zones;
    }

    /// Drop what `floor_capacities` no longer has room for, and everyone's desk
    /// where seating them afresh fills fewer floors: a wider view gathers the
    /// projects a narrow one had spread out.
    pub(super) fn refit_zones(&mut self) {
        let capacities = self.floor_capacities;
        for zone in &mut self.zones {
            zone.pods
                .retain(|pod| pod.desks(&capacities).next().is_some());
        }
        self.zones.retain(|zone| !zone.pods.is_empty());
        if !self.seats_by_project() {
            return;
        }
        let floors = |scene: &Self| {
            let desks = scene.agents.values().filter_map(|slot| slot.desk);
            desks.map(|desk| desk.floor).max()
        };
        let mut kept = self.clone();
        kept.seat_projects(|_| true, |_| None);
        let mut afresh = self.clone();
        afresh.unseat_all();
        afresh.seat_projects(|_| true, |_| None);
        if floors(&afresh) < floors(&kept) {
            self.unseat_all();
        }
    }

    fn unseat_all(&mut self) {
        self.zones.clear();
        for slot in self.agents.values_mut() {
            slot.desk = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn office(capacity: usize) -> SceneState {
        SceneState::uniform(capacity)
    }

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    /// Seat one more agent of `project`, the `n`th to arrive.
    fn arrive(s: &mut SceneState, n: u64, project: &str, lead: Option<AgentId>) -> AgentId {
        let id = AgentId::from_transcript_path(&format!("/p/{n}.jsonl"));
        let mut slot = crate::state::tests::make_slot(id, 0);
        slot.desk = None;
        slot.created_at = at(n);
        slot.project = Some(Arc::from(project));
        slot.parent_id = lead;
        s.agents.insert(id, slot);
        s.seat_unseated(|_| true, |_| Some(at(n)));
        id
    }

    fn pod(s: &SceneState, id: AgentId) -> FloorPod {
        FloorPod::of(s.agents[&id].desk.expect("seated"))
    }

    fn floors(s: &SceneState, project: &str) -> BTreeSet<usize> {
        (s.agents.values())
            .filter(|slot| slot.project.as_deref() == Some(project))
            .map(|slot| slot.desk.expect("seated").floor)
            .collect()
    }

    fn no_desk_twice(s: &SceneState) {
        let desks: Vec<_> = s.agents.values().filter_map(|slot| slot.desk).collect();
        assert_eq!(desks.iter().collect::<BTreeSet<_>>().len(), desks.len());
    }

    #[test]
    fn projects_of_seven_get_a_floor_each_however_they_arrive() {
        let mut s = office(12);
        for n in 0..21 {
            arrive(&mut s, n, ["a", "b", "c"][n as usize % 3], None);
        }
        let all: Vec<_> = (["a", "b", "c"].iter()).map(|p| floors(&s, p)).collect();
        assert!(all.iter().all(|on| on.len() == 1), "{all:?}");
        assert_eq!(all.iter().flatten().collect::<BTreeSet<_>>().len(), 3);
        no_desk_twice(&s);
    }

    /// One session each takes a pod, not a floor.
    #[test]
    fn small_projects_share_a_small_floor() {
        let mut s = office(12);
        for n in 0..6 {
            arrive(&mut s, n, ["a", "b", "c", "d", "e", "f"][n as usize], None);
        }
        let on = |floor| {
            (s.agents.values())
                .filter(|a| a.desk.unwrap().floor == floor)
                .count()
        };
        assert_eq!((on(0), on(1), on(2)), (3, 3, 0));
    }

    /// The equal of its neighbours has no smaller one to send away.
    #[test]
    fn a_project_without_room_to_grow_moves_whole() {
        let mut s = office(12);
        for n in 0..9 {
            arrive(&mut s, n, if n < 4 { "a" } else { "b" }, None);
        }
        assert_eq!(floors(&s, "a"), floors(&s, "b"));
        arrive(&mut s, 9, "a", None);
        assert_eq!(floors(&s, "a"), [1].into());
        assert_eq!(floors(&s, "b"), [0].into());
        no_desk_twice(&s);
    }

    #[test]
    fn a_growing_project_fills_its_zone_without_moving_anyone() {
        let mut s = office(16);
        let first = arrive(&mut s, 0, "a", None);
        arrive(&mut s, 1, "b", None);
        let desk = s.agents[&first].desk;
        for n in 2..13 {
            arrive(&mut s, n, "a", None);
        }
        assert_eq!(s.agents[&first].desk, desk);
        assert_eq!(floors(&s, "a"), [0].into());
        assert_eq!(floors(&s, "b"), [0].into());
    }

    /// Two projects share a full floor; the bigger one outgrows its half.
    #[test]
    fn the_smaller_project_makes_way_and_the_growing_one_stays() {
        let mut s = office(16);
        let small: Vec<_> = (0..5).map(|n| arrive(&mut s, n, "small", None)).collect();
        let big: Vec<_> = (5..13).map(|n| arrive(&mut s, n, "big", None)).collect();
        let before: Vec<_> = big.iter().map(|id| s.agents[id].desk).collect();
        assert_eq!(floors(&s, "small"), floors(&s, "big"));
        let last = arrive(&mut s, 13, "big", None);
        let after: Vec<_> = big.iter().map(|id| s.agents[id].desk).collect();
        assert_eq!(before, after);
        assert_eq!(pod(&s, last).floor, 0);
        assert_eq!(floors(&s, "small"), [1].into());
        assert!(
            small
                .iter()
                .all(|id| s.agents[id].arrived_at == Some(at(13)))
        );
        no_desk_twice(&s);
    }

    #[test]
    fn a_neighbours_unfilled_reserve_goes_before_anyone_moves() {
        let mut s = office(16);
        let small = arrive(&mut s, 0, "small", None);
        let desk = s.agents[&small].desk;
        for n in 1..10 {
            arrive(&mut s, n, "big", None);
        }
        assert_eq!(s.agents[&small].desk, desk);
        assert_eq!(floors(&s, "big"), [0].into());
    }

    #[test]
    fn a_subagent_sits_in_its_leads_pod_and_zone_whatever_its_own_folder() {
        let mut s = office(12);
        let leads: Vec<_> = (0..5).map(|n| arrive(&mut s, n, "a", None)).collect();
        assert_ne!(pod(&s, leads[0]), pod(&s, leads[4]), "premise: two pods");
        let child = arrive(&mut s, 5, "elsewhere", Some(leads[4]));
        assert_eq!(pod(&s, child), pod(&s, leads[4]));
        assert_eq!(s.zones().len(), 1);
    }

    /// A project's sessions fill one pod before they open the next, and one
    /// that comes when a desk has freed up takes it.
    #[test]
    fn a_projects_sessions_sit_together() {
        let mut s = office(12);
        let first = arrive(&mut s, 0, "a", None);
        arrive(&mut s, 1, "b", None);
        let rest: Vec<_> = (2..5).map(|n| arrive(&mut s, n, "a", None)).collect();
        assert!(rest.iter().all(|&id| pod(&s, id) == pod(&s, first)));
        let fifth = arrive(&mut s, 5, "a", None);
        assert_ne!(pod(&s, fifth), pod(&s, first), "the pod is full");
        s.agents.remove(&rest[0]);
        let late = arrive(&mut s, 6, "a", None);
        assert_eq!(pod(&s, late), pod(&s, first));
        no_desk_twice(&s);
    }

    #[test]
    fn a_lead_read_after_its_subagent_sits_by_it() {
        let mut s = office(12);
        let lead = AgentId::from_transcript_path("/p/1.jsonl");
        let child = arrive(&mut s, 0, "a", Some(lead));
        assert_eq!(arrive(&mut s, 1, "a", None), lead);
        assert_eq!(pod(&s, lead), pod(&s, child));
    }

    #[test]
    fn a_full_building_still_seats_everyone_it_can() {
        let mut s = office(4);
        for n in 0..45 {
            arrive(&mut s, n, &format!("p{}", n % 15), None);
        }
        let seated = s.agents.values().filter(|slot| slot.desk.is_some());
        assert_eq!(seated.count(), 40);
        no_desk_twice(&s);
    }

    #[test]
    fn a_wider_view_gathers_the_projects_and_a_resize_that_saves_no_floor_moves_no_one() {
        let mut s = office(12);
        for n in 0..6 {
            arrive(&mut s, n, ["a", "b", "c"][n as usize % 3], None);
        }
        let desks = |s: &SceneState| -> Vec<_> { s.agents.values().map(|a| a.desk).collect() };
        let before = desks(&s);
        s.set_capacities([13; MAX_FLOORS], at(50));
        assert_eq!(desks(&s), before);
        s.set_capacities([48; MAX_FLOORS], at(60));
        for project in ["a", "b", "c"] {
            assert_eq!(floors(&s, project), [0].into());
        }
        s.set_capacities([12; MAX_FLOORS], at(70));
        for project in ["a", "b", "c"] {
            assert_eq!(floors(&s, project).len(), 1);
        }
        no_desk_twice(&s);
    }

    #[test]
    fn a_project_back_after_a_break_finds_its_zone() {
        let mut s = office(12);
        arrive(&mut s, 0, "a", None);
        let b = arrive(&mut s, 1, "b", None);
        let zone = s.zones()[1].clone();
        s.agents.remove(&b);
        s.seat_unseated(|_| true, |_| None);
        arrive(&mut s, 2, "b", None);
        assert_eq!(s.zones()[1], zone);
    }
}
