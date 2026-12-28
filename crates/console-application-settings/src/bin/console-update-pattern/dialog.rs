//! Draw update approval with the lock screen's credential controls.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_color::palette::Wearing;
use console_core_geometry::{Containment, Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_input_event_devices::presses::ButtonPress;
use console_lock_screen::Method;
use console_lock_screen::controls::{
  self, Key, MethodTabs, PasswordKeyboard, Style, TabFocus, TabInput,
};
use console_login_greeter::greeting::{Greeting, Status};
use console_login_greeter::picture::{self, FONT, from_the_room};
use console_login_greeter::session::{press, touch};
use console_login_pattern::{Clicked, Direction, Pattern, Secret, Target, Touch};
use console_login_window::password::{Entry, Password};
use console_panel_user_interface::keys::TabMotion;
use console_panel_user_interface::ui::painting::{Rendered, painter};
use console_panel_user_interface::ui::shapes::{Edge, Font, Panel, Round, Shape, Text, Weight};
use console_panel_user_interface::ui::surface::{
  Anchor, Closed, KeyPress, Keyboard, Keysym, Margin, PhysicalKeyPress, PointerEvent, Room,
  Surface, Under, Wanted,
};

use super::{Approval, DialogError, WHO};

const CLOSE: Rectangle<i32> = Rectangle {
  origin: Point { x: 358, y: -59 },
  size: Size {
    width: 82,
    height: 40,
  },
};

pub(super) enum Proof {
  Fingerprint,
  Pattern(Secret),
  Password(Password),
}

impl Proof {
  pub(super) fn method(&self) -> Result<Method, Never> {
    Ok(match self {
      Self::Fingerprint => Method::Fingerprint,
      Self::Pattern(_) => Method::Pattern,
      Self::Password(_) => Method::Password,
    })
  }
}

#[derive(Clone, Copy)]
pub(super) struct Selection<'a> {
  pub methods: &'a [Method],
  pub preferred: Option<Method>,
  pub feedback: Option<&'static str>,
}

enum Outcome {
  AwaitingInput,
  Dismissed,
  Submitted(Proof),
}

enum Credential {
  Unavailable,
  Fingerprint,
  Pattern(Pattern),
  Password {
    password: Password,
    keyboard: PasswordKeyboard,
  },
}

impl Credential {
  fn selected(method: Option<Method>) -> Result<Self, Never> {
    Ok(match method {
      Some(Method::Fingerprint) => Self::Fingerprint,
      Some(Method::Pattern) => {
        let Ok(pattern) = Pattern::new();
        Self::Pattern(pattern)
      }
      Some(Method::Password) => Self::Password {
        password: Password::default(),
        keyboard: PasswordKeyboard::default(),
      },
      None => Self::Unavailable,
    })
  }

  fn method(&self) -> Result<Option<Method>, Never> {
    Ok(match self {
      Self::Unavailable => None,
      Self::Fingerprint => Some(Method::Fingerprint),
      Self::Pattern(_) => Some(Method::Pattern),
      Self::Password { .. } => Some(Method::Password),
    })
  }
}

struct Dialog<'a> {
  methods: &'a [Method],
  credential: Credential,
  tabs: MethodTabs,
  focus: Focus,
  feedback: Option<&'static str>,
}

#[derive(Clone, Copy)]
enum Focus {
  Credential,
  Cancel,
}

impl<'a> Dialog<'a> {
  fn new(selection: Selection<'a>) -> Result<Self, Never> {
    let opening = selection
      .preferred
      .reject(|method| !selection.methods.contains(method));
    let Ok(credential) =
      Credential::selected(opening.or_else(|| selection.methods.first().copied()));
    Ok(Self {
      methods: selection.methods,
      credential,
      tabs: MethodTabs::default(),
      focus: Focus::Credential,
      feedback: selection.feedback,
    })
  }

  fn select(&mut self, method: Method) -> Result<Outcome, Never> {
    self.focus = Focus::Credential;
    let Ok(current) = self.credential.method();

    match (current, method) {
      (Some(Method::Fingerprint), Method::Fingerprint)
      | (Some(Method::Pattern), Method::Pattern)
      | (Some(Method::Password), Method::Password) => {}
      _ => {
        let Ok(credential) = Credential::selected(Some(method));
        self.credential = credential;
        self.feedback = None;
      }
    }

    Ok(Outcome::AwaitingInput)
  }

