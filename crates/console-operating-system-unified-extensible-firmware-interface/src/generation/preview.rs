//! The firmware preview only runs the configured calculator.
use super::{Action, Address, Application, Formats, Never, Reserved, Runtime, launcher, line};
use crate::{
  acpi::Root,
  input,
  xhci::{Error, Machine},
};
use console_operating_system_consoleos::events::KeyEdge;

pub(crate) struct Host;

impl super::SessionHost for Host {
  type Settings = crate::firmware::configuration::Calculator;
  type Error = Never;
  const MODE: super::output::Mode = super::output::Mode::Preview;
  const CONTROLLERS: super::Controllers = super::Controllers::Keyboard;

  fn open(
    approved: &'static [u8],
    firmware: Self::Settings,
  ) -> Result<super::Opened<Self::Settings>, Never> {
    Ok(super::Opened {
      program: approved.to_vec(),
      settings: firmware,
      admission: None,
    })
  }
}

pub(crate) fn run<Settings: Formats>(
  (root, machine): (Option<Root>, Machine),
  memory: &mut Reserved,
  stack: Address,
  calculator: Option<Application>,
  configuration: Settings,
) -> Result<(), Error> {
  let Ok(runtime) = Runtime::new(memory, stack, calculator, configuration);
  let Ok(()) = launcher(runtime.state.calculator);
  input::drive(root, machine, runtime, Runtime::turn, || {
    line(format_args!("Console keyboard ready"))
  })
}

impl<Settings: Formats> Runtime<'_, Settings> {
  fn turn(&mut self, turn: input::Turn) -> Result<Action, Never> {
    match turn {
      input::Turn::Key {
        code,
        edge: KeyEdge::Press,
        report,
      } => self.calculator_key(code, report),
      input::Turn::Key {
        edge: KeyEdge::Release,
        ..
      }
      | input::Turn::Tap(_)
      | input::Turn::Idle => Ok(Action::Continue),
    }
  }
}

impl Formats for crate::firmware::configuration::Calculator {
  fn configure(
    &mut self,
    request: super::Request,
  ) -> Result<super::Format, console_application_calculator_configuration::Error> {
    console_program_runtime::Effect::run(
      console_application_calculator_configuration::run(request),
      self,
    )
  }
}
