//! The player, asked and told over MPRIS.
//!
//! `music-player` runs with the library folder on its command line and answers
//! on the session bus. Everything a surface needs is a property or a method
//! there, so nothing here reads a file the player wrote.
//!
//! This half did not change when the player stopped being kew, and that was the
//! point of leaving MPRIS where it was: a panel that had to be rewritten to
//! meet its own player would have made the swap something no one could press
//! twice and compare. What did change is one member. `xesam:url` said which
//! file was playing so the card could offer to show it in Files, and both the
//! answer and the offer are gone.
//!
//! A call to `busctl` is one signature and then the arguments it describes,
//! never a type beside each argument. `SetPosition` takes two, and written as
//! `o <id> x <at>` it is a call with one argument and two words too many:
//! busctl refuses it, says so on a stream nothing here reads, and exits
//! non-zero into a helper that returns what was printed. So the seek was dead
//! for as long as it had existed -- the tap on the bar and the d-pad both,
//! because both are this one function -- and the panel went on drawing a bar
//! that moved with the song and answered nothing. `seeking` is the words, so
//! the shape of the call is a thing a test can hold rather than a string only
//! the bus ever sees.
//!
//! **What the bar is woken by is a signal and not its own asking.** The player
//! says `PropertiesChanged` for the pair anything acts on -- what is playing,
//! and whether it is -- and `EventGroup::Player` is a bus monitor over the
//! MPRIS path, which hears that signal and hears every `Get` this file makes to
//! answer it. A watch that took the monitor's lines whole would ask because it
//! had asked, which is the fault the bar's sound reading was, so what is worth
//! asking after is said here where what the reading comes from is known.
//!
//! The card under a song asks after one thing more, which is the player saying
//! a second has been played: the clock and the bar move on that, and nothing
//! else does, since the bars have no clock to move.

use crate::answers;
use console_bus::cli;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{Float, fixed_index, toward_zero_i64};
use console_core_words::Words;
use console_events_client::again::Worth;
use console_events_client::bus;
use console_program_contract::Command;
use console_waiting::{Outcome, Ready, Schedule, until_handed};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use console_operating_system::program_runtime::commands::{Linux, Timing};
pub use console_program_runtime::Effect;
use console_program_runtime::commands::run_command_output;

use serde_json::Value;

use console_core_walking::{Between, Ring, where_it_is};

const NOTHING_SAID: &str = "";

const THE_FIRST_WAY_ROUND: u32 = 0;

const NO_PRESSES: u32 = 0;

const AT_THE_START: i64 = 0;

const NO_LENGTH_SAID: i64 = 0;

const NO_TRACK: &str = "/";
const MAX_PROPERTY_BYTES: u64 = 1024 * 1024;