  fn cycle(&mut self, motion: TabMotion) -> Result<Outcome, Never> {
    let Ok(current) = self.credential.method();
    let Ok(next) = controls::method_for_tab(self.methods.iter().copied(), current, motion);

    match next {
      Some(method) => self.select(method),
      None => Ok(Outcome::AwaitingInput),
    }
  }

  fn key(&mut self, physical: PhysicalKeyPress) -> Result<Outcome, Never> {
    let Ok(continued) = self.tab_key(physical);

    match continued {
      Some(outcome) => Ok(outcome),
      None => self.credential_key(physical.translated),
    }
  }

  fn tab_key(&mut self, physical: PhysicalKeyPress) -> Result<Option<Outcome>, Never> {
    let tab_focus = match (self.focus, &self.credential) {
      (Focus::Credential, Credential::Password { .. }) => TabFocus::Password,
      (Focus::Cancel, _)
      | (
        Focus::Credential,
        Credential::Unavailable | Credential::Fingerprint | Credential::Pattern(_),
      ) => TabFocus::Navigation,
    };

    match self.tabs.key(physical, tab_focus) {
      Ok(TabInput::Switch(motion)) => {
        let Ok(outcome) = self.cycle(motion);

        Ok(Some(outcome))
      }
      Ok(TabInput::Consumed) => Ok(Some(Outcome::AwaitingInput)),
      Ok(TabInput::Continue) => Ok(None),
    }
  }

  fn credential_key(&mut self, key: KeyPress) -> Result<Outcome, Never> {
    match (self.focus, key.key) {
      (_, Keysym::Escape)
      | (Focus::Cancel, Keysym::Return | Keysym::KP_Enter | Keysym::space | Keysym::BackSpace) => {
        Ok(Outcome::Dismissed)
      }
      (Focus::Cancel, _) => {
        self.focus = Focus::Credential;

        Ok(Outcome::AwaitingInput)
      }
      (Focus::Credential, _) => self.credential_press(key),
    }
  }

  fn credential_press(&mut self, key: KeyPress) -> Result<Outcome, Never> {
    match (&mut self.credential, key.key) {
      (
        Credential::Pattern(Pattern {
          at: Target::Login, ..
        }),
        Keysym::Down,
      ) => self.cycle(TabMotion::Next),
      (
        Credential::Pattern(Pattern {
          at: Target::Dot(0), ..
        }),
        Keysym::Up,
      ) => self.focus_cancel(),
      (Credential::Pattern(pattern), symbol) => {
        let Ok(button) = press(symbol);

        pattern_press(pattern, button, &mut self.feedback)
      }
      (Credential::Unavailable | Credential::Fingerprint | Credential::Password { .. }, _) => {
        self.method_key(key)
      }
    }
  }

  fn focus_cancel(&mut self) -> Result<Outcome, Never> {
    self.focus = Focus::Cancel;

    Ok(Outcome::AwaitingInput)
  }

  fn method_key(&mut self, key: KeyPress) -> Result<Outcome, Never> {
    match (&mut self.credential, key.key) {
      (_, Keysym::Up) => self.focus_cancel(),
      (Credential::Unavailable | Credential::Pattern(_), _) => Ok(Outcome::AwaitingInput),
      (_, Keysym::Left) => self.cycle(TabMotion::Previous(1)),
      (_, Keysym::Right | Keysym::Down) => self.cycle(TabMotion::Next),
      (method, _) => enter_credential(method, key),
    }
  }

  fn pointer(
    &mut self,
    event: PointerEvent,
    canvas: Size<u32>,
    verb: &'static str,
  ) -> Result<Outcome, Never> {
    let Ok(touched) = touch(event, Some(canvas));

    match touched {
      Some(Touch::Down(at)) => self.tap(at, verb),
      Some(movement @ (Touch::Moved(_) | Touch::Up | Touch::Cancelled)) => self.trace(movement),
      None => Ok(Outcome::AwaitingInput),
    }
  }

