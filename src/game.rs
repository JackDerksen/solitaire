//! Klondike rules.
//!
//! Seven piles are dealt, the first with one card and the last with seven, each with only its
//! top card face up. The rest of the deck is the stock. Cards build down the piles in
//! alternating colours (a red 6 on a black 7), and up the four foundations by suit from ace
//! to king. A face-up run moves as one, an empty pile takes only a king, and a face-down card
//! turns over as soon as it's uncovered. The game is won when every card is on a foundation.
//!
//! Like the other games on this engine, it is a plain state machine. Every change is also
//! recorded as an [`Event`] for the UI to animate. It is `Clone`, so the UI can keep copies
//! for undo.

use rand::seq::SliceRandom;

use crate::card::{Card, Suit, standard_deck};

pub const PILES: usize = 7;
/// Which suit each foundation holds, alternating colours.
pub const FOUNDATION_SUITS: [Suit; 4] = [Suit::Spades, Suit::Hearts, Suit::Clubs, Suit::Diamonds];

/// Cards turned over from the stock at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Draw {
    #[default]
    One,
    Three,
}

impl Draw {
    pub fn from_count(n: i64) -> Option<Draw> {
        match n {
            1 => Some(Draw::One),
            3 => Some(Draw::Three),
            _ => None,
        }
    }

    pub const fn count(self) -> usize {
        match self {
            Draw::One => 1,
            Draw::Three => 3,
        }
    }
}

