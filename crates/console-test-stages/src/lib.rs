//! Somewhere a check can be run, and what can be seen from there.
//!
//! A check says what someone did and what should have happened. Where it is
//! run decides how the doing is done and how much of the happening can be seen
//! at all.
//!
//! ```text
//! here      emulated devices, the daemon in this process, no machine
//!           involved. What can be seen is what the daemon decided to run.
//!
//! desktop   the device's own desktop, nested on this machine, and looked at.
//!           What this can answer that nothing else can is what color the
//!           screen is, and what it presses with is the pointer -- a finger
//!           needs uinput, and uinput belongs to the machine this is nested on
//!           rather than to the picture.
//!
//! panels    one panel, opened alone in the nested desktop and asked what it
//!           drew. The tier a change to a panel is tried in while it is being
//!           written: one program, a few seconds, no device. What it can answer
//!           is not whether a thing is drawn but whether a hand could use it.
//!
//! device    the Legion Go itself, over ssh. The pressing goes through
//!           InputPlumber's own SendEvent, so a button, a stick and a trigger
//!           all arrive exactly as the hardware's would, through the loaded
//!           profile; a finger arrives through the touchscreen `console-tap`
//!           makes, and the pointer through `console-point`. What can be seen
//!           is the machine: which workspace, which windows, how bright,
//!           whether the keyboard is up, which profile is loaded, and what
//!           color any place on the screen is.
//! ```
//!
//! The same check runs in more than one of them. It cannot assert the same
//! things in each, so it says what it needs to be able to see by which stage it
//! is written for, and a stage nothing is written for skips it and says so
//! rather than passing quietly.
//!
//! The last of them is someone's machine and is lent rather than given, so a
//! run there is bracketed by `putting_back`: what was true before anything was
//! pressed is read once, and put back once the last check has had its turn.
//! `stopping` is the same promise kept when a run is interrupted, which is the
//! moment it matters most.

use console_core_geometry::{Point, Size};
use console_core_never::Never;
use std::io;
use std::path::{Path, PathBuf};

pub mod baseline;
pub mod checking;
mod completion;
pub mod desktop;

pub mod device;
pub mod here;
pub mod lasting;
pub mod palette;
pub mod panels;
pub mod picture;
pub mod plug;
pub mod putting_back;
pub mod stopping;
pub mod watching;

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum Error {
    Machine(fault: std::io::Error) => "{fault}",
    RemoteCommand {
      host: String,
      command: String,
      status: std::process::ExitStatus,
      stderr: String,
    } =>
      "{host}: {command}: {status}: {stderr}",
    Scratch(fault: console_operating_system_temporary_directories::Unmade) => "{fault}",
    Unwritten(fault: console_operating_system_atomic_writes::Unwritten) => "{fault}",
    NoPointer(at: PathBuf) =>
      ("{} is not there, so nothing would be pressed: cargo build -p console-input-pointer", at.display()),
    AlreadyTaken(what: &'static str) =>
      "the picture has already been taken; {what} before looking",
    NoBus(at: PathBuf) => ("a bus of this check's own never listened on {}", at.display()),
    TookNoPicture(last: String) => "the nested desktop took no picture: {last}",
    NestedPictureGone => "the nested desktop took a picture and then had none",
    NoScreenSaid(at: PathBuf, reported: std::io::Error) =>
      ("{}: the nested desktop said nothing about its screen: {reported}", at.display()),
    NoScreenAtAll(at: PathBuf) =>
      ("{}: the nested desktop had no screen at all", at.display()),
    NoSize(at: PathBuf, named: String) =>
      ("{} says nothing about how big {named} is", at.display()),
    NoWindowsSaid(at: PathBuf, reported: std::io::Error) =>
      ("{}: the nested desktop said no windows: {reported}", at.display()),
    Query(reported: console_compositor::HyprctlError) => "{reported}",
    Pressing(reported: console_input_gamepad::GamepadError) => "{reported}",
    Layers(reported: serde_json::Error) => "layers: {reported}",
    Read(at: PathBuf, reported: std::io::Error) => ("{}: {reported}", at.display()),
    NotAPicture(
      at: PathBuf,
      reported: console_core_portable_network_graphics_files::PngError,
    ) =>
      ("{} is not a picture: {reported}", at.display()),
    OffTheEdge(spot: Point<i64>, room: Size<u32>) =>
      ("{},{} is off the edge of a {}x{} picture", spot.x, spot.y, room.width, room.height),
    Hostless =>
      "CONSOLE_HOST is not set, so there is no device to talk to. \
                Set it to the device, as in CONSOLE_HOST=root@handheld.",
    Unnamed(reported: console_deployment_device_name::Unnamed) => "{reported}",
    DeviceWroteNoPicture => "the device never wrote a picture to /tmp",
    DevicePictureGone => "the device took a picture and then had none",
    Undeclared(reported: console_device_screen::Undeclared) => "{reported}",
    NotInside(spot: Point<i32>, panel: String) =>
      ("({}, {}) is not a place inside {panel}", spot.x, spot.y),
    UnnamedKey => "a key with no name",
    NotBuilt(at: PathBuf) =>
      ("{} is not in target/debug, so there would be nothing to open: \
               cargo build --workspace", at.display()),
    Stale(at: PathBuf) =>
      ("{} was built before console-panel was last edited, so this would hold \
               today's rules against yesterday's panel: cargo build --workspace", at.display()),
    SaidNothingDrawn(program: String, reported: std::io::Error, why: String) =>
      "{program} said nothing about what it drew ({reported}):\n{why}",
    NotNested(program: String, why: String) =>
      "the desktop {program} was opened in did not come up as it was asked to:\n{why}",
    RenderError(reported: console_panel_user_interface::description::RenderError) =>
      "{reported}",
    DrewNothing(program: String) => "{program} drew nothing at all",
    OfferUnanswered(panel: String, missing: Vec<String>) =>
      ("{panel} offers something behind Y that no finger can reach: {}", missing.join(", ")),
    MarkWithoutOffer(panel: String) => "{panel} draws a mark for an offer it does not make",
    TooManyMarks(panel: String, marks: u32) =>
      "{panel} draws {marks} marks for Y where a card with one subject wants one",
    OutOfReach(panel: String, room: (i32, i32), off: Vec<String>) =>
      ("{panel} draws these where a hand cannot land, in a room of {room:?}: {}", off.join(", ")),
    NoWayOut(panel: String, tab: String) => "{panel} draws no way out, on the {tab} tab",
    Hidden(panel: String, missing: Vec<String>) =>
      ("{panel} carries what it never drew: {}", missing.join("; ")),
  }
}

