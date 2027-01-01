//! Persist only the stable job tag and its data. Resolve the program locally
//! from the same specification used to name the service and reopen a record.

use super::{
  BuiltInJob, Command, DownloadJob, Entry, FileOperation, INVALID, Intent, Key, LIMIT, MUSIC,
  Media, Never, Path, WORKER, Work, io,
};
use console_device_internal_programs::InternalProgram;

struct BuiltIn {
  tag: &'static str,
  service: &'static str,
  program: InternalProgram,
  argument: &'static str,
}

impl From<BuiltInJob> for BuiltIn {
  fn from(job: BuiltInJob) -> Self {
    match job {
      BuiltInJob::ConvertMusic => Self {
        tag: "music",
        service: MUSIC.0,
        program: InternalProgram::DownloadsFormat,
        argument: "--music-library",
      },
      BuiltInJob::AnalyzeMusic => Self {
        tag: "analyze",
        service: "music-library-analysis",
        program: InternalProgram::MusicIndex,
        argument: "--analyze",
      },
      BuiltInJob::DictationModel => Self {
        tag: "model",
        service: "dictation-model",
        program: InternalProgram::Dictate,
        argument: "--prepare-model",
      },
      BuiltInJob::DictationEngine => Self {
        tag: "engine",
        service: "dictation-engine",
        program: InternalProgram::Dictate,
        argument: "--prepare-engine",
      },
    }
  }
}

fn built_in(tag: &str) -> io::Result<Work> {
  [
    BuiltInJob::ConvertMusic,
    BuiltInJob::AnalyzeMusic,
    BuiltInJob::DictationModel,
    BuiltInJob::DictationEngine,
  ]
  .into_iter()
  .find(|job| BuiltIn::from(*job).tag == tag)
  .map(Work::BuiltIn)
  .ok_or_else(|| io::Error::from(INVALID))
}

pub(super) const STATES: [(Intent, &str); 5] = [
  (Intent::Ready, "ready"),
  (Intent::Retry, "retry"),
  (Intent::LastAttempt, "last"),
  (Intent::Failed, "failed"),
  (Intent::Paused, "paused"),
];

fn media_tag(media: Media) -> Result<&'static str, Never> {
  Ok(match media {
    Media::Audio => "audio",
    Media::Video => "video",
    Media::Book => "book",
  })
}

impl Entry {
  pub fn name(&self) -> Result<String, Never> {
    Ok(match self.work {
      Work::BuiltIn(job) => BuiltIn::from(job).service.to_owned(),
      Work::Download(DownloadJob::Media { .. }) => format!("download-{:032x}", self.key),
      Work::Artwork { .. }
      | Work::File { .. }
      | Work::Install { .. }
      | Work::Download(DownloadJob::Browser { .. }) => format!("work-{:032x}", self.key),
    })
  }

  pub fn command(&self) -> Result<Command, Never> {
    let token = format!("{:032x}", self.key);

    match &self.work {
      Work::BuiltIn(job) => {
        let spec = BuiltIn::from(*job);
        Command::internal(spec.program, &[spec.argument])
      }
      Work::Artwork { lookup, .. } => {
        Command::internal(InternalProgram::MusicIndex, &["--cover", lookup])
      }
      Work::Install { .. } => {
        Command::internal(InternalProgram::SoftwareStore, &[WORKER, &token])
      }
      Work::Download(download) => download_command(download, &token),
      Work::File { path, operation } => file_command(operation, path, self.key),
    }
  }

  pub(super) fn encode(&self) -> io::Result<String> {
    let (_, state) = STATES
      .iter()
      .find(|(intent, _)| *intent == self.intent)
      .ok_or(INVALID)?;
    let payload = self.payload()?;
    let record = format!("{state}\0{payload}");
    let size = u32::try_from(record.len()).map_err(|_| io::Error::from(INVALID))?;
    (size <= LIMIT).then_some(()).ok_or(INVALID)?;
    let checked = Self::decode(self.key, &record)?;
    (checked == *self)
      .then_some(record)
      .ok_or_else(|| io::Error::from(INVALID))
  }

