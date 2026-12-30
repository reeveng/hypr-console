//! One picker at a time, and the door that opened it closes it.
//!
//! Pin the owner before waiting for a frame or deferring the handoff.
//! Another picker may still acquire the lock while the pinned process runs.
//! Check both the lock and its current record before each signal.
//!
//! A picker changes what the buttons do while it is up: they stop being the
//! desktop's and become move the highlight, confirm, and back out. The daemon
//! decides that by asking the compositor whether a picker is on the screen,
//! which is one question with one answer -- so with two of them up, the answer
//! is right and the picker it is about is the wrong one. What you are looking
//! at is being driven for something you cannot see.
//!
//! It used to be worse and it is worth knowing what it was, because the shape
//! of the fix is left over from it: each picker loaded a profile of its own on
//! the way in and put the desktop's back on the way out, so the second to open
//! took the profile the first was relying on and the first to close handed the
//! buttons back over the top of the other. Nothing loads a profile to open a
//! menu any more.
//!
//! It is invisible while it happens. Two of the same picker are drawn in the
//! same place, so backing out of one leaves you looking at what appears to be
//! the same picker that just ignored you. Pressing back harder is the natural
//! thing to try and it does nothing, because every press is closing a real
//! picker and there is another behind it.
//!
//! Nothing stopped it before: the menu is on a button, on a paddle and on a
//! key, the settings are on a button and on the bar, and every one of those
//! roads started a new process that knew nothing about the others.
//!
//! A second picker is not turned away, though, because the bar can be tapped
//! while one is up and a tap that does nothing at all is a bar that looks
//! broken. The one on screen goes and the new one takes its place. Asked for
//! through the same door it came out of, it goes and nothing replaces it: the
//! icon that brought a panel out is the icon that puts it away, which is the
//! only way a finger has of closing anything the settings icons open.
//!
//! The lock is a file in the session's own runtime directory, held open for as
//! long as the process lives. The kernel drops it when the process ends however
//! it ends, so a picker that is killed outright leaves nothing behind to
//! clear, and waiting for the lock rather than for the process is what puts the
//! two in order: the one going holds it until the kernel closes its files, so
//! the lock being free is the screen being free.
//!
//! A panel the host draws takes its turn the other way round. The one going
//! still holds the lock, so the one coming asks the host to be drawn first and
//! only then asks the one going to stop; the host closes it after the new one's
//! first frame, and the lock follows a moment later. Waiting for the lock first
//! was a screen with nothing on it for as long as the host took to tear one
//! panel down and build the next. `alone_once_drawn` is that order, and a
//! panel with no host to ask falls back to the old one in `handoff::stood_in`,
//! where drawing itself over a panel that is still up would be two of them.
//!
//! And one that will not go is taken off the screen. A panel whose compositor
//! has gone spins on a socket that is hung up and answers nothing, which is the
//! whole of `asked`'s argument, and it holds the lock while it spins: every
//! panel asked for after it is turned away, and the button that opens one looks
//! broken to the hand that keeps pressing it. Being asked is the politeness
//! there is, and it is bounded. After that the screen is taken, because the
//! kernel drops the lock as the process ends and stopping is the one thing a
//! wedged picker can still be made to do.
//!
//! An app is not a picker and does not take this lock. It is somewhere a person
//! stays -- the files, the pictures -- drawn by its own process as a window on
//! a workspace, and a picker opened over it goes and leaves it where it was.
//! What it keeps instead is one lock of its own, so there is never a second
//! copy of it: asked for again with the same arguments it is already up, and
//! its window is brought forward rather than a second one started, and asked
//! for anything else the one up stands down for it. `alone_as` is that, and it
//! is `choosing` over a different file.

use console_core_atomic_writes::filesystem::{self, LockRecord};
use console_core_atomic_writes::{Effect, LocalFiles};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_places::LocalPlaces;
use console_core_time::Duration;
use console_operating_system::program_lifetime::{LocalSignals, ProcessHandle};
use console_program_lifetime::{Insistence, Reached};
use console_waiting::clock::Instant;
use console_waiting::clock::SystemMonotonicClock;
use console_waiting::{Outcome, Ready, Schedule, until, until_some_handed};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

const NO_ONE_NAMED: &str = "";

pub const BREATH: Duration = Duration::from_millis(20);

pub const PATIENCE: Duration = Duration::from_secs(10);

