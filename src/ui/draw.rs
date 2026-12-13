//! Drawing for every screen. Everything here reads state and paints the canvas; nothing in
//! this file changes the game.

use std::collections::HashSet;

use crate::card::{Card, Suit};
use crate::game::{FOUNDATION_SUITS, Hint, PILES, Spot};

use super::anim::{Anchor, Sprite, clamp01, ease_out_cubic, flip_look, lerp};
use super::art::{self, CardLook, CardSize};
use super::canvas::Rect;
use super::layout::{Layout, Show};
use super::{Action, App, FLIP_TIME, HINT_TIME, Screen, card_span};
use crate::theme::Rgb;

type Spans = Vec<(String, Rgb)>;

fn span(text: impl Into<String>, color: Rgb) -> (String, Rgb) {
    (text.into(), color)
}

fn spans_width(spans: &[(String, Rgb)]) -> i32 {
    spans.iter().map(|(s, _)| s.chars().count() as i32).sum()
}

/// `m:ss`, or `h:mm:ss` past an hour.
fn clock_text(seconds: f32) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A key badge followed by a label, e.g. `[ q ] quit`.
struct Button {
    key: &'static str,
    label: String,
    action: Action,
    enabled: bool,
    color: Option<Rgb>,
}

impl Button {
    fn new(key: &'static str, label: impl Into<String>, action: Action) -> Self {
        Self {
            key,
            label: label.into(),
            action,
            enabled: true,
            color: None,
        }
    }

    fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn color(mut self, color: Option<Rgb>) -> Self {
        self.color = color;
        self
    }

    fn width(&self) -> i32 {
        self.key.chars().count() as i32 + 2 + 1 + self.label.chars().count() as i32
    }
}

/// How a key badge looks: lit, dim, or marking where the held cards came from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Badge {
    Lit,
    Dim,
    Source,
}

impl App {
    pub(super) fn draw_frame(&mut self) {
        let (w, h) = (self.canvas.width(), self.canvas.height());
        match self.screen {
            Screen::Title => self.draw_title_screen(),
            Screen::Play => match Layout::compute(w as u16, h as u16) {
                Some(layout) => self.draw_table(&layout),
                None => self.draw_too_small(),
            },
        }

        let flash = self.flash.2.strength(self.now) * self.flash.1;
        if flash > 0.0 {
            let full = self.canvas.full();
            self.canvas.tint_bg(full, self.flash.0, flash);
        }
        if self.result_start.is_some() {
            self.draw_result();
        }
        if self.show_rules {
            self.draw_rules();
        }
    }

    // ---- Shared widgets ----

    fn draw_spans(&mut self, x: i32, y: i32, spans: &[(String, Rgb)], max_x: i32) -> i32 {
        let mut cx = x;
        for (text, color) in spans {
            for ch in text.chars() {
                if cx >= max_x {
                    return cx - x;
                }
                self.canvas.put(cx, y, ch, *color);
                cx += 1;
            }
        }
        cx - x
    }

    fn draw_centered(&mut self, cx: i32, y: i32, spans: &[(String, Rgb)]) {
        let x = cx - spans_width(spans) / 2;
        self.draw_spans(x, y, spans, i32::MAX);
    }

    /// Draws a button and registers it as a click target. Returns its width.
    fn draw_button(&mut self, x: i32, y: i32, b: &Button) -> i32 {
        let th = self.theme;
        let width = b.width();
        let rect = Rect::new(x, y, width, 1);
        let hovered = b.enabled && rect.contains(self.mouse.0, self.mouse.1);
        let (badge_bg, badge_fg, text) = match (b.enabled, hovered) {
            (false, _) => (th.dark_gray, th.light_gray, th.light_gray),
            (true, true) => (th.light_gray, th.text, th.text),
            (true, false) => (th.mid_gray, th.text, th.text_muted),
        };
        let badge = format!(" {} ", b.key);
        for (i, ch) in badge.chars().enumerate() {
            let bx = x + i as i32;
            self.canvas.set_bg(bx, y, badge_bg);
            self.canvas.put_bold(bx, y, ch, badge_fg);
        }
        let lx = x + badge.chars().count() as i32 + 1;
        self.canvas.text(lx, y, &b.label, b.color.unwrap_or(text));
        if b.enabled {
            self.hits.push((rect, b.action));
        }
        width
    }

    /// Draws buttons in a row centred on `cx`.
    fn draw_button_row(&mut self, cx: i32, y: i32, buttons: &[Button]) {
        let gap = 3;
        let total = buttons.iter().map(Button::width).sum::<i32>()
            + gap * (buttons.len() as i32 - 1).max(0);
        let mut x = cx - total / 2;
        for b in buttons {
            x += self.draw_button(x, y, b) + gap;
        }
    }

