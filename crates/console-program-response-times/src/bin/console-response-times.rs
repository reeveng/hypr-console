//! What the machine has been like to wait for.
//!
//!     console-response-times              the last few thousand waits
//!     console-response-times --last 50    the last fifty
//!     console-response-times --all        every one the store holds
//!     console-response-times --raw        the lines themselves, for something else to read
//!     console-response-times --interactions   latency distributions and missed deadlines
//!     console-response-times --hotspots   operations and phases by cumulative time
//!     console-response-times --searches   Files searches linked to their result frames as JSONL
//!
//! The store is a line per thing waited for and it is meant to be read by
//! anything -- `jq`, a spreadsheet, a script someone writes once. This is the
//! reading that should not have to be written twice: which surface is slow,
//! which stretch of it is the slow one, and whether the worst of them is worth
//! chasing or is one opening from a boot.
//!
//! It reads a line at a time and holds a window rather than a file, because the
//! store is kept now: it is allowed to grow to ten gigabytes, and a program
//! that answers *how has this week been* by loading the year into memory is a
//! program that stops answering. `WINDOW` is the default and `--all` is there
//! for whoever wants the year and has the memory for it.

use console_core_arithmetic::WithinLimitsAdd;
use std::collections::VecDeque;
use std::fs::File;
use std::io::BufReader;
use std::process::ExitCode;

use console_core_arguments::{
  Command, CommandLine, Flag, NoSubcommand, Operands, Presence, Reason, Takes, ValidationError,
};
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_device_locations::LocalPlaces;
use console_program_response_times::{line, observation, summary, where_};

const LAST: Flag = Flag {
  spelling: "--last",
  takes: Takes::Value("N"),
  about: "the last N waits rather than the last few thousand",
};

const ALL: Flag = Flag {
  spelling: "--all",
  takes: Takes::None,
  about: "every wait the store holds",
};

const RAW: Flag = Flag {
  spelling: "--raw",
  takes: Takes::None,
  about: "the lines themselves, for something else to read",
};

const FILE: Flag = Flag {
  spelling: "--file",
  takes: Takes::Value("PATH"),
  about: "read the waits somewhere other than the store",
};

const SEARCHES: Flag = Flag {
  spelling: "--searches",
  takes: Takes::None,
  about: "write Files searches and their matching presentation as JSONL",
};

const INTERACTIONS: Flag = Flag {
  spelling: "--interactions",
  takes: Takes::None,
  about: "measured interaction and opening stages, percentiles and 1 ms misses",
};

const HOTSPOTS: Flag = Flag {
  spelling: "--hotspots",
  takes: Takes::None,
  about: "rank waits and their phases by cumulative time, with late frames listed separately",
};

const AGAINST: Flag = Flag {
  spelling: "--against",
  takes: Takes::Value("PATH"),
  about: "compare interactions or hotspots with the same window of a baseline journal",
};

const COMMAND: Command = Command {
  name: "console-response-times",
  about: "what the machine has been like to wait for",
  flags: &[LAST, ALL, RAW, FILE, SEARCHES, INTERACTIONS, HOTSPOTS, AGAINST],
  operands: Operands::None,
};

const WINDOW: u32 = 20_000;

fn main() -> ExitCode {
  match console_operating_system_signals::restore_default(console_operating_system_signals::Signal::PIPE) {
    Ok(()) => {}
    Err(fault) => eprintln!(
      "console-response-times: a closed pipe will be an error rather than an ending: {fault}"
    ),
  }

  let asked: Vec<String> = std::env::args().skip(1).collect();
  let line = match console_core_arguments::read(&COMMAND, &asked) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };
  let Ok(exit) = report(&line);
  exit
}

enum Report {
  Raw,
  Searches,
  Summary,
}

