//! What the panel presses, answered where kew used to answer it.
//!
//! The interface is not this player's design and is not this desktop's either:
//! it is MPRIS, spelled the way `console_music_client::player` already reads it and
//! the way the checks already press it through busctl. So the surface came
//! first and the player was written to it, which is the opposite of how the
//! rest of this tree is built and is right here -- a panel that has to be
//! changed to meet its player would have made the swap unpressable.
//!
//! The driver answers one request at a time. When a request starts a song,
//! the effect reads its metadata and cover before replying. This lets the
//! panel fill the now-playing card as playback starts.
//!
//! `PropertiesChanged` is emitted for the pair a listener actually acts on --
//! what is playing, and whether it is. Nothing here polls to find out, and the
//! panel is welcome to go on asking.
//!
//! The position is not one of them, because MPRIS says a listener works out
//! where the song is from the rate and never hears it change, and a panel
//! written here may not keep a timer to do that sum. So each whole second
//! played is `PositionChanged` on this player's own interface instead: the
//! card showing the clock listens for it, and the bars, which have no clock,
//! go on hearing only the pair.
//!
//! ## What answers, and what carries the answer
//!
//! The driver supplies the player services and sends the reply returned by
//! the effect. Tests can use the same entry point with their own services
//! and inspect the reply without connecting to a bus.
//!
//! It was gio's before, and gio is glib, and glib is a main loop and a type
//! system and an object system carried on a device for one program that draws
//! nothing. `console-bus-freedesktop` is the wire this desktop already wrote to hold the
//! notification name, and a player is the second thing on it: what a service
//! needs beyond what a daemon needed is properties and introspection, which
//! are two more members rather than another library.

use console_core_arithmetic::WithinLimitsAdd;
mod services;

use console_bus_freedesktop::connection::{ConnectionError, Effect, Sender};
use console_bus_freedesktop::messages::{Message, Signal, Truth, ValidationError, Value};
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Reader, Writer};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_device_locations::Locations;
use console_core_randomness::Randomness;
use console_operating_system::recovery::Outcome;
use console_program_response_times::{Wait, Waiting};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use crate::answers::{self, Reply, Song, Status};
use crate::bookmark::{self, Bookmark, PositionSaved, QueueSaved};
use crate::library;
use crate::playlist::{Context, Moved, Order, Playlist, SavedQueue};
use crate::queue;
use crate::sounding::{Sounding, Wanted};
use crate::{art, tags};
use console_core_state_machine::SingleEffectMachine;

pub use services::{LocalPlayer, PlayerServices};

const CHANGED: &str = "org.freedesktop.DBus.Properties";

const LOOKING: &str = "org.freedesktop.DBus.Introspectable";

const PEER: &str = "org.freedesktop.DBus.Peer";
const SESSION: &str = "org.console.MusicPlayer.Session";

const ROOT_SAYS: [(&str, &str); 6] = [
  ("CanQuit", "b"),
  ("CanRaise", "b"),
  ("HasTrackList", "b"),
  ("Identity", "s"),
  ("SupportedUriSchemes", "as"),
  ("SupportedMimeTypes", "as"),
];

const PLAYER_SAYS: [(&str, &str); 15] = [
  ("PlaybackStatus", "s"),
  ("LoopStatus", "s"),
  ("Rate", "d"),
  ("Shuffle", "b"),
  ("Metadata", "a{sv}"),
  ("Volume", "d"),
  ("Position", "x"),
  ("MinimumRate", "d"),
  ("MaximumRate", "d"),
  ("CanGoNext", "b"),
  ("CanGoPrevious", "b"),
  ("CanPlay", "b"),
  ("CanPause", "b"),
  ("CanSeek", "b"),
  ("CanControl", "b"),
];

const XML: &str = r#"<node>
  <interface name="org.console.MusicPlayer.Queue">
    <method name="Get">
      <arg name="Revision" type="t" direction="out"/>
      <arg name="Tracks" type="a(us)" direction="out"/>
    </method>
    <method name="Enqueue">
      <arg name="Uri" type="s" direction="in"/>
      <arg name="Next" type="b" direction="in"/>
    </method>
    <method name="Jump">
      <arg name="Revision" type="t" direction="in"/>
      <arg name="Position" type="u" direction="in"/>
    </method>
    <method name="Remove">
      <arg name="Revision" type="t" direction="in"/>
      <arg name="Position" type="u" direction="in"/>
    </method>
  </interface>
  <interface name="org.console.MusicPlayer.Session">
    <method name="Checkpoint"/>
  </interface>
  <interface name="org.mpris.MediaPlayer2">
    <method name="Raise"/>
    <method name="Quit"/>
    <property name="CanQuit" type="b" access="read"/>
    <property name="CanRaise" type="b" access="read"/>
    <property name="HasTrackList" type="b" access="read"/>
    <property name="Identity" type="s" access="read"/>
    <property name="SupportedUriSchemes" type="as" access="read"/>
    <property name="SupportedMimeTypes" type="as" access="read"/>
  </interface>
  <interface name="org.mpris.MediaPlayer2.Player">
    <method name="Next"/>
    <method name="Previous"/>
    <method name="Pause"/>
    <method name="PlayPause"/>
    <method name="Stop"/>
    <method name="Play"/>
    <method name="Seek">
      <arg name="Offset" type="x" direction="in"/>
    </method>
    <method name="SetPosition">
      <arg name="TrackId" type="o" direction="in"/>
      <arg name="Position" type="x" direction="in"/>
    </method>
    <method name="OpenAlbum">
      <arg name="Uris" type="s" direction="in"/>
    </method>
    <method name="OpenTracks">
      <arg name="Uris" type="s" direction="in"/>
    </method>
    <method name="OpenUri">
      <arg name="Uri" type="s" direction="in"/>
    </method>
    <property name="PlaybackStatus" type="s" access="read"/>
    <property name="LoopStatus" type="s" access="readwrite"/>
    <property name="Rate" type="d" access="readwrite"/>
    <property name="Shuffle" type="b" access="readwrite"/>
    <property name="Metadata" type="a{sv}" access="read"/>
    <property name="Volume" type="d" access="readwrite"/>
    <property name="Position" type="x" access="read"/>
    <property name="MinimumRate" type="d" access="read"/>
    <property name="MaximumRate" type="d" access="read"/>
    <property name="CanGoNext" type="b" access="read"/>
    <property name="CanGoPrevious" type="b" access="read"/>
    <property name="CanPlay" type="b" access="read"/>
    <property name="CanPause" type="b" access="read"/>
    <property name="CanSeek" type="b" access="read"/>
    <property name="CanControl" type="b" access="read"/>
  </interface>
</node>"#;

pub struct PlayerState {
  pub list: Playlist,
  pub sounding: Sounding,
  pub playing: Song,
  pub folder: Option<PathBuf>,
  pub turn: u64,
  queue_revision: u64,
  album: Option<crate::loudness::AlbumGain>,
}

