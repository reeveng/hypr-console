//! Two built-in views with distinct input buffers. Only the editor may
//! present a write review. Its response is delivered when it regains focus.
use super::{Availability, launcher, line};
use crate::display::{self, FirmwareDisplay};
use crate::userspace::scheduled::desktop::{ClientIo, Edit, Owner, StorageReplacement};
use console_application_native_launcher::{
  desktop::{Page, Paint, Presentation},
  output::{self, Output},
};
use console_core_state_machine::{Never, portable::Effect};
use console_operating_system_consoleos::files::document::{Phase, Revision};
use console_program_contract::services::desktop::controls::{DocumentAction, TextAction};
use console_program_runtime::configuration::Error;

mod desktop;
mod reading;
mod saving;
use crate::userspace::scheduled::desktop::draft::{DocumentReading, DocumentWriting, Submission};
use saving::{Input, Notice, Saving};

const WAITING: &str = "Editor awaiting reply. F1: Deliver | F8: Reopen storage";

#[derive(Default, Clone, Copy)]
enum Focus {
  #[default]
  Launcher,
  Editor,
  Reader,
}

pub(super) enum SaveTurn {
  Submit,
  Idle,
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
    action: TextAction,
    host: &mut impl ClientIo,
  ) -> Result<(), Error> {
    match action {
      TextAction::Delete => self.apply(owner, Edit::Backspace, host),
      TextAction::Insert(symbol) => {
        let byte = u8::try_from(symbol).map_err(|_| Error::InvalidData)?;
        self.apply(owner, Edit::Append(&[byte]), host)
      }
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

  #[doc = "Private input goes only to the framebuffer."]
  fn show(&self, label: &str) -> Result<(), Error> {
    let text = self.text()?;
    let Ok(()) = output::field(output::Field { label, text }).run(&mut FirmwareDisplay);
    Ok(())
  }
}

#[derive(Clone, Copy)]
enum Guide {
  Start,
  Input,
  Return,
}

impl From<Guide> for u8 {
  fn from(page: Guide) -> Self {
    match page {
      Guide::Start => 0,
      Guide::Input => 1,
      Guide::Return => 2,
    }
  }
}

impl TryFrom<u8> for Guide {
  type Error = Error;

  fn try_from(index: u8) -> Result<Self, Error> {
    match index {
      0 => Ok(Self::Start),
      1 => Ok(Self::Input),
      2 => Ok(Self::Return),
      _ => Err(Error::InvalidData),
    }
  }
}

pub(super) struct Workspace {
  focus: Focus,
  editor: Field,
  reader: Field,
  scroll: Guide,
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
      scroll: Guide::Start,
      base: 0,
      desktop: desktop::Desktop::default(),
      reading: reading::Reading::default(),
      saving: Saving::NEW,
    }
  }
}

impl Workspace {
  pub(super) fn page_view(&self) -> Result<Page, Never> {
    Ok(match self.focus {
      Focus::Launcher => Page::Home,
      Focus::Editor => match self.saving.phase() {
        Ok(Phase::Review(_)) => Page::WriteReview,
        Ok(Phase::Pending(_) | Phase::Editing) => Page::Editor,
      },
      Focus::Reader => return self.reading.page(),
    })
  }

  pub(super) fn pending(&self) -> Result<Option<()>, Never> {
    self.saving.pending()
  }