pub use answers::NAME;
use answers::{OBJECT, PLAYER};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sound {
  Playing,
  Paused,
  Stopped,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Playing {
  pub title: String,
  pub artist: String,
  pub album: String,
  pub art: Option<PathBuf>,
  pub sound: Sound,
}

impl Default for Playing {
  fn default() -> Self {
    Playing {
      title: String::new(),
      artist: String::new(),
      album: String::new(),
      art: None,
      sound: Sound::Stopped,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
  Any,
  AsListed,
}

pub trait Playback {
  fn output(&mut self, command: &Command) -> Result<String, Never>;

  fn wait_for(
    &mut self,
    patience: Schedule,
    ask: impl Fn(&mut Self) -> Result<Ready, Never>,
  ) -> Result<Outcome, Never>;
}

pub struct LocalPlayer;

impl LocalPlayer {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl Playback for LocalPlayer {
  fn output(&mut self, command: &Command) -> Result<String, Never> {
    let Ok(mut platform) = Linux::new(Timing::Background);

    run_command_output(command).run(&mut platform)
  }

  fn wait_for(
    &mut self,
    patience: Schedule,
    ask: impl Fn(&mut Self) -> Result<Ready, Never>,
  ) -> Result<Outcome, Never> {
    console_waiting::clock::LiveClock::run(until_handed(patience, self, ask))
  }
}

fn run_output(arguments: &[&str], player: &mut impl Playback) -> Result<String, Never> {
  let Ok(command) = cli::effect(arguments);

  player.output(&command)
}

#[must_use = "this effect does nothing until it is run"]
pub fn about<Player: Playback>() -> impl Effect<About, Never, Player> {
  move |player: &mut Player| {
    let Ok(listed) = run_output(&["--user", "--no-legend", "list"], player);

    Ok(About::from(listed.contains(NAME)))
  }
}

pub fn worth_asking_after(line: &str) -> Result<Worth, Never> {
  let Ok(said) = bus::message(line);

  let said_3 = match said {
    Some(said_2) => said_2,
    None => return Ok(Worth::Ignoring),
  };

  Ok(match said_3.member {
    "PropertiesChanged" => Worth::Querying,
    _asking_what_is_playing_is_not_it_changing => Worth::Ignoring,
  })
}

pub fn worth_moving_the_clock(line: &str) -> Result<Worth, Never> {
  let Ok(said) = bus::message(line);
  let Ok(the_song_changed) = worth_asking_after(line);

  Ok(match said.map(|said_2| (said_2.interface, said_2.member)) {
    Some((answers::APPLICATION, answers::POSITION_CHANGED)) => Worth::Querying,
    Some((_, _)) | None => the_song_changed,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn playing<Player: Playback>() -> impl Effect<Option<Playing>, Never, Player> {
  move |player: &mut Player| {
    let Ok(status) = property("PlaybackStatus", player);

    let status_3 = match status {
      Some(status_2) => status_2,
      None => return Ok(None),
    };

    let Ok(metadata) = property("Metadata", player);

    let metadata_3 = match metadata {
      Some(metadata_2) => metadata_2,
      None => return Ok(None),
    };

    let Ok(playing) = read(&status_3, &metadata_3);

    Ok(Some(playing))
  }
}

fn property(name: &str, player: &mut impl Playback) -> Result<Option<Value>, Never> {
  let Ok(said) = run_output(
    &[
      "--user",
      "--json=short",
      "get-property",
      NAME,
      OBJECT,
      PLAYER,
      name,
    ],
    player,
  );

  read_property(&said)
}

fn read_property(said: &str) -> Result<Option<Value>, Never> {
  let Ok(bytes) = fixed_index(said.len());

  match bytes.cmp(&MAX_PROPERTY_BYTES) {
    Ordering::Less | Ordering::Equal => {}
    Ordering::Greater => return Ok(None),
  }

  #[derive(serde::Deserialize)]
  #[serde(deny_unknown_fields)]
  struct Property {
    #[serde(rename = "type")]
    _kind: Option<serde::de::IgnoredAny>,
    data: Value,
  }

  Ok(match serde_json::from_str::<Property>(said) {
    Ok(held) => Some(held.data),
    Err(_not_json) => None,
  })
}

pub fn read(status: &Value, metadata: &Value) -> Result<Playing, Never> {
  let said = |key: &str| match metadata.get(key).and_then(|held| held.get("data")) {
    Some(Value::String(one)) => one.clone(),
    Some(Value::Array(many)) => match many.first().and_then(Value::as_str) {
      Some(one) => one.to_string(),
      None => String::new(),
    },
    Some(Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_)) | None => {
      String::new()
    }
  };
  let state = {
    let Ok(selected) = read_nothing_said(status);
    selected
  };
  let Ok(art) = local(&said("mpris:artUrl"));

  Ok(Playing {
    title: said("xesam:title"),
    artist: said("xesam:artist"),
    album: said("xesam:album"),
    art,
    sound: {
      let Ok(selected) = read_paused(state);
      selected
    },
  })
}

fn read_nothing_said(status: &Value) -> Result<&str, Never> {
  Ok(match status.as_str() {
    Some(state) => state,
    None => NOTHING_SAID,
  })
}

fn read_paused(state: &str) -> Result<Sound, Never> {
  Ok(match state {
    "Paused" => Sound::Paused,
    "Stopped" | "" => Sound::Stopped,
    _playing_or_something_this_player_made_up => Sound::Playing,
  })
}

pub fn local(url: &str) -> Result<Option<PathBuf>, Never> {
  let Ok(read) = console_core_file_uniform_resource_locators::path(url);
  let path = match read {
    Some(path) => path,
    None => return Ok(None),
  };

  Ok(
    match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::metadata(&path),
    ) {
      Ok(_metadata) => Some(path),
      Err(_unavailable) => None,
    },
  )
}

fn call(method: &str, player: &mut impl Playback) -> Result<(), Never> {
  let Ok(_the_player_answers_on_its_own_bus) =
    run_output(&["--user", "call", NAME, OBJECT, PLAYER, method], player);

  Ok(())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Words)]
pub enum Over {
  #[default]
  #[words(said = "None")]
  On,
  #[words(said = "Track")]
  Again,
  #[words(said = "Playlist")]
  Round,
}

impl Over {
  pub const ROUND: [Over; 3] = [Over::On, Over::Again, Over::Round];

  pub fn read(said: &str) -> Result<Over, Never> {
    for over in Over::ROUND {
      let name = over.said()?;

      match name.cmp(said) {
        Ordering::Equal => return Ok(over),
        Ordering::Less | Ordering::Greater => {}
      }
    }

    Ok(Over::default())
  }

  fn place(self) -> Result<u32, Never> {
    let Ok(found) = where_it_is(&Over::ROUND, &self);

    Ok(match found {
      Some(at) => at,
      None => THE_FIRST_WAY_ROUND,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn shuffling<Player: Playback>() -> impl Effect<Order, Never, Player> {
  move |player: &mut Player| {
    let shuffle = property("Shuffle", player)?;

    Ok(match shuffle.as_ref().and_then(Value::as_bool) {
      Some(true) => Order::Any,
      Some(false) | None => Order::AsListed,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn over<Player: Playback>() -> impl Effect<Over, Never, Player> {
  move |player: &mut Player| {
    let status = property("LoopStatus", player)?;

    let said = match status.as_ref().and_then(Value::as_str) {
      Some(said) => said,
      None => NOTHING_SAID,
    };

    Over::read(said)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Property<'a> {
  name: &'a str,
  kind: &'a str,
  value: &'a str,
}

fn press(property: Property<'_>, player: &mut impl Playback) -> Result<(), Never> {
  let Property { name, kind, value } = property;

  let Ok(_the_player_answers_on_its_own_bus) = run_output(
    &[
      "--user",
      "set-property",
      NAME,
      OBJECT,
      PLAYER,
      name,
      kind,
      value,
    ],
    player,
  );

  Ok(())
}

pub fn presses(from: Over, to: Over) -> Result<u32, Never> {
  let to_2 = to.place()?;
  let from_2 = from.place()?;

  let Ok(round) = Ring::of(&Over::ROUND);

  match round {
    Some(ring) => ring.steps(Between {
      from: from_2,
      to: to_2,
    }),
    None => Ok(NO_PRESSES),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn shuffle<Player: Playback>(any_order: Order) -> impl Effect<(), Never, Player> {
  move |player: &mut Player| {
    let shuffling = shuffling().run(player)?;

    match (shuffling, any_order) {
      (Order::Any, Order::Any) | (Order::AsListed, Order::AsListed) => {}
      (Order::Any, Order::AsListed) | (Order::AsListed, Order::Any) => press(
        Property {
          name: "Shuffle",
          kind: "b",
          value: &(any_order == Order::Any).to_string(),
        },
        player,
      )?,
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn repeat<Player: Playback>(wanted: Over) -> impl Effect<(), Never, Player> {
  move |player: &mut Player| {
    let over = over().run(player)?;
    let name = wanted.said()?;

    match RepeatChange::from(over == wanted) {
      RepeatChange::Unchanged => Ok(()),
      RepeatChange::Set => press(
        Property {
          name: "LoopStatus",
          kind: "s",
          value: name,
        },
        player,
      ),
    }
  }
}

const COMES_UP: console_core_time::Duration = console_core_time::Duration::from_secs(6);

const BREATH: console_core_time::Duration = console_core_time::Duration::from_millis(150);

#[must_use = "this effect does nothing until it is run"]
pub fn onward<Player: Playback>(song: &std::path::Path) -> impl Effect<(), Never, Player> {
  move |player: &mut Player| {
    let about = waited_for(player)?;

    match about {
      About::No => Ok(()),
      About::Yes => {
        open(song).run(player)?;
        continue_playing(player)
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn onward_only<Player: Playback>() -> impl Effect<About, Never, Player> {
  move |player: &mut Player| {
    let about = waited_for(player)?;

    match about {
      About::No => Ok(About::No),
      About::Yes => {
        continue_playing(player)?;

        Ok(About::Yes)
      }
    }
  }
}

fn continue_playing(player: &mut impl Playback) -> Result<(), Never> {
  shuffle(Order::Any).run(player)?;
  repeat(Over::Round).run(player)
}

#[must_use = "this effect does nothing until it is run"]
pub fn open<Player: Playback>(song: &std::path::Path) -> impl Effect<(), Never, Player> {
  move |player: &mut Player| {
    let location = on_bus(song)?;
    let Ok(_the_player_answers_on_its_own_bus) = run_output(
      &[
        "--user", "call", NAME, OBJECT, PLAYER, "OpenUri", "s", &location,
      ],
      player,
    );

    Ok(())
  }
}

pub fn on_bus(path: &Path) -> Result<String, Never> {
  let plain = path
    .to_str()
    .reject(|text| text.starts_with(console_core_file_uniform_resource_locators::SCHEME));

  match plain {
    Some(text) => Ok(text.to_owned()),
    None => console_core_file_uniform_resource_locators::url(path),
  }
}

pub fn onward_for(song: &Path) -> Result<Vec<String>, Never> {
  let mut words = vec!["music-onward".to_string()];

  match song.to_str() {
    Some(text) => words.push(text.to_owned()),
    None => {
      let url = console_core_file_uniform_resource_locators::url(song)?;

      words.extend(["--song-uri".to_string(), url]);
    }
  }

  Ok(words)
}

fn waited_for(player: &mut impl Playback) -> Result<About, Never> {
  let Ok(patience) = Schedule::asking_every(COMES_UP, BREATH);
  let Ok(came) = player.wait_for(patience, |playback| {
    let about = about().run(playback)?;

    Ok(match about {
      About::Yes => Ready::Yes,
      About::No => Ready::NotYet,
    })
  });

  Ok(match came {
    Outcome::Happened => About::Yes,
    Outcome::RanOut => About::No,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn play_pause<Player: Playback>() -> impl Effect<(), Never, Player> {
  move |player: &mut Player| call("PlayPause", player)
}

#[must_use = "this effect does nothing until it is run"]
pub fn pause<Player: Playback>() -> impl Effect<(), Never, Player> {
  move |player: &mut Player| call("Pause", player)
}

#[must_use = "this effect does nothing until it is run"]
pub fn next<Player: Playback>() -> impl Effect<(), Never, Player> {
  move |player: &mut Player| call("Next", player)
}

#[must_use = "this effect does nothing until it is run"]
pub fn previous<Player: Playback>() -> impl Effect<(), Never, Player> {
  move |player: &mut Player| call("Previous", player)
}

#[must_use = "this effect does nothing until it is run"]
pub fn position<Player: Playback>() -> impl Effect<i64, Never, Player> {
  move |player: &mut Player| {
    let at = property("Position", player)?;

    Ok(match at.as_ref().and_then(Value::as_i64) {
      Some(at_2) => at_2,
      None => AT_THE_START,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn length<Player: Playback>() -> impl Effect<i64, Never, Player> {
  move |player: &mut Player| {
    let metadata = property("Metadata", player)?;

    let held = match metadata {
      Some(held) => held,
      None => Value::Null,
    };

    how_long(&held)
  }
}

fn how_long(metadata: &Value) -> Result<i64, Never> {
  let told = metadata
    .get("mpris:length")
    .and_then(|held| held.get("data"))
    .and_then(Value::as_i64);

  Ok(match told {
    Some(how_long) => how_long,
    None => NO_LENGTH_SAID,
  })
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the inner value is a ratio of the requested position to the track duration"
  )
)]
pub struct TrackFraction(pub f64);

#[must_use = "this effect does nothing until it is run"]
pub fn seek<Player: Playback>(
  TrackFraction(fraction): TrackFraction,
) -> impl Effect<(), Never, Player> {
  move |player: &mut Player| {
    let how_long = length().run(player)?;

    let total = match std::num::NonZeroI64::new(how_long) {
      Some(total) => total,
      None => return Ok(()),
    };

    let Ok(whole) = total.get().float();
    let Ok(at) = toward_zero_i64(fraction.clamp(0.0, 1.0) * whole);
    let id = track_id(player)?;
    let words = seeking(&id, at)?;

    let Ok(_the_player_answers_on_its_own_bus) = run_output(
      &words.iter().map(String::as_str).collect::<Vec<&str>>(),
      player,
    );

    Ok(())
  }
}

pub fn seeking(id: &str, at: i64) -> Result<Vec<String>, Never> {
  Ok(vec![
    "--user".to_string(),
    "call".to_string(),
    NAME.to_string(),
    OBJECT.to_string(),
    PLAYER.to_string(),
    "SetPosition".to_string(),
    "ox".to_string(),
    id.to_string(),
    at.to_string(),
  ])
}

fn track_id(player: &mut impl Playback) -> Result<String, Never> {
  let metadata = property("Metadata", player)?;

  let held = match metadata {
    Some(held) => held,
    None => Value::Null,
  };

  track(&held)
}

fn track(metadata: &Value) -> Result<String, Never> {
  let told = metadata
    .get("mpris:trackid")
    .and_then(|held| held.get("data"))
    .and_then(Value::as_str);

  Ok(match told {
    Some(track) => track.to_string(),
    None => NO_TRACK.to_string(),
  })
}

pub fn opening_words(path: &Path, under: &Path) -> Result<Vec<String>, Never> {
  let song = console_core_file_uniform_resource_locators::url(path)?;
  let library = console_core_file_uniform_resource_locators::url(under)?;

  Ok(vec![
    "--open-uri".to_owned(),
    song,
    "--folder-uri".to_owned(),
    library,
  ])
}

impl From<bool> for About {
  fn from(available: bool) -> Self {
    match available {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

enum RepeatChange {
  Unchanged,
  Set,
}

impl From<bool> for RepeatChange {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Unchanged,
      false => Self::Set,
    }
  }
}

#[cfg(test)]
mod tests {
  #[test]
  fn the_player_saying_what_changed_is_worth_asking_after() {
    let line = concat!(
      "  Sender=:1.65 Path=/org/mpris/MediaPlayer2 ",
      "Interface=org.freedesktop.DBus.Properties  Member=PropertiesChanged"
    );
    let Ok(worth) = worth_asking_after(line);

    assert_eq!(worth, Worth::Querying);
  }

  #[test]
  fn asking_what_is_playing_is_not_the_player_saying_it_changed() {
    let line = concat!(
      "  Sender=:1.92 Destination=org.mpris.MediaPlayer2.console ",
      "Path=/org/mpris/MediaPlayer2 ",
      "Interface=org.freedesktop.DBus.Properties  Member=Get"
    );
    let Ok(worth) = worth_asking_after(line);

    assert_eq!(worth, Worth::Ignoring);
  }

  #[test]
  fn a_second_played_moves_the_card_and_not_the_bar() {
    let line = concat!(
      "  Sender=:1.65 Path=/org/mpris/MediaPlayer2 ",
      "Interface=console.Player  Member=PositionChanged"
    );
    let Ok(card) = worth_moving_the_clock(line);
    let Ok(bar) = worth_asking_after(line);

    assert_eq!(card, Worth::Querying);
    assert_eq!(bar, Worth::Ignoring);
  }

  #[test]
  fn the_card_still_hears_the_song_changing() {
    let line = concat!(
      "  Sender=:1.65 Path=/org/mpris/MediaPlayer2 ",
      "Interface=org.freedesktop.DBus.Properties  Member=PropertiesChanged"
    );
    let Ok(worth) = worth_moving_the_clock(line);

    assert_eq!(worth, Worth::Querying);
  }

  #[test]
  fn what_the_monitor_prints_around_a_message_does_not_wake_the_bar() {
    for line in ["‣ Type=method_call  Endian=l", "  };", ""] {
      let Ok(worth) = worth_asking_after(line);

      assert_eq!(worth, Worth::Ignoring, "{line}");
    }
  }

  use super::*;

  #[test]
  fn a_busctl_property_reply_carries_its_signature_and_value() {
    assert_eq!(
      read_property(r#"{"type":"s","data":"Paused"}"#),
      Ok(Some(Value::String("Paused".to_owned())))
    );
  }

  #[test]
  fn what_is_handed_to_a_program_is_the_path_itself() {
    let awkward = std::path::Path::new("/home/x/Don't Stop (Live) [a b].flac");
    let Ok(words) = onward_for(awkward);

    assert_eq!(
      words,
      vec!["music-onward".to_string(), awkward.display().to_string()]
    );
  }

  #[test]
  fn the_player_receives_the_song_and_library_as_literal_paths()
  -> Result<(), std::array::TryFromSliceError> {
    let song = Path::new("/music/Don't Stop; $(echo never).flac");
    let library = Path::new("/music/Library (all)");
    let Ok(words) = opening_words(song, library);

    let [open, song_uri, folder, folder_uri] = <&[String; 4]>::try_from(words.as_slice())?;

    assert_eq!(open, "--open-uri");
    assert_eq!(
      console_core_file_uniform_resource_locators::path(song_uri),
      Ok(Some(song.to_owned()))
    );
    assert_eq!(folder, "--folder-uri");
    assert_eq!(
      console_core_file_uniform_resource_locators::path(folder_uri),
      Ok(Some(library.to_owned()))
    );

    Ok(())
  }

  #[test]
  fn a_player_that_cannot_be_asked_is_not_playing() {
    assert_eq!(Playing::default().sound, Sound::Stopped);
  }

  #[test]
  fn a_mode_is_as_many_presses_away_as_the_round_makes_it() {
    assert_eq!(presses(Over::On, Over::Again), Ok(1));
    assert_eq!(presses(Over::Round, Over::Again), Ok(2));
    assert_eq!(presses(Over::Round, Over::On), Ok(1));
    assert_eq!(presses(Over::Again, Over::Again), Ok(0));
  }

  #[test]
  fn what_the_player_says_about_the_end_of_a_song_is_read_back() {
    assert_eq!(Over::read("Track"), Ok(Over::Again));
    assert_eq!(Over::read("Playlist"), Ok(Over::Round));
    assert_eq!(Over::read("None"), Ok(Over::On));
    assert_eq!(Over::read(""), Ok(Over::On));
  }

  fn metadata() -> Result<Value, Never> {
    Ok(serde_json::json!({
        "xesam:title": {"type": "s", "data": "505"},
        "xesam:artist": {"type": "as", "data": ["Arctic Monkeys"]},
        "xesam:album": {"type": "s", "data": "Favourite Worst Nightmare"},
        "mpris:artUrl": {"type": "s", "data": "file:///tmp/kew/cover.jpg"},
        "mpris:length": {"type": "x", "data": 253_000_000_i64},
        "mpris:trackid": {"type": "o", "data": "/org/kew/track/7"}
    }))
  }

  #[test]
  fn how_long_a_song_is_comes_out_of_the_map_the_rest_of_it_does() {
    let Ok(metadata) = metadata();

    assert_eq!(how_long(&metadata), Ok(253_000_000));
    assert_eq!(track(&metadata), Ok("/org/kew/track/7".to_string()));
  }

  #[test]
  fn a_player_that_says_neither_leaves_the_bar_with_nothing_to_divide() {
    assert_eq!(how_long(&serde_json::json!({})), Ok(0));
    assert_eq!(how_long(&Value::Null), Ok(0));
    assert_eq!(track(&serde_json::json!({})), Ok("/".to_string()));
  }

  #[test]
  fn one_artist_is_taken_out_of_the_list_it_arrives_in() {
    let Ok(metadata) = metadata();
    let Ok(playing) = read(&Value::String(String::from("Playing")), &metadata);

    assert_eq!(playing.artist, "Arctic Monkeys");
    assert_eq!(playing.title, "505");
    assert_eq!(playing.sound, Sound::Playing);
  }

  #[test]
  fn a_player_that_says_nothing_is_stopped() {
    let Ok(playing) = read(&Value::Null, &serde_json::json!({}));

    assert_eq!(playing.sound, Sound::Stopped);
    assert_eq!(playing.title, "");
  }

  #[test]
  fn a_cover_that_is_not_there_is_no_cover() {
    assert_eq!(local("file:///nowhere/cover.jpg"), Ok(None));
    assert_eq!(local("https://example.com/cover.jpg"), Ok(None));
  }

  #[test]
  fn a_seek_is_one_signature_and_the_two_things_it_describes() {
    let Ok(words) = seeking("/org/kew/tracklist/track0", 120_000_000);

    let told = words
      .iter()
      .skip_while(|word| *word != "SetPosition")
      .skip(1);

    assert_eq!(
      told.cloned().collect::<Vec<String>>(),
      ["ox", "/org/kew/tracklist/track0", "120000000"],
      "busctl reads the word after the method as the whole signature",
    );
  }

  #[derive(Default)]
  struct Track {
    calls: Vec<Command>,
  }

  impl Playback for Track {
    fn output(&mut self, command: &Command) -> Result<String, Never> {
      match command.arguments.last().map(String::as_str) {
        Some("Metadata") => Ok(
          serde_json::json!({
            "type": "a{sv}",
            "data": {
              "mpris:length": { "type": "x", "data": 180_000_000 },
              "mpris:trackid": { "type": "o", "data": "/fixture/current" }
            }
          })
          .to_string(),
        ),
        Some(_) | None => {
          self.calls.push(command.clone());
          Ok(String::new())
        }
      }
    }

    fn wait_for(
      &mut self,
      _patience: Schedule,
      _ask: impl Fn(&mut Self) -> Result<Ready, Never>,
    ) -> Result<Outcome, Never> {
      Ok(Outcome::RanOut)
    }
  }

  #[test]
  fn seeking_uses_the_current_track_and_its_duration_in_microseconds() {
    let mut track = Track::default();
    let Ok(()) = seek(TrackFraction(0.5)).run(&mut track);
    let Ok(expected) = cli::effect(&[
      "--user",
      "call",
      NAME,
      OBJECT,
      PLAYER,
      "SetPosition",
      "ox",
      "/fixture/current",
      "90000000",
    ]);

    assert_eq!(track.calls, [expected]);
  }
}
