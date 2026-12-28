//! Native session for an immutable program set supplied by the image build.

use console_application_calculator_configuration::{self, Format, Request};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_number_conversion::{fixed_index, index, wrapped};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_kernel::interrupts::Address;
use console_operating_system_consoleos::events::KeyEdge;
use console_operating_system_consoleos::input::{BootReport, Shift, character};
use core::fmt;

use crate::acpi::Root;
use crate::display::{self, FirmwareDisplay};
use crate::input::{self, Action, line};
use crate::serial::{self, PrimarySerialPort};
use crate::userspace::{self, BootstrapProcessor, Reserved};
use crate::xhci::{Error, Machine};
use console_operating_system_consoleos::program_runtime::Application;
use console_program_runtime::configuration::File;

#[cfg(console_generation)]
pub(super) const CALCULATOR: Option<&[u8]> =
  Some(include_bytes!(concat!(env!("OUT_DIR"), "/calculator.bin")));
#[cfg(not(console_generation))]
pub(super) const CALCULATOR: Option<&[u8]> = None;

#[cfg(feature = "consoleos")]
mod access;
#[cfg(feature = "consoleos")]
pub(crate) mod appearance;
#[cfg(feature = "consoleos")]
mod audio;
#[cfg(feature = "consoleos")]
mod calendar;
#[cfg(feature = "consoleos")]
mod folders;
#[cfg(feature = "consoleos")]
mod monitor;
#[cfg(feature = "consoleos")]
mod packages;
#[cfg(feature = "consoleos")]
mod panels;
#[cfg(feature = "consoleos")]
mod power;
#[cfg(feature = "consoleos")]
mod routing;
#[cfg(feature = "consoleos")]
mod shortcuts;
#[cfg(feature = "consoleos")]
use crate::userspace::scheduled::terminal::{Command, Notice, Terminal, Worker};
#[cfg(feature = "consoleos")]
mod workspace;
#[cfg(feature = "consoleos")]
use console_operating_system_consoleos::login::seat::Seat;

#[cfg(feature = "consoleos")]
pub(super) trait SessionFiles:
  File
  + console_operating_system_consoleos::files::document::Documents
  + console_operating_system_consoleos::files::directory::Folders
  + console_operating_system_consoleos::login::layout::Layouts
  + appearance::Preferences
  + userspace::scheduled::probe::Packages
{
  fn seat(&mut self) -> &mut Seat;
}

#[cfg(feature = "consoleos")]
impl SessionFiles for crate::virtio_block::recovery::files::Home {
  fn seat(&mut self) -> &mut Seat {
    &mut self.seat
  }
}

#[cfg(not(feature = "consoleos"))]
pub(super) trait SessionFiles: File {}

#[cfg(not(feature = "consoleos"))]
impl<Settings: File> SessionFiles for Settings {}

const ESCAPE: u16 = 0x29;
const RETURN: u16 = 0x28;
const BACKSPACE: u16 = 0x2a;
const C: u16 = 0x06;
const F: u16 = 0x09;
const EFFECTS_PER_KEY: u32 = 1;

#[derive(Clone, Copy)]
enum View {
  Launcher,
  Calculator(Expression),
  Exited,
}

#[derive(Clone, Copy)]
enum Availability {
  Installed,
  Absent,
}

#[derive(Clone, Copy)]
struct State {
  view: View,
  calculator: Availability,
  format: Format,
}

struct Launcher;

enum Event {
  Pressed(u16, BootReport),
  Configured(Result<Format, console_application_calculator_configuration::Error>),
  Performed,
}

enum Effect {
  ShowLauncher,
  OpenCalculator(Format),
  SaveFormat(Format),
  ShowExpression(Expression),
  ExpressionFull,
  InvalidExpression,
  Evaluate {
    expression: Expression,
    argument: [u8; 8],
    format: Format,
  },
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::OpenCalculator(_) | Self::SaveFormat(_) => {
        &[Service::Configuration, Service::Display, Service::Console]
      }
      Self::Evaluate { .. } => &[Service::Process, Service::Display, Service::Console],
      Self::ShowLauncher
      | Self::ShowExpression(_)
      | Self::ExpressionFull
      | Self::InvalidExpression => &[Service::Display, Service::Console],
    })
  }
}

