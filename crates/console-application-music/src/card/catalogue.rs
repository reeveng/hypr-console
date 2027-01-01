//! Rows and the effect driver for the Music Library management tabs.

use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::PathBuf;

use console_device_events_client::again::Worth;
use console_panel_user_interface::background_job;
use console_panel_user_interface::page::{ButtonStyle, Subject};
use console_program_contract::{Command, ExitStatus, Notification};

use super::*;
use crate::albums::Key;
use crate::looking::FileRevision;
use crate::management::{AlbumStart, Driver, LibraryWork, PlaySelection, Presentation, SongWork};
use crate::scan::{self, Activity};

pub(super) fn manage_effect(
  held: &Panel,
  work: &Work,
  showing: &dyn Showing,
) -> Result<Option<Request>, Never> {
  match Driver::from(work) {
    Driver::Presentation(presentation) => present(presentation, showing),
    Driver::LibraryWork(library) => library_work(held, showing, library),
    Driver::SongWork(song) => song_work(held, showing, song),
    Driver::PlaySelection(selection) => play_selection(selection, showing),
  }
}

fn present(presentation: Presentation, showing: &dyn Showing) -> Result<Option<Request>, Never> {
  match presentation {
    Presentation::FocusFirst => showing.replace(0),
    Presentation::Redraw => showing.refresh(),
  }

  Ok(None)
}

fn library_work(
  held: &Panel,
  showing: &dyn Showing,
  library: LibraryWork<'_>,
) -> Result<Option<Request>, Never> {
  match library {
    LibraryWork::Refresh { id } => scan_task(held, showing, *id),
    LibraryWork::Cover { id, album } => {
      let pending = PendingTask {
        id: *id,
        job: Task::Cover,
      };

      json_task(held, showing, "--queue-cover", album, pending)
    }
    LibraryWork::Select { id, changes } => {
      let stored = console_operating_system_atomic_writes::Effect::run(
        Selection::apply(changes),
        &mut (LocalPlaces, LocalFiles),
      );
      let Ok(reply) = saved(*id, stored);

      Ok(Some(reply))
    }
  }
}

fn song_work(
  held: &Panel,
  showing: &dyn Showing,
  song: SongWork<'_>,
) -> Result<Option<Request>, Never> {
  match song {
    SongWork::SearchSong { id, query } => {
      let pending = PendingTask {
        id: *id,
        job: Task::Search,
      };

      json_task(held, showing, "--suggest", query, pending)
    }
    SongWork::ConfirmSong { id, choice } => {
      let stored = crate::suggestions::LocalMetadata::run(crate::suggestions::apply(choice));
      let Ok(reply) = saved(*id, stored);

      Ok(Some(reply))
    }
  }
}

fn play_selection(
  selection: PlaySelection<'_>,
  showing: &dyn Showing,
) -> Result<Option<Request>, Never> {
  match selection {
    PlaySelection::PlayAlbum(start) => play_album(start, showing)?,
    PlaySelection::PlayArtist(start) => super::artists::play_artist(start, showing)?,
  }

  Ok(None)
}

struct PendingTask {
  id: u64,
  job: Task,
}

fn scan_task(held: &Panel, showing: &dyn Showing, id: u64) -> Result<Option<Request>, Never> {
  let Ok(command) = Command::internal(crate::update::INDEX, &["--queue-scan"]);
  let Ok(()) = task(
    held,
    showing,
    command,
    PendingTask {
      id,
      job: Task::Scan,
    },
  );

  Ok(None)
}

fn json_task<T: serde::Serialize>(
  held: &Panel,
  showing: &dyn Showing,
  flag: &str,
  value: &T,
  pending: PendingTask,
) -> Result<Option<Request>, Never> {
  match serde_json::to_string(value) {
    Ok(encoded) => {
      let Ok(command) = Command::internal(crate::update::INDEX, &[flag, &encoded]);

      let Ok(()) = task(held, showing, command, pending);

      Ok(None)
    }
    Err(fault) => {
      console_core_logging::warn!("could not prepare lookup: {fault}");

      Ok(Some(Request::Finished {
        id: pending.id,
        job: pending.job,
        status: ExitStatus::Failure(None),
      }))
    }
  }
}

