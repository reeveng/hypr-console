//! Search completions interleaved while the real downloads machine is running.

use console_core_atomic_writes::LocalFiles;
use console_core_iteration::reject::*;
use std::error::Error;

use console_application_downloads::looking::Looked;
use console_application_downloads::standing::{
  Downloads, DownloadsEffect, DownloadsEvent, SearchFailure, SearchId,
};
use console_application_downloads::store::Kind;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Observation, Service, interleavings, run, run_from, verify,
};
use console_program_contract::{Effect, Event};

fn typed(tab: u32, word: &str) -> Result<Event<DownloadsEvent>, Never> {
  Ok(Event::Custom(DownloadsEvent::Typed {
    tab,
    word: word.to_string(),
  }))
}

fn search(tab: u32, kind: Kind) -> Result<Event<DownloadsEvent>, Never> {
  Ok(Event::Custom(DownloadsEvent::LookFor { tab, kind }))
}

fn landed(tab: u32, id: SearchId, asked: &str) -> Result<Event<DownloadsEvent>, Never> {
  Ok(Event::Custom(DownloadsEvent::Landed {
    tab,
    id,
    result: Ok(Looked {
      asked: asked.to_string(),
      ..Looked::default()
    }),
  }))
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
  let expected = match event {
    Event::Custom(DownloadsEvent::Landed { tab, id, result }) => {
      let Ok(prior) = before.at(*tab);
      let Ok(current) = after.at(*tab);

      match prior.asking.reject(|pending| pending.id != *id) {
        Some(query) => {
          current
            .asking
            .is_none()
            .then_some(())
            .ok_or(Violation::WrongResult)?;
          let stored = current.result.ok_or(Violation::WrongResult)?;
          (stored.asked == query.word)
            .then_some(())
            .ok_or(Violation::WrongResult)?;

          completion(result, stored)?
        }
        None => {
          (before == after)
            .then_some(())
            .ok_or(Violation::StaleChange)?;
          Vec::new()
        }
      }
    }
    Event::Custom(DownloadsEvent::LookFor { tab, kind }) => {
      let Ok(prior) = before.at(*tab);
      let Ok(current) = after.at(*tab);
      let query = current.asking.ok_or(Violation::MissingSearch)?;
      let mut launches = vec![Effect::Custom(DownloadsEffect::Refresh)];

      match prior.asking {
        Some(previous) => {
          (previous.id != query.id)
            .then_some(())
            .ok_or(Violation::ReusedIdentity)?;
          launches.push(Effect::Custom(DownloadsEffect::Cancel {
            tab: *tab,
            id: previous.id,
          }));
        }
        None => {}
      }

      let launch = DownloadsEffect::Search {
        tab: *tab,
        kind: *kind,
        query,
      };
      let Ok(services) = launch.services();
      (services == [Service::Process, Service::Panels])
        .then_some(())
        .ok_or(Violation::WrongServices)?;
      launches.push(Effect::Custom(launch));
      launches
    }
    Event::Custom(DownloadsEvent::Typed { .. }) => {
      vec![Effect::Custom(DownloadsEffect::Replace(0))]
    }
    Event::Custom(
      DownloadsEvent::Offered { .. } | DownloadsEvent::Chose { .. } | DownloadsEvent::Back { .. },
    )
    | Event::Opened
    | Event::Modified(_)
    | Event::Tick(_, _)
    | Event::Replied(_)
    | Event::Written(_)
    | Event::Chosen(_)
    | Event::Stopping => return Err(Violation::UnexpectedRequest),
  };

  (effects == expected)
    .then_some(())
    .ok_or(Violation::UnexpectedEffects)
}

fn completion(
  result: &Result<Looked, SearchFailure>,
  stored: Looked,
) -> Result<Vec<Effect<DownloadsEffect>>, Violation> {
  let refresh = Effect::Custom(DownloadsEffect::Refresh);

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
      Ok(vec![Effect::Custom(retained), refresh])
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

    assert_eq!(song.asking, None, "{requests:?}");
    assert_eq!(film.asking, None, "{requests:?}");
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
  let failed = Event::Custom(DownloadsEvent::Landed {
    tab: 0,
    id: SearchId(2),
    result: Err(SearchFailure::InvalidReply),
  });
  let stale = [old.clone(), old];
  let input = typed(0, "song")?;

  check_stale(&start, current, failed, &stale, &input)
}

