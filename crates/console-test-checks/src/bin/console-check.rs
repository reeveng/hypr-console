//! Everything this desktop has grown, tried again, oldest first.
//!
//! ```text
//! console-check                           here, against the emulator
//! console-check --list                    what there is, and what each is
//! console-check brightness                only the checks about that
//! console-check --stage device --dry-run  what it would do to the device
//! console-check --stage device --yes      do it
//! console-check --stage device --yes --all   every check written for it
//! console-check --stage device --yes architecture   compare the device with the saved map
//! ```
//!
//! The device is the last stage and it is someone's machine. Nothing is sent to
//! it without --yes, and --dry-run prints every command first so it can be read
//! before it is run. The pressing goes through InputPlumber's own SendEvent,
//! which is how the hardware's own buttons arrive, so nothing is created on the
//! device and nothing is left behind if this stops halfway.
//!
//! It is someone's machine in the other sense too, so the run gives it back
//! the way it found it. What was true before the first press -- the workspace,
//! the brightness, the volume, the profile -- is read once and put back after
//! the last check, along with anything the run opened, and the last line says
//! what was handed back. Ctrl-C is answered rather than fatal for the same
//! reason: a run stopped halfway is the one that would otherwise leave the
//! most behind. See `console_test_stages::putting_back`.
//!
//! Here, every check is a handheld of its own with nothing on it but the
//! emulator, so they run at once, one per core, through `console_operating_system_workers`,
//! and are said in the order they were asked for once the last has answered.
//! The desktop and the device are one screen each and are taken a check at a
//! time.
//!
//! The device is also the slow stage, and most of what is written for it was already
//! answered here a second earlier. So asked for nothing in particular, the
//! machine is asked only what nothing else can answer, and says of the rest
//! where it was answered instead. --all is the whole tier for when the answer
//! wanted is about the hardware rather than the desktop. Naming a check is
//! asking for it: `--stage device brightness` runs brightness there whatever
//! the emulator thinks.
//!
//! Every check that ran, on every stage, is also a line in the waits store --
//! who is `check`, what is its name, with the stage and how it went -- so a
//! check that has been getting slower, or one whose passing follows how long it
//! happened to take, can be found in the history rather than on the day it
//! blocks a deploy. A skipped check did not run, so it writes nothing.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::ElapsedTime;
use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::sync::Mutex;

use console_core_arguments::{Command, Flag, Operands, Presence, Takes, ValidationError};
use console_core_never::Never;
use console_core_time::{Duration, monotonic_time};
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_program_response_times::{LocalTiming, Note, Wait, Waiting};
use console_test_checks::{CHECKS, Unchecked, select};
use console_test_stages::checking::{self, Check, How, Stage};
use console_test_stages::desktop::Desktop;
use console_test_stages::device::{self, Device, DryRun};
use console_test_stages::here::Here;
use console_test_stages::lasting::{self, Ahead};
use console_test_stages::putting_back;
use console_test_stages::stopping::{self, Stop};
use console_test_stages::watching;
use console_operating_system_waiting::clock::SystemMonotonicClock;

const NONE_OF_THEM: u32 = 0;

const HERE: &str = "here";

const DESKTOP: &str = "desktop";

const DEVICE: &str = "device";

struct Arguments {
  only: Vec<String>,
  stage: String,
  list: Presence,
  dry_run: bool,
  yes: bool,
  all: bool,
}

const LIST: Flag = Flag {
  spelling: "--list",
  takes: Takes::None,
  about: "what there is, and what each is",
};

const STAGE: Flag = Flag {
  spelling: "--stage",
  takes: Takes::Value("STAGE"),
  about: "where they run: here, desktop or device",
};

const DRY_RUN: Flag = Flag {
  spelling: "--dry-run",
  takes: Takes::None,
  about: "print every command the device would be sent, and send none",
};

const YES: Flag = Flag {
  spelling: "--yes",
  takes: Takes::None,
  about: "the device is somebody's, and this is them saying yes",
};

