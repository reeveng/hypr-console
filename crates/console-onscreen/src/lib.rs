//! Whether something is on the screen, asked of the compositor.
//!
//! A panel names its own surface, so the question "is the menu up" is the
//! question "is there a layer called launcher with a height". The bar asks it
//! of the doors it draws, and anything else that says what is in front of you
//! asks it the same way.
//!
//! A crate of its own, and a small one, because of who has to ask. It began
//! inside `console-panel-user-interface`, which is the panel drawn in GTK, and the controller
//! daemon needs the same answer: what a button means depends on what is in
//! front of you, and the compositor is the one thing that knows. A daemon that
//! reads a pad twenty times a second should not be carrying a toolkit to find
//! that out.
//!
//! It is also the honest place to ask it from. Whether the keyboard is up was
//! kept in a file, and which profile the pad had before it went up in another
//! file, and both were written by whichever program happened to be running.
//! The compositor is not a second opinion about what is on its own screen.
//! The control center can intercept a swipe only within the outer margin
//! of the top bar.

use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::fmt;
use std::path::{Path, PathBuf};

use console_compositor::events::CompositorEvent;
use console_compositor::socket::Connection;
use console_core_atomic_writes::{
  Effect, Reader, Stored, Writer,
  filesystem::{self, FileSystem},
};
use console_core_never::Never;
use console_core_places::Locations;

pub mod focus;
pub mod homeward;

pub use homeward::{Hand, PadInput, WakeState, homeward, send_to_home, set_awake, set_hand};

#[derive(Debug)]
pub enum Error {
  Sessionless,
  Compositorless,
  Query(console_compositor::HyprctlError),
  Making(PathBuf, std::io::Error),
  Writing(console_core_atomic_writes::Unwritten),
  Removing(PathBuf, std::io::Error),
  Read(PathBuf, String),
  Unbound(std::io::Error),
  Sending(PathBuf, std::io::Error),
}

fn held_fault(error: &Error, to: &mut fmt::Formatter<'_>) -> fmt::Result {
  match error {
    Error::Writing(fault) => write!(to, "{fault}"),
    Error::Removing(at, fault) => write!(to, "{}: removing it: {fault}", at.display()),
    Error::Read(at, fault) => write!(to, "{}: reading it: {fault}", at.display()),
    Error::Unbound(fault) => write!(to, "no socket to say it on: {fault}"),
    Error::Sending(at, fault) => write!(to, "{}: {fault}", at.display()),
    Error::Sessionless => write!(
      to,
      "XDG_RUNTIME_DIR: nothing says where this session keeps what it is holding"
    ),
    Error::Compositorless => write!(
      to,
      "HYPRLAND_INSTANCE_SIGNATURE: there is no compositor to listen to"
    ),
    Error::Query(fault) => write!(to, "{fault}"),
    Error::Making(at, fault) => write!(to, "{}: making it: {fault}", at.display()),
  }
}

impl fmt::Display for Error {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Error::Sessionless => write!(
        to,
        "XDG_RUNTIME_DIR: nothing says where this session keeps what it is holding"
      ),
      Error::Compositorless => write!(
        to,
        "HYPRLAND_INSTANCE_SIGNATURE: there is no compositor to listen to"
      ),
      Error::Query(fault) => write!(to, "{fault}"),
      Error::Making(at, fault) => write!(to, "{}: making it: {fault}", at.display()),
      Error::Writing(_)
      | Error::Removing(_, _)
      | Error::Read(_, _)
      | Error::Unbound(_)
      | Error::Sending(_, _) => held_fault(self, to),
    }
  }
}

impl std::error::Error for Error {}

