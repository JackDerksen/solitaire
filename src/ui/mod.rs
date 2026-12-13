//! Everything between the terminal and the rules: input, animation timeline and drawing.
//!
//! The game state in [`Game`] always changes instantly. The UI keeps a separate *visual* state
//! (cards in flight, cards turning over) that catches up over a few hundred milliseconds.
//! Every card in the deck is unique, so a card that's flying somewhere is simply skipped where
//! the game says it now is, until it lands. Any action key fast-forwards the visuals first,
//! so animations never slow down a player who knows what they want.
//!
//! Moving cards is a pick-up-and-put-down affair: choose where to take cards from, then where
//! they go. Choosing the same place twice sends them wherever they fit best.

mod anim;
mod art;
mod canvas;
mod draw;
mod layout;

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use minui::{Event, KeyKind, UpdateAction, Window};

use crate::card::Card;
use crate::config::Config;
use crate::game::{
    DrawError, Event as GameEvent, FOUNDATION_SUITS, Game, Hint, MoveError, PILES, Phase, Spot,
    Table, foundation_for,
};
use crate::theme::{CardBack, Rgb, Theme};
use anim::{Anchor, Cue, Motion, Pulse, Sprite};
use canvas::{Canvas, Rect};

/// Seconds a dealt card takes to travel from the stock to its place.
const DEAL_TIME: f32 = 0.3;
/// Seconds between cards in the opening deal.
const DEAL_STAGGER: f32 = 0.035;
/// Seconds a moved card takes to fly to its new place.
const MOVE_TIME: f32 = 0.22;
/// Seconds a card takes to turn over in place.
const FLIP_TIME: f32 = 0.24;
/// Seconds between cards flying home once the game plays itself out.
const FINISH_STAGGER: f32 = 0.06;
/// Seconds a "press again to confirm" prompt stays armed.
const CONFIRM_WINDOW: f32 = 2.5;
/// Undo steps kept.
const HISTORY: usize = 1000;
/// Rows between cards dragged together.
const DRAG_STEP: i32 = 2;
/// Seconds a foundation glows after a card lands on it, and after a king completes it.
const LAND_GLOW: f32 = 0.35;
const SUIT_GLOW: f32 = 0.9;
/// Seconds a hint's highlight stays up before fading.
const HINT_TIME: f32 = 2.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Title,
    Play,
}

/// Everything the player can ask for, from keys or clicks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    /// Pick up from, or put down on, a place.
    Pick(Spot),
    /// Pick up a pile's cards from this row up (a click on a particular card).
    PickCard(usize, usize),
    /// Send cards to their foundation.
    Home,
    Draw,
    Undo,
    Hint,
    Cancel,
    Move(Dir),
    Confirm,
    NewGame,
    Replay,
    ToggleRules,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// Cards picked up and waiting to be put down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    from: Spot,
    /// For a pile, the row the run starts at; `None` lets the destination decide.
    row: Option<usize>,
}

/// Cards being dragged with the mouse.
#[derive(Clone, Copy, Debug)]
struct Drag {
    /// Where the mouse holds the first card, from its top left corner.
    grab: (i32, i32),
    /// Where the mouse went down, and where it is now.
    start: (i32, i32),
    at: (i32, i32),
}

impl Drag {
    /// A press only becomes a drag once the mouse moves.
    fn moved(&self) -> bool {
        self.at != self.start
    }
}

#[derive(Clone, Debug)]
struct LogLine {
    spans: Vec<(String, Rgb)>,
    at: f32,
}

pub struct App {
    config: Config,
    theme: Theme,
    clock: Instant,
    now: f32,
    last_tick: f32,
    was_animating: bool,
    quit: bool,

    screen: Screen,
    title_start: f32,
    show_rules: bool,
    game: Game,
    // Keep the opening state, including deal events, for exact replays.
    opening: Game,
    /// The game before each move, for undo.
    history: Vec<Game>,
    undos: u32,
    /// When the first move was made, and when the last card went home.
    started: Option<f32>,
    solved_at: Option<f32>,
    /// The clock's last shown second, so it redraws when it ticks over.
    shown_second: i64,

    // Visual state that trails the game state.
    sprites: Vec<Sprite>,
    /// Cards turning face up where they lie, and when they start to.
    flips: Vec<(Card, f32)>,
    cues: Vec<(f32, Cue)>,
    flash: (Rgb, f32, Pulse),
    /// When a card last landed on each foundation, and whether it finished the suit.
    landings: [Option<(f32, bool)>; 4],
    result_start: Option<f32>,

    // Interaction
    held: Option<Held>,
    drag: Option<Drag>,
    /// The hint on show, and when it was asked for.
    hint: Option<(Hint, f32)>,
    /// Whether the game is out of useful moves.
    stuck: bool,
    cursor: Option<Spot>,
    cursor_from_mouse: bool,
    confirm: Option<(Action, f32)>,
    mouse: (i32, i32),
    hits: Vec<(Rect, Action)>,
    log: Vec<LogLine>,

    canvas: Canvas,
}

impl App {
    pub fn new(config: Config) -> Self {
        let game = Game::shuffled(config.draw);
        Self::with_game(config, game)
    }

    fn with_game(config: Config, game: Game) -> Self {
        let clock = Instant::now();
        let mut theme = config.theme;
        theme.back = config.card_back.unwrap_or_else(|| CardBack::random(None));
        let reduced_motion = config.reduced_motion;
        Self {
            config,
            theme,
            clock,
            now: 0.0,
            last_tick: 0.0,
            was_animating: true,
            quit: false,
            screen: Screen::Title,
            title_start: if reduced_motion { -100.0 } else { 0.0 },
            show_rules: false,
            // The deal's events wait until the game starts, so it plays out on screen.
            opening: game.clone(),
            game,
            history: Vec::new(),
            undos: 0,
            started: None,
            solved_at: None,
            shown_second: -1,
            sprites: Vec::new(),
            flips: Vec::new(),
            cues: Vec::new(),
            flash: (theme.held, 0.0, Pulse::IDLE),
            landings: [None; 4],
            result_start: None,
            held: None,
            drag: None,
            hint: None,
            stuck: false,
            cursor: None,
            cursor_from_mouse: false,
            confirm: None,
            mouse: (-1, -1),
            hits: Vec::new(),
            log: Vec::new(),
            canvas: Canvas::new(),
        }
    }