  fn tap(&mut self, at: Point<i32>, verb: &'static str) -> Result<Outcome, Never> {
    match CLOSE.contains(at) {
      Ok(Containment::Inside) => return Ok(Outcome::Dismissed),
      Ok(Containment::Outside) => {}
    }

    self.focus = Focus::Credential;
    let Ok(mut tabs) = controls::tabs(self.methods.iter().copied());

    match tabs.find(|(_, area)| area.contains(at) == Ok(Containment::Inside)) {
      Some((method, _)) => self.select(method),
      None => self.tap_body(at, verb),
    }
  }

  fn tap_body(&mut self, at: Point<i32>, verb: &'static str) -> Result<Outcome, Never> {
    match &mut self.credential {
      Credential::Fingerprint => fingerprint_tap(at),
      Credential::Password { password, keyboard } => password_tap(password, keyboard, at, verb),
      Credential::Pattern(_) => self.trace(Touch::Down(at)),
      Credential::Unavailable => Ok(Outcome::AwaitingInput),
    }
  }

  fn trace(&mut self, touched: Touch) -> Result<Outcome, Never> {
    match &mut self.credential {
      Credential::Pattern(pattern) => {
        let Ok(clicked) = pattern.touch(touched);
        pattern_clicked(pattern, clicked, &mut self.feedback)
      }
      Credential::Fingerprint | Credential::Password { .. } | Credential::Unavailable => {
        Ok(Outcome::AwaitingInput)
      }
    }
  }
}

fn fingerprint_tap(at: Point<i32>) -> Result<Outcome, Never> {
  Ok(match controls::FINGERPRINT.contains(at) {
    Ok(Containment::Inside) => Outcome::Submitted(Proof::Fingerprint),
    Ok(Containment::Outside) => Outcome::AwaitingInput,
  })
}

fn password_tap(
  password: &mut Password,
  keyboard: &mut PasswordKeyboard,
  at: Point<i32>,
  verb: &'static str,
) -> Result<Outcome, Never> {
  let Ok(keys) = keyboard.controls(verb);

  match keys
    .into_iter()
    .find(|key| key.area.contains(at) == Ok(Containment::Inside))
  {
    Some(key) => password_key(password, keyboard, key.action),
    None => Ok(Outcome::AwaitingInput),
  }
}

fn pattern_press(
  pattern: &mut Pattern,
  button: Option<ButtonPress>,
  feedback: &mut Option<&'static str>,
) -> Result<Outcome, Never> {
  match button {
    Some(ButtonPress::Choose) => {
      let Ok(clicked) = pattern.click();

      pattern_clicked(pattern, clicked, feedback)
    }
    Some(ButtonPress::Back) => {
      let Ok(undone) = pattern.undone();
      *pattern = undone;

      Ok(Outcome::AwaitingInput)
    }
    Some(
      direction @ (ButtonPress::Up | ButtonPress::Down | ButtonPress::Left | ButtonPress::Right),
    ) => move_pattern(pattern, direction),
    None => Ok(Outcome::AwaitingInput),
  }
}

fn move_pattern(pattern: &mut Pattern, button: ButtonPress) -> Result<Outcome, Never> {
  let direction = match button {
    ButtonPress::Left => Direction::Left,
    ButtonPress::Right => Direction::Right,
    ButtonPress::Up => Direction::Up,
    ButtonPress::Down => Direction::Down,
    ButtonPress::Choose | ButtonPress::Back => return Ok(Outcome::AwaitingInput),
  };
  let Ok(moved) = pattern.moved(direction);
  *pattern = moved;

  Ok(Outcome::AwaitingInput)
}

fn pattern_clicked(
  pattern: &mut Pattern,
  clicked: Clicked,
  feedback: &mut Option<&'static str>,
) -> Result<Outcome, Never> {
  Ok(match clicked {
    Clicked::Traced(traced) => {
      *pattern = traced;
      Outcome::AwaitingInput
    }
    Clicked::Submitted(secret) => match pattern.path.len() {
      0..=3 => {
        let Ok(cleared) = pattern.cleared();
        *pattern = cleared;
        *feedback = Some("Join at least four dots.");
        Outcome::AwaitingInput
      }
      _ => Outcome::Submitted(Proof::Pattern(secret)),
    },
  })
}