    /// A key badge such as ` 3 `, centred under a card at `x`.
    fn draw_badge(&mut self, x: i32, y: i32, card_w: i32, key: &str, badge: Badge) {
        let th = self.theme;
        let (bg, fg) = match badge {
            Badge::Source => (th.held, th.canvas),
            Badge::Lit => (th.mid_gray, th.text),
            Badge::Dim => (th.dark_gray, th.light_gray),
        };
        let text = format!(" {key} ");
        let bx = x + (card_w - text.chars().count() as i32) / 2;
        for (i, ch) in text.chars().enumerate() {
            self.canvas.set_bg(bx + i as i32, y, bg);
            self.canvas.put_bold(bx + i as i32, y, ch, fg);
        }
    }

    fn draw_rule(&mut self, x: i32, y: i32, w: i32) {
        let th = self.theme;
        for xx in x..x + w {
            self.canvas.put(xx, y, '─', th.rule);
        }
    }

    /// A row of squares in the header, stretched or squeezed to fill the gap between the title
    /// (`left` cells) and the counters (`right` cells, the widest they get, so the row keeps its
    /// size as they grow). The squares fill from left to right, revealing a gradient that spans
    /// the whole row, and the square being filled fades in so every card counts.
    fn draw_progress(&mut self, l: &Layout, bar: Progress) {
        const GAP: i32 = 4;
        let th = self.theme;
        let c = l.content;
        let y = l.header_y;
        let caption = format!("{} {:2}/{}", bar.label, bar.done, bar.total);
        let x = c.x + bar.left + GAP;
        let width = c.right() - bar.right - GAP - x - caption.len() as i32 - 2;
        if width >= 4 {
            let filled = bar.done.min(bar.total) as f32 / bar.total.max(1) as f32 * width as f32;
            for i in 0..width {
                let along = i as f32 / (width - 1) as f32;
                let full = th.progress_start.mix(th.progress_end, along);
                let colour = th.progress_empty.mix(full, clamp01(filled - i as f32));
                self.canvas.put(x + i, y, '■', colour);
            }
            self.canvas.text(x + width + 2, y, &caption, th.text_muted);
        }
        self.draw_rule(c.x, y + 1, c.w);
    }

    fn draw_too_small(&mut self) {
        let th = self.theme;
        let (w, h) = (self.canvas.width(), self.canvas.height());
        let cy = h / 2 - 1;
        self.draw_centered(
            w / 2,
            cy,
            &[span("The table needs a bigger terminal.", th.text)],
        );
        let (min_w, min_h) = Layout::min_size();
        self.draw_centered(
            w / 2,
            cy + 1,
            &[span(
                format!("At least {min_w} × {min_h}, currently {w} × {h}."),
                th.text_muted,
            )],
        );
        self.draw_centered(w / 2, cy + 3, &[span("Q quits", th.text_subtle)]);
    }

    fn fade_in(&mut self, r: Rect, alpha: f32) {
        let th = self.theme;
        if alpha < 1.0 {
            self.canvas.tint(r, th.canvas, 1.0 - alpha);
        }
    }

    // ---- Title ----

    /// The title: the banner, then the four foundations building themselves from ace to king,
    /// every suit landing card by card. The whole game, won in two seconds.
    fn draw_title_screen(&mut self) {
        let th = self.theme;
        let (w, h) = (self.canvas.width(), self.canvas.height());
        let t = self.now - self.title_start;
        let cx = w / 2;

        // Rows above the foundations that falling cards start from.
        const DROP: i32 = 2;
        const GAP: i32 = 3;
        let block = |card_h: i32| art::TITLE_HEIGHT + 2 + 1 + 2 + DROP + card_h + 2 + 1;
        // The biggest cards that leave two rows free above and below, or failing that one.
        // Short terminals get the title and menu alone.
        let size = [4, 2].into_iter().find_map(|margin| {
            CardSize::ALL
                .into_iter()
                .find(|&s| block(s.h()) + margin <= h && s.w() * 4 + GAP * 3 + 4 <= w)
        });
        let block_h = size.map_or(art::TITLE_HEIGHT + 2 + 1 + 3 + 1, |s| block(s.h()));
        let y0 = ((h - block_h) / 2).max(0);

        // Banner: letters fade in left to right, then a single highlight sweeps across.
        let tw = art::title_width();
        if w >= tw + 4 {
            let x = cx - tw / 2;
            art::draw_title(&mut self.canvas, &th, x, y0, |i, col| {
                let alpha = clamp01((t - 0.05 * i as f32) / 0.35);
                let band = (t - 0.9) * 70.0;
                let dist = (col as f32 - band).abs();
                let glow = if dist < 6.0 {
                    (1.0 - dist / 6.0) * 0.9
                } else {
                    0.0
                };
                (th.text.mix(th.highlight, glow), alpha)
            });
        } else {
            self.draw_centered(cx, y0 + 2, &[span("S O L I T A I R E", th.text)]);
        }

        let sub_y = y0 + art::TITLE_HEIGHT + 2;
        self.draw_centered(
            cx,
            sub_y,
            &[span("build every suit from ace to king", th.text_muted)],
        );
        self.fade_in(Rect::new(0, sub_y, w, 1), clamp01((t - 0.5) / 0.4));

        let menu_y = match size {
            Some(size) => {
                let row_y = sub_y + 2 + DROP;
                self.draw_title_foundations(size, cx, row_y, GAP, DROP, t);
                row_y + size.h() + 2
            }
            None => sub_y + 3,
        };
        self.draw_button_row(
            cx,
            menu_y,
            &[
                Button::new("enter", "new game", Action::NewGame),
                Button::new("?", "how to play", Action::ToggleRules),
                Button::new("q", "quit", Action::Quit),
            ],
        );
        self.fade_in(Rect::new(0, menu_y, w, 1), clamp01((t - 1.1) / 0.4));
    }