impl From<console_compositor::HyprctlError> for Error {
  fn from(fault: console_compositor::HyprctlError) -> Self {
    Error::Query(fault)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn screens<CompositorConnection: Connection>()
-> impl Effect<Vec<console_compositor::Layer>, Error, CompositorConnection> {
  |connection: &mut CompositorConnection| {
    console_compositor::ask(console_compositor::Layers)
      .run(connection)
      .map_err(Error::Query)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Up {
  OnScreen,
  NotThere,
}

impl From<bool> for Up {
  fn from(visible: bool) -> Self {
    match visible {
      true => Self::OnScreen,
      false => Self::NotThere,
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn is_open<CompositorConnection: Connection>(
  namespace: &str,
) -> impl Effect<Up, Error, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let layers = screens().run(connection)?;
    let Ok(up) = up(&layers, namespace);

    Ok(up)
  }
}

fn visible_layers<'a>(
  layers: &'a [console_compositor::Layer],
  namespace: &'a str,
) -> Result<impl Iterator<Item = &'a console_compositor::Layer>, Never> {
  Ok(
    layers
      .iter()
      .reject(move |layer| !layer.namespace.starts_with(namespace))
      .reject(|layer| {
        let Ok(drawn) = layer.visibility();

        drawn != console_compositor::Visible::Yes
      }),
  )
}

pub fn up(layers: &[console_compositor::Layer], namespace: &str) -> Result<Up, Never> {
  let Ok(mut drawn) = visible_layers(layers, namespace);

  Ok(match drawn.next() {
    Some(_layer) => Up::OnScreen,
    None => Up::NotThere,
  })
}

pub type Standing = console_compositor::Frame;

pub fn layer_state(
  layers: &[console_compositor::Layer],
  namespace: &str,
) -> Result<Option<Standing>, Never> {
  let Ok(mut drawn) = visible_layers(layers, namespace);

  let layer = match drawn.next() {
    Some(layer) => layer,
    None => return Ok(None),
  };

  layer.corner()
}

pub const SYSTEM_SURFACES: [&str; 9] = [
  "awww-daemon",
  "console-paper",
  "console-keyboard",
  "notifications",
  BAR,
  NOTIFICATION,
  HOME,
  CONTROL_CENTER,
  OVERVIEW_EDGE,
];

pub const BAR: &str = "console-bar";

pub const HOME: &str = "console-home";

pub const NOTIFICATION: &str = "console-notify";

pub const KEYBOARD: &str = "console-keyboard";

pub const INPUT_BINDING_PROMPT: &str = "console-input-binding-prompt";

pub const CONTROL_CENTER: &str = "console-control-center";

pub const CONTROL_CENTER_EDGE: u32 = 2;

pub const CONTROL_CENTER_PANEL: &str = "control-center-panel";

pub const OVERVIEW: &str = "console-overview";

pub const OVERVIEW_EDGE: &str = "console-overview-edge";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
  Covered,
  Clear,
}

impl From<bool> for Over {
  fn from(covered: bool) -> Self {
    match covered {
      true => Self::Covered,
      false => Self::Clear,
    }
  }
}

pub fn over_the_desktop(layers: &[console_compositor::Layer]) -> Result<Over, Never> {
  let over = layers
    .iter()
    .reject(|layer| {
      let Ok(drawn) = layer.visibility();

      drawn != console_compositor::Visible::Yes
    })
    .any(|layer| {
      !SYSTEM_SURFACES
        .iter()
        .any(|known| layer.namespace.starts_with(known))
    });

  Ok(Over::from(over))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focused {
  OurApp,
  SomethingElse,
}

impl From<bool> for Focused {
  fn from(ours: bool) -> Self {
    match ours {
      true => Self::OurApp,
      false => Self::SomethingElse,
    }
  }
}

pub fn focused(window: Option<&console_compositor::Window>) -> Result<Focused, Never> {
  let ours = window.is_some_and(|window_2| {
    console_core_internal_programs::APPS.iter().any(|app| {
      let Ok(named) = app.name();

      window_2.first_class == named
    })
  });

  Ok(Focused::from(ours))
}

#[must_use = "this effect does nothing until it is run"]
pub fn in_front<CompositorConnection: Connection>()
-> impl Effect<Focused, Error, CompositorConnection> {
  |connection: &mut CompositorConnection| {
    let window = console_compositor::ask(console_compositor::ActiveWindow).run(connection)?;
    let Ok(focused) = focused(window.as_ref());

    Ok(focused)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worth {
  Querying,
  Ignoring,
}

pub fn worth_asking_after(line: &str) -> Result<Worth, Never> {
  let stirred = console_compositor::events::read(line)?;

  Ok(match stirred {
    CompositorEvent::LayerOpened
    | CompositorEvent::LayerClosed
    | CompositorEvent::WindowFocused => Worth::Querying,
    CompositorEvent::WindowOpened(_)
    | CompositorEvent::WindowClosed(_)
    | CompositorEvent::WindowRenamed(_)
    | CompositorEvent::WindowMoved
    | CompositorEvent::WindowFloated
    | CompositorEvent::WindowPinned
    | CompositorEvent::WindowFilled
    | CompositorEvent::WorkspaceChanged
    | CompositorEvent::ScreenFocused
    | CompositorEvent::ConfigurationReloaded
    | CompositorEvent::Ignored => Worth::Ignoring,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn events<CompositorConnection: Connection>()
-> impl Effect<PathBuf, Error, CompositorConnection> {
  use console_compositor::socket::{Socket, Unplaced, socket};

  |connection: &mut CompositorConnection| {
    socket(Socket::Events)
      .run(connection)
      .map_err(|why| match why {
        Unplaced::Sessionless => Error::Sessionless,
        Unplaced::Compositorless | Unplaced::UsesConsoleControl => Error::Compositorless,
      })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn note<Places: Locations>() -> impl Effect<PathBuf, Error, Places> {
  |places: &mut Places| {
    let runtime = application_runtime().run(places)?;

    Ok(runtime.join("tab"))
  }
}

#[must_use = "this effect does nothing until it is run"]
fn application_runtime<Places: Locations>() -> impl Effect<PathBuf, Error, Places> {
  |places: &mut Places| {
    let Ok(configured) = console_core_places::application_runtime().run(places);

    configured.ok_or(Error::Sessionless)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn write_tab<Places: Locations, Files: FileSystem + Writer>(
  title: &str,
) -> impl Effect<(), Error, (Places, Files)> {
  move |(places, files): &mut (Places, Files)| {
    let at = note().run(places)?;

    match at.parent() {
      Some(parent) => {
        filesystem::create_folders(parent)
          .run(files)
          .map_err(|fault| Error::Making(parent.to_path_buf(), fault))?;
      }
      None => {}
    }

    console_core_atomic_writes::publish(&at, title.as_bytes())
      .run(files)
      .map_err(Error::Writing)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn forget_if_still<Places: Locations, Files: FileSystem + Reader>(
  said: &str,
) -> impl Effect<(), Error, (Places, Files)> {
  move |(places, files): &mut (Places, Files)| {
    let at = note().run(places)?;
    let front = read_tab(&at, files)?;

    match front.as_deref().map(|current| current.cmp(said)) {
      Some(Ordering::Equal) => remove_tab(at, files),
      Some(Ordering::Less | Ordering::Greater) | None => Ok(()),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn forget<Places: Locations, Files: FileSystem>() -> impl Effect<(), Error, (Places, Files)> {
  |(places, files): &mut (Places, Files)| {
    let at = note().run(places)?;

    remove_tab(at, files)
  }
}

fn remove_tab(at: PathBuf, files: &mut impl FileSystem) -> Result<(), Error> {
  match filesystem::remove_file(&at).run(files) {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(Error::Removing(at, fault)),
    },
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn tab<Places: Locations, Files: Reader>()
-> impl Effect<Option<String>, Error, (Places, Files)> {
  |(places, files): &mut (Places, Files)| {
    let at = note().run(places)?;

    read_tab(&at, files)
  }
}

fn read_tab(at: &Path, files: &mut impl Reader) -> Result<Option<String>, Error> {
  let Ok(held) = console_core_atomic_writes::read(at).run(files);

  match held {
    Stored::Text(said) => Ok(Some(said.trim().to_string())),
    Stored::Absent => Ok(None),
    Stored::Failed(fault) => Err(Error::Read(at.to_path_buf(), fault)),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tab<'a>(pub &'a str);

#[must_use = "this effect does nothing until it is run"]
pub fn open_on<'a, CompositorConnection: Connection, Files: Reader>(
  namespace: &'a str,
  wanted: Tab<'a>,
) -> impl Effect<Up, Error, (CompositorConnection, Files)> + 'a {
  move |(connection, files): &mut (CompositorConnection, Files)| {
    let surface = is_open(namespace).run(connection)?;

    match surface {
      Up::NotThere => Ok(Up::NotThere),
      Up::OnScreen => {
        let at = note().run(connection.locations())?;
        let front = read_tab(&at, files)?;

        Ok(Up::from(front.is_some_and(|said| said == wanted.0)))
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use super::*;
  use console_compositor::socket::SocketError;
  use std::error::Error;
  use std::ffi::OsString;
  use std::io;

  type Failure = Box<dyn Error>;

  fn layers(said: &str) -> Result<Vec<console_compositor::Layer>, Failure> {
    let listed = console_compositor::read(console_compositor::Layers, said)?;

    Ok(listed)
  }

  const NOTHING_UP: &str = r#"{"eDP-1":{"levels":{
        "0":[{"namespace":"console-paper","x":0,"y":0,"w":1920,"h":1600}],
        "2":[{"namespace":"console-bar","x":0,"y":0,"w":1920,"h":40}]}}}"#;

  #[test]
  fn a_door_nothing_opened_is_shut() -> Result<(), Failure> {
    let listed = layers(NOTHING_UP)?;

    assert_eq!(up(&listed, "launcher"), Ok(Up::NotThere));
    assert_eq!(up(&listed, "console-keyboard"), Ok(Up::NotThere));

    Ok(())
  }

  #[test]
  fn the_menu_being_on_the_screen_opens_its_door() -> Result<(), Failure> {
    let said = r#"{"eDP-1":{"levels":{
            "0":[{"namespace":"console-paper","x":0,"y":0,"w":1920,"h":1600}],
            "3":[{"namespace":"launcher","x":0,"y":0,"w":1920,"h":1562}]}}}"#;
    let listed = layers(said)?;

    assert_eq!(up(&listed, "launcher"), Ok(Up::OnScreen));
    assert_eq!(up(&listed, "console-keyboard"), Ok(Up::NotThere));

    Ok(())
  }

  #[test]
  fn the_name_wofi_used_opens_nothing() -> Result<(), Failure> {
    let said =
      r#"{"eDP-1":{"levels":{"3":[{"namespace":"launcher","x":0,"y":0,"w":1920,"h":1562}]}}}"#;
    let listed = layers(said)?;

    assert_eq!(up(&listed, "wofi"), Ok(Up::NotThere));

    Ok(())
  }

  #[test]
  fn another_panel_does_not_open_the_menus_door() -> Result<(), Failure> {
    let said = r#"{"eDP-1":{"levels":{"3":[{"namespace":"settings-panel","x":0,"y":0,"w":1920,"h":1562}]}}}"#;
    let listed = layers(said)?;

    assert_eq!(up(&listed, "launcher"), Ok(Up::NotThere));

    Ok(())
  }

  #[test]
  fn a_keyboard_with_no_height_is_a_keyboard_no_one_can_see() -> Result<(), Failure> {
    let hidden = r#"{"eDP-1":{"levels":{"3":[{"namespace":"console-keyboard","x":0,"y":0,"w":1920,"h":0}]}}}"#;
    let up_ = r#"{"eDP-1":{"levels":{"3":[{"namespace":"console-keyboard","x":0,"y":0,"w":1920,"h":520}]}}}"#;
    let listed = layers(hidden)?;

    assert_eq!(up(&listed, "console-keyboard"), Ok(Up::NotThere));

    let visible = layers(up_)?;

    assert_eq!(up(&visible, "console-keyboard"), Ok(Up::OnScreen));

    Ok(())
  }

  const A_PANEL: &str = r#"{"eDP-1":{"levels":{
        "2":[{"namespace":"console-bar","x":0,"y":0,"w":1920,"h":40}],
        "3":[{"namespace":"settings-panel","x":260,"y":140,"w":1400,"h":900}]}}}"#;

  struct TestPlaces;

  impl Locations for TestPlaces {
    fn variable(&mut self, name: &str) -> Result<Option<OsString>, Never> {
      match name {
        console_compositor::native::CONTROL_ENV => Ok(None),
        _ => {
          assert_eq!(name, console_compositor::session::SIGNATURE);
          Ok(Some(OsString::from("session")))
        }
      }
    }

    fn variable_text(&mut self, name: &str) -> Result<Option<String>, Never> {
      assert_eq!(name, "XDG_RUNTIME_DIR");

      Ok(Some("/test-runtime".to_owned()))
    }

    fn user_id(&mut self) -> Result<u32, Never> {
      Ok(1000)
    }

    fn user_directories(&mut self, _: &Path) -> Result<Stored, Never> {
      Ok(Stored::Absent)
    }
  }

  struct TestCompositor(TestPlaces);

  impl Connection for TestCompositor {
    type Places = TestPlaces;

    fn locations(&mut self) -> &mut TestPlaces {
      &mut self.0
    }

    fn exchange(&mut self, at: &Path, line: &str) -> Result<Vec<u8>, SocketError> {
      assert_eq!(at, Path::new("/test-runtime/hypr/session/.socket.sock"));
      assert_eq!(line, "j/layers");

      Ok(A_PANEL.as_bytes().to_vec())
    }
  }

  #[derive(Default)]
  struct TestTab {
    reads: u32,
  }

  impl Reader for TestTab {
    fn bytes_up_to(&mut self, at: &Path, _: u64) -> io::Result<Vec<u8>> {
      assert_eq!(at, Path::new("/test-runtime/console/tab"));
      self.reads = self.reads.within_limits_add(1);

      Ok(b"Display\n".to_vec())
    }
  }

  #[test]
  fn opening_on_a_tab_reads_its_note_only_for_a_visible_panel() -> Result<(), Failure> {
    let mut services = (TestCompositor(TestPlaces), TestTab::default());
    let missing = open_on("launcher", Tab("Display")).run(&mut services)?;
    assert_eq!(missing, Up::NotThere);
    assert_eq!(services.1.reads, 0);

    let visible = open_on("settings-panel", Tab("Display")).run(&mut services)?;
    assert_eq!(visible, Up::OnScreen);
    assert_eq!(services.1.reads, 1);
    let other_tab = open_on("settings-panel", Tab("Sound")).run(&mut services)?;
    assert_eq!(other_tab, Up::NotThere);

    Ok(())
  }

  #[test]
  fn a_surface_stands_where_the_compositor_says_it_does() -> Result<(), Failure> {
    let listed = layers(A_PANEL)?;

    assert_eq!(
      layer_state(&listed, "settings-panel"),
      Ok(Some(Standing {
        x: 260,
        y: 140,
        width: 1400,
        height: 900
      }))
    );

    Ok(())
  }

  #[test]
  fn nothing_is_standing_where_nothing_is_drawn() -> Result<(), Failure> {
    let listed = layers(A_PANEL)?;

    assert_eq!(layer_state(&listed, "launcher"), Ok(None));

    Ok(())
  }

  #[test]
  fn a_panel_no_one_can_see_is_standing_nowhere_either() -> Result<(), Failure> {
    let empty = r#"{"eDP-1":{"levels":{
            "3":[{"namespace":"settings-panel","x":260,"y":140,"w":1400,"h":0}]}}}"#;
    let listed = layers(empty)?;

    assert_eq!(up(&listed, "settings-panel"), Ok(Up::NotThere));
    assert_eq!(layer_state(&listed, "settings-panel"), Ok(None));

    Ok(())
  }

  #[test]
  fn a_corner_half_said_is_no_corner_rather_than_a_corner_with_nought_in_it()
  -> Result<(), Failure> {
    let half = r#"{"eDP-1":{"levels":{
            "3":[{"namespace":"settings-panel","y":140,"w":1400,"h":900}]}}}"#;
    let listed = layers(half)?;

    assert_eq!(
      up(&listed, "settings-panel"),
      Ok(Up::OnScreen),
      "it is on the screen"
    );
    assert_eq!(
      layer_state(&listed, "settings-panel"),
      Ok(None),
      "but not measurable"
    );

    Ok(())
  }

  #[test]
  fn only_a_layer_opening_or_closing_is_asked_after() {
    assert_eq!(
      worth_asking_after("openlayer>>console-keyboard"),
      Ok(Worth::Querying)
    );
    assert_eq!(
      worth_asking_after("closelayer>>launcher"),
      Ok(Worth::Querying)
    );
    assert_eq!(
      worth_asking_after("mousemove>>640,400"),
      Ok(Worth::Ignoring)
    );
    assert_eq!(
      worth_asking_after("openwindow>>a4f,3,alacritty,Alacritty"),
      Ok(Worth::Ignoring)
    );
    assert_eq!(worth_asking_after(""), Ok(Worth::Ignoring));
  }
}
