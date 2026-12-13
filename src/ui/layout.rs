//! Screen geometry for the table, recomputed every frame from the terminal size.
//!
//! The layout picks the largest card size that fits, gives the tableau as much height as it
//! can use, and centres the rest. Each pile then spaces its own cards to fit that height:
//! two rows per covered card when there's room, one when it's tight, and face-down cards
//! squeeze together first.
//!
//! ```text
//!  S O L I T A I R E                        moves 12   1:04
//!  ───────────────────────────────────────────────────────
//!  [stock] [waste]         [♠]   [♥]   [♣]   [♦]
//!     d       w             f     f     f     f
//!  [1]   [2]   [3]   [4]   [5]   [6]   [7]       the tableau
//!  ...
//!   1     2     3     4     5     6     7        keys
//!  latest message                          draw 1
//!  ───────────────────────────────────────────────────────
//!  footer
//! ```

use crate::game::PILES;

use super::art::CardSize;
use super::canvas::Rect;

/// Columns kept clear on each side.
const MIN_SIDE_MARGIN: i32 = 2;
/// The footer at its widest, while a "press again" prompt shows.
const FOOTER_WIDTH: i32 = 65;

/// How much of a card in a pile shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// The whole card: the top of the pile.
    Whole,
    /// The top edge and the corner label.
    Corner,
    /// Only the top edge, with the label printed in it.
    Edge,
    /// Hidden behind the card above it.
    Buried,
}

/// Spacing between piles for each card size.
fn pile_gap(card: CardSize) -> (i32, i32) {
    match card {
        CardSize::Compact => (1, 3),
        CardSize::Small => (2, 3),
        CardSize::Large => (2, 4),
        CardSize::Huge => (3, 4),
    }
}

/// The least height a pile gets: room for this many covered cards one row apart, plus the
/// whole top card. Smaller cards get by with less, so a classic 80×24 terminal fits.
fn min_tableau(card: CardSize) -> i32 {
    let covered = match card {
        CardSize::Compact => 6,
        _ => 9,
    };
    covered + card.h()
}

/// The most height a pile can use: six face-down cards and a full run from king to 2, all
/// at their roomiest.
fn max_tableau(card: CardSize) -> i32 {
    6 + 12 * 2 + card.h()
}

