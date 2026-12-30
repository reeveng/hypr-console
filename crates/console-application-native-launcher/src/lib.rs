//! Native launcher state, presentation and input policy. The host supplies
//! application actions, persistence, execution and an optional drawing surface.
#![no_std]
#![forbid(unsafe_code)]

use console_application_calculator_configuration::Format;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_number_conversion::{fixed_index, index};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use core::fmt;

pub mod desktop;
pub mod output;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CalculatorAction {
  Open,
  Back,
  Insert(char),
  Delete,
  Format,
  Evaluate,
}

#[derive(Clone, Copy)]
pub enum View {
  Launcher,
  Calculator(Expression),
  Exited,
}

#[derive(Clone, Copy)]
pub enum Availability {
  Installed,
  Absent,
}

#[derive(Clone, Copy)]
pub struct State {
  pub view: View,
  pub calculator: Availability,
  pub format: Format,
}

pub struct Launcher;

pub enum Event {
  Pressed(CalculatorAction),
  Configured(Result<Format, console_application_calculator_configuration::Error>),
  Performed,
}

pub enum Effect {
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

#[doc = "Owner = Native launcher session"]
#[doc = "Lifetime = 1 launcher session"]
#[doc = "Cost = 1 display or calculator command per event"]
#[doc = "Failure = Invalid input and capacity errors produce feedback. A failed configuration leaves the format unchanged."]
#[doc = "Recovery = Edit the expression or return to the launcher."]
#[doc = "Late events = Configuration replies only apply in calculator view. Completion carries no additional work."]
#[doc = "Authorize Initialize by session host -> none"]
#[doc = "Authorize Pressed by launcher input -> Evaluate, ExpressionFull, InvalidExpression, OpenCalculator, SaveFormat, ShowExpression, ShowLauncher"]
#[doc = "Authorize Configured by command interpreter -> none"]
#[doc = "Authorize Performed by command interpreter -> none"]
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
      (Event::Pressed(action), _) => {
        let Ok(next) = state.press(action);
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
  fn press(&mut self, action: CalculatorAction) -> Result<Option<Effect>, Never> {
    match (&mut self.view, action) {
      (View::Launcher, CalculatorAction::Back) => {
        self.view = View::Exited;
        Ok(None)
      }
      (View::Launcher, CalculatorAction::Open) => self.launch_calculator(),
      (View::Launcher | View::Exited, _) => Ok(None),
      (View::Calculator(_), CalculatorAction::Back) => {
        self.view = View::Launcher;
        Ok(Some(Effect::ShowLauncher))
      }
      (View::Calculator(expression), _) => expression.press(action, self.format),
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
  fn press(&mut self, action: CalculatorAction, format: Format) -> Result<Option<Effect>, Never> {
    match action {
      CalculatorAction::Evaluate => self.evaluate(format),
      CalculatorAction::Format => toggle_format(format),
      CalculatorAction::Delete => {
        let Ok(()) = self.erase();
        Ok(Some(Effect::ShowExpression(*self)))
      }
      CalculatorAction::Insert(symbol) => self.insert(symbol),
      CalculatorAction::Open | CalculatorAction::Back => Ok(None),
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

  fn insert(&mut self, symbol: char) -> Result<Option<Effect>, Never> {
    match symbol {
      '0'..='9' | '+' | '-' | '*' | '/' => {}
      _ => return Ok(None),
    }
    let Ok(byte) = console_core_number_conversion::wrapped::<_, u8>(u32::from(symbol));
    let Ok(insertion) = self.append(byte);
    Ok(Some(match insertion {
      Insertion::Stored => Effect::ShowExpression(*self),
      Insertion::Full => Effect::ExpressionFull,
    }))
  }
}

fn toggle_format(format: Format) -> Result<Option<Effect>, Never> {
  Ok(Some(Effect::SaveFormat(match format {
    Format::Decimal => Format::Scientific,
    Format::Scientific => Format::Decimal,
  })))
}

#[derive(Clone, Copy)]
pub struct Expression {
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
