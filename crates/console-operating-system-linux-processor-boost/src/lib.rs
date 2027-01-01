//! The processors, asked to hurry for as long as someone is waiting.
//!
//! This is a handheld, and most of the time it is right for it to be slow. It
//! sits in a bag at its lowest clock and the battery lasts the day. But a panel
//! is a moment's work and then nothing at all, and a processor deciding how
//! fast to run by watching how busy it has been is always deciding about the
//! wrong moment: the whole of an opening is over before the load it made has
//! been noticed.
//!
//! What that costs is in `console-response-times`, which reads what every
//! opening on this machine wrote down about itself, and it is not one slow
//! stretch. It is every stretch: the loader, GTK coming up, the card being
//! built, the rows going on it, the first frame. Nothing there is slow. All of
//! it is being done at a fraction of the clock the machine can run at, because
//! nothing asked it for more and by the time anything could have, the press was
//! answered.
//!
//! So the daemon that reads the pad says so as it starts something: hurry, for
//! about as long as an opening takes, and then let it be. Run
//! `console-response-times` before and after to see what it is worth on the
//! machine in your hands. What it costs is a moment of ordinary clock speed per
//! press, on a device that is otherwise asleep between them.
//!
//! ## The knob, and why this one
//!
//! `amd-pstate-epp` picks the frequency in hardware, from how busy a core has
//! been and from one hint: `energy_performance_preference`, a word per core
//! under `/sys/devices/system/cpu`. There is no per-task version of it. The
//! scheduler's own `uclamp` drives `schedutil`, and this machine is not on
//! `schedutil`, so a hint about the task that is opening the panel is not a
//! thing this kernel can be given. The hint is the machine's, or it is nothing.
//!
//! Which is why what is written is put back. `power-profiles-daemon` owns this
//! file -- power-saver writes `power` into it, balanced writes
//! `balance_performance` -- and a desktop that raised it and walked away would
//! be a machine quietly ignoring the profile someone chose, for ever, with
//! nothing on any screen saying so. So the word that was there is read before
//! it is changed and written back when the moment is over, and what the profile
//! says is what the machine does between presses.
//!
//! `balance_performance` rather than `performance`: measured, they were the
//! same opening to within noise, and the gentler of two words that do the same
//! thing is the one to write into someone's power settings.
//!
//! ## What a daemon that dies owes the machine
//!
//! The word each core held is the one thing here that cannot be worked out
//! again. It is read off the hint, the hint is then overwritten, and from that
//! moment the only copy of it is in this process. A daemon that does not reach
//! `settle` -- a crash, the target stopping, an apply restarting it, a battery
//! that ran out -- takes that copy with it, and every core is left at
//! `balance_performance` for as long as the machine stays up. That is the
//! machine quietly ignoring the profile someone chose, which is the outcome
//! the paragraph above says this exists to prevent, arriving by the one road
//! that paragraph did not watch.
//!
//! It could not heal, either, and that is the worse half. `asked` steps over a
//! hint that already reads `balance_performance`, because a machine whose
//! profile genuinely asks for that word is one this must leave alone. After a
//! run that died, every core reads exactly that, so every core is stepped over,
//! nothing is recorded, `settle` has nothing to put back, and the daemon that
//! is running now cannot tell the wreckage of the last one from a setting it
//! must not touch. Nothing short of a reboot got it back.
//!
//! So the words are written down before the hints are changed, in the runtime
//! directory, and the note is removed when they go back. A daemon starting up
//! reads it: a note that is there is a run that did not finish, and putting its
//! words back is the first thing this does. The runtime directory is the right
//! place for it because a reboot empties it, and a reboot is the one event
//! after which the words in it are worthless -- the kernel and
//! `power-profiles-daemon` decide the hint again from nothing.
//!
//! ## Nothing here fails
//!
//! The files belong to root and are handed to this desktop's user by
//! `/etc/udev/rules.d/93-console-cpufreq.rules`. A machine where that has not
//! been applied yet is a machine where every write here is refused, which is
//! the desktop exactly as it was before any of this: slower, and working. It
//! says so once and goes on.