    /// Four foundations, ace to king in every suit, dropping in one after another. They end
    /// as four kings, which glow briefly once the last one lands.
    fn draw_title_foundations(
        &mut self,
        size: CardSize,
        cx: i32,
        y: i32,
        gap: i32,
        drop: i32,
        t: f32,
    ) {
        let th = self.theme;
        const FIRST: f32 = 0.75;
        const STAGGER: f32 = 0.07;
        const EVERY: f32 = 0.1;
        const FALL: f32 = 0.16;
        let lands = |f: usize, r: usize| FIRST + f as f32 * STAGGER + r as f32 * EVERY;
        let done = lands(3, 12) + FALL;
        let glow = clamp01(1.0 - (t - done - 0.15).abs() / 0.3);

        let row_w = size.w() * 4 + gap * 3;
        for (f, suit) in FOUNDATION_SUITS.into_iter().enumerate() {
            let x = cx - row_w / 2 + f as i32 * (size.w() + gap);
            let card = |r: usize| Card::new(suit, if r == 0 { 14 } else { r as u8 + 1 });
            let landed = (0..13).filter(|&r| t >= lands(f, r) + FALL).count();

            if landed == 0 {
                // The empty foundation, waiting for its ace.
                let a = clamp01((t - 0.45 - 0.06 * f as f32) / 0.3);
                let border = th.canvas.mix(th.mid_gray, a);
                let faint = th.canvas.mix(th.suit_color(suit).mix(th.canvas, 0.6), a);
                art::draw_outline(
                    &mut self.canvas,
                    x,
                    y,
                    size,
                    &th.suit(suit).to_string(),
                    border,
                    faint,
                );
            } else {
                let mut look = CardLook::up();
                if landed == 13 && glow > 0.0 {
                    look.border = Some(th.card_border.mix(th.held, glow));
                }
                art::draw_card(&mut self.canvas, &th, x, y, size, card(landed - 1), look);
            }
            if landed < 13 && t >= lands(f, landed) {
                let p = clamp01((t - lands(f, landed)) / FALL);
                let dy = lerp(-drop as f32, 0.0, ease_out_cubic(p)).round() as i32;
                let look = CardLook {
                    alpha: clamp01(p * 3.0),
                    ..CardLook::up()
                };
                art::draw_card(&mut self.canvas, &th, x, y + dy, size, card(landed), look);
            }
        }
    }

    // ---- Table ----

    fn draw_table(&mut self, l: &Layout) {
        let th = self.theme;
        let c = l.content;

        // Header: the name, then moves and the clock on the right.
        self.canvas
            .text_bold(c.x, l.header_y, "S O L I T A I R E", th.text_muted);
        let right = [
            span("moves ", th.text_subtle),
            span(self.game.stats().moves.to_string(), th.text),
            span("   ", th.text_subtle),
            span(clock_text(self.elapsed()), th.text),
        ];
        self.draw_spans(
            c.right() - spans_width(&right),
            l.header_y,
            &right,
            c.right(),
        );
        let incoming = self
            .sprites
            .iter()
            .filter(|s| matches!(s.to, Anchor::Foundation(_)) && self.now < s.end())
            .count();
        self.draw_progress(
            l,
            Progress {
                label: "home",
                done: self.game.cards_home().saturating_sub(incoming),
                total: 52,
                left: "S O L I T A I R E".len() as i32,
                // "moves 999   59:59"
                right: 17,
            },
        );

        // Cards in flight are drawn where they're going only once they land.
        let now = self.now;
        let mut flying: HashSet<Card> = self
            .sprites
            .iter()
            .filter(|s| now < s.end())
            .map(|s| s.card)
            .collect();
        // Cards being dragged leave their place and follow the mouse instead.
        let dragged = self.dragged_cards();
        flying.extend(dragged.iter().copied());

        self.draw_piles(l, &flying);
        self.draw_stock(l);
        self.draw_waste(l, &flying);
        self.draw_foundations(l, &flying);
        self.draw_labels(l);
        self.draw_keys(l);

        // Cards still waiting to leave come first, the one leaving soonest on top, so a pile
        // waiting to fly home keeps its order. Cards already moving go over them.
        let mut sprites = std::mem::take(&mut self.sprites);
        sprites.sort_by(|a, b| {
            let (wa, wb) = (now < a.start, now < b.start);
            wb.cmp(&wa).then(if wa {
                b.start.total_cmp(&a.start)
            } else {
                a.start.total_cmp(&b.start)
            })
        });
        for s in &sprites {
            self.draw_sprite(l, s);
        }
        self.sprites = sprites;
        self.draw_dragged(l, &dragged);

        self.draw_status(l);
        self.draw_footer(l);
    }