pub const COMING: Duration = Duration::from_secs(2);

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "the process is what holds the screen: the lock is open for exactly as long as this program lives and the kernel drops it however the program ends, so a handle someone could drop early is a lock released while the picker is still up"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "picker processes each hold one current session lease, which all picker entry points share to release on close"
  )
)]
static HELD: Mutex<Option<Holding>> = Mutex::new(None);

struct Holding {
  handle: File,
  name: String,
  lock: Lock,
  restart: Restart,
}

#[doc = "Only the process holding the picker publishes a standalone restart record."]
#[doc = "The resident host keeps its own journal for hosted panels."]
enum Restart {
  Untracked,
  Waiting(crate::left_open::LeftOpen),
  Visible {
    panel: crate::left_open::LeftOpen,
    journal: crate::left_open::Journal,
  },
}

enum Lock {
  Acquired,
  AfterDrawing(ProcessHandle),
  AfterResident,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handover {
  Now,
  OnceDrawn,
}

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "the screen is taken before there is a panel or a stopwatch to hold the measurement, and it is read when the panel goes up; `opening`'s own head makes this argument for the four marks after it"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "the picker records the one process-local handoff latency for the process response report"
  )
)]
static WAITED: AtomicU64 = AtomicU64::new(0);

pub fn waited_for_screen() -> Result<Duration, Never> {
  Ok(Duration::from_nanos(WAITED.load(Ordering::SeqCst)))
}

struct Stopwatch(Instant);

impl Drop for Stopwatch {
  fn drop(&mut self) {
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(self.0);
    let Ok(whole) = fitted(elapsed.as_nanos());
    WAITED.store(whole, Ordering::SeqCst);
  }
}

pub fn register(pid: i32) -> Result<(), Never> {
  match console_signals::forward_stops_to(pid) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("console-panel: {fault}"),
  }

  Ok(())
}

pub fn showing_nothing() -> Result<(), Never> {
  console_signals::clear_stop_receiver()
}

pub fn where_() -> Result<PathBuf, Never> {
  locked("picker")
}

#[doc = "A restarted panel host must leave an existing picker alone."]
pub fn try_picker() -> std::io::Result<Took> {
  let Ok(path) = where_();
  try_picker_at(&path)
}

fn try_picker_at(path: &Path) -> std::io::Result<Took> {
  let handle = open_picker(path)?;
  let Ok(taken) = take(&handle);
  Ok(taken)
}

pub fn where_for(app: &str) -> Result<PathBuf, Never> {
  locked(&format!("app-{app}"))
}

fn locked(stem: &str) -> Result<PathBuf, Never> {
  let Ok(runtime) = LocalPlaces::run(console_core_places::runtime_or_user());
  let Ok(display) = LocalPlaces::run(console_core_places::wayland_display());
  let screen = display.as_deref().and_then(std::ffi::OsStr::to_str);

  under(&runtime, screen, stem)
}

fn under(runtime: &Path, screen: Option<&str>, stem: &str) -> Result<PathBuf, Never> {
  let Ok(screen_3) = under_screen(screen);

  let screen_leaf = screen_3.replace('%', "%25").replace('/', "%2F");
  let stem_leaf = stem.replace('%', "%25").replace('/', "%2F");
  let name = format!("{stem_leaf}-{screen_leaf}.lock");
  let Ok(checked) = crate::notes::NoteFile::new(&name);
  let base = runtime.join("console");

  Ok(match checked {
    Some(leaf) => base.join(leaf),
    None => base.join("picker-no-screen-named.lock"),
  })
}