impl SingleEffectMachine for Launcher {
  type Input = Availability;
  type State = State;
  type Request = Event;
  type Effect = Effect;

  fn initialize(
    calculator: &Availability,
    _: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State {
        view: View::Launcher,
        calculator: *calculator,
        format: Format::default(),
      },
      effect: None,
    })
  }

  fn handle(mut state: State, event: Event) -> Result<SingleTransition<State, Effect>, Never> {
    let effect = match (event, state.view) {
      (Event::Pressed(code, report), _) => {
        let Ok(next) = state.press(code, report);
        next
      }
      (Event::Configured(Ok(format)), View::Calculator(_)) => {
        state.format = format;
        None
      }
      (Event::Configured(_) | Event::Performed, _) => None,
    };

    Ok(SingleTransition { state, effect })
  }
}

impl State {
  fn press(&mut self, code: u16, report: BootReport) -> Result<Option<Effect>, Never> {
    match (&mut self.view, code) {
      (View::Launcher, ESCAPE) => {
        self.view = View::Exited;
        Ok(None)
      }
      (View::Launcher, C) => self.launch_calculator(),
      (View::Launcher | View::Exited, _) => Ok(None),
      (View::Calculator(_), ESCAPE) => {
        self.view = View::Launcher;
        Ok(Some(Effect::ShowLauncher))
      }
      (View::Calculator(expression), _) => expression.press(code, report, self.format),
    }
  }

  fn launch_calculator(&mut self) -> Result<Option<Effect>, Never> {
    match self.calculator {
      Availability::Installed => {
        self.view = View::Calculator(Expression::EMPTY);
        Ok(Some(Effect::OpenCalculator(self.format)))
      }
      Availability::Absent => Ok(None),
    }
  }
}

impl Expression {
  fn press(
    &mut self,
    code: u16,
    report: BootReport,
    format: Format,
  ) -> Result<Option<Effect>, Never> {
    match code {
      RETURN => self.evaluate(format),
      F => toggle_format(format),
      BACKSPACE => {
        let Ok(()) = self.erase();
        Ok(Some(Effect::ShowExpression(*self)))
      }
      _ => self.type_key(code, report),
    }
  }

  fn evaluate(&mut self, format: Format) -> Result<Option<Effect>, Never> {
    let submitted = core::mem::replace(self, Expression::EMPTY);
    Ok(Some(match submitted.text().and_then(request) {
      Ok(argument) => Effect::Evaluate {
        expression: submitted,
        argument,
        format,
      },
      Err(InvalidExpression::Operator | InvalidExpression::Operand) => Effect::InvalidExpression,
    }))
  }

  fn type_key(&mut self, code: u16, report: BootReport) -> Result<Option<Effect>, Never> {
    let Ok(input) = expression_key(code, report);
    Ok(match input {
      Some(byte) => match self.append(byte) {
        Ok(Insertion::Stored) => Some(Effect::ShowExpression(*self)),
        Ok(Insertion::Full) => Some(Effect::ExpressionFull),
      },
      None => None,
    })
  }
}

fn toggle_format(format: Format) -> Result<Option<Effect>, Never> {
  Ok(Some(Effect::SaveFormat(match format {
    Format::Decimal => Format::Scientific,
    Format::Scientific => Format::Decimal,
  })))
}

