//! Show the actual playback order and route queue edits through the panel actor.
//! A stopped player can still own a queue. When the player is absent, its queue
//! service is absent too.

use console_bus_freedesktop::connection::{self, LocalBus};
use console_device_internal_programs::InternalProgram;
use console_core_number_conversion::{fixed_index, index};
use console_core_randomness::{Randomness, SystemRandomness};
use console_music_client::{
  queue,
  queue::{Edit, Placement, Track},
};
use console_music_library::library::AlbumQueue;
use console_panel_user_interface::page::{SELECT, SHOW_IN_FILES, Subject};
use std::path::PathBuf;

use super::*;

pub(super) fn page(held: &Panel) -> Result<Page, Never> {
  let drawing = held.clone();
  let playback = player::Subscription::default();
  let reading = playback.clone();
  let Ok(loading) = Rows::computed(move || {
    let Ok(rows) = rows(&drawing, &reading);

    rows
  });
  let Ok(page) = Page::new("Up Next", loading);

  observe_player(page, playback, Worth::Ignoring)
}

fn upcoming() -> Result<Option<Vec<Track>>, Never> {
  Ok(
    match connection::Effect::run(queue::tracks(), &mut LocalBus) {
      Ok(tracks) => Some(tracks),
      Err(_queue_unavailable) => None,
    },
  )
}

pub(super) fn stopped(held: &Panel, sound: Option<Sound>) -> Result<Vec<Row>, Never> {
  let tracks = upcoming()?;
  let row = fallback(sound, tracks.as_deref(), || offer_music(held))?;

  Ok(vec![row])
}

fn rows(held: &Panel, playback: &player::Subscription) -> Result<Vec<Row>, Never> {
  let tracks = upcoming()?;

  match tracks.as_deref() {
    Some([current, pending @ ..]) => {
      let Ok(current_name) = name(current);
      let Ok(head) = Row::naming(&current_name, Aside("Current track"));
      let mut rows = vec![head];

      for track in pending {
        let row = entry(held, track)?;
        rows.push(row);
      }

      Ok(rows)
    }
    Some([]) | None => rows_with_tracks(held, &tracks, playback),
  }
}

fn rows_with_tracks(
  held: &Panel,
  tracks: &Option<Vec<Track>>,
  playback: &player::Subscription,
) -> Result<Vec<Row>, Never> {
  let sound = player::LocalPlayer::run(playback.sound())?;
  let row = fallback(sound, tracks.as_deref(), || offer_music(held))?;

  Ok(vec![row])
}

fn fallback(
  sound: Option<Sound>,
  tracks: Option<&[Track]>,
  offer: impl FnOnce() -> Result<Row, Never>,
) -> Result<Row, Never> {
  match (sound, tracks) {
    (Some(Sound::Playing | Sound::Paused), _) => Row::placeholder("The queue is empty"),
    (_, Some([_, ..])) => Row::placeholder("Not Playing"),
    (Some(Sound::Stopped), None) => Row::placeholder("Queue unavailable"),
    (None, None) | (None | Some(Sound::Stopped), Some([])) => offer(),
  }
}

fn offer_music(held: &Panel) -> Result<Row, Never> {
  let folder = music_folder()?;
  let mut paths = looking::under(&folder, &mut LocalFiles, |at, files| {
    console_operating_system_atomic_writes::Effect::run(library::things(at), files)
  })?;
  let selected = selection()?;
  paths.retain(|path| selected.visibility(path) == Ok(Visibility::Included));

  suggestion(held, &paths, &mut SystemRandomness)
}

fn suggestion(
  held: &Panel,
  paths: &[PathBuf],
  randomness: &mut impl Randomness<Error: std::fmt::Display>,
) -> Result<Row, Never> {
  let song = random_song(paths, randomness)?;

  match song {
    Some(path) => {
      let play = plays(held, path, Kind::ASong)?;

      Row::new("Play a Random Song", Aside(""), play)
    }
    None => download_song(),
  }
}

fn random_song<'a>(
  paths: &'a [PathBuf],
  randomness: &mut impl Randomness<Error: std::fmt::Display>,
) -> Result<Option<&'a Path>, Never> {
  match paths {
    [] | [_] => return Ok(paths.first().map(PathBuf::as_path)),
    [_, _, ..] => {}
  }

  let Ok(count) = fixed_index(paths.len());
  let mut bytes = [0; size_of::<u64>()];
  let draw = match randomness.fill(&mut bytes) {
    Ok(()) => u64::from_le_bytes(bytes),
    Err(fault) => {
      console_core_logging::warn!("could not choose a random song: {fault}");
      0
    }
  };

  Ok(draw.checked_rem(count).and_then(|position| {
    let Ok(at) = index(position);

    paths.get(at).map(PathBuf::as_path)
  }))
}

fn download_song() -> Result<Row, Never> {
  let Ok(command) =
    console_program_contract::Command::internal(InternalProgram::Downloads, &["Audio"]);
  let Ok(words) = running::words_of(&command);

  Row::new("Download a Song", Aside(""), Handler::Run(words))
}

fn name(track: &Track) -> Result<String, Never> {
  let Ok(song) = Song::of(&track.path);
  let Ok(title) = song.says();

  Ok(title.to_owned())
}

