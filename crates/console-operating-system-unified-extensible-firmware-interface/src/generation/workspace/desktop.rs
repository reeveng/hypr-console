//! Only the focused field can issue a copy or paste. Placement follows the
//! view so changing desks never transfers the underlying edit buffer.
use super::{ClientIo, Edit, Error, Field, Focus, Never, Owner, Phase, Workspace, line};
use crate::display::{self, FirmwareDisplay};
use crate::serial::{self, PrimarySerialPort};
use console_operating_system_consoleos::{
  display::{Capture, Presentation},
  input::clipboard::{Local, Offer},
  notifications::Output,
};
use console_program_contract::services::{Notifications, desktop::Clipboard};

use super::super::{Session, SessionFiles};
use super::DocumentAction;
use console_operating_system_consoleos::login::layout::{Desk, Layout, Restore, Views};

#[derive(Default)]
pub(super) struct Desktop {
  views: Views,
  editor: Desk,
  reader: Desk,
  clipboard: Local<Field>,
  offer: Option<Offer>,
  overlay: Overlay,
}

#[derive(Default)]
enum Overlay {
  #[default]
  Clear,
  Copied,
  Preview,
}

impl Workspace {
  pub(in crate::generation) fn windows(
    &self,
  ) -> Result<console_operating_system_consoleos::login::desktop::Windows, Never> {
    Ok(
      console_operating_system_consoleos::login::desktop::Windows {
        editor: self.desktop.editor,
        reader: self.desktop.reader,
      },
    )
  }

  pub(in crate::generation) fn clear_transfers(&mut self) -> Result<(), Never> {
    let Ok(()) = self.desktop.clipboard.clear();
    self.desktop.offer = None;
    self.desktop.overlay = Overlay::Clear;
    let Ok(_forgotten) = FirmwareDisplay::run(display::capture(Capture::Forget));
    Ok(())
  }