#[cfg(test)]
fn check_stale(
  start: &Event<DownloadsEvent>,
  current: Event<DownloadsEvent>,
  failed: Event<DownloadsEvent>,
  stale: &[Event<DownloadsEvent>; 2],
  input: &Event<DownloadsEvent>,
) -> Result<(), Box<dyn Error>> {
  for replies in [[current.clone(), failed.clone()], [failed, current]] {
    let schedules = interleavings(&[stale, &replies], 6)?;

    for delivery in schedules {
      let mut requests = vec![input.clone(), start.clone(), start.clone()];
      requests.extend(delivery);
      let state = verify::<Downloads, _>(&(), &requests, search_contract)
        .map_err(|fault| format!("{fault:?} during {requests:?}"))?;
      let tab = state.at(0)?;
      assert_eq!(tab.asking, None);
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
  assert!(effects.contains(&Effect::Custom(DownloadsEffect::Cancel {
    tab: 0,
    id: SearchId(1)
  })));

  let Ok(late) = run_from::<Downloads>(started.state, std::slice::from_ref(&stale));
  let Ok(tab) = late.state.at(0);
  assert_eq!(tab.asking.map(|query| query.id), Some(SearchId(2)));
  assert_eq!(tab.result, None);
  let Ok(late_effects) = late.effects();
  assert!(late_effects.is_empty());

  let Ok(completed) = run_from::<Downloads>(late.state, &[current]);
  let Ok(done) = completed.state.at(0);
  assert_eq!(done.asking, None);
  let Ok(completed_effects) = completed.effects();
  assert!(
    completed_effects
      .iter()
      .any(|effect| matches!(effect, Effect::Custom(DownloadsEffect::Retain(_))))
  );

  let Ok(duplicate) = run_from::<Downloads>(completed.state.clone(), &[stale]);
  assert_eq!(duplicate.state, completed.state);
  let Ok(duplicate_effects) = duplicate.effects();
  assert!(duplicate_effects.is_empty());

  Ok(())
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
      Event::Custom(DownloadsEvent::Landed {
        tab: 0,
        id: SearchId(1),
        result: Err(SearchFailure::InvalidReply),
      }),
    ],
  )?;
  let tab = trace.state.at(0)?;
  assert_eq!(tab.asking, None);
  assert!(tab.result.is_some_and(|looked| !looked.fault.is_empty()));
  let effects = trace.on(2)?;
  assert_eq!(
    effects,
    Some([Effect::Custom(DownloadsEffect::Refresh)].as_slice())
  );

  let retry = run_from::<Downloads>(trace.state, &[search])?;
  let retried = retry.state.at(0)?;
  assert_eq!(retried.asking.map(|query| query.id), Some(SearchId(2)));

  Ok(())
}

#[test]
fn the_scoped_finder_returns_its_result_without_touching_the_shared_cache()
-> Result<(), Box<dyn Error>> {
  use std::{fs, os::unix::fs::PermissionsExt};

  let area = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("finder-reply"),
  )?;
  let stub = area.join("yt-dlp");
  LocalFiles::run(console_core_atomic_writes::whole_with_permissions(
    &stub,
    b"#!/bin/sh\nprintf '%s\\n' '{\"entries\":[]}'\n",
    fs::Permissions::from_mode(0o700),
  ))?;
  let cache = area.join("cache");
  let output = |args: &[&str]| {
    console_program_lifetime::Effect::run(
      console_program_lifetime::capture_output(),
      {
        let Ok(prepared_command) =
          console_core_external_programs::command_for(env!("CARGO_BIN_EXE_downloads-find"));
        prepared_command
      }
      .env("PATH", &area)
      .env("XDG_CACHE_HOME", &cache)
      .args(args),
    )
  };
  let Ok(cached) = console_application_downloads::store::found_at(&cache, Kind::Sound);
  let old = output(&["--audio", "--", "old"])?;
  assert!(old.status.success());
  let before = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(&cached),
  )?;

  let scratch = area.join("scratch");
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_directory(&scratch),
  )?;
  let scratch_2 = scratch.to_str().ok_or("scratch path is not UTF-8")?;
  let result = output(&["--audio", "--report", scratch_2, "--", "new"])?;
  assert!(result.status.success(), "{result:?}");
  let stdout = String::from_utf8(result.stdout)?;
  check_scoped_result(cached, before, &stdout)
}

#[cfg(test)]
fn check_scoped_result(
  cached: std::path::PathBuf,
  before: String,
  stdout: &str,
) -> Result<(), Box<dyn Error>> {
  let looked = console_application_downloads::looking::parse(stdout)?;
  assert_eq!(looked.asked, "new");
  let after = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(cached),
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
