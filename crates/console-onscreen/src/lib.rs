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

use console_core_places::LocalPlaces;
use std::fmt;
use std::path::PathBuf;

use console_compositor::events::CompositorEvent;
use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::Stored;
use console_core_never::Never;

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
      Error::Writing(fault) => write!(to, "{fault}"),
      Error::Removing(at, fault) => write!(to, "{}: removing it: {fault}", at.display()),
      Error::Read(at, fault) => write!(to, "{}: reading it: {fault}", at.display()),
      Error::Unbound(fault) => write!(to, "no socket to say it on: {fault}"),
      Error::Sending(at, fault) => write!(to, "{}: {fault}", at.display()),
    }
  }
}

impl std::error::Error for Error {}

impl From<console_compositor::HyprctlError> for Error {
  fn from(fault: console_compositor::HyprctlError) -> Self {
    Error::Query(fault)
  }
}

fn runtime() -> Result<PathBuf, Error> {
  let Ok(runtime) = LocalPlaces::run(console_core_places::runtime());

  match runtime {
    Some(runtime_2) => Ok(runtime_2),
    None => Err(Error::Sessionless),
  }
}

pub fn screens() -> Result<Vec<console_compositor::Layer>, Error> {
  console_compositor::LocalCompositor::run(console_compositor::ask(console_compositor::Layers))
    .map_err(Error::Query)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Up {
  OnScreen,
  NotThere,
}

pub fn is_open(namespace: &str) -> Result<Up, Error> {
  let layers = screens()?;

  let Ok(up) = up(&layers, namespace);

  Ok(up)
}

fn visible_layers<'a>(
  layers: &'a [console_compositor::Layer],
  namespace: &'a str,
) -> Result<impl Iterator<Item = &'a console_compositor::Layer>, Never> {
  Ok(
    layers
      .iter()
      .filter(move |layer| layer.namespace.starts_with(namespace))
      .filter(|layer| {
        let Ok(drawn) = layer.visibility();

        drawn == console_compositor::Visible::Yes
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

pub const CONTROL_CENTER_PANEL: &str = "control-center-panel";

pub const OVERVIEW: &str = "console-overview";

pub const OVERVIEW_EDGE: &str = "console-overview-edge";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
  Some,
  None,
}

pub fn over_the_desktop(layers: &[console_compositor::Layer]) -> Result<Over, Never> {
  let over = layers
    .iter()
    .filter(|layer| {
      let Ok(drawn) = layer.visibility();

      drawn == console_compositor::Visible::Yes
    })
    .any(|layer| {
      !SYSTEM_SURFACES
        .iter()
        .any(|known| layer.namespace.starts_with(known))
    });

  Ok(match ::core::primitive::bool::then_some(over, ()) {
    ::core::option::Option::Some(()) => Over::Some,
    ::core::option::Option::None => Over::None,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focused {
  OurApp,
  SomethingElse,
}

pub fn focused(window: Option<&console_compositor::Window>) -> Result<Focused, Never> {
  let ours = window.is_some_and(|window_2| {
    console_core_internal_programs::APPS.iter().any(|app| {
      let Ok(named) = app.name();

      window_2.first_class == named
    })
  });

  Ok(match ::core::primitive::bool::then_some(ours, ()) {
    ::core::option::Option::Some(()) => Focused::OurApp,
    ::core::option::Option::None => Focused::SomethingElse,
  })
}

pub fn in_front() -> Result<Focused, Error> {
  let window = console_compositor::LocalCompositor::run(console_compositor::ask(
    console_compositor::ActiveWindow,
  ))?;

  let Ok(focused) = focused(window.as_ref());

  Ok(focused)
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

pub fn events() -> Result<PathBuf, Error> {
  use console_compositor::socket::{Socket, Unplaced, socket};

  console_compositor::LocalCompositor::run(socket(Socket::Events)).map_err(|why| match why {
    Unplaced::Sessionless => Error::Sessionless,
    Unplaced::Compositorless => Error::Compositorless,
  })
}

pub fn note() -> Result<PathBuf, Error> {
  let runtime = runtime()?;

  Ok(runtime.join(console_core_places::APPLICATION).join("tab"))
}

pub fn write_tab(tab: &str) -> Result<(), Error> {
  let note = note()?;

  match note.parent() {
    Some(above) => LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
      above,
    ))
    .map_err(|fault| Error::Making(above.to_path_buf(), fault))?,
    None => {}
  }

  LocalFiles::run(console_core_atomic_writes::publish(&note, tab.as_bytes()))
    .map_err(Error::Writing)
}

pub fn forget_if_still(said: &str) -> Result<(), Error> {
  let front = tab()?;

  match ::core::primitive::bool::then_some(front.as_deref() == Some(said), ()) {
    ::core::option::Option::Some(()) => forget(),
    ::core::option::Option::None => Ok(()),
  }
}

pub fn forget() -> Result<(), Error> {
  let note = note()?;

  match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(&note),
  ) {
    Ok(()) => Ok(()),
    Err(fault) => {
      match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => Ok(()),
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(Error::Removing(note, fault)),
      }
    }
  }
}

pub fn tab() -> Result<Option<String>, Error> {
  let note = note()?;

  let Ok(held) = LocalFiles::run(console_core_atomic_writes::read(&note));

  match held {
    Stored::Text(said) => Ok(Some(said.trim().to_string())),
    Stored::Absent => Ok(None),
    Stored::Failed(fault) => Err(Error::Read(note, fault)),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tab<'a>(pub &'a str);

pub fn open_on(namespace: &str, wanted: Tab<'_>) -> Result<Up, Error> {
  let surface = is_open(namespace)?;

  match surface {
    Up::NotThere => Ok(Up::NotThere),
    Up::OnScreen => {
      let front = tab()?;

      match ::core::primitive::bool::then_some(front.is_some_and(|said| said == wanted.0), ()) {
        ::core::option::Option::Some(()) => Ok(Up::OnScreen),
        ::core::option::Option::None => Ok(Up::NotThere),
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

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