struct Session<'a, Settings> {
  state: State,
  program: Option<Application>,
  browser: userspace::document::Preview<'a>,
  configuration: Settings,
  #[cfg(feature = "consoleos")]
  workspace: workspace::Workspace,
  #[cfg(feature = "consoleos")]
  link: crate::virtio_network::Link,
  #[cfg(feature = "consoleos")]
  access: access::Gate,
  #[cfg(feature = "consoleos")]
  power: power::Power,
  #[cfg(feature = "consoleos")]
  panels: panels::Panels,
  #[cfg(feature = "consoleos")]
  player: audio::Player,
  #[cfg(feature = "consoleos")]
  monitor: monitor::Output,
  #[cfg(feature = "consoleos")]
  removable: crate::xhci::volume::Drive,
  #[cfg(feature = "consoleos")]
  worker: Option<Worker>,
  #[cfg(feature = "consoleos")]
  terminal: Terminal,
  #[cfg(feature = "consoleos")]
  agenda: calendar::Agenda,
  #[cfg(feature = "consoleos")]
  download: crate::transfer::Transfer,
  #[cfg(feature = "consoleos")]
  probe: Option<userspace::scheduled::probe::Live>,
  #[cfg(feature = "consoleos")]
  clients: userspace::scheduled::desktop::Clients,
}

pub(super) fn run<Settings: SessionFiles>(
  (root, machine): (Option<Root>, Machine),
  memory: &mut Reserved,
  stack: Address,
  calculator: Option<Application>,
  configuration: Settings,
) -> Result<(), Error> {
  let availability = calculator
    .as_ref()
    .map_or(Availability::Absent, |_| Availability::Installed);
  let Ok(SingleTransition { state, .. }) = Launcher::initialize(&availability, None);
  #[cfg(feature = "consoleos")]
  let clients =
    userspace::scheduled::desktop::Clients::new(memory).map_err(|_| Error::Allocation)?;
  let Ok(browser) = BootstrapProcessor::run(userspace::document::Preview::new(memory, stack));
  #[cfg(feature = "consoleos")]
  let Ok(agenda) = calendar::Agenda::new(root);
  #[cfg(feature = "consoleos")]
  let Ok(power) = power::Power::discover(root, machine);
  #[cfg(feature = "consoleos")]
  let removable = crate::xhci::volume::Drive::new(machine, root)?;
  #[cfg(feature = "consoleos")]
  let Ok(player) = audio::Player::new(machine);
  #[cfg(feature = "consoleos")]
  let Ok(monitor) = monitor::Output::discover(&power);
  #[cfg(feature = "consoleos")]
  let terminal = Terminal::new().map_err(|_allocation| Error::Allocation)?;
  let created = Session {
    #[cfg(feature = "consoleos")]
    player,
    #[cfg(feature = "consoleos")]
    monitor,
    #[cfg(feature = "consoleos")]
    agenda,
    #[cfg(feature = "consoleos")]
    download: crate::transfer::Transfer::default(),
    #[cfg(feature = "consoleos")]
    probe: None,
    #[cfg(feature = "consoleos")]
    clients,
    state,
    program: calculator,
    browser,
    configuration,
    #[cfg(feature = "consoleos")]
    workspace: workspace::Workspace::default(),
    #[cfg(feature = "consoleos")]
    link: crate::virtio_network::Link::New,
    #[cfg(feature = "consoleos")]
    access: access::Gate::default(),
    #[cfg(feature = "consoleos")]
    power,
    #[cfg(feature = "consoleos")]
    panels: panels::Panels::default(),
    #[cfg(feature = "consoleos")]
    removable,
    #[cfg(feature = "consoleos")]
    worker: None,
    #[cfg(feature = "consoleos")]
    terminal,
  };
  #[cfg(feature = "consoleos")]
  let Ok(session) = created.begin();
  #[cfg(not(feature = "consoleos"))]
  let session = {
    let Ok(()) = launcher(availability);
    created
  };

  input::drive(root, machine, session, Session::turn, || {
    line(format_args!("Console keyboard ready"))
  })
}

fn launcher(calculator: Availability) -> Result<(), Never> {
  let Ok(()) = line(format_args!("Console launcher"));
  #[cfg(feature = "consoleos")]
  let Ok(()) = line(format_args!(
    "F1: Editor | F2: Reader | F5: Local browser | F6: Network test"
  ));

  #[cfg(feature = "consoleos")]
  let Ok(()) = line(format_args!(
    "F7: Child input | F10: Stream or cancel | F11: Child fault | K: Calendar | L: Packages | V: Files | A: Audio"
  ));

  #[cfg(feature = "consoleos")]
  let Ok(()) = line(format_args!(
    "Z: Text size | Y: Intensity | G: Open USB volume | H: Copy part | Backtick: Controls"
  ));

  #[cfg(feature = "consoleos")]
  let Ok(()) = line(format_args!(
    "W: Save layout | Q: Restore layout | Scroll Lock: Switch display"
  ));

  match calculator {
    Availability::Installed => line(format_args!("C: Calculator | Esc: Exit")),
    Availability::Absent => line(format_args!("Esc: Exit")),
  }
}

