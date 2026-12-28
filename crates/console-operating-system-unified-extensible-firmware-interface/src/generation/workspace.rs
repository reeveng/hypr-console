//! Two built-in views with distinct input buffers. Only the editor may
//! present a write review. Its response is delivered when it regains focus.
use super::{Availability, BACKSPACE, BootReport, ESCAPE, Shift, character, launcher, line};
use crate::display::{self, FirmwareDisplay};
use crate::userspace::scheduled::desktop::{ClientIo, Edit, Owner};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_state_machine::{Never, portable::Effect};
use console_operating_system_consoleos::files::document::{Documents, Phase, Revision};
use console_program_runtime::configuration::Error;

mod desktop;
mod reading;
mod saving;
use saving::{Input, Notice, Saving};

const EDITOR: u16 = 0x3a;
const READER: u16 = 0x3b;
const OPEN: u16 = 0x3c;
const SAVE: u16 = 0x3d;
const RESTART: u16 = 0x41;
const YES: u16 = 0x1c;
const NO: u16 = 0x11;
const DOWN: u16 = 0x51;
const UP: u16 = 0x52;

#[derive(Default, Clone, Copy)]
enum Focus {
  #[default]
  Launcher,
  Editor,
  Reader,
}

pub(super) enum Route {
  Handled,
  Launcher,
}

#[derive(Clone, Copy)]
struct Field([u8; 64]);

impl Field {
  fn text(&self) -> Result<&str, Error> {
    let text = self
      .0
      .split(|byte| *byte == 0)
      .next()
      .ok_or(Error::InvalidData)?;
    core::str::from_utf8(text).map_err(|_encoding| Error::InvalidData)
  }

  fn edit(
    &mut self,
    owner: Owner,
    (code, report): (u16, BootReport),
    host: &mut impl ClientIo,
  ) -> Result<(), Error> {
    let input = match code {
      BACKSPACE => return self.apply(owner, Edit::Backspace, host),
      _ => Self::byte(code, report)?,
    };

    match input {
      Some(value) => self.apply(owner, Edit::Append(&[value]), host),
      None => Ok(()),
    }
  }

  fn apply(
    &mut self,
    owner: Owner,
    command: Edit<'_>,
    host: &mut impl ClientIo,
  ) -> Result<(), Error> {
    let updated = host.edit(owner, command)?;
    self.0 = updated;
    Ok(())
  }

  fn byte(code: u16, report: BootReport) -> Result<Option<u8>, Error> {
    let Ok(shift) = report.shifted();
    let Ok(input) = character(code, shift);
    let byte = match (code, shift, input) {
      (0x28, _, _) => b'\n',
      (0x2d, Shift::Clear, _) => b'-',
      (_, _, Some(ch)) => u8::try_from(ch).map_err(|_| Error::InvalidData)?,
      _ => return Ok(None),
    };
    Ok(Some(byte))
  }

  #[doc = "Private input goes only to the framebuffer."]
  fn show(&self, label: &str) -> Result<(), Error> {
    let text = self.text()?;
    let Ok(()) = FirmwareDisplay::run(display::print(format_args!("{label} [{text}]")));
    let Ok(()) = line(format_args!("{label} length {}", text.len()));
    Ok(())
  }
}

pub(super) struct Workspace {
  focus: Focus,
  editor: Field,
  reader: Field,
  scroll: u8,
  base: u64,
  desktop: desktop::Desktop,
  reading: reading::Reading,
  saving: Saving,
}

impl Default for Workspace {
  fn default() -> Self {
    Self {
      focus: Focus::Launcher,
      editor: Field([0; 64]),
      reader: Field([0; 64]),
      scroll: 0,
      base: 0,
      desktop: desktop::Desktop::default(),
      reading: reading::Reading::default(),
      saving: Saving::NEW,
    }
  }
}

impl Workspace {
  pub(super) fn pending(&self) -> Result<Option<()>, Never> {
    self.saving.pending()
  }

  pub(super) fn key(
    &mut self,
    code: u16,
    report: BootReport,
    disk: &mut impl ClientIo,
  ) -> Result<Route, Never> {
    match self.desktop(code, disk) {
      Ok(Some(())) => return Ok(Route::Handled),
      Err(fault) => {
        let Ok(()) = line(format_args!("Desktop: {fault}. Input retained."));
        return Ok(Route::Handled);
      }
      Ok(None) => {}
    }

    match self.focused_key(code, report, disk) {
      Ok(route) => Ok(route),
      Err(fault) => {
        let Ok(()) = line(format_args!("Workspace: {fault}. Input retained."));
        Ok(Route::Handled)
      }
    }
  }

