//! A song opens in the music panel, whatever kind of song it is.
//!
//! Three places on this device name the types that music is, and all three
//! have to agree or a song opens somewhere surprising:
//!
//!   - `KINDS`, which is what the settings panel writes when someone chooses
//!     what opens Music.
//!   - `console-music.desktop`, which is what the music panel claims it can
//!     open, and therefore whether it is offered on that list at all.
//!   - `/etc/xdg/mimeapps.list`, which is the answer a machine rebuilt from the
//!     manifest starts from, before anyone has chosen anything.
//!
//! They did not agree. `.opus` is `audio/x-opus+ogg` and not `audio/ogg`, and
//! none of the three had ever said so, so an opus file fell past all of them to
//! whatever claimed it last -- which on a machine with three browsers on it is
//! a browser. A song opened as a black rectangle with a scrubber in it.
//!
//! Nothing here needs the device. All three are files in this tree.

use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};

use console_application_settings::defaults::{KINDS, Kind};
use console_core_initialization_files::{Key, Under};

type Failure = Box<dyn std::error::Error>;

const OPUS: &str = "audio/x-opus+ogg";

fn music() -> Result<&'static Kind, Failure> {
  let music = KINDS
    .iter()
    .find(|kind| kind.says == "Music")
    .ok_or("no Music setting")?;

  Ok(music)
}

fn claimed(said: &str) -> Result<BTreeSet<&str>, Failure> {
  let Ok(types) =
    console_core_initialization_files::field(said, Under("Desktop Entry"), Key("MimeType"));
  let types_2 = types.ok_or("no MimeType line")?;

  Ok(types_2.split(';').reject(|kind| kind.is_empty()).collect())
}

#[test]
fn the_music_setting_names_the_type_an_opus_file_is() -> Result<(), Failure> {
  let music = music()?;
  let Ok(names) = music.every();
  let every: BTreeSet<&str> = names.map(AsRef::as_ref).collect();

  assert!(
    every.contains(OPUS),
    "the Music setting does not name opus: {every:?}"
  );
  assert!(every.contains("audio/mpeg"), "nor mp3: {every:?}");
  assert!(every.contains("audio/flac"), "nor flac: {every:?}");

  Ok(())
}

#[test]
fn the_music_panel_claims_everything_the_setting_would_hand_it() -> Result<(), Failure> {
  let desktop = include_str!("../../../files/usr/share/applications/console-music.desktop");
  let claims = claimed(desktop)?;
  let music = music()?;
  let Ok(every) = music.every();

  for kind in every {
    assert!(
      claims.contains(kind.as_ref()),
      "console-music.desktop does not open {kind}"
    );
  }

  Ok(())
}

#[test]
fn a_machine_that_has_chosen_nothing_still_opens_a_song_in_the_music_panel() -> Result<(), Failure>
{
  let said = include_str!("../../../files/etc/xdg/mimeapps.list");
  let lines: BTreeSet<&str> = said.lines().map(str::trim).collect();
  let music = music()?;
  let Ok(every) = music.every();

  for kind in every {
    let line = format!("{kind}=console-music.desktop");

    assert!(
      lines.contains(line.as_str()),
      "mimeapps.list is missing: {line}"
    );
  }

  Ok(())
}

#[test]
fn no_type_belongs_to_two_kinds_for_the_same_action() {
  let mut seen: BTreeMap<(bool, &str), &str> = BTreeMap::new();

  for kind in &KINDS {
    let Ok(every) = kind.every();

    for mime in every {
      let was = seen.insert((kind.editor.is_some(), mime.as_ref()), kind.says);

      assert_eq!(was, None, "{mime} is both {was:?} and {}", kind.says);
    }
  }
}

#[test]
fn no_kind_names_a_type_twice() {
  for kind in &KINDS {
    let Ok(names) = kind.every();
    let every: Vec<&str> = names.map(AsRef::as_ref).collect();
    let once: BTreeSet<&str> = every.iter().copied().collect();

    assert_eq!(
      once.len(),
      every.len(),
      "{} names a type twice: {every:?}",
      kind.says
    );
  }
}
