//! The player and Music Library share the songs and Now Playing views.
//!
//! The transport speaks MPRIS to one session player. The management app also
//! has album and recording review tabs whose actions go through the same
//! card actor. The panel by the bar has only Now Playing.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
mod artists;
mod catalogue;
mod conversion;
mod metadata;
mod queue;

use catalogue::{albums_page, manage_effect, review_page};
use console_core_arguments::{Command, Operands};
use console_operating_system_atomic_writes::LocalFiles;
use console_core_iteration::{Step, iterate};
use console_core_localization::positional;
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted};
use console_device_locations::LocalPlaces;
use console_core_time::Duration;
use metadata::suggestions_page;
use std::collections::VecDeque;
use std::path::Path;

use crate::ascii;
use crate::library::{self, Kind};
use crate::looking::{self, Song};
use crate::management::{Request, Status, Task, Work};
use crate::update::{
  ApplicationCommand, Closes, LibraryCommand, Music, MusicEffect, MusicEvent, Output,
  PanelUpdate, PlayerSetting, Standing, closes,
};
use crate::{album_art, albums, review};
use console_core_concurrency_actors::Actor;
use console_device_events_client::again::Worth;
use console_music_client::player::{self, Order, Over, Playing, Sound};
use console_music_library::selection::{Selection, Visibility};
use console_panel_user_interface::background_job;
use console_panel_user_interface::card::{Card, Door};
use console_panel_user_interface::icons::Icon;
use console_panel_user_interface::page::{
  ActionOutcome, Active, Aside, Bar, ButtonPress, Handler, LoadedRows, Page, Picture, Row, Rows,
  Showing,
};
use console_panel_user_interface::running;
use console_program_contract::EventGroup;

const TALL: u32 = 8;

const ABOUT: &str = "Search songs, artists or albums";

const MANY: u32 = 120;

const SCRUB: i64 = 5_000_000;

type Panel = Actor<Music>;

fn music_folder() -> Result<std::path::PathBuf, Never> {
  console_operating_system_atomic_writes::Effect::run(library::folder(), &mut (LocalPlaces, LocalFiles))
}

fn panel_state(held: &Panel) -> Result<Standing, Never> {
  Ok(match held.get() {
    Ok(standing) => standing,
    Err(_the_actor_has_gone) => {
      console_core_logging::warn!(
        "music-panel: the panel's own state is missing, so it drew as it opened"
      );

      Standing::default()
    }
  })
}

fn decided(held: &Panel, heard: MusicEvent) -> Result<Vec<MusicEffect>, Never> {
  Ok(match held.send(heard) {
    Ok(effects) => effects,
    Err(_the_actor_has_gone) => {
      console_core_logging::warn!(
        "music-panel: the panel's own state is missing, so the press did nothing"
      );

      Vec::new()
    }
  })
}

fn press(held: &Panel, heard: MusicEvent, showing: &dyn Showing) -> Result<(), Never> {
  let Ok(effects) = decided(held, heard);
  let pending = VecDeque::from(effects);
  let drained = iterate(pending, |mut pending_2| {
    let effect = match pending_2.pop_front() {
      Some(effect) => effect,
      None => return Ok(Step::Halt(())),
    };
    let Ok(reply) = carry(held, &effect, showing);

    match reply {
      Some(request) => {
        let Ok(effects_2) = decided(held, MusicEvent::Manage(request));

        for effect_2 in effects_2.into_iter().rev() {
          pending_2.push_front(effect_2);
        }
      }
      None => {}
    }

    Ok(Step::Again(pending_2))
  });

  press_with_drained(drained)
}

fn press_with_drained(
  drained: core::result::Result<(), console_core_iteration::Endless>,
) -> Result<(), Never> {
  match drained {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("could not finish Music Library effects: {fault}"),
  }

  Ok(())
}

