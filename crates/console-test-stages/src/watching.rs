//! What someone holding the device sees while the checks are run at it.
//!
//! A device run is driven from a laptop, and everything it says it says there:
//! a line per check on someone else's terminal, in another room. The person
//! actually holding the machine sees the menus open by themselves for several
//! minutes and has nothing at all telling them what it is, how much of it is
//! left, or that it ended well.
//!
//! So the run says it on the device. Two things, and no more.
//!
//! ## The strip, because it is already there
//!
//! An apply fills a row of pixels under the bar as it goes, and that is exactly
//! this question asked about a different long thing:
//! `console_notifications_client::updating` is the file both ends of it agree on, and
//! it is filled here over the same ssh the checks are pressed through.
//!
//! Not a panel. A panel over the desktop is a layer the checks then have to
//! press through, and several of them ask what is on the screen and what color
//! it is -- a surface put up to report the run would be the run's own worst
//! interference, and it would be the checks that went red for it.
//!
//! ## A card, because the strip has no words
//!
//! ### It fills while a check runs, not only when one ends
//!
//! The run is longest-first, so the first check is the longest there is, and
//! for its two minutes the strip stood exactly where the previous run had left
//! it. `Watching` is what moves it in between: a check that has been timed
//! before knows roughly how long it is, `lasting::crept` walks its share of the
//! bar with the clock and keeps the last tenth back, and the number is written
//! to the device on the way past.
//!
//! What is drawn is the run's own fill and never the check's. A bar that filled
//! for the check that is running restarts at nothing a dozen times in a run,
//! which is a bar that moves in steps however smoothly each step is drawn --
//! and the question no one was asking is how far through the fourth check it
//! is. The counter and the name say which check; the bar says how much of the
//! run is left, from the first second to the last, and it only ever goes
//! forward.
//!
//! ### The strip rides along, the line runs on a clock
//!
//! These are two readers with two different costs, so they are fed two
//! different ways.
//!
//! The strip is on the device, at the far end of an ssh, and it is a row of
//! the bar's own surface filled to a share of its width. Writing it more often
//! than it can be painted is a handheld woken for nothing. So the write rides
//! in front of a command that was being sent anyway, and only when
//! the number it would write has actually changed: a check that talks to the
//! device forty times does not wake the bar forty times, and a check that has
//! stopped talking to it stops moving the strip, which is the truth about it.
//!
//! Behind the command and never in front of it. A check is a sequence of
//! presses and questions whose spacing is the thing being checked, and a
//! `mkdir`, a write, a rename and a signal in front of every one of them is
//! milliseconds added to the moment that matters -- to the press, not to the
//! bookkeeping. The run does what it came to do first and the strip is told
//! afterwards, in the same round trip.
//!
//! The line on the terminal driving the run is free by comparison -- it is a
//! local write to a local screen -- and riding it on the ssh made it move in
//! steps, because that is what the ssh does. So it is drawn on a clock instead,
//! by a thread that asks `console_operating_system_waiting::until` whether the run has ended and
//! redraws every time the answer is no. Two hundred milliseconds, which is
//! pacman's own `UPDATE_SPEED_SEC`: fast enough that a person reads it as
//! movement rather than as steps, slow enough that it is not a program
//! redrawing a terminal for its own sake. What the line draws between two
//! checks is arithmetic on the clock and the estimate -- `Ahead::along` -- so
//! it keeps moving whether or not the run has anything to say.
//!
//! Everything the run prints goes through `quietly`, which takes the same lock
//! the drawing thread does, wipes the line, prints under it, and lets the next
//! tick draw it again. Without the lock the line would come back between the
//! wipe and the print and the two would land on the same row.
//!
//! It is the same line `console-program-terminal-progress` draws for an apply. When
//! the check ends, the run wipes the progress bar and prints its result.
//!
//! The strip is two pixels of fill with its tooltip turned off, so it can say
//! how much is left and nothing else. What it cannot say is what is happening,
//! or how it went once it is gone. A notification is raised when the run starts
//! -- so a person whose device has begun pressing its own buttons is told why
//! -- and replaced by one at the end saying how it went. Replaced rather than
//! added: one run is one card, which is the same rule everything else here
//! raising a notification keeps.
//!
//! The card at the end stays on the screen when something failed. A run that
//! ends badly while someone is making tea is the whole reason to say it twice.
//!
//! The strip is drawn from two places and wiped by whoever is about to print,
//! and the end of a run is where that showed. The thread here redraws it on a
//! clock, and so does every command sent to the device: `Device::ssh` ticks the
//! strip so a check that spends a minute in one ssh still moves. `ending` sets
//! the run down, stops the thread and wipes -- and then the run puts the device
//! back, which is half a dozen more ssh commands, each of which drew the strip
//! again on the line that had just been cleared. What a person saw was the
//! putting-back sentence welded to the right-hand end of a full bar, and the
//! bar again under it, on a run that had already finished.
//!
//! So a draw asked for after the run has ended is not drawn. It is asked here
//! rather than at the two call sites because the tick is the device's and the
//! device does not know the run is over. Every line the run prints goes through
//! `quietly`, which wipes before it prints: a `println!` beside the strip is a
//! line drawn on top of it.