/// A place cards can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Stock,
    Waste,
    Foundation(usize),
    Pile(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Playing,
    Solved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A card dealt at the start; `row` 0 is the bottom of the pile.
    Dealt {
        pile: usize,
        row: usize,
        card: Card,
        face_up: bool,
    },
    /// Cards turned over from the stock onto the waste, in order, the last ending on top.
    Drew {
        cards: Vec<Card>,
    },
    /// The waste turned back over to become the stock again.
    Recycled {
        count: usize,
    },
    /// Cards moved together. `from_row` and `to_row` are where the first of them was and now
    /// is, counted from the bottom of each place.
    Moved {
        cards: Vec<Card>,
        from: Spot,
        from_row: usize,
        to: Spot,
        to_row: usize,
    },
    /// The card left on top of a pile turned face up.
    Flipped {
        pile: usize,
        card: Card,
    },
    Solved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveError {
    GameOver,
    /// Nothing there to move.
    Empty,
    /// That card is face down.
    FaceDown,
    /// The cards can't go there.
    DoesNotFit,
    SameSpot,
    /// Cards don't move to or from the stock, or onto the waste.
    NotAPlace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawError {
    GameOver,
    /// The stock and the waste are both empty.
    Empty,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Moves, draws and recycles.
    pub moves: u32,
    /// Times the waste was turned back into the stock.
    pub passes: u32,
}

/// A tableau pile: its cards bottom to top, the first `hidden` face down.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pile {
    cards: Vec<Card>,
    hidden: usize,
}

impl Pile {
    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    pub fn hidden(&self) -> usize {
        self.hidden
    }

    pub fn len(&self) -> usize {
        self.cards.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    pub fn top(&self) -> Option<Card> {
        self.cards.last().copied()
    }
}

/// Klondike ranks: ace 1 up to king 13.
pub const fn rank(card: Card) -> u8 {
    if card.rank == 14 { 1 } else { card.rank }
}

/// Whether `card` can go on a pile whose top card is `onto` (`None` for an empty pile).
pub const fn fits_pile(card: Card, onto: Option<Card>) -> bool {
    match onto {
        None => rank(card) == 13,
        Some(top) => rank(card) + 1 == rank(top) && card.suit.is_red() != top.suit.is_red(),
    }
}

pub fn foundation_for(suit: Suit) -> usize {
    FOUNDATION_SUITS
        .iter()
        .position(|&s| s == suit)
        .unwrap_or(0)
}

#[derive(Clone)]
pub struct Game {
    /// Top of the stock is the end of the vector.
    stock: Vec<Card>,
    /// Top of the waste is the end of the vector.
    waste: Vec<Card>,
    /// Waste cards from the latest draw still on top, which draw-three shows fanned out.
    fanned: usize,
    foundations: [Vec<Card>; 4],
    piles: [Pile; PILES],
    draw: Draw,
    phase: Phase,
    stats: Stats,
    events: Vec<Event>,
}

impl Game {
    pub fn shuffled(draw: Draw) -> Self {
        let mut deck = standard_deck();
        deck.shuffle(&mut rand::rng());
        Self::with_deck(deck, draw)
    }

    /// A new game with the given deck order (first card dealt first), dealt the usual way:
    /// one card to each pile in turn, starting a pile further along each round.
    pub fn with_deck(deck: Vec<Card>, draw: Draw) -> Self {
        let mut deck = deck.into_iter();
        let mut game = Self {
            stock: Vec::new(),
            waste: Vec::new(),
            fanned: 0,
            foundations: Default::default(),
            piles: Default::default(),
            draw,
            phase: Phase::Playing,
            stats: Stats::default(),
            events: Vec::new(),
        };
        for row in 0..PILES {
            for pile in row..PILES {
                if let Some(card) = deck.next() {
                    let face_up = row == pile;
                    game.piles[pile].cards.push(card);
                    game.events.push(Event::Dealt {
                        pile,
                        row,
                        card,
                        face_up,
                    });
                }
            }
        }
        for (i, pile) in game.piles.iter_mut().enumerate() {
            pile.hidden = i.min(pile.cards.len().saturating_sub(1));
        }
        // What's left becomes the stock, the next card to turn over on top.
        game.stock = deck.rev().collect();
        game
    }

    // ---- Queries ----

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn draw_mode(&self) -> Draw {
        self.draw
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn stock_len(&self) -> usize {
        self.stock.len()
    }

    pub fn waste(&self) -> &[Card] {
        &self.waste
    }

    /// How many waste cards to show fanned out: the rest of the latest draw in draw-three
    /// (at least the top card), just the top card in draw-one.
    pub fn fan_len(&self) -> usize {
        if self.waste.is_empty() {
            return 0;
        }
        match self.draw {
            Draw::One => 1,
            Draw::Three => self.fanned.clamp(1, 3),
        }
    }

    pub fn foundation(&self, i: usize) -> &[Card] {
        &self.foundations[i]
    }

    pub fn pile(&self, i: usize) -> &Pile {
        &self.piles[i]
    }

    /// Cards on the foundations.
    pub fn cards_home(&self) -> usize {
        self.foundations.iter().map(Vec::len).sum()
    }

    /// The row of the top card at `spot`, if there is one.
    pub fn top_row(&self, spot: Spot) -> Option<usize> {
        let len = match spot {
            Spot::Stock => return None,
            Spot::Waste => self.waste.len(),
            Spot::Foundation(i) => self.foundations.get(i)?.len(),
            Spot::Pile(i) => self.piles.get(i)?.len(),
        };
        len.checked_sub(1)
    }

    /// The cards that would move from `row` at `spot`: a run from a pile, otherwise the top
    /// card alone.
    pub fn cards_at(&self, spot: Spot, row: usize) -> Result<&[Card], MoveError> {
        let top = |v: &[Card]| -> Result<usize, MoveError> {
            v.len().checked_sub(1).ok_or(MoveError::Empty)
        };
        match spot {
            Spot::Stock => Err(MoveError::NotAPlace),
            Spot::Waste => Ok(&self.waste[top(&self.waste)?..]),
            Spot::Foundation(i) => {
                let f = self.foundations.get(i).ok_or(MoveError::NotAPlace)?;
                Ok(&f[top(f)?..])
            }
            Spot::Pile(i) => {
                let pile = self.piles.get(i).ok_or(MoveError::NotAPlace)?;
                if row >= pile.len() {
                    Err(MoveError::Empty)
                } else if row < pile.hidden {
                    Err(MoveError::FaceDown)
                } else {
                    Ok(&pile.cards[row..])
                }
            }
        }
    }

    /// Whether `cards` (a single card or a run) can go on `to`.
    pub fn can_place(&self, cards: &[Card], to: Spot) -> bool {
        let Some(&first) = cards.first() else {
            return false;
        };
        match to {
            Spot::Foundation(i) => {
                cards.len() == 1
                    && foundation_for(first.suit) == i
                    && rank(first) as usize == self.foundations[i].len() + 1
            }
            Spot::Pile(i) => fits_pile(first, self.piles[i].top()),
            Spot::Stock | Spot::Waste => false,
        }
    }

    /// Whether the cards from `row` at `from` can go on `to`.
    pub fn can_move(&self, from: Spot, row: usize, to: Spot) -> bool {
        from != to
            && self
                .cards_at(from, row)
                .is_ok_and(|cards| self.can_place(cards, to))
    }

    /// For a pile, the row whose run would go on `to`, if any.
    pub fn run_for(&self, pile: usize, to: Spot) -> Option<usize> {
        let p = &self.piles[pile];
        (p.hidden..p.len()).find(|&row| self.can_move(Spot::Pile(pile), row, to))
    }

    /// The most useful move for the cards at `from`: from `row` if given, otherwise whichever
    /// run fits. The top card goes home to its foundation if it can; otherwise the longest run
    /// that fits another pile, preferring piles with cards to empty ones. Moving a whole pile
    /// onto an empty pile changes nothing, so it's never suggested.
    pub fn best_move(&self, from: Spot, row: Option<usize>) -> Option<(usize, Spot)> {
        let top = self.top_row(from)?;
        let rows: Vec<usize> = match (row, from) {
            (Some(r), _) => vec![r],
            (None, Spot::Pile(i)) => (self.piles[i].hidden..self.piles[i].len()).collect(),
            (None, _) => vec![top],
        };
        if rows.contains(&top)
            && let Ok(&[card]) = self.cards_at(from, top)
        {
            let home = Spot::Foundation(foundation_for(card.suit));
            if self.can_move(from, top, home) {
                return Some((top, home));
            }
        }
        let mut targets: Vec<usize> = (0..PILES).filter(|&p| Spot::Pile(p) != from).collect();
        targets.sort_by_key(|&p| self.piles[p].is_empty());
        for &r in &rows {
            for &p in &targets {
                let pointless = self.piles[p].is_empty() && matches!(from, Spot::Pile(_)) && r == 0;
                if !pointless && self.can_move(from, r, Spot::Pile(p)) {
                    return Some((r, Spot::Pile(p)));
                }
            }
        }
        None
    }

    /// Once the stock and waste are empty and every card is face up, the rest plays itself.
    pub fn can_finish(&self) -> bool {
        self.phase == Phase::Playing
            && self.stock.is_empty()
            && self.waste.is_empty()
            && self.piles.iter().all(|p| p.hidden == 0)
    }

    pub fn drain_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    // ---- Actions ----

    /// Moves the cards from `row` at `from` onto `to`.
    pub fn move_cards(&mut self, from: Spot, row: usize, to: Spot) -> Result<(), MoveError> {
        if self.phase != Phase::Playing {
            return Err(MoveError::GameOver);
        }
        if from == to {
            return Err(MoveError::SameSpot);
        }
        if matches!(to, Spot::Stock | Spot::Waste) {
            return Err(MoveError::NotAPlace);
        }
        let cards = self.cards_at(from, row)?.to_vec();
        if !self.can_place(&cards, to) {
            return Err(MoveError::DoesNotFit);
        }
        let from_row = match from {
            Spot::Waste => self.waste.len() - 1,
            Spot::Foundation(i) => self.foundations[i].len() - 1,
            _ => row,
        };
        match from {
            Spot::Waste => {
                self.waste.pop();
                self.fanned = self.fanned.saturating_sub(1);
            }
            Spot::Foundation(i) => {
                self.foundations[i].pop();
            }
            Spot::Pile(i) => self.piles[i].cards.truncate(row),
            Spot::Stock => unreachable!("checked by cards_at"),
        }
        let dest = match to {
            Spot::Foundation(i) => &mut self.foundations[i],
            Spot::Pile(i) => &mut self.piles[i].cards,
            _ => unreachable!("checked above"),
        };
        let to_row = dest.len();
        dest.extend_from_slice(&cards);
        self.stats.moves += 1;
        self.events.push(Event::Moved {
            cards,
            from,
            from_row,
            to,
            to_row,
        });

        if let Spot::Pile(i) = from {
            let pile = &mut self.piles[i];
            if pile.hidden > 0 && pile.hidden == pile.len() {
                pile.hidden -= 1;
                let card = pile.cards[pile.hidden];
                self.events.push(Event::Flipped { pile: i, card });
            }
        }
        if self.cards_home() == 52 {
            self.phase = Phase::Solved;
            self.events.push(Event::Solved);
        }
        Ok(())
    }

    /// Turns over the next stock card (or three), or turns the waste back over into the
    /// stock once the stock runs out.
    pub fn draw(&mut self) -> Result<(), DrawError> {
        if self.phase != Phase::Playing {
            return Err(DrawError::GameOver);
        }
        if self.stock.is_empty() {
            if self.waste.is_empty() {
                return Err(DrawError::Empty);
            }
            let count = self.waste.len();
            // Turning the pile over puts the first card drawn back on top.
            self.stock = self.waste.drain(..).rev().collect();
            self.fanned = 0;
            self.stats.passes += 1;
            self.stats.moves += 1;
            self.events.push(Event::Recycled { count });
            return Ok(());
        }
        let n = self.draw.count().min(self.stock.len());
        let mut cards = Vec::with_capacity(n);
        for _ in 0..n {
            let card = self.stock.pop().expect("counted above");
            self.waste.push(card);
            cards.push(card);
        }
        self.fanned = n;
        self.stats.moves += 1;
        self.events.push(Event::Drew { cards });
        Ok(())
    }

    /// Plays one card home during the finish: the lowest pile top that fits its foundation.
    /// Returns false once nothing more can go.
    pub fn finish_step(&mut self) -> bool {
        if !self.can_finish() {
            return false;
        }
        let next = (0..PILES)
            .filter_map(|p| {
                let card = self.piles[p].top()?;
                let home = Spot::Foundation(foundation_for(card.suit));
                let row = self.piles[p].len() - 1;
                self.can_move(Spot::Pile(p), row, home)
                    .then_some((rank(card), p, row))
            })
            .min();
        match next {
            Some((_, p, row)) => {
                let card = self.piles[p].cards[row];
                let home = Spot::Foundation(foundation_for(card.suit));
                self.move_cards(Spot::Pile(p), row, home).is_ok()
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::Suit::*;

    fn c(suit: Suit, rank: u8) -> Card {
        Card::new(suit, rank)
    }

    fn pile(cards: &[Card], hidden: usize) -> Pile {
        Pile {
            cards: cards.to_vec(),
            hidden,
        }
    }

    /// An empty table to arrange by hand.
    fn table() -> Game {
        Game {
            stock: Vec::new(),
            waste: Vec::new(),
            fanned: 0,
            foundations: Default::default(),
            piles: Default::default(),
            draw: Draw::One,
            phase: Phase::Playing,
            stats: Stats::default(),
            events: Vec::new(),
        }
    }

    #[test]
    fn deals_the_triangle() {
        let mut g = Game::shuffled(Draw::One);
        for i in 0..PILES {
            assert_eq!(g.pile(i).len(), i + 1);
            assert_eq!(g.pile(i).hidden(), i);
        }
        assert_eq!(g.stock_len(), 52 - 28);
        let dealt = g.drain_events();
        assert_eq!(dealt.len(), 28);
        assert!(matches!(
            dealt[0],
            Event::Dealt {
                pile: 0,
                row: 0,
                face_up: true,
                ..
            }
        ));
        assert!(matches!(
            dealt[1],
            Event::Dealt {
                pile: 1,
                row: 0,
                face_up: false,
                ..
            }
        ));
    }

    #[test]
    fn piles_build_down_in_alternating_colours() {
        assert!(fits_pile(c(Hearts, 6), Some(c(Spades, 7))));
        assert!(!fits_pile(c(Diamonds, 6), Some(c(Hearts, 7))));
        assert!(!fits_pile(c(Clubs, 5), Some(c(Hearts, 7))));
        assert!(fits_pile(c(Hearts, 13), None));
        assert!(!fits_pile(c(Hearts, 12), None));
        assert!(fits_pile(c(Spades, 14), Some(c(Hearts, 2))), "ace is low");
    }

    #[test]
    fn foundations_build_up_by_suit() {
        let mut g = table();
        g.waste = vec![c(Hearts, 2), c(Hearts, 14)];
        let hearts = Spot::Foundation(foundation_for(Hearts));
        assert!(!g.can_move(Spot::Waste, 1, Spot::Foundation(foundation_for(Spades))));
        g.move_cards(Spot::Waste, 1, hearts).unwrap();
        g.move_cards(Spot::Waste, 0, hearts).unwrap();
        assert_eq!(g.foundation(foundation_for(Hearts)).len(), 2);
        assert_eq!(g.cards_home(), 2);
    }

    #[test]
    fn runs_move_together_and_uncover_a_card() {
        let mut g = table();
        g.piles[0] = pile(&[c(Clubs, 2), c(Spades, 9), c(Hearts, 8), c(Clubs, 7)], 1);
        g.piles[1] = pile(&[c(Diamonds, 10)], 0);
        assert_eq!(g.run_for(0, Spot::Pile(1)), Some(1));
        assert_eq!(g.cards_at(Spot::Pile(0), 0), Err(MoveError::FaceDown));
        g.move_cards(Spot::Pile(0), 1, Spot::Pile(1)).unwrap();
        assert_eq!(g.pile(1).len(), 4);
        assert_eq!(g.pile(0).hidden(), 0, "the 2 turned over");
        let events = g.drain_events();
        assert_eq!(
            events[0],
            Event::Moved {
                cards: vec![c(Spades, 9), c(Hearts, 8), c(Clubs, 7)],
                from: Spot::Pile(0),
                from_row: 1,
                to: Spot::Pile(1),
                to_row: 1,
            }
        );
        assert_eq!(
            events[1],
            Event::Flipped {
                pile: 0,
                card: c(Clubs, 2)
            }
        );
    }

    #[test]
    fn only_kings_fill_empty_piles() {
        let mut g = table();
        g.waste = vec![c(Hearts, 12)];
        assert_eq!(
            g.move_cards(Spot::Waste, 0, Spot::Pile(3)),
            Err(MoveError::DoesNotFit)
        );
        g.waste.push(c(Spades, 13));
        g.move_cards(Spot::Waste, 1, Spot::Pile(3)).unwrap();
        g.move_cards(Spot::Waste, 0, Spot::Pile(3)).unwrap();
        assert_eq!(g.pile(3).len(), 2);
    }

    #[test]
    fn draws_one_or_three_and_recycles() {
        let deck = standard_deck();
        let mut g = Game::with_deck(deck.clone(), Draw::Three);
        g.drain_events();
        g.draw().unwrap();
        assert_eq!(g.waste(), &[deck[28], deck[29], deck[30]]);
        assert_eq!(g.stock_len(), 21);
        while g.stock_len() > 0 {
            g.draw().unwrap();
        }
        assert_eq!(g.waste().len(), 24);
        g.draw().unwrap();
        assert_eq!(g.stock_len(), 24);
        assert_eq!(g.stats().passes, 1);
        // The same order comes round again.
        g.draw().unwrap();
        assert_eq!(g.waste(), &[deck[28], deck[29], deck[30]]);
        // Playing off the fan leaves the rest of it showing, never less than the top card.
        assert_eq!(g.fan_len(), 3);
        g.fanned -= 2;
        assert_eq!(g.fan_len(), 1);
        g.fanned = 0;
        assert_eq!(g.fan_len(), 1);

        let mut g = Game::with_deck(deck.clone(), Draw::One);
        g.draw().unwrap();
        assert_eq!(g.waste(), &[deck[28]]);
    }

    #[test]
    fn nothing_to_draw_when_both_piles_are_empty() {
        let mut g = table();
        assert_eq!(g.draw(), Err(DrawError::Empty));
    }

    #[test]
    fn best_move_sends_cards_home_first_then_to_piles() {
        let mut g = table();
        g.piles[0] = pile(&[c(Spades, 14)], 0);
        g.piles[1] = pile(&[c(Clubs, 5), c(Hearts, 8), c(Spades, 7)], 1);
        g.piles[2] = pile(&[c(Clubs, 9)], 0);
        g.piles[3] = pile(&[], 0);
        assert_eq!(
            g.best_move(Spot::Pile(0), None),
            Some((0, Spot::Foundation(foundation_for(Spades))))
        );
        // The whole run 8-7 goes on the 9, uncovering the 5.
        assert_eq!(g.best_move(Spot::Pile(1), None), Some((1, Spot::Pile(2))));
        // A lone king never shuffles to another empty pile.
        g.piles[4] = pile(&[c(Hearts, 13)], 0);
        assert_eq!(g.best_move(Spot::Pile(4), None), None);
    }

    #[test]
    fn finishing_plays_every_card_home() {
        let mut g = table();
        // Every suit laid out king to ace across four piles, all face up.
        for (i, suit) in FOUNDATION_SUITS.into_iter().enumerate() {
            let cards: Vec<Card> = (2..=13)
                .rev()
                .map(|r| c(suit, r))
                .chain([c(suit, 14)])
                .collect();
            g.piles[i] = pile(&cards, 0);
        }
        assert!(g.can_finish());
        let mut steps = 0;
        while g.finish_step() {
            steps += 1;
        }
        assert_eq!(steps, 52);
        assert_eq!(g.phase(), Phase::Solved);
        assert!(g.drain_events().contains(&Event::Solved));
        assert_eq!(g.draw(), Err(DrawError::GameOver));
    }

    #[test]
    fn random_play_never_breaks_the_rules() {
        for _ in 0..100 {
            let mut g = Game::shuffled(Draw::Three);
            for step in 0..400 {
                let spots = [Spot::Waste]
                    .into_iter()
                    .chain((0..4).map(Spot::Foundation))
                    .chain((0..PILES).map(Spot::Pile));
                let found = spots
                    .clone()
                    .find_map(|s| g.best_move(s, None).map(|m| (s, m)));
                match found {
                    // Every few steps draw anyway, so the game doesn't shuffle cards forever.
                    Some((from, (row, to))) if step % 5 != 0 => {
                        g.move_cards(from, row, to).unwrap()
                    }
                    _ => {
                        if g.draw().is_err() {
                            break;
                        }
                    }
                }
                // 52 cards, always.
                let total = g.stock_len()
                    + g.waste().len()
                    + g.cards_home()
                    + (0..PILES).map(|p| g.pile(p).len()).sum::<usize>();
                assert_eq!(total, 52);
                for p in 0..PILES {
                    let pile = g.pile(p);
                    assert!(pile.hidden() < pile.len().max(1), "top card face up");
                    for w in pile.cards()[pile.hidden()..].windows(2) {
                        assert!(fits_pile(w[1], Some(w[0])), "face-up runs stay valid");
                    }
                }
            }
        }
    }
}
