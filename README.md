# Solitaire

*Klondike for your terminal: build every suit from ace to king. Built with [MinUI](https://crates.io/crates/minui).*

This is the solitaire most people know. Seven piles are dealt in a triangle with only their top
cards face up, and you work every card onto four foundations, one per suit, ace first. The game
handles the busywork: it turns over uncovered cards, finds where a card fits when you're not sure,
and plays the last cards home once everything is face up. Some deals just won't come out, but
that's what undo is for!

<p align="center">
  <img src="assets/main.png" alt="The Solitaire title screen: the name in big block letters above the four kings" width="100%">
</p>

<p align="center">
  <img src="assets/mid-game.png" alt="A deal 45 moves in: four cards home, the progress squares just starting to fill, and the stock on its second pass" width="100%">
</p>

## Quick start

After cloning the repo:

```bash
cargo run --release
```

Or install it to `~/.local/bin`, so you can start a deal in any terminal:

```bash
./install.sh
```

Press `?` in the game whenever you need the rules.

## How to play

### The deal

A standard 52-card deck is dealt into **seven piles**: one card in the first, two in the second,
and so on up to seven. Only the top card of each pile is face up. The other 24 cards become the
**stock**.

### The piles

Cards build **down in alternating colours**: a red 6 goes on a black 7, then a black 5 on that.
A face-up run moves as one, so 9♥ 8♣ 7♦ can go onto any black 10 together. When cards leave a
pile, the face-down card they uncover turns over.

**Only a king can fill an empty pile**, along with whatever run sits on it.

### The foundations

Each suit has its own foundation, built **up from ace to king**. A card on a foundation can come
back down onto a pile if you need it there.

### The stock

Turn stock cards over onto the **waste** one at a time, or three at a time with `--draw 3`. The
top waste card can be played. When the stock runs out, turn the waste back over to refill it and
go round again, as often as you like.

### Winning

Get all 52 cards onto the foundations. Once the stock and waste are empty and every card is face
up, the game sends the rest home for you. The result screen shows your time, moves and passes
through the stock.

## Controls

Moving cards takes two picks: **where the cards come from, then where they go**. `3` then `5`
moves pile 3's run onto pile 5. Pick the same place twice (`3` `3`) and the cards go wherever they
fit best: home to their foundation if they can, otherwise onto another pile.

| Key | What it does |
|---|---|
| `1` to `7` | Pick up from, or put down on, that pile |
| `w` | Pick up the top waste card |
| `f` | Send the held card to its foundation, or with nothing held, the first card that can go |
| `d` or `Space` | Turn over stock cards (or turn the waste back over) |
| `u` or `Backspace` | Undo, as far back as you like. The cards fly back where they were |
| `t` | Hint: outlines a useful move and names it in the status line |
| arrows then `Enter` | Move a cursor over the table and pick with `Enter` (`h` `j` `k` `l` work too) |
| `↑` `↓` while holding | Take one more card from the pile, or one fewer |
| `Esc` | Put the held cards back |
| `?` | Rules |
| `p` | Replay the same deal from the beginning (press twice to confirm an active deal, once if stuck) |
| `r` | New deal (press twice, so you don't throw away a good deal) |
| `q` | Quit (also press twice) |
| `Ctrl+C` / `Ctrl+Q` | Quit right away |

The mouse works too: click a card to pick it up, along with everything on top of it, then click
where it should go, or drag the cards there. Click the stock to draw.

Animations finish the moment you press a key, so fast players never have to wait.

### What's on the table

- **While you hold cards**, the key badges under the piles and foundations light up where they
  fit, and the status line names what you're holding.
- **Tall piles squeeze** to fit your terminal. Covered cards get two rows each when there's room,
  then one row with the label printed in the card's top edge, and stacks of face-down cards close
  up first.
- **Hints** only suggest moves that get somewhere: sending cards home, turning a face-down card
  over, freeing a spot for a king, or drawing when something in the stock fits. They never lead
  back to a position you've already been in.
- **When you're out of useful moves**, the status line says so. Undo and try another line, or
  deal again; a new deal needs only one press then.
- **The header** counts your moves and keeps time from your first move. The status line shows how
  many cards are left in the stock, and which pass through it you're on.
- **The stock** gets a new back design every deal: lattice, grid, frames, waves, dots or stripes.
  Got a favourite? Pin it with `card_back` in the config.

## Your terminal

- **Size:** at least **73 × 23**, so a classic 80 × 24 terminal works. Bigger terminals get
  bigger cards (at **93 × 32**, **107 × 36** and **127 × 40**), roomier piles, and the table stays
  centred.
- **Colour:** truecolor looks best. Other terminals get a 256- or 16-colour approximation.
- **Fonts:** no Nerd Font required. Ghostty and WezTerm ship Nerd Font symbols, so there the suits
  use its matching card icons; everywhere else they use the plain ♠ ♣ ♦ ♥.
- **Motion:** prefer things to stay still? Use `--reduced-motion` or `SOLITAIRE_REDUCED_MOTION=1`.

## Configuration and themes

Solitaire reads an optional config from `~/.config/solitaire/config.toml`, or from
`$XDG_CONFIG_HOME/solitaire/config.toml` when that's set. Use `--config <path>` to point it
anywhere else. Every key is optional; anything you leave out keeps its default, the viis theme.

For a fully commented starting point:

```bash
solitaire --print-config > ~/.config/solitaire/config.toml
```

A config looks like this:

```toml
reduced_motion = false
draw = 3   # stock cards turned over at a time: 1 or 3
suits = "auto"   # "nerd" for Nerd Font card icons, "unicode" for ♠ ♣ ♦ ♥
card_back = "random"   # or "lattice", "grid", "frames", "waves", "dots", "stripes"

[theme]
# The palette, using Cloak's role names:
# background, foreground, surface, context, dark_gray, mid_gray, light_gray,
# red, green, yellow, blue, purple, orange (plus recessed, selection and light_*).
background = "#282828"
foreground = "#EBDBB2"
red = "#FB4934"

[theme.roles]
# What the game uses each colour for: a colour, or the name of a palette role.
held = "orange"
```

- **Colours** can be `"#RRGGBB"` or `"#RGB"` strings, or `0xRRGGBB` numbers.
- **Greys you leave out** are worked out from `background` and `foreground`. Two lines are enough
  for a consistent theme, light or dark.
- **Roles** are `red_suit`, `black_suit`, `held`, `hint`, `warning`, `highlight`, `text_muted`,
  `text_subtle`, `shadow`, `rule`, `card_face`, `card_back`, `card_back_pattern`, `card_border`,
  `card_focus`, `progress_start`, `progress_end` and `progress_empty`. By default hearts and
  diamonds use `red`, spades and clubs `foreground`, held cards (and the flash when you win)
  `purple`, hints `blue` and warnings `orange`, and the header's progress squares fill from
  `light_gray` to `purple` over `dark_gray`.
- **`--draw`** on the command line overrides the config's `draw` for that run.
- **Changes** take effect the next time you start the game. A broken config stops Solitaire before
  the game opens, with a message naming the file and the key at fault.

The palette keys match those of [Cloak](https://github.com/JackDerksen/cloak), so a Cloak theme's
`[palette]` table can be pasted under `[theme]` as it is, or Cloak can write Solitaire's theme for
you once the config file exists.

## Strategy tips

- **Uncover face-down cards first.** A move that turns a card over is almost always better than
  one that just shuffles face-up cards around. Work on the tallest piles early.
- **Don't empty a pile without a king to fill it.** An empty pile is only useful for a king, so
  clear one when a king is waiting for the space.
- **Go easy on the foundations.** Aces and 2s should go home at once, but sending mid-ranks up too
  early can leave you with nowhere to put the next card down. You can always take one back.
- **Pick your king.** When a space opens and two kings are waiting, choose the one whose colour
  suits the queens you can see.
- **Undo is there to learn from.** Try a line, and if it goes nowhere, take it back.

## More card games

Solitaire has two siblings for your terminal, built on the same engine:

- **[Scoundrel](https://github.com/JackDerksen/scoundrel)**, a solo dungeon crawl through 44
  cards, where monsters hit hard and weapons wear out.
- **[Golf](https://github.com/JackDerksen/golf)**, a quick patience game: clear seven columns onto
  one pile, a rank up or down at a time.

## Credits

Klondike is a traditional patience game. The terminal engine (canvas, card art, animation and
themes) comes from [Scoundrel](https://github.com/JackDerksen/scoundrel).