enum Restored {
  Yes,
  No,
}

pub enum PlaybackRequest<'a> {
  OpenAlbum(&'a str),
  OpenTracks(&'a str),
  OpenTrack(&'a Path),
  Ended,
  SavePosition,
}

impl PlayerState {
  #[must_use = "this effect does nothing until it is run"]
  pub fn new<Dependency: PlayerServices>(
    sounding: Sounding,
    folder: Option<PathBuf>,
  ) -> impl Effect<PlayerState, Never, Dependency> {
    move |services: &mut Dependency| Self::restore(sounding, folder, services)
  }

  fn restore(
    sounding: Sounding,
    folder: Option<PathBuf>,
    services: &mut impl PlayerServices,
  ) -> Result<PlayerState, Never> {
    let Ok(seed) = seed(services.randomness());
    let absolute_folder = match folder {
      Some(supplied) => match services.absolute(&supplied) {
        Ok(absolute) => Some(absolute),
        Err(_unrooted) => Some(supplied),
      },
      None => None,
    };
    let mut held = PlayerState {
      list: Playlist::default(),
      sounding,
      playing: Song::default(),
      folder: absolute_folder,
      turn: 0,
      queue_revision: seed.rotate_left(32),
      album: None,
    };

    let Ok(()) = held.remembered(services);

    Ok(held)
  }

  fn remembered(&mut self, services: &mut impl PlayerServices) -> Result<(), Never> {
    let Ok(kept) = bookmark::read().run(services);

    match kept {
      Some(kept_2) => self.remembered_bookmark(kept_2, services),
      None => Ok(()),
    }
  }

  fn remembered_bookmark(
    &mut self,
    kept: Bookmark,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    let Ok(restored) = self.restore_queue(&kept, services);

    match restored {
      Restored::Yes => Ok(()),
      Restored::No => self.remembered_song(kept, services),
    }
  }

  fn remembered_song(
    &mut self,
    kept: Bookmark,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    match filesystem::metadata(&kept.song).run(services.files()) {
      Ok(checked) => self.remembered_file(kept, checked, services),
      Err(fault) => {
        console_core_logging::debug!("could not restore {}: {fault}", kept.song.display());

        Ok(())
      }
    }
  }

  fn remembered_file(
    &mut self,
    kept: Bookmark,
    checked: std::fs::Metadata,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    match RestorableSong::from(checked.is_file()) {
      RestorableSong::RegularFile => self.remembered_library(kept, services),
      RestorableSong::Other => Ok(()),
    }
  }

  fn remembered_library(
    &mut self,
    kept: Bookmark,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    let Ok(under) = remembered_folder(self.folder.as_deref(), &kept.song);
    let under_3 = match under {
      Some(under_2) => under_2,
      None => return Ok(()),
    };
    let wait = Waiting::here(Wait {
      who: "music-player",
      what: "remembered",
    });
    let Ok(waiting) = wait.run(services.timing());
    let Ok(songs) = services.songs_under(&under_3);

    self.open_remembered(kept, songs, waiting, services)
  }

  fn open_remembered(
    &mut self,
    kept: Bookmark,
    songs: Vec<PathBuf>,
    mut waiting: Waiting,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    let Ok(()) = waiting.mark("walked").run(services.timing());
    let Ok(many) = fitted::<_, u64>(songs.len());
    let Ok(seed) = seed(services.randomness());
    let Ok(list) = self.list.open_library(songs, &kept.song, seed);

    self.list = list;
    self.ready_remembered(kept, waiting, many, services)
  }

  fn ready_remembered(
    &mut self,
    kept: Bookmark,
    mut waiting: Waiting,
    many: u64,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    let Ok(()) = waiting.mark("listed").run(services.timing());
    let Ok(()) = self.describing(&kept.song, &mut waiting, services);
    let Ok(()) = waiting.counted("songs", many);
    let Ok(()) = waiting.done_if_felt().run(services.timing());

    self
      .sounding
      .ready(&kept.song, kept.at)
      .run(services.playback())
  }
}

fn remembered_folder(folder: Option<&Path>, song: &Path) -> Result<Option<PathBuf>, Never> {
  Ok(match folder {
    Some(folder_2) => Some(folder_2.to_path_buf()),
    None => song.parent().map(Path::to_path_buf),
  })
}

impl PlayerState {
  fn restore_queue(
    &mut self,
    kept: &Bookmark,
    services: &mut impl PlayerServices,
  ) -> Result<Restored, Never> {
    let Ok(saved) = bookmark::read_queue().run(services);

    match saved {
      Some(queue) => self.restore_saved(queue, kept, services),
      None => Ok(Restored::No),
    }
  }

  fn restore_saved(
    &mut self,
    queue: SavedQueue,
    kept: &Bookmark,
    services: &mut impl PlayerServices,
  ) -> Result<Restored, Never> {
    let Ok(restored) = Playlist::restored(queue, &kept.song);

    match restored {
      Some(playlist) => self.restore_playlist(playlist, kept, services),
      None => Ok(Restored::No),
    }
  }

  fn restore_playlist(
    &mut self,
    playlist: Playlist,
    kept: &Bookmark,
    services: &mut impl PlayerServices,
  ) -> Result<Restored, Never> {
    let Ok(song) = playlist.song();
    let path = match song {
      Some(song_path) => song_path.to_path_buf(),
      None => return Ok(Restored::No),
    };

    self.list = playlist;
    self.restore_ready(path, kept, services)
  }

  fn restore_ready(
    &mut self,
    path: PathBuf,
    kept: &Bookmark,
    services: &mut impl PlayerServices,
  ) -> Result<Restored, Never> {
    let start = services.timing();
    let Ok(mut waiting) = Waiting::here(Wait {
      who: "music-player",
      what: "restore queue",
    })
    .run(start);
    let Ok(tracks) = self.list.tracks();
    let Ok(context) = self.list.context();
    let Ok(album) = album_for(context, tracks, services);
    self.album = album;
    let Ok(at) = restored_at(&path, kept);
    let timing = services.timing();
    let Ok(()) = waiting.mark("album gain").run(timing);
    let Ok(()) = self.describing(&path, &mut waiting, services);
    let Ok(gain) = self.gain();
    let Ok(()) = self
      .sounding
      .ready_with_gain(&path, at, gain)
      .run(services.playback());
    let end = services.timing();
    let Ok(()) = waiting.mark("playback setup").run(end);
    let Ok(()) = waiting.done_if_felt().run(end);

    Ok(Restored::Yes)
  }
}

fn album_for(
  context: Context,
  songs: &[PathBuf],
  services: &mut impl PlayerServices,
) -> Result<Option<crate::loudness::AlbumGain>, Never> {
  Ok(match context {
    Context::Library | Context::OrderedTracks => None,
    Context::Album => {
      let Ok(gain) = services.album_gain(songs);

      gain
    }
  })
}

fn restored_at(path: &Path, kept: &Bookmark) -> Result<crate::Seconds, Never> {
  Ok(match path.cmp(&kept.song) {
    Ordering::Equal => kept.at,
    Ordering::Less | Ordering::Greater => crate::Seconds(0.0),
  })
}

impl PlayerState {
  #[must_use = "this effect does nothing until it is run"]
  pub fn apply<'turn, Dependency: PlayerServices>(
    &'turn mut self,
    request: PlaybackRequest<'turn>,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(()) = match request {
        PlaybackRequest::OpenAlbum(argument) => {
          self.opened_sequence(argument, Context::Album, services)
        }
        PlaybackRequest::OpenTracks(argument) => {
          self.opened_sequence(argument, Context::OrderedTracks, services)
        }
        PlaybackRequest::OpenTrack(path) => self.opened(path, services),
        PlaybackRequest::Ended => {
          let Ok(moved) = self.list.finished();

          self.moved(moved, services)
        }
        PlaybackRequest::SavePosition => return self.remember_position(services).map(drop),
      };

      self.remember(services)
    }
  }

  fn remember(&mut self, services: &mut impl PlayerServices) -> Result<(), Never> {
    self.queue_revision = self.queue_revision.wrapping_add(1);
    self.checkpoint().run(services).map(drop)
  }

  #[doc = "Flush the queue and current playhead without invalidating outstanding queue selections."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn checkpoint<Dependency: PlayerServices>(
    &mut self,
  ) -> impl Effect<Outcome, Never, Dependency> {
    move |services: &mut Dependency| {
      let start = services.timing();
      let Ok(mut waiting) = Waiting::here(Wait {
        who: "music-player",
        what: "checkpoint",
      })
      .run(start);
      let Ok(pending) = self.list.pending_checkpoint();
      let queue_saved = match pending {
        Some(queue) => {
          let Ok(saved) = bookmark::write_queue(queue).run(services);
          let Ok(()) = self.list.recorded(saved);
          saved
        }
        None => QueueSaved::Yes,
      };
      let timing = services.timing();
      let Ok(()) = waiting.mark("queue").run(timing);
      let Ok(position) = self.remember_position(services);
      let end = services.timing();
      let Ok(()) = waiting.mark("position").run(end);
      let Ok(()) = waiting.done_if_felt().run(end);

      match (queue_saved, position) {
        (QueueSaved::Yes, PositionSaved::Yes) => Ok(Outcome::Current),
        (QueueSaved::No, _) | (_, PositionSaved::No) => Ok(Outcome::AtRisk),
      }
    }
  }

  fn edit_queue(
    &mut self,
    request: queue::Request,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    let Ok(effect) = queue::PlaybackQueue::apply_to(&mut self.list, request);
    let Ok(context) = self.list.context();

    match context {
      Context::Library | Context::OrderedTracks => self.album = None,
      Context::Album => {}
    }

    match effect {
      Some(queue::Effect::Start) => self.started(services)?,
      None => {}
    }

    self.remember(services)
  }

  fn remember_position(
    &self,
    services: &mut impl PlayerServices,
  ) -> Result<PositionSaved, Never> {
    let Ok(song) = self.list.song();

    let song_3 = match song {
      Some(song_2) => song_2.to_path_buf(),
      None => return Ok(PositionSaved::Yes),
    };

    let Ok(at) = self.sounding.position();

    bookmark::write_position(&song_3, crate::Seconds(at)).run(services)
  }

  fn opened_sequence(
    &mut self,
    argument: &str,
    context: Context,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    let Ok(saved) = library::album_paths(argument);

    match saved {
      Some(queue) => self.open_queue(queue, context, services),
      None => Ok(()),
    }
  }

  fn open_queue(
    &mut self,
    queue: library::AlbumQueue,
    context: Context,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    let library::AlbumQueue { tracks, first } = queue;
    let Ok(index) = index(first);
    let path = match tracks.get(index) {
      Some(path) => path.clone(),
      None => return Ok(()),
    };
    let Ok(playable) = playable_tracks(tracks, services);

    self.open_playable(playable, path, context, services)
  }

  fn open_playable(
    &mut self,
    playable: Vec<PathBuf>,
    path: PathBuf,
    context: Context,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    match RequestedTrack::from(playable.contains(&path)) {
      RequestedTrack::InQueue => self.start_sequence(playable, path, context, services),
      RequestedTrack::Absent => Ok(()),
    }
  }

  fn start_sequence(
    &mut self,
    playable: Vec<PathBuf>,
    path: PathBuf,
    context: Context,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    let Ok(gain) = album_for(context, &playable, services);
    let Ok(list) = Playlist::sequence(playable, &path, context);
    self.album = gain;
    self.list = list;

    self.started(services)
  }
}