fn password_key(
  password: &mut Password,
  keyboard: &mut PasswordKeyboard,
  key: Key,
) -> Result<Outcome, Never> {
  match key {
    Key::Type(letter) => {
      let Ok(()) = password.push(letter);

      Ok(Outcome::AwaitingInput)
    }
    Key::Erase => {
      let Ok(()) = password.erase();

      Ok(Outcome::AwaitingInput)
    }
    Key::Shift => {
      let Ok(()) = keyboard.shift();

      Ok(Outcome::AwaitingInput)
    }
    Key::Symbols => {
      let Ok(()) = keyboard.symbols();

      Ok(Outcome::AwaitingInput)
    }
    Key::Submit => submit_password(password),
  }
}

fn submit_password(password: &mut Password) -> Result<Outcome, Never> {
  let Ok(entry) = password.entry();

  Ok(match entry {
    Entry::Entered => Outcome::Submitted(Proof::Password(std::mem::take(password))),
    Entry::Empty => Outcome::AwaitingInput,
  })
}

fn erase_password(password: &mut Password, modifiers: u32) -> Result<Outcome, Never> {
  let Ok(()) = match (modifiers & KeyPress::CONTROL).cmp(&0) {
    std::cmp::Ordering::Equal => password.erase(),
    std::cmp::Ordering::Greater | std::cmp::Ordering::Less => password.erase_previous_word(),
  };

  Ok(Outcome::AwaitingInput)
}

fn enter_credential(method: &mut Credential, key: KeyPress) -> Result<Outcome, Never> {
  match (method, key.key) {
    (Credential::Fingerprint, Keysym::Return | Keysym::KP_Enter | Keysym::space) => {
      Ok(Outcome::Submitted(Proof::Fingerprint))
    }
    (Credential::Password { password, keyboard }, Keysym::Return | Keysym::KP_Enter) => {
      password_key(password, keyboard, Key::Submit)
    }
    (Credential::Password { password, .. }, Keysym::BackSpace) => {
      erase_password(password, key.modifiers)
    }
    (Credential::Password { password, keyboard }, symbol) => {
      type_password(password, keyboard, symbol)
    }
    (Credential::Unavailable | Credential::Fingerprint | Credential::Pattern(_), _) => {
      Ok(Outcome::AwaitingInput)
    }
  }
}

fn type_password(
  password: &mut Password,
  keyboard: &mut PasswordKeyboard,
  letter: Keysym,
) -> Result<Outcome, Never> {
  let Ok(translated) = letter.char();

  match translated {
    Some(character) => password_key(password, keyboard, Key::Type(character)),
    None => Ok(Outcome::AwaitingInput),
  }
}

pub(super) fn prompt(
  approval: Approval<'_>,
  selection: Selection<'_>,
  wearing: &Wearing,
) -> Result<Option<Proof>, DialogError> {
  let mut surface = Surface::run(Surface::connect())?;
  surface.perform(Surface::show(&Wanted {
    namespace: WHO.to_owned(),
    anchor: Anchor::Whole,
    size: Size {
      width: 0,
      height: 0,
    },
    margin: Margin::default(),
    keyboard: Keyboard::Takes,
    room: Room::Over,
    under: Under::None,
  }))?;
  let Ok(dialog) = Dialog::new(selection);
  let starting_window = Window {
    surface,
    dialog,
    rendered: Rendered::default(),
  };

  let turned = iterate(starting_window, |window| {
    prompt_step(window, approval, wearing)
  })?;

  turned
}

struct Window<'a> {
  surface: Surface,
  dialog: Dialog<'a>,
  rendered: Rendered,
}

fn prompt_step<'a>(
  mut window: Window<'a>,
  approval: Approval<'_>,
  wearing: &Wearing,
) -> Result<Step<Window<'a>, Result<Option<Proof>, DialogError>>, Never> {
  Ok(match window.turn(approval, wearing) {
    Ok(Outcome::AwaitingInput) => Step::Again(window),
    Ok(Outcome::Dismissed) => Step::Halt(Ok(None)),
    Ok(Outcome::Submitted(proof)) => Step::Halt(Ok(Some(proof))),
    Err(fault) => Step::Halt(Err(fault)),
  })
}

