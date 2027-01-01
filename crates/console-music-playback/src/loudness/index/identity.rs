//! Fingerprint demuxed audio packets and the information needed to decode them.

use console_core_arithmetic::WithinLimitsAdd;
use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Stdio;

use console_core_bytes::hex::{self, Case};
use console_core_checksums::sha256::Sha256;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_operating_system_processes::pipe::TimedReadPipe;
use console_core_state_machine::portable::Effect;

use super::super::{LoudnessServices, Request, read_pipe};

const FIELDS: &str = concat!(
  "program_version=version:library_version=name,major,minor,micro:",
  "stream=codec_name,profile,codec_tag,sample_fmt,sample_rate,channels,channel_layout,",
  "bits_per_sample,bits_per_raw_sample,extradata_hash,time_base:",
  "stream_tags=:stream_disposition=:stream_side_data=side_data_type:",
  "packet=pts,dts,duration,size,data_hash:packet_tags=:",
  "packet_side_data=side_data_type,skip_samples,discard_padding",
);

#[derive(Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct AudioKey(String);

impl AudioKey {
  pub(super) fn for_path(path: &Path) -> Result<Self, Never> {
    let Ok(digest) = console_core_checksums::sha256::of(path.as_os_str().as_bytes());
    let Ok(hash) = hex::encode(&digest, Case::Lower);

    Ok(Self(hash))
  }

  pub(super) fn parse(text: &str) -> Result<Option<Self>, Never> {
    Ok(
      text
        .as_bytes()
        .as_array::<64>()
        .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
        .then(|| Self(text.to_ascii_lowercase())),
    )
  }

  pub(super) fn text(&self) -> Result<&str, Never> {
    Ok(&self.0)
  }
}

impl AsRef<Path> for AudioKey {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

pub(super) fn of(
  song: &Path,
  wanted: impl Fn() -> Request,
  services: &mut impl LoudnessServices,
) -> io::Result<Option<AudioKey>> {
  match wanted() {
    Request::Continue => {}
    Request::Cancel => return Err(io::Error::from(ErrorKind::Interrupted)),
  }

  let mut probe = start_probe(song, services)?;
  finish_probe(&mut probe, wanted, services)
}

fn start_probe(
  song: &Path,
  services: &mut impl LoudnessServices,
) -> io::Result<console_operating_system::program_lifetime::BoundToParent> {
  let Ok(mut asking) = Program::Ffprobe.command();
  asking
    .env("LC_ALL", "C")
    .args([
      "-v",
      "error",
      "-protocol_whitelist",
      "file",
      "-select_streams",
      "a:0",
      "-show_data_hash",
      "SHA256",
      "-show_entries",
      FIELDS,
      "-of",
      "compact",
      "-i",
    ])
    .arg(song)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

  services.start_child(&mut asking)
}

fn finish_probe(
  probe: &mut console_operating_system::program_lifetime::BoundToParent,
  wanted: impl Fn() -> Request,
  services: &mut impl LoudnessServices,
) -> io::Result<Option<AudioKey>> {
  let Ok(stdout) = probe.take_stdout();
  let stream = stdout.ok_or_else(|| io::Error::other("missing encoded audio report pipe"))?;
  let reader = TimedReadPipe::new(OwnedFd::from(stream)).run(services.pipes())?;
  let report = read_pipe(
    &reader,
    wanted,
    Report::default(),
    Report::take,
    services.pipes(),
  )?;
  let status = services.wait_for_child(probe)?;

  identified(status, report)
}

fn identified(status: std::process::ExitStatus, report: Report) -> io::Result<Option<AudioKey>> {
  match status.code() {
    Some(0) => {
      let Ok(key) = report.finish();
      Ok(key)
    }
    Some(_) | None => Err(io::Error::other("encoded audio inspection did not finish")),
  }
}

enum PacketHash {
  Missing,
  Present,
}

#[derive(Default)]
struct Report {
  digest: Sha256,
  line: Vec<u8>,
  packets: u64,
}

impl Report {
  fn take(&mut self, bytes: &[u8]) -> io::Result<()> {
    for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
      self.take_piece(piece)?;
    }

    Ok(())
  }

  fn take_piece(&mut self, piece: &[u8]) -> io::Result<()> {
    match self.line.len().within_limits_add(piece.len()) {
      0..=8192 => self.line.extend_from_slice(piece),
      8193.. => return Err(io::Error::from(ErrorKind::InvalidData)),
    }

    match piece.last() {
      Some(b'\n') => {
        self.parse_pending_line()?;
        self.line.clear();
        Ok(())
      }
      Some(_) | None => Ok(()),
    }
  }

  fn parse_pending_line(&mut self) -> io::Result<()> {
    let line = std::mem::take(&mut self.line);
    let parsed = match std::str::from_utf8(&line) {
      Ok(text) => self.parse_fields(text),
      Err(fault) => Err(io::Error::other(fault)),
    };
    self.line = line;
    parsed
  }

  fn parse_fields(&mut self, line: &str) -> io::Result<()> {
    let mut fields = line.trim_end().split('|');
    let section = match fields.next() {
      Some(section) => section,
      None => return Err(io::Error::from(ErrorKind::InvalidData)),
    };
    let Ok(()) = self.digest.update(section.as_bytes());
    let mut packet = PacketHash::Missing;

    for field in fields {
      let updated = self.take_field(field, packet)?;
      packet = updated;
    }

    self.count_packet(section, packet)?;

    let Ok(()) = self.digest.update(b"\n");
    Ok(())
  }

  fn take_field(&mut self, field: &str, seen: PacketHash) -> io::Result<PacketHash> {
    let (name, value) = field.split_once('=').ok_or(ErrorKind::InvalidData)?;

    let kind = name.rsplit(':').next().ok_or(ErrorKind::InvalidData)?;

    match kind {
      "side_data_type" => return self.take_side_data(value, seen),
      _other => {}
    }

    self.hash_field(field, seen, (kind, value))
  }

  fn hash_field(
    &mut self,
    field: &str,
    seen: PacketHash,
    (kind, value): (&str, &str),
  ) -> io::Result<PacketHash> {
    let Ok(()) = self.digest.update(b"|");
    let Ok(()) = self.digest.update(field.as_bytes());

    Ok(match (kind, value.starts_with("SHA256:")) {
      ("data_hash", true) => PacketHash::Present,
      ("data_hash", false) => PacketHash::Missing,
      (_, _) => seen,
    })
  }

  fn take_side_data(&mut self, value: &str, seen: PacketHash) -> io::Result<PacketHash> {
    match value {
      "Replay Gain" | "Strings Metadata" => Ok(seen),
      "Skip Samples" => {
        let Ok(()) = self.digest.update(b"|skip-samples");

        Ok(seen)
      }
      _ => Err(io::Error::from(ErrorKind::Unsupported)),
    }
  }

  fn count_packet(&mut self, section: &str, packet: PacketHash) -> io::Result<()> {
    match (section, packet) {
      ("packet", PacketHash::Present) => {
        self.packets = self.packets.within_limits_add(1);

        Ok(())
      }
      ("packet", PacketHash::Missing) => Err(io::Error::from(ErrorKind::InvalidData)),
      (_, _) => Ok(()),
    }
  }

  #[must_use]
  fn finish(self) -> Result<Option<AudioKey>, Never> {
    match (self.line.as_slice(), self.packets) {
      ([], 1..) => {}
      (_, 0) | ([_, ..], _) => return Ok(None),
    }

    let Ok(hash) = self.digest.finalize();
    let Ok(key) = hex::encode(&hash, Case::Lower);

    Ok(Some(AudioKey(key)))
  }
}
