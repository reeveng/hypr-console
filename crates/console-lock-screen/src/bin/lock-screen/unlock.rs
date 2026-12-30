use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use std::os::fd::{AsFd, BorrowedFd};

use console_core_color::palette::Wearing;
use console_core_geometry::{Containment, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_shapes::Shape;
use console_core_state_machine::portable::Effect;
#[cfg(test)]
use console_draw_surface::{KeyPress, Keysym};
use console_draw_surface::{PhysicalKeyPress, PointerEvent};
use console_lock_screen::Method;
use console_lock_screen::controls::{self, Key, MethodTabs, PasswordKeyboard, Style, TabInput};
use console_login_greeter::picture::in_the_room;
use console_login_window::fingerprint::{Event, Verifier};
use console_login_window::password::{Check, CheckError, Entry, Password};
use console_login_window::{Availability, Verification};
use console_panel_user_interface::keys::TabMotion;

use super::preparation::{self, Credentials};

#[derive(Clone, Copy)]
enum Action {
  Select(Method),
  Scan,
  Password(Key),
}

struct Button {
  bounds: Rectangle<i32>,
  label: &'static str,
  action: Action,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputDisposition {
  Handled,
  ForwardToGreeter,
}

pub enum Confirmation {
  Accepted,
  AwaitingInput,
}

#[doc = "Uses no services."]
#[path = "unlock/attempts.rs"]
mod attempts;
use attempts::{Attempt, Attempts, Request, Work};
use console_core_state_machine::SingleEffectMachine;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Interaction {
  Waiting,
  Received,
}

enum FingerprintFeedback {
  Scan,
  Retry,
}

impl FingerprintFeedback {
  fn label(&self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Scan => "Scan finger",
      Self::Retry => "Retry scan",
    })
  }
}

pub struct Unlock {
  state: attempts::State,
  preferred: Option<Method>,
  interaction: Interaction,
  fingerprint: Option<Verifier>,
  pattern_ready: Availability,
  password_ready: Availability,
  password: Password,
  check: Option<Check>,
  keyboard: PasswordKeyboard,
  tabs: MethodTabs,
  fingerprint_feedback: FingerprintFeedback,
  verification_feedback: Option<&'static str>,
}