fn saved(id: u64, result: std::io::Result<()>) -> Result<Request, Never> {
  let status = match result {
    Ok(()) => ExitStatus::Success,
    Err(fault) => {
      console_core_logging::warn!("could not save the Music Library choice: {fault}");
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Music Library"),
          "Music Library could not save your choice",
          None,
        ),
      );

      ExitStatus::Failure(None)
    }
  };

  Ok(Request::Finished {
    id,
    job: Task::Selection,
    status,
  })
}

fn play_album(start: &AlbumStart, showing: &dyn Showing) -> Result<(), Never> {
  use console_music_library::library::AlbumQueue;

  let Ok(folder) = music_folder();
  let Ok(songs) = visible_songs(&folder);
  let Ok(albums) = albums::groups(&songs);
  let album = match albums.iter().find(|album| album.key == start.album) {
    Some(album) => album,
    None => return Ok(()),
  };
  let position = start.track.as_ref().map_or(Some(0), |track| {
    (0_u32..)
      .zip(&album.tracks)
      .find(|(_, song)| &song.path == track)
      .map(|(index, _)| index)
  });
  let first = match position {
    Some(index) => index,
    None => return Ok(()),
  };
  let Ok(tracks) = albums::paths(album);

  play_sequence(AlbumQueue { tracks, first }, Sequence::Album, showing)
}

pub(super) enum Sequence {
  Album,
  Tracks,
}

pub(super) fn play_sequence(
  queue: console_music_library::library::AlbumQueue,
  sequence: Sequence,
  showing: &dyn Showing,
) -> Result<(), Never> {
  let Ok(arguments) = console_music_library::library::album_argument(&queue);
  let option = match sequence {
    Sequence::Album => "--album-uris",
    Sequence::Tracks => "--tracks-uris",
  };
  let Ok(command) = Command::internal(
    console_device_internal_programs::InternalProgram::MusicPlayer,
    &[option, &arguments],
  );
  let Ok(words) = running::words_of(&command);
  showing.leave_running(words);

  Ok(())
}

fn task(
  held: &Panel,
  showing: &dyn Showing,
  command: Command,
  pending: PendingTask,
) -> Result<(), Never> {
  let PendingTask { id, job } = pending;
  let destination = held.clone();
  let Ok(work) = console_panel_user_interface::tasks::Task::of(command);
  let Ok(attributed) =
    work.from_application(console_notifications_client::Application("Music Library"));
  let Ok(with_completion) = attributed.then(move |answer| {
    let Ok(effects) = decided(
      &destination,
      MusicEvent::Manage(Request::Finished {
        id,
        job,
        status: answer.status,
      }),
    );

    match effects.as_slice() {
      [] => return Ok(None),
      [_first, ..] => {}
    }

    notification(job, &answer.status)
  });
  showing.run(with_completion);

  Ok(())
}

fn notification(job: Task, status: &ExitStatus) -> Result<Option<Notification>, Never> {
  let Ok(said) = match job {
    Task::Cover => cover_notice(status),
    Task::Scan => scan_notice(status),
    Task::Search | Task::Selection => Ok(None),
  };

  said.map(Notification::of).transpose()
}

fn cover_notice(status: &ExitStatus) -> Result<Option<&'static str>, Never> {
  Ok(Some(match status {
    ExitStatus::Success => "Album cover saved",
    ExitStatus::Failure(Some(2)) => "No matching cover found",
    ExitStatus::Failure(_) | ExitStatus::Interrupt => "Album cover lookup ended",
  }))
}

