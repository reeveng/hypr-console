//! Metadata review keeps the recording list, local matches, and online matches
//! in separate views. A lookup changes only its recording's results.

use console_core_iteration::reject::*;
use console_panel_user_interface::page::{PagePosition, Subject};

use super::catalogue::{action, catalogue_watch, manage};
use super::*;
use crate::management::{Cached, Lookup, Management, MetadataView};
use crate::review::FoundTrack;
use crate::suggestions::{self, Proposal, Search, Source};

const TITLE: &str = "Metadata Suggestions";

pub(super) fn suggestions_page(held: &Panel) -> Result<Page, Never> {
  let reading = held.clone();
  let returning = held.clone();
  let position = held.clone();
  let moving = held.clone();
  let Ok(rows) = Rows::computed(move || {
    let Ok(displayed) = metadata_rows(&reading);

    displayed
  });
  let Ok(page) = Page::new(TITLE, rows);
  let Ok(watched) = catalogue_watch(page);
  let Ok(with_back) = watched.on_back(move |showing| {
    let Ok(standing) = panel_state(&returning);

    match standing.management.metadata {
      MetadataView::Recordings => ActionOutcome::Close,
      MetadataView::Recording(_) | MetadataView::MusicBrainz(_) => {
        let Ok(()) = manage(&returning, Request::MetadataBack, showing);

        ActionOutcome::Stay
      }
    }
  });

  with_back.remembering_position(
    move || {
      let Ok(standing) = panel_state(&position);
      let Ok(saved) = standing.management.metadata_position();

      saved
    },
    move |view: PagePosition| {
      let Ok(_no_work) = decided(&moving, MusicEvent::Manage(Request::ViewedMetadata(view)));
    },
  )
}

fn metadata_rows(held: &Panel) -> Result<Vec<Row>, Never> {
  let files = metadata_rows_files()?;
  let state = panel_state(held)?;

  match &state.management.metadata {
    MetadataView::Recordings => recording_list(held, &files),
    MetadataView::Recording(file) => {
      recording(held, &files, file, &state.management, Details::Recording)
    }
    MetadataView::MusicBrainz(file) => {
      recording(held, &files, file, &state.management, Details::MusicBrainz)
    }
  }
}

fn metadata_rows_files() -> Result<Vec<Song>, Never> {
  let folder = music_folder()?;
  visible_songs(&folder)
}

fn recording_list(held: &Panel, files: &[Song]) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();

  for file in files {
    let Ok(candidate) = incomplete_recording(held, file);
    let identified = match candidate {
      Some(row) => row,
      None => continue,
    };
    let entry = match rows.as_slice() {
      [] => identified,
      [_, ..] => {
        let Ok(separated) = identified.with_space_above();

        separated
      }
    };

    rows.push(entry);
  }

  filled_list(rows)
}

fn filled_list(mut rows: Vec<Row>) -> Result<Vec<Row>, Never> {
  match rows.as_slice() {
    [] => {
      let Ok(complete) = Row::placeholder("All visible tracks have an artist and title");
      rows.push(complete);
    }
    [_first, ..] => {}
  }

  Ok(rows)
}

fn incomplete_recording(held: &Panel, file: &Song) -> Result<Option<Row>, Never> {
  let missing = match (file.tags.artist.trim(), file.tags.title.trim()) {
    ("", "") => "Missing artist and title",
    ("", _) => "Missing artist",
    (_, "") => "Missing title",
    (_, _) => return Ok(None),
  };
  let Ok(query) = suggestions::query(file);
  let key = query.file.path.clone();
  let Ok(does) = action(held, Request::OpenMetadata(query.file));
  let Ok(row) = Row::new(&file.name, Aside(missing), does);
  let Ok(pick) = row.opening();
  let Ok(identified) = pick.selectable(&key);
  Ok(Some(identified))
}

fn back_row(held: &Panel, title: &str) -> Result<Row, Never> {
  let returning = held.clone();

  Row::back(title, move |showing| {
    let Ok(()) = manage(&returning, Request::MetadataBack, showing);
  })
}

fn original(held: &Panel, file: &Song) -> Result<Row, Never> {
  let Ok(play) = plays(held, &file.path, Kind::ASong);

  Row::new(&file.name, Aside("Play recording"), play)
}

fn section(title: &str) -> Result<Row, Never> {
  let Ok(row) = Row::naming(title, Aside(""));

  row.with_space_above()
}

fn track<'a>(files: &'a [Song], file: &FoundTrack) -> Result<Option<&'a Song>, Never> {
  let Ok(path) = console_operating_system_file_uniform_resource_locators::path(&file.path);

  Ok(path.and_then(|target| {
    files
      .iter()
      .reject(|song| song.path != target)
      .find(|song| song.revision() == Ok(file.revision))
  }))
}

enum Details {
  Recording,
  MusicBrainz,
}

impl Details {
  fn title(&self) -> Result<&'static str, Never> {
    Ok(match self {
      Details::Recording => TITLE,
      Details::MusicBrainz => "Original Recording",
    })
  }
}

fn recording(
  held: &Panel,
  files: &[Song],
  file: &FoundTrack,
  state: &Management,
  details: Details,
) -> Result<Vec<Row>, Never> {
  let Ok(title) = details.title();
  let Ok(back) = back_row(held, title);
  let Ok(found) = track(files, file);
  let song = match found {
    Some(song) => song,
    None => return unavailable(back),
  };
  let Ok(play) = original(held, song);
  let mut rows = vec![back];

  match details {
    Details::Recording => {
      let Ok(heading) = section("Original Recording");
      rows.push(heading);
    }
    Details::MusicBrainz => {}
  }

  rows.push(play);
  let Ok(extra) = recording_details(held, file, song, state, details);
  rows.extend(extra);
  Ok(rows)
}

