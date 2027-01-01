//! Search completions interleaved while the real downloads machine is running.

use console_operating_system_atomic_writes::LocalFiles;
use console_core_iteration::reject::*;
use std::error::Error;

use console_application_downloads::looking::Looked;
use console_application_downloads::standing::{
  Downloads, DownloadsEffect, DownloadsEvent, SearchFailure, SearchId, Standing, Tab,
};
use console_application_downloads::store::Kind;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Observation, Service, interleavings, run, run_from, verify,
};

fn typed(tab: u32, word: &str) -> Result<DownloadsEvent, Never> {
  Ok(DownloadsEvent::Typed {
    tab,
    word: word.to_string(),
  })
}

fn search(tab: u32, kind: Kind) -> Result<DownloadsEvent, Never> {
  Ok(DownloadsEvent::LookFor { tab, kind })
}

fn landed(tab: u32, id: SearchId, asked: &str) -> Result<DownloadsEvent, Never> {
  Ok(DownloadsEvent::Landed {
    tab,
    id,
    result: Ok(Looked {
      asked: asked.to_string(),
      ..Looked::default()
    }),
  })
}

#[derive(Debug, PartialEq, Eq)]
enum Violation {
  UnexpectedRequest,
  UnexpectedEffects,
  WrongServices,
  ReusedIdentity,
  MissingSearch,
  StaleChange,
  WrongResult,
}

fn search_contract(turn: Observation<'_, Downloads>) -> Result<(), Violation> {
  let (before, event, after, effects) = match turn {
    Observation::Initialized { effects, .. } => {
      return effects
        .is_empty()
        .then_some(())
        .ok_or(Violation::UnexpectedEffects);
    }
    Observation::Handled {
      before,
      request,
      after,
      effects,
    } => (before, request, after, effects),
  };
  let expected = expected_effects(before, event, after)?;
  (effects == expected)
    .then_some(())
    .ok_or(Violation::UnexpectedEffects)
}

fn expected_effects(
  before: &Standing,
  event: &DownloadsEvent,
  after: &Standing,
) -> Result<Vec<DownloadsEffect>, Violation> {
  Ok(match event {
    DownloadsEvent::Landed { tab, id, result } => {
      return expected_reply(before, after, *tab, *id, result);
    }
    DownloadsEvent::LookFor { tab, kind } => {
      return expected_launch(before, after, *tab, *kind);
    }
    DownloadsEvent::Typed { .. } => {
      vec![DownloadsEffect::Replace(0)]
    }

    DownloadsEvent::Offered { .. }
    | DownloadsEvent::Chose { .. }
    | DownloadsEvent::Back { .. } => return Err(Violation::UnexpectedRequest),
  })
}

fn expected_reply(
  before: &Standing,
  after: &Standing,
  tab: u32,
  id: SearchId,
  result: &Result<Looked, SearchFailure>,
) -> Result<Vec<DownloadsEffect>, Violation> {
  let Ok(prior) = before.at(tab);
  let Ok(active) = prior.asking();

  match active.reject(|pending| pending.id != id) {
    Some(query) => {
      let Ok(current) = after.at(tab);
      let stored = stored_result(current, &query.word)?;
      completion(result, stored)
    }
    None => {
      (before == after)
        .then_some(())
        .ok_or(Violation::StaleChange)?;
      Ok(Vec::new())
    }
  }
}

fn stored_result(current: Tab, word: &str) -> Result<Looked, Violation> {
  let Ok(pending) = current.asking();
  pending
    .is_none()
    .then_some(())
    .ok_or(Violation::WrongResult)?;
  let stored = current.result.ok_or(Violation::WrongResult)?;
  (stored.asked == word)
    .then_some(stored)
    .ok_or(Violation::WrongResult)
}

