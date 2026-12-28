//! Errands: the walks people take for what they really wrote to each other. A
//! lead walks over to the helper it wrote to, a helper to its lead, and a group
//! that talks among itself meets in the meeting room.
//!
//! [`plan`] decides them once a step from the signals, the clock and who is
//! free; `pose`'s errand arm then walks them on the walk legs every other walk
//! uses.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, SystemTime};

use pixtuoid_core::AgentId;
use pixtuoid_core::signals::{Signals, Talk, WaitKind};
use pixtuoid_core::state::{ActivityState, AgentSlot, SceneState};

use super::{
    LegPlan, Planner, Settle, WalkLeg, WalkState, WanderKind, WanderPhase, WanderTarget,
    snapshot_leg_profile,
};
use crate::anim::{elapsed_ms, epoch_ms};
use crate::chitchat::Words;
use crate::layout::{
    CHARACTER_SPRITE_H, CHARACTER_SPRITE_W, HomeDesk, Point, SceneLayout, WaypointKind,
    desk_walk_anchor_facing,
};
use crate::physics::{LegProgress, WalkIntent, walk_arrived, walk_progress};
use crate::pose::{PoseHistory, desk_leg_endpoint, waypoint_target};
use crate::walkable::WalkableMask;

mod post;
use post::Post;

/// How long after a message its writer gets up: a broadcast's messages land
/// within it, so its writer calls the meeting instead of visiting the first.
const VISIT_DELAY_MS: u64 = 2_000;
/// How old a message may be for its writer to still set off about it.
const TALK_FRESH_MS: u64 = 30_000;
/// How long a visitor stands at a desk.
const VISIT_STAY_MS: u64 = 8_000;
/// How long somebody back from an errand stays put before the next.
const REST_MS: u64 = 60_000;
/// The span whose messages make a group.
const MEETING_WINDOW_MS: u64 = 90_000;
/// How long a meeting outlasts its last message.
const MEETING_QUIET_MS: u64 = 30_000;
/// The longest a meeting lasts.
const MEETING_MAX_MS: u64 = 120_000;
/// The least of a meeting left for it to be worth the walk.
const MEETING_WORTH_MS: u64 = 15_000;
/// The least people who meet, and the least one writes to in a broadcast.
const MEETING_SIZE: usize = 3;

/// The columns between a host's seat and a visitor's feet: a figure's width and
/// a pixel of daylight, up to where it still stands by that desk.
const BESIDE_DX: std::ops::RangeInclusive<u16> = CHARACTER_SPRITE_W + 1..=2 * CHARACTER_SPRITE_W;
/// The rows a visitor may stand off its host's.
const BESIDE_DY: i16 = 4;

/// One errand under way.
#[derive(Debug, Clone)]
pub(crate) struct Errand {
    why: Why,
    /// Where it goes.
    pub(crate) target: WanderTarget,
    pub(crate) phase: ErrandPhase,
    /// What it says there, by its message's id.
    words: Option<(u64, Words)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    Visit { host: AgentId },
    Meeting(Meeting),
    Post(Post),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Meeting {
    room: usize,
    began: SystemTime,
    until: SystemTime,
}

#[derive(Debug, Clone)]
pub(crate) enum ErrandPhase {
    Going(ErrandLeg),
    There { since: SystemTime },
    Back(ErrandLeg),
}

/// A walk leg and the seat it rises off, if any.
#[derive(Debug, Clone)]
pub(crate) struct ErrandLeg {
    pub(crate) walk: WalkLeg,
    pub(crate) rise: Option<Point>,
}

impl ErrandLeg {
    /// How far along it is; `None` once arrived.
    pub(crate) fn progress(&self, now: SystemTime) -> Option<LegProgress> {
        let elapsed = elapsed_ms(now, self.walk.started_at);
        (!walk_arrived(&self.walk.profile, elapsed))
            .then(|| walk_progress(&self.walk.profile, elapsed))
    }