    /// The border for the card on top at `spot`: the held colour if it's picked up, the focus
    /// colour under the cursor.
    fn spot_border(&self, spot: Spot) -> Option<Rgb> {
        let th = self.theme;
        if !self.accepting_play() {
            return None;
        }
        if self.held.is_some_and(|h| h.from == spot) {
            Some(th.held)
        } else if self.hinted(spot) {
            Some(self.hint_color())
        } else if self.cursor == Some(spot) {
            Some(th.card_focus)
        } else {
            None
        }
    }

    /// A foundation's border just after a card lands on it: a brief glow, or a longer, brighter
    /// one when a king completes the suit.
    fn landing_glow(&self, f: usize) -> Option<Rgb> {
        let th = self.theme;
        let (at, complete) = self.landings[f]?;
        let (dur, amount) = if complete {
            (super::SUIT_GLOW, 1.0)
        } else {
            (super::LAND_GLOW, 0.6)
        };
        let e = self.now - at;
        if !(0.0..dur).contains(&e) {
            return None;
        }
        let k = 1.0 - ease_out_cubic(e / dur);
        Some(th.card_border.mix(th.held, k * amount))
    }

    /// How strongly the hint shows: fully, then fading away.
    fn hint_strength(&self) -> f32 {
        match self.hint {
            Some((_, t)) => clamp01((HINT_TIME + 0.4 - (self.now - t)) / 0.4),
            None => 0.0,
        }
    }

    fn hint_color(&self) -> Rgb {
        self.theme
            .card_border
            .mix(self.theme.hint, self.hint_strength())
    }

    /// Whether the hint points at the top card of `spot`: where cards should go, a waste or
    /// foundation card to move, or the stock to draw from.
    fn hinted(&self, spot: Spot) -> bool {
        if self.hint_strength() <= 0.0 {
            return false;
        }
        match self.hint {
            Some((Hint::Draw, _)) => spot == Spot::Stock,
            Some((Hint::Move { from, to, .. }, _)) => {
                spot == to || (spot == from && !matches!(from, Spot::Pile(_)))
            }
            None => false,
        }
    }

    /// The first row of a pile that the hint says to move, if any.
    fn hinted_from(&self, pile: usize) -> Option<usize> {
        match self.hint {
            Some((Hint::Move { from, row, .. }, _))
                if from == Spot::Pile(pile) && self.hint_strength() > 0.0 =>
            {
                Some(row)
            }
            _ => None,
        }
    }

    /// The first held row of a pile, if cards are picked up from it.
    fn held_from(&self, pile: usize) -> Option<usize> {
        let held = self.held.filter(|h| h.from == Spot::Pile(pile))?;
        Some(held.row.unwrap_or(self.game.pile(pile).hidden()))
    }

    /// How a card that is turning face up looks right now, if it is.
    fn flip_state(&self, card: Card) -> Option<CardLook> {
        let &(_, start) = self.flips.iter().find(|(c, _)| *c == card)?;
        let dur = self.d(FLIP_TIME);
        if self.now < start {
            return Some(CardLook::down());
        }
        Some(flip_look(
            if dur > 0.0 {
                (self.now - start) / dur
            } else {
                1.0
            },
            0.0,
        ))
    }

