//! One isolated QEMU LAN exchange, using the fixed 60-byte wire format of
//! console-network-service's document echo. Resolve the pinned gateway before
//! releasing any document bytes. Neither the device nor DMA is mapped here.

#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

pub mod frame;
#[path = "network_wire.rs"]
pub mod wire;
#[cfg(not(test))]
pub mod x86_64;

type Frame = [u8; wire::FRAME_BYTES as usize];

const CLIENT: [u8; 4] = [10, 0, 2, 15];
const ROUTER: [u8; 4] = [10, 0, 2, 2];
const LOCAL: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
const GATEWAY: [u8; 6] = [0x52, 0x55, 10, 0, 2, 2];
const IDENTIFIER: [u8; 2] = 0x434f_u16.to_be_bytes();
const ARP: [u8; 2] = [8, 6];
const IPV4: [u8; 2] = [8, 0];
const ARP_ETHERNET_IPV4: [u8; 6] = [0, 1, 8, 0, 6, 4];

fn discover(frame: &mut Frame) {
  frame[..6].fill(0xff);
  frame[6..12].copy_from_slice(&LOCAL);
  frame[12..14].copy_from_slice(&ARP);
  frame[14..20].copy_from_slice(&ARP_ETHERNET_IPV4);
  frame[20..22].copy_from_slice(&[0, 1]);
  frame[22..28].copy_from_slice(&LOCAL);
  frame[28..32].copy_from_slice(&CLIENT);
  frame[32..38].fill(0);
  frame[38..42].copy_from_slice(&ROUTER);
  frame[42..].fill(0);
}

fn gateway(frame: &Frame, count: u64) -> Option<()> {
  match count {
    42..=wire::FRAME_BYTES => {}
    _ => return None,
  }
  (frame[..6] == LOCAL
    && frame[6..12] == GATEWAY
    && frame[12..14] == ARP
    && frame[14..20] == ARP_ETHERNET_IPV4
    && frame[20..22] == [0, 2]
    && frame[22..28] == GATEWAY
    && frame[28..32] == ROUTER
    && frame[32..38] == LOCAL
    && frame[38..42] == CLIENT)
    .then_some(())
}

// Both the 20-byte IPv4 header and the 26-byte ICMP message have even length.
fn checksum(bytes: &[u8]) -> u16 {
  let mut sum = 0_u16;
  for word in bytes.chunks_exact(2) {
    let (partial, carry) = sum.overflowing_add(u16::from_be_bytes([word[0], word[1]]));
    sum = partial.wrapping_add(u16::from(carry));
  }
  !sum
}

struct Question {
  number: [u8; 8],
  document: [u8; 8],
}

impl Question {
  fn write(&self, frame: &mut Frame) {
    frame[..6].copy_from_slice(&GATEWAY);
    frame[6..12].copy_from_slice(&LOCAL);
    frame[12..14].copy_from_slice(&IPV4);
    // IPv4, 20-byte header, 46-byte datagram, DF, TTL 64, ICMP.
    frame[14..26].copy_from_slice(&[0x45, 0, 0, 46, 0, 0, 0x40, 0, 64, 1, 0, 0]);
    frame[26..30].copy_from_slice(&CLIENT);
    frame[30..34].copy_from_slice(&ROUTER);
    let ip = checksum(&frame[14..34]);
    frame[24..26].copy_from_slice(&ip.to_be_bytes());

    frame[34..38].copy_from_slice(&[8, 0, 0, 0]);
    frame[38..40].copy_from_slice(&IDENTIFIER);
    frame[40..42].copy_from_slice(&self.number[6..]);
    frame[42..44].copy_from_slice(&IDENTIFIER);
    frame[44..52].copy_from_slice(&self.number);
    frame[52..60].copy_from_slice(&self.document);
    let control = checksum(&frame[34..]);
    frame[36..38].copy_from_slice(&control.to_be_bytes());
  }

