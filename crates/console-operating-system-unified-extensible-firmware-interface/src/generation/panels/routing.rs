//! The launcher menu and modal controls never own the same contact. An
//! unavailable launcher still lets Escape dismiss an open panel. A modal
//! control keeps release edges for itself, including the end of a drag.

use console_core_state_machine::Never;
use console_operating_system_consoleos::input::{
  controls::{Action, Input, Mode},
  tablet::{Decision, Edge, Menu, Target, Touch},
};

pub(super) enum Surface {
  Launcher(Menu),
  Controls(Mode),
}

impl Default for Surface {
  fn default() -> Self {
    Self::Launcher(Menu::default())
  }
}

pub(super) enum Event {
  Key(u16),
  BackgroundKey(u16),
  Touch(Option<Touch>),
  Passive,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Route {
  Menu(Decision),
  Control(Action),
}

impl Surface {
  pub(super) fn handle(&mut self, event: Event) -> Result<Route, Never> {
    match event {
      Event::Touch(None) => Ok(Route::Control(Action::Consume)),
      Event::Touch(Some(touch)) => self.contact(touch),
      Event::Key(_) | Event::BackgroundKey(_) | Event::Passive => self.keyboard(event),
    }
  }

  fn contact(&mut self, touch: Touch) -> Result<Route, Never> {
    match (self, touch.edge) {
      (modal @ Self::Controls(_), _) => modal.control(Input::Touch(touch)),
      (Self::Launcher(_), Edge::Release) => Ok(Route::Control(Action::Consume)),
      (Self::Launcher(menu), Edge::Press) => {
        let Ok(target) = touch.target();
        let Ok(decision) = menu.tap(target);
        Ok(Route::Menu(decision))
      }
    }
  }

  fn keyboard(&mut self, event: Event) -> Result<Route, Never> {
    let menu = match self {
      Self::Launcher(menu) => menu,
      Self::Controls(_) => return self.keys(event, Action::Consume),
    };
    let Ok(selected) = menu.selected();

    match (selected, event) {
      (None, input) => self.keys(input, Action::Forward),
      (Some(_), Event::Key(super::ESCAPE) | Event::BackgroundKey(super::ESCAPE)) => {
        let Ok(decision) = menu.tap(Target::Outside);
        Ok(Route::Menu(decision))
      }
      (Some(_), _) => Ok(Route::Control(Action::Consume)),
    }
  }

  fn keys(&mut self, event: Event, otherwise: Action) -> Result<Route, Never> {
    match event {
      Event::Key(code) => self.control(Input::Key(code)),
      Event::BackgroundKey(_) | Event::Passive | Event::Touch(_) => Ok(Route::Control(otherwise)),
    }
  }

  fn control(&mut self, input: Input) -> Result<Route, Never> {
    let mut mode = match self {
      Self::Controls(mode) => *mode,
      Self::Launcher(_) => Mode::Desktop,
    };
    let Ok(action) = mode.handle(input);
    *self = match mode {
      Mode::Desktop => Self::default(),
      Mode::Choose(_) | Mode::Keyboard | Mode::Drag | Mode::Holding | Mode::Game(_) => {
        Self::Controls(mode)
      }
    };
    Ok(Route::Control(action))
  }
}