  fn payload(&self) -> io::Result<String> {
    match &self.work {
      Work::BuiltIn(job) => Ok(BuiltIn::from(*job).tag.to_owned()),
      Work::Artwork { album, lookup } => Ok(format!("cover\0{album}\0{lookup}")),
      Work::Install { package, title } => Ok(format!("install\0{package}\0{title}")),
      Work::Download(download) => download_record(download),
      Work::File { path, operation } => file_record(operation, path, self.binding.as_deref()),
    }
  }

  pub(super) fn decode(key: Key, record: &str) -> io::Result<Self> {
    let (state, payload) = record.split_once('\0').ok_or(INVALID)?;
    let (intent, _) = STATES
      .into_iter()
      .find(|(_, tag)| *tag == state)
      .ok_or(INVALID)?;
    let fields: Vec<_> = payload.split('\0').collect();
    let (work, binding) = restore(&fields)?;
    Ok(Self {
      key,
      work,
      intent,
      binding,
    })
  }
}

fn download_command(download: &DownloadJob, token: &str) -> Result<Command, Never> {
  match download {
    DownloadJob::Browser { .. } => {
      Command::internal(InternalProgram::BrowserChromium, &[WORKER, token])
    }
    DownloadJob::Media { media, url, title } => {
      let Ok(kind) = media_tag(*media);
      Command::internal(
        InternalProgram::DownloadsGet,
        &[&format!("--{kind}"), url, title],
      )
    }
  }
}

fn file_command(operation: &FileOperation, path: &str, key: Key) -> Result<Command, Never> {
  match operation {
    FileOperation::ConvertFolder => {
      Command::internal(InternalProgram::DownloadsFormat, &[WORKER, path])
    }
    FileOperation::RenderWallpaper => {
      Command::internal(InternalProgram::WallpaperRender, &["--take", path])
    }
    FileOperation::Extract { folder } => {
      Command::internal(InternalProgram::FilesUnzip, &[WORKER, path, folder])
    }
    FileOperation::Copy { .. } | FileOperation::Move { .. } => {
      Command::internal(InternalProgram::Files, &[WORKER, &format!("{key:032x}")])
    }
  }
}

fn download_record(download: &DownloadJob) -> io::Result<String> {
  Ok(match download {
    DownloadJob::Browser {
      id,
      address,
      filename,
    } => format!("browser\0{id}\0{address}\0{filename}"),
    DownloadJob::Media { media, url, title } => {
      let Ok(kind) = media_tag(*media);
      format!("{kind}\0{url}\0{title}")
    }
  })
}

fn file_record(
  operation: &FileOperation,
  path: &str,
  binding: Option<&str>,
) -> io::Result<String> {
  let stamp = binding.ok_or(INVALID)?;
  let Ok((tag, other)) = file_fields(operation);
  Ok(format!("file\0{tag}\0{stamp}\0{path}\0{other}"))
}

fn file_fields(operation: &FileOperation) -> Result<(&'static str, &str), Never> {
  Ok(match operation {
    FileOperation::ConvertFolder => ("convert", ""),
    FileOperation::RenderWallpaper => ("wallpaper", ""),
    FileOperation::Extract { folder } => ("extract", folder.as_str()),
    FileOperation::Copy { into } => ("copy", into.as_str()),
    FileOperation::Move { into } => ("move", into.as_str()),
  })
}

fn restore(fields: &[&str]) -> io::Result<(Work, Option<String>)> {
  match fields {
    ["file", tag, stamp, path, other] => {
      let file = SavedFile { tag, path, other };
      let work = file.restore(stamp)?;
      Ok((work, Some((*stamp).to_owned())))
    }
    _ => restore_job(fields).map(|job| (job, None)),
  }
}