  fn read(&self, frame: &Frame, count: u64) -> Option<u64> {
    let wire::FRAME_BYTES = count else {
      return None;
    };
    let echoed = *frame.last_chunk::<8>()?;
    let flags_and_offset = u16::from_be_bytes([frame[20], frame[21]]);
    (frame[..6] == LOCAL
      && frame[6..12] == GATEWAY
      && frame[12..14] == IPV4
      && frame[14] == 0x45
      && frame[16..18] == [0, 46]
      && flags_and_offset & !0x4000 == 0
      && frame[23] == 1
      && frame[26..30] == ROUTER
      && frame[30..34] == CLIENT
      && checksum(&frame[14..34]) == 0
      && frame[34..36] == [0, 0]
      && checksum(&frame[34..]) == 0
      && frame[38..40] == IDENTIFIER
      && frame[40..42] == self.number[6..]
      && frame[42..44] == IDENTIFIER
      && frame[44..52] == self.number
      && echoed == self.document)
      .then_some(u64::from_le_bytes(echoed))
  }
}

#[cfg(not(test))]
struct Endpoint(frame::Call);

#[cfg(not(test))]
impl Link for Endpoint {
  fn request(&self) -> u64 {
    self.0.argument
  }

  fn invoke(&mut self, action: u64, value: u64) -> u64 {
    x86_64::invoke(frame::Call {
      action,
      value,
      extra: 0,
      ..self.0
    })
    .action
  }

  fn frame(&mut self) -> &mut Frame {
    // SAFETY: the private stack page reserves its first 60 initialized bytes
    // for this frame. Its borrow ends before every trap into the supervisor.
    // SAFETY REVIEW: owner=network task | bounds=60 bytes at stack base | lifetime=between calls | synchronization=exclusive endpoint
    unsafe { &mut *core::ptr::with_exposed_provenance_mut(wire::FRAME as usize) }
  }
}

// The protocol receives one endpoint, with a fixed identity and a frame
// it may borrow only between transfers.
trait Link {
  fn request(&self) -> u64;
  fn invoke(&mut self, action: u64, value: u64) -> u64;
  fn frame(&mut self) -> &mut Frame;

  fn turn<T>(&mut self, accept: impl Fn(&Frame, u64) -> Option<T>) -> Option<T> {
    let 0 = self.invoke(wire::SEND, wire::FRAME_BYTES) else {
      return None;
    };
    for _ in 0..wire::RECEIVE_LIMIT {
      let count @ 1..=wire::FRAME_BYTES = self.invoke(wire::RECEIVE, 0) else {
        return None;
      };
      if let Some(answer) = accept(self.frame(), count) {
        return Some(answer);
      }
    }
    None
  }

  fn exchange(&mut self, document: u64) -> Option<u64> {
    let request = core::num::NonZeroU64::new(self.request())?;
    discover(self.frame());
    self.turn(gateway)?;
    let question = Question {
      number: request.get().to_be_bytes(),
      document: document.to_le_bytes(),
    };
    question.write(self.frame());
    self.turn(|frame, count| question.read(frame, count))
  }
}

