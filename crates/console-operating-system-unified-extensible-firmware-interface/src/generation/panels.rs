//! On the session desktop the upper band owns every tablet down edge.
//! A modal panel consumes input until dismissal. It cannot deliver that
//! same contact to the restored field.
use super::{
  ESCAPE, KeyEdge, Never, Session, SessionFiles, View, input, line, power::Power,
  shortcuts::CalendarAction,
};
use crate::display::{self, FirmwareDisplay};
use crate::userspace::document::Focus;
use console_application_native_launcher::{
  desktop::{Choice, Control, DocumentAction, Modal, Page, Paint, Presentation, Press},
  output::{self, Output},
};
use console_operating_system_consoleos::input::{
  controls::{Action, Item, LABELS, Mode},
  tablet::{Decision, Edge, Panel},
};
mod routing;
mod speaker;

use routing::{Event, Route, Surface};

#[derive(Default)]
pub(super) struct Panels {
  surface: Surface,
  chooser: Option<Choice>,
  sound: Option<speaker::Tone>,
}

impl<S: SessionFiles> Session<'_, S> {
  pub(super) fn panel_input(
    &mut self,
    turn: &input::Turn,
  ) -> Result<Option<input::Action>, Never> {
    let Ok(focus) = self.runtime.browser.focus();
    let Ok(pending) = self.workspace.pending();
    let Ok(hit) = self.launcher_button(&focus, turn);

    match (pending, hit) {
      (None, Some(key)) | (Some(()), Some(key @ Press::Document(DocumentAction::Editor))) => {
        return self.press_button(key);
      }
      (_, None) | (Some(()), Some(_)) => {}
    }

    let Ok(event) = match (focus, self.runtime.state.view, pending) {
      (Focus::Session, View::Launcher, None) => foreground(turn),
      (Focus::Browser, _, _) | (_, View::Calculator(_) | View::Exited, _) | (_, _, Some(())) => {
        background(turn)
      }
    };
    let Ok(route) = self.panels.surface.handle(event);

    self.apply_route(route)
  }

  fn apply_route(&mut self, route: Route) -> Result<Option<input::Action>, Never> {
    match &self.panels.surface {
      Surface::Controls(Mode::Choose(_)) => {}
      Surface::Controls(
        Mode::Desktop | Mode::Keyboard | Mode::Drag | Mode::Holding | Mode::Game(_),
      )
      | Surface::Launcher(_) => self.panels.chooser = None,
    }

    match route {
      Route::Control(action) => self
        .control_action(action)
        .map(|handled| handled.map(|()| input::Action::Continue)),
      Route::Menu(decision) => {
        let Ok(()) = self.panel_decision(decision);
        Ok(Some(input::Action::Continue))
      }
    }
  }

  #[doc = "Only the Editor shortcut above can collect a pending save receipt."]
  fn launcher_button(&self, focus: &Focus, turn: &input::Turn) -> Result<Option<Press>, Never> {
    match (focus, turn, &self.panels.surface) {
      (Focus::Session, input::Turn::Tap(tap), Surface::Launcher(menu)) => {
        let Ok(selected) = menu.selected();

        match selected {
          None => self.graphical_button(*tap),
          Some(Panel::Clock | Panel::Network | Panel::Power | Panel::Sound) => Ok(None),
        }
      }
      (Focus::Browser, _, _)
      | (_, input::Turn::Idle | input::Turn::Key { .. }, _)
      | (_, _, Surface::Controls(_)) => Ok(None),
    }
  }

  fn graphical_button(
    &self,
    tap: console_operating_system_consoleos::input::tablet::Raw,
  ) -> Result<Option<Press>, Never> {
    let Ok(touch) = FirmwareDisplay::run(display::touch(tap));
    let contact = match touch {
      Some(contact) => match contact.edge {
        Edge::Press => contact,
        Edge::Release => return Ok(None),
      },
      None => return Ok(None),
    };
    self.page_button(contact)
  }

  fn page_button(
    &self,
    contact: console_operating_system_consoleos::input::tablet::Touch,
  ) -> Result<Option<Press>, Never> {
    let Ok(page) = match self.runtime.state.view {
      View::Calculator(_) => Ok(Page::Calculator),
      View::Launcher => self.workspace.page_view(),
      View::Exited => return Ok(None),
    };
    FirmwareDisplay::run(display::button(page, contact))
  }

  fn press_button(&mut self, press: Press) -> Result<Option<input::Action>, Never> {
    use super::shortcuts::{App, DisplayChange, FileAction, Setting};
    let result = match press {
      Press::Document(action) => self.document(action),
      Press::Calculator(action) => self.runtime.calculator_action(action),
      Press::Browser => {
        let Ok(()) = self.runtime.browser.open_from_launcher();
        Ok(input::Action::Continue)
      }
      Press::Files => self.open_app(App::Files(FileAction::List)),
      Press::Calendar => self.open_app(App::Calendar(CalendarAction::Visit)),
      Press::TextSize => {
        self.open_app(App::Settings(Setting::Appearance(DisplayChange::TextSize)))
      }
      Press::Intensity => {
        self.open_app(App::Settings(Setting::Appearance(DisplayChange::Intensity)))
      }
    };
    result.map(Some)
  }

  fn document(&mut self, action: DocumentAction) -> Result<input::Action, Never> {
    let Ok((workspace, mut host)) = self.workspace_host();
    let Ok(_) = workspace.act(action, &mut host);
    Ok(input::Action::Continue)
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
        input::detail(format_args!("Panel dismissed"))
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
    use crate::virtio_network::accounting::{Client, Total};
    let Ok(()) = match self.link.fetch(Client::Panel) {
      Ok(value) => line(format_args!(
        "Ethernet token {:08x}",
        u32::from_be_bytes(value)
      )),
      Err(_offline) => line(format_args!("Network offline")),
    };
    let Ok(totals) = self.link.accounting.totals();

    for (client, total) in totals {
      let Ok(()) = match total {
        Total::Empty => continue,
        Total::Gap => line(format_args!("{client:?} byte totals incomplete")),
        Total::Measured(usage) => line(format_args!(
          "{client:?} bytes in {} out {}/{} completed, data {}",
          usage.delivered, usage.completed, usage.submitted, usage.payload,
        )),
      };
    }
    Ok(())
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
  input::detail(format_args!("Applied {active:?} control"))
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
  let label = match panel {
    Panel::Network => "Wi-Fi unavailable | Test Ethernet",
    Panel::Sound => "Sound | Play or mute test tone",
    Panel::Power => "Battery unavailable | Sample timer wakeups",
    Panel::Clock => "Clock | Show calendar",
  };
  show_tab(panel, label)
}