#[cfg(feature = "consoleos")]
impl<Settings: SessionFiles> routing::Desktop for Session<'_, Settings> {
  type Input = input::Turn;
  type Action = Action;

  fn intercept(
    &mut self,
    stage: routing::Stage,
    turn: &input::Turn,
  ) -> Result<Option<Action>, Never> {
    use routing::Stage;

    match stage {
      Stage::Display => {
        let Ok(()) = self.poll_display();
        Ok(None)
      }
      Stage::Seat => self.authorize(turn),
      Stage::Playback => self.playback(turn),
      Stage::Panels => {
        let Ok(handled) = self.panel_input(turn);
        Ok(handled.map(|()| Action::Continue))
      }
      Stage::Worker => self.dispatch_worker(),
    }
  }

  fn deliver(&mut self, turn: input::Turn) -> Result<Action, Never> {
    let Ok(destination) = match self.state.view {
      View::Launcher => self.browser.route(&turn),
      View::Calculator(_) | View::Exited => Ok(userspace::document::Focus::Session),
    };

    match destination {
      userspace::document::Focus::Browser => self.browser_turn(turn),
      userspace::document::Focus::Session => self.session_turn(turn),
    }
  }
}

#[cfg(feature = "consoleos")]
impl<Settings: SessionFiles> Session<'_, Settings> {
  fn begin(mut self) -> Result<Self, Never> {
    let Ok(_capture) = crate::display::FirmwareDisplay::run(crate::display::prepare_capture());
    let Ok(()) = self.welcome();
    Ok(self)
  }

  fn turn(&mut self, turn: input::Turn) -> Result<Action, Never> {
    console_core_state_machine::portable::Effect::run(routing::dispatch(turn), self)
  }

  fn dispatch_worker(&mut self) -> Result<Option<Action>, Never> {
    let Ok(pending) = self.workspace.pending();
    let Ok((memory, stack)) = self.browser.execution();

    match Worker::turn(&mut self.worker, pending, memory, stack) {
      Ok(_) => Ok(None),
      Err(fault) => {
        let Ok(()) = line(format_args!("Worker dispatch failed: {fault:?}"));
        Ok(Some(Action::Exit))
      }
    }
  }

  fn browser_turn(&mut self, turn: input::Turn) -> Result<Action, Never> {
    let Ok(action) = BootstrapProcessor::run(self.browser.turn(turn));
    let Ok(focus) = self.browser.focus();

    match focus {
      userspace::document::Focus::Session => {
        let Ok(()) = self.restore_workspace();
      }
      userspace::document::Focus::Browser => {}
    }

    Ok(action)
  }

  fn desktop_key(&mut self, code: u16, report: BootReport) -> Result<Action, Never> {
    use shortcuts::Shortcut;

    let Ok(binding) = shortcuts::lookup(code);

    match (binding, &self.probe) {
      #[cfg(feature = "consoleos-test")]
      (Some(Shortcut::NativeTest), Some(_)) => {
        let Ok(()) = line(format_args!("Native test failed: close Probe first"));
        Ok(Action::Continue)
      }
      #[cfg(feature = "consoleos-test")]
      (Some(Shortcut::NativeTest), None) => self.run_test_program(),
      (Some(Shortcut::Global(system)), _) => self.system_key(system),
      (Some(Shortcut::Launcher(app)), _) => self.workspace_key(Some(app), code, report),
      (None, _) => self.workspace_key(None, code, report),
    }
  }

  fn system_key(&mut self, system: shortcuts::System) -> Result<Action, Never> {
    use shortcuts::System;

    match system {
      System::SwapScreen => self.move_screen(),
      System::Network => self.network_test(),
      System::Input => self.child(Command::Input),
      System::Stream => self.child(Command::Stream),
      System::Fault => self.child(Command::Fault),
    }
  }

  fn network_test(&mut self) -> Result<Action, Never> {
    let Ok(()) = match self.link.fetch() {
      Ok(token) => line(format_args!(
        "Network token {:08x}",
        u32::from_be_bytes(token)
      )),
      Err(error) => line(format_args!("Network offline {error:?}")),
    };
    Ok(Action::Continue)
  }

  fn workspace_key(
    &mut self,
    launcher: Option<shortcuts::App>,
    code: u16,
    report: BootReport,
  ) -> Result<Action, Never> {
    let Ok((workspace, mut host)) = self.workspace_host();
    let Ok(route) = workspace.key(code, report, &mut host);

    match (route, launcher) {
      (workspace::Route::Handled, _) => Ok(Action::Continue),
      (workspace::Route::Launcher, Some(app)) => self.open_app(app),
      (workspace::Route::Launcher, None) => self.calculator_key(code, report),
    }
  }

  fn open_app(&mut self, app: shortcuts::App) -> Result<Action, Never> {
    use shortcuts::App;

    let Ok(()) = match app {
      App::Files(action) => self.folders(action),
      App::Packages(action) => return self.packages(action),
      App::Audio => self.player.open(),
      App::Settings(setting) => self.settings_key(setting),
      App::Calendar(command) => self.agenda.handle(command),
    };
    Ok(Action::Continue)
  }

  fn settings_key(&mut self, setting: shortcuts::Setting) -> Result<(), Never> {
    use shortcuts::Setting;

    match setting {
      Setting::SaveLayout => self.save_layout(),
      Setting::RestoreLayout => self.restore_layout(),
      Setting::Appearance(change) => self.change_display(change),
    }
  }
}