const ALL: Flag = Flag {
  spelling: "--all",
  takes: Takes::None,
  about: "every check written for the device, not only what nothing else can answer",
};

const COMMAND: Command = Command {
  name: "console-check",
  about: "Everything this desktop has grown, tried again, oldest first.",
  flags: &[LIST, STAGE, DRY_RUN, YES, ALL],
  operands: Operands::Any("CHECK"),
};

fn parse_arguments<W: AsRef<str>>(words: &[W]) -> Result<Arguments, ValidationError> {
  let line = console_core_arguments::read(&COMMAND, words)?;
  let Ok(only) = line.operands();
  let Ok(stage) = line.value(STAGE);
  let Ok(list) = line.presence(LIST);
  let Ok(dry_run) = line.presence(DRY_RUN);
  let Ok(yes) = line.presence(YES);
  let Ok(all) = line.presence(ALL);

  Ok(Arguments {
    only: only.to_vec(),
    stage: match stage {
      Some(stage_2) => stage_2.to_string(),
      None => HERE.to_string(),
    },
    list,
    dry_run: dry_run == Presence::Present,
    yes: yes == Presence::Present,
    all: all == Presence::Present,
  })
}

struct Ansi {
  green: &'static str,
  red: &'static str,
  dim: &'static str,
  yellow: &'static str,
  off: &'static str,
}

const COLORED: Ansi = Ansi {
  green: "\x1b[32m",
  red: "\x1b[31m",
  dim: "\x1b[2m",
  yellow: "\x1b[33m",
  off: "\x1b[0m",
};
const PLAIN: Ansi = Ansi {
  green: "",
  red: "",
  dim: "",
  yellow: "",
  off: "",
};

enum OutputStyle {
  Colored,
  Plain,
}

impl From<bool> for OutputStyle {
  fn from(terminal: bool) -> Self {
    match terminal {
      true => Self::Colored,
      false => Self::Plain,
    }
  }
}

impl Ansi {
  fn mark(&self, how: &How) -> Result<String, Never> {
    let (color, said) = match how {
      How::Ok => (self.green, "ok"),
      How::Failed(_) => (self.red, "failed"),
      How::Skipped(_) => (self.dim, "skipped"),
      How::Would => (self.yellow, "would run"),
    };
    Ok(format!("{color}{said:<9}{}", self.off))
  }
}

fn main() -> std::process::ExitCode {
  let Ok(ink) = ink_of();
  let words: Vec<String> = std::env::args().skip(1).collect();

  match parse_arguments(&words) {
    Ok(asked) => match run(asked, &ink) {
      Ok(code) => code,
      Err(why) => {
        eprintln!("{why}");

        std::process::ExitCode::FAILURE
      }
    },
    Err(refusal) => {
      let Ok(code) = refusal.print();

      std::process::ExitCode::from(code)
    }
  }
}