fn restore_job(fields: &[&str]) -> io::Result<Work> {
  match fields {
    [tag] => built_in(tag),
    ["cover", album, lookup] => Ok(Work::Artwork {
      album: (*album).to_owned(),
      lookup: (*lookup).to_owned(),
    }),
    ["install", package, title] => Ok(Work::Install {
      package: (*package).to_owned(),
      title: (*title).to_owned(),
    }),
    ["browser", id, address, filename] => Ok(Work::Download(DownloadJob::Browser {
      id: (*id).to_owned(),
      address: (*address).to_owned(),
      filename: (*filename).to_owned(),
    })),
    _ => restore_media(fields),
  }
}

fn restore_media(fields: &[&str]) -> io::Result<Work> {
  let [kind, url, title] = match fields {
    [kind, url, title] => [*kind, *url, *title],
    _ => return Err(io::Error::from(INVALID)),
  };
  let media = [Media::Audio, Media::Video, Media::Book]
    .into_iter()
    .find(|media| {
      let Ok(tag) = media_tag(*media);
      tag == kind
    })
    .ok_or(INVALID)?;
  url
    .as_bytes()
    .first()
    .is_some_and(|_| !url.starts_with('-'))
    .then_some(())
    .ok_or(INVALID)?;
  Ok(Work::Download(DownloadJob::Media {
    media,
    url: url.to_owned(),
    title: title.to_owned(),
  }))
}

struct SavedFile<'a> {
  tag: &'a str,
  path: &'a str,
  other: &'a str,
}

impl SavedFile<'_> {
  fn restore(&self, stamp: &str) -> io::Result<Work> {
    (matches!(
      (Path::new(self.path).is_absolute(), stamp.len()),
      (true, 1..)
    ))
    .then_some(())
    .ok_or(INVALID)?;
    let operation = self.operation()?;
    Ok(Work::File {
      path: self.path.to_owned(),
      operation,
    })
  }

  fn operation(&self) -> io::Result<FileOperation> {
    match (self.tag, self.other) {
      ("convert", "") => Ok(FileOperation::ConvertFolder),
      ("wallpaper", "") => Ok(FileOperation::RenderWallpaper),
      _ => self.destination(),
    }
  }

  fn destination(&self) -> io::Result<FileOperation> {
    let Self { tag, path, other } = *self;
    let target = Path::new(other);
    let source = Path::new(path);

    match (
      tag,
      target.is_absolute(),
      target.parent() == source.parent(),
    ) {
      ("extract", _, true) => Ok(FileOperation::Extract {
        folder: other.to_owned(),
      }),
      ("copy", true, _) => Ok(FileOperation::Copy {
        into: other.to_owned(),
      }),
      ("move", true, _) => Ok(FileOperation::Move {
        into: other.to_owned(),
      }),
      _ => Err(io::Error::from(INVALID)),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn saved_jobs_reopen_with_their_original_service_and_command() -> io::Result<()> {
    let Ok(key) = Key::from_bits(3);

    for (record, service, program, argument) in [
      (
        "ready\0music",
        "music-library-conversion",
        InternalProgram::DownloadsFormat,
        "--music-library",
      ),
      (
        "paused\0analyze",
        "music-library-analysis",
        InternalProgram::MusicIndex,
        "--analyze",
      ),
      (
        "failed\0model",
        "dictation-model",
        InternalProgram::Dictate,
        "--prepare-model",
      ),
      (
        "last\0engine",
        "dictation-engine",
        InternalProgram::Dictate,
        "--prepare-engine",
      ),
    ] {
      let entry = Entry::decode(key, record)?;
      let encoded = entry.encode()?;
      let Ok(name) = entry.name();
      let Ok(command) = entry.command();
      let Ok(expected) = Command::internal(program, &[argument]);
      assert_eq!(encoded, record);
      assert_eq!(name, service);
      assert_eq!(command, expected);
    }

    Ok(())
  }
}