impl<Settings: SessionFiles> Session<'_, Settings> {
  #[cfg(not(feature = "consoleos"))]
  fn turn(&mut self, turn: input::Turn) -> Result<Action, Never> {
    self.session_turn(turn)
  }

  fn session_turn(&mut self, turn: input::Turn) -> Result<Action, Never> {
    match turn {
      input::Turn::Key {
        code,
        edge: KeyEdge::Press,
        report,
      } => {
        #[cfg(feature = "consoleos")]
        match self.state.view {
          View::Launcher => return self.desktop_key(code, report),
          View::Calculator(_) | View::Exited => {}
        }

        self.calculator_key(code, report)
      }
      #[cfg(feature = "consoleos")]
      input::Turn::Tap(_) => Ok(Action::Continue),
      input::Turn::Key {
        edge: KeyEdge::Release,
        ..
      }
      | input::Turn::Idle => Ok(Action::Continue),
    }
  }

  fn calculator_key(&mut self, code: u16, report: BootReport) -> Result<Action, Never> {
    let pressed = Event::Pressed(code, report);
    let program = Launcher::respond(self.state, pressed, EFFECTS_PER_KEY, |effect| {
      move |session: &mut Self| session.perform(effect)
    });
    self.state = match console_core_state_machine::portable::Effect::run(program, self) {
      Ok(state) => state,
      Err(_pending) => {
        let Ok(()) = line(format_args!("Calculator exceeded its effect budget."));
        return Ok(Action::Exit);
      }
    };

    self.apply_key()
  }

  fn apply_key(&mut self) -> Result<Action, Never> {
    Ok(match self.state.view {
      View::Launcher | View::Calculator(_) => Action::Continue,
      View::Exited => Action::Exit,
    })
  }

  fn perform(&mut self, effect: Effect) -> Result<Event, Never> {
    let Ok(()) = match effect {
      Effect::ShowLauncher => launcher(self.state.calculator),
      Effect::OpenCalculator(fallback) => return self.open_calculator(fallback),
      Effect::SaveFormat(next) => return self.save_format(next),
      Effect::ShowExpression(_)
      | Effect::ExpressionFull
      | Effect::InvalidExpression
      | Effect::Evaluate { .. } => self.show_result(effect),
    };

    Ok(Event::Performed)
  }

  fn show_result(&mut self, effect: Effect) -> Result<(), Never> {
    match effect {
      Effect::ShowLauncher | Effect::OpenCalculator(_) | Effect::SaveFormat(_) => Ok(()),
      Effect::ShowExpression(expression) => expression.show(),
      Effect::ExpressionFull => line(format_args!("Expression is full. Press Backspace.")),
      Effect::InvalidExpression => line(format_args!(
        "Enter two whole numbers from 0 to 65535 with +, -, * or /."
      )),
      Effect::Evaluate {
        expression,
        argument,
        format,
      } => self.evaluate(expression, argument, format),
    }
  }

  fn open_calculator(&mut self, fallback: Format) -> Result<Event, Never> {
    let Ok(()) = line(format_args!(
      "Calculator opened. Type a calculation and press Enter. Esc returns."
    ));
    let read = console_application_calculator_configuration::run(Request::Open);
    let loaded = console_program_runtime::Effect::run(read, &mut self.configuration);

    let format = match loaded {
      Ok(format) => format,
      Err(fault) => {
        let Ok(()) = line(format_args!(
          "Calculator could not load its number format: {fault}"
        ));
        fallback
      }
    };
    let Ok(()) = show_format(format);
    let Ok(()) = line(format_args!("F: Change number format"));

    Ok(Event::Configured(loaded))
  }

  fn save_format(&mut self, next: Format) -> Result<Event, Never> {
    let write = console_application_calculator_configuration::run(Request::Set(next));
    let saved = console_program_runtime::Effect::run(write, &mut self.configuration);

    let Ok(()) = match saved {
      Ok(format) => show_format(format),
      Err(fault) => line(format_args!(
        "Calculator could not save its number format: {fault}"
      )),
    };
    Ok(Event::Configured(saved))
  }

  fn evaluate(
    &mut self,
    expression: Expression,
    argument: [u8; 8],
    format: Format,
  ) -> Result<(), Never> {
    let program = match &mut self.program {
      Some(matched_program) => matched_program,
      None => return line(format_args!("Calculator is not installed")),
    };

    let Ok((memory, stack)) = self.browser.execution();
    let result = program.run(move |_context, image| {
      let calculation = userspace::calculate(memory, stack, image, argument);
      BootstrapProcessor::run(calculation)
    });

    match result {
      Err(error) => line(format_args!("Calculator launch failed: {error}")),
      Ok(Err(error)) => line(format_args!("Calculator could not run: {error}")),
      Ok(Ok(answer)) => expression.show_answer(answer, format),
    }
  }
}

