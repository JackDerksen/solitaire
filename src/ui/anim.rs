//! Easing curves and the small amount of animation state shared by the screens.

use std::f32::consts::PI;

use crate::card::Card;
use crate::theme::Rgb;

use super::art::CardLook;

pub fn clamp01(t: f32) -> f32 {
    t.clamp(0.0, 1.0)
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Lift longer throws higher, with zero lift at either endpoint.
pub fn flight_y(from: f32, to: f32, dx: f32, t: f32) -> f32 {
    let lift = (dx.abs() / 14.0).min(3.0);
    lerp(from, to, t) - lift * 4.0 * t * (1.0 - t)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - clamp01(t)).powi(3)
}

pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = clamp01(t);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// A place on the table, resolved against the current layout each frame so that animations
/// survive terminal resizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    Stock,
    /// A place in the waste fan; 0 is the oldest card showing.
    Waste(usize),
    Foundation(usize),
    /// A card's place in a pile; row 0 is the bottom of the pile. A pile's spacing depends
    /// on its cards, so the anchor remembers the pile's shape at the time.
    Pile {
        pile: usize,
        row: usize,
        hidden: usize,
        len: usize,
    },
    /// A point on screen, such as where a dragged card was let go.
    At(i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// Fly to the destination face up.
    Fly,
    /// Fly to the destination face down (cards dealt face down).
    FlyHidden,
    /// Start face down and flip face up on the way (cards turned over from the stock).
    FlyFaceUp,
    /// Start face up and flip face down on the way (the waste going back to the stock).
    FlyFaceDown,
}

/// A card moving across the table after it has left the game state.
#[derive(Clone, Debug)]
pub struct Sprite {
    pub card: Card,
    pub from: Anchor,
    pub to: Anchor,
    pub start: f32,
    pub dur: f32,
    pub motion: Motion,
}

impl Sprite {
    pub fn end(&self) -> f32 {
        self.start + self.dur
    }

    /// Where the card is and how it looks at `now`, given where its anchors sit.
    pub fn pose(&self, now: f32, from: (f32, f32), to: (f32, f32)) -> (i32, i32, CardLook) {
        let p = if self.dur <= 0.0 {
            1.0
        } else {
            clamp01((now - self.start) / self.dur)
        };
        let m = ease_in_out_cubic(p);
        let x = lerp(from.0, to.0, m);
        let y = flight_y(from.1, to.1, to.0 - from.0, m);
        let flip = |face_up| CardLook {
            face_up,
            squash: (PI * p).cos().abs(),
            ..CardLook::up()
        };
        let look = match self.motion {
            Motion::Fly => CardLook::up(),
            Motion::FlyHidden => CardLook::down(),
            Motion::FlyFaceUp => flip(p >= 0.5),
            Motion::FlyFaceDown => flip(p < 0.5),
        };
        (x.round() as i32, y.round() as i32, look)
    }
}

/// Something that should happen at a scheduled moment, usually when a sprite lands.
#[derive(Clone, Debug)]
pub enum Cue {
    Flash { color: Rgb, strength: f32 },
    ShowResult,
}

#[derive(Clone, Copy, Debug)]
pub struct Pulse {
    pub start: f32,
    pub dur: f32,
}

impl Pulse {
    pub const IDLE: Pulse = Pulse {
        start: f32::NEG_INFINITY,
        dur: 0.0,
    };

    pub fn new(start: f32, dur: f32) -> Self {
        Self { start, dur }
    }

    /// 1 at the start, decaying to 0 at the end.
    pub fn strength(&self, now: f32) -> f32 {
        if self.dur <= 0.0 {
            return 0.0;
        }
        let t = (now - self.start) / self.dur;
        if (0.0..1.0).contains(&t) {
            (1.0 - t).powi(2)
        } else {
            0.0
        }
    }
}

/// Look for a card that travels face down and flips face up from `flip_at` onwards.
pub fn flip_look(p: f32, flip_at: f32) -> CardLook {
    if p < flip_at {
        return CardLook::down();
    }
    let q = clamp01((p - flip_at) / (1.0 - flip_at));
    CardLook {
        face_up: q >= 0.5,
        squash: (PI * q).cos().abs(),
        ..CardLook::up()
    }
}
