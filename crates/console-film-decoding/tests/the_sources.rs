use console_core_byte_sources::{ByteSource, SourceError, SourceErrorKind};

struct Unmeasured;

impl ByteSource for Unmeasured {
  fn len(&self) -> Result<u64, SourceError> {
    Err(SourceError::from(SourceErrorKind::PermissionDenied))
  }

  fn read_at(&self, _offset: u64, _into: &mut [u8]) -> Result<(), SourceError> {
    Err(SourceError::from(SourceErrorKind::UnexpectedEof))
  }
}

#[test]
fn a_source_that_cannot_be_measured_is_an_io_fault_in_both_containers() {
  let mp4 = console_core_video_decoding_base_media_container::open(Unmeasured);
  let mkv = console_core_video_decoding_matroska_container::open(Unmeasured);

  assert!(
    matches!(mp4, Err(console_core_video_decoding_base_media_container::Error::Io(fault)) if fault.kind() == console_core_byte_sources::SourceErrorKind::PermissionDenied)
  );
  assert!(
    matches!(mkv, Err(console_core_video_decoding_matroska_container::Error::Io(fault)) if fault.kind() == console_core_byte_sources::SourceErrorKind::PermissionDenied)
  );
}