fn show_format(format: Format) -> Result<(), Never> {
  let Ok(name) = format.name();
  line(format_args!("Number format: {name}"))
}

fn expression_key(code: u16, report: BootReport) -> Result<Option<u8>, Never> {
  let Ok(shift) = report.shifted();
  let Ok(letter) = character(code, shift);

  Ok(match (code, shift, letter) {
    (0x2d, Shift::Clear, _) => Some(b'-'),
    (0x2e, Shift::Pressed, _) => Some(b'+'),
    (0x38, Shift::Clear, _) => Some(b'/'),
    (_, _, Some(digit_or_star @ ('0'..='9' | '*'))) => {
      let Ok(byte) = wrapped::<_, u8>(u32::from(digit_or_star));
      Some(byte)
    }
    _ => None,
  })
}

#[derive(Clone, Copy)]
struct Expression {
  bytes: [u8; 11],
  length: u8,
}

enum Insertion {
  Stored,
  Full,
}

impl Expression {
  const EMPTY: Self = Self {
    bytes: [0; 11],
    length: 0,
  };

  #[doc = "Keep the expression off the serial log because it survives a screen lock."]
  fn show(&self) -> Result<(), Never> {
    let Ok(()) = FirmwareDisplay::run(display::print(format_args!("{self}")));
    PrimarySerialPort::run(serial::print("console-kernel: Calculator input updated"))
  }