use console_core_arithmetic::{Percent, Portion, WithinLimitsAdd};
mod monitor;
use console_core_state_machine::SingleEffectMachine;
use console_core_time::Duration;
use monitor::{Event, Monitor, Output, Run, Source};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::thread::{Builder, ScopedJoinHandle};
use console_operating_system_waiting::clock::Instant;

use console_operating_system_workers::Effect;
use console_core_never::Never;
use console_core_number_conversion::toward_zero_u16;
use console_core_time::monotonic_time;
use console_notifications_client::saying::{Content, Notification};
use console_notifications_client::updating::Progress;
use console_program_terminal_progress::Bar;
use console_operating_system_waiting::clock::SystemMonotonicClock;
use console_operating_system_waiting::{Ready, Schedule, until, until_some};

use crate::device::Device;
use crate::lasting::{Ahead, WHOLE, about, crept, over};

pub fn writing(far: &Progress) -> Result<String, Never> {
  let Ok(console) = console_device_internal_programs::InternalProgram::Console.path();

  console_device_external_programs::shell::join([
    console,
    "device-progress",
    "write",
    &far.permille.to_string(),
    &far.label,
  ])
}

pub fn show_progress(device: &mut Device, ahead: &Ahead, doing: &str) -> Result<(), Never> {
  let Ok(permille) = ahead.far();
  let Ok(console) = console_device_internal_programs::InternalProgram::Console.path();

  match device.ssh_args(&[
    console,
    "device-progress",
    "write",
    &permille.to_string(),
    doing,
  ]) {
    Ok(_) => {}
    Err(fault) => console_core_logging::warn!("console-test-stages: {fault}"),
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reached {
  pub into: u16,
  pub far: u16,
}

pub fn late(elapsed: Duration, expecting: Duration) -> Result<String, Never> {
  let Ok(over) = over(elapsed, expecting);

  let over_3 = match over {
    Some(over_2) => over_2,
    None => return Ok(String::new()),
  };

  let Ok(about) = about(over_3);

  Ok(format!("({about} so far)"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reaching {
  pub at: u16,
  pub span: u16,
  pub elapsed: Duration,
  pub expecting: Duration,
}

pub fn reached(reaching: Reaching) -> Result<Reached, Never> {
  let Reaching {
    at,
    span,
    elapsed,
    expecting,
  } = reaching;
  let Ok(part) = crept(elapsed, expecting);
  let Ok(into) = console_program_terminal_progress::percent(part);
  let Ok(inside) = toward_zero_u16(f64::from(span) * part);

  Ok(Reached {
    into,
    far: at.within_limits_add(inside).min(WHOLE),
  })
}

pub fn percent_of(permille: u16) -> Result<u16, Never> {
  let Ok(level) = Percent::ratio_floor_or_zero(Portion {
    used: u64::from(permille),
    total: u64::from(WHOLE),
  });
  let Ok(value) = level.get();
  Ok(u16::from(value))
}

pub const BETWEEN: Duration = Duration::from_millis(200);

pub const OUTSIDE: Duration = Duration::from_secs(60 * 60 * 4);

const LOCK_BUDGET: Duration = Duration::from_secs(2);
const LOCK_RETRY: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
  Yes,
  No,
}

#[derive(Debug, Default)]
pub struct Watching {
  bar: Bar,
  run: Run,
}

impl Watching {
  pub fn of(many: u32, _now: Instant) -> Result<Self, Never> {
    let Ok(watched) = console_program_terminal_progress::detect_terminal();
    let Ok(initial) = Monitor::initialize(&(watched, many), None);
    Ok(initial.state)
  }

  pub fn on(&mut self, ahead: &Ahead, doing: &str, now: Instant) -> Result<(), Never> {
    let Ok(_) = self.dispatch(Event::Begin {
      ahead: ahead.clone(),
      label: doing.to_owned(),
      now,
    });
    Ok(())
  }

  fn redraw(&mut self, now: Instant) -> Result<(), Never> {
    let Ok(_) = self.dispatch(Event::Tick(Source::Timer, now));
    Ok(())
  }

  pub fn tick(&mut self, now: Instant) -> Result<Option<Progress>, Never> {
    self.dispatch(Event::Tick(Source::Device, now))
  }

  pub fn quiet(&mut self) -> Result<(), Never> {
    self.bar.wiped()
  }

  pub fn ending(&mut self) -> Result<(), Never> {
    let Ok(_) = self.dispatch(Event::End);
    Ok(())
  }

  fn dispatch(&mut self, event: Event) -> Result<Option<Progress>, Never> {
    let Ok(output) = Monitor::apply_to(self, event);

    match output {
      Some(Output::Update { ending, report }) => {
        let Ok(()) = self.bar.present(ending);
        Ok(report)
      }
      Some(Output::Wipe) => {
        let Ok(()) = self.bar.wiped();
        Ok(None)
      }
      None => Ok(None),
    }
  }
}

fn try_lock(watching: &Mutex<Watching>) -> Result<Option<MutexGuard<'_, Watching>>, Never> {
  Ok(match watching.try_lock() {
    Ok(held) => Some(held),
    Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
    Err(TryLockError::WouldBlock) => None,
  })
}

pub fn lock(watching: &Mutex<Watching>) -> Result<Option<MutexGuard<'_, Watching>>, Never> {
  let Ok(patience) = Schedule::asking_every(LOCK_BUDGET, LOCK_RETRY);

  console_operating_system_waiting::clock::LiveClock::run(until_some(patience, || try_lock(watching)))
}

pub fn on(watching: &Mutex<Watching>, ahead: &Ahead, doing: &str) -> Result<(), Never> {
  let Ok(held) = lock(watching);

  match held {
    Some(mut acquired) => {
      let Ok(now) = SystemMonotonicClock::run(monotonic_time());

      acquired.on(ahead, doing, now)
    }
    None => Ok(()),
  }
}

pub fn quietly(watching: &Mutex<Watching>, work: impl FnOnce()) -> Result<(), Never> {
  quietly_handed(watching, &mut (), |_nothing| work())
}

pub fn quietly_handed<M>(
  watching: &Mutex<Watching>,
  handed: &mut M,
  work: impl FnOnce(&mut M),
) -> Result<(), Never> {
  let Ok(held) = lock(watching);

  match held {
    Some(mut acquired) => {
      let Ok(()) = acquired.quiet();

      work(handed);
    }
    None => work(handed),
  }

  Ok(())
}

pub fn ending(watching: &Mutex<Watching>) -> Result<(), Never> {
  let Ok(held) = lock(watching);

  match held {
    Some(mut acquired) => acquired.ending(),
    None => Ok(()),
  }
}

struct Drawing<'watch, 'scope> {
  watching: &'watch Mutex<Watching>,
  worker: DrawingWorker<'scope>,
}

enum DrawingWorker<'scope> {
  Running {
    stop: SyncSender<()>,
    handle: ScopedJoinHandle<'scope, ()>,
  },
  StartFailed(std::io::Error),
  Stopped,
}

impl Drawing<'_, '_> {
  fn stop(&mut self) -> Result<Option<DrawingFault>, Never> {
    let worker = std::mem::replace(&mut self.worker, DrawingWorker::Stopped);

    let issue = match worker {
      DrawingWorker::Running { stop, handle } => {
        drop(stop);

        match console_program_lifetime::threads::join_scoped(handle) {
          Ok(()) => None,
          Err(fault) => Some(DrawingFault::Panic(fault)),
        }
      }
      DrawingWorker::StartFailed(fault) => Some(DrawingFault::Start(fault)),
      DrawingWorker::Stopped => return Ok(None),
    };
    let Ok(()) = ending(self.watching);

    Ok(issue)
  }
}

impl Drop for Drawing<'_, '_> {
  fn drop(&mut self) {
    let Ok(_fault) = self.stop();
  }
}

#[derive(Debug)]
pub enum DrawingFault {
  Start(std::io::Error),
  Panic(console_program_lifetime::Defect),
}

pub struct LocalDrawing;

impl LocalDrawing {
  pub fn run<Value, Fault>(effect: impl Effect<Value, Fault, Self>) -> Result<Value, Fault> {
    effect.provide(Self).run(&mut ())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn while_drawing<Context, Value>(
  watching: &Mutex<Watching>,
  context: &mut Context,
  work: impl FnOnce(&mut Context) -> Value,
) -> impl Effect<(Value, Option<DrawingFault>), Never, LocalDrawing> {
  move |_: &mut LocalDrawing| {
    std::thread::scope(move |scope| {
      let (stop, stopped) = sync_channel(0);
      let worker = Builder::new()
        .name("verification progress".to_owned())
        .spawn_scoped(scope, move || {
          let Ok(()) = draw_until_ended(watching, &stopped);
        });
      let mut drawing = Drawing {
        watching,
        worker: match worker {
          Ok(handle) => DrawingWorker::Running { stop, handle },
          Err(fault) => DrawingWorker::StartFailed(fault),
        },
      };
      let answer = work(context);
      let Ok(issue) = drawing.stop();

      Ok((answer, issue))
    })
  }
}

fn draw_until_ended(watching: &Mutex<Watching>, stop: &Receiver<()>) -> Result<(), Never> {
  let Ok(patience) = Schedule::asking_every(OUTSIDE, BETWEEN);
  let Ok(_) = console_operating_system_waiting::clock::LiveClock::run(until(patience, || match stop.try_recv() {
    Ok(()) | Err(TryRecvError::Disconnected) => Ok(Ready::Yes),
    Err(TryRecvError::Empty) => redraw_while_running(watching),
  }));

  Ok(())
}

fn redraw_while_running(watching: &Mutex<Watching>) -> Result<Ready, Never> {
  let Ok(held) = try_lock(watching);
  let mut progress = match held {
    Some(acquired) => acquired,
    None => return Ok(Ready::NotYet),
  };
  let Ok(ended) = progress.ended();

  Ok(match ended {
    Ended::Yes => Ready::Yes,
    Ended::No => {
      let Ok(now) = SystemMonotonicClock::run(monotonic_time());
      let Ok(()) = progress.redraw(now);

      Ready::NotYet
    }
  })
}

pub fn done_showing(device: &mut Device) -> Result<(), Never> {
  let Ok(console) = console_device_internal_programs::InternalProgram::Console.path();

  match device.ssh_args(&[console, "device-progress", "clear"]) {
    Ok(_) => {}
    Err(fault) => console_core_logging::warn!("console-test-stages: {fault}"),
  }

  Ok(())
}

pub fn notify(device: &mut Device, notification: &Notification) -> Result<Option<u32>, Never> {
  let Ok(said) = notification.arguments();

  let arguments: Vec<&str> = said.iter().map(String::as_str).collect();
  let said_2 = match device.in_session(&arguments) {
    Ok(said_3) => said_3,
    Err(fault) => {
      console_core_logging::warn!("console-test-stages: {fault}");
      return Ok(None);
    }
  };

  Ok(match said_2.trim().parse::<u32>() {
    Ok(id) => Some(id),
    Err(_no_id) => None,
  })
}

pub const STARTING: &str = "Checking the desktop";

pub fn starting(many: u32, ahead: &Ahead) -> Result<Notification, Never> {
  let Ok(whole) = ahead.whole();

  let long = match whole {
    Some(whole_2) => {
      let Ok(about) = about(whole_2);

      format!(", about {about}")
    }
    None => String::new(),
  };

  let Ok(notification) = Notification::new(Content {
    summary: STARTING,
    body: &format!("{many} checks{long}. Don't touch the controls."),
  });

  notification.staying()
}

pub fn ended(
  ok: u32,
  failed: &[String],
  took: Duration,
  was: Option<u32>,
) -> Result<Notification, Never> {
  let notification = match failed.first() {
    None => {
      let Ok(about) = about(took);
      let Ok(notification) = Notification::new(Content {
        summary: "Checks passed",
        body: &format!("{ok} of them, in {about}."),
      });
      let Ok(notification_2) = notification.lasting(8000);

      notification_2
    }

    Some(_something) => {
      let Ok(notification) = Notification::new(Content {
        summary: "Checks failed",
        body: &format!(
          "{ok} passed, {} failed: {}.",
          failed.len(),
          failed.join(", ")
        ),
      });
      let Ok(notification_3) = notification.urgent();
      let Ok(notification_4) = notification_3.staying();

      notification_4
    }
  };

  notification.replacing(was)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::checking::{Body, Check, CheckResult};

  fn pass(_device: &mut Device) -> CheckResult {
    Ok(())
  }

  #[test]
  fn the_drawing_worker_ends_when_the_check_returns_a_failure() {
    let Ok(now) = SystemMonotonicClock::run(monotonic_time());
    let Ok(state) = Watching::of(1, now);
    let watching = Mutex::new(state);
    let mut attempted = 0_u32;
    let drawing = while_drawing(&watching, &mut attempted, |attempts| {
      *attempts = 1;

      Err::<(), _>("check failed")
    });
    let Ok((result, drawing_fault)) = LocalDrawing::run(drawing);
    let Ok(held) = lock(&watching);

    assert_eq!(result, Err("check failed"));
    assert_eq!(attempted, 1);
    assert!(drawing_fault.is_none());
    assert!(matches!(held, Some(progress) if progress.ended() == Ok(Ended::Yes)));
  }

  #[test]
  fn the_drawing_worker_ends_when_the_check_panics() {
    let Ok(now) = SystemMonotonicClock::run(monotonic_time());
    let Ok(state) = Watching::of(1, now);
    let watching = Mutex::new(state);
    let outcome = std::panic::catch_unwind(|| {
      let mut context = ();
      let drawing = while_drawing(&watching, &mut context, |()| {
        std::panic::resume_unwind(Box::new("check panicked"))
      });
      let Ok(((), _drawing_fault)) = LocalDrawing::run(drawing);
    });
    let Ok(held) = lock(&watching);

    assert!(
      matches!(outcome, Err(panic) if panic.downcast_ref::<&str>() == Some(&"check panicked"))
    );
    assert!(matches!(held, Some(progress) if progress.ended() == Ok(Ended::Yes)));
  }

  #[test]
  fn the_bar_is_drawn_in_percent_though_the_run_is_counted_in_thousandths() {
    for permille in 0..=WHOLE {
      assert_eq!(percent_of(permille), Ok(permille.div_euclid(10)));
    }

    assert_eq!(percent_of(u16::MAX), Ok(console_program_terminal_progress::WHOLE));
    assert_eq!(percent_of(WHOLE.div_euclid(2)), Ok(50));
    assert_eq!(percent_of(WHOLE.div_euclid(10)), Ok(10));
    assert_eq!(percent_of(WHOLE), Ok(console_program_terminal_progress::WHOLE));
  }

  const ANY: Check = Check {
    name: "",
    about: "A check.",
    feature: "nothing",
    since: "2026-09-06",
    bodies: &[Body::Device(pass)],
  };

  const ONE: Check = Check {
    name: "010-one",
    ..ANY
  };
  const TWO: Check = Check {
    name: "020-two",
    ..ANY
  };

  #[test]
  fn the_card_at_the_start_says_how_long_when_the_machine_has_been_timed() {
    let Ok(ahead) = Ahead::of(&crate::lasting::Lengths::default(), &[]);
    let Ok(said) = starting(10, &ahead);

    assert!(
      !said.body.contains("about"),
      "a machine no one timed was promised a length"
    );
  }

  #[test]
  fn the_card_at_the_end_replaces_the_one_at_the_start() {
    let Ok(said) = ended(10, &[], Duration::from_secs(120), Some(41));
    let Ok(arguments) = said.arguments();

    assert_eq!(said.replacing, Some(41));
    assert!(arguments.iter().any(|word| word == "--replace-id=41"));
  }

  #[test]
  fn a_run_that_failed_names_what_failed_and_stays_on_the_screen() {
    let Ok(said) = ended(
      9,
      &["120-a-page".to_string()],
      Duration::from_secs(120),
      None,
    );

    assert!(
      said.body.contains("120-a-page"),
      "the card does not say what failed"
    );
    assert_eq!(
      said.expiry,
      console_notifications_client::saying::Expiry::Stays
    );
  }

  fn two_checks() -> Result<Ahead, Never> {
    let Ok(carried) = crate::lasting::reading("010-one 1000\n020-two 1000\n");
    Ahead::from(&crate::lasting::Lengths::default(), &carried, &[&ONE, &TWO])
  }

  #[derive(Debug)]
  struct ClockOverflow;

  fn half_second_later(now: Instant) -> Result<Instant, ClockOverflow> {
    now
      .checked_add(Duration::from_millis(500))
      .ok_or(ClockOverflow)
  }

  #[test]
  fn a_new_check_resets_reporting_and_ending_stops_both_readers() -> Result<(), ClockOverflow> {
    use console_program_terminal_progress::{Ending, Watched};

    let Ok(now) = SystemMonotonicClock::run(monotonic_time());
    let later = half_second_later(now)?;
    let Ok(mut ahead) = two_checks();
    let Ok(initial) = Monitor::initialize(&(Watched::Screen, 2), None);
    let mut watching = initial.state;
    let begin = |estimate: &Ahead, label: &str| Event::Begin {
      ahead: estimate.clone(),
      label: label.to_owned(),
      now,
    };
    let redraw = || {
      Ok(Some(Output::Update {
        ending: Some(Ending::Again),
        report: None,
      }))
    };
    assert_eq!(
      Monitor::apply_to(&mut watching, Event::Tick(Source::Device, now)),
      Ok(None)
    );
    assert_eq!(
      Monitor::apply_to(&mut watching, begin(&ahead, ONE.name)),
      redraw()
    );
    let Ok(()) = ahead.finished(Duration::from_secs(1));
    assert_eq!(
      Monitor::apply_to(&mut watching, begin(&ahead, TWO.name)),
      redraw()
    );
    assert_eq!(
      Monitor::apply_to(&mut watching, Event::Tick(Source::Device, now)),
      redraw()
    );
    assert_eq!(
      Monitor::apply_to(&mut watching, Event::Tick(Source::Timer, later)),
      redraw()
    );
    let Ok(permille) = ahead.along(Duration::from_millis(500));
    let update = Output::Update {
      ending: Some(Ending::Again),
      report: Some(Progress {
        permille,
        label: TWO.name.to_owned(),
      }),
    };
    assert_eq!(
      Monitor::apply_to(&mut watching, Event::Tick(Source::Device, later)),
      Ok(Some(update))
    );
    assert_eq!(
      Monitor::apply_to(&mut watching, Event::End),
      Ok(Some(Output::Wipe))
    );

    for event in [
      Event::End,
      begin(&ahead, ONE.name),
      Event::Tick(Source::Timer, later),
      Event::Tick(Source::Device, later),
    ] {
      assert_eq!(Monitor::apply_to(&mut watching, event), Ok(None));
    }

    assert_eq!(watching.ended(), Ok(Ended::Yes));
    Ok(())
  }

  #[test]
  fn a_tick_hands_over_the_progress_for_the_current_check() -> Result<(), ClockOverflow> {
    let Ok(now) = SystemMonotonicClock::run(monotonic_time());
    let Ok(mut watching) = Watching::of(2, now);
    let Ok(ahead) = two_checks();
    let Ok(()) = watching.on(&ahead, ONE.name, now);
    let later = half_second_later(now)?;

    assert_eq!(watching.tick(now), Ok(None));
    let Ok(()) = watching.redraw(later);
    let Ok(said) = watching.tick(later);

    assert_eq!(
      said.as_ref().map(|progress| progress.label.as_str()),
      Some(ONE.name)
    );
    assert_eq!(watching.tick(later), Ok(None));
    Ok(())
  }

  #[test]
  fn a_command_after_shutdown_cannot_restore_the_strip() -> Result<(), ClockOverflow> {
    let Ok(now) = SystemMonotonicClock::run(monotonic_time());
    let Ok(mut watching) = Watching::of(2, now);
    let Ok(ahead) = two_checks();
    let Ok(()) = watching.on(&ahead, ONE.name, now);
    let later = half_second_later(now)?;
    let Ok(()) = watching.ending();

    let Ok(said) = watching.tick(later);

    assert_eq!(
      said, None,
      "the run had ended and its strip been taken off the device, and the next command \
             written after that put it back"
    );
    Ok(())
  }

  #[test]
  fn what_is_written_is_the_file_the_strip_reads_and_the_number_it_reads() {
    let Ok(said) = writing(&Progress {
      permille: 400,
      label: "120-a-page".to_string(),
    });

    assert!(
      said.ends_with("device-progress write 400 120-a-page"),
      "{said}"
    );
  }

  #[test]
  fn the_line_is_drawn_on_a_clock_rather_than_when_the_run_happens_to_speak() {
    assert!(
      BETWEEN <= Duration::from_millis(200),
      "the line is redrawn every {BETWEEN:?}, which reads as steps rather than movement"
    );
    assert!(
      BETWEEN >= Duration::from_millis(50),
      "the line is redrawn every {BETWEEN:?}, which is a handheld's ssh session woken for \
             nothing a person could see"
    );
  }

  #[test]
  fn a_check_that_has_only_just_started_has_not_moved_the_strip() {
    assert_eq!(
      reached(Reaching {
        at: 20,
        span: 10,
        elapsed: Duration::ZERO,
        expecting: Duration::from_secs(60),
      }),
      Ok(Reached { into: 0, far: 20 })
    );
  }

  #[test]
  fn a_check_halfway_through_its_estimate_is_halfway_along_its_own_share() {
    let Ok(reached) = reached(Reaching {
      at: 20,
      span: 10,
      elapsed: Duration::from_secs(30),
      expecting: Duration::from_secs(60),
    });

    assert_eq!(reached, Reached { into: 45, far: 24 });
  }

  #[test]
  fn a_check_running_long_says_how_long_rather_than_only_creeping() {
    assert_eq!(
      late(Duration::from_secs(30), Duration::from_secs(60)),
      Ok(String::new())
    );
    assert_eq!(
      late(Duration::from_secs(180), Duration::from_secs(60)),
      Ok("(3 minutes so far)".to_string())
    );
    assert_eq!(
      late(Duration::from_secs(180), Duration::ZERO),
      Ok(String::new()),
      "a check nothing has ever timed was called late"
    );
  }

  #[test]
  fn a_check_stays_inside_its_own_share_however_long_it_runs() {
    let Ok(reached) = reached(Reaching {
      at: 20,
      span: 10,
      elapsed: Duration::from_secs(6000),
      expecting: Duration::from_secs(60),
    });

    assert!(
      reached.far < 30,
      "it walked into the next check's share: {reached:?}"
    );
    assert!(
      reached.far > 28,
      "it stopped moving well short of its own end: {reached:?}"
    );
  }

  #[test]
  fn a_check_nothing_has_ever_timed_leaves_the_strip_where_the_last_one_left_it() {
    assert_eq!(
      reached(Reaching {
        at: 20,
        span: 10,
        elapsed: Duration::from_secs(30),
        expecting: Duration::ZERO,
      }),
      Ok(Reached { into: 0, far: 20 }),
      "a run with nothing to go on invented a number"
    );
  }

  #[test]
  fn the_last_check_of_a_run_cannot_carry_the_strip_past_the_end() {
    let Ok(reached) = reached(Reaching {
      at: 960,
      span: 100,
      elapsed: Duration::from_secs(600),
      expecting: Duration::from_secs(1),
    });

    assert_eq!(reached.far, WHOLE);
  }
}