    fn draw_piles(&mut self, l: &Layout, flying: &HashSet<Card>) {
        let th = self.theme;
        let size = l.card;
        let playing = self.accepting_play();
        for p in 0..PILES {
            let pile = self.game.pile(p).clone();
            let (x, y) = l.piles[p];
            if playing {
                self.hits
                    .push((l.pile_rect(p), Action::Pick(Spot::Pile(p))));
            }
            let spacing = l.pile_spacing(pile.hidden(), pile.len());
            let landed = pile.cards().iter().filter(|c| !flying.contains(c)).count();
            if landed == 0 {
                let color = match self.spot_border(Spot::Pile(p)) {
                    Some(c) => c,
                    None => th.mid_gray,
                };
                art::draw_outline(&mut self.canvas, x, y, size, "", color, th.light_gray);
            }
            let held_from = self.held_from(p);
            let hinted_from = self.hinted_from(p);
            let border = self.spot_border(Spot::Pile(p));
            let last = pile.len().saturating_sub(1);
            for (row, &card) in pile.cards().iter().enumerate() {
                let (dy, show) = spacing[row];
                if show == Show::Buried || flying.contains(&card) {
                    continue;
                }
                let face_up = row >= pile.hidden();
                let mut look = if !face_up {
                    CardLook::down()
                } else {
                    match show {
                        Show::Whole => CardLook::up(),
                        Show::Corner => CardLook::stacked(),
                        Show::Edge => CardLook {
                            edge_label: true,
                            ..CardLook::stacked()
                        },
                        Show::Buried => unreachable!(),
                    }
                };
                if face_up && let Some(flip) = self.flip_state(card) {
                    look.face_up = flip.face_up;
                    look.squash = flip.squash;
                }
                if held_from.is_some_and(|h| row >= h) {
                    look.border = Some(th.held);
                } else if hinted_from.is_some_and(|h| row >= h) {
                    look.border = Some(self.hint_color());
                } else if row == last && border.is_some() {
                    look.border = border;
                }
                art::draw_card(&mut self.canvas, &th, x, y + dy, size, card, look);

                if playing {
                    let next = spacing.get(row + 1).map_or(size.h(), |n| n.0 - dy);
                    let rect = Rect::new(x, y + dy, size.w(), next.max(1));
                    let action = if face_up {
                        Action::PickCard(p, row)
                    } else {
                        Action::Pick(Spot::Pile(p))
                    };
                    self.hits.push((rect, action));
                }
            }
        }
    }

    fn draw_stock(&mut self, l: &Layout) {
        let th = self.theme;
        let (x, y) = l.stock;
        let size = l.card;
        let count = self.game.stock_len();
        let border = self.spot_border(Spot::Stock);
        if count == 0 {
            // An empty stock turns the waste back over, if there's any waste.
            let label = if self.game.waste().is_empty() {
                ""
            } else {
                "↻"
            };
            let color = border.unwrap_or(th.mid_gray);
            art::draw_outline(&mut self.canvas, x, y, size, label, color, th.text_muted);
        } else {
            let any = Card::new(Suit::Spades, 2);
            if count > 1 && l.stock_peeks() {
                art::draw_card(&mut self.canvas, &th, x, y - 1, size, any, CardLook::down());
            }
            let look = CardLook {
                border,
                ..CardLook::down()
            };
            art::draw_card(&mut self.canvas, &th, x, y, size, any, look);
        }
        if self.accepting_play() {
            self.hits
                .push((l.card_rect((x, y)), Action::Pick(Spot::Stock)));
        }
    }

    fn draw_waste(&mut self, l: &Layout, flying: &HashSet<Card>) {
        let th = self.theme;
        let size = l.card;
        let waste = self.game.waste();
        let shown = self.game.fan_len();
        let fan: Vec<Card> = waste[waste.len() - shown..].to_vec();
        // The card under the fan shows while the fan's cards are still flying in.
        let under = waste.len().checked_sub(shown + 1).map(|i| waste[i]);
        let border = self.spot_border(Spot::Waste);
        let all_flying = fan.iter().all(|c| flying.contains(c));
        match under {
            Some(card) if all_flying => {
                let (x, y) = l.waste_pos(0);
                art::draw_card(&mut self.canvas, &th, x, y, size, card, CardLook::up());
            }
            None if all_flying => {
                let (x, y) = l.waste_pos(0);
                let color = border.unwrap_or(th.mid_gray);
                art::draw_outline(&mut self.canvas, x, y, size, "", color, th.light_gray);
            }
            _ => {}
        }
        let last = fan.len().saturating_sub(1);
        for (i, &card) in fan.iter().enumerate() {
            if flying.contains(&card) {
                continue;
            }
            let (x, y) = l.waste_pos(i);
            let mut look = if i == last {
                CardLook::up()
            } else {
                CardLook::stacked()
            };
            if i == last {
                look.border = border;
            }
            art::draw_card(&mut self.canvas, &th, x, y, size, card, look);
        }
        if self.accepting_play() {
            let top = l.waste_pos(last);
            self.hits
                .push((l.card_rect(top), Action::Pick(Spot::Waste)));
        }
    }