  fn show_answer(&self, result: Option<f64>, format: Format) -> Result<(), Never> {
    let answer = match result {
      Some(number) => number,
      None => {
        let Ok(()) = FirmwareDisplay::run(display::print(format_args!("{self} = Error")));
        return PrimarySerialPort::run(serial::print(
          "console-kernel: Calculator error displayed",
        ));
      }
    };
    let Ok(()) = match format {
      Format::Decimal => FirmwareDisplay::run(display::print(format_args!("{self} = {answer}"))),
      Format::Scientific => {
        FirmwareDisplay::run(display::print(format_args!("{self} = {answer:e}")))
      }
    };
    PrimarySerialPort::run(serial::print("console-kernel: Calculator result displayed"))
  }

  fn append(&mut self, byte: u8) -> Result<Insertion, Never> {
    let Ok(end) = index(self.length);

    match self.bytes.get_mut(end) {
      Some(slot) => {
        *slot = byte;
        self.length = self.length.within_limits_add(1);
        Ok(Insertion::Stored)
      }
      None => Ok(Insertion::Full),
    }
  }

  fn erase(&mut self) -> Result<(), Never> {
    self.length = self.length.within_limits_subtract(1);
    Ok(())
  }

  fn text(&self) -> Result<&str, InvalidExpression> {
    let Ok(end) = index(self.length);
    let initialized = self.bytes.get(..end).ok_or(InvalidExpression::Operand)?;

    core::str::from_utf8(initialized).map_err(|_| InvalidExpression::Operand)
  }
}

impl fmt::Display for Expression {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    let text = self.text().map_err(|_| fmt::Error)?;
    out.write_str(text)
  }
}

enum InvalidExpression {
  Operator,
  Operand,
}

fn request(expression: &str) -> Result<[u8; 8], InvalidExpression> {
  let found = expression
    .find(['+', '-', '*', '/'])
    .map(fixed_index)
    .ok_or(InvalidExpression::Operator)?;
  let Ok(operator_offset) = found;
  parse_operation(expression, operator_offset)
}

fn parse_operation(expression: &str, operator_offset: u64) -> Result<[u8; 8], InvalidExpression> {
  let Ok(operator_index) = index(operator_offset);
  let (left, remainder) = expression
    .split_at_checked(operator_index)
    .ok_or(InvalidExpression::Operator)?;
  let (operator, right) = remainder
    .split_at_checked(1)
    .ok_or(InvalidExpression::Operator)?;
  let opcode = operator
    .as_bytes()
    .first()
    .copied()
    .ok_or(InvalidExpression::Operator)?;
  let left_operand = operand(left)?;
  let right_operand = operand(right)?;
  let [left_lo, left_hi] = left_operand.to_le_bytes();
  let [right_lo, right_hi] = right_operand.to_le_bytes();

  Ok([left_lo, left_hi, right_lo, right_hi, opcode, 0, 0, 0])
}

enum OperandSyntax {
  Decimal,
  Invalid,
}

impl From<bool> for OperandSyntax {
  fn from(decimal: bool) -> Self {
    match decimal {
      true => Self::Decimal,
      false => Self::Invalid,
    }
  }
}

fn operand(text: &str) -> Result<u16, InvalidExpression> {
  match OperandSyntax::from(text.bytes().all(|byte| byte.is_ascii_digit())) {
    OperandSyntax::Decimal => text.parse().map_err(|_| InvalidExpression::Operand),
    OperandSyntax::Invalid => Err(InvalidExpression::Operand),
  }
}

#[cfg(feature = "consoleos")]
impl<S: SessionFiles> Session<'_, S> {
  fn workspace_host(
    &mut self,
  ) -> Result<
    (
      &mut workspace::Workspace,
      userspace::scheduled::desktop::Host<'_, S>,
    ),
    Never,
  > {
    let Ok((memory, stack)) = self.browser.execution();
    Ok((
      &mut self.workspace,
      userspace::scheduled::desktop::Host {
        clients: &mut self.clients,
        files: &mut self.configuration,
        memory,
        stack,
      },
    ))
  }

  fn restore_workspace(&mut self) -> Result<(), Never> {
    let Ok((workspace, mut host)) = self.workspace_host();
    workspace.restore(&mut host)
  }
}
