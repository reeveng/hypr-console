//! Collect a single RTP frame. A gap discards everything up to the next
//! boundary and requests a key frame instead of decoding damaged data.

use super::Decode;
use crate::rtp::Packet;
use alloc::vec::Vec;
use console_core_never::Never;

#[derive(Default)]
pub struct Fragments {
  at: Option<u32>,
  next: Option<u16>,
  frame: Vec<u8>,
  damaged: Option<u32>,
}

pub enum Resulting {
  Waiting,
  Lost,
  Complete(Vec<u8>),
}

impl Fragments {
  pub fn append(&mut self, codec: Decode, packet: Packet<'_>) -> Result<Resulting, Never> {
    let missing = self.next.is_some_and(|next| next != packet.number);
    self.next = Some(packet.number.wrapping_add(1));

    let Ok(()) = self.append_at_packet(&packet);

    match self.damaged == self.at {
      true => return Ok(Resulting::Waiting),
      false => {}
    }

    // Reject oversize packets before expanding H.264 aggregation units.
    let bytes = match (missing, packet.body.len()) {
      (false, 1..=65535) => self.fragment(codec, packet.body),
      _ => Err(Malformed),
    };

    let valid =
      bytes.and_then(
        |part| match self.frame.len().saturating_add(part.len()) <= 4_194_304 {
          true => Ok(part),
          false => Err(Malformed),
        },
      );

    self.append_fragment(packet, valid)
  }

  fn fragment<'a>(&mut self, codec: Decode, payload: &'a [u8]) -> Result<&'a [u8], Malformed> {
    let part = match codec {
      Decode::Vp8 => vp8(payload, &self.frame)?,
      Decode::Vp9 => vp9(payload, &self.frame)?,
      Decode::H264 => return h264(payload, &mut self.frame),
    };

    match part {
      [] => Err(Malformed),
      _ => Ok(part),
    }
  }

  fn append_fragment(
    &mut self,
    packet: Packet<'_>,
    valid: Result<&[u8], Malformed>,
  ) -> Result<Resulting, Never> {
    match valid {
      Ok(part) => self.frame.extend_from_slice(part),
      Err(Malformed) => {
        self.damaged = self.at;
        self.frame.clear();
        return Ok(Resulting::Lost);
      }
    }

    self.append_packet_boundary(packet)
  }

  fn append_at_packet(&mut self, packet: &Packet<'_>) -> Result<(), Never> {
    match self.at != Some(packet.timestamp) {
      true => {
        self.at = Some(packet.timestamp);
        self.frame.clear();
      }
      false => {}
    }

    Ok(())
  }

  fn append_packet_boundary(&mut self, packet: Packet<'_>) -> Result<Resulting, Never> {
    match packet.boundary {
      None => Ok(Resulting::Waiting),
      Some(()) => {
        self.at = None;
        Ok(Resulting::Complete(core::mem::take(&mut self.frame)))
      }
    }
  }
}

struct Malformed;

fn picture_id(data: &[u8]) -> Result<&[u8], Malformed> {
  let (id, remaining) = data.split_first().ok_or(Malformed)?;

  match id & 128 {
    0 => Ok(remaining),
    _ => remaining.get(1..).ok_or(Malformed),
  }
}

fn vp8<'a>(data: &'a [u8], frame: &[u8]) -> Result<&'a [u8], Malformed> {
  let (first, rest) = data.split_first().ok_or(Malformed)?;

  // RFC 7741 §4.2. A partition start (S) only starts a frame when PID is zero.
  match (frame, first & 0x17) {
    ([], 0x10) | ([_, ..], _) => {}
    ([], _) => return Err(Malformed),
  }

  match first & 128 {
    0 => return Ok(rest),
    _ => {}
  }

  vp8_payload(rest)
}

fn vp8_payload(rest: &[u8]) -> Result<&[u8], Malformed> {
  let (flags, bytes) = rest.split_first().ok_or(Malformed)?;
  let after = match flags & 128 {
    0 => bytes,
    _ => picture_id(bytes)?,
  };
  let skip = u8::from(flags & 64 != 0).saturating_add(u8::from(flags & 48 != 0));
  let start = usize::from(skip);
  after.get(start..).ok_or(Malformed)
}

fn vp9<'a>(data: &'a [u8], frame: &[u8]) -> Result<&'a [u8], Malformed> {
  let (flags, bytes) = data.split_first().ok_or(Malformed)?;

  // RFC 9628 §4.2. The B bit marks the beginning of a frame.
  match (frame, flags & 0x08) {
    ([], 0) => return Err(Malformed),
    _ => {}
  }

  let layers = vp9_picture(*flags, bytes)?;
  let references = vp9_layers(*flags, layers)?;
  let payload = vp9_references(*flags, references)?;
  vp9_payload(*flags, payload)
}

fn vp9_picture(flags: u8, bytes: &[u8]) -> Result<&[u8], Malformed> {
  match flags & 128 {
    0 => Ok(bytes),
    _ => picture_id(bytes),
  }
}

fn vp9_layers(flags: u8, bytes: &[u8]) -> Result<&[u8], Malformed> {
  match (flags & 32, flags & 16) {
    (0, _) => Ok(bytes),
    (_, 0) => bytes.get(2..).ok_or(Malformed),
    _ => bytes.get(1..).ok_or(Malformed),
  }
}

fn vp9_references(flags: u8, payload: &[u8]) -> Result<&[u8], Malformed> {
  match flags & 80 == 80 {
    true => skip_references(payload),
    false => Ok(payload),
  }
}