fn expected_launch(
  before: &Standing,
  after: &Standing,
  tab: u32,
  kind: Kind,
) -> Result<Vec<DownloadsEffect>, Violation> {
  let Ok(prior) = before.at(tab);
  let Ok(current) = after.at(tab);
  let Ok(pending) = current.asking();
  let query = pending.ok_or(Violation::MissingSearch)?;
  let mut launches = vec![DownloadsEffect::Refresh];

  let Ok(active) = prior.asking();

  match active {
    Some(previous) => {
      (previous.id != query.id)
        .then_some(())
        .ok_or(Violation::ReusedIdentity)?;
      launches.push(DownloadsEffect::Cancel {
        tab,
        id: previous.id,
      });
    }
    None => {}
  }

  let launch = DownloadsEffect::Search {
    tab,
    kind,
    query: query.clone(),
  };
  let Ok(services) = launch.services();
  (services == [Service::Process, Service::Panels])
    .then_some(())
    .ok_or(Violation::WrongServices)?;
  launches.push(launch);
  Ok(launches)
}

fn completion(
  result: &Result<Looked, SearchFailure>,
  stored: Looked,
) -> Result<Vec<DownloadsEffect>, Violation> {
  let refresh = DownloadsEffect::Refresh;

  match result {
    Ok(looked) => {
      (&stored == looked)
        .then_some(())
        .ok_or(Violation::WrongResult)?;
      let retained = DownloadsEffect::Retain(looked.clone());
      let Ok(services) = retained.services();
      (services == [Service::FileSystem])
        .then_some(())
        .ok_or(Violation::WrongServices)?;
      Ok(vec![retained, refresh])
    }
    Err(fault) => {
      (stored.fault == fault.to_string())
        .then_some(())
        .ok_or(Violation::WrongResult)?;
      Ok(vec![refresh])
    }
  }
}

#[test]
fn independent_tabs_keep_their_results_under_every_delivery_order() -> Result<(), Box<dyn Error>>
{
  let Ok(audio_typed) = typed(0, "a song");
  let Ok(audio_search) = search(0, Kind::Sound);
  let Ok(audio_done) = landed(0, SearchId(1), "a song");
  let Ok(video_typed) = typed(1, "a film");
  let Ok(video_search) = search(1, Kind::Film);
  let Ok(video_done) = landed(1, SearchId(1), "a film");
  let audio = [audio_typed, audio_search, audio_done];
  let video = [video_typed, video_search, video_done];
  let schedules = interleavings(&[&audio, &video], 20)?;

  assert_eq!(schedules.len(), 20);

  for requests in schedules {
    let state = verify::<Downloads, _>(&(), &requests, search_contract)
      .map_err(|fault| format!("{fault:?} during {requests:?}"))?;
    let song = state.at(0)?;
    let film = state.at(1)?;

    assert_eq!(song.asking(), Ok(None), "{requests:?}");
    assert_eq!(film.asking(), Ok(None), "{requests:?}");
    assert_eq!(
      song.result.as_ref().map(|result| result.asked.as_str()),
      Some("a song")
    );
    assert_eq!(
      film.result.as_ref().map(|result| result.asked.as_str()),
      Some("a film")
    );
  }

  Ok(())
}

#[test]
fn stale_duplicate_and_failed_completions_cannot_write_the_cache() -> Result<(), Box<dyn Error>> {
  let start = search(0, Kind::Sound)?;
  let old = landed(0, SearchId(1), "song")?;
  let current = landed(0, SearchId(2), "song")?;
  let failed = DownloadsEvent::Landed {
    tab: 0,
    id: SearchId(2),
    result: Err(SearchFailure::InvalidReply),
  };
  let stale_failure = DownloadsEvent::Landed {
    tab: 0,
    id: SearchId(1),
    result: Err(SearchFailure::Process("old worker stopped".to_owned())),
  };
  let stale = [old, stale_failure];
  let input = typed(0, "song")?;

  check_stale(&start, current, failed, &stale, &input)
}

#[cfg(test)]
fn check_stale(
  start: &DownloadsEvent,
  current: DownloadsEvent,
  failed: DownloadsEvent,
  stale: &[DownloadsEvent; 2],
  input: &DownloadsEvent,
) -> Result<(), Box<dyn Error>> {
  for replies in [[current.clone(), failed.clone()], [failed, current]] {
    let schedules = interleavings(&[stale, &replies], 6)?;

    for delivery in schedules {
      let mut requests = vec![input.clone(), start.clone(), start.clone()];
      requests.extend(delivery);
      let state = verify::<Downloads, _>(&(), &requests, search_contract)
        .map_err(|fault| format!("{fault:?} during {requests:?}"))?;
      let tab = state.at(0)?;
      assert_eq!(tab.asking(), Ok(None));
    }
  }

  Ok(())
}