    pub(crate) fn ends_at(&self) -> SystemTime {
        let profile = &self.walk.profile;
        self.walk.started_at + Duration::from_millis(profile.duration_ms + profile.pause_ms)
    }
}

/// A walk to set off on: its way, pace and start.
#[derive(Clone, Copy)]
pub(crate) struct Departure {
    /// The floor cell it leaves from, and the seat it rises off first.
    pub(crate) from: (Point, Option<Point>),
    pub(crate) intent: WalkIntent,
    pub(crate) at: SystemTime,
}

/// What walks are planned with.
pub(crate) struct Way<'a, 'p> {
    pub(crate) mask: &'a WalkableMask,
    pub(crate) planner: &'a mut Planner<'p>,
}

impl Way<'_, '_> {
    fn leg(&mut self, id: AgentId, departure: Departure, to: (Point, Option<Point>)) -> ErrandLeg {
        let Departure {
            from: (from, rise),
            intent,
            at,
        } = departure;
        let plan = LegPlan {
            from,
            to: to.0,
            settle: Settle::from_pair(rise, to.1),
            intent,
        };
        ErrandLeg {
            walk: WalkLeg {
                started_at: at,
                profile: snapshot_leg_profile(self.planner, self.mask, id, plan),
                from,
            },
            rise,
        }
    }
}

impl Errand {
    /// When it leaves, there since `since`; `None` while it can't be told.
    pub(crate) fn leaves_at(&self, since: SystemTime) -> Option<SystemTime> {
        match self.why {
            Why::Visit { .. } => Some(since + Duration::from_millis(VISIT_STAY_MS)),
            Why::Meeting(meeting) => Some(meeting.until.max(since)),
            Why::Post(post) => post.leaves_at(since),
        }
    }

    fn post(&self) -> Option<Post> {
        match self.why {
            Why::Post(post) => Some(post),
            _ => None,
        }
    }

    /// Set off for `home`, a desk's [`desk_leg_endpoint`].
    pub(crate) fn turn_home(
        &mut self,
        id: AgentId,
        departure: Departure,
        home: (Point, Option<Point>),
        way: &mut Way<'_, '_>,
    ) {
        self.phase = ErrandPhase::Back(way.leg(id, departure, home));
    }

    /// Whether it is where it went.
    pub(crate) fn is_there(&self) -> bool {
        matches!(self.phase, ErrandPhase::There { .. })
    }

    /// Whether it is on its way out or there, so its spot is taken.
    pub(crate) fn is_out(&self) -> bool {
        !matches!(self.phase, ErrandPhase::Back(_))
    }

    /// What it says now: only once there, to whom it came to see.
    pub(crate) fn says(&self) -> Option<&Words> {
        let (_, words) = self.words.as_ref()?;
        self.is_there().then_some(words)
    }

    fn visits(&self) -> Option<AgentId> {
        match self.why {
            Why::Visit { host } if self.is_out() => Some(host),
            _ => None,
        }
    }

    fn attends(&self) -> Option<Meeting> {
        match self.why {
            Why::Meeting(meeting) if self.is_out() => Some(meeting),
            _ => None,
        }
    }

    fn say(&mut self, talk: &Talk) {
        if self.words.as_ref().is_none_or(|(id, _)| *id != talk.id) {
            self.words = Some((talk.id, Words::said(&talk.text)));
        }
    }
}

/// What a floor's errands are decided from.
#[derive(Clone, Copy)]
pub(crate) struct Floor<'a> {
    pub(crate) scene: &'a SceneState,
    pub(crate) layout: &'a SceneLayout,
    pub(crate) history: &'a PoseHistory,
    pub(crate) now: SystemTime,
}

type Walks = HashMap<AgentId, WalkState>;