impl Unlock {
  #[must_use]
  fn new(
    preferred: Option<Method>,
    pattern_ready: Availability,
    password_ready: Availability,
    fingerprint: Option<Verifier>,
    tabs: MethodTabs,
  ) -> Result<Self, Never> {
    let Ok(initial) = Attempts::initialize(&Method::Pattern, None);
    let mut unlock = Self {
      state: initial.state,
      preferred,
      interaction: Interaction::Waiting,
      fingerprint,
      pattern_ready,
      password_ready,
      password: Password::default(),
      check: None,
      keyboard: PasswordKeyboard::default(),
      tabs,
      fingerprint_feedback: FingerprintFeedback::Scan,
      verification_feedback: None,
    };
    let Ok(opening) = opening_method(preferred, |method| unlock.availability(method));
    unlock.state.method = match opening {
      Some(method) => method,
      None => Method::Pattern,
    };
    Ok(unlock)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn prepare<Dependency: super::host::Services>(
    preferred: Option<Method>,
    pattern: Availability,
  ) -> impl Effect<Self, Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(tabs) = MethodTabs::configured().run(services.preferences());
      let Ok((password, fingerprint)) = preparation::check(pattern).run(services.credentials());

      Self::new(preferred, pattern, password, fingerprint, tabs)
    }
  }

  pub fn acquired(&mut self) -> Result<(), Never> {
    match self.state.method {
      Method::Fingerprint => self.scan(),
      Method::Pattern | Method::Password => Ok(()),
    }
  }

  #[must_use]
  pub fn method(&self) -> core::result::Result<Method, console_core_never::Never> {
    Ok(self.state.method)
  }

  #[must_use]
  pub fn descriptors(
    &self,
  ) -> core::result::Result<Vec<BorrowedFd<'_>>, console_core_never::Never> {
    let scanner = match &self.fingerprint {
      Some(verifier) => {
        let Ok(descriptor) = verifier.fd();
        descriptor
      }
      None => None,
    };
    Ok(
      scanner
        .into_iter()
        .chain(self.check.as_ref().map(AsFd::as_fd))
        .collect(),
    )
  }

  pub fn verified(&mut self) -> Result<Confirmation, Never> {
    let Ok(fingerprint_result) = self.verified_fingerprint_result();

    match fingerprint_result {
      Some(Event::Accepted) => return Ok(Confirmation::Accepted),
      Some(Event::Available) => {
        let Ok(()) = self.verified_for_available();
      }
      Some(Event::Denied) => self.fingerprint_feedback = FingerprintFeedback::Retry,
      None => {}
    }

    self.verified_password()
  }

  fn verified_password(&mut self) -> Result<Confirmation, Never> {
    let check = match self.check.as_mut() {
      Some(check) => check,
      None => return Ok(Confirmation::AwaitingInput),
    };
    let Ok(outcome) = Check::result().run(check);
    self.verified_work(outcome)
  }

  fn verified_fingerprint_result(&mut self) -> Result<Option<Event>, Never> {
    Ok(match &mut self.fingerprint {
      Some(verifier) => {
        let Ok(event) = Verifier::response().run(verifier);
        event
      }
      None => None,
    })
  }

  fn verified_for_available(&mut self) -> Result<(), Never> {
    let Ok(opening) = opening_method(self.preferred, |method| self.availability(method));

    match (opening, self.interaction) {
      (Some(Method::Fingerprint), Interaction::Waiting) => {
        let Ok(()) = self.select(Method::Fingerprint);
      }
      (Some(Method::Pattern | Method::Password) | None, _)
      | (Some(Method::Fingerprint), Interaction::Received) => {}
    }

    Ok(())
  }

  fn verified_work(&mut self, outcome: Verification) -> Result<Confirmation, Never> {
    let Ok(work) = self.update(Request::Result(outcome));
    let result = match work {
      Some(Work::Finished(result)) => {
        self.check = None;
        result
      }
      None | Some(Work::Reset | Work::Verify) => return Ok(Confirmation::AwaitingInput),
    };
    Ok(match result {
      Some(Verification::Accepted) => {
        self.verification_feedback = None;
        Confirmation::Accepted
      }
      Some(Verification::Denied) => {
        self.verification_feedback = Some("Password was not accepted");
        Confirmation::AwaitingInput
      }
      None | Some(Verification::Pending) => Confirmation::AwaitingInput,
    })
  }

  fn update(&mut self, request: Request) -> Result<Option<Work>, Never> {
    let Ok(turn) = Attempts::handle(self.state, request);
    self.state = turn.state;
    Ok(turn.effect)
  }

  #[must_use = "iterators are lazy and must be consumed"]
  fn methods(&self) -> Result<impl Iterator<Item = Method> + Clone + '_, Never> {
    Ok(
      Method::ALL
        .into_iter()
        .reject(|method| self.availability(*method) != Ok(Availability::Available)),
    )
  }

  pub fn first_method(&self) -> Result<Option<Method>, Never> {
    let Ok(mut methods) = self.methods();
    Ok(methods.next())
  }

  #[must_use]
  fn availability(&self, method: Method) -> Result<Availability, Never> {
    match method {
      Method::Pattern => Ok(self.pattern_ready),
      Method::Fingerprint => match &self.fingerprint {
        Some(verifier) => verifier.availability(),
        None => Ok(Availability::Unavailable),
      },
      Method::Password => Ok(self.password_ready),
    }
  }

  fn cycle(&mut self, motion: TabMotion) -> Result<(), Never> {
    let Ok(methods) = self.methods();
    let Ok(next) = controls::method_for_tab(methods, Some(self.state.method), motion);

    match next {
      Some(method) => self.select(method),
      None => Ok(()),
    }
  }

  fn select(&mut self, method: Method) -> Result<(), Never> {
    let Ok(work) = self.update(Request::Select(method));

    match work {
      None | Some(Work::Finished(_) | Work::Verify) => {}
      Some(Work::Reset) => {
        let Ok(()) = self.password.clear();

        match &mut self.fingerprint {
          Some(verifier) => {
            let Ok(()) = Verifier::cancel_scan().run(verifier);
          }
          ::core::option::Option::None => {}
        }

        self.fingerprint_feedback = FingerprintFeedback::Scan;
        self.verification_feedback = None;
        self.keyboard = PasswordKeyboard::default();
      }
    }

    self.select_method(method)
  }

  fn select_method(&mut self, method: Method) -> Result<(), Never> {
    match method {
      Method::Fingerprint => self.scan(),
      Method::Pattern | Method::Password => Ok(()),
    }
  }

  fn scan(&mut self) -> Result<(), Never> {
    match &mut self.fingerprint {
      Some(verifier) => {
        let Ok(event) = Verifier::scan().run(verifier);
        self.fingerprint_feedback = match event {
          Some(Event::Denied) => FingerprintFeedback::Retry,
          Some(Event::Accepted | Event::Available) | None => FingerprintFeedback::Scan,
        };
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  pub fn key(
    &mut self,
    physical: PhysicalKeyPress,
    credentials: &mut impl Credentials,
  ) -> Result<InputDisposition, Never> {
    self.interaction = Interaction::Received;

    let Ok(methods) = self.methods();
    let Ok(choice) = controls::TabChoice::from_methods(methods);

    match self.tabs.key(physical, choice, Some(self.state.method)) {
      Ok(TabInput::Switch(motion)) => {
        let Ok(()) = self.cycle(motion);
        return Ok(InputDisposition::Handled);
      }
      Ok(TabInput::Consumed) => return Ok(InputDisposition::Handled),
      Ok(TabInput::Continue) => {}
    }

    self.credential(physical, credentials)
  }

  fn credential(
    &mut self,
    physical: PhysicalKeyPress,
    credentials: &mut impl Credentials,
  ) -> Result<InputDisposition, Never> {
    let Ok(command) = controls::credential_key(self.state.method, physical.translated);
    let Ok(()) = match command {
      controls::CredentialKey::Pattern => return Ok(InputDisposition::ForwardToGreeter),
      controls::CredentialKey::Scan => self.scan(),
      controls::CredentialKey::Password(key) => self.act(Action::Password(key), credentials),
      controls::CredentialKey::Ignore => Ok(()),
    };

    Ok(InputDisposition::Handled)
  }

  pub fn pointer(
    &mut self,
    event: PointerEvent,
    canvas: Option<Size<u32>>,
    credentials: &mut impl Credentials,
  ) -> Result<InputDisposition, Never> {
    match (event, canvas) {
      (PointerEvent::Down { at }, Some(size)) => {
        self.interaction = Interaction::Received;
        let Ok(point) = in_the_room(size, Point { x: at.0, y: at.1 });
        let Ok(buttons) = self.buttons();
        let pressed = buttons
          .into_iter()
          .find(|button| button.bounds.contains(point) == Ok(Containment::Inside));

        match pressed {
          Some(button) => {
            let Ok(()) = self.act(button.action, credentials);
            return Ok(InputDisposition::Handled);
          }
          None => {}
        }
      }
      (PointerEvent::Down { .. }, None)
      | (
        PointerEvent::Moved { .. }
        | PointerEvent::Scrolled { .. }
        | PointerEvent::Pinched { .. }
        | PointerEvent::Up
        | PointerEvent::Cancelled
        | PointerEvent::Left,
        _,
      ) => {}
    }

    self.pointer_method()
  }

  fn pointer_method(&mut self) -> Result<InputDisposition, Never> {
    Ok(match self.state.method {
      Method::Pattern => InputDisposition::ForwardToGreeter,
      Method::Fingerprint | Method::Password => InputDisposition::Handled,
    })
  }

  fn act(&mut self, action: Action, credentials: &mut impl Credentials) -> Result<(), Never> {
    match (action, self.check.as_ref()) {
      (Action::Select(method), _) => self.select(method),
      (Action::Scan, _) => self.scan(),
      (Action::Password(_), Some(_)) => Ok(()),
      (Action::Password(key), None) => self.edit_password(key, credentials),
    }
  }

  fn edit_password(&mut self, key: Key, credentials: &mut impl Credentials) -> Result<(), Never> {
    let Ok(changed) = self.keyboard.apply(&mut self.password, key);

    match changed {
      controls::PasswordChange::Typed => self.verification_feedback = None,
      controls::PasswordChange::Adjusted => {}
      controls::PasswordChange::Submit => return self.submit(credentials),
    }

    Ok(())
  }

  fn submit(&mut self, credentials: &mut impl Credentials) -> Result<(), Never> {
    let Ok(entry) = self.password.entry();

    match entry {
      Entry::Empty => return Ok(()),
      Entry::Entered => {}
    }

    let Ok(work) = self.update(Request::Submit);

    match work {
      Some(Work::Verify) => {}
      None | Some(Work::Reset | Work::Finished(_)) => return Ok(()),
    }

    self.start_check(credentials)
  }

  fn start_check(&mut self, credentials: &mut impl Credentials) -> Result<(), Never> {
    match credentials.verify_password(std::mem::take(&mut self.password)) {
      Ok(check) => self.check = Some(check),
      Err(fault) => {
        let Ok(_) = self.update(Request::StartFailed);
        self.verification_feedback = Some(match fault {
          CheckError::InputTooLong => "Password exceeds the input limit",
          CheckError::SystemLimit => "System password limit is 511 bytes",
          CheckError::Unavailable => "Password verification is unavailable",
        });
      }
    }

    Ok(())
  }

  #[must_use]
  fn buttons(&self) -> core::result::Result<Vec<Button>, console_core_never::Never> {
    let mut buttons = Vec::new();
    let Ok(methods) = self.methods();
    let Ok(tabs) = controls::tabs(methods);

    for (method, bounds) in tabs {
      let Ok(label) = method.label();
      buttons.push(Button {
        bounds,
        label,
        action: Action::Select(method),
      });
    }

    match self.state.method {
      Method::Pattern => {}
      Method::Fingerprint => {
        let Ok(label) = self.fingerprint_feedback.label();
        buttons.push(Button {
          bounds: controls::FINGERPRINT,
          label,
          action: Action::Scan,
        });
      }
      Method::Password => {
        let Ok(()) = self.keyboard_buttons(&mut buttons);
      }
    }

    Ok(buttons)
  }

  fn keyboard_buttons(&self, buttons: &mut Vec<Button>) -> Result<(), Never> {
    let Ok(keys) = self.keyboard.controls("Unlock");
    buttons.extend(keys.into_iter().map(|key| Button {
      bounds: key.area,
      label: key.label,
      action: Action::Password(key.action),
    }));
    Ok(())
  }

  pub fn paint(
    &self,
    canvas: Size<u32>,
    wearing: &Wearing,
    shapes: &mut Vec<Shape>,
  ) -> Result<(), Never> {
    let Ok(buttons) = self.buttons();

    for button in buttons {
      let Ok(style) = self.paint_button(&button);
      let Ok(()) = controls::panel(
        canvas,
        wearing,
        button.bounds,
        (style, button.label),
        shapes,
      );
    }

    match self.state.method {
      Method::Pattern | Method::Fingerprint => {}
      Method::Password => {
        let Ok(label) = self.paint_password();
        let Ok(()) = controls::panel(
          canvas,
          wearing,
          controls::PASSWORD_LABEL,
          (Style::Ordinary, label),
          shapes,
        );
        let Ok(mask) = self.password.mask();
        let Ok(()) = controls::panel(
          canvas,
          wearing,
          controls::PASSWORD_FIELD,
          (Style::Ordinary, &mask),
          shapes,
        );
      }
    }

    Ok(())
  }

  fn paint_button(&self, button: &Button) -> Result<Style, Never> {
    Ok(match button.action {
      Action::Select(method) => {
        let Ok(style) = Style::for_tab(Some(self.state.method), method);
        style
      }
      Action::Scan => Style::Highlighted,
      Action::Password(_) => Style::Ordinary,
    })
  }

  fn paint_password(&self) -> Result<&str, Never> {
    Ok(match self.state.attempt {
      Attempt::Abandoned => "Waiting for previous password check…",
      Attempt::Current => "Checking password…",
      Attempt::Idle => match self.verification_feedback {
        Some(message) => message,
        None => "Account password",
      },
    })
  }
}

fn opening_method(
  preferred: Option<Method>,
  availability: impl Fn(Method) -> Result<Availability, Never>,
) -> Result<Option<Method>, Never> {
  Ok(
    preferred
      .into_iter()
      .chain(Method::ALL)
      .find(|method| availability(*method) == Ok(Availability::Available)),
  )
}

#[cfg(test)]
mod tests {
  use console_core_atomic_writes::Reader;
  use console_draw_surface::KeyPressKind;
  use console_input_event_devices::KeyCode;
  use std::path::Path;

  use super::preparation::LocalCredentials;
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
  fn automatic_unlock_starts_with_fingerprint_and_honors_an_available_preference() {
    let available = |_| Ok(Availability::Available);
    assert_eq!(
      opening_method(None, available),
      Ok(Some(Method::Fingerprint))
    );
    assert_eq!(
      opening_method(Some(Method::Password), available),
      Ok(Some(Method::Password))
    );
    let password_missing = |method| {
      Ok(match method {
        Method::Fingerprint | Method::Pattern => Availability::Available,
        Method::Password => Availability::Unavailable,
      })
    };
    assert_eq!(
      opening_method(Some(Method::Password), password_missing),
      Ok(Some(Method::Fingerprint))
    );
  }

  #[test]
  fn method_tabs_appear_only_when_there_is_a_choice() {
    let Ok(mut screen) = Unlock::new(
      None,
      Availability::Available,
      Availability::Unavailable,
      None,
      MethodTabs::default(),
    );
    let Ok(pattern_buttons) = screen.buttons();
    assert!(pattern_buttons.is_empty());

    screen.password_ready = Availability::Available;
    let Ok(method_tabs) = screen.buttons();
    assert!(matches!(
      method_tabs.as_slice(),
      [
        Button {
          action: Action::Select(Method::Pattern),
          ..
        },
        Button {
          action: Action::Select(Method::Password),
          ..
        },
      ]
    ));
  }

  #[test]
  fn an_unavailable_fingerprint_preference_starts_on_pattern() {
    let Ok(screen) = Unlock::new(
      Some(Method::Fingerprint),
      Availability::Available,
      Availability::Unavailable,
      None,
      MethodTabs::default(),
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = screen.method();
        explicit_value
      }),
      Method::Pattern
    );
    let Ok(mut methods) = screen.methods();
    assert!(!methods.any(|method| method == Method::Fingerprint));
  }

  #[test]
  fn window_focus_shortcuts_use_physical_positions_and_leave_shift_for_typing() {
    let Ok(mut screen) = Unlock::new(
      Some(Method::Pattern),
      Availability::Available,
      Availability::Available,
      None,
      MethodTabs::default(),
    );
    let Ok(next) = key_at(KeyCode::KEY_L, Keysym::i, 64);
    let Ok(previous) = key_at(KeyCode::KEY_H, Keysym::m, 64);
    let Ok(shifted_l) = key_at(KeyCode::KEY_L, Keysym::L, 1);
    let Ok(shifted_h) = key_at(KeyCode::KEY_H, Keysym::H, 1);
    let repeated = PhysicalKeyPress {
      translated: KeyPress {
        kind: KeyPressKind::Repeated,
        ..next.translated
      },
      ..next
    };

    for (press, selected, text) in [
      (next, Method::Password, ""),
      (repeated, Method::Password, ""),
      (shifted_l, Method::Password, "L"),
      (shifted_h, Method::Password, "LH"),
      (previous, Method::Pattern, ""),
      (previous, Method::Password, ""),
      (next, Method::Pattern, ""),
    ] {
      assert_eq!(
        screen.key(press, &mut LocalCredentials),
        Ok(InputDisposition::Handled)
      );
      assert_eq!(screen.method(), Ok(selected));
      assert_eq!(screen.password.text(), Ok(text));
    }
  }

  struct Bindings(&'static str);

  impl Reader for Bindings {
    fn bytes_up_to(&mut self, at: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
      assert_eq!(at, Path::new("/home/test/.config/console/buttons.toml"));
      let Ok(size) = console_core_number_conversion::index(limit);
      Ok(self.0.bytes().take(size).collect())
    }
  }

  #[test]
  fn custom_focus_shortcuts_replace_the_defaults() {
    let mut bindings = Bindings(
      r#"[jobs]
        focus-left = ["keyboard: ctrl + q", "keyboard: shift + h"]
        focus-right = "keyboard: alt + w"
      "#,
    );
    let Ok(tabs) = MethodTabs::for_home(Path::new("/home/test")).run(&mut bindings);
    let Ok(mut screen) = Unlock::new(
      Some(Method::Pattern),
      Availability::Available,
      Availability::Available,
      None,
      tabs,
    );

    for (code, symbol, modifiers) in [
      (KeyCode::KEY_L, Keysym::l, 64),
      (KeyCode::KEY_L, Keysym::L, 1),
      (KeyCode::KEY_RIGHT, Keysym::Right, 64),
      (KeyCode::KEY_TAB, Keysym::Tab, 0),
      (KeyCode::KEY_PAGEDOWN, Keysym::Page_Down, 0),
      (KeyCode::KEY_W, Keysym::z, 9),
    ] {
      let Ok(key) = key_at(code, symbol, modifiers);
      assert_eq!(
        screen.key(key, &mut LocalCredentials),
        Ok(InputDisposition::ForwardToGreeter)
      );
    }

    let Ok(next) = key_at(KeyCode::KEY_W, Keysym::z, 8);
    let Ok(previous) = key_at(KeyCode::KEY_Q, Keysym::a, KeyPress::CONTROL);
    let Ok(uppercase) = key_at(KeyCode::KEY_H, Keysym::H, 1);

    for (key, method, text) in [
      (next, Method::Password, ""),
      (uppercase, Method::Password, "H"),
      (previous, Method::Pattern, ""),
    ] {
      let Ok(_) = screen.key(key, &mut LocalCredentials);
      assert_eq!(screen.method(), Ok(method));
      assert_eq!(screen.password.text(), Ok(text));
    }
  }

  #[test]
  fn touch_reaches_the_password_keyboard_with_both_shortcuts_removed() {
    let mut bindings = Bindings(
      r#"[jobs]
        focus-left = ""
        focus-right = ""
      "#,
    );
    let Ok(tabs) = MethodTabs::for_home(Path::new("/home/test")).run(&mut bindings);
    let Ok(mut screen) = Unlock::new(
      Some(Method::Pattern),
      Availability::Available,
      Availability::Available,
      None,
      tabs,
    );
    let canvas = Size {
      width: 800,
      height: 480,
    };
    let Ok(next) = key_at(KeyCode::KEY_L, Keysym::l, 64);
    let Ok(_) = screen.key(next, &mut LocalCredentials);
    assert_eq!(screen.method(), Ok(Method::Pattern));

    for (x, y, method, text) in [
      (215, 447, Method::Password, ""),
      (35, 355, Method::Password, ""),
      (242, 261, Method::Password, "H"),
      (374, 261, Method::Password, "HL"),
      (78, 447, Method::Pattern, ""),
    ] {
      let Ok(at) = console_login_greeter::picture::from_the_room(canvas, Point { x, y });
      let event = PointerEvent::Down {
        at: (f64::from(at.x), f64::from(at.y)),
      };
      assert_eq!(
        screen.pointer(event, Some(canvas), &mut LocalCredentials),
        Ok(InputDisposition::Handled)
      );
      assert_eq!(screen.method(), Ok(method));
      assert_eq!(screen.password.text(), Ok(text));
    }
  }

  #[test]
  fn a_password_without_other_methods_keeps_even_a_bound_letter() {
    let mut bindings = Bindings("[jobs]\nfocus-left = 'keyboard: h'");
    let Ok(tabs) = MethodTabs::for_home(Path::new("/home/test")).run(&mut bindings);
    let Ok(mut screen) = Unlock::new(
      Some(Method::Fingerprint),
      Availability::Unavailable,
      Availability::Available,
      None,
      tabs,
    );
    assert_eq!(screen.method(), Ok(Method::Password));
    let Ok(letter) = key_at(KeyCode::KEY_H, Keysym::h, 0);
    assert_eq!(
      screen.key(letter, &mut LocalCredentials),
      Ok(InputDisposition::Handled)
    );
    assert_eq!(screen.password.text(), Ok("h"));
  }
}