fn scan_notice(status: &ExitStatus) -> Result<Option<&'static str>, Never> {
  Ok(match status {
    ExitStatus::Success => Some("Music Library scan finished"),
    ExitStatus::Failure(code) => match code.cmp(&Some(i32::from(scan::BUSY_EXIT_CODE))) {
      Ordering::Equal => None,
      Ordering::Less | Ordering::Greater => Some("Music Library scan ended early"),
    },
    ExitStatus::Interrupt => Some("Music Library scan ended early"),
  })
}

pub(super) fn manage(held: &Panel, request: Request, showing: &dyn Showing) -> Result<(), Never> {
  press(held, MusicEvent::Manage(request), showing)
}

pub(super) fn action(held: &Panel, request: Request) -> Result<Handler, Never> {
  let destination = held.clone();

  Handler::and_stay(move |showing| {
    let Ok(()) = manage(&destination, request.clone(), showing);
  })
}

pub(super) fn catalogue_watch(page: Page) -> Result<Page, Never> {
  let Ok(page_2) =
    console_panel_user_interface::background_job::LocalJobs::run(background_job::watch(page));
  let Ok(directory) = scan::LocalPlaces::run(scan::directory());

  match directory {
    Some(at) => {
      let Ok(path) = console_operating_system::files::file_paths::encode(&at);
      page_2.with_subscription(EventGroup::Path(path), catalogue_changed)
    }
    None => Ok(page_2),
  }
}

fn catalogue_changed(line: &str) -> Result<Worth, Never> {
  Ok(
    match Path::new(line).file_name().and_then(|name| name.to_str()) {
      Some(
        "music"
        | looking::CATALOGUE_FILE
        | review::FINDINGS_FILE
        | scan::LOCK_NAME
        | "metadata-suggestions-v1.json",
      ) => Worth::Querying,
      Some(_) | None => Worth::Ignoring,
    },
  )
}

fn scan_activity(status: &Status) -> Result<Activity, Never> {
  match status {
    Status::Pending(_) => Ok(Activity::Running),
    Status::Idle | Status::Finished(_) => scan::LocalScan::run(scan::activity()),
  }
}

pub(super) fn albums_page(held: &Panel) -> Result<Page, Never> {
  let view = held.clone();
  let leaving = held.clone();
  let Ok(observe) = background_job::observer(
    background_job::LocalJobs,
    background_job::Query::Matching(|work| {
      matches!(
        work,
        console_program_contract::background_job::Work::Artwork { .. }
      )
    }),
  );
  let Ok(rows) = Rows::computed(move || {
    let Ok(rows) = album_rows(&view, &observe());

    rows
  });
  let Ok(page) = Page::new("Albums", rows);
  let Ok(watched) = catalogue_watch(page);

  watched.on_back(move |showing| {
    let Ok(state) = panel_state(&leaving);

    match state.management.album {
      Some(Key::Release(_) | Key::Named { .. }) => {
        let Ok(()) = manage(&leaving, Request::Browse(None), showing);

        ActionOutcome::Stay
      }
      None => ActionOutcome::Close,
    }
  })
}

fn album_rows(held: &Panel, jobs: &background_job::Snapshot) -> Result<Vec<Row>, Never> {
  let folder = music_folder()?;
  let songs = visible_songs(&folder)?;
  let Ok(albums) = albums::groups(&songs);
  let state = panel_state(held)?;

  let chosen = state
    .management
    .album
    .as_ref()
    .and_then(|key| albums.iter().find(|album| &album.key == key));

  match chosen {
    Some(album) => return album_tracks(held, album, &state.management.cover, jobs),
    None => {}
  }

  let Ok(unread) = looking::unread(&songs);
  let Ok(mut rows) = album_status(unread, &state.management.scan, &albums);
  let Ok(albums_list) = album_list(held, &albums);
  rows.extend(albums_list);

  Ok(rows)
}