impl<'a> Floor<'a> {
    fn signals(&self) -> &'a Signals {
        &self.scene.signals
    }

    /// `id`'s slot and desk, while it is on this floor to stay.
    fn seated(&self, id: AgentId) -> Option<(&'a AgentSlot, HomeDesk)> {
        let slot = self.scene.agents.get(&id)?;
        let desk = self.layout.home_desk_of(slot)?;
        slot.exiting_at.is_none().then_some((slot, desk))
    }

    fn waits_for_the_user(&self, slot: &AgentSlot) -> bool {
        matches!(slot.state, ActivityState::RequiresAction { .. })
            || (self.signals().agents.get(&slot.agent_id))
                .and_then(|a| a.wait.as_ref())
                .is_some_and(|wait| wait.kind == WaitKind::User)
    }

    fn age_ms(&self, at_ms: u64) -> Option<u64> {
        epoch_ms(self.now).checked_sub(at_ms)
    }

    /// The messages of the last [`MEETING_WINDOW_MS`] between two people here.
    fn recent(&self) -> Vec<&'a Talk> {
        (self.signals().talks.iter())
            .filter(|t| {
                (self.age_ms(t.at_ms)).is_some_and(|age| age < MEETING_WINDOW_MS)
                    && t.from != t.to
                    && self.seated(t.from).is_some()
                    && self.seated(t.to).is_some()
            })
            .collect()
    }

    /// Whether `id` may set off now: nothing holds it, it isn't mid-walk, and it
    /// rested since its last errand, unless it is still out on a visit.
    fn is_free(&self, id: AgentId, walks: &Walks) -> bool {
        let (Some((slot, _)), Some(walk)) = (self.seated(id), walks.get(&id)) else {
            return false;
        };
        let rested = match &walk.errand {
            Some(errand) => {
                (errand.visits().is_some() || errand.post().is_some()) && errand.is_there()
            }
            None => (walk.errand_home_at).is_none_or(|at| elapsed_ms(self.now, at) >= REST_MS),
        };
        rested
            && walk.walk_path.is_none()
            && walk.lifted.is_none()
            && !self.waits_for_the_user(slot)
    }

    /// Whether `id` sits at its desk with nowhere to go.
    fn is_home(&self, id: AgentId, walks: &Walks) -> bool {
        self.history.last_drawn(id).is_none()
            && (walks.get(&id)).is_some_and(|w| w.lifted.is_none() && w.errand.is_none())
    }

    /// Where `walk`'s agent, at rest, leaves from: a seat's own floor cell, so
    /// nobody walks through what they sat on.
    fn origin(&self, id: AgentId, walk: &WalkState, desk: HomeDesk) -> (Point, Option<Point>) {
        let Some(at) = self.history.last_drawn(id) else {
            return desk_leg_endpoint(desk, self.layout);
        };
        let targets = [
            walk.errand.as_ref().map(|e| e.target),
            Some(walk.wander.target),
        ];
        (targets.into_iter().flatten())
            .find(|t| t.kind.seat() == Some(at))
            .map_or((at, None), |t| (t.dest, Some(at)))
    }

    fn set_off(
        &self,
        id: AgentId,
        (why, target): (Why, WanderTarget),
        walks: &mut Walks,
        planner: &mut Planner<'_>,
    ) {
        let (Some((_, desk)), Some(walk)) = (self.seated(id), walks.get_mut(&id)) else {
            return;
        };
        let departure = Departure {
            from: self.origin(id, walk, desk),
            intent: WalkIntent::WanderOut,
            at: self.now,
        };
        let mut way = Way {
            mask: &self.layout.walkable,
            planner,
        };
        let leg = way.leg(id, departure, (target.dest, target.kind.seat()));
        walk.leave_wander(self.now);
        walk.errand = Some(Errand {
            why,
            target,
            phase: ErrandPhase::Going(leg),
            words: None,
        });
    }
}

/// Decide who sets off, who is called back and what is said, before the step
/// draws anybody.
pub(crate) fn plan(floor: Floor<'_>, walks: &mut Walks, planner: &mut Planner<'_>) {
    // Where the errands are real, a stroll for its own sake reads as one: nobody
    // takes any.
    if *floor.signals() != Signals::default() {
        for walk in walks.values_mut() {
            if walk.wander.phase == WanderPhase::Seated {
                walk.wander.phase_started_at = floor.now;
            }
        }
    }
    if *floor.signals() == Signals::default() && walks.values().all(|w| w.errand.is_none()) {
        return;
    }
    // Whoever left the floor left their errand on it.
    for (&id, walk) in walks.iter_mut() {
        if walk.errand.is_some() && floor.seated(id).is_none() {
            walk.errand = None;
        }
    }
    call_back(floor, walks, planner);
    if !planner.motion.motions_take_time() {
        return;
    }
    let recent = floor.recent();
    run_meetings(floor, &recent, walks);
    let groups = groups(floor, &recent);
    for group in &groups {
        call_meeting(floor, group, walks, planner);
    }
    visit(floor, &recent, &groups, walks, planner);
    post::man(floor, walks, planner);
}

