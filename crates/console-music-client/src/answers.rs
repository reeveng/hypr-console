//! The words MPRIS uses for what this player holds.
//!
//! None of this is the crate's own opinion. `console_music_client::player` already
//! parses every one of these strings out of kew's answers, and the checks press
//! them through busctl, so what is spelled here is what a panel written against
//! another player expects to read. The names stay; only who answers changes.
//!
//! `mpris:trackid` is here because the panel reads it out of `Metadata` and
//! hands it straight back to `SetPosition`, which takes the track being sought
//! in as well as the place. A player that left it out would be asking the panel
//! to seek in whatever happened to be playing when the call landed.
//!
//! A path is spelled into a url the way the specification asks, through
//! `console_core_file_uniform_resource_locators`, which is also what the panel and this player's own
//! bus read one back with. Spelling it raw was once allowed here because the
//! reader and the writer were both in this repository; the panel's reader then
//! decoded what this had not encoded, and a name with `%41` in it came back as
//! one with `A`.

use console_core_never::Never;
use console_core_number_conversion::{Float, toward_zero_i64};
use console_core_words::Words;
use std::path::PathBuf;

use console_music_library::Seconds;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Over {
  On,
  Again,
  #[default]
  Round,
}

pub const NAME: &str = "org.mpris.MediaPlayer2.console";

pub const OBJECT: &str = "/org/mpris/MediaPlayer2";

pub const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

pub const APPLICATION: &str = "console.Player";

pub const POSITION_CHANGED: &str = "PositionChanged";

pub const ROOT: &str = "org.mpris.MediaPlayer2";

pub const IDENTITY: &str = "Console";

pub const TRACK: &str = "/org/mpris/MediaPlayer2/Track/one";

const A_SECOND: f64 = 1_000_000.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Words)]
pub enum Status {
  #[words(said = "Playing")]
  Playing,
  #[words(said = "Paused")]
  Paused,
  #[default]
  #[words(said = "Stopped")]
  Stopped,
}

pub fn over_said(over: Over) -> Result<&'static str, Never> {
  Ok(match over {
    Over::On => "None",
    Over::Again => "Track",
    Over::Round => "Playlist",
  })
}

pub fn over_read(said: &str) -> Result<Over, Never> {
  Ok(match said {
    "None" => Over::On,
    "Track" => Over::Again,
    "Playlist" => Over::Round,
    _unknown_to_this_player => Over::default(),
  })
}

pub fn micros(Seconds(seconds): Seconds) -> Result<i64, Never> {
  toward_zero_i64(seconds * A_SECOND)
}

pub fn seconds(micros: i64) -> Result<Seconds, Never> {
  let Ok(held) = micros.float();

  Ok(Seconds(held / A_SECOND))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Song {
  pub title: String,
  pub artist: String,
  pub album: String,
  pub art: Option<PathBuf>,
  pub length: Seconds,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
  Track(String),
  Word(String),
  Strings(Vec<String>),
  Long(i64),
}

pub fn metadata(song: &Song) -> Result<Vec<(String, Reply)>, Never> {
  let Ok(length) = micros(song.length);

  let mut said = vec![
    ("mpris:trackid".to_string(), Reply::Track(TRACK.to_string())),
    ("mpris:length".to_string(), Reply::Long(length)),
    ("xesam:title".to_string(), Reply::Word(song.title.clone())),
    (
      "xesam:artist".to_string(),
      Reply::Strings(vec![song.artist.clone()]),
    ),
    ("xesam:album".to_string(), Reply::Word(song.album.clone())),
  ];

  match &song.art {
    Some(art) => {
      let Ok(url) = console_core_file_uniform_resource_locators::url(art);

      said.push(("mpris:artUrl".to_string(), Reply::Word(url)));
    }
    None => {}
  }

  Ok(said)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_loop_status_the_panel_can_press_comes_back_as_itself() {
    for over in [Over::On, Over::Again, Over::Round] {
      let Ok(said) = over_said(over);
      let Ok(read) = over_read(said);

      assert_eq!(read, over);
    }
  }

  #[test]
  fn a_loop_status_this_player_does_not_know_is_the_ordinary_one() {
    let Ok(read) = over_read("Sideways");

    assert_eq!(read, Over::default());
  }

  #[test]
  fn a_position_goes_out_in_microseconds_and_comes_back_in_seconds() {
    let Ok(out) = micros(Seconds(90.5));
    let Ok(back) = seconds(out);

    assert_eq!(out, 90_500_000);
    assert_eq!(back, Seconds(90.5));
  }

  #[test]
  fn a_song_with_a_space_in_its_name_is_spelled_as_the_specification_spells_it() {
    let Ok(url) = console_core_file_uniform_resource_locators::url(&PathBuf::from(
      "/music/The Last Shadow Puppets.opus",
    ));

    assert_eq!(url, "file:///music/The%20Last%20Shadow%20Puppets.opus");
  }

  #[test]
  fn the_track_being_sought_in_is_named_and_the_file_playing_is_not() {
    let Ok(said) = metadata(&Song {
      title: "505".to_string(),
      artist: "Arctic Monkeys".to_string(),
      album: "Favourite Worst Nightmare".to_string(),
      art: None,
      length: Seconds(253.0),
    });

    let named: Vec<&str> = said.iter().map(|(name, _told)| name.as_str()).collect();

    assert!(named.contains(&"mpris:trackid"));
    assert!(!named.contains(&"xesam:url"));
  }
}
