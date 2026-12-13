mod card;
mod config;
mod game;
mod theme;
mod ui;

use std::path::PathBuf;
use std::time::Duration;

use minui::App;

const HELP: &str = "\
Solitaire: Klondike for your terminal. Build every suit from ace to king.

Usage: solitaire [options]

Options:
  --config <path>    Read settings and theme from this file instead of the default
  --print-config     Print a config with every key and its default, then exit
  --draw <1|3>       Turn over 1 or 3 stock cards at a time (default: the config's, or 1)
  --reduced-motion   Turn off animations (also: SOLITAIRE_REDUCED_MOTION=1)
  -h, --help         Show this help
  -V, --version      Show the version

Config: $XDG_CONFIG_HOME/solitaire/config.toml, or ~/.config/solitaire/config.toml";

fn main() {
    if let Err(e) = run() {
        eprintln!("solitaire: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut config_path: Option<PathBuf> = None;
    let mut draw = None;
    let mut reduced_motion = std::env::var_os("SOLITAIRE_REDUCED_MOTION").is_some_and(|v| v != "0");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => {
                config_path = Some(args.next().ok_or("--config needs a path")?.into());
            }
            "--print-config" => {
                print!("{}", theme::default_config_toml());
                return Ok(());
            }
            "--draw" => {
                let n = args.next().and_then(|n| n.parse().ok());
                draw = Some(
                    n.and_then(game::Draw::from_count)
                        .ok_or("--draw needs 1 or 3")?,
                );
            }
            "--reduced-motion" | "--no-anim" => reduced_motion = true,
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("solitaire {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            other => return Err(format!("unknown option: {other}\n\n{HELP}")),
        }
    }

    // A broken config stops here, before the terminal switches to the game screen,
    // so the error stays readable.
    let mut config = config::load(config_path.as_deref())?;
    config.reduced_motion |= reduced_motion;
    if let Some(draw) = draw {
        config.draw = draw;
    }

    // Ticked at ~60 fps for animation; idle frames skip redrawing entirely.
    let mut app = App::new(ui::App::new(config))
        .map_err(|e| e.to_string())?
        .with_frame_rate(Duration::from_millis(16));
    app.run_with_redraw(
        |state, event| state.update(event),
        |state, window| state.draw(window),
    )
    .map_err(|e| e.to_string())
}