impl std::error::Error for Error {}

impl From<console_compositor::HyprctlError> for Error {
  fn from(fault: console_compositor::HyprctlError) -> Self {
    Error::Query(fault)
  }
}

impl From<console_input_gamepad::GamepadError> for Error {
  fn from(fault: console_input_gamepad::GamepadError) -> Self {
    Error::Pressing(fault)
  }
}

impl From<console_deployment_device_name::Unnamed> for Error {
  fn from(fault: console_deployment_device_name::Unnamed) -> Self {
    Error::Unnamed(fault)
  }
}

impl From<console_device_screen::Undeclared> for Error {
  fn from(fault: console_device_screen::Undeclared) -> Self {
    Error::Undeclared(fault)
  }
}

impl From<console_panel_user_interface::description::RenderError> for Error {
  fn from(fault: console_panel_user_interface::description::RenderError) -> Self {
    Error::RenderError(fault)
  }
}

pub fn screen() -> Result<console_device_screen::Screen, Error> {
  let Ok(root) = root();
  let written = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(root.join(console_device_screen::CONFIGURATION)),
  )
  .map_err(Error::Machine)?;

  console_device_screen::Screen::read(&written).map_err(Error::Undeclared)
}

pub fn root() -> Result<std::path::PathBuf, console_core_never::Never> {
  let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
  let from = match manifest.ancestors().nth(2) {
    Some(checkout) => checkout.to_path_buf(),
    None => manifest.to_path_buf(),
  };

  Ok(
    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::canonicalize(&from),
    ) {
      Ok(tidied) => tidied,
      Err(_sandboxed) => from,
    },
  )
}

struct RuntimeName(String);

impl RuntimeName {
  fn desktop(process: u32) -> Result<Self, Never> {
    Ok(Self(format!("console-desktop-{process}")))
  }

  fn panel(instance: u32) -> Result<Self, Never> {
    let process = std::process::id();

    Ok(Self(format!("console-panel-{process}-{instance}")))
  }
}

impl AsRef<Path> for RuntimeName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn missing_is_removed(action: io::Result<()>) -> io::Result<()> {
  match action {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(fault),
    },
  }
}

fn remove_scratch(path: &Path) -> Result<(), Never> {
  match missing_is_removed(console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_folder_tree(path),
  )) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("removing stage scratch {}: {fault}", path.display());
    }
  }

  Ok(())
}
