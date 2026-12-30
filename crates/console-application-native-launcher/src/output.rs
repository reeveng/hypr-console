//! Text and graphical hosts share the same session. Private content must
//! never be echoed to the diagnostic channel, including on a text display.
use crate::{
  Availability, Expression, Format, Never,
  desktop::{Page, Paint, Presentation},
};
use console_core_state_machine::portable::Effect;
use core::fmt;

pub enum Mode {
  Preview,
  Desktop,
}

pub trait Output {
  const MODE: Mode;

  fn paint(&mut self, command: Paint<'_>) -> Result<Presentation, Never>;

  fn print(&mut self, text: fmt::Arguments<'_>) -> Result<(), Never>;

  fn detail(&mut self, event: fmt::Arguments<'_>) -> Result<(), Never>;
}

pub fn notice(
  host: &mut impl Output,
  shown: Presentation,
  message: fmt::Arguments<'_>,
) -> Result<(), Never> {
  match shown {
    Presentation::Discarded => {
      let Ok(()) = host.print(message);
    }
    Presentation::Presented => {}
  }

  host.detail(message)
}

pub fn launcher<H: Output>(host: &mut H, calculator: Availability) -> Result<(), Never> {
  let Ok(shown) = paint_launcher(host, calculator);
  let Ok(()) = notice(host, shown, format_args!("Console launcher"));

  match (H::MODE, shown) {
    (Mode::Desktop, Presentation::Discarded) => {
      let Ok(()) = launcher_help(host);
    }
    (Mode::Preview, _) | (Mode::Desktop, Presentation::Presented) => {}
  }

  match calculator {
    Availability::Installed => notice(host, shown, format_args!("C: Calculator | Esc: Exit")),
    Availability::Absent => notice(host, shown, format_args!("Esc: Exit")),
  }
}

fn paint_launcher<H: Output>(
  host: &mut H,
  calculator: Availability,
) -> Result<Presentation, Never> {
  match (&H::MODE, calculator) {
    (Mode::Desktop, Availability::Installed) => host.paint(Paint::Open(Page::Home)),
    (Mode::Preview, _) | (Mode::Desktop, Availability::Absent) => Ok(Presentation::Discarded),
  }
}

fn launcher_help(host: &mut impl Output) -> Result<(), Never> {
  for help in [
    "F1: Editor | F2: Reader | F5: Local browser | F6: Network test",
    "F7: Child input | F10: Stream or cancel | F11: Child fault | K: Calendar | L: Packages | V: Files | A: Audio",
    "Z: Text size | Y: Intensity | G: Open USB volume | H: Copy part | Backtick: Controls",
    "W: Save layout | Q: Restore layout | Scroll Lock: Switch display",
  ] {
    let Ok(()) = notice(host, Presentation::Discarded, format_args!("{help}"));
  }

  Ok(())
}

pub fn workspace(host: &mut impl Output, page: Page, shown: Presentation) -> Result<(), Never> {
  let help = match page {
    Page::Editor | Page::WriteReview => {
      "Editor. F2: Reader | F3: Request read | F4: Save and switch | Esc: Launcher"
    }
    Page::Reader | Page::ReadReview | Page::ReadQueued => {
      "Reader. F1: Editor | Arrows: Scroll | F3: Open | Esc: Launcher"
    }
    Page::Home | Page::Calculator => return Ok(()),
  };
  notice(host, shown, format_args!("{help}"))
}

pub fn calculator(host: &mut impl Output) -> Result<Presentation, Never> {
  let Ok(shown) = host.paint(Paint::Open(Page::Calculator));
  let Ok(()) = notice(
    host,
    shown,
    format_args!("Calculator opened. Type a calculation and press Enter. Esc returns."),
  );
  Ok(shown)
}

pub fn resume(host: &mut impl Output, mode: Format, current: Expression) -> Result<(), Never> {
  let Ok(_opened) = host.paint(Paint::Open(Page::Calculator));
  let Ok(()) = format(host, mode);
  expression(host, current)
}

pub fn format(host: &mut impl Output, format: Format) -> Result<(), Never> {
  let Ok(name) = format.name();
  let Ok(shown) = host.paint(Paint::Format(name));
  notice(host, shown, format_args!("Number format: {name}"))
}

pub fn invalid(host: &mut impl Output) -> Result<(), Never> {
  let Ok(_shown) = host.paint(Paint::Number(format_args!("Invalid input")));
  notice(
    host,
    Presentation::Discarded,
    format_args!("Enter two whole numbers from 0 to 65535 with +, -, * or /."),
  )
}

pub struct Field<'a> {
  pub label: &'a str,
  pub text: &'a str,
}

#[must_use]
pub fn field<H: Output>(Field { label, text }: Field<'_>) -> impl Effect<(), Never, H> {
  move |host: &mut H| {
    let Ok(shown) = host.paint(Paint::Field(text));

    match shown {
      Presentation::Discarded => {
        let Ok(()) = host.print(format_args!("{label} [{text}]"));
      }
      Presentation::Presented => {}
    }

    notice(host, shown, format_args!("{label} length {}", text.len()))
  }
}

fn readout(host: &mut impl Output, value: fmt::Arguments<'_>) -> Result<(), Never> {
  match host.paint(Paint::Number(value)) {
    Ok(Presentation::Presented) => Ok(()),
    Ok(Presentation::Discarded) => host.print(value),
  }
}

pub fn expression(host: &mut impl Output, current: Expression) -> Result<(), Never> {
  let Ok(()) = readout(host, format_args!("{current}"));
  host.detail(format_args!("Calculator input updated"))
}

pub fn answer(
  host: &mut impl Output,
  current: Expression,
  result: Option<f64>,
  format: Format,
) -> Result<(), Never> {
  let number = match result {
    Some(value) => value,
    None => {
      let Ok(()) = readout(host, format_args!("{current} = Error"));
      return host.detail(format_args!("Calculator error displayed"));
    }
  };
  let Ok(()) = match format {
    Format::Decimal => readout(host, format_args!("{current} = {number}")),
    Format::Scientific => readout(host, format_args!("{current} = {number:e}")),
  };
  host.detail(format_args!("Calculator result displayed"))
}