fn show_tab(panel: Panel, label: &str) -> Result<(), Never> {
  let Ok(shown) = FirmwareDisplay.paint(Paint::Modal(Modal::Status(panel)));

  match shown {
    Presentation::Discarded => {
      let Ok(()) = FirmwareDisplay::run(display::headings());
    }
    Presentation::Presented => {}
  }

  let Ok(()) = output::notice(&mut FirmwareDisplay, shown, format_args!("[ {label} ]"));
  let Ok(()) = output::notice(
    &mut FirmwareDisplay,
    shown,
    format_args!("Tap this band to operate. Tap below it to dismiss."),
  );
  input::detail(format_args!("Opened {panel:?} panel"))
}

impl<S: SessionFiles> Session<'_, S> {
  fn control_action(&mut self, action: Action) -> Result<Option<()>, Never> {
    let Ok(()) = match action {
      Action::Forward => return Ok(None),
      Action::Consume => return Ok(Some(())),
      Action::Paint => self.panels.paint(),
      Action::Restore => self.restore_workspace(),
      Action::Select(_) | Action::Move | Action::Type(_) => self.workspace_control(action),
    };
    Ok(Some(()))
  }

  fn workspace_control(&mut self, action: Action) -> Result<(), Never> {
    let command = match action {
      Action::Select(command) => command,
      Action::Move => DocumentAction::Move,
      Action::Type(text) => return self.type_text(text),
      Action::Forward | Action::Consume | Action::Paint | Action::Restore => return Ok(()),
    };
    self.document(command).map(|_| ())
  }

  fn type_text(
    &mut self,
    text: console_program_contract::services::desktop::controls::TextAction,
  ) -> Result<(), Never> {
    let Ok((workspace, mut host)) = self.workspace_host();

    match workspace.type_on_screen(text, &mut host) {
      Ok(()) => Ok(()),
      Err(_no_editor) => line(format_args!("Select an editable field first")),
    }
  }
}