fn under_screen(screen: Option<&str>) -> Result<&str, Never> {
  Ok(match screen {
    Some(screen_2) => match screen_2.len() {
      0 => "no-screen-named",
      1.. => screen_2,
    },
    None => "no-screen-named",
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Took {
  It,
  Not,
}

pub fn take(handle: &File) -> Result<Took, Never> {
  Ok(
    match console_core_atomic_writes::run_shared(
      console_core_atomic_writes::filesystem::try_lock(),
      handle,
    ) {
      Ok(()) => Took::It,
      Err(_someone_else_holds_it) => Took::Not,
    },
  )
}

pub fn holder(said: &str) -> Result<(i32, &str), Never> {
  let (pid, name) = match said.trim().split_once(' ') {
    Some(both) => both,
    None => (said.trim(), NO_ONE_NAMED),
  };

  let pid_3 = match pid.parse::<i32>() {
    Ok(pid_2) => pid_2,
    Err(_not_a_pid) => return Ok((0, name)),
  };

  Ok((pid_3, name))
}

fn door(name: &str) -> Result<&str, Never> {
  Ok(name.trim())
}

enum Meanwhile {
  Rendered,
  Free,
  Stuck,
}

fn meanwhile(handle: &mut File) -> Result<Meanwhile, Never> {
  let Ok(answer) = meanwhile_asking_every(handle);

  Ok(match answer {
    Some(answer_2) => answer_2,
    None => Meanwhile::Stuck,
  })
}

fn meanwhile_asking_every(handle: &mut File) -> Result<Option<Meanwhile>, Never> {
  let Ok(patience) = Schedule::asking_every(COMING, BREATH);

  console_waiting::clock::LiveClock::run(until_some_handed(patience, handle, |handle_2| {
    let Ok(took) = take(handle_2);

    match took {
      Took::It => return Ok(Some(Meanwhile::Free)),
      Took::Not => {}
    }

    let Ok(said) = read(handle_2);
    let Ok((_pid, drawn)) = holder(&said);

    Ok(match drawn.len() {
      1.. => Some(Meanwhile::Rendered),
      0 => None,
    })
  }))
}

fn read(mut handle: &File) -> Result<String, Never> {
  Ok(
    match filesystem::read_lock_record::<4096>().run(&mut handle) {
      Ok(record) => record,
      Err(_record_cannot_be_read) => String::new(),
    },
  )
}

fn write_owner(handle: &mut File, name: &str) -> Result<(), Never> {
  match write_lock_record(handle, name) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("console-panel: recording the picker owner: {fault}")
    }
  }

  Ok(())
}

fn write_lock_record(handle: &mut File, name: &str) -> std::io::Result<()> {
  filesystem::write_lock_record(format_args!("{} {name}", std::process::id())).run(&mut &*handle)
}

const RESIDENT_OWNER: &str = "resident ";

pub struct ResidentLease(File);

impl ResidentLease {
  pub fn acquire() -> std::io::Result<Option<Self>> {
    let Ok(path) = where_();
    let handle = open_picker(&path)?;
    let Ok(taken) = take(&handle);

    match taken {
      Took::It => {
        let mut lease = Self(handle);
        lease.visible("")?;

        Ok(Some(lease))
      }
      Took::Not => Ok(None),
    }
  }

  pub fn duplicate(&self) -> std::io::Result<Self> {
    self.0.try_clone().map(Self)
  }

  pub fn visible(&mut self, door: &str) -> std::io::Result<()> {
    filesystem::write_lock_record(format_args!("{RESIDENT_OWNER}{door}")).run(&mut &self.0)
  }
}

fn resident_door(said: &str) -> Result<Option<&str>, Never> {
  Ok(said.strip_prefix(RESIDENT_OWNER).map(str::trim))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
  Closes,
  Keeps,
}

pub fn console_put_away() -> Result<Away, Never> {
  let Ok(where_) = where_();

  told_to_go(&where_)
}

fn told_to_go(where_: &Path) -> Result<Away, Never> {
  let handle = match LocalFiles::run(filesystem::open_lock_record(where_, LockRecord::Existing)) {
    Ok(handle) => handle,
    Err(_unreadable) => return Ok(Away::None),
  };

  let Ok(took) = take(&handle);

  match took {
    Took::It => return Ok(Away::None),
    Took::Not => {}
  }

  dismiss_holder(handle)
}

fn dismiss_holder(handle: File) -> Result<Away, Never> {
  let Ok(said) = read(&handle);
  let Ok(resident) = resident_door(&said);

  match resident.map(|_| dismiss_resident()) {
    Some(dismissed) => return dismissed,
    None => {}
  }

  request_dismissal(handle, &said)
}

fn request_dismissal(handle: File, said: &str) -> Result<Away, Never> {
  let Ok((pid, _door)) = holder(said);

  let owner = match open_owner(pid) {
    Ok(owner) => owner,
    Err(_unavailable) => return Ok(Away::None),
  };
  let Ok(contact) = notify_owner(&handle, &owner, Insistence::Ask);

  Ok(match contact {
    Contact::Notified => {
      let Ok(()) = forget_dismissed(handle, said);
      Away::Notified
    }
    Contact::Free | Contact::Unavailable => Away::None,
  })
}

#[doc = "An interrupted process may exit without running its close handler."]
#[doc = "Clear its record only while owning the lock and only if nobody replaced it."]
fn forget_dismissed(handle: File, said: &str) -> Result<(), Never> {
  match given_up(&handle, COMING) {
    Ok(Outcome::Happened) => {}
    Ok(Outcome::RanOut) => return Ok(()),
  }

  let Ok(current) = read(&handle);

  match crate::page::Same::from(current == said) {
    crate::page::Same::Yes => forget_and_release(handle),
    crate::page::Same::No => Ok(()),
  }
}

fn forget_and_release(handle: File) -> Result<(), Never> {
  crate::left_open::LocalNotes::run(crate::left_open::remember_directly(None, move || {
    drop(handle)
  }))
}

fn open_owner(pid: i32) -> std::io::Result<ProcessHandle> {
  let Ok(ours) = fitted::<u32, i32>(std::process::id());

  match (pid, pid == ours) {
    (..=0, _) | (_, true) => Err(std::io::Error::from(std::io::ErrorKind::InvalidInput)),
    (1.., false) => LocalSignals::run(ProcessHandle::open(pid)),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Away {
  Notified,
  None,
}

fn dismiss_resident() -> Result<Away, Never> {
  Ok(
    match crate::handoff::LocalHandoff::run(crate::handoff::dismiss_resident()) {
      Ok(()) => Away::Notified,
      Err(fault) => {
        console_core_logging::warn!("console-panel: dismissing the resident picker: {fault}");

        Away::None
      }
    },
  )
}

fn lock() -> Result<std::sync::MutexGuard<'static, Option<Holding>>, Never> {
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the lock guards the single process-owned picker descriptor; taking the underlying flock uses nonblocking attempts and each handover has a finite deadline"
    )
  )]
  let acquired = HELD.lock();

  Ok(console_core_synchronization::nonpoison::unpoison(acquired))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alone {
  Yes,
  No,
}

