use console_core_geometry::{Rectangle, Size};
use console_core_joint_photographic_experts_group_files::JpegError;
use console_core_pixel_buffers::PackedPixels;
use console_core_webp_files::WebpError;

use crate::{DecodeError, DecodeMode, Format, Receiver, Spreads, decode};

#[doc = "Runs a codec's batch of independent tasks. Each task borrows the active decode."]
pub trait DecodeExecutor {
  #[doc = "Complete all tasks before returning success. If concurrent tasks fail, report"]
  #[doc = "the first error in batch order. Use `worker_failed` for an executor failure."]
  fn run<Job: Sync, Error: Send>(
    &self,
    tasks: &[Job],
    execute: impl Fn(&Job) -> Result<(), Error> + Sync,
    worker_failed: Error,
  ) -> Result<(), Error>;
}

pub struct Serial;

impl DecodeExecutor for Serial {
  fn run<Job: Sync, Error: Send>(
    &self,
    tasks: &[Job],
    execute: impl Fn(&Job) -> Result<(), Error> + Sync,
    _worker_failed: Error,
  ) -> Result<(), Error> {
    tasks.iter().try_for_each(execute)
  }
}

#[doc = "Decode using the supplied executor for batches offered by standalone codecs."]
pub fn decoded_with(
  format: Format,
  bytes: &[u8],
  mode: DecodeMode,
  executor: &impl DecodeExecutor,
) -> Result<PackedPixels, DecodeError> {
  let jpeg = |tasks: &[console_core_joint_photographic_experts_group_files::Task<'_>]| {
    executor.run(
      tasks,
      console_core_joint_photographic_experts_group_files::Task::done,
      JpegError::Corrupt,
    )
  };
  let webp = |tasks: &[console_core_webp_files::Task<'_>]| webp_batch(executor, tasks);
  decode(
    format,
    bytes,
    mode,
    Spreads {
      jpeg: Some(&jpeg),
      webp: Some(&webp),
    },
  )
}

#[doc = "Decode a WebP region into successive bands of packed RGBA rows."]
pub fn decoded_webp_bands(
  bytes: &[u8],
  executor: &impl DecodeExecutor,
  destination: (Rectangle<u32>, &mut dyn Receiver),
) -> Result<Size<u32>, DecodeError> {
  console_core_webp_files::decoded_in_bands(
    bytes,
    &|tasks| webp_batch(executor, tasks),
    destination,
  )
  .map_err(DecodeError::Webp)
}

fn webp_batch(
  executor: &impl DecodeExecutor,
  tasks: &[console_core_webp_files::Task<'_>],
) -> Result<(), WebpError> {
  executor.run(
    tasks,
    console_core_webp_files::Task::done,
    WebpError::Corrupt,
  )
}