use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_time::Duration;
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader, Stored, Writer, read};
use console_operating_system_waiting::clock::Instant;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

const CPUS: &str = "/sys/devices/system/cpu";

pub const HINT: &str = "cpufreq/energy_performance_preference";

pub const HURRY: &str = "balance_performance";

pub const FOR: Duration = Duration::from_millis(750);

enum ValidationError {
  Pending,
  Reported,
}

mod lifetime;

use console_core_state_machine::SingleEffectMachine;
use lifetime::{Lifetime, Request, Work};

type BoostState = Lifetime<Instant, Entries>;

pub struct HighPowerMode {
  cpus: PathBuf,
  note: PathBuf,
  state: BoostState,
  complaint: ValidationError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boost {
  On,
  Off,
}

pub trait BoostServices {
  type Places: Locations;
  type Files: FileSystem + Reader + Writer;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;

  fn write_hint(&mut self, at: &Path, word: &str) -> io::Result<()>;
}

pub struct LocalBoost {
  places: LocalPlaces,
  files: LocalFiles,
}

impl Default for LocalBoost {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      files: LocalFiles,
    }
  }
}

impl LocalBoost {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl BoostServices for LocalBoost {
  type Places = LocalPlaces;
  type Files = LocalFiles;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn write_hint(&mut self, at: &Path, word: &str) -> io::Result<()> {
    let mut attribute = LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::open_kernel_attribute(at),
    )?;
    io::Write::write_all(&mut attribute, word.as_bytes())
  }
}