fn recording_details(
  held: &Panel,
  file: &FoundTrack,
  song: &Song,
  state: &Management,
  details: Details,
) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();
  let Ok(missing) = suggestions::missing(song);

  match missing {
    suggestions::Metadata::Incomplete => match details {
      Details::Recording => {
        let Ok(online) = musicbrainz_door(held, song, state);
        rows.push(online);
        let Ok(local) = library_matches(held, file);
        rows.extend(local);
      }
      Details::MusicBrainz => {
        let Ok(heading) = section("MusicBrainz Results");
        rows.push(heading);
        let Ok(results) = musicbrainz_rows(held, song, state);
        rows.extend(results);
      }
    },
    suggestions::Metadata::Complete => {
      let Ok(metadata) = current_metadata(song);
      rows.extend(metadata);
    }
  }

  Ok(rows)
}

fn current_metadata(song: &Song) -> Result<[Row; 2], Never> {
  let Ok(heading) = section("Current Metadata");
  let Ok(tags) = Row::stacked(Picture::None, &song.tags.title, Aside(&song.tags.artist));
  Ok([heading, tags])
}

fn unavailable(back: Row) -> Result<Vec<Row>, Never> {
  let Ok(status) = Row::placeholder("This recording is unavailable or has changed");

  Ok(vec![back, status])
}

fn musicbrainz_door(held: &Panel, song: &Song, state: &Management) -> Result<Row, Never> {
  let Ok(query) = suggestions::query(song);
  let Ok(previous) = suggestions::LocalMetadata::run(suggestions::online_results(&query.file));
  let Ok(activity) = state.lookup(&query.file);
  let cached = Cached::from(previous.is_some());
  let (title, status) = match (activity, cached) {
    (Lookup::Pending, _) => ("MusicBrainz Results", "Searching…"),
    (Lookup::Failed, _) => ("MusicBrainz Results", "Search failed"),
    (Lookup::Ready, Cached::Yes) => ("MusicBrainz Results", ""),
    (Lookup::Ready, Cached::No) => ("Search MusicBrainz", ""),
  };
  let Ok(does) = action(held, Request::OpenMusicBrainz { query, cached });
  let Ok(row) = Row::new(title, Aside(status), does);
  let Ok(opening) = row.opening();

  opening.with_space_above()
}

fn library_matches(held: &Panel, file: &FoundTrack) -> Result<Vec<Row>, Never> {
  let Ok(heading) = section("Matches in Your Library");
  let Ok(local) = suggestions::LocalMetadata::run(suggestions::local_results());
  let mut rows = vec![heading];

  for proposal in local.iter().reject(|proposal| proposal.file != *file) {
    let Ok(row) = proposal_row(held, proposal);
    rows.push(row);
  }

  match rows.as_slice() {
    [_heading] => {
      let Ok(empty) = Row::placeholder("No matches in your library");
      rows.push(empty);
    }
    [] | [_, _, ..] => {}
  }

  Ok(rows)
}

fn musicbrainz_rows(held: &Panel, song: &Song, state: &Management) -> Result<Vec<Row>, Never> {
  let Ok(query) = suggestions::query(song);
  let Ok(lookup) = state.lookup(&query.file);
  let Ok(previous) = suggestions::LocalMetadata::run(suggestions::online_results(&query.file));
  let Ok(status) = search_row(held, query, lookup, previous.as_deref());
  let mut rows = vec![status];

  for proposal in previous.iter().flatten() {
    let Ok(row) = proposal_row(held, proposal);
    rows.push(row);
  }

  Ok(rows)
}

fn search_row(
  held: &Panel,
  query: Search,
  lookup: Lookup,
  results: Option<&[Proposal]>,
) -> Result<Row, Never> {
  let Ok(previous) = search_row_results(results);
  let (title, aside) = match (lookup, results) {
    (Lookup::Pending, _) => return Row::text("Searching MusicBrainz…", Aside(previous)),
    (Lookup::Failed, _) => ("Retry Search", "Search failed"),
    (Lookup::Ready, Some([])) => ("Search Again", "No matches found"),
    (Lookup::Ready, Some([_, ..])) => ("Search Again", ""),
    (Lookup::Ready, None) => ("Search MusicBrainz", ""),
  };
  let Ok(does) = action(held, Request::SearchSong(query));

  Row::new(title, Aside(aside), does)
}

fn search_row_results(results: Option<&[Proposal]>) -> Result<&str, Never> {
  Ok(match results {
    Some([_, ..]) => "Showing previous matches",
    Some([]) | None => "",
  })
}

fn proposal_row(held: &Panel, proposal: &Proposal) -> Result<Row, Never> {
  let mut detail = proposal.tags.artist.clone();

  match proposal.tags.album.as_str() {
    "" => {}
    release => detail.push_str(&format!(", {release}")),
  }

  let subject = format!("{} by {detail}", proposal.tags.title);

  match proposal.source {
    Source::Audio | Source::Filename => {
      let Ok(evidence) = proposal.source.label();
      detail.push_str(&format!(", {evidence}"));
    }
    Source::MusicBrainz => {}
  }

  let destination = held.clone();
  let choice = proposal.clone();
  let Ok(does) = Handler::and_stay(move |showing| {
    let result = destination.clone();
    let confirmed = choice.clone();

    showing.sure(
      "Use this metadata?",
      Subject(&subject),
      &["Use in Music Library"],
      Box::new(move |confirmation, _| {
        let Ok(()) = manage(&result, Request::ConfirmSong(confirmed), confirmation);
      }),
    );
  });
  let Ok(row) = Row::stacked(Picture::None, &proposal.tags.title, Aside(&detail));

  row.choosing(does)
}