/// Send home, from where it is, everybody whose errand lost its reason.
fn call_back(floor: Floor<'_>, walks: &mut Walks, planner: &mut Planner<'_>) {
    let still = !planner.motion.motions_take_time();
    for (&id, slot) in &floor.scene.agents {
        let Some(errand) = walks.get(&id).and_then(|w| w.errand.as_ref()) else {
            continue;
        };
        let Some((_, desk)) = floor.seated(id).filter(|_| errand.is_out()) else {
            continue;
        };
        let post = errand.post();
        let done = post.is_some_and(|post| !post.holds(floor, slot));
        // Whoever waits for the user does so at the door.
        let urgent = post != Some(Post::Door) && floor.waits_for_the_user(slot);
        let host_left = errand.visits().is_some_and(|host| {
            floor.seated(host).is_none()
                || (walks.get(&host)).is_none_or(|w| w.errand.is_some() || w.lifted.is_some())
        });
        // From one post it goes on to the next, not by its desk.
        let goes_on =
            done && errand.is_there() && Post::of(floor, slot).is_some_and(|(_, worth)| worth);
        if goes_on || !(still || urgent || host_left || done) {
            continue;
        }
        let Some(walk) = walks.get(&id) else { continue };
        let departure = Departure {
            from: floor.origin(id, walk, desk),
            intent: if urgent {
                WalkIntent::SnapBack
            } else {
                WalkIntent::WanderBack
            },
            at: floor.now,
        };
        let mut way = Way {
            mask: &floor.layout.walkable,
            planner,
        };
        if let Some(errand) = walks.get_mut(&id).and_then(|w| w.errand.as_mut()) {
            errand.turn_home(
                id,
                departure,
                desk_leg_endpoint(desk, floor.layout),
                &mut way,
            );
        }
    }
}

/// People who meet, and who sits at the head.
struct Group {
    head: AgentId,
    members: BTreeSet<AgentId>,
    last_ms: u64,
}

fn newest<'a>(talks: &[&'a Talk], keep: impl Fn(&Talk) -> bool) -> Option<&'a Talk> {
    (talks.iter().copied())
        .filter(|t| keep(t))
        .max_by_key(|t| (t.at_ms, t.id))
}

/// The groups talking now, nobody in two: each broadcast's writer and readers,
/// then each set of one project's agents whose words went all the way round.
fn groups(floor: Floor<'_>, recent: &[&Talk]) -> Vec<Group> {
    let people: BTreeSet<AgentId> = recent.iter().flat_map(|t| [t.from, t.to]).collect();
    if people.len() < MEETING_SIZE {
        return Vec::new();
    }
    let broadcasts = people.iter().filter_map(|&writer| {
        let readers: BTreeSet<AgentId> = (recent.iter())
            .filter(|t| t.from == writer)
            .map(|t| t.to)
            .collect();
        (readers.len() >= MEETING_SIZE).then(|| {
            let mut members = readers;
            members.insert(writer);
            (Some(writer), members)
        })
    });
    let exchanges = exchanges(floor, recent, &people)
        .into_iter()
        .map(|members| (None, members));
    let mut groups: Vec<Group> = Vec::new();
    for (head, members) in broadcasts.chain(exchanges) {
        let within = |t: &Talk| members.contains(&t.from) && members.contains(&t.to);
        let Some(last) = newest(recent, within) else {
            continue;
        };
        let live = (floor.age_ms(last.at_ms)).is_some_and(|age| age < MEETING_QUIET_MS);
        if live && groups.iter().all(|g| g.members.is_disjoint(&members)) {
            groups.push(Group {
                head: head.unwrap_or(last.from),
                members,
                last_ms: last.at_ms,
            });
        }
    }
    groups
}

