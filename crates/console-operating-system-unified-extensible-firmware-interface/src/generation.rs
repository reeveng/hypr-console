//! Native session for an immutable program set supplied by the image build.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_application_calculator_configuration::{self, Format, Request};
use console_core_number_conversion::{fixed_index, index, wrapped};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_kernel::events::KeyEdge;
use console_kernel::interrupts::Address;
use console_kernel::usb_keyboard::{BootReport, Shift, character};
use core::fmt;

use crate::acpi::Root;
use crate::firmware::configuration::Calculator;
use crate::input::{self, Action, line};
use crate::userspace::{self, BootstrapProcessor, Reserved};
use crate::xhci::{Error, Machine};

#[cfg(console_generation)]
pub(super) const CALCULATOR: Option<&[u8]> =
  Some(include_bytes!(concat!(env!("OUT_DIR"), "/calculator.bin")));
#[cfg(not(console_generation))]
pub(super) const CALCULATOR: Option<&[u8]> = None;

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

struct Session<'a> {
  state: State,
  program: &'static [u8],
  memory: &'a mut Reserved,
  stack: Address,
  configuration: Calculator,
}

pub(super) fn run(
  (root, machine): (Option<Root>, Machine),
  memory: &mut Reserved,
  stack: Address,
  calculator: &'static [u8],
  configuration: Calculator,
) -> Result<(), Error> {
  let availability = match calculator {
    [_, ..] => Availability::Installed,
    [] => Availability::Absent,
  };
  let Ok(SingleTransition { state, .. }) = Launcher::initialize(&availability, None);
  let session = Session {
    state,
    program: calculator,
    memory,
    stack,
    configuration,
  };
  let Ok(()) = launcher(calculator);

  input::listen(root, machine, session, Session::key, || {
    line(format_args!("Console keyboard ready"))
  })
}

fn launcher(calculator: &[u8]) -> Result<(), Never> {
  let Ok(()) = line(format_args!("Console launcher"));

  match calculator {
    [_, ..] => line(format_args!("C: Calculator | Esc: Exit")),
    [] => line(format_args!("Esc: Exit")),
  }
}

impl Session<'_> {
  fn key(&mut self, code: u16, edge: KeyEdge, report: BootReport) -> Result<Action, Never> {
    match edge {
      KeyEdge::Release => return Ok(Action::Continue),
      KeyEdge::Press => {}
    }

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
      Effect::ShowLauncher => launcher(self.program),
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
      Effect::ShowExpression(expression) => line(format_args!("{expression}")),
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
      "Calculator opened. Type 12+34 and press Enter. Esc returns."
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
    let calculation = userspace::calculate(self.memory, self.stack, self.program, argument);

    match BootstrapProcessor::run(calculation) {
      Ok(Some(answer)) => match format {
        Format::Decimal => line(format_args!("{expression} = {answer}")),
        Format::Scientific => line(format_args!("{expression} = {answer:e}")),
      },
      Ok(None) => line(format_args!("{expression} = Error")),
      Err(error) => line(format_args!("Calculator could not run: {error}")),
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