    fn draw_foundations(&mut self, l: &Layout, flying: &HashSet<Card>) {
        let th = self.theme;
        let size = l.card;
        for (i, suit) in FOUNDATION_SUITS.into_iter().enumerate() {
            let (x, y) = l.foundations[i];
            let border = self.spot_border(Spot::Foundation(i));
            let top = self
                .game
                .foundation(i)
                .iter()
                .rev()
                .find(|c| !flying.contains(c))
                .copied();
            match top {
                Some(card) => {
                    let look = CardLook {
                        border: border.or(self.landing_glow(i)),
                        ..CardLook::up()
                    };
                    art::draw_card(&mut self.canvas, &th, x, y, size, card, look);
                }
                None => {
                    let color = border.unwrap_or(th.mid_gray);
                    let label = th.suit(suit).to_string();
                    let faint = th.suit_color(suit).mix(th.canvas, 0.6);
                    art::draw_outline(&mut self.canvas, x, y, size, &label, color, faint);
                }
            }
            if self.accepting_play() {
                self.hits
                    .push((l.card_rect((x, y)), Action::Pick(Spot::Foundation(i))));
            }
        }
    }

    /// Whether the held cards could go on `to`.
    fn held_fits(&self, to: Spot) -> bool {
        let Some(held) = self.held else {
            return false;
        };
        match (held.row, held.from) {
            (Some(row), from) => self.game.can_move(from, row, to),
            (None, Spot::Pile(p)) => self.game.run_for(p, to).is_some(),
            (None, from) => self
                .game
                .top_row(from)
                .is_some_and(|row| self.game.can_move(from, row, to)),
        }
    }

    /// The badge for `spot`: while holding cards, lit where they fit and dim elsewhere.
    fn badge_for(&self, spot: Spot) -> Badge {
        match self.held {
            Some(h) if h.from == spot => Badge::Source,
            Some(_) if self.held_fits(spot) => Badge::Lit,
            Some(_) => Badge::Dim,
            None => Badge::Lit,
        }
    }

    /// Key hints under the stock, waste and foundations.
    fn draw_labels(&mut self, l: &Layout) {
        if !self.accepting_play() {
            return;
        }
        let w = l.card.w();
        let y = l.labels_y;
        let stock = if self.held.is_some() {
            Badge::Dim
        } else {
            Badge::Lit
        };
        self.draw_badge(l.stock.0, y, w, "d", stock);
        let waste = match self.held {
            Some(h) if h.from == Spot::Waste => Badge::Source,
            _ if self.game.waste().is_empty() => Badge::Dim,
            Some(_) => Badge::Dim,
            None => Badge::Lit,
        };
        self.draw_badge(l.waste.0, y, w, "w", waste);
        for (i, &(x, _)) in l.foundations.iter().enumerate() {
            let badge = self.badge_for(Spot::Foundation(i));
            self.draw_badge(x, y, w, "f", badge);
        }
    }

    /// A key badge under each pile.
    fn draw_keys(&mut self, l: &Layout) {
        if !self.accepting_play() {
            return;
        }
        for p in 0..PILES {
            let badge = self.badge_for(Spot::Pile(p));
            self.draw_badge(
                l.piles[p].0,
                l.keys_y,
                l.card.w(),
                &(p + 1).to_string(),
                badge,
            );
        }
    }

    fn anchor_pos(&self, l: &Layout, anchor: Anchor) -> (f32, f32) {
        let (x, y) = match anchor {
            Anchor::Stock => l.stock,
            Anchor::Waste(i) => l.waste_pos(i),
            Anchor::Foundation(i) => l.foundations[i],
            Anchor::Pile {
                pile,
                row,
                hidden,
                len,
            } => l.pile_pos(pile, row, hidden, len),
            Anchor::At(x, y) => (x, y),
        };
        (x as f32, y as f32)
    }

    /// The cards being dragged, under the mouse, overlapping like a pile.
    fn draw_dragged(&mut self, l: &Layout, cards: &[Card]) {
        let th = self.theme;
        let (x, y) = self.drag_origin();
        let last = cards.len().saturating_sub(1);
        for (k, &card) in cards.iter().enumerate() {
            let mut look = if k == last {
                CardLook::up()
            } else {
                CardLook::stacked()
            };
            look.border = Some(th.held);
            let cy = y + k as i32 * super::DRAG_STEP;
            art::draw_card(&mut self.canvas, &th, x, cy, l.card, card, look);
        }
    }

    fn draw_sprite(&mut self, l: &Layout, s: &Sprite) {
        let th = self.theme;
        let from = self.anchor_pos(l, s.from);
        let to = self.anchor_pos(l, s.to);
        let (x, y, mut look) = s.pose(self.now, from, to);
        let y = y.max(l.header_y + 2);
        look.stacked = true;
        art::draw_card(&mut self.canvas, &th, x, y, l.card, s.card, look);
    }

