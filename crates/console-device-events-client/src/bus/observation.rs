use console_bus_freedesktop::messages::Value;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_core_words::Words;
use serde::{Deserialize, Serialize};

pub const NAME: &str = "org.mpris.MediaPlayer2.console";
pub const OBJECT: &str = "/org/mpris/MediaPlayer2";
pub const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
pub const PLAYER_APPLICATION: &str = "console.Player";
pub const POSITION_CHANGED: &str = "PositionChanged";
pub const INBOX_CHANGED: &str = "InboxChanged";
pub const INBOX_PATH: &str = "/org/freedesktop/Notifications";
pub const INBOX_VERSION: u32 = 1;
pub const REFRESH: &str = "refresh-hardware";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Words, Serialize, Deserialize)]
#[schema(said)]
pub enum Sound {
  #[words(said = "Playing")]
  Playing,
  #[words(said = "Paused")]
  Paused,
  #[default]
  #[words(said = "Stopped")]
  Stopped,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Playback {
  pub sound: Sound,
  pub title: String,
  pub artist: String,
  pub album: String,
  pub art_url: String,
  pub length_micros: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InboxSummary {
  pub waiting: u32,
  pub critical: bool,
  pub quiet: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PlayerUpdate {
  Playback(Playback),
  Position,
  Refresh,
  Ignore,
}

#[derive(Debug, PartialEq, Eq)]
pub enum InboxUpdate {
  Summary(InboxSummary),
  Refresh,
  Ignore,
}

const SONG: &str = "playback-v1 ";
const BELL: &str = "inbox-v1 ";
const LIMIT: u64 = 64 * 1024;

fn bounded(data: &str) -> Result<Option<&str>, Never> {
  let Ok(size) = fixed_index(data.len());
  Ok(match size {
    0..=LIMIT => Some(data),
    _ => None,
  })
}

fn encode(prefix: &str, value: &impl Serialize) -> Result<String, Never> {
  Ok(match serde_json::to_string(value) {
    Ok(line) => match bounded(&line)? {
      Some(data) => format!("{prefix}{data}"),
      None => REFRESH.to_owned(),
    },
    Err(_) => REFRESH.to_owned(),
  })
}

fn decode<T: serde::de::DeserializeOwned>(data: &str) -> Result<Option<T>, Never> {
  match bounded(data)? {
    Some(line) => Ok(serde_json::from_str(line).ok()),
    None => Ok(None),
  }
}

impl Playback {
  /// GetAll and PropertiesChanged both carry the same player dictionary.
  /// A partial change cannot establish a current observation.
  pub fn from_properties(properties: &Value) -> Result<Option<Self>, Never> {
    let Ok(status) = properties.keyed("PlaybackStatus");
    let Ok(metadata) = properties.keyed("Metadata");
    let (sound, metadata) = match (status, metadata) {
      (Some(status), Some(metadata)) => {
        let Ok(Some(word)) = status.text() else {
          return Ok(None);
        };
        let Ok(Some(sound)) = Sound::from_said(word) else {
          return Ok(None);
        };
        let Ok(Some(_)) = metadata.listed() else {
          return Ok(None);
        };
        (sound, metadata)
      }
      _ => return Ok(None),
    };
    let Ok(length) = metadata.keyed("mpris:length");
    let length_micros = match length.map(Value::counted) {
      Some(Ok(Some(micros @ 0..))) => micros,
      _ => 0,
    };
    Ok(Some(Self {
      sound,
      length_micros,
      title: field(metadata, "xesam:title")?,
      artist: field(metadata, "xesam:artist")?,
      album: field(metadata, "xesam:album")?,
      art_url: field(metadata, "mpris:artUrl")?,
    }))
  }

  pub fn encoded(&self) -> Result<String, Never> {
    encode(SONG, self)
  }
}

fn field(metadata: &Value, key: &str) -> Result<String, Never> {
  let Ok(value) = metadata.keyed(key);
  let Some(value) = value else {
    return Ok(String::new());
  };
  let Ok(inner) = value.inner();
  Ok(match inner {
    Value::Word(text) => text.clone(),
    Value::List(items) => match items.first() {
      Some(Value::Word(text)) => text.clone(),
      _ => String::new(),
    },
    _ => String::new(),
  })
}

impl InboxSummary {
  /// Both the initial reply and later broadcasts have the same schema.
  pub fn from_values(values: &[Value]) -> Result<Option<Self>, Never> {
    use console_bus_freedesktop::messages::Truth;

    Ok(match values {
      [
        Value::Unsigned32(INBOX_VERSION),
        Value::Unsigned32(waiting),
        Value::Truth(critical),
        Value::Truth(quiet),
      ] => Some(Self {
        waiting: *waiting,
        critical: *critical == Truth::Yes,
        quiet: *quiet == Truth::Yes,
      }),
      _ => None,
    })
  }

  pub fn encoded(&self) -> Result<String, Never> {
    encode(BELL, self)
  }
}

pub fn player_update(line: &str) -> Result<PlayerUpdate, Never> {
  match line {
    REFRESH => return Ok(PlayerUpdate::Refresh),
    POSITION_CHANGED => return Ok(PlayerUpdate::Position),
    _ => {}
  }
  if let Some(data) = line.strip_prefix(SONG) {
    return Ok(decode(data)?.map_or(PlayerUpdate::Refresh, PlayerUpdate::Playback));
  }
  let Ok(header) = super::message(line);
  Ok(match header.map(|item| (item.interface, item.member)) {
    Some((PLAYER_APPLICATION, POSITION_CHANGED)) => PlayerUpdate::Position,
    Some(("org.freedesktop.DBus.Properties", "PropertiesChanged")) => PlayerUpdate::Refresh,
    _ if line.starts_with("playback-") => PlayerUpdate::Refresh,
    _ => PlayerUpdate::Ignore,
  })
}

pub fn inbox_update(line: &str) -> Result<InboxUpdate, Never> {
  if let Some(data) = line.strip_prefix(BELL) {
    return Ok(decode(data)?.map_or(InboxUpdate::Refresh, InboxUpdate::Summary));
  }
  let Ok(header) = super::message(line);
  Ok(match header.map(|item| item.interface) {
    Some(super::APPLICATION | super::NOTIFICATIONS) => InboxUpdate::Refresh,
    _ if line == REFRESH || line.starts_with("inbox-") => InboxUpdate::Refresh,
    _ => InboxUpdate::Ignore,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn observations_fit_one_frame_or_require_recovery() {
    let song = Playback {
      title: "one\ntwo".to_owned(),
      ..Playback::default()
    };
    let Ok(line) = song.encoded();
    assert!(!line.contains('\n'));
    assert_eq!(player_update(&line), Ok(PlayerUpdate::Playback(song)));
    let Ok(bound) = console_core_number_conversion::index(LIMIT);
    let large = Playback {
      title: "x".repeat(bound),
      ..Playback::default()
    };
    assert_eq!(large.encoded(), Ok(REFRESH.to_owned()));
    for line in ["playback-v1 {}", "playback-v2 {}", REFRESH] {
      assert_eq!(player_update(line), Ok(PlayerUpdate::Refresh));
    }
    let bell = InboxSummary {
      waiting: 4,
      critical: true,
      quiet: false,
    };
    let Ok(line) = bell.encoded();
    assert_eq!(inbox_update(&line), Ok(InboxUpdate::Summary(bell)));
    let oversized = format!("{line}{}", " ".repeat(bound));
    assert_eq!(inbox_update(&oversized), Ok(InboxUpdate::Refresh));
    for line in ["inbox-v1 {}", "inbox-v2 {}", REFRESH] {
      assert_eq!(inbox_update(line), Ok(InboxUpdate::Refresh));
    }
  }
}