fn ink_of() -> Result<Ansi, Never> {
  Ok(match OutputStyle::from(std::io::stdout().is_terminal()) {
    OutputStyle::Colored => COLORED,
    OutputStyle::Plain => PLAIN,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tier {
  Whole,
  WhatNothingElseCanAnswer,
}

impl From<bool> for Tier {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Whole,
      false => Self::WhatNothingElseCanAnswer,
    }
  }
}

fn spared(check: &Check, tier: Tier) -> Result<Option<Stage>, Never> {
  Ok(match tier {
    Tier::Whole => None,
    Tier::WhatNothingElseCanAnswer => {
      let Ok(spared) = check.without_the_device();

      spared
    }
  })
}

fn say(
  counted: &mut BTreeMap<&'static str, u32>,
  ink: &Ansi,
  check: &Check,
  how: How,
) -> Result<(), Never> {
  let Ok(name) = how.name();
  let Ok(why) = how.why();

  let tally = counted.entry(name).or_insert(0);
  *tally = tally.within_limits_add(1);

  let aside = match why.len() {
    0 => String::new(),
    1.. => format!("{}{why}{}", ink.dim, ink.off),
  };
  let Ok(mark) = ink.mark(&how);

  println!("{:<28} {mark} {aside}", check.name);

  Ok(())
}

fn kept_up(host: &str, touching: DryRun) -> Result<Option<console_operating_system_sleep_inhibition::Staying>, Never> {
  let asked = match touching {
    DryRun::Pretend => return Ok(None),
    DryRun::Really => console_operating_system_sleep_inhibition::LocalInhibitor::run(console_deployment_heartbeat::taking_on(
      host,
      console_operating_system_sleep_inhibition::InhibitReason::FromChecking,
    )),
  };
  let Ok(asked_2) = asked;

  Ok(match asked_2 {
    console_operating_system_sleep_inhibition::InhibitResult::Acquired(staying) => Some(staying),
    console_operating_system_sleep_inhibition::InhibitResult::Failed(said) => {
      eprintln!("console-check: {said}");

      None
    }
  })
}

struct DevicePass<'a, 'b> {
  stage: &'a mut Device<'b>,
  watch: &'a Mutex<watching::Watching>,
  ordered: Vec<&'static Check>,
  ahead: &'a mut Ahead,
  lengths: &'a mut lasting::Lengths,
  counted: &'a mut BTreeMap<&'static str, u32>,
  ink: &'a Ansi,
}

enum Keep {
  Going,
  Stop,
}

fn check_with_progress(pass: &mut DevicePass<'_, '_>) -> Result<(u32, Vec<String>), Never> {
  let drawing = watching::while_drawing(pass.watch, pass, press_all);
  let Ok((result, drawing_fault)) = watching::LocalDrawing::run(drawing);
  let Ok(()) = note_drawing(drawing_fault);

  result
}

fn note_drawing(drawing_fault: Option<watching::DrawingFault>) -> Result<(), Never> {
  match drawing_fault {
    Some(watching::DrawingFault::Start(fault)) => {
      eprintln!("console-check: could not start terminal progress: {fault}");

      Ok(())
    }
    Some(watching::DrawingFault::Panic(fault)) => {
      eprintln!("console-check: the terminal progress worker {fault}");

      Ok(())
    }
    None => Ok(()),
  }
}

struct Tally {
  passed_count: u32,
  failed_names: Vec<String>,
}

fn press_all(pass: &mut DevicePass<'_, '_>) -> Result<(u32, Vec<String>), Never> {
  let ordered = std::mem::take(&mut pass.ordered);
  let mut tally = Tally {
    passed_count: 0,
    failed_names: Vec::new(),
  };

  for check in ordered {
    let Ok(keep) = one_device_check(pass, check, &mut tally);

    match keep {
      Keep::Going => {}
      Keep::Stop => break,
    }
  }

  Ok((tally.passed_count, tally.failed_names))
}

fn one_device_check(
  pass: &mut DevicePass<'_, '_>,
  check: &'static Check,
  tally: &mut Tally,
) -> Result<Keep, Never> {
  let Ok(()) = watching::on(pass.watch, pass.ahead, check.name);
  let Ok(()) = watching::show_progress(pass.stage, pass.ahead, check.name);
  let Ok(started) = SystemMonotonicClock::run(monotonic_time());
  let Ok(timing) = timing(check);
  let Ok(how) = checking::device(check, pass.stage);
  let Ok(()) = timed(timing, DEVICE, &how);
  let Ok(finished_at) = SystemMonotonicClock::run(monotonic_time());
  let took = finished_at.time_since_or_zero(started);
  let Ok(stop) = stopping::stop_state();

  match stop {
    Stop::Requested => {
      let Ok(()) = watching::quietly_handed(pass.watch, pass.counted, |final_tally| {
        let Ok(()) = say(
          final_tally,
          pass.ink,
          check,
          How::Skipped("stopped".to_string()),
        );
      });

      Ok(Keep::Stop)
    }
    Stop::No => {
      let Ok(()) = record_how(pass, check, how, took, tally);

      Ok(Keep::Going)
    }
  }
}

fn record_how(
  pass: &mut DevicePass<'_, '_>,
  check: &'static Check,
  how: How,
  took: Duration,
  tally: &mut Tally,
) -> Result<(), Never> {
  match &how {
    How::Ok => {
      let Ok(()) = pass.lengths.learned(check.name, took);
    }
    How::Failed(_) | How::Skipped(_) | How::Would => {}
  }

  let Ok(()) = pass.ahead.finished(took);
  let Ok(()) = tally_how(check, &how, tally);
  let Ok(()) = watching::quietly_handed(pass.watch, pass.counted, |reported| {
    let Ok(()) = say(reported, pass.ink, check, how);
  });

  Ok(())
}

fn tally_how(check: &'static Check, how: &How, tally: &mut Tally) -> Result<(), Never> {
  match how {
    How::Failed(_why) => tally.failed_names.push(check.name.to_string()),
    How::Ok => tally.passed_count = tally.passed_count.within_limits_add(1),
    How::Skipped(_) | How::Would => {}
  }

  Ok(())
}

fn on_the_device(
  asked: &Arguments,
  checks: Vec<&'static Check>,
  ink: &Ansi,
  counted: &mut BTreeMap<&'static str, u32>,
) -> Result<(), Unchecked> {
  let Ok(touching) = on_the_device_touching(asked);
  let host = device::host()?;
  let stage = Device::new(&host, touching)?;
  let Ok(_kept_up) = kept_up(&host, touching);
  let tier = match Tier::from(asked.all) {
    Tier::Whole => Tier::Whole,
    Tier::WhatNothingElseCanAnswer => Tier::from(!asked.only.is_empty()),
  };
  let Ok(running) = kept_checks(checks, tier, ink, counted);

  device_run(
    stage,
    running,
    DeviceAsk {
      asked,
      ink,
      counted,
    },
  )
}

fn on_the_device_touching(asked: &Arguments) -> core::result::Result<DryRun, Never> {
  Ok(match RunMode::from(asked.dry_run) {
    RunMode::DryRun => DryRun::Pretend,
    RunMode::Apply => DryRun::Really,
  })
}

struct DeviceAsk<'a> {
  asked: &'a Arguments,
  ink: &'a Ansi,
  counted: &'a mut BTreeMap<&'static str, u32>,
}