fn application_command(
  command: ApplicationCommand<'_>,
  showing: &dyn Showing,
) -> Result<Option<Request>, Never> {
  match command {
    ApplicationCommand::Index(runs) => {
      let Ok(task) = console_panel_user_interface::tasks::Task::of(runs.clone());

      showing.run(task);
    }
    ApplicationCommand::ShowInFiles(runs) => {
      let whole = running::words_of(runs)?;

      showing.leave_running(whole);
    }
  }

  Ok(None)
}

fn carry(
  held: &Panel,
  music: &MusicEffect,
  showing: &dyn Showing,
) -> Result<Option<Request>, Never> {
  let Ok(output) = music.output();

  match output {
    Output::ApplicationCommand(command) => application_command(command, showing),
    Output::PanelUpdate(update) => panel_update(update, showing),
    Output::PlayerSetting(setting) => player_setting(setting, showing),
    Output::LibraryCommand(command) => library_command(held, command, showing),
  }
}

fn panel_update(
  update: PanelUpdate<'_>,
  showing: &dyn Showing,
) -> Result<Option<Request>, Never> {
  match update {
    PanelUpdate::Replace(row) => {
      let Ok(index) = fitted(*row);

      showing.replace(index)
    }
    PanelUpdate::Notify(said) => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Music Library"),
          said,
          None,
        ),
      );
    }
    PanelUpdate::ForgetTyping => showing.forget_typing(),
  }

  Ok(None)
}

fn player_setting(
  setting: PlayerSetting<'_>,
  showing: &dyn Showing,
) -> Result<Option<Request>, Never> {
  match setting {
    PlayerSetting::Shuffle(order) => player::LocalPlayer::run(player::shuffle(*order))?,
    PlayerSetting::Repeat(over) => player::LocalPlayer::run(player::repeat(*over))?,
  }

  showing.refresh();
  Ok(None)
}

fn library_command(
  held: &Panel,
  command: LibraryCommand<'_>,
  showing: &dyn Showing,
) -> Result<Option<Request>, Never> {
  match command {
    LibraryCommand::Manage(work) => return manage_effect(held, work, showing),
    LibraryCommand::Play(path) => play_track(path, showing)?,
    LibraryCommand::Queue(edit) => queue::edit(edit, showing)?,
  }

  Ok(None)
}

fn play_track(path: &Path, showing: &dyn Showing) -> Result<(), Never> {
  let folder = music_folder()?;
  let words = player::opening_words(path, &folder)?;
  let args: Vec<_> = words.iter().map(String::as_str).collect();
  let Ok(command) = console_program_contract::Command::internal(
    console_device_internal_programs::InternalProgram::MusicPlayer,
    &args,
  );
  let Ok(start) = running::words_of(&command);
  showing.leave_running(start);

  Ok(())
}

fn playing_rows(held: &Panel, playback: &player::Subscription) -> Result<Vec<Row>, Never> {
  let asked = player::LocalPlayer::run(playback.current())?;

  match asked.as_ref() {
    Some(playing) => match playing.sound {
      Sound::Playing | Sound::Paused => playing_card(held, playing),
      Sound::Stopped => queue::stopped(held, Some(Sound::Stopped)),
    },
    None => queue::stopped(held, None),
  }
}

fn typed_in(held: &Panel) -> Result<String, Never> {
  let standing = panel_state(held)?;

  Ok(standing.typed.trim().to_string())
}

fn press_at(held: &Panel) -> Result<u32, Never> {
  let standing = panel_state(held)?;

  Ok(standing.press)
}

fn playing_card(held: &Panel, playing: &Playing) -> Result<Vec<Row>, Never> {
  let cover = playing_card_cover(playing)?;

  let drawn = match cover {
    Some(cover_2) => cover_2,
    None => ascii::room(TALL)?,
  };

  let head = playing_card_head(playing, &drawn)?;
  playing_card_with_head(held, playing, head)
}

fn playing_card_cover(playing: &Playing) -> Result<Option<ascii::Cover>, Never> {
  Ok(match playing.art.as_deref() {
    Some(art) => ascii::read(art, TALL)?,
    None => None,
  })
}

