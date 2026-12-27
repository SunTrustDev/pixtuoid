//! A figure's raised arm: gone from its own art, and drawn in the agent's
//! colours from the same shoulder up beside the head. All of it is on the
//! figures' own [`ARM_DENSITY`] grid and as authored: a mirrored figure mirrors
//! it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use pixtuoid_core::AgentSlot;

use super::{SHIRT_KEY, SKIN_KEY, agent_overrides};
use crate::pack::Piece;
use crate::sprite::{Frame, Rgb};

/// The density of the figures' art the arm is drawn for.
const ARM_DENSITY: u16 = 4;

/// The raised arm from its fingertips down to the shoulder, straight up.
/// `o` is its outline, the other keys the pack's own for skin and shirt.
const ARM: [&str; 11] = [
    "..ooooo..",
    ".oSSSSso.",
    ".oSSSSso.",
    ".oSSSSsoo",
    ".oSSSSsSo",
    ".oSSSSSso",
    ".oSSSSsoo",
    ".ooSSsoo.",
    "..oiiio..",
    ".oWBBvo..",
    ".oWBBBvo.",
];
/// How many rows the arm is long, its last row of [`ARM`] repeated down the
/// sleeve.
const ARM_H: u16 = 32;
/// The width of [`ARM`].
const ARM_W: u16 = 9;
/// How far the hand stands out from the shoulder, clear of the hair.
const REACH: u16 = 5;
/// The furthest the hand swings out past [`REACH`].
pub(crate) const MAX_SWING: u16 = 4;
/// The arm's outline, the `@Nx` art's own.
const OUTLINE: Rgb = Rgb::from_u32(0x0016_121a);
/// The columns a figure's own west arm takes, and the row it starts on, below
/// the shoulder.
const OWN_ARM: (u16, u16) = (8, 29);

/// Where the raised arm of a figure drawn as `piece` starts: the column of the
/// west edge of its outline and the row under its sleeve, on the figure's art.
/// `None` for a figure that keeps its arms down.
pub(crate) fn shoulder(piece: Piece) -> Option<(u16, u16)> {
    match piece {
        Piece::Seated
        | Piece::SeatedBack
        | Piece::Typing
        | Piece::TypingBack
        | Piece::Standing
        | Piece::HoldingCoffee
        | Piece::BackCouch => Some((3, 32)),
        // Its far shoulder, behind the head it faces away from.
        Piece::SideSeated => Some((8, 33)),
        _ => None,
    }
}

/// Take the arm `piece` is about to raise off its art, `body`.
pub(super) fn take_off(body: &mut Frame, piece: Piece) {
    let (w, h) = (body.width(), body.height());
    let mut clear = |xs: std::ops::Range<u16>, ys: std::ops::Range<u16>| {
        for y in ys.start..ys.end.min(h) {
            for x in xs.start..xs.end.min(w) {
                body.set(x, y, None);
            }
        }
    };
    match piece {
        Piece::Seated | Piece::SeatedBack | Piece::Typing | Piece::TypingBack | Piece::Standing => {
            clear(0..OWN_ARM.0, OWN_ARM.1..h)
        }
        // The arm it reaches forward with.
        Piece::SideSeated => clear(22..w, 30..34),
        // The mug stays in the other hand: only the west one leaves it, for the
        // shirt behind it.
        Piece::HoldingCoffee => {
            for y in 31..35 {
                let shirt = body.get(9, y).copied().flatten();
                for x in 10..14 {
                    body.set(x, y, shirt);
                }
            }
        }
        _ => {}
    }
}

/// What one drawing of the arm depends on.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    shirt: Rgb,
    skin: Rgb,
    swing: u16,
    mirrored: bool,
}

thread_local! {
    /// Each arm drawn: a few poses for each outfit and skin there is.
    static DRAWN: RefCell<HashMap<Key, Arc<Frame>>> = RefCell::default();
}

/// `agent`'s arm raised with its hand `swing` out, up to [`MAX_SWING`], for a
/// figure drawn as `piece`, `mirrored` or not: its art and where its top-left
/// lies from the figure's, in art pixels.
pub(crate) fn raised(
    agent: &AgentSlot,
    piece: Piece,
    mirrored: bool,
    swing: u16,
) -> Option<(Arc<Frame>, (i32, i32))> {
    let (x, foot) = shoulder(piece)?;
    let colours = agent_overrides(agent, None);
    let colour = |key: char| (colours.iter().find(|(k, _)| *k == key)).and_then(|(_, c)| *c);
    let key = Key {
        shirt: colour(SHIRT_KEY)?,
        skin: colour(SKIN_KEY)?,
        swing: swing.min(MAX_SWING),
        mirrored,
    };
    let art = DRAWN.with_borrow_mut(|drawn| {
        Arc::clone(drawn.entry(key).or_insert_with(|| Arc::new(draw(key))))
    });
    let out = i32::from(REACH + MAX_SWING);
    let west = i32::from(x) - out;
    let figure_w = i32::from(crate::layout::CHARACTER_SPRITE_W * ARM_DENSITY);
    let x = if mirrored {
        figure_w - west - i32::from(art.width())
    } else {
        west
    };
    Some((art, (x, i32::from(foot) - i32::from(ARM_H))))
}

fn draw(key: Key) -> Frame {
    let ink = |c: char| match c {
        'o' => Some(OUTLINE),
        'S' => Some(key.skin),
        's' => Some(key.skin.ramp(-1)),
        'i' => Some(key.skin.ramp(-3)),
        'W' => Some(key.shirt.ramp(2)),
        'B' => Some(key.shirt),
        'v' => Some(key.shirt.ramp(-2)),
        _ => None,
    };
    let w = ARM_W + REACH + MAX_SWING;
    let mut frame = Frame::from_pixels(w, ARM_H, vec![None; usize::from(w * ARM_H)]);
    let last = ARM.len() - 1;
    for y in 0..ARM_H {
        // 0 at the shoulder, 1 at the fingertips.
        let up = 1.0 - f32::from(y) / f32::from(ARM_H - 1);
        // The elbow leaves the body at once and the forearm rises straight;
        // the swing turns the whole arm.
        let bow = f32::from(REACH) * (1.0 - (1.0 - up) * (1.0 - up));
        let out = (bow + f32::from(key.swing) * up).round() as u16;
        let left = REACH + MAX_SWING - out;
        for (x, c) in (left..).zip(ARM[usize::from(y).min(last)].chars()) {
            frame.set(x, y, ink(c));
        }
    }
    if key.mirrored {
        frame.mirror_horizontal()
    } else {
        frame
    }
}