fn playable_tracks(
  tracks: Vec<PathBuf>,
  services: &mut impl PlayerServices,
) -> Result<Vec<PathBuf>, Never> {
  let mut playable = Vec::new();

  for track in tracks {
    let Ok(available) = library::queueable(&track).run(services.files());

    match available {
      library::Playable::Yes => playable.push(track),
      library::Playable::No => {}
    }
  }

  Ok(playable)
}

impl PlayerState {
  fn opened(&mut self, at: &Path, services: &mut impl PlayerServices) -> Result<(), Never> {
    self.album = None;

    match services.absolute(at) {
      Ok(path) => self.open_absolute(path, services),
      Err(_unrooted) => Ok(()),
    }
  }

  fn open_absolute(
    &mut self,
    at: PathBuf,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    let wait = Waiting::here(Wait {
      who: "music-player",
      what: "library",
    });
    let Ok(waiting) = wait.run(services.timing());
    let Ok(under) = remembered_folder(self.folder.as_deref(), &at);
    let under_3 = match under {
      Some(under_2) => under_2,
      None => return Ok(()),
    };
    let Ok(songs) = services.songs_under(&under_3);
    let Ok(songs_2) = selected_songs(songs, &at, services);

    self.open_library_songs(at, songs_2, waiting, services)
  }

  fn open_library_songs(
    &mut self,
    at: PathBuf,
    songs: Vec<PathBuf>,
    mut waiting: Waiting,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    let Ok(()) = waiting.mark("walked").run(services.timing());
    let Ok(many) = fitted::<_, u64>(songs.len());
    let Ok(seed) = seed(services.randomness());
    let Ok(list) = self.list.open_library(songs, &at, seed);

    self.list = list;
    let Ok(()) = waiting.mark("listed").run(services.timing());
    let Ok(()) = waiting.counted("songs", many);
    let Ok(()) = waiting.done_if_felt().run(services.timing());

    self.started(services)
  }
}