fn entry(held: &Panel, track: &Track) -> Result<Row, Never> {
  let destination = held.clone();
  let selected = track.entry;
  let Ok(play) = Handler::and_stay(move |showing| {
    let Ok(()) = press(
      &destination,
      MusicEvent::Queue(Edit::Jump(selected)),
      showing,
    );
  });
  let Ok(title) = name(track);
  let Ok(row) = Row::new(&title, Aside(""), play);
  let panel = held.clone();

  row.offering(move |showing| {
    let removing = panel.clone();
    showing.sure(
      &title,
      Subject(""),
      &["Remove from Queue"],
      Box::new(move |confirmed, _| {
        let Ok(()) = press(
          &removing,
          MusicEvent::Queue(Edit::Remove(selected)),
          confirmed,
        );
      }),
    );

    ActionOutcome::Stay
  })
}

pub(super) fn offer_song(row: Row, held: &Panel, title: &str, path: &Path) -> Result<Row, Never> {
  let panel = held.clone();
  let name = title.to_owned();
  let location = path.to_path_buf();
  let Ok(key) = player::on_bus(path);

  row.offering(move |showing| {
    let editing = panel.clone();
    let chosen_path = location.clone();
    let selecting = key.clone();
    showing.sure(
      &name,
      Subject(""),
      &["Play Next", "Add to Queue", SHOW_IN_FILES, SELECT],
      Box::new(move |picked, choice| {
        let event = match choice {
          0 => MusicEvent::Queue(Edit::Insert {
            path: chosen_path,
            placement: Placement::Next,
          }),
          1 => MusicEvent::Queue(Edit::Insert {
            path: chosen_path,
            placement: Placement::Last,
          }),
          2 => MusicEvent::Shown(chosen_path),
          3 => {
            picked.select(vec![selecting]);

            return;
          }
          _unknown => return,
        };
        let Ok(()) = press(&editing, event, picked);
      }),
    );

    ActionOutcome::Stay
  })
}

pub(super) fn edit(edit: &Edit, showing: &dyn Showing) -> Result<(), Never> {
  match edit {
    Edit::Insert { path, .. } => {
      let Ok(playing) = player::LocalPlayer::run(player::about());

      match playing {
        player::About::Yes => {}
        player::About::No => {
          return catalogue::play_sequence(
            AlbumQueue {
              tracks: vec![path.clone()],
              first: 0,
            },
            catalogue::Sequence::Tracks,
            showing,
          );
        }
      }
    }
    Edit::Jump(_) | Edit::Remove(_) => {}
  }

  edit_refresh(edit, showing)
}

fn edit_refresh(edit: &Edit, showing: &dyn Showing) -> Result<(), Never> {
  match connection::Effect::run(queue::edit(edit), &mut LocalBus) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("could not edit the music queue: {fault}");
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Music"),
          "Could not update the queue",
          None,
        ),
      );
    }
  }

  showing.refresh();

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_workers::HostWorkers;

  struct Draw(u8);

  impl Randomness for Draw {
    type Error = std::io::Error;

    fn fill(&mut self, bytes: &mut [u8]) -> std::io::Result<()> {
      bytes.fill(self.0);

      Ok(())
    }
  }

  #[test]
  fn an_active_song_or_a_retained_queue_prevents_the_offer() {
    let queued = [Track {
      entry: queue::Entry {
        revision: 1,
        position: 0,
      },
      path: PathBuf::from("queued.ogg"),
    }];
    let offer = || Row::text("Offered", Aside(""));

    for sound in [Sound::Playing, Sound::Paused] {
      let Ok(row) = fallback(Some(sound), Some(&[]), offer);
      assert_eq!(row.says, "The queue is empty");
    }

    for sound in [None, Some(Sound::Stopped)] {
      let Ok(row) = fallback(sound, Some(&queued), offer);
      assert_eq!(row.says, "Not Playing");
    }

    let Ok(unavailable) = fallback(Some(Sound::Stopped), None, offer);
    assert_eq!(unavailable.says, "Queue unavailable");
  }

  #[test]
  fn an_idle_player_offers_playback_or_audio_downloads() -> Result<(), console_core_concurrency_actors::BootError> {
    let booted = HostWorkers::run(console_core_concurrency_actors::boot::<Music, _>(()))?;
    let paths = [PathBuf::from("one.flac"), PathBuf::from("two.ogg")];
    let Ok(song) = random_song(&paths, &mut Draw(3));
    assert_eq!(song, Some(Path::new("two.ogg")));

    let Ok(play) = fallback(Some(Sound::Stopped), Some(&[]), || {
      suggestion(&booted.actor, &paths, &mut Draw(0))
    });
    let Ok(download) = fallback(None, None, || suggestion(&booted.actor, &[], &mut Draw(0)));
    let Ok(()) = HostWorkers::run(booted.scope.close());

    assert_eq!(play.says, "Play a Random Song");
    assert!(matches!(play.does, Some(Handler::Call(_))));
    assert_eq!(download.says, "Download a Song");
    let Ok(downloads) = InternalProgram::Downloads.name();
    assert!(matches!(
      download.does,
      Some(Handler::Run(words)) if matches!(words.as_slice(), [program, tab]
        if matches!((Path::new(program).ends_with(downloads), tab.as_str()), (true, "Audio")))
    ));

    Ok(())
  }
}