fn playing_card_head(playing: &Playing, drawn: &ascii::Cover) -> Result<Row, Never> {
  let under = match playing.album.trim().as_bytes() {
    [] => playing.artist.clone(),
    [_, ..] => format!("{} \u{2014} {}", playing.artist, playing.album),
  };

  let markup = drawn.markup()?;
  head_row(Head {
    sleeve: &markup,
    title: &playing.title,
    under: under.trim(),
  })
}

fn playing_card_with_head(held: &Panel, playing: &Playing, head: Row) -> Result<Vec<Row>, Never> {
  let Ok(position) = player::LocalPlayer::run(player::position());
  let scrub = scrub_row(Scrub {
    at: position,
    of: playing.length_micros,
  })?;
  let at = press_at(held)?;
  let transport = transport_row(held, playing, at)?;
  let walking = walking(held, transport)?;
  let Ok(chief) = walking.chief();
  let rows = vec![head, scrub, chief];

  Ok(rows)
}

fn walking(held: &Panel, row: Row) -> Result<Row, Never> {
  let Ok(of) = console_core_number_conversion::fitted::<_, u32>(
    row
      .buttons
      .as_ref()
      .map_or(0, |across| across.presses.len()),
  );
  let held_2 = held.clone();

  row.adjusting(move |by| {
    let ::core::result::Result::Ok(_) = decided(&held_2, MusicEvent::Along { by, of });
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Head<'a> {
  sleeve: &'a str,
  title: &'a str,
  under: &'a str,
}

fn head_row(head: Head<'_>) -> Result<Row, Never> {
  let Head {
    sleeve,
    title,
    under,
  } = head;

  Row::stacked(Picture::Written(sleeve.to_string()), title, Aside(under))
}

fn scrub_row(scrub: Scrub) -> Result<Row, Never> {
  let done = clock(scrub.at)?;

  let whole = match scrub.of {
    1.. => clock(scrub.of)?,
    ..=0 => String::new(),
  };

  let bar = scrub_bar(scrub)?;

  let Ok(nothing) = Handler::and_stay(|_| {});
  let Ok(row) = Row::new(&done, Aside(&whole), nothing);
  let Ok(row_2) = row.picturing(Picture::Bar(bar));
  let Ok(row_3) = row_2.adjusting(move |directory| {
    let Ok(step) = scrub_to(scrub, directory);
    let Ok(()) = player::LocalPlayer::run(player::seek(step));
  });

  row_3.seeking(|showing, frac| {
    let Ok(()) = player::LocalPlayer::run(player::seek(player::TrackFraction(frac)));

    showing.refresh();
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scrub {
  at: i64,
  of: i64,
}

fn scrub_bar(scrub: Scrub) -> Result<Bar, Never> {
  let Ok(at) = fitted(scrub.at.max(0));
  let Ok(of) = fitted(scrub.of.max(0));

  Ok(Bar { at, of })
}

fn clock(micros: i64) -> Result<String, Never> {
  let Ok(micros_2) = fitted::<i64, u64>(micros);

  positional(Duration::from_micros(micros_2))
}

fn scrub_to(scrub: Scrub, directory: i32) -> Result<player::TrackFraction, Never> {
  let Scrub { at, of } = scrub;
  let target = at
    .within_limits_add(i64::from(directory).within_limits_multiply(SCRUB))
    .clamp(0, of);

  let Ok(along) = target.float();
  let Ok(whole) = of.max(1).float();

  Ok(player::TrackFraction(along / whole))
}

fn transport_row(held: &Panel, playing: &Playing, at: u32) -> Result<Row, Never> {
  let Ok(shuffling) = player::LocalPlayer::run(player::shuffling());
  let Ok(over) = player::LocalPlayer::run(player::over());
  let shuffle = held.clone();
  let repeat = held.clone();

  let Ok(shuffles) = ButtonPress::new(
    Icon::Shuffle,
    match shuffling {
      Order::Any => Active::Yes,
      Order::AsListed => Active::No,
    },
    move |showing| {
      let Ok(shuffling_2) = player::LocalPlayer::run(player::shuffling());

      let Ok(()) = press(&shuffle, MusicEvent::Shuffling(shuffling_2), showing);
    },
  );
  let Ok(previous) = ButtonPress::new(Icon::Previous, Active::No, |showing| {
    let Ok(()) = player::LocalPlayer::run(player::previous());

    showing.refresh();
  });
  let Ok(playing_2) = ButtonPress::new(
    match playing.sound {
      Sound::Paused | Sound::Stopped => Icon::Play,
      Sound::Playing => Icon::Pause,
    },
    Active::No,
    |showing| {
      let Ok(()) = player::LocalPlayer::run(player::play_pause());

      showing.refresh();
    },
  );
  let Ok(playing_3) = playing_2.chief();
  let Ok(next) = ButtonPress::new(Icon::Next, Active::No, |showing| {
    let Ok(()) = player::LocalPlayer::run(player::next());

    showing.refresh();
  });
  let Ok((repeat_icon, active)) = repeat_button(over);
  let Ok(repeats) = ButtonPress::new(repeat_icon, active, move |showing| {
    let Ok(over_2) = player::LocalPlayer::run(player::over());

    let Ok(()) = press(&repeat, MusicEvent::Repeating(over_2), showing);
  });
  let presses = vec![shuffles, previous, playing_3, next, repeats];
  let Ok(at_2) = fitted(at);

  Row::pressing(presses, at_2)
}

fn repeat_button(over: Over) -> Result<(Icon, Active), Never> {
  Ok(match over {
    Over::On => (Icon::Repeat, Active::No),
    Over::Round => (Icon::Repeat, Active::Yes),
    Over::Again => (Icon::RepeatSong, Active::Yes),
  })
}

fn music_rows(held: &Panel, folder: &Path, songs: Vec<Song>) -> Result<Vec<Row>, Never> {
  let typed = typed_in(held)?;

  match typed.len() {
    0 => in_the_folder(held, folder, songs),
    1.. => answering(held, folder, &songs, &typed),
  }
}

fn in_the_folder(held: &Panel, folder: &Path, mut listed: Vec<Song>) -> Result<Vec<Row>, Never> {
  match listed.as_slice() {
    [] => {
      let Ok(row) = Row::placeholder(&format!("No Music in {}", folder.display()));

      return Ok(vec![row]);
    }
    [_first, ..] => {}
  }

  listed.sort_by_cached_key(|song| {
    let Ok(name) = song.says();
    let Ok(rank) = console_panel_user_interface::page::sort_rank(name);

    (rank, name.to_lowercase())
  });

  let listed_rows: Result<Vec<Row>, Never> = listed
    .iter()
    .map(|song| played(held, song, folder))
    .collect();
  let Ok(rows) = listed_rows;

  console_panel_user_interface::page::lettered(rows)
}

fn selection() -> Result<Selection, Never> {
  Ok(
    match console_operating_system_atomic_writes::Effect::run(
      Selection::load(),
      &mut (LocalPlaces, LocalFiles),
    ) {
      Ok(selection) => selection,
      Err(fault) => {
        console_core_logging::warn!("could not read Music Library selections: {fault}");

        Selection::default()
      }
    },
  )
}

fn visible_songs(folder: &Path) -> Result<Vec<Song>, Never> {
  let listed = songs(folder)?;

  included(listed)
}

fn included(mut songs: Vec<Song>) -> Result<Vec<Song>, Never> {
  let Ok(()) =
    crate::suggestions::LocalMetadata::run(crate::suggestions::apply_saved(&mut songs));
  let selected = selection()?;
  songs.retain(|song| selected.visibility(&song.path) == Ok(Visibility::Included));

  Ok(songs)
}

fn answering(held: &Panel, folder: &Path, songs: &[Song], word: &str) -> Result<Vec<Row>, Never> {
  let found = looking::ranked(songs, word)?;

  match found.len() {
    0 => {
      let Ok(row) = Row::placeholder(&format!("No Results for \u{201c}{word}\u{201d}"));

      return Ok(vec![row]);
    }
    1.. => {}
  }

  let mut rows: Vec<Row> = Vec::new();
  let Ok(most) = console_core_number_conversion::index(MANY);

  for song in found.iter().take(most) {
    let row = played(held, song, folder)?;

    rows.push(row);
  }

  Ok(rows)
}

fn songs(folder: &Path) -> Result<Vec<Song>, Never> {
  let Ok(cache) = LocalPlaces::run(console_device_locations::Base::Cache.user());

  let cache_3 = match cache {
    Some(cache_2) => cache_2,
    None => return LocalFiles::run(looking::songs(folder, &[])),
  };

  let at = looking::at(&cache_3)?;
  let Ok(known) = console_operating_system_atomic_writes::LocalFiles::run(looking::load(&at));

  LocalFiles::run(looking::songs(folder, &known))
}

fn played(held: &Panel, song: &Song, folder: &Path) -> Result<Row, Never> {
  let says = song.says()?;
  let aside = song.aside(folder)?;
  let plays = plays(held, &song.path, Kind::ASong)?;
  let Ok(row) = Row::stacked_action(Picture::None, says, Aside(&aside), plays);
  let Ok(key) = player::on_bus(&song.path);
  let Ok(row_2) = row.selectable(&key);

  queue::offer_song(row_2, held, says, &song.path)
}

fn plays(held: &Panel, path: &Path, folder: Kind) -> Result<Handler, Never> {
  let held_2 = held.clone();
  let path_2 = path.to_path_buf();

  Handler::and_stay(move |showing| {
    let Ok(()) = press(
      &held_2,
      MusicEvent::Chose {
        path: path_2.clone(),
        kind: folder,
      },
      showing,
    );
  })
}

fn playing_page(held: &Panel) -> Result<Page, Never> {
  let showing = held.clone();
  let playback = player::Subscription::default();
  let reading = playback.clone();

  let Ok(asked) = Rows::computed(move || {
    let Ok(rows) = playing_rows(&showing, &reading);

    rows
  });
  let Ok(page) = Page::new("Now Playing", asked);
  let Ok(page_2) = page.in_the_middle();

  observe_player(page_2, playback, Worth::Querying)
}

fn observe_player(
  page: Page,
  playback: player::Subscription,
  position: Worth,
) -> Result<Page, Never> {
  let reset = playback.clone();
  let Ok(watching) = page.with_subscription(EventGroup::Player, move |line| {
    playback.receive(line, position)
  });
  watching.on_subscription_gap(move || reset.gap())
}

fn music_page(held: &Panel, purpose: Holds) -> Result<Page, Never> {
  let reading = held.clone();
  let backing = held.clone();
  let typing = held.clone();
  let playback = player::Subscription::default();
  let current = playback.clone();

  let Ok(observe) = background_job::observer(
    background_job::LocalJobs,
    background_job::Query::Named(console_program_contract::background_job::MUSIC),
  );
  let Ok(asked) = Rows::with_completion(move || {
    let jobs = match purpose {
      Holds::Management => observe(),
      Holds::Playing | Holds::Library => background_job::Snapshot::Empty,
    };
    let Ok(loaded) = library_rows(&reading, purpose, &jobs, &current);

    loaded
  });
  let Ok(page) = Page::new("All Songs", asked);
  let Ok(opening) = page.reading_after_first_frame();
  let Ok(waiting) = opening.meanwhile(|| {
    let Ok(row) = Row::placeholder("Loading songs…");

    vec![row]
  });
  let Ok(page_2) = waiting.trashing_selected();
  let Ok(page_3) = page_2.on_back(move |showing| {
    let Ok(was) = panel_state(&backing);

    let Ok(()) = press(&backing, MusicEvent::Back, showing);

    let Ok(closes) = closes(&was);

    match closes {
      Closes::Yes => ActionOutcome::Close,
      Closes::No => ActionOutcome::Stay,
    }
  });

  let Ok(searchable) = page_3.searching(ABOUT, move |showing, word| {
    let Ok(()) = press(&typing, MusicEvent::Typed(word.to_string()), showing);
  });

  observe_page(searchable, purpose, playback)
}

fn observe_page(
  searchable: Page,
  purpose: Holds,
  playback: player::Subscription,
) -> Result<Page, Never> {
  match purpose {
    Holds::Management => {
      let Ok(watching_player) = observe_player(searchable, playback, Worth::Ignoring);

      console_panel_user_interface::background_job::LocalJobs::run(
        console_panel_user_interface::background_job::watch(watching_player),
      )
    }
    Holds::Library | Holds::Playing => Ok(searchable),
  }
}

fn library_rows(
  held: &Panel,
  purpose: Holds,
  jobs: &background_job::Snapshot,
  playback: &player::Subscription,
) -> Result<LoadedRows, Never> {
  let Ok(folder) = music_folder();
  let Ok(catalogue) = songs(&folder);
  let event = match purpose {
    Holds::Library | Holds::Playing => {
      let Ok(unread) = looking::unread(&catalogue);

      MusicEvent::Arrived { unread }
    }
    Holds::Management => MusicEvent::Manage(Request::Opened),
  };
  let Ok(visible) = included(catalogue);
  let Ok(mut rows) = music_rows(held, &folder, visible);

  match purpose {
    Holds::Management => {
      let Ok(()) = management_shortcuts(held, jobs, playback, &mut rows);
    }
    Holds::Library | Holds::Playing => {}
  }

  let after = held.clone();
  let Ok(loaded) = LoadedRows::new(rows);

  loaded.then(move |showing| {
    let Ok(()) = press(&after, event, showing);
  })
}

fn management_shortcuts(
  held: &Panel,
  jobs: &background_job::Snapshot,
  playback: &player::Subscription,
  rows: &mut Vec<Row>,
) -> Result<(), Never> {
  let Ok(typed) = typed_in(held);

  match typed.as_str() {
    "" => {
      let Ok(convert) = conversion::row(jobs);
      rows.insert(0, convert);
    }
    _search => {}
  }

  let Ok(shortcut) = now_playing_shortcut(playback);

  match shortcut {
    Some(row) => rows.insert(0, row),
    None => {}
  }

  Ok(())
}

fn now_playing_shortcut(playback: &player::Subscription) -> Result<Option<Row>, Never> {
  let Ok(current) = player::LocalPlayer::run(playback.current());
  let playing = match current {
    Some(playing) => playing,
    None => return Ok(None),
  };
  let label = match playing.sound {
    Sound::Playing => "Now Playing",
    Sound::Paused => "Paused",
    Sound::Stopped => return Ok(None),
  };
  let Ok(does) = Handler::and_stay(|showing| showing.turn_to(4));
  let title = format!("{label} — {}", playing.title);
  let Ok(row) = Row::new(&title, Aside(&playing.artist), does);
  let Ok(opening) = row.opening();

  Ok(Some(opening))
}

pub const WHO: &str = "music-panel";

pub const APP: &str = "music";

const DOOR: &str = "music";

pub const COMMAND: Command = Command {
  name: "music-panel",
  about: "what is playing, and what plays next",
  flags: &[],
  operands: Operands::None,
};

pub fn door(_argv: &[String]) -> Result<Door, Never> {
  Door::closing(DOOR)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
  Playing,
  Library,
  Management,
}

fn held_as(holds: Holds) -> Result<Card, Never> {
  Card::supervised::<Music, _>((), move |held| {
    let Ok(playing) = playing_page(held);
    let Ok(upcoming) = queue::page(held);

    Ok(match holds {
      Holds::Playing => vec![playing, upcoming],
      Holds::Library => {
        let Ok(music) = music_page(held, holds);

        let Ok(artists) = artists::page(held);

        vec![music, playing, artists, upcoming]
      }
      Holds::Management => {
        let Ok(music) = music_page(held, holds);
        let Ok(albums) = albums_page(held);
        let Ok(review) = review_page(held);
        let Ok(suggestions) = suggestions_page(held);

        let Ok(artists) = artists::page(held);

        vec![
          music,
          albums,
          review,
          suggestions,
          playing,
          artists,
          upcoming,
        ]
      }
    })
  })
}

pub fn card(_argv: &[String]) -> Result<Card, Never> {
  held_as(Holds::Playing)
}

pub fn library(_argv: &[String]) -> Result<Card, Never> {
  let card = held_as(Holds::Library)?;

  card.opening_at(Some("All Songs"))
}

pub fn management(_argv: &[String]) -> Result<Card, Never> {
  let card = held_as(Holds::Management)?;

  card.opening_at(Some("All Songs"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsSubtract;
  use console_core_iteration::reject::*;
  use console_panel_user_interface::page::{Heading, Same};
  use std::error::Error;

  const SINGLE: i64 = 180_000_000;
  const MIX: i64 = 4_380_000_000;

  fn card() -> Result<Vec<Row>, Never> {
    let Ok(room) = ascii::room(TALL);
    let Ok(markup) = room.markup();

    let Ok(head) = head_row(Head {
      sleeve: &markup,
      title: "Blue Monday",
      under: "New Order \u{2014} Power, Corruption & Lies",
    });

    let Ok(scrub) = scrub_row(Scrub { at: 0, of: SINGLE });
    let Ok(play) = ButtonPress::new(Icon::Play, Active::No, |_| ());
    let Ok(pressing) = Row::pressing(vec![play], 0);

    Ok(vec![head, scrub, pressing])
  }

  #[test]
  fn nothing_on_the_card_that_cannot_be_pressed_is_stood_on() {
    let Ok(rows) = card();

    assert_eq!(
      rows.first().map(Row::heading),
      Some(Ok(Heading::Yes)),
      "the head is stood on for nothing",
    );
    assert_eq!(
      rows
        .iter()
        .reject(|row| row.heading() != Ok(Heading::Yes))
        .count(),
      1,
      "a card about one song reads more than its head",
    );
  }

  #[test]
  fn the_sleeve_keeps_its_room_before_there_is_a_cover_for_it() -> Result<(), Box<dyn Error>> {
    let Ok(room) = ascii::room(TALL);
    let Ok(markup) = room.markup();

    let Ok(empty) = head_row(Head {
      sleeve: &markup,
      title: "Blue Monday",
      under: "New Order",
    });

    let Ok(plain) = room.plain();

    let tall = u32::try_from(plain.lines().count())?;

    assert_eq!(tall, TALL);
    assert!(
      plain
        .lines()
        .all(|line| u32::try_from(line.chars().count()) == Ok(room.columns))
    );

    let Ok(bare) = Row::stacked(Picture::None, "Blue Monday", Aside("New Order"));

    assert_eq!(empty.looks_like(&bare), Ok(Same::No));

    Ok(())
  }

  #[test]
  fn the_bar_steps_by_the_same_few_seconds_whatever_the_song_is() {
    let moved = |total: i64| {
      let Ok(scrub_to) = scrub_to(
        Scrub {
          at: 30_000_000,
          of: total,
        },
        1,
      );
      let Ok(whole) = total.float();

      (scrub_to.0 * whole - 30_000_000.0) / 1_000_000.0
    };

    assert!(
      (moved(SINGLE) - 5.0).abs() < 0.001,
      "a single moved {}",
      moved(SINGLE)
    );
    assert!(
      (moved(MIX) - 5.0).abs() < 0.001,
      "a mix moved {}",
      moved(MIX)
    );
  }

  #[test]
  fn the_bar_stops_at_both_ends_of_the_song() {
    let Ok(back) = scrub_to(
      Scrub {
        at: 1_000_000,
        of: SINGLE,
      },
      -1,
    );
    let Ok(on) = scrub_to(
      Scrub {
        at: SINGLE.within_limits_subtract(1_000_000),
        of: SINGLE,
      },
      1,
    );

    assert!(back.0 < f64::EPSILON);
    assert!((on.0 - 1.0).abs() < f64::EPSILON);
  }
}