/// Each set of at least [`MEETING_SIZE`] of one project's `people` where
/// everybody's words reached everybody, straight or through another.
fn exchanges(
    floor: Floor<'_>,
    recent: &[&Talk],
    people: &BTreeSet<AgentId>,
) -> Vec<BTreeSet<AgentId>> {
    let project = |id: AgentId| (floor.scene.agents.get(&id)).map(|s| floor.scene.project_of(s));
    let links: Vec<(AgentId, AgentId)> = (recent.iter())
        .map(|t| (t.from, t.to))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|&(from, to)| project(from) == project(to))
        .collect();
    let reach = |start: AgentId, back: bool| {
        let mut seen = BTreeSet::from([start]);
        let mut next = vec![start];
        while let Some(at) = next.pop() {
            for &(from, to) in &links {
                let (from, to) = if back { (to, from) } else { (from, to) };
                if from == at && seen.insert(to) {
                    next.push(to);
                }
            }
        }
        seen
    };
    let mut left = people.clone();
    let mut sets = Vec::new();
    while let Some(start) = left.pop_first() {
        let set: BTreeSet<AgentId> = (reach(start, false))
            .intersection(&reach(start, true))
            .copied()
            .collect();
        left.retain(|id| !set.contains(id));
        if set.len() >= MEETING_SIZE {
            sets.push(set);
        }
    }
    sets
}

/// Keep each meeting going while its people talk, its newest words over whoever
/// wrote them, and end one that lost its company.
fn run_meetings(floor: Floor<'_>, recent: &[&Talk], walks: &mut Walks) {
    for room in 0..floor.layout.meeting_rooms.len() {
        let (meeting, there) = attendance(room, walks);
        let Some(mut meeting) = meeting else { continue };
        let last = newest(recent, |t| there.contains(&t.from) && there.contains(&t.to));
        if there.len() < 2 {
            meeting.until = floor.now;
        } else if let Some(last) = last {
            meeting.until = (meeting.until).max(meeting_end(meeting.began, last.at_ms));
        }
        for id in there {
            let Some(errand) = walks.get_mut(&id).and_then(|w| w.errand.as_mut()) else {
                continue;
            };
            errand.why = Why::Meeting(meeting);
            match last {
                Some(last) if last.from == id => errand.say(last),
                Some(_) => errand.words = None,
                None => {}
            }
        }
    }
}

fn meeting_end(began: SystemTime, last_ms: u64) -> SystemTime {
    let quiet = SystemTime::UNIX_EPOCH + Duration::from_millis(last_ms + MEETING_QUIET_MS);
    quiet.min(began + Duration::from_millis(MEETING_MAX_MS))
}

/// The meeting in `room` and who is at it or on the way.
fn attendance(room: usize, walks: &Walks) -> (Option<Meeting>, BTreeSet<AgentId>) {
    let mut found = None;
    let mut there = BTreeSet::new();
    for (&id, walk) in walks {
        if let Some(meeting) = walk.errand.as_ref().and_then(Errand::attends)
            && meeting.room == room
        {
            found = Some(meeting);
            there.insert(id);
        }
    }
    (found, there)
}

