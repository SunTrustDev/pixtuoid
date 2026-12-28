//! Each project's zone on the floor: a tint under the desks it fills, a dashed
//! outline round those it may grow into, and its name.

use pixtuoid_core::AgentSlot;
use pixtuoid_core::state::{FloorPod, POD_DESKS, Zone};

use super::{Align, Covering, TextRole, TextRun, TextSpan};
use crate::layout::{Bounds, DESK_H, DESK_W, INTER_POD_AISLE_X, INTER_POD_AISLE_Y, Point};
use crate::layout::{HomeDesk, INTRA_POD_GAP_X, INTRA_POD_GAP_Y, POD_SIDE, SceneLayout};
use crate::sprite::Rgb;
use crate::theme::Theme;

const _: () = assert!(POD_DESKS == (POD_SIDE * POD_SIDE) as usize);

/// How far a zone reaches past its desks: under half an aisle, so a strip of
/// carpet parts two zones.
const fn reach(layout: &SceneLayout) -> (u16, u16) {
    (layout.pod_aisle_x / 2 - 2, INTER_POD_AISLE_Y / 2 - 1)
}

/// How far a name's ink goes from its zone's colour to the plate's text.
const NAME_LIFT: f32 = 0.35;

const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

/// Far apart on the hue circle, neighbours in the list furthest.
const HUES: [Rgb; pixtuoid_core::state::ZONE_HUES] = [
    rgb(0x3f, 0xa7, 0xff),
    rgb(0xff, 0x9d, 0x3c),
    rgb(0x4f, 0xd6, 0x7a),
    rgb(0xf0, 0x5f, 0xa8),
    rgb(0xf2, 0xd2, 0x4b),
    rgb(0x9b, 0x7b, 0xff),
    rgb(0x35, 0xd0, 0xc8),
    rgb(0xf0, 0x66, 0x55),
];

/// The colour [`Zone::hue`] stands for.
pub fn zone_hue(hue: usize) -> Rgb {
    HUES[hue % HUES.len()]
}

/// A zone as it lies on a layout: its rectangles, filled ones first.
struct Lain<'a> {
    zone: &'a Zone,
    parts: Vec<(Bounds, bool)>,
}

/// Whether one of `agents` holds a desk in `pod`.
fn filled(pod: FloorPod, agents: &[AgentSlot]) -> bool {
    (agents.iter())
        .filter_map(|agent| agent.desk)
        .any(|desk| FloorPod::of(desk) == pod)
}

fn lain<'a>(zones: &'a [Zone], agents: &[AgentSlot], layout: &SceneLayout) -> Vec<Lain<'a>> {
    let filled = |pod| filled(pod, agents);
    (zones.iter())
        .filter(|zone| zone.pods.iter().any(|&pod| filled(pod)))
        .map(|zone| {
            let mut parts = Vec::new();
            for wanted in [true, false] {
                let boxes = (zone.pods.iter())
                    .filter(|&&pod| filled(pod) == wanted)
                    .filter_map(|&pod| pod_box(pod, layout))
                    .collect();
                parts.extend(joined(boxes).into_iter().map(|part| (part, wanted)));
            }
            Lain { zone, parts }
        })
        .collect()
}

/// The ground `pod`'s desks stand on, clear of the wall.
fn pod_box(pod: FloorPod, layout: &SceneLayout) -> Option<Bounds> {
    let desks = (layout.home_desks.iter())
        .skip(pod.index * POD_DESKS)
        .take(POD_DESKS);
    desks_box(desks, layout)
}

/// The ground `desks` stand on, clear of the wall; `None` for no desk.
fn desks_box<'a>(
    desks: impl Iterator<Item = &'a HomeDesk>,
    layout: &SceneLayout,
) -> Option<Bounds> {
    let (mut x0, mut y0, mut x1, mut y1) = (u16::MAX, u16::MAX, 0, 0);
    for desk in desks {
        x0 = x0.min(desk.at.x);
        y0 = y0.min(desk.at.y);
        x1 = x1.max(desk.at.x + DESK_W);
        y1 = y1.max(desk.at.y + DESK_H);
    }
    if x1 == 0 {
        return None;
    }
    let (inner, reach) = (layout.inner, reach(layout));
    let x = x0.saturating_sub(reach.0).max(inner.x);
    let y = y0.saturating_sub(reach.1).max(layout.wall_band_h());
    Some(Bounds {
        x,
        y,
        width: (x1 + reach.0).min(inner.right()).saturating_sub(x),
        height: (y1 + reach.1).min(inner.bottom()).saturating_sub(y),
    })
}

