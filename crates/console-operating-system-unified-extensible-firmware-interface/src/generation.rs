//! Native session for an immutable program set supplied by the image build.

use console_application_calculator_configuration::{self, Format, Request};
use console_application_native_launcher::{
  Availability, CalculatorAction, Effect, Event, Expression, Launcher, State, View, output,
};
use console_core_state_machine::{Never, SingleEffectMachine, SingleTransition};
use console_kernel::interrupts::Address;

use console_operating_system_consoleos::input::{BootReport, controllers::Controllers};
use console_operating_system_consoleos::keyboard::{Shift, character};
use console_operating_system_consoleos::login::Admission;

use crate::display::FirmwareDisplay;
use crate::input::{Action, line};

use crate::userspace::{self, BootstrapProcessor, Reserved};

use console_operating_system_consoleos::program_runtime::Application;

pub(crate) trait Formats {
  fn configure(
    &mut self,
    request: Request,
  ) -> Result<Format, console_application_calculator_configuration::Error>;
}

#[cfg(console_generation)]
pub(super) const CALCULATOR: Option<&[u8]> =
  Some(include_bytes!(concat!(env!("OUT_DIR"), "/calculator.bin")));
#[cfg(not(console_generation))]
pub(super) const CALCULATOR: Option<&[u8]> = None;

cfg_select! {
  feature = "installed-generation" => {
    #[path = "generation/installed.rs"]
    mod host;
    pub(crate) use host::{appearance, SessionFiles};
  }
  _ => {
    #[path = "generation/preview.rs"]
    mod host;
  }
}

pub(crate) use host::{Host, run};

pub(crate) const MODE: output::Mode = Host::MODE;
pub(crate) const CONTROLLERS: Controllers = Host::CONTROLLERS;

pub(crate) struct Opened<Settings> {
  pub program: alloc::vec::Vec<u8>,
  pub settings: Settings,
  pub admission: Option<Admission>,
}

pub(crate) trait SessionHost {
  type Settings: Formats;
  type Error: core::fmt::Display;
  const MODE: output::Mode;
  const CONTROLLERS: Controllers;

  fn open(
    approved: &'static [u8],
    firmware: crate::firmware::configuration::Calculator,
  ) -> Result<Opened<Self::Settings>, Self::Error>;
}

const EFFECTS_PER_KEY: u32 = 1;

struct Runtime<'a, Settings> {
  state: State,
  program: Option<Application>,
  browser: userspace::document::Preview<'a>,
  configuration: Settings,
}

fn launcher(calculator: Availability) -> Result<(), Never> {
  output::launcher(&mut FirmwareDisplay, calculator)
}

impl<'a, Settings: Formats> Runtime<'a, Settings> {
  fn new(
    memory: &'a mut Reserved,
    stack: Address,
    calculator: Option<Application>,
    configuration: Settings,
  ) -> Result<Self, Never> {
    let availability = calculator
      .as_ref()
      .map_or(Availability::Absent, |_| Availability::Installed);
    let Ok(SingleTransition { state, .. }) = Launcher::initialize(&availability, None);
    let Ok(browser) = BootstrapProcessor::run(userspace::document::Preview::new(memory, stack));
    Ok(Self {
      state,
      program: calculator,
      browser,
      configuration,
    })
  }

  #[cfg(feature = "installed-generation")]
  fn reset_launcher(&mut self) -> Result<(), Never> {
    let Ok(initial) = Launcher::initialize(&self.state.calculator, None);
    self.state = initial.state;
    Ok(())
  }

  fn calculator_key(&mut self, code: u16, report: BootReport) -> Result<Action, Never> {
    let Ok(shift) = report.shifted();
    let Ok(symbol) = character(code, shift);
    let action = match (code, shift) {
      (0x06, _) => CalculatorAction::Open,
      (0x29, _) => CalculatorAction::Back,
      (0x28, _) => CalculatorAction::Evaluate,
      (0x2a, _) => CalculatorAction::Delete,
      (0x09, _) => CalculatorAction::Format,
      (0x2d, Shift::Clear) => CalculatorAction::Insert('-'),
      (0x2e, Shift::Pressed) => CalculatorAction::Insert('+'),
      (0x38, Shift::Clear) => CalculatorAction::Insert('/'),
      _ => match symbol {
        Some(symbol) => CalculatorAction::Insert(symbol),
        None => return self.apply_key(),
      },
    };
    self.calculator_action(action)
  }

  fn calculator_action(&mut self, action: CalculatorAction) -> Result<Action, Never> {
    let pressed = Event::Pressed(action);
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
      Effect::ShowExpression(expression) => output::expression(&mut FirmwareDisplay, expression),
      Effect::ExpressionFull => line(format_args!("Expression is full. Press Backspace.")),
      Effect::InvalidExpression => output::invalid(&mut FirmwareDisplay),
      Effect::Evaluate {
        expression,
        argument,
        format,
      } => self.evaluate(expression, argument, format),
    }
  }

  fn open_calculator(&mut self, fallback: Format) -> Result<Event, Never> {
    let Ok(shown) = output::calculator(&mut FirmwareDisplay);
    let loaded = self.configuration.configure(Request::Open);

    let format = match loaded {
      Ok(format) => format,
      Err(fault) => {
        let Ok(()) = line(format_args!(
          "Calculator could not load its number format: {fault}"
        ));
        fallback
      }
    };
    let Ok(()) = output::format(&mut FirmwareDisplay, format);
    let Ok(()) = output::notice(
      &mut FirmwareDisplay,
      shown,
      format_args!("F: Change number format"),
    );

    Ok(Event::Configured(loaded))
  }

  fn save_format(&mut self, next: Format) -> Result<Event, Never> {
    let saved = self.configuration.configure(Request::Set(next));

    let Ok(()) = match saved {
      #[cfg(feature = "installed-generation")]
      Ok(_) => return Ok(Event::Performed),
      #[cfg(not(feature = "installed-generation"))]
      Ok(format) => output::format(&mut FirmwareDisplay, format),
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
      Ok(Ok(answer)) => output::answer(&mut FirmwareDisplay, expression, answer, format),
    }
  }
}