impl Window<'_> {
  fn turn(&mut self, approval: Approval<'_>, wearing: &Wearing) -> Result<Outcome, DialogError> {
    match self.surface.closed() {
      Ok(Closed::Yes) => return Ok(Outcome::Dismissed),
      Ok(Closed::No) => {}
    }

    let acted = self.read_input(approval, wearing)?;

    match acted {
      Some(outcome) => Ok(outcome),
      None => self.turn_awaiting_input(),
    }
  }

  fn turn_awaiting_input(&mut self) -> Result<Outcome, DialogError> {
    self.surface.perform(Surface::wait(&[], None))?;

    Ok(Outcome::AwaitingInput)
  }

  fn read_input(
    &mut self,
    approval: Approval<'_>,
    wearing: &Wearing,
  ) -> Result<Option<Outcome>, DialogError> {
    match self.surface.logical() {
      Ok(Some(canvas)) => self.canvas_input(canvas, approval, wearing),
      Ok(None) => Ok(None),
    }
  }

  fn canvas_input(
    &mut self,
    canvas: Size<u32>,
    approval: Approval<'_>,
    wearing: &Wearing,
  ) -> Result<Option<Outcome>, DialogError> {
    let Ok(outcome) = self.input(canvas, approval.verb);

    match outcome {
      Outcome::AwaitingInput => {
        self.paint(canvas, approval, wearing)?;

        Ok(None)
      }
      Outcome::Dismissed | Outcome::Submitted(_) => Ok(Some(outcome)),
    }
  }

  fn input(&mut self, canvas: Size<u32>, verb: &'static str) -> Result<Outcome, Never> {
    let Ok(keys) = self.surface.physical_key_presses();
    let Ok(from_keys) = self.keys_outcome(keys);

    match from_keys {
      Some(outcome) => Ok(outcome),
      None => {
        let Ok(pointers) = self.surface.pointer_events();

        self.pointer_outcome(pointers, canvas, verb)
      }
    }
  }

  fn keys_outcome(&mut self, keys: Vec<PhysicalKeyPress>) -> Result<Option<Outcome>, Never> {
    for key in keys {
      let Ok(outcome) = self.dialog.key(key);

      match outcome {
        Outcome::AwaitingInput => {}
        Outcome::Dismissed | Outcome::Submitted(_) => return Ok(Some(outcome)),
      }
    }

    Ok(None)
  }

  fn pointer_outcome(
    &mut self,
    pointers: Vec<PointerEvent>,
    canvas: Size<u32>,
    verb: &'static str,
  ) -> Result<Outcome, Never> {
    for event in pointers {
      let Ok(outcome) = self.dialog.pointer(event, canvas, verb);

      match outcome {
        Outcome::AwaitingInput => {}
        Outcome::Dismissed | Outcome::Submitted(_) => return Ok(outcome),
      }
    }

    Ok(Outcome::AwaitingInput)
  }

  fn paint(
    &mut self,
    canvas: Size<u32>,
    approval: Approval<'_>,
    wearing: &Wearing,
  ) -> Result<(), DialogError> {
    let Ok(shapes) = self.dialog.shapes(canvas, approval, wearing);

    match self.rendered.wanted(shapes) {
      Ok(Some(drawing)) => {
        let Ok(()) = self.surface.resize(canvas);
        let Ok(paint) = painter(canvas, drawing, WHO);
        self.surface.perform(Surface::redraw(paint))?;
      }
      Ok(None) => {}
    }

    Ok(())
  }
}

