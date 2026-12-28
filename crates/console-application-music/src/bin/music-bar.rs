//! What the bar says about the music.
//!
//!     music-bar 󰝚
//!
//! One line of JSON whenever the answer changes, which is what a waybar custom
//! module reads. The icon is always there, playing or not: it is the way into
//! the Music panel with a finger, and a control that disappears when nothing is
//! playing is a control no one can find to start anything.
//!
//! It is lit while the panel is up, exactly as the menu and the keyboard are,
//! so the icon says whether a tap opens the music or puts it away.
//!
//! waybar's own mpris module is the other way to do this, and it is the reason
//! this exists: it draws nothing at all while no player is running.
//!
//! It asked the player twice every two seconds for as long as the desktop was
//! up, which is what a bar module does when nothing tells it.
//! `EventGroup::Player` tells it: the player says `PropertiesChanged` for the
//! pair this draws from, the pool holds one monitor over the MPRIS path, and
//! `player` says which of those lines is a change rather than this program's
//! own asking coming back. What is left is a net under it rather than a
//! cadence, so a machine where the player is not running or the pool is down
//! redraws now and then instead of never.

use console_core_time::{Duration, Effect};
use std::cmp::Ordering;
use std::io::Write;
use std::process::ExitCode;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};

use console_compositor::LocalCompositor;
use console_core_arguments::{Command, Operands, ValidationError};
use console_core_iteration::Step;
use console_core_never::Never;
use console_music_client::player;
use console_panel_user_interface::door::{Up, is_open};
use console_program_contract::EventGroup;
use console_waiting::clock::{Clock, LiveClock};

const EVERY: Duration = Duration::from_secs(10);

const PANEL: &str = "music-panel";

const PAUSE: &str = "\u{f03e4}";

const ICON: [&str; 1] = ["ICON"];

const COMMAND: Command = Command {
  name: "music-bar",
  about: "the line the bar shows for what is playing, after ICON, said again whenever it changes",
  flags: &[],
  operands: Operands::Named(&ICON),
};

fn icon(words: &[String]) -> Result<String, ValidationError> {
  let line = console_core_arguments::read(&COMMAND, words)?;
  let [icon] = line.exactly(ICON)?;

  Ok(icon.clone())
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let icon = match icon(&words) {
    Ok(icon) => icon,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };

  let Ok((_subscriptions, opening)) =
    console_events_client::subscription::LocalSubscriptions::run(subscribe());

  let ended =
    console_core_iteration::iterate(String::new(), |last| -> Result<Step<_, _>, Never> {
      let Ok(said) = line(&icon);

      let written = match said.cmp(&last) {
        Ordering::Equal => last,
        Ordering::Less | Ordering::Greater => {
          let mut out = std::io::stdout().lock();
          let printed = writeln!(out, "{said}");
          let flushed = match printed {
            Ok(()) => out.flush(),
            Err(fault) => Err(fault),
          };

          match flushed {
            Ok(()) => {}
            Err(fault) => {
              let code = match fault.kind().cmp(&std::io::ErrorKind::BrokenPipe) {
                ::core::cmp::Ordering::Equal => ExitCode::SUCCESS,
                ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
                  eprintln!("music-bar: could not write the playing track: {fault}");

                  ExitCode::FAILURE
                }
              };

              return Ok(Step::Halt(code));
            }
          }

          said
        }
      };

      let next = Step::Again(written);

      match opening.recv_timeout(EVERY) {
        Ok(()) | Err(RecvTimeoutError::Timeout) => Ok(next),
        Err(RecvTimeoutError::Disconnected) => {
          let Ok(()) = LiveClock::run(|clock: &mut LiveClock| clock.pause(EVERY));

          Ok(next)
        }
      }
    });

  match ended {
    Ok(code) => code,
    Err(endless) => {
      eprintln!("music-bar: {endless}");

      ExitCode::FAILURE
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn subscribe<Provider: console_events_client::subscription::CallbackService>()
-> impl console_core_state_machine::portable::Effect<
  (
    [console_events_client::subscription::Subscriptions; 2],
    std::sync::mpsc::Receiver<()>,
  ),
  Never,
  Provider,
> {
  move |service: &mut Provider| {
    let (say, heard) = sync_channel(1);

    let Ok(layers) = console_events_client::again::layers(say.clone()).run(service);
    let Ok(player) =
      console_events_client::again::about(&EventGroup::Player, player::worth_asking_after, say)
        .run(service);

    Ok(([layers, player], heard))
  }
}

fn line(icon: &str) -> Result<String, Never> {
  let asked = player::LocalPlayer::run(player::playing())?;

  let Ok((mark, class)) = line_mark(icon, asked);
  let lit = match LocalCompositor::run(is_open(PANEL)) {
    Ok(Up::OnScreen) => Some("open"),
    Ok(Up::NotThere) => None,
    Err(fault) => {
      eprintln!("music-bar: {fault}");
      None
    }
  };
  let worn: Vec<&str> = std::iter::once(class).chain(lit).collect();
  let quoted = json_string(&mark)?;

  Ok(format!(
    r#"{{"text": {}, "class": {}}}"#,
    quoted,
    serde_json::Value::from(worn)
  ))
}

fn line_mark(
  icon: &str,
  asked: Option<console_music_client::player::Playing>,
) -> Result<(String, &str), Never> {
  let playing = match asked {
    Some(playing) => playing,
    None => player::Playing::default(),
  };
  Ok(match playing.sound {
    player::Sound::Stopped => (icon.to_string(), "stopped"),
    player::Sound::Paused => (PAUSE.to_string(), "paused"),
    player::Sound::Playing => (icon.to_string(), "playing"),
  })
}

fn json_string(said: &str) -> Result<String, Never> {
  Ok(serde_json::Value::String(said.to_string()).to_string())
}