fn report(line: &CommandLine<NoSubcommand>) -> Result<ExitCode, Never> {
  let window = match window(line) {
    Ok(window) => window,
    Err(refusal) => {
      let Ok(code) = refusal.print();
      return Ok(ExitCode::from(code));
    }
  };
  let Ok(file) = line.value(FILE);
  let Ok(store) = LocalPlaces::run(where_());
  let at = match file.map(std::path::PathBuf::from).or(store) {
    Some(path) => path,
    None => {
      eprintln!("console-response-times: nothing says where a wait would be written");
      return Ok(ExitCode::FAILURE);
    }
  };
  show_report(line, &at, window)
}

fn show_report(
  line: &CommandLine<NoSubcommand>,
  at: &std::path::Path,
  window: Option<u32>,
) -> Result<ExitCode, Never> {
  let Ok(interactions) = line.presence(INTERACTIONS);
  let Ok(hotspots) = line.presence(HOTSPOTS);
  let Ok(baseline) = line.value(AGAINST);
  let against = baseline.map(std::path::Path::new);

  match (hotspots, interactions, against) {
    (Presence::Present, Presence::Present, Some(_) | None) => {
      let Ok(refusal) = line.refusal(Reason::ExtraArgument(HOTSPOTS.spelling.to_string()));
      let Ok(code) = refusal.print();
      return Ok(ExitCode::from(code));
    }
    (Presence::Present, Presence::Absent, Some(_) | None) => {
      return comparison(at, against, window, summary::hotspots, |current, before| {
        match before {
          Some(old) => print!("baseline\n{old}\ncurrent\n{current}"),
          None => print!("{current}"),
        }

        Ok(())
      });
    }
    (Presence::Absent, Presence::Present, Some(_) | None)
    | (Presence::Absent, Presence::Absent, Some(_)) => {
      return comparison(
        at,
        against,
        window,
        console_program_response_times::interaction::summarize,
        |snapshot, before| {
          let Ok(table) = snapshot.report(before);
          print!("{table}");
          Ok(())
        },
      );
    }
    (Presence::Absent, Presence::Absent, None) => {}
  }

  let Ok(raw) = line.presence(RAW);
  let Ok(searches) = line.presence(SEARCHES);
  let Ok(mode) = Report::selected(raw, searches);
  let Ok(()) = mode.show(at, window);
  Ok(ExitCode::SUCCESS)
}

fn comparison<Snapshot>(
  at: &std::path::Path,
  against: Option<&std::path::Path>,
  window: Option<u32>,
  summarize: fn(&[line::Entry]) -> Result<Snapshot, Never>,
  show: fn(&Snapshot, Option<&Snapshot>) -> Result<(), Never>,
) -> Result<ExitCode, Never> {
  let read = |path: &std::path::Path| {
    let store = LocalFiles::run(filesystem::open_read_only(path))?;
    let Ok((kept, _)) = read_lines(store, window);
    let Ok(entries) = decoded(kept);
    let Ok(summary) = summarize(&entries);
    Ok::<_, std::io::Error>(summary)
  };

  match read(at).and_then(|snapshot| {
    against
      .map(read)
      .transpose()
      .map(|before| (snapshot, before))
  }) {
    Ok((snapshot, before)) => {
      let Ok(()) = show(&snapshot, before.as_ref());
      Ok(ExitCode::SUCCESS)
    }
    Err(fault) => {
      eprintln!("cannot read timing journal: {fault}");
      Ok(ExitCode::FAILURE)
    }
  }
}

impl Report {
  fn selected(raw: Presence, searches: Presence) -> Result<Self, Never> {
    Ok(match (raw, searches) {
      (Presence::Present, Presence::Present | Presence::Absent) => Self::Raw,
      (Presence::Absent, Presence::Present) => Self::Searches,
      (Presence::Absent, Presence::Absent) => Self::Summary,
    })
  }

