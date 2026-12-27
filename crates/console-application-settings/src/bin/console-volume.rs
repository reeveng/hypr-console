//! The volume of this machine, including the rocker on the top edge.
//!
//!     console-volume up | down | mute | mic-mute
//!     console-volume get | set PERCENT
//!     console-volume outputs | output NAME
//!     console-volume microphone [PERCENT]
//!     console-volume apps | app NAME [PERCENT]
//!     console-volume equalizer [BAND DB]
//!     console-volume leveling|night|effects [on|off]
//!
//! What it does is `console_application_settings::rocker` and
//! `console_application_settings_sound::command`, which can be asked without a
//! sound server. This is the part that needs one, and the notification afterwards.
//!
//! One notification, replaced. Held down, the rocker steps five per cent at a time
//! and every step would otherwise be another card, so the number the last one
//! came back under is kept and handed to `--replace-id`.
//!
//! The rocker plays the same reference sound through the sink it adjusted,
//! at the new loudness, when Sound Effects is enabled and the sink is audible.

use console_application_settings::level::Muted;
use console_application_settings::rocker::{self, ButtonPress, sound_server};
use console_application_settings_sound::command::{self, Request};
use console_core_never::Never;
use console_notifications_client::saying::{Content, Notification, StatePath, raise_kept};
use std::io;

fn show_volume(sink: &str) -> io::Result<()> {
  let level = rocker::LocalPrograms::run(sound_server(&["get-sink-volume", sink]))?;
  let mute = rocker::LocalPrograms::run(sound_server(&["get-sink-mute", sink]))?;
  let Ok(report) = rocker::MuteReport::read(&mute);
  let Ok(muted) = report.for_display();
  let Ok(level_2) = rocker::level(&level);
  let Ok(words) = rocker::volume_label(level_2, muted);

  let Ok(notification) = Notification::new(Content {
    summary: &words,
    body: "",
  });
  let Ok(lasting) = notification.lasting(1500);
  let Ok(value) = rocker::value(level_2);
  let Ok(notification_2) = with_value(lasting, value);

  let Ok(()) = rocker::LocalPreview::run(rocker::preview(sink, report, value));

  let Ok(kept) = console_core_places::LocalPlaces::run(StatePath::new("volume"));
  let Ok(()) = console_notifications_client::LocalNotifications::run(raise_kept(notification_2, &kept));

  Ok(())
}

fn show_microphone(source: &str) -> io::Result<()> {
  let mute = rocker::LocalPrograms::run(sound_server(&["get-source-mute", source]))?;
  let Ok(muted) = rocker::muted(&mute);
  let summary = match muted {
    Muted::Yes => "Microphone muted",
    Muted::No => "Microphone unmuted",
  };
  let Ok(notification) = Notification::new(Content { summary, body: "" });
  let Ok(notification_2) = notification.lasting(1500);
  let Ok(kept) = console_core_places::LocalPlaces::run(StatePath::new("microphone"));
  let Ok(()) = console_notifications_client::LocalNotifications::run(raise_kept(notification_2, &kept));

  Ok(())
}

struct DeviceQuery {
  query: &'static str,
  missing: &'static str,
}

fn device_query(press: ButtonPress) -> Result<DeviceQuery, Never> {
  Ok(match press {
    ButtonPress::Up | ButtonPress::Down | ButtonPress::Mute => DeviceQuery {
      query: "get-default-sink",
      missing: "pactl reported no default output",
    },
    ButtonPress::MicMute => DeviceQuery {
      query: "get-default-source",
      missing: "pactl reported no default microphone",
    },
  })
}

fn narrow_volume(value: i64) -> Result<Option<i32>, Never> {
  Ok(match i32::try_from(value) {
    Ok(narrowed) => Some(narrowed),
    Err(_outside_integer_range) => None,
  })
}

fn integer_volume(value: Option<i64>) -> Result<Option<i32>, Never> {
  Ok(match value {
    Some(value_2) => {
      let Ok(narrowed) = narrow_volume(value_2);

      narrowed
    }
    None => None,
  })
}

fn sink_volume(device: &str) -> io::Result<i32> {
  let said = rocker::LocalPrograms::run(sound_server(&["get-sink-volume", device]))?;
  let Ok(level) = rocker::level(&said);
  let Ok(value) = rocker::value(level);
  let Ok(current) = integer_volume(value);

  match current {
    Some(current_2) => Ok(current_2),
    None => Err(io::Error::other(
      "pactl reported no volume for the default output",
    )),
  }
}

fn current_level(press: ButtonPress, device: &str) -> io::Result<i32> {
  match press {
    ButtonPress::Up | ButtonPress::Down => sink_volume(device),
    ButtonPress::Mute | ButtonPress::MicMute => Ok(0),
  }
}

fn apply_requests(requests: &[Vec<String>]) -> io::Result<()> {
  for arguments in requests {
    let _reply = rocker::LocalPrograms::run(sound_server(arguments))?;
  }

  Ok(())
}

fn announce(press: ButtonPress, device: &str) -> io::Result<()> {
  match press {
    ButtonPress::Up | ButtonPress::Down | ButtonPress::Mute => show_volume(device),
    ButtonPress::MicMute => show_microphone(device),
  }
}

fn adjust_present(press: ButtonPress, device: &str) -> io::Result<()> {
  let current = current_level(press, device)?;
  let Ok(requests) = rocker::asks(press, device, current);
  apply_requests(&requests)?;

  announce(press, device)
}

fn adjust(press: ButtonPress) -> io::Result<()> {
  let Ok(query) = device_query(press);
  let default = rocker::LocalPrograms::run(sound_server(&[query.query]))?;
  let device = default.trim();

  match device.len() {
    0 => Err(io::Error::other(query.missing)),
    1.. => adjust_present(press, device),
  }
}

fn with_value(notification: Notification, value: Option<i64>) -> Result<Notification, Never> {
  match value {
    Some(value_2) => notification.valued(value_2),
    None => Ok(notification),
  }
}

fn run(request: Request) -> io::Result<Vec<String>> {
  match &request {
    Request::Rocker(press) => adjust(*press).map(|()| Vec::new()),
    Request::Get
    | Request::Set(_)
    | Request::Outputs
    | Request::Output(_)
    | Request::Microphone
    | Request::MicrophoneSet(_)
    | Request::MicrophoneMute
    | Request::Apps
    | Request::App(_)
    | Request::AppSet { .. }
    | Request::Equalizer
    | Request::EqualizerSet { .. }
    | Request::Leveling
    | Request::LevelingSet(_)
    | Request::Night
    | Request::NightSet(_)
    | Request::Effects
    | Request::EffectsSet(_) => command::carry(&request),
  }
}

fn main() -> std::process::ExitCode {
  let Ok(code) =
    console_application_settings::command::run_lines(std::env::args(), &command::COMMAND, command::request, run);

  code
}