    /// The line above the footer: the latest message on the left, the draw mode on the right.
    fn draw_status(&mut self, l: &Layout) {
        let th = self.theme;
        let c = l.content;
        let stats = self.game.stats();
        let right = if self.stuck && self.accepting_play() {
            vec![span("out of moves", th.warning)]
        } else {
            let mut right = vec![
                span("stock ", th.text_subtle),
                span(self.game.stock_len().to_string(), th.text_muted),
                span(
                    format!(" · draw {}", self.game.draw_mode().count()),
                    th.text_subtle,
                ),
            ];
            if stats.passes > 0 {
                right.push(span(
                    format!(" · pass {}", stats.passes + 1),
                    th.text_subtle,
                ));
            }
            right
        };
        let rx = c.right() - spans_width(&right);
        self.draw_spans(rx, l.status_y, &right, c.right());

        let Some(line) = self.log.last().cloned() else {
            return;
        };
        let appear = if self.config.reduced_motion {
            1.0
        } else {
            clamp01((self.now - line.at) / 0.25)
        };
        let spans: Spans = line
            .spans
            .iter()
            .map(|(t, col)| (t.clone(), th.canvas.mix(*col, appear)))
            .collect();
        let slide = ((1.0 - ease_out_cubic(appear)) * 2.0).round() as i32;
        self.draw_spans(c.x - slide, l.status_y, &spans, rx - 2);
    }

    fn draw_footer(&mut self, l: &Layout) {
        let th = self.theme;
        let c = l.content;
        self.draw_rule(c.x, l.footer_y - 1, c.w);
        let playing = self.accepting_play();
        let confirm = self
            .confirm
            .filter(|&(_, deadline)| self.now <= deadline)
            .map(|(a, _)| a);
        let label = |action: Action, normal: &'static str| -> (&'static str, Option<Rgb>) {
            if confirm == Some(action) {
                ("again", Some(th.warning))
            } else {
                (normal, None)
            }
        };
        let (replay, replay_color) = label(Action::Replay, "replay");
        let (restart, restart_color) = label(Action::NewGame, "new deal");
        let (quit, quit_color) = label(Action::Quit, "quit");

        let buttons = [
            Button::new("u", "undo", Action::Undo).enabled(playing && !self.history.is_empty()),
            Button::new("t", "hint", Action::Hint).enabled(playing),
            Button::new("?", "rules", Action::ToggleRules),
            Button::new("p", replay, Action::Replay).color(replay_color),
            Button::new("r", restart, Action::NewGame).color(restart_color),
            Button::new("q", quit, Action::Quit).color(quit_color),
        ];
        // Keep spacing stable when a button changes to its confirmation prompt.
        let gap = if c.w >= 76 {
            3
        } else if c.w >= 70 {
            2
        } else {
            1
        };
        let mut x = c.x;
        for b in &buttons {
            x += self.draw_button(x, l.footer_y, b) + gap;
        }
        x -= gap;

