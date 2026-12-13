//! Show the actual playback order and route queue edits through the panel actor.

use console_bus::connection::{self, LocalBus};
use console_music_service::library::AlbumQueue;
use console_music_service::{
  queue,
  queue::{Edit, Placement, Track},
};
use console_panel_user_interface::page::{SELECT, SHOW_IN_FILES, Subject};

use super::*;

pub(super) fn page(held: &Panel) -> Result<Page, Never> {
  let drawing = held.clone();
  let Ok(loading) = Rows::computed(move || {
    let Ok(rows) = rows(&drawing);

    rows
  });
  let Ok(page) = Page::new("Up Next", loading);

  page.with_subscription(EventGroup::Player, player::worth_asking_after)
}

fn rows(held: &Panel) -> Result<Vec<Row>, Never> {
  let upcoming = match connection::Effect::run(queue::tracks(), &mut LocalBus) {
    Ok(tracks) => tracks,
    Err(_player_unavailable) => Vec::new(),
  };

  match upcoming.split_first() {
    Some((current, pending)) => {
      let Ok(current_name) = name(current);
      let Ok(head) = Row::naming(&current_name, Aside("Current track"));
      let mut rows = vec![head];

      for track in pending {
        let row = entry(held, track)?;
        rows.push(row);
      }

      Ok(rows)
    }
    None => {
      let Ok(empty) = Row::placeholder("The queue is empty");

      Ok(vec![empty])
    }
  }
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
          return catalog::play_sequence(
            AlbumQueue {
              tracks: vec![path.clone()],
              first: 0,
            },
            catalog::Sequence::Tracks,
            showing,
          );
        }
      }
    }
    Edit::Jump(_) | Edit::Remove(_) => {}
  }

  match connection::Effect::run(queue::edit(edit), &mut LocalBus) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("could not edit the music queue: {fault}");
      let Ok(()) = console_notifications::LocalNotifications::run(console_notifications::notify(
        console_notifications::Application("Music"),
        "Could not update the queue",
        None,
      ));
    }
  }

  showing.refresh();

  Ok(())
}
