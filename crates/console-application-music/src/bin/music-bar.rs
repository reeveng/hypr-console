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
//! The player subscription publishes a complete observation before waking
//! the bar. A single queued wake can cover several newer tracks. A watchdog
//! keeps the display recoverable when the event provider is unavailable.

use console_core_time::{Duration, Effect};
use std::cmp::Ordering;
use std::io::Write;
use std::process::ExitCode;
use std::sync::mpsc::{RecvTimeoutError, TrySendError, sync_channel};

use console_compositor::LocalCompositor;
use console_core_arguments::{Command, Operands, ValidationError};
use console_core_iteration::Step;
use console_core_never::Never;
use console_device_events_client::again::Worth;
use console_device_events_client::subscription::{self, Delivery, Endpoint, Received};
use console_music_client::player;
use console_panel_user_interface::door::{Up, is_open};
use console_program_contract::EventGroup;
use console_operating_system_waiting::clock::{Clock, LiveClock};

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

  let Ok(code) = watch(&icon);
  code
}

fn watch(icon: &str) -> Result<ExitCode, Never> {
  let playback = player::Subscription::default();
  let Ok((_subscriptions, opening)) =
    subscription::LocalSubscriptions::run(subscribe(playback.clone()));

  let ended =
    console_core_iteration::iterate(String::new(), |last| -> Result<Step<_, _>, Never> {
      let Ok(said) = line(icon, &playback);

      let written = match said.cmp(&last) {
        Ordering::Equal => last,
        Ordering::Less | Ordering::Greater => match write_line(&said) {
          Ok(()) => said,
          Err(fault) => {
            let Ok(code) = write_failure(fault);
            return Ok(Step::Halt(code));
          }
        },
      };

      let Ok(()) = wait_for_change(&opening, &playback);
      Ok(Step::Again(written))
    });

  finished(ended)
}

fn finished(ended: Result<ExitCode, console_core_iteration::Endless>) -> Result<ExitCode, Never> {
  Ok(match ended {
    Ok(code) => code,
    Err(endless) => {
      eprintln!("music-bar: {endless}");

      ExitCode::FAILURE
    }
  })
}

fn write_line(said: &str) -> std::io::Result<()> {
  let mut out = std::io::stdout().lock();
  writeln!(out, "{said}")?;
  out.flush()
}

fn write_failure(fault: std::io::Error) -> Result<ExitCode, Never> {
  Ok(match fault.kind().cmp(&std::io::ErrorKind::BrokenPipe) {
    Ordering::Equal => ExitCode::SUCCESS,
    Ordering::Less | Ordering::Greater => {
      eprintln!("music-bar: could not write the playing track: {fault}");
      ExitCode::FAILURE
    }
  })
}

fn wait_for_change(
  opening: &std::sync::mpsc::Receiver<()>,
  playback: &player::Subscription,
) -> Result<(), Never> {
  match opening.recv_timeout(EVERY) {
    Ok(()) => Ok(()),
    Err(RecvTimeoutError::Timeout) => playback.gap(),
    Err(RecvTimeoutError::Disconnected) => {
      LiveClock::run(|clock: &mut LiveClock| clock.pause(EVERY))?;
      playback.gap()
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn subscribe<Provider: subscription::CallbackService>(
  playback: player::Subscription,
) -> impl console_core_state_machine::portable::Effect<
  (
    [console_device_events_client::subscription::Subscriptions; 2],
    std::sync::mpsc::Receiver<()>,
  ),
  Never,
  Provider,
> {
  move |service: &mut Provider| {
    let (say, heard) = sync_channel(1);

    let Ok(layers) = console_device_events_client::again::layers(say.clone()).run(service);
    let receive = move |event| {
      let Ok(worth) = match event {
        Received::Connected => playback.gap().map(|()| Worth::Querying),
        Received::Event(change) => playback.receive(&change.text, Worth::Ignoring),
      };
      match worth {
        Worth::Ignoring => Delivery::Sent,
        Worth::Querying => match say.try_send(()) {
          Ok(()) | Err(TrySendError::Full(())) => Delivery::Sent,
          Err(TrySendError::Disconnected(())) => Delivery::Closed,
        },
      }
    };
    let Ok(player) =
      subscription::connect_with(Endpoint::Default, &[EventGroup::Player], receive).run(service);

    Ok(([layers, player], heard))
  }
}

fn line(icon: &str, playback: &player::Subscription) -> Result<String, Never> {
  let asked = player::LocalPlayer::run(playback.sound())?;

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

fn line_mark(icon: &str, asked: Option<player::Sound>) -> Result<(String, &str), Never> {
  Ok(match asked {
    Some(player::Sound::Stopped) | None => (icon.to_string(), "stopped"),
    Some(player::Sound::Paused) => (PAUSE.to_string(), "paused"),
    Some(player::Sound::Playing) => (icon.to_string(), "playing"),
  })
}

fn json_string(said: &str) -> Result<String, Never> {
  Ok(serde_json::Value::String(said.to_string()).to_string())
}