/// The gaps above and below the foundation row: none on the compact table, one row otherwise
/// (the one above is where the stock's second card peeks out).
fn row_gap(card: CardSize) -> i32 {
    match card {
        CardSize::Compact => 0,
        _ => 1,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub card: CardSize,
    /// Bounding box of everything on the table.
    pub content: Rect,
    pub header_y: i32,
    pub stock: (i32, i32),
    pub waste: (i32, i32),
    pub foundations: [(i32, i32); 4],
    /// The row of key hints under the stock, waste and foundations.
    pub labels_y: i32,
    /// Top left of each pile's bottom card.
    pub piles: [(i32, i32); PILES],
    /// Rows the piles may use.
    pub tableau_h: i32,
    pub keys_y: i32,
    pub status_y: i32,
    pub footer_y: i32,
    pub fan_step: i32,
}

impl Layout {
    /// `None` when the terminal is too small to play.
    pub fn compute(w: u16, h: u16) -> Option<Self> {
        CardSize::ALL
            .into_iter()
            .find_map(|card| Self::with_card(card, w as i32, h as i32))
    }

    /// The smallest terminal the table fits in.
    pub fn min_size() -> (i32, i32) {
        let card = CardSize::Compact;
        (
            width(card, pile_gap(card).0) + 2 * MIN_SIDE_MARGIN,
            height(card, min_tableau(card)),
        )
    }

    fn with_card(card: CardSize, w: i32, h: i32) -> Option<Self> {
        let (gap_min, gap_max) = pile_gap(card);
        let mut gap = gap_min;
        if width(card, gap) + 2 * MIN_SIDE_MARGIN > w || height(card, min_tableau(card)) > h {
            return None;
        }
        while gap < gap_max && width(card, gap + 1) + 2 * MIN_SIDE_MARGIN <= w {
            gap += 1;
        }
        // Every spare row goes to the tableau, up to what a pile could ever use.
        let tableau_h = (h - height(card, 0)).min(max_tableau(card));

        let content_w = width(card, gap);
        let content_h = height(card, tableau_h);
        let x0 = (w - content_w) / 2;
        let y0 = (h - content_h) / 2;
        let x = |i: usize| x0 + i as i32 * (card.w() + gap);

        let header_y = y0;
        let top_y = header_y + 2 + row_gap(card);
        let labels_y = top_y + card.h();
        let tableau_y = labels_y + 1 + row_gap(card);
        let keys_y = tableau_y + tableau_h;
        let status_y = keys_y + 1;
        let footer_y = status_y + 2;

        Some(Layout {
            card,
            content: Rect::new(x0, y0, content_w, content_h),
            header_y,
            stock: (x(0), top_y),
            waste: (x(1), top_y),
            foundations: std::array::from_fn(|i| (x(3 + i), top_y)),
            labels_y,
            piles: std::array::from_fn(|i| (x(i), tableau_y)),
            tableau_h,
            keys_y,
            status_y,
            footer_y,
            fan_step: card.fan_step(),
        })
    }

    /// Where the `index`-th visible card of the waste fan sits (0 is the oldest showing).
    pub fn waste_pos(&self, index: usize) -> (i32, i32) {
        (self.waste.0 + index as i32 * self.fan_step, self.waste.1)
    }

    /// Whether the stock's second card can peek out above it without touching the header.
    pub fn stock_peeks(&self) -> bool {
        self.stock.1 - 1 > self.header_y + 1
    }

    pub fn card_rect(&self, (x, y): (i32, i32)) -> Rect {
        Rect::new(x, y, self.card.w(), self.card.h())
    }

    /// How far down from the pile's top left each card sits, and how much of it shows, for a
    /// pile of `len` cards with the first `hidden` face down.
    pub fn pile_spacing(&self, hidden: usize, len: usize) -> Vec<(i32, Show)> {
        pile_spacing(hidden, len, self.tableau_h - self.card.h())
    }

    /// Where `row` of a pile shaped like this sits. Rows past the end continue below it, for
    /// cards that are about to land there.
    pub fn pile_pos(&self, pile: usize, row: usize, hidden: usize, len: usize) -> (i32, i32) {
        let (x, y) = self.piles[pile];
        let spacing = self.pile_spacing(hidden, len.max(row + 1));
        (x, y + spacing[row].0)
    }

    /// A pile's whole column, for clicking an empty pile.
    pub fn pile_rect(&self, pile: usize) -> Rect {
        let (x, y) = self.piles[pile];
        Rect::new(x, y, self.card.w(), self.keys_y + 1 - y)
    }
}

/// Spacing within a pile given `budget` rows for its covered cards; see `Layout::pile_spacing`.
fn pile_spacing(hidden: usize, len: usize, budget: i32) -> Vec<(i32, Show)> {
    if len == 0 {
        return Vec::new();
    }
    let hidden = hidden.min(len - 1);
    let down = hidden as i32;
    let up = (len - 1 - hidden) as i32;
    // Rows each covered card takes, face down and face up, and how many of each get none.
    let (up_step, down_buried, up_buried) = if down + 2 * up <= budget {
        (2, 0, 0)
    } else if down + up <= budget {
        (1, 0, 0)
    } else if up <= budget {
        (1, down - (budget - up), 0)
    } else {
        (1, down, up - budget.max(0))
    };

    let mut out = Vec::with_capacity(len);
    let mut y = 0;
    for i in 0..len {
        let i = i as i32;
        if i == len as i32 - 1 {
            out.push((y, Show::Whole));
            break;
        }
        let (step, show) = if i < down {
            if i < down_buried {
                (0, Show::Buried)
            } else {
                (1, Show::Edge)
            }
        } else if i - down < up_buried {
            (0, Show::Buried)
        } else if up_step == 2 {
            (2, Show::Corner)
        } else {
            (1, Show::Edge)
        };
        out.push((y, show));
        y += step;
    }
    out
}

/// The piles, or the footer if it's wider.
fn width(card: CardSize, gap: i32) -> i32 {
    let piles = card.w() * PILES as i32 + gap * (PILES as i32 - 1);
    piles.max(FOOTER_WIDTH)
}

/// Header, rule, the foundation row and its labels, the tableau, its keys, the status line,
/// footer rule and footer.
fn height(card: CardSize, tableau: i32) -> i32 {
    1 + 1 + row_gap(card) + card.h() + 1 + row_gap(card) + tableau + 1 + 1 + 1 + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_a_classic_terminal() {
        assert_eq!(Layout::compute(80, 24).unwrap().card, CardSize::Compact);
        let (w, h) = Layout::min_size();
        assert!(w <= 80 && h <= 24, "{w}x{h}");
    }

    #[test]
    fn picks_bigger_cards_on_bigger_terminals() {
        assert_eq!(Layout::compute(100, 34).unwrap().card, CardSize::Small);
        assert_eq!(Layout::compute(110, 38).unwrap().card, CardSize::Large);
        assert_eq!(Layout::compute(160, 50).unwrap().card, CardSize::Huge);
        assert_eq!(Layout::compute(200, 26).unwrap().card, CardSize::Compact);
    }

    #[test]
    fn minimum_size_is_exact() {
        let (w, h) = Layout::min_size();
        assert!(Layout::compute(w as u16, h as u16).is_some());
        assert!(Layout::compute(w as u16 - 1, h as u16).is_none());
        assert!(Layout::compute(w as u16, h as u16 - 1).is_none());
    }

    #[test]
    fn piles_spread_out_when_there_is_room() {
        let s = pile_spacing(2, 5, 20);
        let ys: Vec<i32> = s.iter().map(|r| r.0).collect();
        assert_eq!(ys, [0, 1, 2, 4, 6]);
        assert_eq!(s[1].1, Show::Edge);
        assert_eq!(s[2].1, Show::Corner);
        assert_eq!(s[4].1, Show::Whole);
    }

    #[test]
    fn piles_squeeze_to_fit() {
        // Too tight for two rows each: one row each, labels in the edges.
        let s = pile_spacing(2, 6, 5);
        assert_eq!(
            s.iter().map(|r| r.0).collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, 5]
        );
        // Tighter still: the face-down cards stack up first.
        let s = pile_spacing(4, 8, 4);
        assert_eq!(s[0].1, Show::Buried);
        assert_eq!(s[3].1, Show::Edge);
        assert_eq!(s.last().unwrap().0, 4);
        // And past that, the oldest face-up cards hide too.
        let s = pile_spacing(3, 13, 6);
        assert_eq!(s.last().unwrap().0, 6);
    }

    #[test]
    fn piles_never_outgrow_the_tableau() {
        for budget in 0..40 {
            for len in 1..20 {
                for hidden in 0..len.min(7) {
                    let s = pile_spacing(hidden, len, budget);
                    assert_eq!(s.len(), len);
                    assert!(
                        s.last().unwrap().0 <= budget.max(0),
                        "{hidden}/{len} in {budget}"
                    );
                }
            }
        }
    }

    #[test]
    fn everything_stays_on_screen() {
        for w in 60..220u16 {
            for h in 15..70u16 {
                let Some(l) = Layout::compute(w, h) else {
                    continue;
                };
                let c = l.content;
                assert!(
                    c.x >= MIN_SIDE_MARGIN && c.right() <= w as i32 - MIN_SIDE_MARGIN,
                    "{w}x{h}"
                );
                assert!(c.y >= 0 && c.bottom() <= h as i32, "{w}x{h}");
                assert_eq!(l.footer_y, c.bottom() - 1, "{w}x{h}");
                let (px, _) = l.piles[PILES - 1];
                assert!(px + l.card.w() <= c.right(), "{w}x{h}");
                // The waste fan stops short of the first foundation.
                // Draw-three fans out three waste cards.
                let (fx, _) = l.waste_pos(2);
                assert!(fx + l.card.w() < l.foundations[0].0, "{w}x{h}");
                assert!(l.tableau_h >= min_tableau(l.card), "{w}x{h}");
            }
        }
    }
}
