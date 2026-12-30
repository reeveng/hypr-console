//! Two-part downloads remain private until the complete digest and archive
//! have been verified. A failed transfer discards the uncommitted prefix.
use super::{
  Never, Session, SessionFiles, line,
  shortcuts::{Edit, FileAction},
};
use crate::transfer::{Part, Progress};
use crate::virtio_network::{Link, Resource};
use crate::xhci::volume::{Command, Notice};
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::files::directory::{self, Update};
use console_program_contract::configuration::Error;

pub(super) type Failure = console_operating_system_consoleos::filesystem::folders::Failure<
  console_operating_system_consoleos::files::versioned::Error,
>;

const ORIGINAL: &str = "home/café.txt";
const RENAMED: &str = "home/été.txt";
const COPY: &str = "home/copy.txt";

impl Edit {
  fn update(self) -> Result<Update<'static>, Never> {
    Ok(match self {
      Self::Extract => Update::Extract,
      Self::Rename => Update::Move(ORIGINAL, RENAMED),
      Self::Copy => Update::Copy(RENAMED, COPY),
      Self::Move => Update::Move(COPY, "work/café.txt"),
      Self::Delete => Update::Delete(RENAMED),
    })
  }
}

impl<S: SessionFiles> Session<'_, S> {
  pub(super) fn folders(&mut self, action: FileAction) -> Result<(), Never> {
    match self.file_action(action) {
      Err(fault) => line(format_args!("Files: {fault:?}. V: Reopen")),
      Ok(()) => Ok(()),
    }
  }

  fn file_action(&mut self, action: FileAction) -> Result<(), Failure> {
    match action {
      FileAction::OpenVolume => self.volume(Command::Open),
      FileAction::CopyPart => self.volume(Command::Copy),
      FileAction::Download => self.download(),
      FileAction::List => self.list_files(),
      FileAction::Edit(edit) => {
        let Ok(change) = edit.update();
        directory::stage(change).run(&mut self.runtime.configuration)
      }
    }
  }

  fn list_files(&mut self) -> Result<(), Failure> {
    let files = directory::read().run(&mut self.runtime.configuration)?;
    let Ok(items) = files.entries();
    let Ok(()) = line(format_args!(
      "B: Download part | E: Extract | N: Rename | O: Copy | M: Move | J: Delete"
    ));

    for entry in items {
      let decoded_entry = entry?;
      let Ok(()) = line(format_args!(
        "File {} ({} bytes)",
        decoded_entry.name,
        decoded_entry.data.len()
      ));
    }

    let Ok(()) = line(format_args!("Directory ready"));
    Ok(())
  }

  fn volume(&mut self, command: Command) -> Result<(), Failure> {
    match self.removable.apply(command) {
      Ok(notice) => self.volume_notice(notice),
      Err(error) => {
        let Ok(()) = line(format_args!("USB volume unavailable: {error}"));
        Ok(())
      }
    }
  }

  fn volume_notice(&mut self, notice: Notice) -> Result<(), Failure> {
    let Ok(()) = match notice {
      Notice::Attached(id) => line(format_args!("USB volume {id} opened read-only")),
      Notice::AlreadyOpen => line(format_args!("USB volume already open")),
      Notice::Missing => line(format_args!("No open USB volume")),
      Notice::Interrupted => line(format_args!("Copy interrupted. USB volume retired")),
      Notice::Copy(progress) => {
        return self.publish_transfer(progress, "Copy pending. H: Continue");
      }
    };
    Ok(())
  }

  fn download(&mut self) -> Result<(), Failure> {
    let read = self.download.advance(|link: &mut Link, part| {
      let resource = match part {
        Part::First => Resource::First,
        Part::Last => Resource::Last,
      };
      link.part(resource)
    });

    match read.run(&mut self.link) {
      Ok(progress) => self.publish_transfer(progress, "Received first part. B: Continue"),
      Err(_interrupted) => {
        let Ok(()) = line(format_args!("Transfer interrupted. V: List | B: Restart"));
        Ok(())
      }
    }
  }

  fn publish_transfer(&mut self, progress: Progress, pending: &str) -> Result<(), Failure> {
    match progress {
      Progress::Pending => {
        let Ok(()) = line(format_args!("{pending}"));
        Ok(())
      }
      Progress::Complete(parts) => {
        let archive = parts
          .as_flattened()
          .try_into()
          .map_err(|_size| Error::InvalidData)?;
        directory::stage(Update::Download(archive)).run(&mut self.runtime.configuration)
      }
    }
  }
}