fn kept_checks(
  checks: Vec<&'static Check>,
  tier: Tier,
  ink: &Ansi,
  counted: &mut BTreeMap<&'static str, u32>,
) -> Result<Vec<&'static Check>, Never> {
  let mut running: Vec<&'static Check> = Vec::new();

  for check in checks {
    let Ok(()) = keep_or_skip(check, tier, ink, counted, &mut running);
  }

  Ok(running)
}

fn keep_or_skip(
  check: &'static Check,
  tier: Tier,
  ink: &Ansi,
  counted: &mut BTreeMap<&'static str, u32>,
  running: &mut Vec<&'static Check>,
) -> Result<(), Never> {
  let Ok(spared) = spared(check, tier);

  match spared {
    Some(where_) => {
      let Ok(name) = where_.name();
      let Ok(()) = say(
        counted,
        ink,
        check,
        How::Skipped(format!("{name} answers this")),
      );

      Ok(())
    }
    None => {
      running.push(check);

      Ok(())
    }
  }
}

fn device_run(
  mut stage: Device<'_>,
  running: Vec<&'static Check>,
  ask: DeviceAsk<'_>,
) -> Result<(), Unchecked> {
  let Ok(mut lengths) = lasting::read_from(&mut stage);
  let Ok(ordered) = lengths.longest_first(&running);
  let Ok(mut ahead) = Ahead::of(&lengths, &ordered);
  let Ok(whole) = ahead.whole();
  let Ok(()) = say_about(whole, ask.ink);
  let Ok(()) = stopping::caught();
  let Ok(was) = observed_before(ask.asked, &mut stage, ask.ink);

  pressed_through(
    stage,
    ask,
    DevicePress {
      ordered,
      ahead: &mut ahead,
      lengths: &mut lengths,
      was,
    },
  )
}