fn skip_references(mut payload: &[u8]) -> Result<&[u8], Malformed> {
  for _reference in 0..3 {
    let (reference, remainder) = payload.split_first().ok_or(Malformed)?;
    payload = remainder;

    match reference & 1 {
      0 => break,
      _ => {}
    }
  }

  Ok(payload)
}

fn vp9_payload(flags: u8, payload: &[u8]) -> Result<&[u8], Malformed> {
  match flags & 2 {
    0 => Ok(payload),
    _ => scalability(payload),
  }
}

fn scalability(bytes: &[u8]) -> Result<&[u8], Malformed> {
  let (flags, layers) = bytes.split_first().ok_or(Malformed)?;
  let after = skip_resolutions(*flags, layers)?;

  match flags & 8 {
    0 => Ok(after),
    _ => scalability_layers(after),
  }
}

fn skip_resolutions(flags: u8, bytes: &[u8]) -> Result<&[u8], Malformed> {
  match flags & 16 {
    0 => Ok(bytes),
    _ => {
      let layers = flags.wrapping_shr(5).saturating_add(1);
      let size = usize::from(layers.saturating_mul(4));
      bytes.get(size..).ok_or(Malformed)
    }
  }
}

fn scalability_layers(after: &[u8]) -> Result<&[u8], Malformed> {
  let (count, mut rest) = after.split_first().ok_or(Malformed)?;

  for _group in 0..*count {
    let (header, list) = rest.split_first().ok_or(Malformed)?;
    let start = usize::from(header.wrapping_shr(2) & 3);
    let remaining = list.get(start..).ok_or(Malformed)?;
    rest = remaining;
  }

  Ok(rest)
}

const PREFIX: [u8; 4] = [0, 0, 0, 1];

fn h264<'a>(data: &'a [u8], output: &mut Vec<u8>) -> Result<&'a [u8], Malformed> {
  let (first, rest) = data.split_first().ok_or(Malformed)?;

  match first & 31 {
    1..=23 => {
      output.extend_from_slice(&PREFIX);
      Ok(data)
    }
    24 => h264_units(rest, output),
    28 => h264_fragment(*first, rest, output),
    _ => Err(Malformed),
  }
}

fn h264_units<'a>(mut list: &'a [u8], output: &mut Vec<u8>) -> Result<&'a [u8], Malformed> {
  for _piece in 0..1024 {
    match list {
      [a, b, bytes @ ..] => {
        let length = usize::from(u16::from_be_bytes([*a, *b]));
        let (unit, more) = bytes.split_at_checked(length).ok_or(Malformed)?;
        match (
          unit.is_empty(),
          output.len().saturating_add(4).saturating_add(length),
        ) {
          (false, 0..=4_194_304) => {}
          _ => return Err(Malformed),
        }
        output.extend_from_slice(&PREFIX);
        output.extend_from_slice(unit);
        list = more;
      }
      [] => return Ok(&[]),
      [_] => return Err(Malformed),
    }
  }

  list.is_empty().then_some(list).ok_or(Malformed)
}

fn h264_fragment<'a>(
  first: u8,
  rest: &'a [u8],
  output: &mut Vec<u8>,
) -> Result<&'a [u8], Malformed> {
  let (flags, body) = rest.split_first().ok_or(Malformed)?;

  match (flags & 128, output.is_empty()) {
    (0, true) => return Err(Malformed),
    (0, _) => {}
    (_, _) => {
      output.extend_from_slice(&PREFIX);
      output.push(first & 224 | flags & 31);
    }
  }

  Ok(body)
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn joining_mid_frame_discards_the_timestamp_then_recovers() {
    for (codec, middle, start, end) in [
      (Decode::Vp8, 0x00, 0x90, 0x11),
      (Decode::Vp8, 0x11, 0x90, 0x00),
      (Decode::Vp9, 0x04, 0x88, 0x04),
    ] {
      let mut frames = Fragments::default();
      let mut append = |number, timestamp, boundary, body: &[u8]| {
        let Ok(result) = frames.append(
          codec,
          Packet {
            number,
            timestamp,
            boundary,
            body,
          },
        );
        result
      };
      assert!(matches!(
        append(1, 1, Some(()), &[middle, 1]),
        Resulting::Lost
      ));
      assert!(matches!(
        append(2, 1, Some(()), &[end, 2]),
        Resulting::Waiting
      ));
      // Both extended descriptors below have one extra byte.
      assert!(matches!(
        append(3, 2, None, &[start, 0, 3]),
        Resulting::Waiting
      ));
      assert!(
        matches!(append(4, 2, Some(()), &[end, 4]), Resulting::Complete(frame) if frame == [3, 4])
      );
      assert!(matches!(
        append(5, 3, Some(()), &[middle, 5]),
        Resulting::Lost
      ));
    }
  }

  #[test]
  fn a_gap_discards_the_whole_frame_and_recovers_on_a_new_timestamp() {
    let mut frames = Fragments::default();
    let mut append = |number, timestamp, boundary| {
      let Ok(result) = frames.append(
        Decode::Vp8,
        Packet {
          number,
          timestamp,
          boundary,
          body: &[16, 42],
        },
      );
      result
    };
    assert!(matches!(append(1, 1, None), Resulting::Waiting));
    assert!(matches!(append(3, 1, None), Resulting::Lost));
    assert!(matches!(append(4, 1, Some(())), Resulting::Waiting));
    assert!(matches!(append(5,2,Some(())),Resulting::Complete(frame) if frame==[42]));
  }
}