impl HighPowerMode {
  #[must_use = "acquire the local boost state when the input controller starts"]
  pub fn acquire<Dependency: BoostServices>() -> impl Effect<Self, Never, Dependency> {
    Self::of(Path::new(CPUS))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn of<Dependency: BoostServices>(cpus: &Path) -> impl Effect<Self, Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(note) = note().run(services.places());
      let Ok(mut hurrying) = HighPowerMode::new(cpus, &note);
      let Ok(_left) = hurrying.put_back_what_was_left().run(services);

      Ok(hurrying)
    }
  }

  pub fn new(cpus: &Path, note: &Path) -> Result<Self, Never> {
    Ok(HighPowerMode {
      cpus: cpus.to_path_buf(),
      note: note.to_path_buf(),
      state: BoostState::Idle,
      complaint: ValidationError::Pending,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn put_back_what_was_left<Dependency: BoostServices>(
    &mut self,
  ) -> impl Effect<Left, Never, Dependency> {
    move |services: &mut Dependency| self.restore_saved(services)
  }

  fn restore_saved(&mut self, services: &mut impl BoostServices) -> Result<Left, Never> {
    let Ok(note) = read(&self.note).run(services.files());

    let held = match note {
      Stored::Absent => return Ok(Left::None),
      Stored::Text(held) => held,
      Stored::Failed(fault) => {
        console_core_logging::warn!(
          "console-haste: {} is what says which words the processors are holding, and                      it will not be read: {fault}. They may be left at {HURRY}; a reboot is what                      puts them back.",
          self.note.display()
        );
        let Ok(()) = forget(&self.note, services.files());

        return Ok(Left::None);
      }
    };

    let Ok((words, torn)) = words_in(&held);

    for (hint, was) in &words {
      match services.write_hint(hint, was) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!(
          "console-haste: {} was left hurried by a run that did not finish and will                      not take {was} back: {fault}",
          hint.display()
        ),
      }
    }

    for line in &torn {
      console_core_logging::warn!(
        "console-haste: {} holds a line this cannot read: {line}",
        self.note.display()
      );
    }

    let Ok(()) = forget(&self.note, services.files());

    Self::restore_saved_with_words(&words)
  }

  fn restore_saved_with_words(words: &Vec<(PathBuf, String)>) -> Result<Left, Never> {
    Ok(match words.as_slice() {
      [] => Left::None,
      [_first, ..] => Left::Restore,
    })
  }

  pub fn on(&self) -> Result<Boost, Never> {
    Ok(match self.state {
      BoostState::Active { .. } => Boost::On,
      BoostState::Idle | BoostState::Applying(_) => Boost::Off,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn boost<Dependency: BoostServices>(
    &mut self,
    now: Instant,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| self.begin_boost(now, services)
  }

  fn begin_boost(
    &mut self,
    now: Instant,
    services: &mut impl BoostServices,
  ) -> Result<(), Never> {
    let ending = match now.checked_add(FOR) {
      Some(ending) => ending,
      None => return Ok(()),
    };

    self.drive(Request::BoostUntil(ending), services)
  }

  fn drive(
    &mut self,
    request: Request<Instant, Entries>,
    services: &mut impl BoostServices,
  ) -> Result<(), Never> {
    let Ok(work) = BoostState::apply_to(&mut self.state, request);
    match work {
      None => Ok(()),
      Some(Work::Restore(previous)) => self.restore(previous, services),
      Some(Work::Apply) => {
        let Ok(previous) = self.apply_hints(services);
        let Ok(_completed) = BoostState::apply_to(&mut self.state, Request::Applied(previous));
        Ok(())
      }
    }
  }

  fn apply_hints(&mut self, services: &mut impl BoostServices) -> Result<Option<Entries>, Never> {
    let mut taking: Entries = Vec::new();
    let mut unreadable: Option<PathBuf> = None;

    let Ok(hints) = self.hints(services.files());

    for hint in hints {
      let Ok(stored) = read(&hint).run(services.files());

      match stored {
        Stored::Text(previous) => {
          let was = previous.trim().to_string();

          match was.as_str() {
            HURRY => {}
            _previous => taking.push((hint, was)),
          }
        }
        Stored::Absent => {}
        Stored::Failed(_) => unreadable = Some(hint),
      }
    }

    match unreadable {
      Some(hint) => {
        let Ok(()) = self.complain(&hint);
      }
      None => {}
    }

    match taking.as_slice() {
      [] => return Ok(None),
      [_first, ..] => {}
    }

    match wrote_note(&self.note, &taking, services.files()) {
      Ok(()) => {}
      Err(_unwritten) => {
        let Ok(()) = self.complain_about_the_note();

        return Ok(None);
      }
    }

    let mut previous = Vec::new();

    for (hint, was) in taking {
      match services.write_hint(&hint, HURRY) {
        Ok(()) => previous.push((hint, was)),
        Err(_unwritten) => {
          let Ok(()) = self.complain(&hint);
        }
      }
    }

    Ok(match previous.as_slice() {
      [] => None,
      [_, ..] => Some(previous),
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn settle<Dependency: BoostServices>(
    &mut self,
    now: Instant,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| self.drive(Request::Settle(now), services)
  }

  fn restore(
    &mut self,
    previous: Entries,
    services: &mut impl BoostServices,
  ) -> Result<(), Never> {
    for (hint, was) in previous {
      match services.write_hint(&hint, &was) {
        Ok(()) => {}
        Err(_unwritten) => {
          let Ok(()) = self.complain(&hint);
        }
      }
    }

    let Ok(()) = forget(&self.note, services.files());

    Ok(())
  }

  fn hints(&self, files: &mut impl FileSystem) -> Result<Vec<PathBuf>, Never> {
    let reading = match filesystem::read_directory(&self.cpus).run(files) {
      Ok(reading) => reading,
      Err(_unreadable) => return Ok(Vec::new()),
    };

    let mut hints = Vec::new();

    for hint in reading
      .flat_map(Result::ok)
      .map(|entry| entry.path().join(HINT))
    {
      match filesystem::metadata(&hint).run(files) {
        Ok(_attributes) => hints.push(hint),
        Err(_hint_unavailable) => continue,
      }
    }

    hints.sort();

    Ok(hints)
  }

  fn complain(&mut self, hint: &Path) -> Result<(), Never> {
    match self.complaint {
      ValidationError::Reported => return Ok(()),
      ValidationError::Pending => {}
    }

    self.complaint = ValidationError::Reported;
    console_core_logging::warn!(
      "console-haste: {} will not take a word, so panels open at whatever \
             clock the machine happens to be at",
      hint.display()
    );

    Ok(())
  }

  fn complain_about_the_note(&mut self) -> Result<(), Never> {
    match self.complaint {
      ValidationError::Reported => return Ok(()),
      ValidationError::Pending => {}
    }

    self.complaint = ValidationError::Reported;
    console_core_logging::warn!(
      "console-haste: {} cannot be written, so the processors are left alone: hurrying \
             them without writing down what they held is how they get stuck at {HURRY}",
      self.note.display()
    );

    Ok(())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
  None,
  Restore,
}

#[must_use = "this effect does nothing until it is run"]
pub fn note<Dependency: Locations>() -> impl Effect<PathBuf, Never, Dependency> {
  |places: &mut Dependency| {
    let Ok(runtime) = console_device_locations::runtime_or_user().run(places);

    Ok(
      runtime
        .join(console_device_locations::APPLICATION)
        .join("hurried"),
    )
  }
}

#[derive(Debug)]
pub enum Unnoted {
  Holding(PathBuf, std::io::Error),
  Writing(console_operating_system_atomic_writes::Unwritten),
}

impl fmt::Display for Unnoted {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Unnoted::Holding(at, fault) => write!(to, "{}: its directory: {fault}", at.display()),
      Unnoted::Writing(fault) => write!(to, "{fault}"),
    }
  }
}

impl std::error::Error for Unnoted {}

impl From<console_operating_system_atomic_writes::Unwritten> for Unnoted {
  fn from(fault: console_operating_system_atomic_writes::Unwritten) -> Self {
    Unnoted::Writing(fault)
  }
}

fn wrote_note(
  at: &Path,
  words: &[(PathBuf, String)],
  files: &mut (impl FileSystem + Writer),
) -> Result<(), Unnoted> {
  match at.parent() {
    Some(holding) => filesystem::create_folders(holding)
      .run(files)
      .map_err(|fault| Unnoted::Holding(at.to_path_buf(), fault))?,
    None => {}
  }

  let written: String = words
    .iter()
    .map(|(hint, was)| format!("{was}\t{}\n", hint.display()))
    .collect();

  console_operating_system_atomic_writes::whole(at, written.as_bytes())
    .run(files)
    .map_err(Unnoted::Writing)
}

type Entries = Vec<(PathBuf, String)>;

type Error = Vec<String>;

fn words_in(held: &str) -> Result<(Entries, Error), Never> {
  let mut words = Vec::new();
  let mut torn = Vec::new();

  for line in held.lines().reject(|line| line.is_empty()) {
    match line.split_once('\t') {
      Some((was, hint)) => words.push((PathBuf::from(hint), was.to_string())),
      None => torn.push(line.to_string()),
    }
  }

  Ok((words, torn))
}

fn forget(at: &Path, files: &mut impl Writer) -> Result<(), Never> {
  match console_operating_system_atomic_writes::gone(at).run(files) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!(
        "console-haste: {fault}. The words in it go back at every start until it does."
      )
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  const NOTE: &str = "hurried";

  struct ProcessorName(String);

  impl ProcessorName {
    fn new(core: u32) -> Result<Self, Never> {
      Ok(Self(format!("cpu{core}")))
    }
  }

  impl AsRef<Path> for ProcessorName {
    fn as_ref(&self) -> &Path {
      Path::new(&self.0)
    }
  }

  fn time_after(now: Instant, delay: Duration) -> Result<Instant, Box<dyn Error>> {
    now
      .checked_add(delay)
      .ok_or_else(|| Box::from("test deadline is outside the clock's range"))
  }

  fn processors(named: &str, cores: u32) -> Result<PathBuf, Box<dyn Error>> {
    let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh(&format!("haste-{named}")),
    )?;

    for core in 0..cores {
      let Ok(processor) = ProcessorName::new(core);
      let at = here.join(processor).join("cpufreq");

      processors_for_core(&at)?;
    }

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(here.join("cpufreq")),
    )?;
    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(here.join("cpuidle")),
    )?;

    Ok(here)
  }

  fn processors_for_core(at: &PathBuf) -> Result<(), Box<dyn Error>> {
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(at))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &at.join("energy_performance_preference"),
      b"power\n",
    ))?;
    Ok(())
  }

  fn said(at: &Path, core: u32) -> Result<String, std::io::Error> {
    let Ok(processor) = ProcessorName::new(core);
    let hint = at.join(processor).join(HINT);
    let written = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(hint),
    )?;

    Ok(written.trim().to_string())
  }

  #[test]
  fn a_press_hurries_the_processors_and_the_moment_after_lets_them_be()
  -> Result<(), Box<dyn Error>> {
    let at = processors("press", 4)?;
    let Ok(mut hurrying) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();

    let Ok(()) = LocalBoost::run(hurrying.boost(now));
    check_hurrying(&at, &hurrying)?;

    let halfway = time_after(now, FOR / 2)?;
    let Ok(()) = LocalBoost::run(hurrying.settle(halfway));
    let hint = said(&at, 0)?;

    assert_eq!(hint, HURRY);

    let deadline = time_after(now, FOR)?;
    let Ok(()) = LocalBoost::run(hurrying.settle(deadline));
    let Ok(on_2) = hurrying.on();

    assert_eq!(on_2, Boost::Off);

    check_core(&at)
  }

  #[cfg(test)]
  fn check_hurrying(at: &PathBuf, hurrying: &HighPowerMode) -> Result<(), Box<dyn Error>> {
    let Ok(on) = hurrying.on();

    assert_eq!(on, Boost::On);

    for core in 0..4 {
      let hint = said(at, core)?;

      assert_eq!(hint, HURRY, "cpu{core} was not hurried");
    }

    Ok(())
  }

  #[cfg(test)]
  fn check_core(at: &PathBuf) -> Result<(), Box<dyn Error>> {
    for core in 0..4 {
      let hint_2 = said(at, core)?;

      assert_eq!(hint_2, "power", "cpu{core} was not let be");
    }

    Ok(())
  }

  #[test]
  fn asking_again_moves_the_end_rather_than_starting_a_second_one() -> Result<(), Box<dyn Error>>
  {
    let at = processors("again", 2)?;
    check_time_after(&at)
  }

  #[cfg(test)]
  fn check_time_after(at: &PathBuf) -> Result<(), Box<dyn Error>> {
    let Ok(mut hurrying) = HighPowerMode::new(at, &at.join(NOTE));
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();

    let Ok(()) = LocalBoost::run(hurrying.boost(now));
    let halfway = time_after(now, FOR / 2)?;
    let Ok(()) = LocalBoost::run(hurrying.boost(halfway));
    let deadline = time_after(now, FOR)?;
    let Ok(()) = LocalBoost::run(hurrying.settle(deadline));
    let Ok(on) = hurrying.on();

    assert_eq!(on, Boost::On);
    let hint = said(at, 0)?;

    assert_eq!(hint, HURRY);

    let extended_deadline = time_after(halfway, FOR)?;
    let Ok(()) = LocalBoost::run(hurrying.settle(extended_deadline));
    let Ok(on_2) = hurrying.on();

    assert_eq!(on_2, Boost::Off);
    let hint_2 = said(at, 0)?;

    assert_eq!(hint_2, "power");

    Ok(())
  }

  #[test]
  fn what_goes_back_is_what_was_there() -> Result<(), Box<dyn Error>> {
    let at = processors("kept", 1)?;
    let hint = at.join("cpu0").join(HINT);
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &hint,
      b"performance\n",
    ))?;

    let Ok(mut hurrying) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();
    let Ok(()) = LocalBoost::run(hurrying.boost(now));
    let deadline = time_after(now, FOR)?;
    let Ok(()) = LocalBoost::run(hurrying.settle(deadline));
    let hint_2 = said(&at, 0)?;

    assert_eq!(hint_2, "performance");

    Ok(())
  }

  #[test]
  fn a_processor_that_is_already_hurrying_is_not_written_to() -> Result<(), Box<dyn Error>> {
    let at = processors("standing", 1)?;
    let hint = at.join("cpu0").join(HINT);
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &hint,
      format!("{HURRY}\n").as_bytes(),
    ))?;

    let Ok(mut hurrying) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(()) = LocalBoost::run(hurrying.boost({
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    }));
    let Ok(on) = hurrying.on();

    assert_eq!(on, Boost::Off);
    let hint_2 = said(&at, 0)?;

    assert_eq!(hint_2, HURRY);

    Ok(())
  }

  #[test]
  fn processors_that_cannot_be_hurried_are_not_an_error() -> Result<(), Box<dyn Error>> {
    let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("haste-none"),
    )?;
    let at = here.join("nowhere");
    let Ok(mut hurrying) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();
    let Ok(()) = LocalBoost::run(hurrying.boost(now));
    let Ok(on) = hurrying.on();

    assert_eq!(on, Boost::Off);
    let deadline = time_after(now, FOR)?;
    let Ok(()) = LocalBoost::run(hurrying.settle(deadline));

    Ok(())
  }

  #[test]
  fn a_run_that_stops_mid_hurry_leaves_its_words_written_down() -> Result<(), Box<dyn Error>> {
    let at = processors("stopped", 3)?;
    let Ok(mut dying) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(()) = LocalBoost::run(dying.boost({
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    }));
    drop(dying);

    for core in 0..3 {
      let hint = said(&at, core)?;

      assert_eq!(hint, HURRY, "cpu{core} was not hurried");
    }

    let note = at.join(NOTE);
    let held = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&note),
    )?;
    assert_eq!(
      held.lines().count(),
      3,
      "the note does not cover every processor: {held:?}"
    );

    Ok(())
  }

  #[test]
  fn the_next_daemon_puts_back_what_a_stopped_one_left() -> Result<(), Box<dyn Error>> {
    let at = processors("nextone", 3)?;
    let Ok(mut dying) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(()) = LocalBoost::run(dying.boost({
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    }));
    drop(dying);

    let Ok(mut coming_up) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(left) = LocalBoost::run(coming_up.put_back_what_was_left());

    assert_eq!(left, Left::Restore);

    for core in 0..3 {
      let hint = said(&at, core)?;

      assert_eq!(hint, "power", "cpu{core} is still hurried");
    }

    assert!(
      matches!(LocalFiles::run(read(&at.join(NOTE))), Ok(Stored::Absent)),
      "the note outlived the words going back"
    );

    Ok(())
  }

  #[test]
  fn a_stopped_run_does_not_leave_the_processors_hurried_for_ever() -> Result<(), Box<dyn Error>>
  {
    let at = processors("forever", 2)?;
    let Ok(mut dying) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(()) = LocalBoost::run(dying.boost({
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    }));
    drop(dying);

    let Ok(mut after) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(_left) = LocalBoost::run(after.put_back_what_was_left());
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();
    let Ok(()) = LocalBoost::run(after.boost(now));
    let deadline = time_after(now, FOR)?;
    let Ok(()) = LocalBoost::run(after.settle(deadline));

    for core in 0..2 {
      let hint = said(&at, core)?;

      assert_eq!(hint, "power", "cpu{core} never came back");
    }

    Ok(())
  }

  #[test]
  fn a_machine_that_asks_for_the_hurried_word_is_not_written_down() -> Result<(), Box<dyn Error>>
  {
    let at = processors("agrees", 2)?;

    for core in 0..2 {
      let Ok(processor) = ProcessorName::new(core);
      let hint = at.join(processor).join(HINT);
      LocalFiles::run(console_operating_system_atomic_writes::whole(
        &hint,
        format!("{HURRY}\n").as_bytes(),
      ))?;
    }

    let Ok(mut hurrying) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(()) = LocalBoost::run(hurrying.boost({
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    }));

    let Ok(on) = hurrying.on();

    assert_eq!(on, Boost::Off, "a hurry was started with nothing to change");
    assert!(
      matches!(LocalFiles::run(read(&at.join(NOTE))), Ok(Stored::Absent)),
      "a word no one overwrote was written down"
    );

    Ok(())
  }

  #[test]
  fn settling_takes_the_note_away() -> Result<(), Box<dyn Error>> {
    let at = processors("settled", 2)?;
    let Ok(mut hurrying) = HighPowerMode::new(&at, &at.join(NOTE));
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();

    let Ok(()) = LocalBoost::run(hurrying.boost(now));
    assert!(
      matches!(LocalFiles::run(read(&at.join(NOTE))), Ok(Stored::Text(_))),
      "nothing was written down during the hurry"
    );

    let deadline = time_after(now, FOR)?;
    let Ok(()) = LocalBoost::run(hurrying.settle(deadline));
    assert!(
      matches!(LocalFiles::run(read(&at.join(NOTE))), Ok(Stored::Absent)),
      "the note outlived the hurry"
    );

    Ok(())
  }

  #[test]
  fn a_note_that_cannot_be_written_stops_the_hurry_rather_than_risking_it()
  -> Result<(), Box<dyn Error>> {
    let at = processors("nonote", 2)?;
    let blocked = at.join("in-the-way");
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &blocked,
      b"not a directory",
    ))?;

    let Ok(mut hurrying) = HighPowerMode::new(&at, &blocked.join("hurried"));
    let Ok(()) = LocalBoost::run(hurrying.boost({
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    }));

    let Ok(on) = hurrying.on();

    assert_eq!(
      on,
      Boost::Off,
      "it hurried with nowhere to write the words down"
    );

    for core in 0..2 {
      let hint = said(&at, core)?;

      assert_eq!(hint, "power", "cpu{core} was hurried anyway");
    }

    Ok(())
  }

  #[test]
  fn a_torn_line_in_a_note_is_kept_rather_than_skipped() {
    let Ok((words, torn)) = words_in("power\t/sys/cpu0/hint\nhalf a line\n");
    assert_eq!(
      words,
      [(PathBuf::from("/sys/cpu0/hint"), "power".to_string())]
    );
    assert_eq!(torn, ["half a line"]);
  }

  #[test]
  fn a_path_with_a_tab_in_it_still_reads_as_one_path() -> Result<(), Box<dyn Error>> {
    let odd = PathBuf::from("/sys/a\tfolder/hint");
    let at = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("haste-tab"),
    )?;
    let note = at.join("hurried");
    wrote_note(
      &note,
      &[(odd.clone(), "power".to_string())],
      &mut LocalFiles,
    )?;

    let held = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&note),
    )?;
    let Ok((words, torn)) = words_in(&held);
    assert_eq!(words, [(odd, "power".to_string())]);
    assert!(
      torn.is_empty(),
      "a path with a tab in it was read as a torn line"
    );

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(&at))?;

    Ok(())
  }

  #[test]
  fn nothing_to_read_and_cannot_be_read_are_told_apart() -> Result<(), Box<dyn Error>> {
    let at = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("haste-held"),
    )?;

    let Ok(nothing) = LocalFiles::run(read(&at.join("nothing-here")));

    assert_eq!(nothing, Stored::Absent);

    let Ok(held) = LocalFiles::run(read(&at));

    let read_as = match held {
      Stored::Failed(_) => "a fault",
      Stored::Text(_) => "text",
      Stored::Absent => "nothing",
    };

    assert_eq!(
      read_as, "a fault",
      "a directory read as something other than a fault"
    );

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(&at))?;

    Ok(())
  }
}