#[test]
fn a_stale_attempt_cannot_complete_or_replace_a_repeated_search() -> Result<(), Box<dyn Error>> {
  let Ok(typed) = typed(0, "song");
  let Ok(search) = search(0, Kind::Sound);
  let Ok(stale) = landed(0, SearchId(1), "song");
  let Ok(current) = landed(0, SearchId(2), "song");
  let prefix = [typed, search.clone(), search];
  let Ok(started) = run::<Downloads>(&(), &prefix);
  let Ok(effects) = started.effects();
  assert!(effects.contains(&DownloadsEffect::Cancel {
    tab: 0,
    id: SearchId(1)
  }));

  let Ok(late) = run_from::<Downloads>(started.state, std::slice::from_ref(&stale));
  let Ok(tab) = late.state.at(0);
  let Ok(pending) = tab.asking();
  assert_eq!(pending.map(|query| query.id), Some(SearchId(2)));
  assert_eq!(tab.result, None);
  let Ok(late_effects) = late.effects();
  assert!(late_effects.is_empty());

  let Ok(completed) = run_from::<Downloads>(late.state, &[current]);
  let Ok(done) = completed.state.at(0);
  assert_eq!(done.asking(), Ok(None));
  let Ok(completed_effects) = completed.effects();
  assert!(
    completed_effects
      .iter()
      .any(|effect| matches!(effect, DownloadsEffect::Retain(_)))
  );

  let Ok(duplicate) = run_from::<Downloads>(completed.state.clone(), &[stale]);
  assert_eq!(duplicate.state, completed.state);
  let Ok(duplicate_effects) = duplicate.effects();
  assert!(duplicate_effects.is_empty());

  Ok(())
}

#[test]
fn clearing_one_tab_revokes_both_attempts_and_leaves_the_other_tab_running() {
  let Ok(start) = search(0, Kind::Sound);
  let Ok(film) = typed(1, "film");
  let Ok(video) = search(1, Kind::Film);
  let Ok(song) = typed(0, "song");
  let Ok(started) = run::<Downloads>(
    &(),
    &[film, video, song.clone(), start.clone(), start.clone()],
  );
  let Ok(other) = started.state.at(1);
  let back = DownloadsEvent::Back { tab: 0 };
  let Ok(cancelled) = run_from::<Downloads>(started.state, &[back]);
  let Ok(effects) = cancelled.effects();
  assert!(effects.contains(&DownloadsEffect::Cancel {
    tab: 0,
    id: SearchId(2),
  }));
  let Ok(cleared) = cancelled.state.at(0);
  assert_eq!(cleared.asking(), Ok(None));
  let Ok(retried) = run_from::<Downloads>(cancelled.state, &[song, start]);
  let Ok(first) = landed(0, SearchId(1), "song");
  let Ok(late) = run_from::<Downloads>(
    retried.state.clone(),
    &[
      first,
      DownloadsEvent::Landed {
        tab: 0,
        id: SearchId(2),
        result: Err(SearchFailure::InvalidReply),
      },
    ],
  );
  assert_eq!(late.state, retried.state);
  let Ok(ignored) = late.effects();
  assert!(ignored.is_empty());
  assert_eq!(late.state.at(1), Ok(other.clone()));
  let Ok(current) = landed(0, SearchId(3), "song");
  let Ok(done) = run_from::<Downloads>(late.state, &[current]);
  assert_eq!(done.state.at(1), Ok(other));
  let Ok(delivered) = done.effects();
  assert!(matches!(
    delivered.as_slice(),
    [DownloadsEffect::Retain(_), DownloadsEffect::Refresh]
  ));
}