/// `boxes`, those standing side by side or one over the other made one.
fn joined(mut boxes: Vec<Bounds>) -> Vec<Bounds> {
    let meets = |a: &Bounds, b: &Bounds| {
        let beside = a.y == b.y
            && a.height == b.height
            && b.x >= a.x
            && b.x <= a.right() + INTER_POD_AISLE_X;
        let under =
            a.x == b.x && a.width == b.width && b.y >= a.y && b.y <= a.bottom() + INTER_POD_AISLE_Y;
        beside || under
    };
    boxes.sort_by_key(|b| (b.y, b.x));
    while let Some((i, j)) = (0..boxes.len())
        .flat_map(|i| (0..boxes.len()).map(move |j| (i, j)))
        .find(|&(i, j)| i != j && meets(&boxes[i], &boxes[j]))
    {
        let b = boxes[j];
        let a = &mut boxes[i];
        (a.width, a.height) = (
            a.right().max(b.right()) - a.x,
            a.bottom().max(b.bottom()) - a.y,
        );
        boxes.remove(j);
    }
    boxes
}

/// A zone whose project has [signals](pixtuoid_core::signals::Signals).
pub(crate) struct Plot<'a> {
    pub(crate) zone: &'a Zone,
    pub(crate) project: &'a pixtuoid_core::signals::Project,
    /// The pods it fills, by their index on the floor.
    pub(crate) pods: Vec<usize>,
    /// The ground under each group of neighbouring desks in one of its pods.
    pub(crate) groups: Vec<Bounds>,
    /// [`groups`](Self::groups), neighbours made one.
    pub(crate) parts: Vec<Bounds>,
}

/// The ground of each group of neighbouring desks in pod `index`: one where
/// the pod is whole, more where the floor's edge left its desks apart.
fn groups(index: usize, layout: &SceneLayout) -> Vec<Bounds> {
    let near = |a: &HomeDesk, b: &HomeDesk| {
        a.at.x.abs_diff(b.at.x) <= DESK_W + INTRA_POD_GAP_X
            && a.at.y.abs_diff(b.at.y) <= DESK_H + INTRA_POD_GAP_Y
    };
    let mut groups: Vec<Vec<HomeDesk>> = Vec::new();
    for desk in (layout.home_desks.iter())
        .skip(index * POD_DESKS)
        .take(POD_DESKS)
    {
        match groups.iter_mut().find(|g| g.iter().any(|d| near(d, desk))) {
            Some(group) => group.push(*desk),
            None => groups.push(vec![*desk]),
        }
    }
    (groups.iter())
        .filter_map(|group| desks_box(group.iter(), layout))
        .collect()
}

/// Each of `zones` whose project is in `projects`.
pub(crate) fn plots<'a>(
    zones: &'a [Zone],
    agents: &[AgentSlot],
    layout: &SceneLayout,
    projects: &'a std::collections::BTreeMap<String, pixtuoid_core::signals::Project>,
) -> Vec<Plot<'a>> {
    if projects.is_empty() {
        return Vec::new();
    }
    let filled = |pod| filled(pod, agents);
    (zones.iter())
        .filter_map(|zone| {
            let project = projects.get(&*zone.project)?;
            let pods: Vec<usize> = (zone.pods.iter())
                .filter(|&&pod| filled(pod))
                .map(|pod| pod.index)
                .collect();
            let groups: Vec<Bounds> = (pods.iter())
                .flat_map(|&index| groups(index, layout))
                .collect();
            let parts = joined(groups.clone());
            (!pods.is_empty()).then_some(Plot {
                zone,
                project,
                pods,
                groups,
                parts,
            })
        })
        .collect()
}

/// The coverings `zones` lay under the desks `agents` hold.
pub(crate) fn coverings(
    zones: &[Zone],
    agents: &[AgentSlot],
    layout: &SceneLayout,
) -> Vec<(Bounds, Covering)> {
    (lain(zones, agents, layout).into_iter())
        .flat_map(|Lain { zone, parts }| {
            let hue = zone_hue(zone.hue);
            (parts.into_iter()).map(move |(at, filled)| (at, Covering::Zone { hue, filled }))
        })
        .collect()
}

/// Each zone's name, at the top left of the desks it fills.
pub(crate) fn names(
    zones: &[Zone],
    agents: &[AgentSlot],
    layout: &SceneLayout,
    theme: &Theme,
) -> Vec<TextRun> {
    (lain(zones, agents, layout).into_iter())
        .filter_map(|Lain { zone, parts }| {
            let (at, _) = parts.first()?;
            let ink = zone_hue(zone.hue).mix(theme.ui.tooltip_text, NAME_LIFT);
            Some(TextRun {
                at: Point { x: at.x, y: at.y },
                align: Align::Left,
                within: layout.text_area(),
                spans: vec![TextSpan::new(zone.project.to_string(), ink)],
                plate: Some(crate::badge::badge_plate_colour(theme)),
                ring: None,
                zoom: 1,
                role: TextRole::Zone,
            })
        })
        .collect()
}