struct DevicePress<'a> {
  ordered: Vec<&'static Check>,
  ahead: &'a mut Ahead,
  lengths: &'a mut lasting::Lengths,
  was: Option<putting_back::Found>,
}

fn say_about(whole: Option<Duration>, ink: &Ansi) -> Result<(), Never> {
  match whole {
    Some(whole_2) => {
      let Ok(about) = lasting::about(whole_2);
      println!("{}  about {about}{}", ink.dim, ink.off);

      Ok(())
    }
    None => Ok(()),
  }
}

fn observed_before(
  asked: &Arguments,
  stage: &mut Device<'_>,
  ink: &Ansi,
) -> Result<Option<putting_back::Found>, Never> {
  Ok(match RunMode::from(asked.dry_run) {
    RunMode::DryRun => None,
    RunMode::Apply => {
      let Ok(was) = putting_back::observe(stage);
      let Ok(silenced) = putting_back::silence(stage);
      let Ok(()) = sound_went_down(silenced, ink);

      Some(was)
    }
  })
}

fn sound_went_down(
  silenced: console_test_stages::device::Outcome,
  ink: &Ansi,
) -> Result<(), Never> {
  match silenced {
    console_test_stages::device::Outcome::Happened => Ok(()),
    console_test_stages::device::Outcome::RanOut => {
      println!(
        "{}the sound would not go down, so this run is heard{}",
        ink.dim, ink.off
      );

      Ok(())
    }
  }
}

fn pressed_through(
  mut device: Device<'_>,
  ask: DeviceAsk<'_>,
  press: DevicePress<'_>,
) -> Result<(), Unchecked> {
  let Ok(many) = console_core_number_conversion::fitted::<_, u32>(press.ordered.len());
  let Ok(starting) = watching::starting(many, press.ahead);
  let Ok(card) = watching::notify(&mut device, &starting);
  let Ok(began) = SystemMonotonicClock::run(monotonic_time());
  let Ok(watch_state) = watching::Watching::of(many, began);
  let watch = Mutex::new(watch_state);
  let mut stage = device;
  let Ok(()) = stage.set_watching(&watch);
  let Ok((passed, failed)) = check_with_progress(&mut DevicePass {
    stage: &mut stage,
    watch: &watch,
    ordered: press.ordered,
    ahead: press.ahead,
    lengths: press.lengths,
    counted: ask.counted,
    ink: ask.ink,
  });
  let Ok(()) = stopping::no_longer();
  let Ok(()) = put_back(&mut stage, &watch, ask.ink, press.was);
  let Ok(()) = watching::done_showing(&mut stage);
  let Ok(()) = lasting::keep(&mut stage, press.lengths);
  let Ok(finished_at) = SystemMonotonicClock::run(monotonic_time());
  let Ok(ended) = watching::ended(passed, &failed, finished_at.time_since_or_zero(began), card);
  let ::core::result::Result::Ok(_) = watching::notify(&mut stage, &ended);

  finish_stage(ask.asked, &mut stage, ask.ink)
}

fn put_back(
  stage: &mut Device<'_>,
  watch: &Mutex<watching::Watching>,
  ink: &Ansi,
  was: Option<putting_back::Found>,
) -> Result<(), Never> {
  match was {
    Some(was_2) => {
      let Ok(handed) = putting_back::back(stage, &was_2);
      let Ok(said) = putting_back::summarize(&handed);
      let Ok(()) = watching::quietly(watch, || {
        println!("{}{said}{}", ink.dim, ink.off);
      });

      Ok(())
    }
    None => Ok(()),
  }
}