fn album_status(
  unread: u32,
  scan: &Status,
  albums: &[albums::Album<'_>],
) -> Result<Vec<Row>, Never> {
  let reading = match unread {
    0 => Activity::Idle,
    _ => scan_activity(scan)?,
  };
  album_placeholders(reading, albums)
}

fn album_placeholders(
  reading: Activity,
  albums: &[albums::Album<'_>],
) -> Result<Vec<Row>, Never> {
  Ok(match (reading, albums.is_empty().then_some(())) {
    (Activity::Unknown, _) => {
      let Ok(row) = Row::placeholder("Library scan status unavailable");

      vec![row]
    }
    (Activity::Running, _) => {
      let Ok(row) = Row::placeholder("Reading album tags…");

      vec![row]
    }
    (Activity::Idle, Some(())) => {
      let Ok(row) = Row::placeholder("No tagged albums");

      vec![row]
    }
    (Activity::Idle, None) => Vec::new(),
  })
}

fn album_list(held: &Panel, albums: &[albums::Album<'_>]) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();
  let mut artist = None;

  for album in albums {
    match (artist != Some(album.artist)).then_some(album.artist) {
      Some(heading) => {
        let Ok(label) = album_list_for_heading(heading);
        let Ok(row) = Row::naming(label, Aside(""));
        rows.push(row);
        artist = Some(heading);
      }
      None => {}
    }

    let does = action(held, Request::Browse(Some(album.key.clone())))?;
    let aside = format!("{} tracks", album.tracks.len());
    let cover = console_operating_system_atomic_writes::Effect::run(
      album_art::cached(&album.key),
      &mut (LocalPlaces, LocalFiles),
    )?;
    let Ok(row) = Row::stacked_action(Picture::Sleeve(cover), album.title, Aside(&aside), does);
    let Ok(opening) = row.opening();
    rows.push(opening);
  }

  Ok(rows)
}

fn album_list_for_heading(heading: &str) -> Result<&str, Never> {
  Ok(match heading {
    "" => "Unknown artist",
    name => name,
  })
}

fn album_tracks(
  held: &Panel,
  album: &albums::Album<'_>,
  cover_job: &Status,
  jobs: &background_job::Snapshot,
) -> Result<Vec<Row>, Never> {
  let back = held.clone();
  let Ok(back_2) = Row::back("Albums", move |showing| {
    let Ok(()) = manage(&back, Request::Browse(None), showing);
  });
  let Ok(cover) = console_operating_system_atomic_writes::Effect::run(
    album_art::cached(&album.key),
    &mut (LocalPlaces, LocalFiles),
  );
  let Ok(head) = Row::stacked(
    Picture::Sleeve(cover.clone()),
    album.title,
    Aside(album.artist),
  );
  let Ok(does) = action(
    held,
    Request::PlayAlbum(AlbumStart {
      album: album.key.clone(),
      track: None,
    }),
  );
  let Ok(play) = Row::new("Play Album", Aside(""), does);
  let mut rows = vec![back_2, head, play];

  let Ok(artwork) = artwork_row(held, album, jobs, cover, cover_job);
  rows.extend(artwork);

  for song in &album.tracks {
    let Ok(name) = song.says();
    let does_3 = action(
      held,
      Request::PlayAlbum(AlbumStart {
        album: album.key.clone(),
        track: Some(song.path.clone()),
      }),
    )?;
    let aside = match song.tags.album.track {
      Some(track) => format!("Track {track}"),
      None => song.tags.artist.clone(),
    };
    let Ok(row) = Row::new(name, Aside(&aside), does_3);
    rows.push(row);
  }

  Ok(rows)
}

fn artwork_row(
  held: &Panel,
  album: &albums::Album<'_>,
  jobs: &background_job::Snapshot,
  cover: Option<PathBuf>,
  cover_job: &Status,
) -> Result<Option<Row>, Never> {
  let artwork = background_job::find(jobs, |work| {
    matches!(work, console_program_contract::background_job::Work::Artwork { lookup, .. }
      if matches!(serde_json::from_str::<album_art::Lookup>(lookup), Ok(saved) if saved.album == album.key))
  });

  match artwork {
    Err(background_job::Unavailable) => background_job::unavailable().map(Some),
    Ok(Some(entry)) => background_job::job_row(entry).map(Some),
    Ok(None) => missing_artwork(held, album, cover, cover_job),
  }
}

fn missing_artwork(
  held: &Panel,
  album: &albums::Album<'_>,
  cover: Option<PathBuf>,
  cover_job: &Status,
) -> Result<Option<Row>, Never> {
  match (cover, cover_job) {
    (None, Status::Pending(_)) => {
      let Ok(row) = Row::placeholder("Fetching cover…");
      Ok(Some(row))
    }
    (None, Status::Idle | Status::Finished(_)) => {
      let does_2 = action(
        held,
        Request::Cover(album_art::Lookup {
          album: album.key.clone(),
          artist: album.artist.to_owned(),
          title: album.title.to_owned(),
        }),
      )?;
      let Ok(row) = Row::new("Find Album Art", Aside("MusicBrainz, then YouTube"), does_2);
      Ok(Some(row))
    }
    (Some(_), _) => Ok(None),
  }
}

pub(super) fn review_page(held: &Panel) -> Result<Page, Never> {
  let reading = held.clone();
  let Ok(observe) = background_job::observer(
    background_job::LocalJobs,
    background_job::Query::Matching(|work| {
      matches!(
        work,
        console_program_contract::background_job::Work::BuiltIn(
          console_program_contract::background_job::BuiltInJob::AnalyzeMusic
        )
      )
    }),
  );
  let Ok(rows) = Rows::computed(move || {
    let Ok(rows) = review_rows(&reading, &observe());

    rows
  });

  let Ok(page) = Page::new("Possible Duplicates", rows);

  catalogue_watch(page)
}

fn review_rows(held: &Panel, jobs: &background_job::Snapshot) -> Result<Vec<Row>, Never> {
  let Ok(state) = panel_state(held);
  let queued = background_job::find(jobs, |work| {
    matches!(
      work,
      console_program_contract::background_job::Work::BuiltIn(
        console_program_contract::background_job::BuiltInJob::AnalyzeMusic
      )
    )
  });
  let Ok((active, scan)) = scan_row(held, &state.management.scan, queued);
  let mut rows = vec![scan];
  let Ok(stored) = crate::suggestions::LocalMetadata::run(review::findings());
  let findings = match stored {
    Some(findings) => findings,
    None => return Ok(rows),
  };
  let Ok(folder) = music_folder();
  let Ok(songs) = songs(&folder);
  let by_path = songs
    .iter()
    .map(|song| {
      let Ok(key) = review::key(&song.path);

      (key, song)
    })
    .collect();
  let Ok(selected) = selection();
  let review = Review {
    folder,
    by_path,
    selected,
  };

  for finding in &findings {
    let Ok(()) = review.append(held, finding, &mut rows);
  }

  match (rows.as_slice(), active) {
    ([_top], Activity::Idle) => {
      let Ok(row) = Row::placeholder("No possible duplicates to review");
      rows.push(row);
    }
    ([], _) | ([_, _, ..], _) | ([_], Activity::Running | Activity::Unknown) => {}
  }

  Ok(rows)
}

struct Review<'a> {
  folder: PathBuf,
  by_path: BTreeMap<String, &'a Song>,
  selected: Selection,
}

impl Review<'_> {
  fn append(
    &self,
    held: &Panel,
    finding: &review::Finding,
    rows: &mut Vec<Row>,
  ) -> Result<(), Never> {
    let tracks: Vec<_> = finding
      .tracks
      .iter()
      .flat_map(|track| {
        self
          .by_path
          .get(&track.path)
          .copied()
          .reject(|song| song.revision() != Ok(track.revision))
      })
      .collect();
    let first = match tracks.as_slice() {
      [first, _, ..] => *first,
      [] | [_] => return Ok(()),
    };
    let progress = ReviewProgress::from(tracks.iter().all(|track| {
      self
        .selected
        .decision(&track.path)
        .is_ok_and(|decision| decision.is_some())
    }));
    let Ok(title) = first.says();
    let Ok(evidence) = finding.evidence.label();
    let label = match progress {
      ReviewProgress::Reviewed => format!("{evidence} (reviewed)"),
      ReviewProgress::Pending => evidence.to_owned(),
    };
    let Ok(head) = Row::naming(title, Aside(&label));
    rows.push(head);

    for track in &tracks {
      let Ok(row) = review_track(held, &self.selected, track, &tracks, &self.folder);
      rows.push(row);
    }

    self.offer_inclusion(held, progress, &tracks, rows)
  }

  fn offer_inclusion(
    &self,
    held: &Panel,
    progress: ReviewProgress,
    tracks: &[&Song],
    rows: &mut Vec<Row>,
  ) -> Result<(), Never> {
    let hidden = tracks
      .iter()
      .any(|track| self.selected.visibility(&track.path) == Ok(Visibility::Hidden));

    match (progress, hidden) {
      (ReviewProgress::Reviewed, false) => Ok(()),
      (ReviewProgress::Pending, _) | (ReviewProgress::Reviewed, true) => {
        let changes = tracks
          .iter()
          .map(|song| (song.path.clone(), Visibility::Included))
          .collect();
        let Ok(row) = include_all(held, Request::Select(changes));
        rows.push(row);

        Ok(())
      }
    }
  }
}

fn scan_row(
  held: &Panel,
  status: &Status,
  queued: Result<Option<&background_job::Job>, background_job::Unavailable>,
) -> Result<(Activity, Row), Never> {
  match queued {
    Err(background_job::Unavailable) => {
      background_job::unavailable().map(|row| (Activity::Unknown, row))
    }
    Ok(Some(job)) => background_job::job_row(job).map(|row| (Activity::Running, row)),
    Ok(None) => {
      let Ok(active) = scan_activity(status);
      scan_action(held, active).map(|row| (active, row))
    }
  }
}

fn scan_action(held: &Panel, active: Activity) -> Result<Row, Never> {
  match active {
    Activity::Unknown => Row::placeholder("Library scan status unavailable"),
    Activity::Running => Row::placeholder("Scanning your library…"),
    Activity::Idle => {
      let Ok(does) = action(held, Request::Refresh);

      Row::new("Scan for Possible Duplicates", Aside(""), does)
    }
  }
}

fn include_all(held: &Panel, request: Request) -> Result<Row, Never> {
  let destination = held.clone();
  let Ok(button) = ButtonPress::labelled("Include All Versions", Active::No, move |showing| {
    let Ok(()) = manage(&destination, request.clone(), showing);
  });
  let Ok(tinted) = button.styled(ButtonStyle::Tinted);

  Row::pressing(vec![tinted], 0)
}

fn review_track(
  held: &Panel,
  selected: &Selection,
  song: &Song,
  group: &[&Song],
  folder: &Path,
) -> Result<Row, Never> {
  let Ok(title) = song.says();
  let Ok(visibility) = selected.visibility(&song.path);
  let (note, include, label) = match visibility {
    Visibility::Included => ("Included", Visibility::Hidden, "Hide"),
    Visibility::Hidden => ("Hidden", Visibility::Included, "Include"),
  };
  let relative = song
    .path
    .strip_prefix(folder)
    .map_or_else(|_outside_folder| song.path.as_path(), |relative| relative);
  let Ok(name) = library::visible_name(relative.as_os_str());
  let aside = format!("{note}, {name}");
  let Ok(row) = Row::stacked(Picture::None, title, Aside(&aside));
  let destination = held.clone();
  let path = song.path.clone();
  let Ok(expected) = song.revision();
  let only: Vec<_> = group
    .iter()
    .map(|track| {
      let keeping = match track.path.cmp(&path) {
        Ordering::Equal => Visibility::Included,
        Ordering::Less | Ordering::Greater => Visibility::Hidden,
      };

      (track.path.clone(), keeping)
    })
    .collect();

  let actions = TrackActions {
    destination,
    path,
    expected,
    name,
    include,
    only,
  };
  let Ok(does) = Handler::and_stay(move |showing| {
    let chosen = actions.clone();
    showing.sure(
      "Track Actions",
      Subject(&actions.name),
      &["Play", label, "Keep Only", "Trash"],
      Box::new(move |picked, index| {
        let Ok(()) = chosen.perform(picked, index);
      }),
    );
  });
  let Ok(actionable) = row.choosing(does);

  actionable.opening()
}

#[derive(Clone)]
struct TrackActions {
  destination: Panel,
  path: PathBuf,
  expected: Option<FileRevision>,
  name: String,
  include: Visibility,
  only: Vec<(PathBuf, Visibility)>,
}

impl TrackActions {
  fn perform(self, picked: &dyn Showing, index: u32) -> Result<(), Never> {
    match index {
      0 => press(
        &self.destination,
        MusicEvent::Chose {
          path: self.path,
          kind: Kind::ASong,
        },
        picked,
      ),
      1 => manage(
        &self.destination,
        Request::Select(vec![(self.path, self.include)]),
        picked,
      ),
      2 => manage(&self.destination, Request::Select(self.only), picked),
      3 => confirm_trash(picked, self.path, self.expected, &self.name),
      _ => Ok(()),
    }
  }
}

fn confirm_trash(
  showing: &dyn Showing,
  path: PathBuf,
  expected: Option<FileRevision>,
  name: &str,
) -> Result<(), Never> {
  showing.sure(
    "Move this track to Trash?",
    Subject(name),
    &["Move to Trash"],
    Box::new(move |confirmed, _| {
      let Ok(()) = trash_track(confirmed, &path, expected);
    }),
  );

  Ok(())
}

fn trash_track(
  showing: &dyn Showing,
  path: &Path,
  expected: Option<FileRevision>,
) -> Result<(), Never> {
  let Ok(current) =
    console_operating_system_atomic_writes::LocalFiles::run(FileRevision::of(path));
  let application = console_notifications_client::Application("Music Library");

  match current.reject(|revision| Some(*revision) != expected) {
    Some(FileRevision { .. }) => {}
    None => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          application,
          "The track changed or is no longer available",
          None,
        ),
      );
      showing.refresh();

      return Ok(());
    }
  }

  let absolute = match std::path::absolute(path) {
    Ok(target) => target,
    Err(fault) => {
      console_core_logging::warn!("could not name {} for Trash: {fault}", path.display());
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          application,
          "Music Library could not move the track to Trash",
          None,
        ),
      );

      return Ok(());
    }
  };
  let Ok(url) = review::key(&absolute);
  let Ok(command) = console_operating_system::gio::trash_command(&[url]);
  let Ok(task) = console_panel_user_interface::tasks::Task::of(command);
  let Ok(attributed) = task.from_application(application);
  let Ok(trashing) = attributed.then(|answer| trash_notice(&answer.status, &answer.error_output));
  showing.run(trashing);

  Ok(())
}

fn trash_notice(status: &ExitStatus, error_output: &str) -> Result<Option<Notification>, Never> {
  match status {
    ExitStatus::Success => Ok(None),
    ExitStatus::Failure(_) | ExitStatus::Interrupt => {
      console_core_logging::warn!(
        "Music Library could not move the track to Trash: {error_output}"
      );
      Notification::of("Music Library could not move the track to Trash").map(Some)
    }
  }
}

enum ReviewProgress {
  Reviewed,
  Pending,
}

impl From<bool> for ReviewProgress {
  fn from(reviewed: bool) -> Self {
    match reviewed {
      true => Self::Reviewed,
      false => Self::Pending,
    }
  }
}