        let tip = "arrows move  enter pick";
        let tx = c.right() - tip.chars().count() as i32;
        if playing && tx > x + gap {
            self.canvas.text(tx, l.footer_y, tip, th.text_subtle);
        }
    }

    // ---- Overlays ----

    /// Two staggered pairs of bursts behind the victory panel.
    fn draw_sparks(&mut self, panel: Rect, t: f32) {
        let th = self.theme;
        for burst in 0..4 {
            let p = t - 0.15 * burst as f32;
            if !(0.0..1.0).contains(&p) {
                continue;
            }
            let x = if burst % 2 == 0 {
                panel.x
            } else {
                panel.right() - 1
            };
            let y = panel.y + if burst < 2 { 4 } else { panel.h - 5 };
            for i in 0..18 {
                let angle = std::f32::consts::TAU * i as f32 / 18.0;
                let radius = ease_out_cubic(p) * (5 + i % 4) as f32;
                let dx = 2.0 * radius * angle.cos();
                let dy = radius * angle.sin() + 6.0 * p * p;
                let colour = [th.highlight, th.text, th.card_focus][i % 3];
                let ch = if p < 0.4 { '✦' } else { '·' };
                self.canvas.put(
                    x + dx.round() as i32,
                    y + dy.round() as i32,
                    ch,
                    colour.mix(th.canvas, p * p),
                );
            }
        }
    }

    fn draw_result(&mut self) {
        self.hits.clear();
        let th = self.theme;
        let Some(start) = self.result_start else {
            return;
        };
        let (w, h) = (self.canvas.width(), self.canvas.height());
        let t = self.now - start;
        let a = ease_out_cubic(t / 0.35);
        let full = self.canvas.full();
        self.canvas.tint(full, th.canvas, 0.65 * a);

        let pw = 58.min(w - 2);
        let ph = 18.min(h);
        let px = (w - pw) / 2;
        let py = (h - ph) / 2 + ((1.0 - a) * 2.0).round() as i32;
        let panel = Rect::new(px, py, pw, ph);
        if !self.config.reduced_motion {
            self.draw_sparks(panel, t);
        }
        art::draw_panel(&mut self.canvas, panel, th.surface, th.mid_gray);
        let cx = px + pw / 2;

        let stats = self.game.stats();
        self.draw_centered(cx, py + 3, &[span("S O L V E D", th.text)]);
        for x in px..px + pw {
            if let Some(cell) = self.canvas.cell_mut(x, py + 3)
                && cell.ch != ' '
            {
                cell.bold = true;
            }
        }
        self.draw_centered(
            cx,
            py + 5,
            &[span(
                format!("All 52 cards home in {} moves.", stats.moves),
                th.text_muted,
            )],
        );

        self.draw_centered(cx, py + 7, &[span("time", th.text_subtle)]);
        let elapsed = self.elapsed() * ease_out_cubic((t - 0.2) / 0.9);
        let digits = clock_text(elapsed);
        let dw = art::small_text_width(&digits);
        art::draw_small_text(&mut self.canvas, cx - dw / 2, py + 9, &digits, th.text);

        let stat = |label: &str, value: u32| {
            [
                span(format!("{label} "), th.text_subtle),
                span(value.to_string(), th.text_muted),
            ]
        };
        let mut line: Spans = Vec::new();
        for (i, (label, value)) in [
            ("moves", stats.moves),
            ("passes", stats.passes + 1),
            ("undos", self.undos),
        ]
        .into_iter()
        .enumerate()
        {
            if i > 0 {
                line.push(span("   ", th.text_subtle));
            }
            line.extend(stat(label, value));
        }
        self.draw_centered(cx, py + 13, &line);

        self.draw_button_row(
            cx,
            py + 15,
            &[
                Button::new("enter", "new deal", Action::NewGame),
                Button::new("p", "replay", Action::Replay),
                Button::new("q", "quit", Action::Quit),
            ],
        );
        self.fade_in(panel, a);
    }

    fn draw_rules(&mut self) {
        let th = self.theme;
        let (w, h) = (self.canvas.width(), self.canvas.height());
        let full = self.canvas.full();
        self.canvas.tint(full, th.canvas, 0.75);

        let m = th.text_muted;
        let t = th.text;
        let card = |c: Card| card_span(&th, c);
        let lines: Vec<Spans> = vec![
            vec![span("H O W   T O   P L A Y", t)],
            vec![],
            vec![span(
                "Build all four suits up from ace to king on the foundations.",
                m,
            )],
            vec![],
            vec![
                span("Piles  ", t),
                span("build down in alternating colours: ", m),
                card(Card::new(Suit::Hearts, 6)),
                span(" on ", m),
                card(Card::new(Suit::Spades, 7)),
                span(".", m),
            ],
            vec![span(
                "       Face-up runs move together. Only a king fills an empty pile.",
                m,
            )],
            vec![span(
                "       A face-down card turns over once nothing covers it.",
                m,
            )],
            vec![
                span("Stock  ", t),
                span(
                    "turns over one card at a time (or three, with draw = 3).",
                    m,
                ),
            ],
            vec![span(
                "       When it runs out, the waste turns back over to refill it.",
                m,
            )],
            vec![],
            vec![
                span("Move   ", t),
                span("pick a place to take cards from, then where they go:", m),
            ],
            vec![span(
                "       3 then 5 moves pile 3's run onto pile 5. Pick the same place",
                m,
            )],
            vec![span(
                "       twice (3 3) and the cards go wherever they fit best.",
                m,
            )],
            vec![],
            vec![
                span("Keys   ", t),
                span(
                    "1-7 piles  w waste  f home  d draw  u undo  t hint  p replay",
                    m,
                ),
            ],
            vec![span(
                "       arrows and enter work too, and so does the mouse: click or drag.",
                m,
            )],
        ];
        let pw = 78.min(w - 2);
        let ph = (lines.len() as i32 + 7).min(h);
        let px = (w - pw) / 2;
        let py = (h - ph) / 2;
        art::draw_panel(
            &mut self.canvas,
            Rect::new(px, py, pw, ph),
            th.surface,
            th.mid_gray,
        );
        for (i, line) in lines.iter().enumerate() {
            self.draw_spans(px + 5, py + 3 + i as i32, line, px + pw - 2);
        }
        for x in px + 5..px + pw - 2 {
            if let Some(cell) = self.canvas.cell_mut(x, py + 3) {
                cell.bold = true;
            }
        }
        self.draw_centered(
            px + pw / 2,
            py + ph - 2,
            &[span("press any key to close", th.text_subtle)],
        );
    }
}

/// What the header's progress row shows, and the room around it.
struct Progress<'a> {
    label: &'a str,
    done: usize,
    total: usize,
    /// Cells taken by the title on the left and the counters on the right.
    left: i32,
    right: i32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_reads_minutes_and_seconds() {
        assert_eq!(clock_text(0.0), "0:00");
        assert_eq!(clock_text(65.9), "1:05");
        assert_eq!(clock_text(3725.0), "1:02:05");
    }
}
