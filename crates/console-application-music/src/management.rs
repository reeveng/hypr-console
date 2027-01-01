//! Navigation and requests for catalogue work. Jobs carry the identity of their completion.

use console_core_arithmetic::WithinLimitsAdd;
use std::collections::BTreeMap;
use std::path::PathBuf;

use console_core_never::Never;
use console_core_state_machine::single_flight;
use console_music_library::selection::Visibility;
use console_panel_user_interface::page::PagePosition;
use console_program_contract::ExitStatus;

use crate::albums::Key;
use crate::review::FoundTrack;
use crate::suggestions::Search;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Management {
  pub album: Option<Key>,
  pub artist: Option<String>,
  pub scan: Status,
  pub cover: Status,
  pub saving: Status,
  pub metadata: MetadataView,
  metadata_position: Option<PagePosition>,
  detail_positions: BTreeMap<(MetadataDetail, String), PagePosition>,
  searches: BTreeMap<String, SearchJob>,
  turn: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum MetadataView {
  #[default]
  Recordings,
  Recording(FoundTrack),
  MusicBrainz(FoundTrack),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum MetadataDetail {
  Recording,
  MusicBrainz,
}

impl MetadataView {
  fn detail(&self) -> Result<Option<(MetadataDetail, String)>, Never> {
    Ok(match self {
      Self::Recordings => None,
      Self::Recording(file) => Some((MetadataDetail::Recording, file.path.clone())),
      Self::MusicBrainz(file) => Some((MetadataDetail::MusicBrainz, file.path.clone())),
    })
  }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum SearchJob {
  Pending { id: u64, file: FoundTrack },
  Failed(FoundTrack),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lookup {
  Ready,
  Pending,
  Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cached {
  Yes,
  No,
}

impl From<bool> for Cached {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

enum Completion {
  Applied,
  Stale,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum Status {
  #[default]
  Idle,
  Pending(u64),
  Finished(ExitStatus),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Task {
  Scan,
  Cover,
  Selection,
  Search,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AlbumStart {
  pub album: Key,
  pub track: Option<PathBuf>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArtistStart {
  pub artist: String,
  pub track: Option<PathBuf>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Request {
  Browse(Option<Key>),
  BrowseArtist(Option<String>),
  Opened,
  Refresh,
  Cover(crate::album_art::Lookup),
  PlayAlbum(AlbumStart),
  PlayArtist(ArtistStart),
  OpenMetadata(FoundTrack),
  OpenMusicBrainz {
    query: Search,
    cached: Cached,
  },
  MetadataBack,
  ViewedMetadata(PagePosition),
  SearchSong(Search),
  ConfirmSong(crate::suggestions::Proposal),
  Select(Vec<(PathBuf, Visibility)>),
  Finished {
    id: u64,
    job: Task,
    status: ExitStatus,
  },
}

enum Requests {
  Browsing(Browsing),
  Catalogue(Catalogue),
  Playback(Playback),
  Metadata(Metadata),
  Jobs(Jobs),
}

enum Browsing {
  Browse(Option<Key>),
  BrowseArtist(Option<String>),
}

enum Catalogue {
  Opened,
  Refresh,
  Cover(crate::album_art::Lookup),
}

enum Playback {
  PlayAlbum(AlbumStart),
  PlayArtist(ArtistStart),
}

enum Metadata {
  OpenMetadata(FoundTrack),
  OpenMusicBrainz { query: Search, cached: Cached },
  MetadataBack,
  ViewedMetadata(PagePosition),
  SearchSong(Search),
}

enum Jobs {
  ConfirmSong(crate::suggestions::Proposal),
  Select(Vec<(PathBuf, Visibility)>),
  Finished {
    id: u64,
    job: Task,
    status: ExitStatus,
  },
}

impl From<Request> for Requests {
  fn from(message: Request) -> Self {
    match message {
      Request::Browse(album) => Self::Browsing(Browsing::Browse(album)),
      Request::BrowseArtist(artist) => Self::Browsing(Browsing::BrowseArtist(artist)),
      Request::Opened => Self::Catalogue(Catalogue::Opened),
      Request::Refresh => Self::Catalogue(Catalogue::Refresh),
      Request::Cover(album) => Self::Catalogue(Catalogue::Cover(album)),
      Request::PlayAlbum(start) => Self::Playback(Playback::PlayAlbum(start)),
      Request::PlayArtist(start) => Self::Playback(Playback::PlayArtist(start)),
      Request::OpenMetadata(file) => Self::Metadata(Metadata::OpenMetadata(file)),
      Request::OpenMusicBrainz { query, cached } => {
        Self::Metadata(Metadata::OpenMusicBrainz { query, cached })
      }
      Request::MetadataBack => Self::Metadata(Metadata::MetadataBack),
      Request::ViewedMetadata(position) => Self::Metadata(Metadata::ViewedMetadata(position)),
      Request::SearchSong(query) => Self::Metadata(Metadata::SearchSong(query)),
      Request::ConfirmSong(choice) => Self::Jobs(Jobs::ConfirmSong(choice)),
      Request::Select(changes) => Self::Jobs(Jobs::Select(changes)),
      Request::Finished { id, job, status } => Self::Jobs(Jobs::Finished { id, job, status }),
    }
  }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Work {
  Refresh {
    id: u64,
  },
  Cover {
    id: u64,
    album: crate::album_art::Lookup,
  },
  Select {
    id: u64,
    changes: Vec<(PathBuf, Visibility)>,
  },
  PlayAlbum(AlbumStart),
  PlayArtist(ArtistStart),
  SearchSong {
    id: u64,
    query: Search,
  },
  ConfirmSong {
    id: u64,
    choice: crate::suggestions::Proposal,
  },
  Redraw,
  FocusFirst,
}

pub(crate) enum Driver<'a> {
  LibraryWork(LibraryWork<'a>),
  PlaySelection(PlaySelection<'a>),
  SongWork(SongWork<'a>),
  Presentation(Presentation),
}

pub(crate) enum LibraryWork<'a> {
  Refresh {
    id: &'a u64,
  },
  Cover {
    id: &'a u64,
    album: &'a crate::album_art::Lookup,
  },
  Select {
    id: &'a u64,
    changes: &'a Vec<(PathBuf, Visibility)>,
  },
}

pub(crate) enum PlaySelection<'a> {
  PlayAlbum(&'a AlbumStart),
  PlayArtist(&'a ArtistStart),
}

pub(crate) enum SongWork<'a> {
  SearchSong {
    id: &'a u64,
    query: &'a Search,
  },
  ConfirmSong {
    id: &'a u64,
    choice: &'a crate::suggestions::Proposal,
  },
}

pub(crate) enum Presentation {
  Redraw,
  FocusFirst,
}

impl<'a> From<&'a Work> for Driver<'a> {
  fn from(message: &'a Work) -> Self {
    match message {
      Work::Refresh { id } => Self::LibraryWork(LibraryWork::Refresh { id }),
      Work::Cover { id, album } => Self::LibraryWork(LibraryWork::Cover { id, album }),
      Work::Select { id, changes } => Self::LibraryWork(LibraryWork::Select { id, changes }),
      Work::PlayAlbum(start) => Self::PlaySelection(PlaySelection::PlayAlbum(start)),
      Work::PlayArtist(start) => Self::PlaySelection(PlaySelection::PlayArtist(start)),
      Work::SearchSong { id, query } => Self::SongWork(SongWork::SearchSong { id, query }),
      Work::ConfirmSong { id, choice } => Self::SongWork(SongWork::ConfirmSong { id, choice }),
      Work::Redraw => Self::Presentation(Presentation::Redraw),
      Work::FocusFirst => Self::Presentation(Presentation::FocusFirst),
    }
  }
}

impl Management {
  pub fn update(mut self, request: Request) -> Result<(Self, Vec<Work>), Never> {
    let Ok(work) = match Requests::from(request) {
      Requests::Browsing(page) => self.browse(page),
      Requests::Catalogue(catalogue) => self.catalogue(catalogue),
      Requests::Playback(playback) => playback.start(),
      Requests::Metadata(metadata) => self.metadata_request(metadata),
      Requests::Jobs(job) => self.job(job),
    };

    Ok((self, work))
  }

  fn browse(&mut self, page: Browsing) -> Result<Vec<Work>, Never> {
    match page {
      Browsing::Browse(album) => self.album = album,
      Browsing::BrowseArtist(artist) => self.artist = artist,
    }

    Ok(vec![Work::FocusFirst])
  }

  fn catalogue(&mut self, catalogue: Catalogue) -> Result<Vec<Work>, Never> {
    match catalogue {
      Catalogue::Opened => match self.scan {
        Status::Finished(_) => Ok(Vec::new()),
        Status::Idle | Status::Pending(_) => self
          .scan
          .submit(&mut self.turn, |id| vec![Work::Refresh { id }]),
      },
      Catalogue::Refresh => self.scan.submit(&mut self.turn, |id| {
        vec![Work::Refresh { id }, Work::Redraw]
      }),
      Catalogue::Cover(album) => self.cover.submit(&mut self.turn, |id| {
        vec![Work::Cover { id, album }, Work::Redraw]
      }),
    }
  }

  fn metadata_request(&mut self, request: Metadata) -> Result<Vec<Work>, Never> {
    match request {
      Metadata::OpenMetadata(file) => self.open_metadata(file),
      Metadata::OpenMusicBrainz { query, cached } => self.open_musicbrainz(query, cached),
      Metadata::MetadataBack => self.metadata_back(),
      Metadata::ViewedMetadata(position) => self.record_position(position),
      Metadata::SearchSong(query) => {
        let Ok(work) = self.search(query);

        Ok(work.into_iter().collect())
      }
    }
  }

  fn record_position(&mut self, position: PagePosition) -> Result<Vec<Work>, Never> {
    let Ok(viewing) = self.metadata.detail();

    match viewing {
      None => self.metadata_position = Some(position),
      Some(detail) => {
        let _ = self.detail_positions.insert(detail, position);
      }
    }

    Ok(Vec::new())
  }

  fn job(&mut self, job: Jobs) -> Result<Vec<Work>, Never> {
    match job {
      Jobs::ConfirmSong(choice) => self
        .saving
        .submit(&mut self.turn, |id| vec![Work::ConfirmSong { id, choice }]),
      Jobs::Select(changes) => self
        .saving
        .submit(&mut self.turn, |id| vec![Work::Select { id, changes }]),
      Jobs::Finished {
        id,
        job: task,
        status,
      } => {
        let Ok(completion) = self.finish(task, id, status);

        Ok(match completion {
          Completion::Applied => vec![Work::Redraw],
          Completion::Stale => Vec::new(),
        })
      }
    }
  }

  fn finish(&mut self, task: Task, id: u64, status: ExitStatus) -> Result<Completion, Never> {
    match task {
      Task::Scan => self.scan.finished(id, status),
      Task::Cover => self.cover.finished(id, status),
      Task::Selection => self.saving.finished(id, status),
      Task::Search => self.search_finished(id, status),
    }
  }

  fn next_id(&mut self) -> Result<u64, Never> {
    self.turn = self.turn.within_limits_add(1);

    Ok(self.turn)
  }

  pub fn metadata_position(&self) -> Result<Option<PagePosition>, Never> {
    let Ok(viewing) = self.metadata.detail();

    Ok(match viewing {
      None => self.metadata_position.clone(),
      Some(detail) => self.detail_positions.get(&detail).cloned(),
    })
  }

  pub fn lookup(&self, target: &FoundTrack) -> Result<Lookup, Never> {
    let (file, lookup) = match self.searches.get(&target.path) {
      Some(SearchJob::Pending { file, .. }) => (file, Lookup::Pending),
      Some(SearchJob::Failed(file)) => (file, Lookup::Failed),
      None => return Ok(Lookup::Ready),
    };

    Ok(match RecordingMatch::from(file == target) {
      RecordingMatch::Same => lookup,
      RecordingMatch::Different => Lookup::Ready,
    })
  }

  fn open_metadata(&mut self, file: FoundTrack) -> Result<Vec<Work>, Never> {
    match self.metadata {
      MetadataView::Recordings => {
        let scroll = self
          .metadata_position
          .as_ref()
          .map_or(0, |position| position.scroll);
        self.metadata_position = Some(PagePosition {
          key: Some(file.path.clone()),
          scroll,
        });
        self.metadata = MetadataView::Recording(file);

        Ok(vec![Work::FocusFirst])
      }
      MetadataView::Recording(_) | MetadataView::MusicBrainz(_) => Ok(Vec::new()),
    }
  }

  fn open_musicbrainz(&mut self, query: Search, cached: Cached) -> Result<Vec<Work>, Never> {
    match &self.metadata {
      MetadataView::Recording(file) => match RecordingMatch::from(*file == query.file) {
        RecordingMatch::Same => self.metadata = MetadataView::MusicBrainz(query.file.clone()),
        RecordingMatch::Different => return Ok(Vec::new()),
      },
      MetadataView::Recordings | MetadataView::MusicBrainz(_) => return Ok(Vec::new()),
    }

    let Ok(work) = self.open_work(query, cached);

    Ok(work)
  }

  fn open_work(&mut self, query: Search, cached: Cached) -> Result<Vec<Work>, Never> {
    let mut work = vec![Work::FocusFirst];
    let Ok(lookup) = self.lookup(&query.file);

    match (cached, lookup) {
      (Cached::No, Lookup::Ready) => {
        let Ok(started) = self.search(query);
        work.extend(started);
      }
      (Cached::Yes, _) | (Cached::No, Lookup::Pending | Lookup::Failed) => {}
    }

    Ok(work)
  }

  fn metadata_back(&mut self) -> Result<Vec<Work>, Never> {
    self.metadata = match &self.metadata {
      MetadataView::Recordings => return Ok(Vec::new()),
      MetadataView::Recording(_) => MetadataView::Recordings,
      MetadataView::MusicBrainz(file) => MetadataView::Recording(file.clone()),
    };

    Ok(vec![Work::FocusFirst])
  }

  fn search(&mut self, query: Search) -> Result<Option<Work>, Never> {
    let Ok(lookup) = self.lookup(&query.file);

    match (&self.metadata, lookup) {
      (MetadataView::MusicBrainz(file), Lookup::Ready | Lookup::Failed) => {
        match RecordingMatch::from(*file == query.file) {
          RecordingMatch::Same => {}
          RecordingMatch::Different => return Ok(None),
        }
      }
      (_, Lookup::Pending) | (MetadataView::Recordings | MetadataView::Recording(_), _) => {
        return Ok(None);
      }
    }

    let Ok(id) = self.next_id();
    let _prior = self.searches.insert(
      query.file.path.clone(),
      SearchJob::Pending {
        id,
        file: query.file.clone(),
      },
    );

    Ok(Some(Work::SearchSong { id, query }))
  }

  fn search_finished(&mut self, id: u64, status: ExitStatus) -> Result<Completion, Never> {
    let Ok(finished) = self.search_finished_find_map(id);
    let file = match finished {
      Some(found) => found.clone(),
      None => return Ok(Completion::Stale),
    };

    match status {
      ExitStatus::Success => {
        let _prior = self.searches.remove(&file.path);
      }
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        let _prior = self
          .searches
          .insert(file.path.clone(), SearchJob::Failed(file));
      }
    }

    Ok(Completion::Applied)
  }

  fn search_finished_find_map(&mut self, id: u64) -> Result<Option<&FoundTrack>, Never> {
    Ok(self.searches.values().find_map(|search| match search {
      SearchJob::Pending { id: expected, file } => (*expected == id).then_some(file),
      SearchJob::Failed(_) => None,
    }))
  }
}

impl Playback {
  fn start(self) -> Result<Vec<Work>, Never> {
    Ok(vec![match self {
      Self::PlayAlbum(start) => Work::PlayAlbum(start),
      Self::PlayArtist(start) => Work::PlayArtist(start),
    }])
  }
}

impl Status {
  #[doc = "The UI retains the last exit status between jobs. Only pending work"]
  #[doc = "occupies the worker slot."]
  fn flight(&self) -> Result<single_flight::State<u64>, Never> {
    Ok(match self {
      Self::Pending(id) => single_flight::State::Running(*id),
      Self::Idle | Self::Finished(_) => single_flight::State::Idle,
    })
  }

  fn submit(
    &mut self,
    turn: &mut u64,
    start: impl FnOnce(u64) -> Vec<Work>,
  ) -> Result<Vec<Work>, Never> {
    let Ok(mut flight) = self.flight();
    let Ok(accepted) = flight.admit(turn.within_limits_add(1));

    Ok(match accepted {
      Some(id) => {
        *turn = id;
        *self = Self::Pending(id);
        start(id)
      }
      None => Vec::new(),
    })
  }

  fn finished(&mut self, id: u64, status: ExitStatus) -> Result<Completion, Never> {
    let Ok(mut flight) = self.flight();
    let Ok(completed) = flight.complete(id);

    let completion = completed.map_or(Completion::Stale, |_| Completion::Applied);

    match completion {
      Completion::Applied => *self = Self::Finished(status),
      Completion::Stale => {}
    }

    Ok(completion)
  }
}

enum RecordingMatch {
  Same,
  Different,
}

impl From<bool> for RecordingMatch {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Different,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn query(name: &str) -> Result<Search, Never> {
    let path = PathBuf::from(format!("/music/{name}.flac"));
    let Ok(mut song) = crate::looking::Song::of(&path);
    song.name = name.to_owned();

    crate::suggestions::query(&song)
  }

  #[test]
  fn jobs_for_distinct_recordings_can_finish_out_of_order() {
    let Ok(first) = query("First");
    let Ok(second) = query("Second");
    let Ok((first_recording, _focus)) =
      Management::default().update(Request::OpenMetadata(first.file.clone()));
    let Ok((first_search, first_work)) = first_recording.update(Request::OpenMusicBrainz {
      query: first.clone(),
      cached: Cached::No,
    });
    assert!(first_work.contains(&Work::SearchSong {
      id: 1,
      query: first.clone()
    }));
    let Ok((back_to_first, _focus)) = first_search.update(Request::MetadataBack);
    let Ok((overview, _focus)) = back_to_first.update(Request::MetadataBack);
    assert_eq!(overview.lookup(&first.file), Ok(Lookup::Pending));
    assert_eq!(overview.lookup(&second.file), Ok(Lookup::Ready));

    let Ok((second_recording, _focus)) =
      overview.update(Request::OpenMetadata(second.file.clone()));
    let Ok((both_searches, second_work)) = second_recording.update(Request::OpenMusicBrainz {
      query: second.clone(),
      cached: Cached::No,
    });
    assert!(second_work.contains(&Work::SearchSong {
      id: 2,
      query: second.clone()
    }));
    let Ok((already_pending, duplicate)) =
      both_searches.update(Request::SearchSong(second.clone()));
    assert!(duplicate.is_empty());

    let Ok((second_finished, _redraw)) = already_pending.update(Request::Finished {
      id: 2,
      job: Task::Search,
      status: ExitStatus::Failure(None),
    });
    let Ok((both_finished, _redraw)) = second_finished.update(Request::Finished {
      id: 1,
      job: Task::Search,
      status: ExitStatus::Success,
    });
    assert_eq!(
      both_finished.metadata,
      MetadataView::MusicBrainz(second.file.clone())
    );
    assert_eq!(both_finished.lookup(&first.file), Ok(Lookup::Ready));
    assert_eq!(both_finished.lookup(&second.file), Ok(Lookup::Failed));
  }

  #[test]
  fn backing_out_of_cached_results_restores_the_overview_position() {
    let Ok(song) = query("Example");
    let position = PagePosition {
      key: Some(song.file.path.clone()),
      scroll: 120,
    };
    let Ok((overview, _)) =
      Management::default().update(Request::ViewedMetadata(position.clone()));
    let Ok((recording, _)) = overview.update(Request::OpenMetadata(song.file.clone()));
    let detail_position = PagePosition {
      key: None,
      scroll: 42,
    };
    let Ok((positioned, _)) = recording.update(Request::ViewedMetadata(detail_position.clone()));
    let Ok((results, work)) = positioned.update(Request::OpenMusicBrainz {
      query: song,
      cached: Cached::Yes,
    });
    assert_eq!(work, [Work::FocusFirst]);
    let Ok((same_results, _)) = results.update(Request::ViewedMetadata(PagePosition {
      key: None,
      scroll: 0,
    }));
    let Ok((to_recording, _)) = same_results.update(Request::MetadataBack);
    assert_eq!(to_recording.metadata_position(), Ok(Some(detail_position)));
    let Ok((to_overview, _)) = to_recording.update(Request::MetadataBack);

    assert_eq!(to_overview.metadata_position(), Ok(Some(position)));
  }

  #[test]
  fn the_first_song_list_starts_one_scan_and_manual_refresh_can_retry() {
    let Ok((scanning, first)) = Management::default().update(Request::Opened);
    assert_eq!(first, [Work::Refresh { id: 1 }]);
    let Ok((still_scanning, opened_again)) = scanning.update(Request::Opened);
    assert!(opened_again.is_empty());
    let Ok((finished, _redraw)) = still_scanning.update(Request::Finished {
      id: 1,
      job: Task::Scan,
      status: ExitStatus::Failure(None),
    });
    let Ok((still_finished, reopened)) = finished.update(Request::Opened);
    assert!(reopened.is_empty());
    let Ok((_, retried)) = still_finished.update(Request::Refresh);
    assert!(retried.contains(&Work::Refresh { id: 2 }));
  }

  #[test]
  fn scan_cover_and_save_can_run_together_and_only_starts_consume_ids() {
    let album = crate::album_art::Lookup {
      album: Key::Release(String::from("first")),
      artist: String::from("Artist"),
      title: String::from("Album"),
    };
    let Ok((scanning, _)) = Management::default().update(Request::Opened);
    let Ok((covering, _)) = scanning.update(Request::Cover(album.clone()));
    let Ok((still_covering, duplicate)) = covering.update(Request::Cover(album));
    assert!(duplicate.is_empty());
    let Ok((saving, _)) = still_covering.update(Request::Select(Vec::new()));
    let Ok((busy, duplicate_save)) = saving.update(Request::Select(Vec::new()));
    assert!(duplicate_save.is_empty());
    assert_eq!(busy.scan, Status::Pending(1));
    assert_eq!(busy.cover, Status::Pending(2));
    assert_eq!(busy.saving, Status::Pending(3));

    let Ok((finished, redraw)) = busy.update(Request::Finished {
      id: 2,
      job: Task::Cover,
      status: ExitStatus::Success,
    });
    assert_eq!(redraw, [Work::Redraw]);
    assert_eq!(finished.scan, Status::Pending(1));
    assert_eq!(finished.cover, Status::Finished(ExitStatus::Success));
    assert_eq!(finished.saving, Status::Pending(3));
  }

  #[test]
  fn a_stale_reply_does_not_finish_another_job() {
    let Ok((state, first)) = Management::default().update(Request::Refresh);
    assert_eq!(first.first(), Some(&Work::Refresh { id: 1 }));
    let Ok((state_2, second)) = state.update(Request::Refresh);
    assert!(second.is_empty());
    let Ok((state_3, reply)) = state_2.update(Request::Finished {
      id: 0,
      job: Task::Scan,
      status: ExitStatus::Success,
    });
    assert_eq!(state_3.scan, Status::Pending(1));
    assert!(reply.is_empty());
  }
}