#[cfg(not(test))]
fn serve(entry: frame::Entry) -> ! {
  let mut gate = Endpoint(entry.call);
  let (action, value) = match gate.exchange(entry.call.value) {
    Some(echoed) => (wire::CONFIRMED, echoed),
    None => (wire::FAILED, 0),
  };
  x86_64::finish(frame::Call {
    action,
    value,
    extra: 0,
    ..gate.0
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  const QUESTION: Question = Question {
    number: [1, 2, 3, 4, 5, 6, 7, 8],
    document: [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
  };

  #[test]
  fn discovery_releases_no_previous_bytes_and_pins_both_addresses() {
    let mut frame = [0xaa; 60];
    discover(&mut frame);
    assert_eq!(frame[..6], [0xff; 6]);
    assert_eq!(frame[20..22], [0, 1]);
    assert_eq!(frame[32..38], [0; 6]);
    assert_eq!(frame[42..], [0; 18]);
    assert_eq!(gateway(&frame, 60), None);
    frame[..6].copy_from_slice(&LOCAL);
    frame[6..12].copy_from_slice(&GATEWAY);
    frame[20..22].copy_from_slice(&[0, 2]);
    frame[22..28].copy_from_slice(&GATEWAY);
    frame[28..32].copy_from_slice(&ROUTER);
    frame[32..38].copy_from_slice(&LOCAL);
    frame[38..42].copy_from_slice(&CLIENT);
    assert_eq!(gateway(&frame, 42), Some(()));
    assert_eq!(gateway(&frame, 60), Some(()));
    assert_eq!(gateway(&frame, 41), None);
    assert_eq!(gateway(&frame, 61), None);
    for position in 0..42 {
      let mut wrong = frame;
      wrong[position] ^= 1;
      assert_eq!(gateway(&wrong, 60), None);
    }
  }

  #[test]
  fn only_an_intact_reply_echoing_the_full_request_and_document_confirms() {
    let mut frame = [0xaa; 60];
    QUESTION.write(&mut frame);
    assert_eq!(frame[24..26], [0x22, 0xbf]);
    assert_eq!(frame[36..38], [0x48, 0xf0]);
    assert_eq!(QUESTION.read(&frame, 60), None);
    frame[..6].copy_from_slice(&LOCAL);
    frame[6..12].copy_from_slice(&GATEWAY);
    frame[18..22].copy_from_slice(&[0, 17, 0, 0]);
    frame[24..26].copy_from_slice(&[0x62, 0xae]);
    frame[26..30].copy_from_slice(&ROUTER);
    frame[30..34].copy_from_slice(&CLIENT);
    frame[34..38].copy_from_slice(&[0, 0, 0x50, 0xf0]);
    assert_eq!(QUESTION.read(&frame, 60), Some(0x8877_6655_4433_2211));
    assert_eq!(QUESTION.read(&frame, 59), None);
    assert_eq!(QUESTION.read(&frame, 61), None);
    for position in 0..60 {
      let mut wrong = frame;
      wrong[position] ^= 1;
      assert_eq!(QUESTION.read(&wrong, 60), None);
    }

    let later = Question {
      number: [9, 2, 3, 4, 5, 6, 7, 8],
      ..QUESTION
    };
    assert_eq!(later.read(&frame, 60), None);
    let other = Question {
      document: [0; 8],
      ..QUESTION
    };
    assert_eq!(other.read(&frame, 60), None);

    frame[20] = 0x20;
    frame[24..26].copy_from_slice(&[0x42, 0xae]);
    assert_eq!(checksum(&frame[14..34]), 0);
    assert_eq!(QUESTION.read(&frame, 60), None);
  }

  struct UnrelatedTraffic {
    frame: Frame,
    sends: u32,
    receives: u32,
  }

  impl Link for UnrelatedTraffic {
    fn request(&self) -> u64 {
      1
    }

    fn invoke(&mut self, action: u64, value: u64) -> u64 {
      match (action, value) {
        (wire::SEND, 60) => {
          assert_eq!(self.frame[12..14], ARP);
          assert_eq!(self.frame[42..], [0; 18]);
          self.sends += 1;
          0
        }
        (wire::RECEIVE, 0) => {
          self.frame.fill(0);
          self.receives += 1;
          60
        }
        _ => unreachable!(),
      }
    }

    fn frame(&mut self) -> &mut Frame {
      &mut self.frame
    }
  }

  #[test]
  fn discovery_expires_without_sending_the_document_on_unrelated_traffic() {
    let mut link = UnrelatedTraffic {
      frame: [0; 60],
      sends: 0,
      receives: 0,
    };
    assert_eq!(link.exchange(u64::MAX), None);
    assert_eq!((link.sends, link.receives), (1, 16));
  }
}
