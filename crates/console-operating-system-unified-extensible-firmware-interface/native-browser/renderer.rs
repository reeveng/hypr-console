//! Freestanding user program for the bundled HTML preview.

#![no_std]
#![no_main]

#[path = "../../console-core-arithmetic/src/operations.rs"]
mod operations;

use operations::{WithinLimitsAdd, WithinLimitsMultiply};
mod wire;

use core::arch::{asm, naked_asm};
use core::convert::Infallible;
use core::panic::PanicInfo;

use wire::{COLUMNS, Document, FRAME_ADDRESS, Font, GLYPH_SIDE, Pixels, ROWS};

#[unsafe(naked)]
#[unsafe(no_mangle)]
extern "sysv64" fn efi_main() -> ! {
  naked_asm!("call {}", sym start);
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "The kernel maps the input page read-only and lends one writable frame. The fault request exercises the protection on the input page."
  )
)]
#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "The two fixed virtual addresses must fit the native pointer width before the mappings can be borrowed."
  )
)]
extern "sysv64" fn start(scroll: u64) -> ! {
  match scroll {
    wire::FAULT_REQUEST => {
      // SAFETY: The restart request must fault on the read-only input mapping.
      unsafe {
        asm!("mov byte ptr [{document}], 0", document = in(reg) wire::DOCUMENT_ADDRESS);
      }

      exit(0);
    }
    _ => {}
  }

  let (input, frame) = match (wire::DOCUMENT_ADDRESS.try_into(), FRAME_ADDRESS.try_into()) {
    (Ok(input), Ok(frame)) => (input, frame),
    _ => exit(0),
  };
  // SAFETY: Console maps the initialized immutable Document for this call.
  let document = unsafe { &*core::ptr::with_exposed_provenance::<Document>(input) };
  // SAFETY: Console lends the entire frame exclusively until this call returns.
  let pixels = unsafe { &mut *core::ptr::with_exposed_provenance_mut::<Pixels>(frame) };
  let Ok(rows) = render(document, pixels, scroll);
  exit(u64::from(rows))
}

enum Body {
  Before,
  Visible,
}

enum Step<'a> {
  More(&'a [u8]),
  Done,
}

fn render(document: &Document, pixels: &mut Pixels, scroll: u64) -> Result<u16, Infallible> {
  pixels.fill(0);
  let mut page = Page {
    rows: 0,
    column: 0,
    space: false,
    scroll,
    pixels,
    font: &document.font,
    field: &document.field,
    body: Body::Before,
  };
  let mut html = document.html.as_slice();

  for _ in &document.html {
    let Ok(step) = page.consume(html);

    match step {
      Step::Done => break,
      Step::More(tail) => html = tail,
    }
  }

  let Ok(()) = page.finish_line();
  Ok(page.rows)
}

struct Page<'a> {
  rows: u16,
  column: u16,
  space: bool,
  scroll: u64,
  pixels: &'a mut Pixels,
  font: &'a Font,
  field: &'a [u8; 16],
  body: Body,
}

impl Page<'_> {
  fn consume<'a>(&mut self, html: &'a [u8]) -> Result<Step<'a>, Infallible> {
    match html {
      [] | [0, ..] => Ok(Step::Done),
      [b'<', tail @ ..] => self.tag(tail),
      [byte, tail @ ..] => {
        let Ok(()) = self.text(*byte);
        Ok(Step::More(tail))
      }
    }
  }

  fn tag<'a>(&mut self, html: &'a [u8]) -> Result<Step<'a>, Infallible> {
    let mut parts = html.splitn(2, |byte| *byte == b'>');

    match (parts.next(), parts.next()) {
      (Some(tag), Some(tail)) => {
        let name = tag.split(|byte| byte.is_ascii_whitespace()).next();
        self.apply_tag(name, tail)
      }
      _ => Ok(Step::Done),
    }
  }

  fn apply_tag<'a>(
    &mut self,
    name: Option<&[u8]>,
    tail: &'a [u8],
  ) -> Result<Step<'a>, Infallible> {
    match (name, &self.body) {
      (Some(b"body"), _) => self.body = Body::Visible,
      (Some(b"/body"), _) => return Ok(Step::Done),
      (Some(b"input"), Body::Visible) => {
        // Form data never enters the markup parser.
        for byte in self.field.iter().copied().take_while(|byte| *byte != 0) {
          let Ok(()) = self.character(byte);
        }
      }
      (Some(b"br"), Body::Visible) => {
        let Ok(()) = self.break_line();
      }
      (Some(b"/p" | b"/h1" | b"/h2"), Body::Visible) => {
        let Ok(()) = self.finish_line();
        let Ok(()) = self.break_line();
      }
      _ => {}
    }

    Ok(Step::More(tail))
  }

  fn text(&mut self, byte: u8) -> Result<(), Infallible> {
    match (&self.body, byte.is_ascii_whitespace()) {
      (Body::Before, _) => Ok(()),
      (Body::Visible, true) => {
        self.space = self.column != 0;
        Ok(())
      }
      (Body::Visible, false) => self.character(byte),
    }
  }

  fn break_line(&mut self) -> Result<(), Infallible> {
    self.rows = self.rows.within_limits_add(1);
    self.column = 0;
    self.space = false;
    Ok(())
  }

  fn finish_line(&mut self) -> Result<(), Infallible> {
    match self.column {
      0 => Ok(()),
      _ => self.break_line(),
    }
  }

  fn character(&mut self, byte: u8) -> Result<(), Infallible> {
    let column = self.column.within_limits_add(u16::from(self.space));

    match column {
      COLUMNS.. => {
        let Ok(()) = self.break_line();
      }
      _ => self.column = column,
    }

    self.space = false;
    match u64::from(self.rows).checked_sub(self.scroll) {
      Some(row) if row < u64::from(ROWS) => {
        let Ok(()) = self.draw(row, byte);
      }
      Some(_) | None => {}
    }

    self.column = self.column.within_limits_add(1);
    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "The masked character code is converted to the native index required by the font slice."
    )
  )]
  fn draw(&mut self, row: u64, byte: u8) -> Result<(), Infallible> {
    let index = u16::from(byte & 0x7f);
    let mut offset = row
      .within_limits_multiply(u64::from(GLYPH_SIDE))
      .within_limits_multiply(u64::from(COLUMNS))
      .within_limits_add(u64::from(self.column));
    let glyph = match self.font.get(usize::from(index)) {
      Some(lines) => lines,
      None => return Ok(()),
    };

    for bits in glyph {
      let Ok(()) = self.scanline(offset, *bits);
      offset = offset.within_limits_add(u64::from(COLUMNS));
    }

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "A checked conversion produces the native index required by the frame slice."
    )
  )]
  fn scanline(&mut self, offset: u64, bits: u8) -> Result<(), Infallible> {
    match usize::try_from(offset) {
      Ok(index) => match self.pixels.get_mut(index) {
        Some(pixel) => *pixel = bits,
        None => {}
      },
      Err(_outside_frame) => exit(0),
    }

    Ok(())
  }
}

#[panic_handler]
fn panic(_error: &PanicInfo<'_>) -> ! {
  exit(0)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "The renderer returns its row count through the user exit gate, which restores the kernel continuation."
  )
)]
fn exit(result: u64) -> ! {
  // SAFETY: This is Console's userspace return trap. It restores the kernel continuation.
  unsafe {
    asm!("int {vector}", vector = const wire::EXIT_INTERRUPT, in("rax") 0_u64, in("rdi") result, options(noreturn));
  }
}