    /// Scales an animation duration; zero when reduced motion is on.
    fn d(&self, seconds: f32) -> f32 {
        if self.config.reduced_motion {
            0.0
        } else {
            seconds
        }
    }

    fn tick_clock(&mut self) {
        self.now = self.clock.elapsed().as_secs_f32();
    }

    // ---- Run loop hooks ----

    pub fn update(&mut self, event: Event) -> UpdateAction {
        self.tick_clock();
        let action = match event {
            Event::Frame => return self.on_frame(),
            Event::KeyWithModifiers(k) => {
                if k.mods.ctrl && matches!(k.key, KeyKind::Char('c' | 'q')) {
                    return UpdateAction::Exit;
                }
                self.key_action(k.key)
            }
            Event::Character(c) => self.key_action(KeyKind::Char(c)),
            Event::Enter => self.key_action(KeyKind::Enter),
            Event::Escape => self.key_action(KeyKind::Escape),
            Event::KeyLeft => self.key_action(KeyKind::Left),
            Event::KeyRight => self.key_action(KeyKind::Right),
            Event::KeyUp => self.key_action(KeyKind::Up),
            Event::KeyDown => self.key_action(KeyKind::Down),
            Event::Tab => self.key_action(KeyKind::Tab),
            Event::Backspace => self.key_action(KeyKind::Backspace),
            Event::MouseMove { x, y } => {
                self.on_mouse_move(x as i32, y as i32);
                return UpdateAction::Redraw;
            }
            Event::MouseClick { x, y, .. } => {
                let (x, y) = (x as i32, y as i32);
                self.on_mouse_move(x, y);
                let grabbed = self.hit_rect(x, y);
                let action = self.click_action(x, y);
                if let Some(action) = action {
                    self.act(action);
                }
                self.start_drag(grabbed, (x, y));
                return if self.quit {
                    UpdateAction::Exit
                } else {
                    UpdateAction::Redraw
                };
            }
            Event::MouseDrag { x, y, .. } => {
                let (x, y) = (x as i32, y as i32);
                self.on_mouse_move(x, y);
                if let Some(drag) = self.drag.as_mut() {
                    drag.at = (x, y);
                }
                return UpdateAction::Redraw;
            }
            Event::MouseRelease { x, y, .. } => {
                self.end_drag(x as i32, y as i32);
                return UpdateAction::Redraw;
            }
            Event::Resize { .. } => return UpdateAction::Redraw,
            _ => None,
        };
        if let Some(action) = action {
            self.act(action);
        }
        if self.quit {
            UpdateAction::Exit
        } else {
            UpdateAction::Redraw
        }
    }

    pub fn draw(&mut self, window: &mut dyn Window) -> minui::Result<()> {
        let th = self.theme;
        self.tick_clock();
        let (w, h) = window.get_size();
        self.canvas.reset(w, h, th.canvas);
        self.hits.clear();
        self.draw_frame();
        self.canvas.blit(window, 0)?;
        window.end_frame()
    }

    fn on_frame(&mut self) -> UpdateAction {
        self.last_tick = self.now;
        self.run_due_cues();
        let now = self.now;
        self.sprites.retain(|s| s.end() > now);
        let flip = self.d(FLIP_TIME);
        self.flips.retain(|&(_, t)| t + flip > now);

        if let Some((_, deadline)) = self.confirm
            && self.now > deadline
        {
            self.confirm = None;
            return UpdateAction::Redraw;
        }
        // The clock in the header ticks once a second.
        let second = self.elapsed().floor() as i64;
        if self.screen == Screen::Play && second != self.shown_second {
            self.shown_second = second;
            return UpdateAction::Redraw;
        }

        // Keep drawing while anything moves, plus one frame to show where it settled.
        let animating = self.is_animating();
        let redraw = animating || self.was_animating;
        self.was_animating = animating;
        if redraw {
            UpdateAction::Redraw
        } else {
            UpdateAction::SkipRedraw
        }
    }

    fn is_animating(&self) -> bool {
        let now = self.now;
        self.is_busy()
            || self.flash.2.strength(now) > 0.0
            || (self.screen == Screen::Title && now - self.title_start < 3.0)
            || self.result_start.is_some_and(|t| now - t < 1.5)
            || self.hint.is_some_and(|(_, t)| now - t < HINT_TIME + 0.5)
            || self
                .landings
                .iter()
                .flatten()
                .any(|&(t, _)| now - t < SUIT_GLOW + 0.1)
            || self.log.last().is_some_and(|l| now - l.at < 0.4)
    }

    /// True while the visuals still lag behind the game state.
    fn is_busy(&self) -> bool {
        !self.cues.is_empty() || !self.sprites.is_empty() || !self.flips.is_empty()
    }

    fn accepting_play(&self) -> bool {
        self.game.phase() == Phase::Playing && !self.show_rules
    }

    /// Seconds of play so far, stopping when the game is won.
    fn elapsed(&self) -> f32 {
        match (self.started, self.solved_at) {
            (Some(start), Some(end)) => end - start,
            (Some(start), None) => self.now - start,
            _ => 0.0,
        }
    }

    // ---- Input ----