  fn show(self, at: &std::path::Path, window: Option<u32>) -> Result<(), Never> {
    let store = match LocalFiles::run(filesystem::open_read_only(at)) {
      Ok(file) => file,
      Err(_unreadable) => {
        println!("nothing waited for yet: {}", at.display());
        return Ok(());
      }
    };
    let Ok((kept, whole)) = read_lines(store, window);

    match self {
      Self::Raw => raw_lines(kept),
      Self::Searches => {
        let Ok(entries) = decoded(kept);
        searches(&entries)
      }
      Self::Summary => {
        let Ok(shown) = fitted::<_, u64>(kept.len());
        let Ok(entries) = decoded(kept);
        summarize(at, entries, (whole, shown))
      }
    }
  }
}

fn raw_lines(kept: VecDeque<String>) -> Result<(), Never> {
  for said in kept {
    println!("{said}");
  }

  Ok(())
}

fn decoded(kept: VecDeque<String>) -> Result<Vec<line::Entry>, Never> {
  Ok(
    kept
      .into_iter()
      .flat_map(|said| {
        let Ok(entry) = line::read(&said);
        entry
      })
      .collect(),
  )
}

fn searches(entries: &[line::Entry]) -> Result<(), Never> {
  let Ok(pairs) = observation::presented_searches(entries);

  for pair in pairs {
    let Ok(search) = line::serialize(pair.search);
    let frame = match pair.presentation {
      Some(presented) => {
        let Ok(said) = line::serialize(presented);

        said
      }
      None => "null".to_owned(),
    };
    println!(
      "{{\"search\":{},\"presentation\":{}}}",
      search.trim_end(),
      frame.trim_end()
    );
  }

  Ok(())
}

fn summarize(
  at: &std::path::Path,
  entries: Vec<line::Entry>,
  (whole, shown): (u64, u64),
) -> Result<(), Never> {
  match entries.len() {
    0 => {
      println!("nothing readable in {}", at.display());
      return Ok(());
    }
    1.. => {}
  }

  match whole.checked_sub(shown) {
    Some(1..) => println!(
      "the last {} waits of {whole}. --all reads the rest\n",
      shown
    ),
    Some(0) | None => {}
  }

  let Ok(gathered) = summary::about(&entries);

  for about in gathered {
    let Ok(said) = summary::summarize(&about);

    print!("{said}");
  }

  Ok(())
}

fn window(line: &CommandLine<NoSubcommand>) -> Result<Option<u32>, ValidationError> {
  let last = line.parsed::<u32>(LAST)?;
  let Ok(all) = line.presence(ALL);

  match (last, all) {
    (Some(many), Presence::Absent) => Ok(Some(many)),
    (None, Presence::Absent) => Ok(Some(WINDOW)),
    (None, Presence::Present) => Ok(None),
    (Some(_many), Presence::Present) => {
      let Ok(refusal) = line.refusal(Reason::ExtraArgument(ALL.spelling.to_string()));

      Err(refusal)
    }
  }
}

fn read_lines(store: File, window: Option<u32>) -> Result<(VecDeque<String>, u64), Never> {
  let mut kept: VecDeque<String> = VecDeque::new();
  let mut whole: u64 = 0;

  let Ok(lines) = console_core_bounded_reads::text_lines(BufReader::new(store), 65_536);

  for said in lines {
    let said_3 = match said {
      Ok(said_2) => said_2,
      Err(_the_read_failed) => continue,
    };

    whole = whole.within_limits_add(1);
    kept.push_back(said_3);

    match window {
      Some(many) => {
        let Ok(()) = read_many(&mut kept, many);
      }
      None => {}
    }
  }

  Ok((kept, whole))
}

fn read_many(kept: &mut VecDeque<String>, many: u32) -> Result<(), Never> {
  let Ok(many_2) = index(many);

  match ::core::cmp::PartialOrd::partial_cmp(&(kept.len()), &(many_2)) {
    Some(::core::cmp::Ordering::Greater) => {
      let _ = kept.pop_front();
    }
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
  }

  Ok(())
}