fn finish_stage(asked: &Arguments, stage: &mut Device<'_>, ink: &Ansi) -> Result<(), Unchecked> {
  match RunMode::from(asked.dry_run) {
    RunMode::DryRun => {
      println!("\n{}it would have run:{}", ink.yellow, ink.off);
      let Ok(commands) = stage.done();

      for command in commands {
        println!("  {command}");
      }

      Ok(())
    }
    RunMode::Apply => {
      let Ok(()) = stage.close();

      Ok(())
    }
  }
}

fn here(check: &Check) -> Result<How, Unchecked> {
  let mut stage = Here::new()?;
  let Ok(timing) = timing(check);
  let Ok(how) = checking::here(check, &mut stage);
  let Ok(()) = timed(timing, HERE, &how);

  Ok(how)
}

fn timing(check: &Check) -> Result<Waiting, Never> {
  LocalTiming::run(Waiting::here(Wait {
    who: "check",
    what: check.name,
  }))
}

fn timed(mut timing: Waiting, stage: &str, how: &How) -> Result<(), Never> {
  let Ok(went) = how.name();

  match how {
    How::Ok | How::Failed(_) => {
      let Ok(()) = timing.add_note(Note {
        name: "stage",
        said: stage,
      });
      let Ok(()) = timing.add_note(Note {
        name: "went",
        said: went,
      });

      LocalTiming::run(timing.finish())
    }
    How::Skipped(_) | How::Would => Ok(()),
  }
}

fn run(asked: Arguments, ink: &Ansi) -> Result<std::process::ExitCode, Unchecked> {
  let checks = chosen_checks(&asked)?;

  match checks.len() {
    0 => Err(Unchecked::NoSuchCheck),
    1.. => after_select(asked, ink, checks),
  }
}

fn chosen_checks(asked: &Arguments) -> Result<Vec<&'static Check>, Unchecked> {
  Ok(match (asked.only.as_slice(), asked.list, asked.all) {
    ([], Presence::Present, _) | ([], _, true) => CHECKS.to_vec(),
    _ => {
      let Ok(selected) = select(&asked.only);

      selected
    }
  })
}

fn after_select(
  asked: Arguments,
  ink: &Ansi,
  checks: Vec<&'static Check>,
) -> Result<std::process::ExitCode, Unchecked> {
  match asked.list {
    Presence::Present => listed(&checks),
    Presence::Absent => staged(asked, ink, checks),
  }
}

fn listed(checks: &[&'static Check]) -> Result<std::process::ExitCode, Unchecked> {
  for check in checks {
    println!("{:<28} {}", check.name, check.about);
  }

  Ok(std::process::ExitCode::SUCCESS)
}

fn staged(
  asked: Arguments,
  ink: &Ansi,
  checks: Vec<&'static Check>,
) -> Result<std::process::ExitCode, Unchecked> {
  match (asked.stage.as_str(), asked.yes, asked.dry_run) {
    (DEVICE, false, false) => Err(Unchecked::SomeonesMachine),
    _ => run_stage(asked, ink, checks),
  }
}

fn run_stage(
  asked: Arguments,
  ink: &Ansi,
  checks: Vec<&'static Check>,
) -> Result<std::process::ExitCode, Unchecked> {
  let mut counted: BTreeMap<&'static str, u32> = BTreeMap::new();
  let () = dispatch_stage(&asked, ink, checks, &mut counted)?;

  summarize(&counted)
}

fn dispatch_stage(
  asked: &Arguments,
  ink: &Ansi,
  checks: Vec<&'static Check>,
  counted: &mut BTreeMap<&'static str, u32>,
) -> Result<(), Unchecked> {
  match asked.stage.as_str() {
    DEVICE => on_the_device(asked, checks, ink, counted),
    DESKTOP => desktop_checks(checks, ink, counted),
    _ => here_checks(checks, ink, counted),
  }
}

fn desktop_checks(
  checks: Vec<&'static Check>,
  ink: &Ansi,
  counted: &mut BTreeMap<&'static str, u32>,
) -> Result<(), Unchecked> {
  let marker = std::path::Path::new("/etc").join("console-test-vm");
  let _ = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(marker),
  )
  .map_err(|_| {
    Unchecked::Machine(std::io::Error::other(
      "run desktop checks with just test e2e-desktop",
    ))
  })?;
  let Ok(mut stage) = Desktop::new();

  for check in checks {
    let Ok(timing) = timing(check);
    let Ok(how) = checking::desktop(check, &mut stage);
    let Ok(()) = timed(timing, DESKTOP, &how);
    let Ok(()) = say(counted, ink, check, how);
  }

  let Ok(()) = stage.close();

  Ok(())
}