pub fn alone(name: &str, again: Again) -> Result<Alone, Never> {
  let Ok(path) = where_();

  choosing(name, again, Handover::Now, &path)
}

pub fn alone_once_drawn(name: &str, again: Again) -> Result<Alone, Never> {
  let Ok(path) = where_();

  choosing(name, again, Handover::OnceDrawn, &path)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WindowOwner {
  Live,
  Absent,
}

#[doc = "An unlocked record may have survived a crash. Only a live owner with the same door can handle a repeated launch."]
pub(crate) fn existing_window(app: &str) -> Result<WindowOwner, Never> {
  let Ok(path) = where_for(app);

  existing_owner(&path, app)
}

fn existing_owner(path: &Path, app: &str) -> Result<WindowOwner, Never> {
  let handle = match LocalFiles::run(filesystem::open_lock_record(path, LockRecord::Existing)) {
    Ok(record) => record,
    Err(_missing) => return Ok(WindowOwner::Absent),
  };
  let Ok(record) = read(&handle);
  let Ok((pid, name)) = holder(&record);

  match (pid, name.cmp(app)) {
    (1.., std::cmp::Ordering::Equal) => window_lock(&handle),
    (..=0, _) | (_, std::cmp::Ordering::Less | std::cmp::Ordering::Greater) => {
      Ok(WindowOwner::Absent)
    }
  }
}

fn window_lock(mut handle: &File) -> Result<WindowOwner, Never> {
  Ok(match filesystem::try_lock_shared().run(&mut handle) {
    Err(std::fs::TryLockError::WouldBlock) => WindowOwner::Live,
    Ok(()) | Err(std::fs::TryLockError::Error(_)) => WindowOwner::Absent,
  })
}

pub fn alone_as(app: &str, asked: &[String]) -> Result<Alone, Never> {
  let Ok(path) = where_for(app);
  let door = std::iter::once(app)
    .chain(asked.iter().map(String::as_str))
    .collect::<Vec<_>>()
    .join(" ");
  let Ok(alone) = choosing(&door, Again::Keeps, Handover::Now, &path);

  match alone {
    Alone::Yes => {
      let Ok(()) = mark_drawn();
    }
    Alone::No => {
      let Ok(_done) =
        console_compositor::LocalCompositor::run(console_compositor::focus_application(app));
    }
  }

  Ok(alone)
}

fn choosing(name: &str, again: Again, handover: Handover, path: &Path) -> Result<Alone, Never> {
  let Ok(started) = SystemMonotonicClock::observe();
  let _asking = Stopwatch(started);
  let Ok(door_name) = door(name);

  {
    let Ok(current) = lock();

    match current.as_ref().map(|_| Alone::Yes) {
      Some(alone) => return Ok(alone),
      None => {}
    }
  }

  let handle = match open_picker(path) {
    Ok(handle) => handle,
    Err(_unreadable) => return Ok(Alone::Yes),
  };
  choose_locked(handle, door_name, again, handover)
}

fn choose_locked(
  handle: File,
  door_name: &str,
  again: Again,
  handover: Handover,
) -> Result<Alone, Never> {
  let Ok(mut held) = lock();

  match held.as_ref().map(|_| Alone::Yes) {
    Some(alone) => return Ok(alone),
    None => {}
  }

  let Ok(took) = take(&handle);

  match took {
    Took::It => return take_ownership(&mut held, handle, door_name),
    Took::Not => {}
  }

  choose_occupied(&mut held, handle, door_name, again, handover)
}

fn choose_occupied(
  held: &mut Option<Holding>,
  handle: File,
  door_name: &str,
  again: Again,
  handover: Handover,
) -> Result<Alone, Never> {
  let Ok(said) = read(&handle);
  let Ok(resident) = resident_door(&said);

  match resident {
    Some(current) => {
      return choosing_after_resident(held, handle, (door_name, current), again, handover);
    }
    None => {}
  }

  let Ok((pid, holding)) = holder(&said);

  match open_owner(pid) {
    Ok(owner) => choose_owner(held, handle, owner, (door_name, holding), (again, handover)),
    Err(_unavailable) => retry_lock(held, handle, door_name),
  }
}

fn retry_lock(held: &mut Option<Holding>, handle: File, door_name: &str) -> Result<Alone, Never> {
  let Ok(taken) = take(&handle);

  match taken {
    Took::It => take_ownership(held, handle, door_name),
    Took::Not => Ok(Alone::No),
  }
}

fn choose_owner(
  held: &mut Option<Holding>,
  mut handle: File,
  owner: ProcessHandle,
  (door_name, holding): (&str, &str),
  (again, handover): (Again, Handover),
) -> Result<Alone, Never> {
  match (holding.cmp(door_name), again) {
    (std::cmp::Ordering::Equal, Again::Keeps) => {
      let Ok(pid) = owner.number();
      console_core_logging::warn!("{door_name}: {pid} is showing it, and this door only opens");

      return Ok(Alone::No);
    }
    (std::cmp::Ordering::Less | std::cmp::Ordering::Greater, _) | (_, Again::Closes) => {}
  }

  let Ok(status) = await_name(holding, &mut handle);

  match status {
    Meanwhile::Rendered => Ok(Alone::No),
    Meanwhile::Free => take_ownership(held, handle, door_name),
    Meanwhile::Stuck => transfer_picker(held, handle, owner, (door_name, holding), handover),
  }
}

fn await_name(holding: &str, handle: &mut File) -> Result<Meanwhile, Never> {
  match holding.len() {
    0 => meanwhile(handle),
    1.. => Ok(Meanwhile::Stuck),
  }
}

fn transfer_picker(
  held: &mut Option<Holding>,
  handle: File,
  owner: ProcessHandle,
  (door_name, holding): (&str, &str),
  handover: Handover,
) -> Result<Alone, Never> {
  match (handover, holding == door_name) {
    (Handover::OnceDrawn, false) => {
      *held = Some(Holding {
        handle,
        name: door_name.to_string(),
        lock: Lock::AfterDrawing(owner),
        restart: Restart::Untracked,
      });

      return Ok(Alone::Yes);
    }
    (Handover::OnceDrawn, true) | (Handover::Now, _) => {}
  }

  replace_picker(held, handle, owner, (door_name, holding))
}

fn replace_picker(
  held: &mut Option<Holding>,
  handle: File,
  owner: ProcessHandle,
  (door_name, holding): (&str, &str),
) -> Result<Alone, Never> {
  let Ok(freed) = freed_from(&handle, &owner, door_name);

  match freed {
    Outcome::Happened => {}
    Outcome::RanOut => return Ok(Alone::No),
  }

  match holding.cmp(door_name) {
    std::cmp::Ordering::Equal => {
      let Ok(()) = forget_and_release(handle);

      return Ok(Alone::No);
    }
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
  }

  take_ownership(held, handle, door_name)
}

fn open_picker(path: &Path) -> std::io::Result<File> {
  let _parents = path
    .parent()
    .map(|parent| LocalFiles::run(filesystem::create_folders(parent)))
    .transpose()?;

  LocalFiles::run(filesystem::open_lock_record(
    path,
    LockRecord::CreateIfMissing,
  ))
}

fn choosing_after_resident(
  held: &mut Option<Holding>,
  handle: File,
  (wanted, current): (&str, &str),
  again: Again,
  handover: Handover,
) -> Result<Alone, Never> {
  match (wanted == current, again, handover) {
    (true, Again::Keeps, _) => Ok(Alone::No),
    (false, _, Handover::OnceDrawn) => {
      *held = Some(Holding {
        handle,
        name: wanted.to_owned(),
        lock: Lock::AfterResident,
        restart: Restart::Untracked,
      });

      Ok(Alone::Yes)
    }
    (same, _, _) => {
      let Ok(freed) = freed_from_resident(&handle);

      match (same, freed) {
        (false, Outcome::Happened) => take_ownership(held, handle, wanted),
        (true, _) | (false, Outcome::RanOut) => Ok(Alone::No),
      }
    }
  }
}

fn freed_from_resident(handle: &File) -> Result<Outcome, Never> {
  let Ok(taken) = take(handle);

  match taken {
    Took::It => Ok(Outcome::Happened),
    Took::Not => {
      let Ok(dismissed) = dismiss_resident();

      match dismissed {
        Away::Notified => given_up(handle, COMING),
        Away::None => Ok(Outcome::RanOut),
      }
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
enum Contact {
  Free,
  Notified,
  Unavailable,
}

fn notify_owner(
  handle: &File,
  owner: &ProcessHandle,
  insistence: Insistence,
) -> Result<Contact, Never> {
  let Ok(expected) = owner.number();
  notify_if_current(handle, expected, owner.interrupt(insistence))
}

fn notify_if_current(
  handle: &File,
  expected: i32,
  notify: impl Effect<Reached, Never, LocalSignals>,
) -> Result<Contact, Never> {
  match console_core_atomic_writes::run_shared(filesystem::try_lock(), handle) {
    Ok(()) => Ok(Contact::Free),
    Err(std::fs::TryLockError::Error(_)) => Ok(Contact::Unavailable),
    Err(std::fs::TryLockError::WouldBlock) => notify_holder(handle, expected, notify),
  }
}

fn notify_holder(
  handle: &File,
  expected: i32,
  notify: impl Effect<Reached, Never, LocalSignals>,
) -> Result<Contact, Never> {
  let Ok(record) = read(handle);
  let Ok((current, _door)) = holder(&record);

  match current.cmp(&expected) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Ok(Contact::Unavailable),
    std::cmp::Ordering::Equal => {
      let Ok(reached) = LocalSignals::run(notify);
      Ok(match reached {
        Reached::Yes => Contact::Notified,
        Reached::Gone => Contact::Unavailable,
      })
    }
  }
}

fn freed_from(handle: &File, owner: &ProcessHandle, name: &str) -> Result<Outcome, Never> {
  let Ok(contact) = notify_owner(handle, owner, Insistence::Ask);

  match contact {
    Contact::Free => return Ok(Outcome::Happened),
    Contact::Unavailable => return given_up(handle, COMING),
    Contact::Notified => {}
  }

  let Ok(asked) = given_up(handle, PATIENCE);

  match asked {
    Outcome::Happened => return Ok(Outcome::Happened),
    Outcome::RanOut => {}
  }

  force_release(handle, owner, name)
}

fn force_release(handle: &File, owner: &ProcessHandle, name: &str) -> Result<Outcome, Never> {
  let Ok(forced) = notify_owner(handle, owner, Insistence::Insist);

  match forced {
    Contact::Free => return Ok(Outcome::Happened),
    Contact::Unavailable => {}
    Contact::Notified => {
      let Ok(pid) = owner.number();
      console_core_logging::warn!("{name}: forced picker {pid} to stop after the grace period");
    }
  }

  given_up(handle, COMING)
}

pub fn taken_over() -> Result<(), Never> {
  let Ok(mut held) = lock();

  let holding = match held.as_mut() {
    Some(holding) => holding,
    None => return Ok(()),
  };

  let transfer = match &holding.lock {
    Lock::Acquired => return Ok(()),
    Lock::AfterDrawing(owner) => freed_from(&holding.handle, owner, &holding.name),
    Lock::AfterResident => freed_from_resident(&holding.handle),
  };
  let Ok(freed) = transfer;

  taken_over_with_freed(holding, freed)
}

fn taken_over_with_freed(holding: &mut Holding, freed: Outcome) -> Result<(), Never> {
  match freed {
    Outcome::Happened => holding.lock = Lock::Acquired,
    Outcome::RanOut => {}
  }

  Ok(())
}

fn given_up(handle: &File, patience: Duration) -> Result<Outcome, Never> {
  let Ok(patience_2) = Schedule::asking_every(patience, BREATH);

  console_waiting::clock::LiveClock::run(until(patience_2, || {
    let Ok(got) = take(handle);

    Ok(match got {
      Took::It => Ready::Yes,
      Took::Not => Ready::NotYet,
    })
  }))
}

fn take_ownership(
  held: &mut Option<Holding>,
  mut handle: File,
  name: &str,
) -> Result<Alone, Never> {
  let Ok(()) = write_owner(&mut handle, "");

  *held = Some(Holding {
    handle,
    name: name.to_string(),
    lock: Lock::Acquired,
    restart: Restart::Untracked,
  });

  Ok(Alone::Yes)
}

#[doc = "Keep the previous picker until mark_drawn confirms a successful first frame."]
pub(crate) fn draw_locally(who: &str, arguments: &[String]) -> Result<(), Never> {
  let Ok(mut held) = lock();
  let holding = match held.as_mut() {
    Some(holding) => holding,
    None => return Ok(()),
  };

  match holding.restart {
    Restart::Untracked => {
      holding.restart = Restart::Waiting(crate::left_open::LeftOpen {
        who: who.to_owned(),
        arguments: arguments.to_vec(),
      });
    }
    Restart::Visible { .. } | Restart::Waiting(_) => {}
  }

  Ok(())
}

pub(crate) fn local_closed() -> Result<(), Never> {
  let Ok(mut held) = lock();
  let restart = match held.as_mut() {
    Some(holding) => std::mem::replace(&mut holding.restart, Restart::Untracked),
    None => return Ok(()),
  };
  drop(held);
  restart.close()
}

impl Restart {
  #[doc = "A replacement may already have published its first frame."]
  fn close(self) -> Result<(), Never> {
    let (panel, journal) = match self {
      Self::Visible { panel, journal } => (panel, journal),
      Self::Untracked | Self::Waiting(_) => return Ok(()),
    };
    let Ok(current) = crate::left_open::LocalNotes::run(crate::left_open::load());

    match crate::page::Same::from(current == Some(panel)) {
      crate::page::Same::Yes => {
        let Ok(()) = crate::left_open::LocalNotes::run(journal.remember(None));
      }
      crate::page::Same::No => {}
    }

    journal.close()
  }

  fn first_frame(&mut self) -> Result<(), Never> {
    let open = match self {
      Self::Waiting(open) => open,
      Self::Visible { .. } | Self::Untracked => return Ok(()),
    };

    match crate::left_open::LocalNotes::run(crate::left_open::Journal::start()) {
      Ok(journal) => {
        let Ok(()) = crate::left_open::LocalNotes::run(journal.remember(Some(open)));
        *self = Self::Visible {
          panel: open.clone(),
          journal,
        };
      }
      Err(fault) => console_core_logging::warn!("opening the picker journal: {fault}"),
    }

    Ok(())
  }
}

pub fn mark_drawn() -> Result<(), Never> {
  let Ok(()) = taken_over();
  let Ok(mut held) = lock();

  let holding = match held.as_mut() {
    Some(holding) => holding,
    None => return Ok(()),
  };

  let name = holding.name.clone();

  match holding.lock {
    Lock::Acquired => {
      let Ok(()) = write_owner(&mut holding.handle, &name);
      let Ok(()) = holding.restart.first_frame();
    }
    Lock::AfterDrawing(_) | Lock::AfterResident => {}
  }

  Ok(())
}

pub fn gone() -> Result<(), Never> {
  let Ok(mut held) = lock();

  let holding = match held.as_mut() {
    Some(holding) => holding,
    None => return Ok(()),
  };

  match holding.lock {
    Lock::Acquired => {
      let Ok(()) = write_owner(&mut holding.handle, "");
    }
    Lock::AfterDrawing(_) | Lock::AfterResident => {}
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_existing_picker_survives_host_restart_but_a_stale_record_does_not_block_restore()
  -> Result<(), Box<dyn std::error::Error>> {
    let fresh = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("picker-restore"),
    )?;
    let path = fresh.join("picker.lock");
    let mut held = open_picker(&path)?;
    assert_eq!(take(&held), Ok(Took::It));
    write_lock_record(&mut held, "settings-panel Sound")?;
    let busy = try_picker_at(&path)?;
    assert_eq!(busy, Took::Not);
    drop(held);
    let free = try_picker_at(&path)?;
    assert_eq!(free, Took::It);
    Ok(())
  }

  #[test]
  fn a_handoff_never_signals_a_former_owner() -> Result<(), Box<dyn std::error::Error>> {
    let fresh = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("picker-handover"),
    )?;
    let path = fresh.join("picker.lock");
    let held = open_picker(&path)?;
    assert_eq!(take(&held), Ok(Took::It));
    let contender = open_picker(&path)?;
    let notified = std::cell::Cell::new(false);
    let send = |_: &mut LocalSignals| {
      notified.set(true);
      Ok(Reached::Yes)
    };

    filesystem::write_lock_record(format_args!("42 replacement")).run(&mut &held)?;
    assert_eq!(
      notify_if_current(&contender, 41, send),
      Ok(Contact::Unavailable)
    );
    assert!(!notified.get());
    assert_eq!(
      notify_if_current(&contender, 42, |_: &mut LocalSignals| Ok(Reached::Gone)),
      Ok(Contact::Unavailable),
    );
    let free = released_picker(&fresh)?;
    assert_eq!(notify_if_current(&free, 42, send), Ok(Contact::Free));
    assert!(!notified.get());
    Ok(())
  }

  fn released_picker(fresh: &Path) -> Result<File, Box<dyn std::error::Error>> {
    let free = open_picker(&fresh.join("released.lock"))?;
    filesystem::write_lock_record(format_args!("42 previous")).run(&mut &free)?;

    Ok(free)
  }

  #[test]
  fn reopening_requires_a_live_lock_for_the_same_invocation()
  -> Result<(), Box<dyn std::error::Error>> {
    let fresh = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("reopen-window"),
    )?;
    let path = fresh.join("files.lock");
    assert_eq!(existing_owner(&path, "files"), Ok(WindowOwner::Absent));
    let mut handle = open_picker(&path)?;
    assert_eq!(take(&handle), Ok(Took::It));
    write_lock_record(&mut handle, "files /folder")?;
    assert_eq!(existing_owner(&path, "files"), Ok(WindowOwner::Absent));
    write_lock_record(&mut handle, "files")?;
    assert_eq!(existing_owner(&path, "files"), Ok(WindowOwner::Live));
    console_core_atomic_writes::run_shared(filesystem::unlock(), &handle)?;
    assert_eq!(existing_owner(&path, "files"), Ok(WindowOwner::Absent));
    Ok(())
  }

  #[test]
  fn the_lock_lives_under_the_sessions_own_runtime() {
    assert_eq!(
      under(Path::new("/run/user/1000"), Some("wayland-1"), "picker"),
      Ok(PathBuf::from(
        "/run/user/1000/console/picker-wayland-1.lock"
      ))
    );
    assert_eq!(
      under(Path::new("/run/user/1000"), None, "picker"),
      Ok(PathBuf::from(
        "/run/user/1000/console/picker-no-screen-named.lock"
      ))
    );
  }

  #[test]
  fn a_variable_set_to_nothing_has_not_named_a_screen() {
    assert_eq!(
      under(Path::new("/run/user/1000"), Some(""), "picker"),
      Ok(PathBuf::from(
        "/run/user/1000/console/picker-no-screen-named.lock"
      ))
    );
  }

  #[test]
  fn two_screens_under_one_runtime_are_two_locks() {
    let Ok(login) = under(Path::new("/run/user/1000"), Some("wayland-1"), "picker");
    let Ok(nested) = under(Path::new("/run/user/1000"), Some("wayland-7"), "picker");

    assert_ne!(login, nested);
  }

  #[test]
  fn the_file_says_who_is_holding_it_and_which_door_they_came_out_of() {
    assert_eq!(holder("1234 settings sound"), Ok((1234, "settings sound")));
    assert_eq!(holder("1234 "), Ok((1234, "")));
  }

  #[test]
  fn a_picker_on_its_way_has_a_pid_and_no_door() {
    assert_eq!(holder("1234"), Ok((1234, "")));
  }

  #[test]
  fn a_door_named_for_a_tab_it_was_not_given_is_the_name_on_its_own() {
    let Ok(name) = door("notifications ");

    assert_eq!(name, "notifications");
    assert_eq!(holder(&format!("1234 {name}")), Ok((1234, name)));
  }

  #[test]
  fn a_file_saying_nothing_names_no_one() {
    assert_eq!(holder(""), Ok((0, "")));
    assert_eq!(holder("what"), Ok((0, "")));
  }
}
