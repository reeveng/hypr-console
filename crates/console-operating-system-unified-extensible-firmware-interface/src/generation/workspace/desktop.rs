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

const TAB: u16 = 0x2b;
const INSERT: u16 = 0x49;
const HOME: u16 = 0x4a;
const PAGE_UP: u16 = 0x4b;
const DELETE: u16 = 0x4c;
const END: u16 = 0x4d;
const PAGE_DOWN: u16 = 0x4e;

use super::super::{Session, SessionFiles};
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
  pub(in crate::generation) fn clear_transfers(&mut self) -> Result<(), Never> {
    let Ok(()) = self.desktop.clipboard.clear();
    self.desktop.offer = None;
    self.desktop.overlay = Overlay::Clear;
    let Ok(_forgotten) = FirmwareDisplay::run(display::capture(Capture::Forget));
    Ok(())
  }

  pub(super) fn desktop(
    &mut self,
    code: u16,
    disk: &mut impl ClientIo,
  ) -> Result<Option<()>, Error> {
    let Ok(saving) = self.saving.phase();

    match (&self.desktop.overlay, self.focus, saving) {
      (Overlay::Preview, _, _) => self.preview_key(code, disk),
      (_, Focus::Launcher, _) | (_, Focus::Editor, Phase::Pending(_) | Phase::Review(_)) => {
        Ok(None)
      }
      (_, Focus::Reader, _) | (_, Focus::Editor, Phase::Editing) => self.desktop_key(code, disk),
    }
  }

  #[doc = "The preview captures every key. Escape redraws the owner before input can reach it again."]
  fn preview_key(&mut self, code: u16, disk: &mut impl ClientIo) -> Result<Option<()>, Error> {
    match code {
      super::ESCAPE => self.enter(self.focus, disk)?,
      _ => {}
    }

    Ok(Some(()))
  }

  fn desktop_key(&mut self, code: u16, disk: &mut impl ClientIo) -> Result<Option<()>, Error> {
    let result = match code {
      PAGE_UP => self.move_view(disk),
      PAGE_DOWN => self.change_desk(disk),
      TAB => self.dismiss(disk),
      _ => return self.transfer(code, disk),
    };
    result.map(Some)
  }

  fn transfer(&mut self, code: u16, disk: &mut impl ClientIo) -> Result<Option<()>, Error> {
    let result = match code {
      HOME => self.copy(),
      END => self.paste(disk),
      INSERT => self.capture(Capture::Save),
      DELETE => self.capture(Capture::Show),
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
    let layout = match Layout::new(desktop.editor, desktop.reader, self.workspace.scroll) {
      Ok(valid) => valid,
      Err(_invalid) => return line(format_args!("Invalid workspace layout")),
    };

    match self.configuration.save_layout(layout) {
      Ok(()) => line(format_args!("Workspace layout saved")),
      Err(_unconfirmed) => line(format_args!("Workspace layout unconfirmed")),
    }
  }

  pub(in crate::generation) fn restore_layout(&mut self) -> Result<(), Never> {
    let layout = match self.configuration.saved_layout() {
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
    let Ok(placement) = saved.placement();
    (
      workspace.desktop.editor,
      workspace.desktop.reader,
      workspace.scroll,
    ) = placement;

    match workspace.enter(Focus::Editor, &mut host) {
      Ok(()) => line(format_args!("Reopened workspace layout")),
      Err(_restore) => line(format_args!("Workspace could not reopen")),
    }
  }
}