  fn focused_key(
    &mut self,
    code: u16,
    report: BootReport,
    disk: &mut impl ClientIo,
  ) -> Result<Route, Error> {
    let result = match code {
      EDITOR => self.enter(Focus::Editor, disk),
      READER => self.enter(Focus::Reader, disk),
      _ => return self.application_key(code, report, disk),
    };
    result.map(|()| Route::Handled)
  }

  fn application_key(
    &mut self,
    code: u16,
    report: BootReport,
    disk: &mut impl ClientIo,
  ) -> Result<Route, Error> {
    let result = match (self.focus, code) {
      (Focus::Launcher, _) => return Ok(Route::Launcher),
      (_, ESCAPE) => self.enter(Focus::Launcher, disk),
      (Focus::Reader, _) => self.read_key(code, report, disk),
      (Focus::Editor, _) => self.edit_key(code, report, disk),
    };
    result.map(|()| Route::Handled)
  }

  pub(super) fn restore(&mut self, disk: &mut impl ClientIo) -> Result<(), Never> {
    match self.enter(self.focus, disk) {
      Ok(()) => Ok(()),
      Err(error) => line(format_args!("Workspace could not restore focus: {error}")),
    }
  }

  fn enter(&mut self, focus: Focus, disk: &mut impl ClientIo) -> Result<(), Error> {
    self.show_focus(focus, disk)?;

    match focus {
      Focus::Editor => self.advance(Input::Resume, disk),
      Focus::Reader | Focus::Launcher => Ok(()),
    }
  }

  fn show_focus(&mut self, focus: Focus, disk: &mut impl ClientIo) -> Result<(), Error> {
    self.reading.dismiss()?;
    self.focus = focus;
    let Ok(()) = FirmwareDisplay::run(display::reset());

    let Ok(()) = FirmwareDisplay::run(display::headings());
    let Ok(()) = self.placed();

    match focus {
      Focus::Launcher => {
        let Ok(()) = launcher(Availability::Installed);
        Ok(())
      }
      Focus::Reader => self.show_reader(disk),
      Focus::Editor => self.show_editor(disk),
    }
  }

  fn show_reader(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    let Ok(()) = line(format_args!(
      "Reader. F1: Editor | Arrows: Scroll | F3: Open | Esc: Launcher"
    ));
    let text = disk.edit(Owner::Reader, Edit::Show)?;
    self.reader.0 = text;
    self.page()?;
    self.reader.show("Reader")
  }

  fn show_editor(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    let Ok(()) = line(format_args!(
      "Editor. F2: Reader | F3: Request read | F4: Save and switch | Esc: Launcher"
    ));
    disk.finish_save()?;
    let text = disk.edit(Owner::Editor, Edit::Show)?;
    self.editor.0 = text;
    self.editor.show("Editor")
  }

  fn page(&self) -> Result<(), Error> {
    let page = match self.scroll {
      0 => "Local guide - use Down to read more",
      1 => "Each field keeps its own input",
      _ => "F1 returns to the editor",
    };
    let Ok(()) = line(format_args!(
      "Page {} - {page}",
      self.scroll.within_limits_add(1)
    ));
    Ok(())
  }

  fn read_key(
    &mut self,
    code: u16,
    report: BootReport,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    let decision = self.read_route(code, disk)?;

    match decision {
      reading::Route::Consumed => Ok(()),
      reading::Route::Forward => self.reader_input(code, report, disk),
    }
  }

  fn read_route(&mut self, code: u16, disk: &mut impl ClientIo) -> Result<reading::Route, Error> {
    let Ok(pending) = self.pending();

    match (pending, code) {
      (Some(()), RESTART) => self.restart(disk).map(|()| reading::Route::Consumed),
      (Some(()), _) => Ok(reading::Route::Forward),
      (None, _) => self.reading.key(code, disk),
    }
  }