impl Dialog<'_> {
  fn shapes(
    &self,
    canvas: Size<u32>,
    approval: Approval<'_>,
    wearing: &Wearing,
  ) -> Result<Vec<Shape>, Never> {
    let Ok(mut shapes) = self.body(canvas, approval.verb, wearing);
    let Ok(current) = self.credential.method();
    let Ok(tabs) = controls::tabs(self.methods.iter().copied());

    for (method, area) in tabs {
      let Ok(label) = method.label();
      let Ok(style) = Style::for_tab(current, method);
      let Ok(()) = controls::panel(canvas, wearing, area, style, label, &mut shapes);
    }

    let Ok(title) = heading(canvas, Point { x: 0, y: -63 }, 354, approval.title, wearing);
    let Ok(release) = heading(
      canvas,
      Point { x: 0, y: -33 },
      354,
      approval.release,
      wearing,
    );
    shapes.extend([title, release]);
    let cancel_style = match self.focus {
      Focus::Credential => Style::Ordinary,
      Focus::Cancel => Style::Highlighted,
    };
    let Ok(()) = controls::panel(canvas, wearing, CLOSE, cancel_style, "Cancel", &mut shapes);

    match self.feedback {
      Some(note) => {
        let Ok(at) = controls::bounds(Point { x: 0, y: 479 }, 440);
        let Ok(()) = controls::panel(canvas, wearing, at, Style::Ordinary, note, &mut shapes);
      }
      None => {}
    }

    Ok(shapes)
  }

  fn body(
    &self,
    canvas: Size<u32>,
    verb: &'static str,
    wearing: &Wearing,
  ) -> Result<Vec<Shape>, Never> {
    let mut shapes = vec![Shape::Panel(Panel {
      at: Point { x: 0, y: 0 },
      size: canvas,
      round: Round(0),
      fill: wearing.ground,
      edge: Edge::None,
    })];

    match &self.credential {
      Credential::Pattern(pattern) => {
        return picture::render(
          &Greeting {
            pattern: pattern.clone(),
            status: Status::Waiting,
          },
          wearing,
          canvas,
          verb,
        );
      }
      Credential::Unavailable => {
        let Ok(at) = controls::bounds(Point { x: 0, y: 224 }, 440);
        let Ok(()) = controls::panel(
          canvas,
          wearing,
          at,
          Style::Ordinary,
          "No update approval methods available",
          &mut shapes,
        );
      }
      Credential::Fingerprint => {
        let Ok(()) = controls::panel(
          canvas,
          wearing,
          controls::FINGERPRINT,
          Style::Highlighted,
          "Use fingerprint",
          &mut shapes,
        );
      }
      Credential::Password { password, keyboard } => {
        let Ok(()) = password_shapes(
          PasswordDrawing {
            password,
            keyboard,
            verb,
            wearing,
          },
          canvas,
          &mut shapes,
        );
      }
    }

    Ok(shapes)
  }
}

fn heading(
  canvas: Size<u32>,
  at: Point<i32>,
  width: i32,
  said: &str,
  wearing: &Wearing,
) -> Result<Shape, Never> {
  let Ok(opening) = from_the_room(canvas, at);
  let Ok(end) = from_the_room(
    canvas,
    Point {
      x: at.x.within_limits_add(width),
      y: at.y.within_limits_add(22),
    },
  );
  Ok(Shape::Text(Text {
    at: opening,
    width: end.x.abs_diff(opening.x),
    said: said.to_owned(),
    weight: Weight::Bold,
    font: Font {
      family: FONT.to_owned(),
      height: end.y.abs_diff(opening.y),
    },
    ink: wearing.text,
  }))
}

struct PasswordDrawing<'a> {
  password: &'a Password,
  keyboard: &'a PasswordKeyboard,
  verb: &'static str,
  wearing: &'a Wearing,
}