    fn key_action(&mut self, key: KeyKind) -> Option<Action> {
        let key = match key {
            KeyKind::Char(c) => KeyKind::Char(c.to_ascii_lowercase()),
            other => other,
        };
        if self.show_rules {
            return Some(Action::ToggleRules);
        }
        if self.result_start.is_some() {
            return match key {
                KeyKind::Char('p') => Some(Action::Replay),
                KeyKind::Enter | KeyKind::Char(' ' | 'n' | 'r') => Some(Action::NewGame),
                KeyKind::Char('q') => Some(Action::Quit),
                KeyKind::Char('?') => Some(Action::ToggleRules),
                _ => None,
            };
        }
        match self.screen {
            Screen::Title => match key {
                KeyKind::Enter | KeyKind::Char(' ' | 'n') => Some(Action::NewGame),
                KeyKind::Char('?') => Some(Action::ToggleRules),
                KeyKind::Char('q') | KeyKind::Escape => Some(Action::Quit),
                _ => {
                    // Any other key just finishes the intro.
                    self.title_start = self.title_start.min(self.now - 10.0);
                    None
                }
            },
            Screen::Play => match key {
                KeyKind::Char(c @ '1'..='7') => {
                    Some(Action::Pick(Spot::Pile(c as usize - '1' as usize)))
                }
                KeyKind::Char('w') => Some(Action::Pick(Spot::Waste)),
                KeyKind::Char('f') => Some(Action::Home),
                KeyKind::Char('d' | ' ') => Some(Action::Draw),
                KeyKind::Char('u') | KeyKind::Backspace => Some(Action::Undo),
                KeyKind::Char('t') => Some(Action::Hint),
                KeyKind::Left | KeyKind::Char('h') => Some(Action::Move(Dir::Left)),
                KeyKind::Right | KeyKind::Char('l') | KeyKind::Tab => {
                    Some(Action::Move(Dir::Right))
                }
                KeyKind::Up | KeyKind::Char('k') => Some(Action::Move(Dir::Up)),
                KeyKind::Down | KeyKind::Char('j') => Some(Action::Move(Dir::Down)),
                KeyKind::Enter => Some(Action::Confirm),
                KeyKind::Escape => Some(Action::Cancel),
                KeyKind::Char('p') => Some(Action::Replay),
                KeyKind::Char('r') => Some(Action::NewGame),
                KeyKind::Char('q') => Some(Action::Quit),
                KeyKind::Char('?') => Some(Action::ToggleRules),
                _ => None,
            },
        }
    }

    fn click_action(&mut self, x: i32, y: i32) -> Option<Action> {
        if self.show_rules {
            return Some(Action::ToggleRules);
        }
        self.hit(x, y)
    }