  fn reader_input(
    &mut self,
    code: u16,
    report: BootReport,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    match code {
      OPEN => {
        let Ok(()) = line(format_args!("Reader access denied"));
        return Ok(());
      }
      DOWN => self.scroll = self.scroll.within_limits_add(1).min(2),
      UP => self.scroll = self.scroll.within_limits_subtract(1),
      _ => {
        self.reader.edit(Owner::Reader, (code, report), disk)?;
        return self.reader.show("Reader");
      }
    }

    self.page()
  }

  fn edit_key(
    &mut self,
    code: u16,
    report: BootReport,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    let Ok(phase) = self.saving.phase();

    match (phase, code) {
      (Phase::Review(_), YES) => self.advance(Input::Approve, disk),
      (Phase::Review(_), NO) => self.advance(Input::Deny, disk),
      (Phase::Review(_) | Phase::Pending(_), _) => Ok(()),
      (Phase::Editing, _) => self.editor_input(code, report, disk),
    }
  }

  fn editor_input(
    &mut self,
    code: u16,
    report: BootReport,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    match code {
      OPEN => self.open(disk),
      SAVE => {
        let number = self.base.checked_add(1).ok_or(Error::Full)?;
        self.advance(
          Input::Request(Revision {
            number,
            text: self.editor.0,
          }),
          disk,
        )
      }
      _ => {
        self.editor.edit(Owner::Editor, (code, report), disk)?;
        self.editor.show("Editor")
      }
    }
  }

  fn open(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    const EMPTY: [u8; 64] = [0; 64];

    match self.editor.0 {
      EMPTY => self.reopen(disk),
      _ => {
        let Ok(()) = line(format_args!("Clear the editor before reopening"));
        Ok(())
      }
    }
  }

  fn reopen(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    let stored = disk.reopen()?;

    match stored {
      Some(saved) => self.display_saved(saved, disk),
      None => {
        let Ok(()) = line(format_args!("No saved draft"));
        Ok(())
      }
    }
  }

  fn display_saved(&mut self, saved: Revision, disk: &mut impl ClientIo) -> Result<(), Error> {
    let text = saved.contents()?;
    let updated = disk.edit(Owner::Editor, Edit::Append(text.as_bytes()))?;
    self.base = saved.number;
    self.editor.0 = updated;
    self.editor.show("Editor")?;
    let Ok(()) = line(format_args!("Opened revision {}", saved.number));
    Ok(())
  }

  fn restart(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    self.saving.restart(ClientIo::replace_service).run(disk)?;
    let Ok(()) = line(format_args!(
      "Reopened storage. Late reply ignored. F1 to review retry"
    ));
    Ok(())
  }

  fn advance(&mut self, input: Input, disk: &mut impl ClientIo) -> Result<(), Error> {
    let notice = self.saving.dispatch(input).run(disk)?;

    self.present_notice(notice, disk)
  }

  fn present_notice(&mut self, notice: Notice, disk: &mut impl ClientIo) -> Result<(), Error> {
    match notice {
      Notice::Prompt => return prompt(),
      Notice::Switch => return self.await_reply(disk),
      Notice::Confirm(edit, receipt) => {
        self.base = edit.number;
        let Ok(()) = line(format_args!("Saved revision {} ({receipt:?})", edit.number));
      }
      Notice::Denied => {
        let Ok(()) = line(format_args!("Write denied"));
      }
      Notice::Unchanged => {}
    }

    Ok(())
  }

  fn await_reply(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    self.show_focus(Focus::Reader, disk)?;
    let Ok(()) = line(format_args!(
      "Editor awaiting reply. F1: Deliver | F8: Reopen storage"
    ));
    Ok(())
  }
}

fn prompt() -> Result<(), Error> {
  let Ok(()) = line(format_args!("Allow Editor to write draft once? Y or N"));
  Ok(())
}

impl Workspace {
  pub(super) fn type_on_screen(
    &mut self,
    code: u16,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    let Ok(phase) = self.saving.phase();
    let (owner, field, label) = match (self.focus, phase) {
      (Focus::Editor, Phase::Editing) => (Owner::Editor, &mut self.editor, "Editor"),
      (Focus::Reader, Phase::Editing) => (Owner::Reader, &mut self.reader, "Reader"),
      _ => return Err(Error::Unavailable),
    };
    field.edit(owner, (code, BootReport::EMPTY), disk)?;
    field.show(label)
  }
}
