//! Pin the selected catalogue identity. A restart consults that manager's
//! inventory before starting a transaction. Never replay a removal.
use std::io;

use console_device_external_programs::Installed;
use console_core_schema::Codec;
use console_operating_system::program_runtime::background_job::queue;
use console_package_manager::catalogue::{InstallationKey, LocalPackages};
use console_program_contract::background_job::Work;

use crate::{Package, packages};

pub fn schedule(package: &Package) -> io::Result<()> {
  let key = InstallationKey.encode(&package.source)?;
  queue::run_and_wait(&Work::Install {
    package: key,
    title: package.title.clone(),
  })
}

pub fn perform(key: &str) -> io::Result<()> {
  let entry = queue::worker(key)?;
  let (identity, title) = match entry.work {
    Work::Install { package, title } => (package, title),
    Work::Artwork { .. }
    | Work::File { .. }
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic)
    | Work::Download(console_program_contract::background_job::DownloadJob::Media { .. })
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel)
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine)
    | Work::Download(console_program_contract::background_job::DownloadJob::Browser { .. }) => {
      return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
  };
  perform_title(&identity, title)
}

fn perform_title(identity: &str, title: String) -> io::Result<()> {
  let source = InstallationKey.decode(identity)?;
  let profile = packages::LocalPlaces::run(packages::profile())?;
  let current = LocalPackages::run(source.installed(&profile))?;

  match current {
    Installed::Yes => Ok(()),
    Installed::No => {
      let package = Package {
        source,
        title,
        description: String::new(),
        version: String::new(),
      };
      packages::sources::install(&package, &profile)
    }
  }
}
