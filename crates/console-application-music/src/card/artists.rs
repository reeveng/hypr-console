//! Browse the visible tracks grouped by their credited artist.

use std::collections::BTreeMap;

use console_music_library::library::AlbumQueue;

use super::catalogue::{Sequence, action, catalogue_watch, manage, play_sequence};
use super::*;
use crate::management::ArtistStart;

struct Artist<'a> {
  name: &'a str,
  tracks: Vec<&'a Song>,
}

fn groups(songs: &[Song]) -> Result<BTreeMap<String, Artist<'_>>, Never> {
  let mut artists = BTreeMap::new();

  for song in songs {
    let name = song.tags.artist.trim();

    match name {
      "" => continue,
      _named => {}
    }

    artists
      .entry(name.to_lowercase())
      .or_insert_with(|| Artist {
        name,
        tracks: Vec::new(),
      })
      .tracks
      .push(song);
  }

  for artist in artists.values_mut() {
    artist.tracks.sort_by_cached_key(|song| {
      let Ok(title) = song.says();

      title.to_lowercase()
    });
  }

  Ok(artists)
}

pub(super) fn page(held: &Panel) -> Result<Page, Never> {
  let drawing = held.clone();
  let backing = held.clone();
  let Ok(artists) = Rows::computed(move || {
    let Ok(rows) = rows(&drawing);

    rows
  });
  let Ok(page) = Page::new("Artists", artists);
  let watched = catalogue_watch(page)?;

  watched.on_back(move |showing| {
    let Ok(state) = panel_state(&backing);

    match state.management.artist.as_deref() {
      Some(_artist) => {
        let Ok(()) = manage(&backing, Request::BrowseArtist(None), showing);

        ActionOutcome::Stay
      }
      None => ActionOutcome::Close,
    }
  })
}

fn rows(held: &Panel) -> Result<Vec<Row>, Never> {
  let Ok(root) = music_folder();
  let Ok(songs) = visible_songs(&root);
  let Ok(artists) = groups(&songs);
  let Ok(state) = panel_state(held);

  match state
    .management
    .artist
    .as_ref()
    .and_then(|key| artists.get_key_value(key))
  {
    Some((key, artist)) => return tracks(held, key, artist),
    None => {}
  }

  artist_rows(held, artists)
}

fn artist_rows(held: &Panel, artists: BTreeMap<String, Artist<'_>>) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();

  for (key, artist) in artists {
    let Ok(aside) = track_count(&artist);
    let Ok(open) = action(held, Request::BrowseArtist(Some(key)));
    let Ok(row) = Row::new(artist.name, Aside(&aside), open);
    let Ok(opening) = row.opening();
    rows.push(opening);
  }

  match rows.as_slice() {
    [_first, ..] => console_panel_user_interface::page::lettered(rows),
    [] => {
      let Ok(empty) = Row::placeholder("No tagged artists");

      Ok(vec![empty])
    }
  }
}

fn track_count(artist: &Artist<'_>) -> Result<String, Never> {
  let Ok(count) = fitted::<_, u32>(artist.tracks.len());
  Ok(match count {
    1 => "1 track".to_owned(),
    _many => format!("{count} tracks"),
  })
}

fn tracks(held: &Panel, key: &str, artist: &Artist<'_>) -> Result<Vec<Row>, Never> {
  let backing = held.clone();
  let Ok(back) = Row::back("Artists", move |showing| {
    let Ok(()) = manage(&backing, Request::BrowseArtist(None), showing);
  });
  let Ok(title) = Row::naming(artist.name, Aside(""));
  let play = action(
    held,
    Request::PlayArtist(ArtistStart {
      artist: key.to_owned(),
      track: None,
    }),
  )?;
  let Ok(play_all) = Row::new("Play Artist", Aside(""), play);
  let mut rows = vec![back, title, play_all];

  for song in &artist.tracks {
    let Ok(name) = song.says();
    let play_track = action(
      held,
      Request::PlayArtist(ArtistStart {
        artist: key.to_owned(),
        track: Some(song.path.clone()),
      }),
    )?;
    let Ok(track) = Row::new(name, Aside(&song.tags.album.title), play_track);
    let offered = queue::offer_song(track, held, name, &song.path)?;
    rows.push(offered);
  }

  Ok(rows)
}

pub(super) fn play_artist(start: &ArtistStart, showing: &dyn Showing) -> Result<(), Never> {
  let root = music_folder()?;
  let songs = visible_songs(&root)?;
  let artists = groups(&songs)?;
  let artist = match artists.get(&start.artist) {
    Some(artist) => artist,
    None => return Ok(()),
  };
  artist_start_position(start, showing, artist)
}

fn artist_start_position(
  start: &ArtistStart,
  showing: &dyn Showing,
  artist: &Artist<'_>,
) -> Result<(), Never> {
  let first = match &start.track {
    Some(track) => match (0_u32..)
      .zip(&artist.tracks)
      .find(|(_, song)| &song.path == track)
    {
      Some((first, _song)) => first,
      None => return Ok(()),
    },
    None => 0,
  };
  let tracks = artist.tracks.iter().map(|song| song.path.clone()).collect();

  play_sequence(AlbumQueue { tracks, first }, Sequence::Tracks, showing)
}