fn selected_songs(
  mut songs: Vec<PathBuf>,
  at: &Path,
  services: &mut impl PlayerServices,
) -> Result<Vec<PathBuf>, Never> {
  match crate::selection::Selection::load().run(services.paths()) {
    Ok(selection) => songs.retain(|song| match song.as_path().cmp(at) {
      std::cmp::Ordering::Equal => true,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        selection.visibility(song) == Ok(crate::selection::Visibility::Included)
      }
    }),
    Err(fault) => {
      console_core_logging::warn!("could not read Music Library selections: {fault}")
    }
  }

  include_requested(&mut songs, at, services)?;

  Ok(songs)
}

fn include_requested(
  songs: &mut Vec<PathBuf>,
  at: &Path,
  services: &mut impl PlayerServices,
) -> Result<(), Never> {
  match RequestedTrack::from(songs.iter().any(|song| song.as_path() == at)) {
    RequestedTrack::InQueue => Ok(()),
    RequestedTrack::Absent => insert_requested(songs, at, services),
  }
}

fn insert_requested(
  songs: &mut Vec<PathBuf>,
  at: &Path,
  services: &mut impl PlayerServices,
) -> Result<(), Never> {
  match library::queueable(at).run(services.files()) {
    Ok(library::Playable::Yes) => {
      songs.insert(0, at.to_path_buf());
      Ok(())
    }
    Ok(library::Playable::No) | Err(_) => Ok(()),
  }
}

impl PlayerState {
  fn started(&mut self, services: &mut impl PlayerServices) -> Result<(), Never> {
    let Ok(song) = self.list.song();

    let song_3 = match song {
      Some(song_2) => song_2.to_path_buf(),
      None => return Ok(()),
    };

    let wait = Waiting::here(Wait {
      who: "music-player",
      what: "song",
    });
    let Ok(mut waiting) = wait.run(services.timing());
    let Ok(()) = self.describing(&song_3, &mut waiting, services);
    let Ok(()) = waiting.done_if_felt().run(services.timing());

    let Ok(gain) = self.gain();

    self
      .sounding
      .play_album_track(&song_3, crate::Seconds(0.0), gain)
      .run(services.playback())
  }

  fn gain(&self) -> Result<Option<crate::loudness::AlbumGain>, Never> {
    let Ok(order) = self.list.ordering();

    Ok(match order {
      Order::Any => None,
      Order::AsListed => self.album,
    })
  }

  fn describing(
    &mut self,
    song: &Path,
    waiting: &mut Waiting,
    services: &mut impl PlayerServices,
  ) -> Result<(), Never> {
    self.turn = self.turn.within_limits_add(1);

    let Ok(Described { said, art }) = described(song, self.turn).run(services.paths());
    let Ok(()) = waiting.mark("described").run(services.timing());
    let Ok(title) = title_or_filename(song, &said.title);

    self.playing = Song {
      title,
      artist: said.artist,
      album: said.album,
      art,
      length: said.length,
    };

    Ok(())
  }

  fn moved(&mut self, moved: Moved, services: &mut impl PlayerServices) -> Result<(), Never> {
    match moved {
      Moved::Yes => self.started(services),
      Moved::No => self
        .sounding
        .wanting(Wanted::Stopped)
        .run(services.playback()),
    }
  }

  fn play_pause(&mut self, services: &mut impl PlayerServices) -> Result<(), Never> {
    let Ok(wanted) = self.sounding.desired();

    match wanted {
      Wanted::Playing => self
        .sounding
        .wanting(Wanted::Paused)
        .run(services.playback()),
      Wanted::Paused => self
        .sounding
        .wanting(Wanted::Playing)
        .run(services.playback()),
      Wanted::Stopped => self.started(services),
    }
  }

  pub fn status(&self) -> Result<Status, Never> {
    let Ok(wanted) = self.sounding.desired();

    Ok(match wanted {
      Wanted::Playing => Status::Playing,
      Wanted::Paused => Status::Paused,
      Wanted::Stopped => Status::Stopped,
    })
  }
}

fn title_or_filename(song: &Path, title: &str) -> Result<String, Never> {
  match title.len() {
    1.. => Ok(title.to_string()),
    0 => filename_title(song),
  }
}

fn filename_title(song: &Path) -> Result<String, Never> {
  match song.file_stem() {
    Some(stem) => stem_title(stem),
    None => Ok(String::new()),
  }
}

