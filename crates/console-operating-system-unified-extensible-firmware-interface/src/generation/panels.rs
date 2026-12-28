//! On the session desktop the upper band owns every tablet down edge.
//! A modal panel consumes input until dismissal. It cannot deliver that
//! same contact to the restored field.
use super::{
  ESCAPE, KeyEdge, Never, Session, SessionFiles, View, input, line, power::Power,
  shortcuts::CalendarAction,
};
use crate::display::{self, FirmwareDisplay};
use crate::userspace::document::Focus;
use console_operating_system_consoleos::input::{
  BootReport,
  controls::{Action, Mode},
  tablet::{Decision, Panel},
};
mod routing;
mod speaker;

use routing::{Event, Route, Surface};

#[derive(Default)]
pub(super) struct Panels {
  surface: Surface,
  sound: Option<speaker::Tone>,
}

impl<S: SessionFiles> Session<'_, S> {
  pub(super) fn panel_input(&mut self, turn: &input::Turn) -> Result<Option<()>, Never> {
    let Ok(focus) = self.browser.focus();
    let Ok(pending) = self.workspace.pending();
    let Ok(event) = match (focus, self.state.view, pending) {
      (Focus::Session, View::Launcher, None) => foreground(turn),
      (Focus::Browser, _, _) | (_, View::Calculator(_) | View::Exited, _) | (_, _, Some(())) => {
        background(turn)
      }
    };
    let Ok(route) = self.panels.surface.handle(event);

    match route {
      Route::Control(action) => self.control_action(action),
      Route::Menu(decision) => {
        let Ok(()) = self.panel_decision(decision);
        Ok(Some(()))
      }
    }
  }

  fn panel_decision(&mut self, decision: Decision) -> Result<(), Never> {
    match decision {
      Decision::Open(panel) => {
        self.panels.sound = None;
        open(panel)
      }
      Decision::Dismiss => {
        self.panels.sound = None;
        let Ok(()) = self.restore_workspace();
        line(format_args!("Panel dismissed"))
      }
      Decision::Activate(active) => self.control(active),
      Decision::Ignore => Ok(()),
    }
  }

  fn control(&mut self, active: Panel) -> Result<(), Never> {
    let Ok(()) = match active {
      Panel::Network => self.ethernet(),
      Panel::Sound => return self.speaker(),
      Panel::Power => {
        let Ok(ticks) = crate::timer::LocalInterruptTimer::run(crate::timer::ticks());
        line(format_args!("Local timer interrupts {ticks}"))
      }
      Panel::Clock => self.agenda.handle(CalendarAction::Visit),
    };
    applied(active)
  }

  fn ethernet(&mut self) -> Result<(), Never> {
    match self.link.fetch() {
      Ok(value) => line(format_args!(
        "Ethernet token {:08x}",
        u32::from_be_bytes(value)
      )),
      Err(_offline) => line(format_args!("Network offline")),
    }
  }

  fn speaker(&mut self) -> Result<(), Never> {
    let Ok(()) = match (&self.power, self.panels.sound.take()) {
      (_, Some(tone)) => {
        drop(tone);
        line(format_args!("Speaker muted"))
      }
      (Power::Awake, None) => {
        let Ok(tone) = speaker::Tone::start();
        self.panels.sound = Some(tone);
        line(format_args!("Test tone playing"))
      }
      (Power::Unavailable | Power::Suspended, None) => {
        return line(format_args!("Speaker unavailable"));
      }
    };
    applied(Panel::Sound)
  }
}

fn applied(active: Panel) -> Result<(), Never> {
  line(format_args!("Applied {active:?} control"))
}

fn foreground(turn: &input::Turn) -> Result<Event, Never> {
  Ok(match turn {
    input::Turn::Tap(tap) => {
      let Ok(touch) = FirmwareDisplay::run(display::touch(*tap));
      Event::Touch(touch)
    }
    input::Turn::Key {
      edge: KeyEdge::Press,
      code,
      ..
    } => Event::Key(*code),
    input::Turn::Key {
      edge: KeyEdge::Release,
      ..
    }
    | input::Turn::Idle => Event::Passive,
  })
}

fn background(turn: &input::Turn) -> Result<Event, Never> {
  Ok(match turn {
    input::Turn::Tap(_) => Event::Touch(None),
    input::Turn::Key {
      edge: KeyEdge::Press,
      code,
      ..
    } => Event::BackgroundKey(*code),
    input::Turn::Key {
      edge: KeyEdge::Release,
      ..
    }
    | input::Turn::Idle => Event::Passive,
  })
}

fn open(panel: Panel) -> Result<(), Never> {
  let Ok(()) = FirmwareDisplay::run(display::reset());
  let Ok(()) = FirmwareDisplay::run(display::headings());
  let label = match panel {
    Panel::Network => "Wi-Fi unavailable | Test Ethernet",
    Panel::Sound => "Sound | Play or mute test tone",
    Panel::Power => "Battery unavailable | Sample timer wakeups",
    Panel::Clock => "Clock | Show calendar",
  };
  let Ok(()) = line(format_args!("[ {label} ]"));
  let Ok(()) = line(format_args!(
    "Tap this band to operate. Tap below it to dismiss."
  ));
  line(format_args!("Opened {panel:?} panel"))
}

impl<S: SessionFiles> Session<'_, S> {
  fn control_action(&mut self, action: Action) -> Result<Option<()>, Never> {
    let Ok(()) = match action {
      Action::Forward => return Ok(None),
      Action::Consume => return Ok(Some(())),
      Action::Paint => paint(&self.panels.surface),
      Action::Restore => self.restore_workspace(),
      Action::Select(_) | Action::Move | Action::Type(_) => self.workspace_control(action),
    };
    Ok(Some(()))
  }

  fn workspace_control(&mut self, action: Action) -> Result<(), Never> {
    let code = match action {
      Action::Select(key) => key,
      Action::Move => 0x4b,
      Action::Type(code) => return self.type_key(code),
      Action::Forward | Action::Consume | Action::Paint | Action::Restore => return Ok(()),
    };
    let Ok((workspace, mut host)) = self.workspace_host();
    let Ok(_) = workspace.key(code, BootReport::EMPTY, &mut host);
    Ok(())
  }

  fn type_key(&mut self, code: u16) -> Result<(), Never> {
    let Ok((workspace, mut host)) = self.workspace_host();

    match workspace.type_on_screen(code, &mut host) {
      Ok(()) => Ok(()),
      Err(_no_editor) => line(format_args!("Select an editable field first")),
    }
  }
}

fn paint(surface: &Surface) -> Result<(), Never> {
  let Ok(()) = FirmwareDisplay::run(display::reset());

  match surface {
    Surface::Controls(Mode::Choose(item)) => line(format_args!(
      "Launcher selection {item:?}. Arrows select. Enter opens."
    )),
    Surface::Controls(Mode::Game(presses)) => {
      line(format_args!("Game Mode input count {presses}. Esc returns"))
    }
    Surface::Controls(Mode::Keyboard) => {
      let Ok(()) = FirmwareDisplay::run(display::keypad());
      line(format_args!("On-screen keyboard"))
    }
    Surface::Controls(Mode::Drag | Mode::Holding) => drag_hint(surface),
    Surface::Launcher(_) | Surface::Controls(Mode::Desktop) => Ok(()),
  }
}

fn drag_hint(surface: &Surface) -> Result<(), Never> {
  match surface {
    Surface::Controls(Mode::Holding) => line(format_args!("Release at the right edge to move")),
    Surface::Controls(_) | Surface::Launcher(_) => line(format_args!(
      "Drag from the left edge to the right workspace"
    )),
  }
}