/// Send `group` to a meeting room, or whoever of it is free now to the meeting
/// it already holds.
fn call_meeting(floor: Floor<'_>, group: &Group, walks: &mut Walks, planner: &mut Planner<'_>) {
    let attending = |id: &AgentId, walks: &Walks| {
        (walks.get(id)).is_some_and(|w| w.errand.as_ref().is_some_and(|e| e.attends().is_some()))
    };
    let mut coming: Vec<AgentId> = (group.members.iter().copied())
        .filter(|id| !attending(id, walks) && floor.is_free(*id, walks))
        .collect();
    // The head picks its seat first.
    coming.sort_by_key(|id| *id != group.head);
    if coming.is_empty() {
        return;
    }
    let rooms = 0..floor.layout.meeting_rooms.len();
    let held = rooms.clone().find_map(|room| {
        let (meeting, there) = attendance(room, walks);
        meeting.filter(|_| !there.is_disjoint(&group.members))
    });
    let meeting = held.or_else(|| {
        let (_, desk) = floor.seated(group.head)?;
        let taken = taken_seats(walks);
        let room = rooms.clone().find(|&room| {
            attendance(room, walks).0.is_none()
                && free_seats(floor.layout, room, desk, &taken).len() >= MEETING_SIZE
        })?;
        (coming.len() >= MEETING_SIZE && coming.first() == Some(&group.head)).then_some(Meeting {
            room,
            began: floor.now,
            until: floor.now,
        })
    });
    let Some(mut meeting) = meeting else { return };
    meeting.until = (meeting.until).max(meeting_end(meeting.began, group.last_ms));
    if meeting.until < floor.now + Duration::from_millis(MEETING_WORTH_MS) {
        return;
    }
    for id in coming {
        let Some((_, desk)) = floor.seated(id) else {
            continue;
        };
        let seat = pick_seat(floor.layout, meeting.room, (id == group.head, desk), walks);
        if let Some(target) = seat {
            floor.set_off(id, (Why::Meeting(meeting), target), walks, planner);
        }
    }
}

/// The seats somebody has or is on the way to, on the whole floor.
fn taken_seats(walks: &Walks) -> Vec<usize> {
    (walks.values().flat_map(claims))
        .filter_map(|target| match target.kind {
            WanderKind::Named { wp_idx, .. } => Some(wp_idx),
            WanderKind::Aimless => None,
        })
        .collect()
}

/// The seats of `room` but the `taken`, each as a trip there from `desk`; a seat
/// no way leads to is none.
fn free_seats(
    layout: &SceneLayout,
    room: usize,
    desk: HomeDesk,
    taken: &[usize],
) -> Vec<(usize, WanderTarget)> {
    (layout.waypoints.iter().enumerate())
        .filter(|(i, wp)| wp.room_id == Some(room) && !taken.contains(i))
        .filter_map(|(i, _)| Some((i, waypoint_target(layout, i, desk)?)))
        .collect()
}

/// A free seat of `room`: the head of the table for its `head`, else the one
/// furthest from whoever already sits there, so names and faces stay apart.
fn pick_seat(
    layout: &SceneLayout,
    room: usize,
    (head, desk): (bool, HomeDesk),
    walks: &Walks,
) -> Option<WanderTarget> {
    let taken = taken_seats(walks);
    let seats = &layout.waypoints;
    let apart = |i: usize| {
        (taken.iter().map(|&t| &seats[t]))
            .filter(|wp| wp.room_id == Some(room))
            .map(|wp| apart2(wp.pos, seats[i].pos))
            .min()
    };
    (free_seats(layout, room, desk, &taken).into_iter())
        .min_by_key(|&(i, _)| {
            let at_the_head = seats[i].kind == WaypointKind::MeetingChair;
            (head && !at_the_head, std::cmp::Reverse(apart(i)))
        })
        .map(|(_, target)| target)
}

/// Where `walk`'s agent goes or stands, besides its desk.
pub(super) fn claims(walk: &WalkState) -> impl Iterator<Item = WanderTarget> {
    let wander = (walk.wander.phase != WanderPhase::Seated).then_some(walk.wander.target);
    let errand = (walk.errand.as_ref())
        .filter(|e| e.is_out())
        .map(|e| e.target);
    wander.into_iter().chain(errand)
}

/// Whether `from` walks over to `to` about its own message: a lead to its
/// helper, a helper to its lead.
fn walks_over(from: &AgentSlot, to: &AgentSlot) -> bool {
    from.parent_id == Some(to.agent_id)
        || (from.parent_id.is_none() && to.parent_id == Some(from.agent_id))
}