  pub(super) fn desktop(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<Option<()>, Error> {
    let Ok(saving) = self.saving.phase();

    match (&self.desktop.overlay, self.focus, saving) {
      (Overlay::Preview, _, _) => self.preview_action(action, disk),
      (_, Focus::Launcher, _) | (_, Focus::Editor, Phase::Pending(_) | Phase::Review(_)) => {
        Ok(None)
      }
      (_, Focus::Reader, _) | (_, Focus::Editor, Phase::Editing) => {
        self.desktop_action(action, disk)
      }
    }
  }

  #[doc = "The preview captures every key. Escape redraws the owner before input can reach it again."]
  fn preview_action(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<Option<()>, Error> {
    match action {
      DocumentAction::Back => self.enter(self.focus, disk)?,
      _ => {}
    }

    Ok(Some(()))
  }

  fn desktop_action(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<Option<()>, Error> {
    let result = match action {
      DocumentAction::Move => self.move_view(disk),
      DocumentAction::ChangeDesk => self.change_desk(disk),
      DocumentAction::Dismiss => self.dismiss(disk),
      _ => return self.transfer(action, disk),
    };
    result.map(Some)
  }

  fn transfer(
    &mut self,
    action: DocumentAction,
    disk: &mut impl ClientIo,
  ) -> Result<Option<()>, Error> {
    let result = match action {
      DocumentAction::Copy => self.copy(),
      DocumentAction::Paste => self.paste(disk),
      DocumentAction::Capture => self.capture(Capture::Save),
      DocumentAction::Preview => self.capture(Capture::Show),
      _ => return Ok(None),
    };
    result.map(Some)
  }

  pub(super) fn placed(&mut self) -> Result<(), Never> {
    self.desktop.overlay = Overlay::Clear;
    let desk = match self.focus {
      Focus::Launcher => return Ok(()),
      Focus::Editor => self.desktop.editor,
      Focus::Reader => self.desktop.reader,
    };
    self.desktop.views = Views::Live;
    line(format_args!("Workspace {desk:?}"))
  }

  fn move_view(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    let desk = match self.focus {
      Focus::Editor => &mut self.desktop.editor,
      Focus::Reader => &mut self.desktop.reader,
      Focus::Launcher => return Err(Error::Unavailable),
    };
    let Ok(next) = desk.other();
    *desk = next;
    self.enter(self.focus, disk)
  }

  fn change_desk(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    use Desk::{First, Second};

    match (self.desktop.editor, self.desktop.reader, self.focus) {
      (First, First, _) | (Second, Second, _) => {
        let Ok(()) = line(format_args!("Other workspace is empty"));
        Ok(())
      }
      (_, _, Focus::Editor) => self.enter(Focus::Reader, disk),
      (_, _, Focus::Reader) => self.enter(Focus::Editor, disk),
      (_, _, Focus::Launcher) => Err(Error::Unavailable),
    }
  }

  fn copy(&mut self) -> Result<(), Error> {
    let field = match self.focus {
      Focus::Editor => self.editor,
      Focus::Reader => self.reader,
      Focus::Launcher => return Err(Error::Unavailable),
    };
    let offer = self
      .desktop
      .clipboard
      .offer(field)
      .map_err(|_| Error::Full)?;
    self.desktop.offer = Some(offer);
    let mut output = Output(|_: &()| line(format_args!("Copied text. Tab dismisses")));
    let Ok(()) = output.notify(&());
    self.desktop.overlay = Overlay::Copied;
    Ok(())
  }

  fn dismiss(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    match self.desktop.overlay {
      Overlay::Clear | Overlay::Preview => Ok(()),
      Overlay::Copied => {
        self.desktop.overlay = Overlay::Clear;
        self.enter(self.focus, disk)?;
        let Ok(()) = line(format_args!("Notification dismissed"));
        Ok(())
      }
    }
  }

  fn paste(&mut self, disk: &mut impl ClientIo) -> Result<(), Error> {
    let offer = match self.desktop.offer {
      Some(available) => available,
      None => {
        let Ok(()) = line(format_args!("Clipboard empty"));
        return Ok(());
      }
    };

    let text = self
      .desktop
      .clipboard
      .paste(offer, ())
      .map_err(|_expired| Error::Unavailable)?;
    self.insert_text(disk, text)
  }

  fn insert_text(&mut self, disk: &mut impl ClientIo, text: Field) -> Result<(), Error> {
    let (field, label, owner) = match self.focus {
      Focus::Editor => (&mut self.editor, "Editor", Owner::Editor),
      Focus::Reader => (&mut self.reader, "Reader", Owner::Reader),
      Focus::Launcher => return Err(Error::Unavailable),
    };
    let value = text.text()?;
    let updated = disk.edit(owner, Edit::Append(value.as_bytes()))?;
    field.0 = updated;
    field.show(label)
  }

  fn capture(&mut self, action: Capture) -> Result<(), Error> {
    let Ok(result) = FirmwareDisplay::run(display::capture(action));
    let Ok(()) = match (result, action) {
      (Presentation::Skipped, _) => line(format_args!("No screenshot available")),
      (_, Capture::Save) => line(format_args!("Screenshot saved. Delete previews")),
      (_, Capture::Show) => {
        self.desktop.overlay = Overlay::Preview;
        PrimarySerialPort::run(serial::print("console-kernel: Screenshot displayed"))
      }
      (_, Capture::Forget) => return Err(Error::InvalidData),
    };
    Ok(())
  }
}

impl<S: SessionFiles> Session<'_, S> {
  pub(in crate::generation) fn save_layout(&mut self) -> Result<(), Never> {
    let desktop = &self.workspace.desktop;
    let scroll = u8::from(self.workspace.scroll);
    let layout = match Layout::new(desktop.editor, desktop.reader, scroll) {
      Ok(valid) => valid,
      Err(_invalid) => return line(format_args!("Invalid workspace layout")),
    };

    match self.runtime.configuration.stage_layout(layout) {
      Ok(()) => Ok(()),
      Err(_unconfirmed) => line(format_args!("Workspace layout unconfirmed")),
    }
  }

  pub(in crate::generation) fn restore_layout(&mut self) -> Result<(), Never> {
    let layout = match self.runtime.configuration.saved_layout() {
      Ok(saved) => saved,
      Err(_unreadable) => return line(format_args!("Workspace layout unavailable")),
    };
    let Ok(action) = self.workspace.desktop.views.decide(layout);

    match action {
      Restore::KeepLive => line(format_args!("Workspace already live")),
      Restore::NoLayout => line(format_args!("No saved layout")),
      Restore::Open(saved) => self.reopen(saved),
    }
  }

  fn reopen(&mut self, saved: Layout) -> Result<(), Never> {
    let Ok((workspace, mut host)) = self.workspace_host();
    let Ok((editor, reader, scroll)) = saved.placement();
    let page = match super::Guide::try_from(scroll) {
      Ok(valid) => valid,
      Err(_invalid_scroll) => return line(format_args!("Invalid workspace layout")),
    };
    (
      workspace.desktop.editor,
      workspace.desktop.reader,
      workspace.scroll,
    ) = (editor, reader, page);

    match workspace.enter(Focus::Editor, &mut host) {
      Ok(()) => line(format_args!("Reopened workspace layout")),
      Err(_restore) => line(format_args!("Workspace could not reopen")),
    }
  }
}