fn here_checks(
  checks: Vec<&'static Check>,
  ink: &Ansi,
  counted: &mut BTreeMap<&'static str, u32>,
) -> Result<(), Unchecked> {
  let Ok(cores) = SystemProcessorBudget::run(cores());
  let ran = cores.run(console_operating_system_workers::map(&checks, |check| {
    here(check)
  }));
  let ran_2 = ran.map_err(Unchecked::Concurrently)?;

  for (check, how) in checks.into_iter().zip(ran_2) {
    let how_2 = how?;
    let Ok(()) = say(counted, ink, check, how_2);
  }

  Ok(())
}

fn many_of(counted: &BTreeMap<&'static str, u32>, how: &str) -> Result<u32, Never> {
  Ok(match counted.get(how).copied() {
    Some(many) => many,
    None => NONE_OF_THEM,
  })
}

fn summarize(counted: &BTreeMap<&'static str, u32>) -> Result<std::process::ExitCode, Unchecked> {
  let Ok(would_count) = many_of(counted, "would");
  let would = match would_count {
    0 => String::new(),
    would => format!(", {would} would run"),
  };
  let Ok(ok) = many_of(counted, "ok");
  let Ok(failed) = many_of(counted, "failed");
  let Ok(skipped) = many_of(counted, "skipped");
  println!("\n{ok} ok, {failed} failed, {skipped} skipped{would}");
  let Ok(()) = console_program_response_times::LocalJournal::run(console_program_response_times::flush());
  let Ok(failed_count) = many_of(counted, "failed");

  Ok(match failed_count {
    0 => std::process::ExitCode::SUCCESS,
    _ => std::process::ExitCode::from(1),
  })
}

enum RunMode {
  DryRun,
  Apply,
}

impl ::core::convert::From<bool> for RunMode {
  fn from(dry_run: bool) -> Self {
    match dry_run {
      true => Self::DryRun,
      false => Self::Apply,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn it_refuses_a_misspelt_dry_run_rather_than_running_on_the_device() {
    let read = parse_arguments(&["--stage", "device", "--dyr-run", "--yes"]);

    assert_eq!(
      read
        .map(|asked| asked.dry_run)
        .map_err(|refusal| refusal.reason),
      Err(console_core_arguments::Reason::NoSuchFlag(
        "--dyr-run".to_string()
      ))
    );
  }

  #[test]
  fn the_line_asks_for_the_device_run_it_reads_as() -> Result<(), ValidationError> {
    let asked = parse_arguments(&["--stage", "device", "--dry-run", "brightness"])?;

    assert_eq!(asked.stage, DEVICE);
    assert_eq!(
      (asked.dry_run, asked.yes, asked.all, asked.list),
      (true, false, false, Presence::Absent)
    );
    assert_eq!(asked.only, ["brightness"]);

    Ok(())
  }

  #[test]
  fn with_no_stage_the_checks_run_here() -> Result<(), ValidationError> {
    let asked = parse_arguments::<&str>(&[])?;

    assert_eq!(asked.stage, HERE);

    Ok(())
  }
}