#[test]
fn a_failed_search_clears_progress_and_can_be_retried() -> Result<(), Box<dyn Error>> {
  let Ok(typed) = typed(0, "song");
  let Ok(search) = search(0, Kind::Sound);
  let trace = run::<Downloads>(
    &(),
    &[
      typed,
      search.clone(),
      DownloadsEvent::Landed {
        tab: 0,
        id: SearchId(1),
        result: Err(SearchFailure::InvalidReply),
      },
    ],
  )?;
  let tab = trace.state.at(0)?;
  assert_eq!(tab.asking(), Ok(None));
  assert!(tab.result.is_some_and(|looked| !looked.fault.is_empty()));
  let effects = trace.on(2)?;
  assert_eq!(effects, Some([DownloadsEffect::Refresh].as_slice()));

  let retry = run_from::<Downloads>(trace.state, &[search])?;
  let retried = retry.state.at(0)?;
  let Ok(pending) = retried.asking();
  assert_eq!(pending.map(|query| query.id), Some(SearchId(2)));

  Ok(())
}

#[test]
fn the_scoped_finder_returns_its_result_without_touching_the_shared_cache()
-> Result<(), Box<dyn Error>> {
  let area = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("finder-reply"),
  )?;
  let result = check_finder(&area);
  LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
    &area,
  ))?;
  result
}

fn prepare_finder(area: &std::path::Path) -> Result<(), Box<dyn Error>> {
  use std::{fs, os::unix::fs::PermissionsExt};
  let stub = area.join("yt-dlp");
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_permissions(
    &stub,
    b"#!/bin/sh\nprintf '%s\\n' '{\"entries\":[]}'\n",
    fs::Permissions::from_mode(0o700),
  ))?;
  LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_directory(
    &area.join("scratch"),
  ))?;
  Ok(())
}

fn check_finder(area: &std::path::Path) -> Result<(), Box<dyn Error>> {
  prepare_finder(area)?;
  let cache = area.join("cache");
  let Ok(cached) = console_application_downloads::store::found_at(&cache, Kind::Sound);
  let _initial = finder_output(area, &cache, &["--audio", "--", "old"])?;
  let before = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(&cached),
  )?;

  let scratch = area.join("scratch");

  let scratch_2 = scratch.to_str().ok_or("scratch path is not UTF-8")?;
  let report = finder_output(
    area,
    &cache,
    &["--audio", "--report", scratch_2, "--", "new"],
  )?;
  check_scoped_result(cached, before, report)
}

fn finder_output(
  area: &std::path::Path,
  cache: &std::path::Path,
  args: &[&str],
) -> Result<Vec<u8>, Box<dyn Error>> {
  let output = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) =
        console_device_external_programs::command_for(env!("CARGO_BIN_EXE_downloads-find"));
      prepared_command
    }
    .env("PATH", area)
    .env("XDG_CACHE_HOME", cache)
    .args(args),
  )?;
  output
    .status
    .success()
    .then_some(())
    .ok_or_else(|| format!("finder failed for {args:?}: {output:?}"))?;
  Ok(output.stdout)
}

#[cfg(test)]
fn check_scoped_result(
  cached: std::path::PathBuf,
  before: String,
  stdout: Vec<u8>,
) -> Result<(), Box<dyn Error>> {
  let text = String::from_utf8(stdout)?;
  let Ok(looked) = console_application_downloads::looking::parse(&text);
  assert_eq!(looked.asked, "new");
  let after = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(cached),
  )?;
  assert_eq!(after, before);

  Ok(())
}

#[test]
fn three_attempts_tolerate_repeated_and_out_of_order_replies() -> Result<(), Never> {
  use console_core_state_machine::exploration::{Cases, Contract, Verdict, generate};

  let model = Contract::<Downloads, _> {
    input: &(),
    check: search_contract,
  };
  let input = typed(0, "song")?;
  let start = search(0, Kind::Sound)?;
  let replies = [1, 2, 3].map(|attempt| {
    let Ok(reply) = landed(0, SearchId(attempt), "song");
    reply
  });

  let prefix = [input, start.clone(), start.clone(), start];
  let cases = Cases {
    depth: 4,
    samples: 100,
    replays: 64,
  };
  let Ok(verdict) = generate(&model, &prefix, &replies, cases);
  assert_eq!(verdict, Verdict::Sampled(81));

  Ok(())
}