fn stem_title(stem: &std::ffi::OsStr) -> Result<String, Never> {
  match stem.to_str() {
    Some(text) => Ok(text.to_string()),
    None => console_operating_system_file_uniform_resource_locators::escaped(Path::new(stem)),
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Described {
  pub said: tags::Playing,
  pub art: Option<PathBuf>,
}

#[must_use = "this effect does nothing until it is run"]
pub fn described<Places: Locations, Files: FileSystem + Writer>(
  song: &Path,
  turn: u64,
) -> impl Effect<Described, Never, (Places, Files)> {
  move |services: &mut (Places, Files)| {
    let Ok(said) = tags::playing(song).run(&mut services.1);
    let Ok(art) = art::of(song, turn).run(services);

    Ok(Described { said, art })
  }
}

fn reply_value(said: &Reply) -> Result<Value, Never> {
  match said {
    Reply::Track(path) => track_value(path),
    Reply::Word(word) => word_value(word),
    Reply::Strings(words) => strings_value(words),
    Reply::Long(long) => long_value(*long),
  }
}

fn track_value(path: &str) -> Result<Value, Never> {
  let value = Value::variant("o", Value::Path(path.to_string()))?;

  Ok(value)
}

fn word_value(word: &str) -> Result<Value, Never> {
  let value = Value::variant("s", Value::Word(word.to_string()))?;

  Ok(value)
}

fn long_value(long: i64) -> Result<Value, Never> {
  let value = Value::variant("x", Value::Signed64(long))?;

  Ok(value)
}

fn strings_value(words: &[String]) -> Result<Value, Never> {
  let listed = words.iter().map(|word| Value::Word(word.clone())).collect();
  let value = Value::variant("as", Value::List(listed))?;

  Ok(value)
}

fn words(said: &[&str]) -> Result<Value, Never> {
  Ok(Value::List(
    said
      .iter()
      .map(|word| Value::Word((*word).to_string()))
      .collect(),
  ))
}

fn metadata(held: &PlayerState) -> Result<Value, Never> {
  let Ok(said) = answers::metadata(&held.playing);
  let mut listed: Vec<Value> = Vec::new();

  for (name, value) in said {
    let Ok(value_2) = reply_value(&value);

    listed.push(Value::Group(vec![Value::Word(name), value_2]));
  }

  Ok(Value::List(listed))
}

fn root_says(name: &str) -> Result<Option<Value>, Never> {
  match name {
    "Identity" => Ok(Some(Value::Word(answers::IDENTITY.to_string()))),
    "SupportedUriSchemes" => {
      let Ok(said) = words(&["file"]);

      Ok(Some(said))
    }
    "SupportedMimeTypes" => {
      let Ok(said) = words(&[]);

      Ok(Some(said))
    }
    "CanQuit" | "CanRaise" | "HasTrackList" => root_truth(name),
    _unknown_to_this_player => Ok(None),
  }
}

fn root_truth(name: &str) -> Result<Option<Value>, Never> {
  Ok(match name {
    "CanQuit" => Some(Value::Truth(Truth::Yes)),
    "CanRaise" | "HasTrackList" => Some(Value::Truth(Truth::No)),
    _ => None,
  })
}

fn player_says(held: &PlayerState, name: &str) -> Result<Option<Value>, Never> {
  match name {
    "PlaybackStatus" => playback_status(held),
    "LoopStatus" => loop_status(held),
    "Shuffle" => shuffle_status(held),
    "Metadata" | "Position" | "Rate" | "MinimumRate" | "MaximumRate" | "Volume" | "CanGoNext"
    | "CanGoPrevious" | "CanPlay" | "CanPause" | "CanSeek" | "CanControl" => {
      player_says_rest(held, name)
    }
    _unknown_to_this_player => Ok(None),
  }
}

fn playback_status(held: &PlayerState) -> Result<Option<Value>, Never> {
  let Ok(status) = held.status();
  let Ok(said) = status.said();

  Ok(Some(Value::Word(said.to_string())))
}

fn loop_status(held: &PlayerState) -> Result<Option<Value>, Never> {
  let Ok(over) = held.list.repeating();
  let Ok(said) = answers::over_said(over);

  Ok(Some(Value::Word(said.to_string())))
}

fn shuffle_status(held: &PlayerState) -> Result<Option<Value>, Never> {
  let Ok(order) = held.list.ordering();

  Ok(Some(Value::Truth(match order {
    Order::Any => Truth::Yes,
    Order::AsListed => Truth::No,
  })))
}

fn player_says_rest(held: &PlayerState, name: &str) -> Result<Option<Value>, Never> {
  match name {
    "Metadata" => {
      let Ok(said) = metadata(held);

      Ok(Some(said))
    }
    "Position" => {
      let Ok(at) = held.sounding.position();
      let Ok(micros) = answers::micros(crate::Seconds(at));

      Ok(Some(Value::Signed64(micros)))
    }
    "Rate" | "MinimumRate" | "MaximumRate" | "Volume" => Ok(Some(Value::Fraction(1.0))),
    "CanGoNext" | "CanGoPrevious" | "CanPlay" | "CanPause" | "CanSeek" | "CanControl" => {
      Ok(Some(Value::Truth(Truth::Yes)))
    }
    "PlaybackStatus" | "LoopStatus" | "Shuffle" | _ => Ok(None),
  }
}

struct Property<'a> {
  on: &'a str,
  name: &'a str,
}

fn says(held: &PlayerState, asked: &Property<'_>) -> Result<Option<Value>, Never> {
  let Property { on, name } = *asked;
  let known = match on {
    answers::ROOT => ROOT_SAYS.iter().find(|(said, _)| *said == name),
    answers::PLAYER => PLAYER_SAYS.iter().find(|(said, _)| *said == name),
    _nothing_here_answers_for_that => None,
  };

  let shape = match known {
    Some((_, shape)) => *shape,
    None => return Ok(None),
  };
  let Ok(value) = said_on(held, asked);

  shaped_value(shape, value)
}

fn said_on(held: &PlayerState, asked: &Property<'_>) -> Result<Option<Value>, Never> {
  let Property { on, name } = *asked;

  match on {
    answers::ROOT => root_says(name),
    answers::PLAYER => player_says(held, name),
    _nothing_here_answers_for_that => Ok(None),
  }
}

fn shaped_value(shape: &str, value: Option<Value>) -> Result<Option<Value>, Never> {
  Ok(match value {
    Some(value_2) => {
      let Ok(held_2) = Value::variant(shape, value_2);

      Some(held_2)
    }
    None => None,
  })
}

fn says_all(held: &PlayerState, on: &str) -> Result<Value, Never> {
  let every: &[(&str, &str)] = match on {
    answers::ROOT => &ROOT_SAYS,
    answers::PLAYER => &PLAYER_SAYS,
    _nothing_here_answers_for_that => &[],
  };

  let mut listed: Vec<Value> = Vec::new();

  for (name, _) in every {
    let Ok(()) = push_said(held, Property { on, name }, &mut listed);
  }

  Ok(Value::List(listed))
}

fn push_said(
  held: &PlayerState,
  property: Property<'_>,
  listed: &mut Vec<Value>,
) -> Result<(), Never> {
  let said = says(held, &property)?;
  let name = property.name;

  match said {
    Some(said_2) => listed.push(Value::Group(vec![Value::Word((*name).to_string()), said_2])),
    None => {}
  }

  Ok(())
}

fn player_told(
  held: &mut PlayerState,
  name: &str,
  value: &Value,
  services: &mut impl PlayerServices,
) -> Result<(), Never> {
  match name {
    "LoopStatus" => {
      let Ok(said) = value.text();

      let said_3 = match said {
        Some(said_2) => said_2.to_string(),
        None => String::new(),
      };

      let Ok(over) = answers::over_read(&said_3);

      let Ok(()) = held.list.repeat(over);
      held.remember(services)
    }
    "Shuffle" => {
      let Ok(order) = shuffling(value);
      let Ok(seed) = seed(services.randomness());

      let Ok(()) = held.list.shuffling(order, seed);
      held.remember(services)
    }
    _nothing_else_here_can_be_set => Ok(()),
  }
}

fn shuffling(value: &Value) -> Result<Order, Never> {
  let Ok(wrapped) = Value::variant("b", Value::Truth(Truth::Yes));
  let asked = [wrapped, Value::Truth(Truth::Yes)].contains(value);

  Ok(Order::from(asked))
}

fn seed(randomness: &mut impl Randomness<Error: std::fmt::Display>) -> Result<u64, Never> {
  let mut bytes = [0; size_of::<u64>()];

  Ok(match randomness.fill(&mut bytes) {
    Ok(()) => u64::from_le_bytes(bytes),
    Err(fault) => {
      console_core_logging::warn!("could not read a music player seed: {fault}");
      1
    }
  })
}

fn doing(
  held: &mut PlayerState,
  method: &str,
  values: &[Value],
  services: &mut impl PlayerServices,
) -> Result<(), Never> {
  match method {
    "Next" | "Previous" | "PlayPause" | "Pause" | "Stop" | "Play" => {
      transport(held, method, services)
    }
    "OpenAlbum" | "OpenTracks" | "OpenUri" | "SetPosition" | "Seek" => {
      opening(held, method, values, services)
    }
    _nothing_else_is_offered => Ok(()),
  }
}

fn transport(
  held: &mut PlayerState,
  method: &str,
  services: &mut impl PlayerServices,
) -> Result<(), Never> {
  match method {
    "Next" => {
      let Ok(moved) = held.list.onward();

      held.moved(moved, services)
    }
    "Previous" => {
      let Ok(moved) = held.list.back();

      held.moved(moved, services)
    }
    "PlayPause" => held.play_pause(services),
    "Pause" | "Stop" | "Play" => wanting_play(held, method, services),
    _ => Ok(()),
  }
}

fn wanting_play(
  held: &mut PlayerState,
  method: &str,
  services: &mut impl PlayerServices,
) -> Result<(), Never> {
  match method {
    "Pause" => held
      .sounding
      .wanting(Wanted::Paused)
      .run(services.playback()),
    "Stop" => held
      .sounding
      .wanting(Wanted::Stopped)
      .run(services.playback()),
    "Play" => play_from(held, services),
    "Next" | "Previous" | "PlayPause" | _ => Ok(()),
  }
}

fn play_from(held: &mut PlayerState, services: &mut impl PlayerServices) -> Result<(), Never> {
  let Ok(wanted) = held.sounding.desired();

  match wanted {
    Wanted::Paused => held
      .sounding
      .wanting(Wanted::Playing)
      .run(services.playback()),
    Wanted::Playing => Ok(()),
    Wanted::Stopped => held.started(services),
  }
}

fn opening(
  held: &mut PlayerState,
  method: &str,
  values: &[Value],
  services: &mut impl PlayerServices,
) -> Result<(), Never> {
  match method {
    "OpenAlbum" => {
      let Ok(argument) = word(values, 0);

      held.opened_sequence(&argument, Context::Album, services)
    }
    "OpenTracks" => {
      let Ok(argument) = word(values, 0);

      held.opened_sequence(&argument, Context::OrderedTracks, services)
    }
    "OpenUri" => {
      let Ok(at) = word(values, 0);
      let Ok(at_2) = local(&at);

      held.opened(&at_2, services)
    }
    "SetPosition" | "Seek" => seek_to(held, method, values, services),
    _ => Ok(()),
  }
}

fn seek_to(
  held: &mut PlayerState,
  method: &str,
  values: &[Value],
  services: &mut impl PlayerServices,
) -> Result<(), Never> {
  match method {
    "SetPosition" => {
      let Ok(micros) = long(values, 1);
      let Ok(seconds) = answers::seconds(micros);

      held.sounding.seek(seconds).run(services.playback())
    }
    "Seek" => {
      let Ok(micros) = long(values, 0);
      let Ok(by) = answers::seconds(micros);
      let Ok(at) = held.sounding.position();

      held.sounding.seek(at + by.0).run(services.playback())
    }
    "OpenAlbum" | "OpenTracks" | "OpenUri" | _ => Ok(()),
  }
}

fn word(values: &[Value], at: u32) -> Result<String, Never> {
  let Ok(at_2) = index(at);
  let held = match values.get(at_2) {
    Some(value) => {
      let Ok(text) = value.text();

      text.map(str::to_string)
    }
    None => None,
  };

  Ok(match held {
    Some(said) => said,
    None => String::new(),
  })
}

fn long(values: &[Value], at: u32) -> Result<i64, Never> {
  let Ok(at_2) = index(at);
  let held = match values.get(at_2) {
    Some(value) => {
      let Ok(counted) = value.counted();

      counted
    }
    None => None,
  };

  Ok(match held {
    Some(number) => number,
    None => NO_NUMBER_THERE,
  })
}

const NO_NUMBER_THERE: i64 = 0;

fn local(said: &str) -> Result<PathBuf, Never> {
  let Ok(read) = console_operating_system_file_uniform_resource_locators::path(said);

  Ok(match read {
    Some(path) => path,
    None => PathBuf::from(said),
  })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Modified {
  Yes,
  #[default]
  No,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Turn {
  pub say: Option<Message>,
  pub changed: Modified,
}

fn queue_reply(held: &PlayerState, message: &Message) -> Result<Turn, Never> {
  let Ok(upcoming) = held.list.upcoming();
  let tracks = upcoming
    .map(|(position, path)| {
      let Ok(uri) = queue::uri(path);

      Value::Group(vec![Value::Unsigned32(position), uri])
    })
    .collect();
  let Ok(reply) = message.answering();
  let Ok(answer) = reply.carrying(
    "ta(us)",
    vec![Value::Unsigned64(held.queue_revision), Value::List(tracks)],
  );

  Ok(Turn {
    say: Some(answer),
    changed: Modified::No,
  })
}

fn queue_request(
  held: &PlayerState,
  method: &str,
  values: &[Value],
  files: &mut (impl FileSystem + Reader),
) -> Result<Option<queue::Request>, Never> {
  match (method, values) {
    (queue::ENQUEUE, [uri, Value::Truth(next)]) => enqueue_request(uri, *next, files),
    (queue::JUMP | queue::REMOVE, [Value::Unsigned64(revision), Value::Unsigned32(position)]) => {
      jump_or_remove(held, method, *revision, *position)
    }
    _unknown => Ok(None),
  }
}

fn enqueue_request(
  uri: &Value,
  next: Truth,
  files: &mut (impl FileSystem + Reader),
) -> Result<Option<queue::Request>, Never> {
  let Ok(path) = queue::path(uri);
  let Ok(placement) = enqueue_placement(next);

  match path {
    Some(location) => enqueue_if_playable(location, placement, files),
    None => Ok(None),
  }
}

fn enqueue_placement(next: Truth) -> Result<queue::Placement, Never> {
  Ok(match next {
    Truth::Yes => queue::Placement::Next,
    Truth::No => queue::Placement::Last,
  })
}

fn enqueue_if_playable(
  location: PathBuf,
  placement: queue::Placement,
  files: &mut (impl FileSystem + Reader),
) -> Result<Option<queue::Request>, Never> {
  let Ok(available) = library::queueable(&location).run(files);

  Ok(match available {
    library::Playable::Yes => Some(queue::Request::Insert {
      path: location,
      placement,
    }),
    library::Playable::No => None,
  })
}

fn jump_or_remove(
  held: &PlayerState,
  method: &str,
  revision: u64,
  position: u32,
) -> Result<Option<queue::Request>, Never> {
  Ok((revision == held.queue_revision).then_some(match method {
    queue::JUMP => queue::Request::Jump(position),
    _remove => queue::Request::Remove(position),
  }))
}

fn queue_edit(
  held: &mut PlayerState,
  message: &Message,
  method: &str,
  services: &mut impl PlayerServices,
) -> Result<Turn, Never> {
  let Ok(request) = queue_request(held, method, &message.values, services.files());

  Ok(match request {
    Some(edit) => {
      let Ok(()) = held.edit_queue(edit, services);
      let Ok(answer) = message.answering();

      Turn {
        say: Some(answer),
        changed: Modified::Yes,
      }
    }
    None => {
      let Ok(complaint) = message.complaining(
        ValidationError::InvalidArgs,
        "the track or queue entry is no longer available",
      );

      Turn {
        say: Some(complaint),
        changed: Modified::No,
      }
    }
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn handle_message<'turn, Dependency: PlayerServices>(
  held: &'turn mut PlayerState,
  message: &'turn Message,
) -> impl Effect<Turn, Never, Dependency> {
  move |services: &mut Dependency| answer(held, message, services)
}

fn answer(
  held: &mut PlayerState,
  message: &Message,
  services: &mut impl PlayerServices,
) -> Result<Turn, Never> {
  let (on, member) = match (message.interface.as_deref(), message.member.as_deref()) {
    (Some(on), Some(member)) => (on, member),
    (None, Some(member)) => (LOOKING, member),
    (Some(_), None) | (None, None) => {
      let Ok(complaint) =
        message.complaining(ValidationError::UnknownMethod, "a call names a member");

      return Ok(Turn {
        say: Some(complaint),
        changed: Modified::No,
      });
    }
  };

  let method = Method {
    interface: on,
    member,
  };
  dispatch_call(held, message, method, services)
}

struct Method<'a> {
  interface: &'a str,
  member: &'a str,
}

fn dispatch_call(
  held: &mut PlayerState,
  message: &Message,
  method: Method<'_>,
  services: &mut impl PlayerServices,
) -> Result<Turn, Never> {
  match (method.interface, method.member) {
    (queue::INTERFACE, member) => queue_member(held, message, member, services),
    (SESSION, "Checkpoint") => checkpoint_reply(held, message, services),
    (CHANGED, member) => properties_member(held, message, member, services),
    (answers::PLAYER, member) => player_call(held, message, member, services),
    _ => service_reply(message, method),
  }
}

fn service_reply(message: &Message, method: Method<'_>) -> Result<Turn, Never> {
  match (method.interface, method.member) {
    (LOOKING, "Introspect") => introspect_reply(message),
    (PEER, "Ping") | (answers::ROOT, "Raise" | "Quit") => empty_answer(message),
    _ => unknown_method(message),
  }
}

fn queue_member(
  held: &mut PlayerState,
  message: &Message,
  member: &str,
  services: &mut impl PlayerServices,
) -> Result<Turn, Never> {
  match member {
    queue::GET => queue_reply(held, message),
    queue::ENQUEUE | queue::JUMP | queue::REMOVE => queue_edit(held, message, member, services),
    _ => unknown_method(message),
  }
}

fn properties_member(
  held: &mut PlayerState,
  message: &Message,
  member: &str,
  services: &mut impl PlayerServices,
) -> Result<Turn, Never> {
  match member {
    "Get" => get_property(held, message),
    "GetAll" => get_all_properties(held, message),
    "Set" => set_property(held, message, services),
    _ => unknown_method(message),
  }
}

fn introspect_reply(message: &Message) -> Result<Turn, Never> {
  let Ok(answer) = message.answering();
  let Ok(value) = Value::word(XML);
  let Ok(answer_2) = answer.carrying("s", vec![value]);

  Ok(Turn {
    say: Some(answer_2),
    changed: Modified::No,
  })
}

fn checkpoint_reply(
  held: &mut PlayerState,
  message: &Message,
  services: &mut impl PlayerServices,
) -> Result<Turn, Never> {
  let Ok(()) = held.remember(services);

  empty_answer(message)
}

fn empty_answer(message: &Message) -> Result<Turn, Never> {
  let Ok(answer) = message.answering();

  Ok(Turn {
    say: Some(answer),
    changed: Modified::No,
  })
}

fn get_property(held: &PlayerState, message: &Message) -> Result<Turn, Never> {
  let Ok(interface) = word(&message.values, 0);
  let Ok(name) = word(&message.values, 1);
  let said = says(
    held,
    &Property {
      on: &interface,
      name: &name,
    },
  )?;

  Ok(match said {
    Some(said_2) => {
      let Ok(answer) = message.answering();
      let Ok(answer_3) = answer.carrying("v", vec![said_2]);

      Turn {
        say: Some(answer_3),
        changed: Modified::No,
      }
    }
    None => {
      let Ok(complaint) = message.complaining(
        ValidationError::InvalidArgs,
        "this player has no such property",
      );

      Turn {
        say: Some(complaint),
        changed: Modified::No,
      }
    }
  })
}

fn get_all_properties(held: &PlayerState, message: &Message) -> Result<Turn, Never> {
  let Ok(interface) = word(&message.values, 0);
  let said = says_all(held, &interface)?;
  let Ok(answer) = message.answering();
  let Ok(answer_4) = answer.carrying("a{sv}", vec![said]);

  Ok(Turn {
    say: Some(answer_4),
    changed: Modified::No,
  })
}

fn set_property(
  held: &mut PlayerState,
  message: &Message,
  services: &mut impl PlayerServices,
) -> Result<Turn, Never> {
  let Ok(name) = word(&message.values, 1);

  match message.values.get(2) {
    Some(value) => {
      let Ok(()) = player_told(held, &name, value, services);
    }
    None => {}
  }

  let Ok(answer) = message.answering();

  Ok(Turn {
    say: Some(answer),
    changed: Modified::Yes,
  })
}

fn player_call(
  held: &mut PlayerState,
  message: &Message,
  method: &str,
  services: &mut impl PlayerServices,
) -> Result<Turn, Never> {
  let Ok(()) = doing(held, method, &message.values, services);
  let Ok(()) = held.remember(services);
  let Ok(answer) = message.answering();

  Ok(Turn {
    say: Some(answer),
    changed: Modified::Yes,
  })
}

fn unknown_method(message: &Message) -> Result<Turn, Never> {
  let Ok(complaint) = message.complaining(
    ValidationError::UnknownMethod,
    "nothing here answers to that",
  );

  Ok(Turn {
    say: Some(complaint),
    changed: Modified::No,
  })
}

pub fn changing(held: &PlayerState) -> Result<Message, Never> {
  let Ok(signal) = Message::signal(&Signal {
    at: answers::OBJECT,
    on: CHANGED,
    name: "PropertiesChanged",
  });
  let mut listed: Vec<Value> = Vec::new();

  for name in ["PlaybackStatus", "Metadata"] {
    let said = says(
      held,
      &Property {
        on: answers::PLAYER,
        name,
      },
    )?;

    match said {
      Some(said_2) => listed.push(Value::Group(vec![Value::Word(name.to_string()), said_2])),
      None => {}
    }
  }

  signal.carrying(
    "sa{sv}as",
    vec![
      Value::Word(answers::PLAYER.to_string()),
      Value::List(listed),
      Value::List(Vec::new()),
    ],
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn changed<'bus>(held: &PlayerState) -> impl Effect<(), Never, &'bus Sender> {
  let Ok(signal) = changing(held);

  publish(signal)
}

#[must_use = "this effect does nothing until it is run"]
pub fn moved<'bus>() -> impl Effect<(), Never, &'bus Sender> {
  let Ok(signal) = Message::signal(&Signal {
    at: answers::OBJECT,
    on: answers::APPLICATION,
    name: answers::POSITION_CHANGED,
  });

  publish(signal)
}

#[must_use = "this effect does nothing until it is run"]
fn publish<'bus>(signal: Message) -> impl Effect<(), Never, &'bus Sender> {
  move |saying: &mut &'bus Sender| {
    match Sender::say(&signal).run(saying) {
      Ok(_serial) => {}
      Err(fault) => {
        let Ok(()) = said_nothing(fault);
      }
    }

    Ok(())
  }
}

fn said_nothing(fault: ConnectionError) -> Result<(), Never> {
  console_core_logging::warn!("saying what changed: {fault}");

  Ok(())
}

enum RestorableSong {
  RegularFile,
  Other,
}

impl From<bool> for RestorableSong {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::RegularFile,
      false => Self::Other,
    }
  }
}

enum RequestedTrack {
  InQueue,
  Absent,
}

impl From<bool> for RequestedTrack {
  fn from(listed: bool) -> Self {
    match listed {
      true => Self::InQueue,
      false => Self::Absent,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::bookmark::BookmarkStorage;
  use crate::sounding::LocalPlayback;
  use console_bus_freedesktop::messages::Whom;
  use console_operating_system_atomic_writes::{LocalFiles, Stored};
  use console_program_response_times::LocalTiming;
  use std::ffi::{OsStr, OsString};
  use std::io;
  use std::os::unix::ffi::OsStrExt;

  #[test]
  fn an_untitled_song_escapes_its_filename_when_the_bus_cannot_spell_it() {
    let song = Path::new(OsStr::from_bytes(b"/music/old\xff.opus"));

    assert_eq!(title_or_filename(song, ""), Ok("old%FF".to_string()));
    assert_eq!(
      title_or_filename(song, "A title"),
      Ok("A title".to_string())
    );
  }

  #[test]
  fn checkpoint_changes_the_queue_revision_only_when_its_effect_runs() {
    let mut services = TestPlayer {
      paths: (NoState, LocalFiles),
      timing: LocalTiming,
      playback: LocalPlayback::default(),
      randomness: FixedSeed,
    };
    let Ok(sounding) = Sounding::new(|_| Ok(())).run(&mut services.playback);
    let Ok(mut player) = PlayerState::new(sounding, None).run(&mut services);
    let Ok(checkpoint) = Message::call(&Whom {
      to: answers::NAME,
      at: answers::OBJECT,
      on: SESSION,
      calling: "Checkpoint",
    });
    let revision = FixedSeed::SEED.rotate_left(32);
    assert_eq!(player.queue_revision, revision);

    drop(handle_message::<TestPlayer>(&mut player, &checkpoint));
    assert_eq!(player.queue_revision, revision);
    let Ok(pending) = player.list.pending_checkpoint();
    assert!(pending.is_some());

    let Ok(turn) = handle_message(&mut player, &checkpoint).run(&mut services);
    let Ok(reply) = checkpoint.answering();
    assert_eq!(turn.say, Some(reply));
    assert_eq!(turn.changed, Modified::No);
    assert_eq!(player.queue_revision, revision.wrapping_add(1));
    let Ok(retry) = player.list.pending_checkpoint();
    assert!(retry.is_some());
    let Ok(result) = player.checkpoint().run(&mut services);
    assert_eq!(result, Outcome::AtRisk);
    assert_eq!(player.queue_revision, revision.wrapping_add(1));
    let Ok(still_pending) = player.list.pending_checkpoint();
    assert!(still_pending.is_some());
  }

  #[test]
  fn an_unwritten_playhead_is_at_risk_even_when_the_queue_was_saved() {
    let mut services = TestPlayer {
      paths: (NoState, LocalFiles),
      timing: LocalTiming,
      playback: LocalPlayback::default(),
      randomness: FixedSeed,
    };
    let Ok(sounding) = Sounding::new(|_| Ok(())).run(&mut services.playback);
    let Ok(mut player) = PlayerState::new(sounding, None).run(&mut services);
    let Ok(()) = player.list.recorded(QueueSaved::Yes);
    let Ok(idle) = player.checkpoint().run(&mut services);
    assert_eq!(idle, Outcome::Current);
    let Ok(list) = Playlist::of(vec![PathBuf::from("/music/track.opus")]);
    player.list = list;
    let Ok(()) = player.list.recorded(QueueSaved::Yes);
    let Ok(missing) = player.checkpoint().run(&mut services);
    assert_eq!(missing, Outcome::AtRisk);
    assert_eq!(player.list.pending_checkpoint(), Ok(None));
  }

  struct NoState;

  impl Locations for NoState {
    fn variable(&mut self, _name: &str) -> Result<Option<OsString>, Never> {
      Ok(None)
    }

    fn variable_text(&mut self, _name: &str) -> Result<Option<String>, Never> {
      Ok(None)
    }

    fn user_id(&mut self) -> Result<u32, Never> {
      Ok(1000)
    }

    fn user_directories(&mut self, _path: &Path) -> Result<Stored, Never> {
      Ok(Stored::Absent)
    }
  }

  struct FixedSeed;

  impl FixedSeed {
    const SEED: u64 = 512;
  }

  impl Randomness for FixedSeed {
    type Error = std::io::Error;

    fn fill(&mut self, bytes: &mut [u8]) -> io::Result<()> {
      match <&mut [u8; size_of::<u64>()]>::try_from(bytes) {
        Ok(seed) => {
          *seed = Self::SEED.to_le_bytes();

          Ok(())
        }
        Err(fault) => Err(io::Error::other(fault)),
      }
    }
  }

  struct TestPlayer {
    paths: (NoState, LocalFiles),
    timing: LocalTiming,
    playback: LocalPlayback,
    randomness: FixedSeed,
  }

  impl BookmarkStorage for TestPlayer {
    type Places = NoState;
    type Files = LocalFiles;

    fn places(&mut self) -> &mut Self::Places {
      &mut self.paths.0
    }

    fn files(&mut self) -> &mut Self::Files {
      &mut self.paths.1
    }
  }

  impl PlayerServices for TestPlayer {
    type Timing = LocalTiming;
    type Playback = LocalPlayback;
    type Entropy = FixedSeed;

    fn paths(&mut self) -> &mut (Self::Places, Self::Files) {
      &mut self.paths
    }

    fn timing(&mut self) -> &mut Self::Timing {
      &mut self.timing
    }

    fn playback(&mut self) -> &mut Self::Playback {
      &mut self.playback
    }

    fn randomness(&mut self) -> &mut Self::Entropy {
      &mut self.randomness
    }

    fn absolute(&mut self, path: &Path) -> io::Result<PathBuf> {
      Ok(path.to_path_buf())
    }

    fn songs_under(&mut self, _folder: &Path) -> Result<Vec<PathBuf>, Never> {
      Ok(Vec::new())
    }

    fn album_gain(
      &mut self,
      _tracks: &[PathBuf],
    ) -> Result<Option<crate::loudness::AlbumGain>, Never> {
      Ok(None)
    }
  }
}