fn password_shapes(
  drawing: PasswordDrawing<'_>,
  canvas: Size<u32>,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Ok(mask) = drawing.password.mask();
  let Ok(keys) = drawing.keyboard.controls(drawing.verb);
  let Ok(()) = controls::panel(
    canvas,
    drawing.wearing,
    controls::PASSWORD_LABEL,
    Style::Ordinary,
    "Account password",
    shapes,
  );
  let Ok(()) = controls::panel(
    canvas,
    drawing.wearing,
    controls::PASSWORD_FIELD,
    Style::Ordinary,
    &mask,
    shapes,
  );

  for key in keys {
    let Ok(()) = controls::panel(
      canvas,
      drawing.wearing,
      key.area,
      Style::Ordinary,
      key.label,
      shapes,
    );
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use console_input_event_devices::KeyCode;

  use super::*;

  #[must_use]
  fn key_at(code: KeyCode, symbol: Keysym, modifiers: u32) -> Result<PhysicalKeyPress, Never> {
    let Ok(translated) = KeyPress::with_modifiers(symbol, modifiers);
    Ok(PhysicalKeyPress {
      code: u32::from(code.0),
      depressed_modifiers: modifiers,
      translated,
    })
  }

  #[test]
  fn tabs_switch_credentials_and_clear_the_password() {
    let Ok(mut dialog) = Dialog::new(Selection {
      methods: &[Method::Fingerprint, Method::Password],
      preferred: Some(Method::Password),
      feedback: None,
    });
    let Ok(typed) = key_at(KeyCode::KEY_A, Keysym::a, 0);
    let Ok(tab) = key_at(KeyCode::KEY_TAB, Keysym::Tab, 0);
    let Ok(enter) = key_at(KeyCode::KEY_ENTER, Keysym::Return, 0);

    assert!(matches!(dialog.key(typed), Ok(Outcome::AwaitingInput)));
    assert!(matches!(dialog.key(tab), Ok(Outcome::AwaitingInput)));
    assert_eq!(dialog.credential.method(), Ok(Some(Method::Fingerprint)));
    assert!(matches!(
      dialog.key(enter),
      Ok(Outcome::Submitted(Proof::Fingerprint))
    ));
    assert!(matches!(dialog.key(tab), Ok(Outcome::AwaitingInput)));
    assert_eq!(dialog.credential.method(), Ok(Some(Method::Password)));
    assert!(matches!(dialog.key(enter), Ok(Outcome::AwaitingInput)));
  }

  #[test]
  fn shortcut_direction_follows_the_order_of_the_credential_tabs() {
    let Ok(mut dialog) = Dialog::new(Selection {
      methods: &Method::ALL,
      preferred: Some(Method::Pattern),
      feedback: None,
    });
    let Ok(previous) = key_at(KeyCode::KEY_H, Keysym::M, 1);
    let Ok(next) = key_at(KeyCode::KEY_L, Keysym::I, 1);
    let Ok(page_up) = key_at(KeyCode::KEY_PAGEUP, Keysym::Page_Up, 0);
    let Ok(page_down) = key_at(KeyCode::KEY_PAGEDOWN, Keysym::Page_Down, 0);
    let Ok(shift_tab) = key_at(KeyCode::KEY_TAB, Keysym::ISO_Left_Tab, 1);

    for (press, method) in [
      (previous, Method::Fingerprint),
      (next, Method::Pattern),
      (next, Method::Password),
      (page_up, Method::Pattern),
      (page_down, Method::Password),
      (shift_tab, Method::Pattern),
    ] {
      assert!(matches!(dialog.key(press), Ok(Outcome::AwaitingInput)));
      assert_eq!(dialog.credential.method(), Ok(Some(method)));
    }
  }

  #[test]
  fn the_scaled_cancel_button_dismisses_the_prompt() {
    let Ok(mut dialog) = Dialog::new(Selection {
      methods: &[Method::Pattern],
      preferred: None,
      feedback: None,
    });
    let canvas = Size {
      width: 400,
      height: 420,
    };
    let Ok(at) = from_the_room(canvas, Point { x: 399, y: -39 });
    let event = PointerEvent::Down {
      at: (f64::from(at.x), f64::from(at.y)),
    };

    assert!(matches!(
      dialog.pointer(event, canvas, "Install"),
      Ok(Outcome::Dismissed)
    ));

    let Ok(up) = key_at(KeyCode::KEY_UP, Keysym::Up, 0);
    let Ok(choose) = key_at(KeyCode::KEY_ENTER, Keysym::Return, 0);
    assert!(matches!(dialog.key(up), Ok(Outcome::AwaitingInput)));
    assert!(matches!(dialog.key(choose), Ok(Outcome::Dismissed)));
  }

  #[test]
  fn a_pattern_can_be_submitted_from_the_gamepad() {
    let Ok(mut dialog) = Dialog::new(Selection {
      methods: &[Method::Pattern],
      preferred: None,
      feedback: None,
    });
    dialog.credential = Credential::Pattern(Pattern {
      at: Target::Login,
      path: vec![0, 1, 2, 3],
      finger: None,
    });
    let Ok(choose) = key_at(KeyCode::KEY_ENTER, Keysym::Return, 0);

    assert!(matches!(
      dialog.key(choose),
      Ok(Outcome::Submitted(Proof::Pattern(_)))
    ));
  }
}