    fn hit_rect(&self, x: i32, y: i32) -> Option<(Rect, Action)> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .copied()
    }

    /// After a press that picked cards up, gets ready to drag them.
    fn start_drag(&mut self, grabbed: Option<(Rect, Action)>, at: (i32, i32)) {
        self.drag = None;
        let (Some(held), Some((rect, action))) = (self.held, grabbed) else {
            return;
        };
        let on_held = match action {
            Action::PickCard(p, _) => held.from == Spot::Pile(p),
            Action::Pick(spot) => held.from == spot,
            _ => false,
        };
        if on_held {
            self.drag = Some(Drag {
                grab: (at.0 - rect.x, (at.1 - rect.y).min(1)),
                start: at,
                at,
            });
        }
    }

    /// The cards being dragged, once the mouse has moved.
    fn dragged_cards(&self) -> Vec<Card> {
        match (self.drag, self.held) {
            (Some(drag), Some(held)) if drag.moved() => self
                .game
                .cards_at(held.from, self.held_row(held))
                .map(<[Card]>::to_vec)
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// The top left corner of the first dragged card.
    fn drag_origin(&self) -> (i32, i32) {
        match self.drag {
            Some(d) => (d.at.0 - d.grab.0, d.at.1 - d.grab.1),
            None => (0, 0),
        }
    }

    /// Letting go of dragged cards puts them down where they're dropped, or sends them back.
    fn end_drag(&mut self, x: i32, y: i32) {
        let cards = self.dragged_cards();
        let origin = self.drag_origin();
        let Some(_) = self.drag.take() else {
            return;
        };
        let Some(held) = self.held else {
            return;
        };
        if cards.is_empty() {
            // A press and release in one place: the cards stay held for a click elsewhere.
            return;
        }
        let target = match self.hit(x, y) {
            Some(Action::Pick(spot)) => Some(spot),
            Some(Action::PickCard(p, _)) => Some(Spot::Pile(p)),
            _ => None,
        };
        let moves = self.game.stats().moves;
        if let Some(to) = target.filter(|&to| to != held.from && to != Spot::Stock) {
            self.finish_animations();
            self.held = None;
            self.put_down(
                Held {
                    from: held.from,
                    row: Some(self.held_row(held)),
                },
                to,
            );
        }
        let placed = self.game.stats().moves != moves;
        self.held = None;
        // The cards fly on from where they were let go: to their new place, or back home.
        if placed {
            for sprite in &mut self.sprites {
                if let Some(k) = cards.iter().position(|&c| c == sprite.card) {
                    sprite.from = Anchor::At(origin.0, origin.1 + k as i32 * DRAG_STEP);
                }
            }
        } else {
            let places = card_places(&self.game);
            for (k, &card) in cards.iter().enumerate() {
                if let Some(&(_, Some(to), _)) = places.iter().find(|(c, _, _)| *c == card) {
                    self.sprites.push(Sprite {
                        card,
                        from: Anchor::At(origin.0, origin.1 + k as i32 * DRAG_STEP),
                        to,
                        start: self.now,
                        dur: self.d(MOVE_TIME),
                        motion: Motion::Fly,
                    });
                }
            }
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<Action> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|&(_, a)| a)
    }

    fn on_mouse_move(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        if self.screen != Screen::Play {
            return;
        }
        match self.hit(x, y) {
            Some(Action::Pick(spot)) => {
                self.cursor = Some(spot);
                self.cursor_from_mouse = true;
            }
            Some(Action::PickCard(pile, _)) => {
                self.cursor = Some(Spot::Pile(pile));
                self.cursor_from_mouse = true;
            }
            _ if self.cursor_from_mouse => self.cursor = None,
            _ => {}
        }
    }

    fn act(&mut self, action: Action) {
        // Actions that change the game first let the visuals catch up.
        if matches!(
            action,
            Action::Pick(_)
                | Action::PickCard(..)
                | Action::Home
                | Action::Draw
                | Action::Undo
                | Action::Hint
                | Action::Confirm
        ) && self.screen == Screen::Play
        {
            self.finish_animations();
        }

        match action {
            Action::ToggleRules => self.show_rules = !self.show_rules,
            Action::Quit => {
                if self.needs_confirm() && !self.confirmed(Action::Quit) {
                    self.arm_confirm(Action::Quit, "Press Q again to quit.");
                } else {
                    self.quit = true;
                }
            }
            Action::Replay => {
                if self.needs_confirm() && !self.confirmed(Action::Replay) {
                    self.arm_confirm(Action::Replay, "Press P again to replay this deal.");
                } else {
                    self.start_game(true);
                }
            }
            Action::NewGame => {
                if self.needs_confirm() && !self.confirmed(Action::NewGame) {
                    self.arm_confirm(Action::NewGame, "Press R again to abandon this deal.");
                } else {
                    self.start_game(false);
                }
            }
            Action::Pick(spot) => self.pick(spot, None),
            Action::PickCard(pile, row) => self.pick(Spot::Pile(pile), Some(row)),
            Action::Home => self.home(),
            Action::Draw => {
                self.held = None;
                self.draw_card();
            }
            Action::Undo => self.undo(),
            Action::Hint => self.show_hint(),
            Action::Cancel => {
                if self.held.take().is_none() {
                    self.cursor = None;
                }
            }
            Action::Move(dir) => self.move_cursor(dir),
            Action::Confirm => match (self.cursor, self.held) {
                (Some(spot), _) => self.pick(spot, None),
                (None, Some(held)) => self.pick(held.from, held.row),
                (None, None) => {}
            },
        }
    }

    /// A game counts as started, and worth confirming before throwing away, after one move.
    fn needs_confirm(&self) -> bool {
        self.screen == Screen::Play
            && self.game.phase() == Phase::Playing
            && self.started.is_some()
            && !self.stuck
    }

    fn confirmed(&self, action: Action) -> bool {
        matches!(self.confirm, Some((a, deadline)) if a == action && self.now <= deadline)
    }

    fn arm_confirm(&mut self, action: Action, text: &str) {
        self.confirm = Some((action, self.now + CONFIRM_WINDOW));
        self.warn(text);
    }

    // ---- Picking up and putting down ----

    /// Picks up from `spot`, or puts the held cards down there. Choosing where the cards came
    /// from sends them wherever they fit best.
    fn pick(&mut self, spot: Spot, row: Option<usize>) {
        if !self.accepting_play() {
            return;
        }
        if spot == Spot::Stock {
            self.held = None;
            self.draw_card();
            return;
        }
        match self.held {
            Some(held) if held.from == spot && (row.is_none() || row == held.row) => {
                self.held = None;
                self.auto_move(held);
            }
            Some(held) if matches!(spot, Spot::Pile(_) | Spot::Foundation(_)) => {
                self.held = None;
                self.put_down(held, spot);
            }
            // Choosing the waste while holding something picks it up instead.
            _ => self.pick_up(spot, row),
        }
    }

    fn pick_up(&mut self, spot: Spot, row: Option<usize>) {
        if self.game.top_row(spot).is_none() {
            self.held = None;
            self.warn(match spot {
                Spot::Waste => "The waste is empty. Draw from the stock.",
                _ => "Nothing to pick up there.",
            });
            return;
        }
        if let (Spot::Pile(_), Some(r)) = (spot, row)
            && let Err(MoveError::FaceDown) = self.game.cards_at(spot, r)
        {
            // A click on a face-down card picks up the face-up cards above it.
            self.held = Some(Held {
                from: spot,
                row: None,
            });
            self.say_held();
            return;
        }
        self.held = Some(Held { from: spot, row });
        // A cursor already on screen follows along; number keys alone never summon one.
        if !self.cursor_from_mouse && self.cursor.is_some() {
            self.cursor = Some(spot);
        }
        self.say_held();
    }

    /// The first row of the held cards: a pile's whole face-up run unless a row was chosen.
    fn held_row(&self, held: Held) -> usize {
        match (held.from, held.row) {
            (_, Some(r)) => r,
            (Spot::Pile(p), None) => self.game.pile(p).hidden(),
            (spot, None) => self.game.top_row(spot).unwrap_or(0),
        }
    }

    /// Says what's held, since a coloured border is easy to miss.
    fn say_held(&mut self) {
        let th = self.theme;
        let Some(held) = self.held else {
            return;
        };
        let Ok(cards) = self.game.cards_at(held.from, self.held_row(held)) else {
            return;
        };
        let (Some(&low), Some(&high)) = (cards.first(), cards.last()) else {
            return;
        };
        let mut spans = vec![
            (String::from("Holding "), th.text_muted),
            card_span(&th, low),
        ];
        if cards.len() > 1 {
            spans.push(("–".into(), th.text_muted));
            spans.push(card_span(&th, high));
        }
        spans.push((": pick where it goes.".into(), th.text_muted));
        self.log_line(spans);
    }

    /// While holding cards from a pile, up takes one more of its face-up cards and down one
    /// fewer. Returns false at the limit, so the cursor can move on instead.
    fn adjust_held(&mut self, dir: Dir) -> bool {
        let Some(held) = self.held else {
            return false;
        };
        let Spot::Pile(p) = held.from else {
            return false;
        };
        let pile = self.game.pile(p);
        let first = self.held_row(held);
        let next = match dir {
            Dir::Up => first.checked_sub(1).filter(|&r| r >= pile.hidden()),
            Dir::Down => Some(first + 1).filter(|&r| r < pile.len()),
            _ => None,
        };
        match next {
            Some(row) => {
                self.held = Some(Held {
                    from: held.from,
                    row: Some(row),
                });
                self.say_held();
                true
            }
            None => false,
        }
    }

    /// Puts the held cards down on `to`.
    fn put_down(&mut self, held: Held, to: Spot) {
        let row = match (held.row, held.from, to) {
            (Some(r), _, _) => Some(r),
            (None, Spot::Pile(p), _) => self.game.run_for(p, to),
            (None, from, _) => self.game.top_row(from),
        };
        match row {
            Some(row) if self.game.can_move(held.from, row, to) => {
                self.commit_move(held.from, row, to)
            }
            _ => self.warn_does_not_fit(held, to),
        }
    }

    /// Sends the held cards wherever they fit best: home if they can, otherwise onto a pile.
    fn auto_move(&mut self, held: Held) {
        match self.game.best_move(held.from, held.row) {
            Some((row, to)) => self.commit_move(held.from, row, to),
            None => {
                let th = self.theme;
                let row = held.row.or(self.game.top_row(held.from)).unwrap_or(0);
                let card = self
                    .game
                    .cards_at(held.from, row)
                    .ok()
                    .and_then(|c| c.first().copied());
                match card {
                    Some(card) => self.log_line(vec![
                        card_span(&th, card),
                        (" has nowhere to go.".into(), th.warning),
                    ]),
                    None => self.warn("Nothing to move there."),
                }
            }
        }
    }

    /// `f`: sends the held card home, or with nothing held, the card under the cursor or the
    /// first card that can go.
    fn home(&mut self) {
        if !self.accepting_play() {
            return;
        }
        let goes_home = |game: &Game, spot: Spot| -> Option<(usize, Spot)> {
            let row = game.top_row(spot)?;
            let card = *game.cards_at(spot, row).ok()?.first()?;
            let home = Spot::Foundation(foundation_for(card.suit));
            game.can_move(spot, row, home).then_some((row, home))
        };
        if let Some(held) = self.held.take() {
            match goes_home(&self.game, held.from) {
                Some((row, home)) => self.commit_move(held.from, row, home),
                None => self.warn("That can't go home yet."),
            }
            return;
        }
        let candidates = self
            .cursor
            .into_iter()
            .chain([Spot::Waste])
            .chain((0..PILES).map(Spot::Pile));
        for spot in candidates {
            if let Some((row, home)) = goes_home(&self.game, spot) {
                self.commit_move(spot, row, home);
                return;
            }
        }
        self.warn("Nothing can go home right now.");
    }

    fn warn_does_not_fit(&mut self, held: Held, to: Spot) {
        let th = self.theme;
        let row = held.row.or(self.game.top_row(held.from));
        let card = row
            .and_then(|r| self.game.cards_at(held.from, r).ok())
            .and_then(|c| c.first().copied());
        let Some(card) = card else {
            return;
        };
        let place = match to {
            Spot::Foundation(i) => format!(
                " doesn't go on the {} foundation.",
                suit_name(FOUNDATION_SUITS[i])
            ),
            Spot::Pile(p) => match self.game.pile(p).top() {
                Some(top) => {
                    self.log_line(vec![
                        card_span(&th, card),
                        (" doesn't go on ".into(), th.warning),
                        card_span(&th, top),
                        (".".into(), th.warning),
                    ]);
                    return;
                }
                None => " can't fill an empty pile: only kings can.".into(),
            },
            _ => " can't go there.".into(),
        };
        self.log_line(vec![card_span(&th, card), (place, th.warning)]);
    }

    fn commit_move(&mut self, from: Spot, row: usize, to: Spot) {
        let before = self.game.clone();
        match self.game.move_cards(from, row, to) {
            Ok(()) => {
                self.record(before.clone());
                let t = self.absorb_events(&before, self.now);
                self.finish_if_done(t);
                self.after_change();
            }
            Err(e) => self.warn(match e {
                MoveError::DoesNotFit => "Those cards don't go there.",
                MoveError::FaceDown => "That card is face down.",
                MoveError::Empty => "Nothing to move there.",
                _ => "Cards can't move there.",
            }),
        }
        self.settle_cursor();
    }

    fn draw_card(&mut self) {
        if !self.accepting_play() {
            return;
        }
        let before = self.game.clone();
        match self.game.draw() {
            Ok(()) => {
                self.record(before.clone());
                self.absorb_events(&before, self.now);
                self.after_change();
            }
            Err(DrawError::Empty) => self.warn("The stock and the waste are both empty."),
            Err(DrawError::GameOver) => {}
        }
    }

    /// Notes a move for undo and starts the clock on the first one.
    fn record(&mut self, before: Game) {
        self.history.push(before);
        if self.history.len() > HISTORY {
            self.history.remove(0);
        }
        self.started.get_or_insert(self.now);
    }

    /// Once every card is face up with nothing left to draw, plays them all home, one after
    /// another, starting at `t`.
    fn finish_if_done(&mut self, mut t: f32) {
        if !self.game.can_finish() {
            return;
        }
        let th = self.theme;
        self.log_line(vec![(
            "All face up. Sending the cards home.".into(),
            th.text,
        )]);
        loop {
            let before = self.game.clone();
            if !self.game.finish_step() {
                break;
            }
            self.absorb_events(&before, t);
            t += self.d(FINISH_STAGGER);
        }
    }

    fn undo(&mut self) {
        if !self.accepting_play() {
            return;
        }
        let th = self.theme;
        match self.history.pop() {
            Some(previous) => {
                let before = std::mem::replace(&mut self.game, previous);
                self.undos += 1;
                self.held = None;
                self.log_line(vec![("Took back the last move.".into(), th.text_muted)]);
                self.animate_change(&before);
                self.after_change();
            }
            None => self.warn("Nothing to undo."),
        }
        self.settle_cursor();
    }

    /// Every table the game has passed through on the way here, the current one included.
    /// Hints never lead back to one of them.
    fn seen(&self) -> HashSet<Table> {
        self.history
            .iter()
            .chain([&self.game])
            .map(Game::table)
            .collect()
    }

    /// Clears the hint once the table changes, and says so when the game runs out of moves.
    fn after_change(&mut self) {
        self.hint = None;
        let stuck = self.game.is_stuck(&self.seen());
        if stuck && !self.stuck {
            self.warn("Out of useful moves: u takes moves back, r deals again.");
        }
        self.stuck = stuck;
    }

    /// `t`: suggests a useful move and outlines the cards it involves.
    fn show_hint(&mut self) {
        if !self.accepting_play() {
            return;
        }
        let th = self.theme;
        self.held = None;
        let Some(hint) = self.game.hint(&self.seen()) else {
            self.hint = None;
            self.warn("Out of useful moves: u takes moves back, r deals again.");
            return;
        };
        self.hint = Some((hint, self.now));
        let muted = th.text_muted;
        let spans = match hint {
            Hint::Draw => vec![("Hint: draw. Something in the stock will fit.".into(), muted)],
            Hint::Move { from, row, to } => {
                let Some(&card) = self.game.cards_at(from, row).ok().and_then(|c| c.first()) else {
                    return;
                };
                let mut spans = vec![("Hint: ".into(), muted)];
                if matches!(from, Spot::Foundation(_)) {
                    spans.push(("take ".into(), muted));
                }
                spans.push(card_span(&th, card));
                match to {
                    Spot::Foundation(_) => spans.push((" home.".into(), muted)),
                    Spot::Pile(p) => match self.game.pile(p).top() {
                        Some(top) => {
                            spans.push((" on ".into(), muted));
                            spans.push(card_span(&th, top));
                            spans.push((".".into(), muted));
                        }
                        None => spans.push((format!(" to empty pile {}.", p + 1), muted)),
                    },
                    _ => {}
                }
                spans
            }
        };
        self.log_line(spans);
    }

    /// Animates every card that moved or turned over between `before` and the game now, for
    /// changes that skip the usual events, such as undo.
    fn animate_change(&mut self, before: &Game) {
        self.sprites.clear();
        self.flips.clear();
        let old: HashMap<Card, (Option<Anchor>, bool)> = card_places(before)
            .into_iter()
            .map(|(card, at, up)| (card, (at, up)))
            .collect();
        let dur = self.d(MOVE_TIME);
        for (card, to, up) in card_places(&self.game) {
            let Some(&(from, was_up)) = old.get(&card) else {
                continue;
            };
            // Cards hidden under the waste fan just appear, or stay hidden.
            let (Some(from), Some(to)) = (from, to) else {
                continue;
            };
            if was_up == up && same_place(from, to) {
                continue;
            }
            let motion = match (was_up, up) {
                (true, true) => Motion::Fly,
                (false, false) => Motion::FlyHidden,
                (false, true) => Motion::FlyFaceUp,
                (true, false) => Motion::FlyFaceDown,
            };
            self.sprites.push(Sprite {
                card,
                from,
                to,
                start: self.now,
                dur,
                motion,
            });
        }
        if self.config.reduced_motion {
            self.finish_animations();
        }
    }

    /// Moves the cursor off a spot that no longer makes sense, after the table changes.
    fn settle_cursor(&mut self) {
        if self.cursor_from_mouse {
            return;
        }
        if let Some(Spot::Waste) = self.cursor
            && self.game.waste().is_empty()
        {
            self.cursor = Some(Spot::Stock);
        }
    }

    fn move_cursor(&mut self, dir: Dir) {
        if !self.accepting_play() {
            return;
        }
        self.cursor_from_mouse = false;
        // Up and down on the pile cards are held from change how many are held. Past the last
        // face-up card, up carries on to the top row as usual.
        if let Some(held) = self.held
            && matches!(held.from, Spot::Pile(_))
            && matches!(dir, Dir::Up | Dir::Down)
            && self.cursor.is_none_or(|c| c == held.from)
        {
            if self.adjust_held(dir) || dir == Dir::Down {
                return;
            }
            self.cursor.get_or_insert(held.from);
        }
        // The top row sits over piles 1, 2 and 4-7; pile 3 has nothing above it.
        const TOP: [(Spot, usize); 6] = [
            (Spot::Stock, 0),
            (Spot::Waste, 1),
            (Spot::Foundation(0), 3),
            (Spot::Foundation(1), 4),
            (Spot::Foundation(2), 5),
            (Spot::Foundation(3), 6),
        ];
        let column = |spot: Spot| match spot {
            Spot::Pile(p) => p,
            other => TOP.iter().find(|(s, _)| *s == other).map_or(0, |&(_, c)| c),
        };
        let next = match (self.cursor, dir) {
            (None, Dir::Up) => Spot::Stock,
            (None, _) => Spot::Pile(0),
            (Some(Spot::Pile(p)), Dir::Left) => Spot::Pile((p + PILES - 1) % PILES),
            (Some(Spot::Pile(p)), Dir::Right) => Spot::Pile((p + 1) % PILES),
            (Some(Spot::Pile(p)), Dir::Up) => TOP
                .iter()
                .rev()
                .find(|&&(_, c)| c <= p)
                .map_or(Spot::Stock, |&(s, _)| s),
            (Some(Spot::Pile(p)), Dir::Down) => Spot::Pile(p),
            (Some(top), Dir::Down) => Spot::Pile(column(top)),
            (Some(top), Dir::Up) => top,
            (Some(top), Dir::Left | Dir::Right) => {
                let i = TOP.iter().position(|&(s, _)| s == top).unwrap_or(0);
                let n = TOP.len();
                let j = if dir == Dir::Right {
                    (i + 1) % n
                } else {
                    (i + n - 1) % n
                };
                TOP[j].0
            }
        };
        self.cursor = Some(next);
    }

    fn start_game(&mut self, replay: bool) {
        let th = self.theme;
        let config = self.config.clone();
        let clock = self.clock;
        let last_back = self.theme.back;
        let from_title = self.screen == Screen::Title;
        *self = Self {
            canvas: std::mem::replace(&mut self.canvas, Canvas::new()),
            ..if replay || from_title {
                Self::with_game(config, self.opening.clone())
            } else {
                Self::new(config)
            }
        };
        // The first deal keeps the design the title screen showed; each newly shuffled deal gets a
        // fresh one, never the one just played with.
        if self.config.card_back.is_none() {
            self.theme.back = if from_title || replay {
                last_back
            } else {
                CardBack::random(Some(last_back))
            };
        }
        self.clock = clock;
        self.tick_clock();
        self.last_tick = self.now;
        self.screen = Screen::Play;
        let opening = if replay {
            "Same deal again, from the top."
        } else {
            "Fresh deal. Build every suit from ace to king."
        };
        self.log_line(vec![(opening.into(), th.text)]);
        let before = self.game.clone();
        self.absorb_events(&before, self.now);
    }

    // ---- Game events → animations ----

    /// Animates the game's latest events, starting at `t`. `before` is the game as it was
    /// before them, which says where moved cards used to sit. Returns when the last of the
    /// cards lands.
    fn absorb_events(&mut self, before: &Game, mut t: f32) -> f32 {
        let th = self.theme;
        let events = self.game.drain_events();
        let mut landed = t;

        for event in events {
            match event {
                GameEvent::Dealt {
                    pile,
                    row,
                    card,
                    face_up,
                } => {
                    let p = self.game.pile(pile);
                    let start = t + self.d(0.15);
                    let dur = self.d(DEAL_TIME);
                    self.sprites.push(Sprite {
                        card,
                        from: Anchor::Stock,
                        to: Anchor::Pile {
                            pile,
                            row,
                            hidden: p.hidden(),
                            len: p.len(),
                        },
                        start,
                        dur,
                        motion: if face_up {
                            Motion::FlyFaceUp
                        } else {
                            Motion::FlyHidden
                        },
                    });
                    t += self.d(DEAL_STAGGER);
                    landed = landed.max(start + dur);
                }
                GameEvent::Drew { cards } => {
                    let n = cards.len();
                    let shown = self.game.fan_len();
                    for (j, card) in cards.into_iter().enumerate() {
                        let start = t + self.d(0.07 * j as f32);
                        let dur = self.d(0.28);
                        self.sprites.push(Sprite {
                            card,
                            from: Anchor::Stock,
                            to: Anchor::Waste((shown + j).saturating_sub(n)),
                            start,
                            dur,
                            motion: Motion::FlyFaceUp,
                        });
                        landed = landed.max(start + dur);
                    }
                }
                GameEvent::Recycled { count } => {
                    // The fanned cards fly back; the rest were hidden under them anyway.
                    let shown = before.fan_len();
                    let waste = before.waste();
                    for (i, &card) in waste[waste.len() - shown..].iter().enumerate() {
                        let dur = self.d(0.3);
                        self.sprites.push(Sprite {
                            card,
                            from: Anchor::Waste(i),
                            to: Anchor::Stock,
                            start: t,
                            dur,
                            motion: Motion::FlyFaceDown,
                        });
                        landed = landed.max(t + dur);
                    }
                    let passes = self.game.stats().passes;
                    self.log_line(vec![(
                        format!("Turned {count} cards back over. Pass {}.", passes + 1),
                        th.text_muted,
                    )]);
                }
                GameEvent::Moved {
                    cards,
                    from,
                    from_row,
                    to,
                    to_row,
                } => {
                    let dur = self.d(MOVE_TIME);
                    for (k, &card) in cards.iter().enumerate() {
                        let from = match from {
                            Spot::Pile(pile) => Anchor::Pile {
                                pile,
                                row: from_row + k,
                                hidden: before.pile(pile).hidden(),
                                len: before.pile(pile).len(),
                            },
                            Spot::Waste => Anchor::Waste(before.fan_len().saturating_sub(1)),
                            Spot::Foundation(i) => Anchor::Foundation(i),
                            Spot::Stock => Anchor::Stock,
                        };
                        let to = match to {
                            Spot::Pile(pile) => Anchor::Pile {
                                pile,
                                row: to_row + k,
                                hidden: self.game.pile(pile).hidden(),
                                len: self.game.pile(pile).len(),
                            },
                            Spot::Foundation(i) => Anchor::Foundation(i),
                            _ => Anchor::Stock,
                        };
                        self.sprites.push(Sprite {
                            card,
                            from,
                            to,
                            start: t,
                            dur,
                            motion: Motion::Fly,
                        });
                    }
                    landed = landed.max(t + dur);
                    if let Spot::Foundation(f) = to {
                        let complete = self.game.foundation(f).len() == 13;
                        self.landings[f] = Some((t + dur, complete));
                    }
                    self.log_move(&cards, from, to);
                }
                GameEvent::Flipped { card, .. } => {
                    // The card underneath turns over once the cards above have flown off.
                    self.flips.push((card, t + self.d(MOVE_TIME * 0.6)));
                }
                GameEvent::Solved => {
                    self.solved_at = Some(self.now);
                    self.cue(
                        landed,
                        Cue::Flash {
                            color: th.held,
                            strength: 0.12,
                        },
                    );
                    self.cue(landed + self.d(0.6), Cue::ShowResult);
                    self.log_line(vec![("Solved!".into(), th.text)]);
                }
            }
        }
        // With reduced motion everything lands immediately.
        if self.config.reduced_motion {
            self.finish_animations();
        }
        landed
    }

    fn log_move(&mut self, cards: &[Card], from: Spot, to: Spot) {
        let th = self.theme;
        let (Some(&first), Some(&last)) = (cards.first(), cards.last()) else {
            return;
        };
        let mut spans = vec![];
        match (from, to) {
            (_, Spot::Foundation(_)) => {
                spans.push(card_span(&th, first));
                spans.push((" home.".into(), th.text_muted));
            }
            (Spot::Foundation(_), _) => {
                spans.push(("Took ".into(), th.text_muted));
                spans.push(card_span(&th, first));
                spans.push((" back down.".into(), th.text_muted));
            }
            _ => {
                spans.push(card_span(&th, first));
                if cards.len() > 1 {
                    spans.push(("–".into(), th.text_muted));
                    spans.push(card_span(&th, last));
                }
                if let Spot::Pile(p) = to
                    && let Some(&under) = self.game.pile(p).cards().iter().rev().nth(cards.len())
                {
                    spans.push((" on ".into(), th.text_muted));
                    spans.push(card_span(&th, under));
                    spans.push((".".into(), th.text_muted));
                } else {
                    spans.push((" to an empty pile.".into(), th.text_muted));
                }
            }
        }
        self.log_line(spans);
    }

    fn cue(&mut self, at: f32, cue: Cue) {
        // A stable sort keeps same-time cues in the order they were added.
        self.cues.push((at, cue));
        self.cues.sort_by(|a, b| a.0.total_cmp(&b.0));
    }

    fn run_due_cues(&mut self) {
        let now = self.now;
        let due = self.cues.iter().take_while(|(t, _)| *t <= now).count();
        let cues: Vec<Cue> = self.cues.drain(..due).map(|(_, c)| c).collect();
        for cue in cues {
            self.run_cue(cue);
        }
    }

    fn run_cue(&mut self, cue: Cue) {
        let now = self.now;
        match cue {
            Cue::Flash { color, strength } => {
                self.flash = (color, strength, Pulse::new(now, self.d(0.5)))
            }
            Cue::ShowResult => {
                self.held = None;
                self.result_start = Some(if self.config.reduced_motion {
                    now - 10.0
                } else {
                    now
                });
            }
        }
    }

    /// Jumps every running animation to its end state.
    fn finish_animations(&mut self) {
        let cues: Vec<Cue> = self.cues.drain(..).map(|(_, c)| c).collect();
        for cue in cues {
            self.run_cue(cue);
        }
        self.sprites.clear();
        self.flips.clear();
        if let Some(start) = self.result_start.as_mut() {
            *start = start.min(self.now - 10.0);
        }
    }

    // ---- Log ----

    fn log_line(&mut self, spans: Vec<(String, Rgb)>) {
        self.log.push(LogLine {
            spans,
            at: self.now,
        });
        if self.log.len() > 32 {
            self.log.remove(0);
        }
    }

    fn warn(&mut self, text: &str) {
        let th = self.theme;
        self.log_line(vec![(text.to_string(), th.warning)]);
    }
}

/// Where every card is drawn, and whether it's face up. Waste cards under the fan aren't
/// drawn, so they have no place.
fn card_places(game: &Game) -> Vec<(Card, Option<Anchor>, bool)> {
    let mut out = Vec::with_capacity(52);
    // Every stock card sits in the same place; only their number shows.
    let stock = game.stock_len();
    out.extend(
        game.stock_cards()
            .iter()
            .map(|&c| (c, Some(Anchor::Stock), false)),
    );
    debug_assert_eq!(out.len(), stock);
    let waste = game.waste();
    let under = waste.len() - game.fan_len();
    for (i, &card) in waste.iter().enumerate() {
        out.push((card, i.checked_sub(under).map(Anchor::Waste), true));
    }
    for f in 0..4 {
        for &card in game.foundation(f) {
            out.push((card, Some(Anchor::Foundation(f)), true));
        }
    }
    for p in 0..PILES {
        let pile = game.pile(p);
        for (row, &card) in pile.cards().iter().enumerate() {
            let at = Anchor::Pile {
                pile: p,
                row,
                hidden: pile.hidden(),
                len: pile.len(),
            };
            out.push((card, Some(at), row >= pile.hidden()));
        }
    }
    out
}

/// Whether two anchors are the same spot on the table. A pile anchor's spacing can differ
/// while the card stays put.
fn same_place(a: Anchor, b: Anchor) -> bool {
    match (a, b) {
        (
            Anchor::Pile { pile, row, .. },
            Anchor::Pile {
                pile: p2, row: r2, ..
            },
        ) => pile == p2 && row == r2,
        _ => a == b,
    }
}

fn card_span(th: &Theme, card: Card) -> (String, Rgb) {
    (th.card(card), th.suit_color(card.suit))
}

fn suit_name(suit: crate::card::Suit) -> &'static str {
    match suit {
        crate::card::Suit::Spades => "spades",
        crate::card::Suit::Hearts => "hearts",
        crate::card::Suit::Clubs => "clubs",
        crate::card::Suit::Diamonds => "diamonds",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_restores_the_opening_and_draw_order() {
        let mut app = App::new(Config {
            reduced_motion: true,
            ..Config::default()
        });
        app.update(Event::Enter);
        let back = app.theme.back;
        let stock = app.game.stock_cards().to_vec();
        let table = app.game.table();
        app.update(Event::Character('d'));
        if app.needs_confirm() {
            app.update(Event::Character('p'));
            assert_eq!(app.history.len(), 1);
        }
        app.update(Event::Character('p'));
        assert_eq!(app.game.stock_cards(), stock);
        assert_eq!(app.game.table(), table);
        assert!(app.started.is_none());
        assert!(app.history.is_empty());
        assert_eq!(app.theme.back, back);
        assert!(app.confirm.is_none());
        assert!(app.sprites.is_empty());
    }

    #[test]
    fn result_only_accepts_panel_clicks_after_resize() {
        let mut app = App::new(Config::default());
        app.update(Event::Enter);
        app.finish_animations();
        app.result_start = Some(app.now);
        for (w, h) in [(80, 24), (120, 40)] {
            app.canvas.reset(w, h, app.theme.canvas);
            app.draw_frame();
            assert_eq!(app.hits.len(), 3);
            let (rect, _) = app
                .hits
                .iter()
                .find(|(_, action)| *action == Action::Replay)
                .unwrap();
            assert_eq!(app.click_action(rect.x, rect.y), Some(Action::Replay));
        }
    }

    #[test]
    fn compact_footer_keeps_replay_and_quit_on_screen() {
        let mut app = App::new(Config::default());
        app.update(Event::Enter);
        app.finish_animations();
        let (w, h) = layout::Layout::min_size();
        let layout = layout::Layout::compute(w as u16, h as u16).unwrap();
        for action in [Action::Replay, Action::NewGame, Action::Quit] {
            app.confirm = Some((action, app.now + 1.0));
            app.canvas.reset(w as u16, h as u16, app.theme.canvas);
            app.hits.clear();
            app.draw_frame();
            for button in [Action::Replay, Action::NewGame, Action::Quit] {
                let (rect, _) = app.hits.iter().find(|(_, a)| *a == button).unwrap();
                assert!(rect.right() <= layout.content.right());
            }
        }
    }
}