/// Rows a [`large_names`] line rises over its zone's edge: its foot clears
/// the zone below's badges and its heads.
const LARGE_NAME_RISE: u16 = 1;

/// [`names`] to be read from across a room: a tab in the zone's colour on
/// its near edge, as the badges of its first row hide its far one.
pub(crate) fn large_names(
    zones: &[Zone],
    agents: &[AgentSlot],
    layout: &SceneLayout,
    theme: &Theme,
) -> Vec<TextRun> {
    (lain(zones, agents, layout).into_iter())
        .filter_map(|Lain { zone, parts }| {
            let filled = parts.iter().filter(|(_, filled)| *filled);
            let (at, _) = filled.max_by_key(|(at, _)| at.width)?;
            let name = format!(" {} ", zone.project);
            let width = super::text::cells(&name) * crate::badge::LARGE_ZOOM;
            // The corridor's runner covers what of a zone reaches past it.
            let foot = at.bottom().min(layout.corridor.y);
            Some(TextRun {
                at: Point {
                    x: at.x.min(layout.inner.right().saturating_sub(width)),
                    y: foot.saturating_sub(LARGE_NAME_RISE),
                },
                align: Align::Left,
                within: layout.text_area(),
                spans: vec![TextSpan::new(name, crate::badge::badge_plate_colour(theme))],
                plate: Some(zone_hue(zone.hue)),
                ring: None,
                zoom: crate::badge::LARGE_ZOOM,
                role: TextRole::Zone,
            })
        })
        .collect()
}

/// Where [`large_names`] stand.
pub(crate) fn large_name_boxes(
    zones: &[Zone],
    agents: &[AgentSlot],
    layout: &SceneLayout,
) -> Vec<Bounds> {
    let zoom = crate::badge::LARGE_ZOOM;
    (large_names(zones, agents, layout, &crate::theme::NORMAL).iter())
        .map(|run| Bounds {
            x: run.at.x,
            y: run.at.y,
            width: super::text::cells(&run.text()) * zoom,
            height: crate::layout::CELL_ROWS * zoom,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name longer than its zone is wide still shows whole, on the room's
    /// carpet rather than the corridor, whichever pod its project fills.
    #[test]
    fn a_large_name_stays_in_the_room() {
        let viewport = crate::layout::Viewport::full(160, 90);
        let layout = SceneLayout::compute(viewport, None, 0).expect("lays out");
        let mut sitter = crate::character::test_support::make_slot_cwd("/a.jsonl", "/a", false);
        let pods = layout.home_desks.len().div_ceil(POD_DESKS);
        assert!(pods > 1, "premise: a zone at more than one place");
        for index in 0..pods {
            sitter.desk = Some(pixtuoid_core::state::FloorDesk::new(0, index * POD_DESKS));
            let zone = Zone {
                project: "Daniel Dreamstead I".into(),
                hue: 0,
                pods: vec![FloorPod { floor: 0, index }],
            };
            let agents = std::slice::from_ref(&sitter);
            let runs = large_names(&[zone], agents, &layout, &crate::theme::NORMAL);
            let [run] = runs.as_slice() else {
                panic!("one zone, {} names", runs.len());
            };
            let width = crate::display::text::cells(&run.text()) * run.zoom;
            assert!(run.at.x + width <= layout.inner.right(), "pod {index}");
            assert!(run.at.y < layout.corridor.y, "pod {index}");
        }
    }

    fn at(x: u16, y: u16) -> Bounds {
        Bounds {
            x,
            y,
            width: 30,
            height: 20,
        }
    }

    #[test]
    fn neighbouring_pods_make_one_rectangle_and_distant_ones_stay_apart() {
        assert_eq!(
            joined(vec![at(34, 0), at(0, 0)]),
            [Bounds {
                width: 64,
                ..at(0, 0)
            }]
        );
        let square = joined(vec![at(0, 0), at(34, 0), at(0, 24), at(34, 24)]);
        assert_eq!(
            square,
            [Bounds {
                width: 64,
                height: 44,
                ..at(0, 0)
            }]
        );
        assert_eq!(joined(vec![at(0, 0), at(90, 0), at(34, 24)]).len(), 3);
    }
}