impl Panels {
  fn paint(&mut self) -> Result<(), Never> {
    let mode = match self.surface {
      Surface::Controls(mode) => mode,
      Surface::Launcher(_) => return Ok(()),
    };
    self.show_mode(mode)
  }

  fn show_mode(&mut self, mode: Mode) -> Result<(), Never> {
    let modal = match mode {
      Mode::Choose(item) => return self.choose(item),
      Mode::Game(presses) => Modal::Controls(Control::Game(presses)),
      Mode::Keyboard => Modal::Keyboard(&LABELS),
      Mode::Drag | Mode::Holding => return drag(mode),
      Mode::Desktop => return Ok(()),
    };
    let Ok(shown) = FirmwareDisplay.paint(Paint::Modal(modal));
    describe(mode, shown)
  }

  fn choose(&mut self, item: Item) -> Result<(), Never> {
    let Ok(active) = choice(item);
    let command = match self.chooser {
      Some(previous) => Paint::Highlight { previous, active },
      None => Paint::Modal(Modal::Controls(Control::Choose(active))),
    };
    let Ok(shown) = FirmwareDisplay.paint(command);
    self.chooser = match shown {
      Presentation::Presented => Some(active),
      Presentation::Discarded => None,
    };
    output::notice(
      &mut FirmwareDisplay,
      shown,
      format_args!("Launcher selection {item:?}. Arrows select. Enter opens."),
    )
  }
}

fn choice(item: Item) -> Result<Choice, Never> {
  Ok(match item {
    Item::Editor => Choice::Editor,
    Item::Keyboard => Choice::Keyboard,
    Item::Move => Choice::Move,
    Item::Game => Choice::Game,
    Item::Reader => Choice::Reader,
  })
}

fn drag(mode: Mode) -> Result<(), Never> {
  let (control, hint) = match mode {
    Mode::Holding => (Control::Holding, "Release at the right edge to move"),
    Mode::Drag => (
      Control::Drag,
      "Drag from the left edge to the right workspace",
    ),
    Mode::Desktop | Mode::Keyboard | Mode::Choose(_) | Mode::Game(_) => return Ok(()),
  };
  let Ok(shown) = FirmwareDisplay.paint(Paint::Modal(Modal::Controls(control)));
  output::notice(&mut FirmwareDisplay, shown, format_args!("{hint}"))
}

fn describe(mode: Mode, shown: Presentation) -> Result<(), Never> {
  let report = |message| output::notice(&mut FirmwareDisplay, shown, message);

  match mode {
    Mode::Game(presses) => report(format_args!("Game Mode input count {presses}. Esc returns")),
    Mode::Keyboard => {
      match shown {
        Presentation::Discarded => {
          let Ok(()) = FirmwareDisplay::run(display::keypad());
        }
        Presentation::Presented => {}
      }

      report(format_args!("On-screen keyboard"))
    }
    Mode::Choose(_) | Mode::Desktop | Mode::Drag | Mode::Holding => Ok(()),
  }
}