/// Send each free writer beside the desk of whom it last wrote to.
fn visit(
    floor: Floor<'_>,
    recent: &[&Talk],
    groups: &[Group],
    walks: &mut Walks,
    planner: &mut Planner<'_>,
) {
    let writers: BTreeSet<AgentId> = recent.iter().map(|t| t.from).collect();
    for id in writers {
        let last = newest(recent, |t| {
            t.from == id
                && (floor.scene.agents.get(&t.from))
                    .zip(floor.scene.agents.get(&t.to))
                    .is_some_and(|(from, to)| walks_over(from, to))
        });
        let Some(last) = last else { continue };
        // On its way there already: it says the newest once it arrives.
        if let Some(errand) = (walks.get_mut(&id).and_then(|w| w.errand.as_mut()))
            .filter(|errand| errand.post().is_none() || !errand.is_there())
        {
            if errand.visits() == Some(last.to) && !errand.is_there() {
                errand.say(last);
            }
            continue;
        }
        let ripe = (floor.age_ms(last.at_ms))
            .is_some_and(|age| (VISIT_DELAY_MS..TALK_FRESH_MS).contains(&age));
        let visited =
            (walks.values()).any(|w| w.errand.as_ref().and_then(Errand::visits) == Some(id));
        if !ripe
            || visited
            || groups.iter().any(|g| g.members.contains(&id))
            || !floor.is_free(id, walks)
            || !floor.is_home(last.to, walks)
        {
            continue;
        }
        let (Some((_, desk)), Some(walk)) = (floor.seated(last.to), walks.get(&id)) else {
            continue;
        };
        let Some((_, own)) = floor.seated(id) else {
            continue;
        };
        let from = floor.origin(id, walk, own).0;
        let Some(dest) = beside_desk(floor.layout, desk, from, &(id, walks)) else {
            continue;
        };
        let target = WanderTarget {
            dest,
            kind: WanderKind::Aimless,
        };
        let why = Why::Visit { host: last.to };
        floor.set_off(id, (why, target), walks, planner);
        if let Some(errand) = walks.get_mut(&id).and_then(|w| w.errand.as_mut()) {
            errand.say(last);
        }
    }
}

fn apart2(a: Point, b: Point) -> u32 {
    let (dx, dy) = (u32::from(a.x.abs_diff(b.x)), u32::from(a.y.abs_diff(b.y)));
    dx * dx + dy * dy
}

/// Where a visitor from `from` stands beside `host`'s seat: open floor nothing
/// paints over, clear of every seat and of whoever else stands about; the side
/// nearer `from`, all else alike.
fn beside_desk(
    layout: &SceneLayout,
    host: HomeDesk,
    from: Point,
    (visitor, walks): &(AgentId, &Walks),
) -> Option<Point> {
    let seat_of = |desk: &HomeDesk| desk_walk_anchor_facing(desk.at, desk.facing, layout.inner);
    let seat = seat_of(&host);
    let kept: Vec<Point> = (layout.home_desks.iter().map(seat_of))
        .chain(
            (walks.iter())
                .filter(|(id, _)| *id != visitor)
                .flat_map(|(_, walk)| claims(walk))
                .map(|t| t.kind.seat().unwrap_or(t.dest)),
        )
        .collect();
    let clear = |p: Point| {
        (kept.iter()).all(|k| {
            k.x.abs_diff(p.x) > CHARACTER_SPRITE_W || k.y.abs_diff(p.y) >= CHARACTER_SPRITE_H
        })
    };
    let rows = -BESIDE_DY..=BESIDE_DY;
    let cells = rows.flat_map(|dy| {
        BESIDE_DX.flat_map(move |dx| {
            let y = seat.y.checked_add_signed(dy);
            [seat.x.checked_sub(dx), seat.x.checked_add(dx)]
                .into_iter()
                .filter_map(move |x| Some((dx + dy.unsigned_abs(), Point { x: x?, y: y? })))
        })
    });
    cells
        .filter(|&(_, p)| {
            layout.is_walkable(p.x, p.y)
                && layout.reachable.reaches(p)
                && clear(p)
                && layout.is_visually_clear(p)
        })
        .min_by_key(|&(off, p)| (off, apart2(p, from)))
        .map(|(_, p)| p)
}

#[cfg(test)]
mod tests;