  pub(super) fn act(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<Route, Never> {
    match self.desktop(action, disk) {
      Ok(Some(())) => return Ok(Route::Handled),
      Err(fault) => {
        let Ok(()) = line(format_args!("Desktop: {fault}. Input retained."));
        return Ok(Route::Handled);
      }
      Ok(None) => {}
    }

    match self.focused_action(action, disk) {
      Ok(route) => Ok(route),
      Err(fault) => {
        let Ok(()) = line(format_args!("Workspace: {fault}. Input retained."));
        Ok(Route::Handled)
      }
    }
  }

  fn focused_action(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<Route, Error> {
    let result = match action {
      DocumentAction::Editor => self.enter(Focus::Editor, disk),
      DocumentAction::Reader => self.enter(Focus::Reader, disk),
      _ => return self.application_action(action, disk),
    };
    result.map(|()| Route::Handled)
  }

  fn application_action(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<Route, Error> {
    let result = match (self.focus, action) {
      (Focus::Launcher, _) => return Ok(Route::Launcher),
      (_, DocumentAction::Back) => self.enter(Focus::Launcher, disk),
      (Focus::Reader, _) => self.read_action(action, disk),
      (Focus::Editor, _) => self.edit_action(action, disk),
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
    let Ok(page) = self.page_view();
    let Ok(shown) = match focus {
      Focus::Launcher => {
        let Ok(()) = self.placed();
        let Ok(()) = launcher(Availability::Installed);
        return Ok(());
      }
      Focus::Editor | Focus::Reader => FirmwareDisplay.paint(Paint::Open(page)),
    };

    self.show_document(shown, page, disk)
  }

  fn show_document(
    &mut self,
    shown: Presentation,
    page: Page,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    match shown {
      Presentation::Discarded => {
        let Ok(()) = FirmwareDisplay::run(display::reset());
        let Ok(()) = FirmwareDisplay::run(display::headings());
      }
      Presentation::Presented => {}
    }

    let Ok(()) = self.placed();
    let Ok(()) = output::workspace(&mut FirmwareDisplay, page, shown);

    match self.focus {
      Focus::Reader => self.show_reader(disk),
      Focus::Editor => self.show_editor(disk),
      Focus::Launcher => Ok(()),
    }
  }

  fn show_reader(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    let text = disk.edit(Owner::Reader, Edit::Show)?;
    self.reader.0 = text;
    self.page()?;
    self.reader.show("Reader")
  }

  fn show_editor(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    match self.saving {
      Saving::Writing(..) => return self.editor.show("Editor"),
      Saving::Ready(_) | Saving::Approved(..) | Saving::Waiting(..) => {}
    }

    disk.finish_save()?;
    let text = disk.edit(Owner::Editor, Edit::Show)?;
    self.editor.0 = text;
    self.editor.show("Editor")
  }

  fn page(&self) -> Result<(), Error> {
    let (number, page) = match self.scroll {
      Guide::Start => (1, "Local guide - use Down to read more"),
      Guide::Input => (2, "Each field keeps its own input"),
      Guide::Return => (3, "F1 returns to the editor"),
    };
    let Ok(shown) = FirmwareDisplay.paint(Paint::Guide(page));
    let Ok(()) = output::notice(
      &mut FirmwareDisplay,
      shown,
      format_args!("Page {number} - {page}"),
    );
    Ok(())
  }

  fn read_action(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    let decision = self.read_route(action, disk)?;

    match decision {
      reading::Route::Consumed => Ok(()),
      reading::Route::Forward => self.reader_input(action, disk),
    }
  }

  fn read_route(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<reading::Route, Error> {
    let Ok(pending) = self.pending();

    match (pending, action) {
      (Some(()), DocumentAction::Restart) => {
        self.restart(disk).map(|()| reading::Route::Consumed)
      }
      (Some(()), _) => Ok(reading::Route::Forward),
      (None, _) => self.reading.act(action, disk),
    }
  }

  fn reader_input(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    match action {
      DocumentAction::Open => {
        let Ok(()) = line(format_args!("Reader access denied"));
        return Ok(());
      }
      DocumentAction::Next => {
        self.scroll = match self.scroll {
          Guide::Start => Guide::Input,
          Guide::Input | Guide::Return => Guide::Return,
        };
      }
      DocumentAction::Previous => {
        self.scroll = match self.scroll {
          Guide::Start | Guide::Input => Guide::Start,
          Guide::Return => Guide::Input,
        };
      }
      DocumentAction::Text(text) => {
        self.reader.edit(Owner::Reader, text, disk)?;
        return self.reader.show("Reader");
      }
      _ => return Ok(()),
    }

    self.page()
  }

  fn edit_action(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    let Ok(phase) = self.saving.phase();

    match (phase, action) {
      (Phase::Review(_), DocumentAction::Approve) => self.advance(Input::Approve, disk),
      (Phase::Review(_), DocumentAction::Deny) => self.advance(Input::Deny, disk),
      (Phase::Review(_) | Phase::Pending(_), _) => Ok(()),
      (Phase::Editing, _) => self.editor_input(action, disk),
    }
  }

  fn editor_input(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    match action {
      DocumentAction::Open => self.open(disk),
      DocumentAction::Save => {
        let number = self.base.checked_add(1).ok_or(Error::Full)?;
        self.advance(
          Input::Request(Revision {
            number,
            text: self.editor.0,
          }),
          disk,
        )
      }
      DocumentAction::Text(text) => {
        self.editor.edit(Owner::Editor, text, disk)?;
        self.editor.show("Editor")
      }
      _ => Ok(()),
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
    self
      .saving
      .restart(StorageReplacement::replace_service)
      .run(disk)?;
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
        let Ok(_) = FirmwareDisplay.paint(Paint::Actions(Page::Editor));
        let Ok(()) = line(format_args!("Write denied"));
      }
      Notice::Unchanged => {}
    }

    Ok(())
  }

  fn await_reply(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    self.show_focus(Focus::Reader, disk)?;
    let Ok(()) = FirmwareDisplay::run(display::print(format_args!("{WAITING}")));
    Ok(())
  }

  pub(super) fn save_turn(&self) -> Result<SaveTurn, Never> {
    Ok(match self.saving {
      Saving::Approved(..) => SaveTurn::Submit,
      Saving::Ready(_) | Saving::Writing(..) | Saving::Waiting(..) => SaveTurn::Idle,
    })
  }

  pub(super) fn completed(
    &mut self,
    result: Result<(), Error>,
    disk: &mut impl ClientIo,
    visibility: super::Visibility,
  ) -> Result<(), Never> {
    let attempt = match self.saving {
      Saving::Writing(_, attempt) => attempt,
      Saving::Ready(_) | Saving::Approved(..) | Saving::Waiting(..) => return Ok(()),
    };
    let reply = disk.acknowledge_write(attempt.edit.number).and(result);
    let Ok(()) = self.saving.complete(attempt, reply);
    let Ok(()) = crate::input::detail(format_args!("{WAITING}"));

    match (self.focus, visibility) {
      (Focus::Editor, super::Visibility::Visible) => self.resume_editor(disk),
      (Focus::Reader | Focus::Launcher, _) | (Focus::Editor, super::Visibility::Hidden) => Ok(()),
    }
  }

  fn resume_editor(&mut self, disk: &mut impl ClientIo) -> Result<(), Never> {
    let outcome = match disk.finish_save() {
      Ok(()) => self.advance(Input::Resume, disk),
      Err(fault) => Err(fault),
    };

    match outcome {
      Ok(()) => Ok(()),
      Err(fault) => line(format_args!("Workspace: {fault}. Input retained.")),
    }
  }

  pub(super) fn finish_turn(&mut self, disk: &mut impl ClientIo) -> Result<(), Never> {
    match self.saving.dispatch(Input::FinishTurn).run(disk) {
      Ok(_) => match self.saving {
        Saving::Writing(..) => Ok(()),
        Saving::Ready(_) | Saving::Approved(..) | Saving::Waiting(..) => {
          crate::input::detail(format_args!("{WAITING}"))
        }
      },
      Err(error) => line(format_args!("Workspace: {error}. Input retained.")),
    }
  }
}

fn prompt() -> Result<(), Error> {
  let Ok(_) = FirmwareDisplay.paint(Paint::Actions(Page::WriteReview));
  let Ok(()) = line(format_args!("Allow Editor to write draft once? Y or N"));
  Ok(())
}

impl Workspace {
  pub(super) fn type_on_screen(
    &mut self,
    text: TextAction,
    disk: &mut impl ClientIo,
  ) -> Result<(), Error> {
    let Ok(phase) = self.saving.phase();
    let Ok(page) = self.page_view();
    let (owner, field, label) = match (page, phase) {
      (Page::Editor, Phase::Editing) => (Owner::Editor, &mut self.editor, "Editor"),
      (Page::Reader, Phase::Editing) => (Owner::Reader, &mut self.reader, "Reader"),
      _ => return Err(Error::Unavailable),
    };
    field.edit(owner, text, disk)?;
    field.show(label)
  }
}
