//! The optional COM1 diagnostic port at 0x3F8.
//! Trusted prompts drain the 16550’s 16-byte FIFO. Ring 3 cannot access COM1.
//! Missing, damaged or timed-out input denies access.
//!
//! The firmware's console is a protocol in boot services, and it goes when
//! they do, so the kernel says its lines through the port itself: eight bits,
//! no parity, one stop bit at 115200 baud, the FIFO on and interrupts off.
//! Nothing here allocates, which is what lets a line be said while the
//! allocator is being changed underneath it, and what lets a fault say its
//! line: `write!` into the port formats a number a byte at a time, where
//! `format!` would ask the heap the fault may have interrupted.

use console_core_computer_concepts::Equality;
use core::fmt;

use console_core_never::Never;
use console_core_state_machine::portable::Effect;

const DATA: u16 = 0x3f8;

const INTERRUPT_ENABLE: u16 = 0x3f9;

const FIFO_CONTROL: u16 = 0x3fa;

const LINE_CONTROL: u16 = 0x3fb;

const MODEM_CONTROL: u16 = 0x3fc;

const LINE_STATUS: u16 = 0x3fd;

const DIVISOR_LATCH: u8 = 0x80;

const EIGHT_BITS_NO_PARITY_ONE_STOP: u8 = 0x03;

const DIVISOR_115200: u8 = 1;

const FIFO_ON_AND_CLEARED: u8 = 0xc7;

const READY_TO_SEND: u8 = 0x03;

const TRANSMITTER_EMPTY: u8 = 0x20;

const UNCONNECTED: u8 = 0xff;

const TRANSMIT_POLLS: u32 = 1024;

const NOTHING: u8 = 0;

pub struct Serial;

pub enum Register {
  Data,
  InterruptEnable,
  FifoControl,
  LineControl,
  ModemControl,
}

pub trait Ports {
  fn status(&mut self) -> Result<u8, Never>;

  fn write(&mut self, register: Register, value: u8) -> Result<(), Never>;
}

pub struct PrimarySerialPort;

impl PrimarySerialPort {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl Ports for PrimarySerialPort {
  fn status(&mut self) -> Result<u8, Never> {
    read_status()
  }

  fn write(&mut self, register: Register, value: u8) -> Result<(), Never> {
    let port = match register {
      Register::Data => DATA,
      Register::InterruptEnable => INTERRUPT_ENABLE,
      Register::FifoControl => FIFO_CONTROL,
      Register::LineControl => LINE_CONTROL,
      Register::ModemControl => MODEM_CONTROL,
    };

    write_register(port, value)
  }
}

#[must_use = "provide the serial port to perform this operation"]
pub fn open<SerialPorts: Ports>() -> impl Effect<Serial, Never, SerialPorts> {
  |ports: &mut SerialPorts| {
    let Ok(status) = ports.status();

    match Equality::from(status == UNCONNECTED) {
      Equality::Equal => return Ok(Serial),
      Equality::Unequal => {}
    }

    let Ok(()) = ports.write(Register::InterruptEnable, NOTHING);
    let Ok(()) = ports.write(Register::LineControl, DIVISOR_LATCH);
    let Ok(()) = ports.write(Register::Data, DIVISOR_115200);
    let Ok(()) = ports.write(Register::InterruptEnable, NOTHING);
    let Ok(()) = ports.write(Register::LineControl, EIGHT_BITS_NO_PARITY_ONE_STOP);
    let Ok(()) = ports.write(Register::FifoControl, FIFO_ON_AND_CLEARED);
    let Ok(()) = ports.write(Register::ModemControl, READY_TO_SEND);

    Ok(Serial)
  }
}

#[must_use = "provide the serial port to perform this operation"]
pub fn print<SerialPorts: Ports>(line: &str) -> impl Effect<(), Never, SerialPorts> {
  move |ports: &mut SerialPorts| transmit(line.bytes().chain(*b"\r\n"), ports)
}

impl fmt::Write for Serial {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    let Ok(()) = transmit(text.bytes(), &mut PrimarySerialPort);

    Ok(())
  }
}

enum Transmit {
  Sent,
  Unavailable,
}

fn transmit(bytes: impl Iterator<Item = u8>, ports: &mut impl Ports) -> Result<(), Never> {
  for byte in bytes {
    let Ok(sent) = send(byte, ports);

    match sent {
      Transmit::Sent => {}
      Transmit::Unavailable => break,
    }
  }

  Ok(())
}

fn send(byte: u8, ports: &mut impl Ports) -> Result<Transmit, Never> {
  for _poll in 0..TRANSMIT_POLLS {
    let Ok(status) = ports.status();

    match (status, status & TRANSMITTER_EMPTY) {
      (UNCONNECTED, _) => return Ok(Transmit::Unavailable),
      (_, NOTHING) => core::hint::spin_loop(),
      (_, _) => {
        let Ok(()) = ports.write(Register::Data, byte);

        return Ok(Transmit::Sent);
      }
    }
  }

  Ok(Transmit::Unavailable)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "COM1 registers are written by the port-I/O instruction"
  )
)]
fn write_register(port: u16, value: u8) -> Result<(), Never> {
  // SAFETY: every port written here is one of COM1's registers, which the kernel owns alone; an `out` touches no memory.
  // SAFETY REVIEW: owner=kernel COM1 driver | bounds=one byte to a COM1 register | lifetime=one outbound instruction | synchronization=direct hardware I/O without memory operands
  unsafe {
    core::arch::asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags))
  };

  Ok(())
}

fn read_status() -> Result<u8, Never> {
  read_register(LINE_STATUS)
}

#[cfg(any(feature = "native-session", feature = "driver-network"))]
impl PrimarySerialPort {
  pub(crate) fn discard_input(&mut self) -> Result<(), Never> {
    for _ in 0..16 {
      let Ok(status) = self.status();

      match (status, status & 1) {
        (UNCONNECTED, _) | (_, 0) => return Ok(()),
        _ready => {
          let Ok(_discarded) = read_register(DATA);
        }
      }
    }

    Ok(())
  }

  pub(crate) fn answer(&mut self) -> Result<Option<u8>, Never> {
    for _ in 0..20_000_000 {
      let Ok(status) = self.status();

      match status & 0x1f {
        0 => core::hint::spin_loop(),
        1 => {
          let Ok(byte) = read_register(DATA);
          return Ok(Some(byte));
        }
        _line_error => return Ok(None),
      }
    }

    Ok(None)
  }
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "COM1 input and line status are read by the port-I/O instruction"
  )
)]
fn read_register(port: u16) -> Result<u8, Never> {
  let value: u8;

  // SAFETY: the kernel owns COM1 and reads only its line status or a ready input byte; no memory is touched.
  // SAFETY REVIEW: owner=kernel COM1 driver | bounds=one status or ready data byte | lifetime=one inbound instruction | synchronization=direct hardware I/O without memory operands
  unsafe {
    core::arch::asm!("in al, dx", out("al") value, in("dx") port, options(nomem, nostack, preserves_flags))
  };

  Ok(value)
}
