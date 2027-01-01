//! A message on the session bus, laid out, and read back out of a buffer.
//!
//! D-Bus is a socket and a wire format, and the wire format is the whole of
//! what is hard about it. A message is twelve bytes of header, an array of
//! header fields, and then a body whose shape is a signature the header
//! carries and whose layout is one rule about alignment for every type in it:
//! a value sits at the next offset divisible by its own width, a structure at
//! the next divisible by eight, and the padding is not optional. Nothing in
//! that is difficult and every part of it is easy to be slightly wrong about,
//! and the way a slightly wrong message reports itself is the bus hanging up
//! without saying anything at all.
//!
//! So it is here, on its own, over byte arrays, with nothing in it that opens
//! a socket. A message read out of a buffer and a message written into one are
//! two functions that can be asked in a test and answered without a bus
//! anywhere, which is the only way the alignment above is ever going to be
//! believed. What talks to the socket is `crate::talking`, and that is the
//! half that cannot be asked twice.
//!
//! **Everything is read and only what this desktop sends is written.** A
//! notification carries a dictionary of hints whose values are variants, and a
//! variant is whatever the sender felt like putting inside one -- a byte, a
//! list of bytes, a structure of four integers naming a color. So the reader
//! has to know the whole of the type system in order to walk past a hint it
//! does not care about, and a reader that met an unknown one by stopping would
//! be a notification daemon that dropped a card because someone else's
//! program had an opinion about its color. The writer knows only what leaves
//! here: an id, a pair of ids, a list of words, four words, and the variants
//! the header itself is made of.
//!
//! **Byte order is the sender's, not the machine's.** A message says which it
//! is in its first byte and the bus passes messages on as they arrived, so a
//! reader that assumed the one this machine happens to use would be correct
//! here and wrong somewhere else for no reason worth having. Reading takes the
//! order from the message; writing is always little-endian, because a writer
//! may choose and there is nothing to choose between them.
//!
//! **A signature is walked rather than parsed into a tree.** The shape and the
//! bytes are read together, one character at a time, because that is what the
//! format is: the signature says what to do next and the bytes are where it is
//! done. An array clones the position of its element signature and walks it
//! again for every element, which is the whole of what would otherwise be a
//! type.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

pub(crate) type Header = [u8; 16];

pub const HEAD: u32 = 16;

pub(crate) const MAX_MESSAGE_BYTES: u32 = 128 * 1024 * 1024;

const MAX_ARRAY_BYTES: u32 = 64 * 1024 * 1024;

const LITTLE: u8 = b'l';

const BIG: u8 = b'B';

const VERSION: u8 = 1;

const NUL: u8 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Order {
  Little,
  Big,
}

impl Order {
  pub fn marked(marker: u8) -> Result<Option<Order>, Never> {
    Ok(match marker {
      LITTLE => Some(Order::Little),
      BIG => Some(Order::Big),
      _ => None,
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edge {
  One,
  Two,
  Four,
  Eight,
}

impl Edge {
  fn size(self) -> Result<u32, Never> {
    Ok(match self {
      Edge::One => 1,
      Edge::Two => 2,
      Edge::Four => 4,
      Edge::Eight => 8,
    })
  }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Kind {
  #[default]
  Call,
  Answer,
  ErrorReply,
  Signal,
}

impl Kind {
  fn code(self) -> Result<u8, Never> {
    Ok(match self {
      Kind::Call => 1,
      Kind::Answer => 2,
      Kind::ErrorReply => 3,
      Kind::Signal => 4,
    })
  }

  fn of(code: u8) -> Result<Option<Kind>, Never> {
    Ok(match code {
      1 => Some(Kind::Call),
      2 => Some(Kind::Answer),
      3 => Some(Kind::ErrorReply),
      4 => Some(Kind::Signal),
      _ => None,
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Field {
  Path,
  Interface,
  Member,
  FaultName,
  ReplyTo,
  Destination,
  Sender,
  Shape,
}

impl Field {
  fn code(self) -> Result<u8, Never> {
    Ok(match self {
      Field::Path => 1,
      Field::Interface => 2,
      Field::Member => 3,
      Field::FaultName => 4,
      Field::ReplyTo => 5,
      Field::Destination => 6,
      Field::Sender => 7,
      Field::Shape => 8,
    })
  }

  fn of(code: u8) -> Result<Option<Field>, Never> {
    Ok(match code {
      1 => Some(Field::Path),
      2 => Some(Field::Interface),
      3 => Some(Field::Member),
      4 => Some(Field::FaultName),
      5 => Some(Field::ReplyTo),
      6 => Some(Field::Destination),
      7 => Some(Field::Sender),
      8 => Some(Field::Shape),
      _ => None,
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Truth {
  Yes,
  No,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
  Byte(u8),
  Truth(Truth),
  Signed16(i16),
  Unsigned16(u16),
  Signed32(i32),
  Unsigned32(u32),
  Signed64(i64),
  Unsigned64(u64),
  Fraction(f64),
  Word(String),
  Path(String),
  Shape(String),
  List(Vec<Value>),
  Group(Vec<Value>),
  Variant { shape: String, value: Box<Value> },
}

impl Value {
  pub fn word(text: &str) -> Result<Value, Never> {
    Ok(Value::Word(text.to_string()))
  }

  pub fn variant(shape: &str, value: Value) -> Result<Value, Never> {
    Ok(Value::Variant {
      shape: shape.to_string(),
      value: Box::new(value),
    })
  }

  #[doc = "Read the payload after unwrapping any D-Bus variants."]
  pub fn inner(&self) -> Result<&Value, Never> {
    let innermost = iterate(self, |here| {
      Ok(match here {
        Value::Variant { value, .. } => Step::Again(value.as_ref()),
        Value::Word(_)
        | Value::Path(_)
        | Value::Shape(_)
        | Value::Byte(_)
        | Value::Truth(_)
        | Value::Signed16(_)
        | Value::Unsigned16(_)
        | Value::Signed32(_)
        | Value::Unsigned32(_)
        | Value::Signed64(_)
        | Value::Unsigned64(_)
        | Value::Fraction(_)
        | Value::List(_)
        | Value::Group(_) => Step::Halt(here),
      })
    });

    Ok(match innermost {
      Ok(found) => found,
      Err(Endless) => self,
    })
  }

  pub fn text(&self) -> Result<Option<&str>, Never> {
    let Ok(here) = self.inner();

    Ok(match here {
      Value::Word(text) | Value::Path(text) | Value::Shape(text) => Some(text),
      Value::Variant { .. }
      | Value::Byte(_)
      | Value::Truth(_)
      | Value::Signed16(_)
      | Value::Unsigned16(_)
      | Value::Signed32(_)
      | Value::Unsigned32(_)
      | Value::Signed64(_)
      | Value::Unsigned64(_)
      | Value::Fraction(_)
      | Value::List(_)
      | Value::Group(_) => None,
    })
  }

  pub fn listed(&self) -> Result<Option<&[Value]>, Never> {
    let Ok(here) = self.inner();

    Ok(match here {
      Value::List(held) => Some(held),
      Value::Variant { .. }
      | Value::Byte(_)
      | Value::Truth(_)
      | Value::Signed16(_)
      | Value::Unsigned16(_)
      | Value::Signed32(_)
      | Value::Unsigned32(_)
      | Value::Signed64(_)
      | Value::Unsigned64(_)
      | Value::Fraction(_)
      | Value::Word(_)
      | Value::Path(_)
      | Value::Shape(_)
      | Value::Group(_) => None,
    })
  }

  pub fn pair(&self) -> Result<Option<(&Value, &Value)>, Never> {
    let held = match self {
      Value::Group(held) => held,
      Value::Byte(_)
      | Value::Truth(_)
      | Value::Signed16(_)
      | Value::Unsigned16(_)
      | Value::Signed32(_)
      | Value::Unsigned32(_)
      | Value::Signed64(_)
      | Value::Unsigned64(_)
      | Value::Fraction(_)
      | Value::Word(_)
      | Value::Path(_)
      | Value::Shape(_)
      | Value::List(_)
      | Value::Variant { .. } => return Ok(None),
    };

    Ok(match (held.first(), held.get(1)) {
      (Some(name), Some(value)) => Some((name, value)),
      (Some(_), None) | (None, Some(_)) | (None, None) => None,
    })
  }

  pub fn truth(&self) -> Result<Option<Truth>, Never> {
    let Ok(here) = self.inner();

    Ok(match here {
      Value::Truth(truth) => Some(*truth),
      Value::Variant { .. }
      | Value::Byte(_)
      | Value::Signed16(_)
      | Value::Unsigned16(_)
      | Value::Signed32(_)
      | Value::Unsigned32(_)
      | Value::Signed64(_)
      | Value::Unsigned64(_)
      | Value::Fraction(_)
      | Value::Word(_)
      | Value::Path(_)
      | Value::Shape(_)
      | Value::List(_)
      | Value::Group(_) => None,
    })
  }

  pub fn keyed(&self, key: &str) -> Result<Option<&Value>, Never> {
    let Ok(listed) = self.listed();

    let entries = match listed {
      Some(entries) => entries,
      None => return Ok(None),
    };

    Ok(entries.iter().find_map(|entry| {
      let Ok(pair) = entry.pair();
      let (named, value) = pair?;
      let Ok(name) = named.text();

      match Equality::from(name == Some(key)) {
        Equality::Equal => Some(value),
        Equality::Unequal => None,
      }
    }))
  }

  pub fn counted(&self) -> Result<Option<i64>, Never> {
    let Ok(here) = self.inner();

    Ok(match here {
      Value::Byte(value) => Some(i64::from(*value)),
      Value::Signed16(value) => Some(i64::from(*value)),
      Value::Unsigned16(value) => Some(i64::from(*value)),
      Value::Signed32(value) => Some(i64::from(*value)),
      Value::Unsigned32(value) => Some(i64::from(*value)),
      Value::Signed64(value) => Some(*value),
      Value::Unsigned64(value) => {
        let Ok(value_2) = fitted::<u64, i64>(*value);

        Some(value_2)
      }
      Value::Variant { .. }
      | Value::Truth(_)
      | Value::Fraction(_)
      | Value::Word(_)
      | Value::Path(_)
      | Value::Shape(_)
      | Value::List(_)
      | Value::Group(_) => None,
    })
  }
}

console_core_failures::failure! {
  #[derive(Clone, Debug, Eq, PartialEq)]
  pub enum Error {
    Short => "the message stops in the middle of a value",
    MessageTooLarge => "the message exceeds the D-Bus size limit",
    ArrayTooLarge => "an array exceeds the D-Bus size limit",
    Shape(head: char) => "a signature this reads nothing for: {head}",
    Order(value: u8) => "a byte order that is neither l nor B: {value}",
    Version(value: u8) => "a protocol this does not speak: {value}",
    Kind(value: u8) => "a kind of message with no name here: {value}",
    Unterminated => "a string with no nul after it",
    NotUtf8 => "a string that is not utf-8",
    Mismatched(head: char) => "a value that is not the {head} its signature promised",
  }
}

impl std::error::Error for Error {}

fn edge(head: char) -> Result<Edge, Error> {
  Ok(match head {
    'y' | 'g' | 'v' => Edge::One,
    'n' | 'q' => Edge::Two,
    'b' | 'i' | 'u' | 's' | 'o' | 'a' | 'h' => Edge::Four,
    'x' | 't' | 'd' | '(' | '{' => Edge::Eight,
    other => return Err(Error::Shape(other)),
  })
}

#[derive(Clone, Debug)]
struct Walk {
  rest: Vec<char>,
}

impl Walk {
  fn over(shape: &str) -> Result<Walk, Never> {
    let mut rest: Vec<char> = shape.chars().collect();
    rest.reverse();

    Ok(Walk { rest })
  }

  fn head(&mut self) -> Result<char, Error> {
    match self.rest.pop() {
      Some(head) => Ok(head),
      None => Err(Error::Short),
    }
  }
}

impl Iterator for Walk {
  type Item = char;

  fn next(&mut self) -> Option<char> {
    self.rest.pop()
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Opening {
  List,
  Group(char),
}

fn onward(shape: &mut Walk) -> Result<(), Error> {
  let walked = iterate((shape, Vec::new()), |(shape_2, mut open)| {
    Ok(match past(shape_2, &mut open) {
      Ok(Finished::Whole) => Step::Halt(Ok(())),
      Ok(Finished::Part) => Step::Again((shape_2, open)),
      Err(fault) => Step::Halt(Err(fault)),
    })
  });

  match walked {
    Ok(walked_2) => walked_2,
    Err(Endless) => Err(Error::Short),
  }
}

fn past(shape: &mut Walk, open: &mut Vec<Opening>) -> Result<Finished, Error> {
  let head = shape.head()?;

  match head {
    'a' => open.push(Opening::List),
    '(' => open.push(Opening::Group(')')),
    '{' => open.push(Opening::Group('}')),

    other => {
      past_open(open, other)?;

      open.truncate(
        open.len().within_limits_subtract(
          open
            .iter()
            .rev()
            .take_while(|opening| **opening == Opening::List)
            .count(),
        ),
      );

      match open.len() {
        0 => return Ok(Finished::Whole),
        1.. => {}
      }
    }
  }

  Ok(Finished::Part)
}

fn past_open(open: &mut Vec<Opening>, other: char) -> Result<(), Error> {
  match Equality::from(open.last() == Some(&Opening::Group(other))) {
    Equality::Equal => {
      let _ = open.pop();
    }
    Equality::Unequal => {
      let _ = edge(other)?;
    }
  }

  Ok(())
}

#[derive(Clone, Debug)]
enum ReadFrame {
  Body,
  List { element: Walk, end: u32 },
  Group { close: char },
  Variant { shape: String },
}

struct Reads {
  frame: ReadFrame,
  walking: Walk,
  held: Vec<Value>,
}

enum ReadStep {
  Opened(Reads),
  Read(Value),
  Closed,
}

struct Reading<'a> {
  bytes: &'a [u8],
  at: u32,
  order: Order,
}

impl<'a> Reading<'a> {
  fn onto(&mut self, edge: Edge) -> Result<(), Error> {
    let Ok(wide) = edge.size();

    self.at = match self.at.checked_next_multiple_of(wide) {
      Some(at) => at,
      None => return Err(Error::Short),
    };

    Ok(())
  }

  fn take(&mut self, many: u32) -> Result<&'a [u8], Error> {
    let to = match self.at.checked_add(many) {
      Some(to) => to,
      None => return Err(Error::Short),
    };

    let Ok(from) = index(self.at);
    let Ok(until) = index(to);

    let taken = match self.bytes.get(from..until) {
      Some(taken) => taken,
      None => return Err(Error::Short),
    };

    self.at = to;

    Ok(taken)
  }

  fn byte(&mut self) -> Result<u8, Error> {
    let taken = self.take(1)?;

    match taken.first() {
      Some(byte) => Ok(*byte),
      None => Err(Error::Short),
    }
  }

  fn two(&mut self) -> Result<[u8; 2], Error> {
    self.onto(Edge::Two)?;
    let taken = self.take(2)?;

    match <[u8; 2]>::try_from(taken) {
      Ok(taken_2) => Ok(taken_2),
      Err(_fault) => Err(Error::Short),
    }
  }

  fn four(&mut self) -> Result<[u8; 4], Error> {
    self.onto(Edge::Four)?;
    let taken = self.take(4)?;

    match <[u8; 4]>::try_from(taken) {
      Ok(taken_2) => Ok(taken_2),
      Err(_fault) => Err(Error::Short),
    }
  }

  fn eight(&mut self) -> Result<[u8; 8], Error> {
    self.onto(Edge::Eight)?;
    let taken = self.take(8)?;

    match <[u8; 8]>::try_from(taken) {
      Ok(taken_2) => Ok(taken_2),
      Err(_fault) => Err(Error::Short),
    }
  }

  fn unsigned32(&mut self) -> Result<u32, Error> {
    let taken = self.four()?;

    Ok(match self.order {
      Order::Little => u32::from_le_bytes(taken),
      Order::Big => u32::from_be_bytes(taken),
    })
  }

  fn word(&mut self) -> Result<String, Error> {
    let many = self.unsigned32()?;

    self.text(many)
  }

  fn shape(&mut self) -> Result<String, Error> {
    let many = self.byte()?;

    self.text(u32::from(many))
  }

  fn text(&mut self, many: u32) -> Result<String, Error> {
    let taken = self.take(many)?;
    let text = match std::str::from_utf8(taken) {
      Ok(text) => text.to_string(),
      Err(_fault) => return Err(Error::NotUtf8),
    };

    let nul = self.byte()?;

    Self::text_with_nul(text, nul)
  }

  fn text_with_nul(text: String, nul: u8) -> Result<String, Error> {
    match Equality::from(nul == NUL) {
      Equality::Equal => Ok(text),
      Equality::Unequal => Err(Error::Unterminated),
    }
  }

  fn values(&mut self, shape: &str) -> Result<Vec<Value>, Error> {
    let Ok(walking) = Walk::over(shape);
    let open = vec![Reads {
      frame: ReadFrame::Body,
      walking,
      held: Vec::new(),
    }];

    let read = iterate((self, open), |(this, mut open_2)| {
      Ok(match this.advanced(&mut open_2) {
        Ok(Some(held)) => Step::Halt(Ok(held)),
        Ok(None) => Step::Again((this, open_2)),
        Err(fault) => Step::Halt(Err(fault)),
      })
    });

    match read {
      Ok(read_2) => read_2,
      Err(Endless) => Err(Error::Short),
    }
  }

  fn advanced(&mut self, open: &mut Vec<Reads>) -> Result<Option<Vec<Value>>, Error> {
    let top = open.last_mut().ok_or(Error::Short)?;

    let step = self.step(top)?;

    match step {
      ReadStep::Opened(inner) => open.push(inner),
      ReadStep::Read(value) => top.held.push(value),
      ReadStep::Closed => return closed(open),
    }

    Ok(None)
  }

  fn step(&mut self, top: &mut Reads) -> Result<ReadStep, Error> {
    match &top.frame {
      ReadFrame::Body => match top.walking.next() {
        Some(head) => self.one(head, &mut top.walking),
        None => Ok(ReadStep::Closed),
      },
      ReadFrame::Group { close } => {
        let head = top.walking.head()?;

        match Equality::from(head == *close) {
          Equality::Equal => Ok(ReadStep::Closed),
          Equality::Unequal => self.one(head, &mut top.walking),
        }
      }
      ReadFrame::List { element, end } => match self.at.cmp(end) {
        std::cmp::Ordering::Less => {
          top.walking = element.clone();
          let head = top.walking.head()?;

          self.one(head, &mut top.walking)
        }
        std::cmp::Ordering::Equal => Ok(ReadStep::Closed),
        std::cmp::Ordering::Greater => Err(Error::Short),
      },
      ReadFrame::Variant { .. } => match top.held.len() {
        0 => {
          let head = top.walking.head()?;

          self.one(head, &mut top.walking)
        }
        1.. => Ok(ReadStep::Closed),
      },
    }
  }

  fn one(&mut self, head: char, shape: &mut Walk) -> Result<ReadStep, Error> {
    match head {
      'y' => {
        let value = self.byte()?;

        Ok(ReadStep::Read(Value::Byte(value)))
      }
      'b' => self.check_unsigned(),
      'n' => self.check_taken(),
      'q' => {
        let taken = self.two()?;

        Ok(ReadStep::Read({
          let Ok(unsigned) = self.one_for_unsigned(taken);
          unsigned
        }))
      }
      'i' => self.one_for_taken(),
      'u' | 'h' => {
        let value = self.unsigned32()?;

        Ok(ReadStep::Read(Value::Unsigned32(value)))
      }
      'x' => {
        let taken = self.eight()?;

        Ok(ReadStep::Read(Value::Signed64({
          let Ok(selected_order) = self.one_for_order(taken);
          selected_order
        })))
      }
      't' => {
        let taken = self.eight()?;

        Ok(ReadStep::Read(Value::Unsigned64({
          let Ok(selected_order) = self.check_order(taken);
          selected_order
        })))
      }
      'd' => {
        let taken = self.eight()?;

        self.one_with_taken(taken)
      }
      's' => {
        let value = self.word()?;

        Ok(ReadStep::Read(Value::Word(value)))
      }
      'o' => {
        let value = self.word()?;

        Ok(ReadStep::Read(Value::Path(value)))
      }
      'g' => {
        let value = self.shape()?;

        Ok(ReadStep::Read(Value::Shape(value)))
      }
      'a' => self.list(shape),
      '(' => self.group(shape, ')'),
      '{' => self.group(shape, '}'),
      'v' => {
        let shape_2 = self.shape()?;
        let Ok(walking) = Walk::over(&shape_2);

        Ok(ReadStep::Opened(Reads {
          frame: ReadFrame::Variant { shape: shape_2 },
          walking,
          held: Vec::new(),
        }))
      }
      other => Err(Error::Shape(other)),
    }
  }

  fn one_for_unsigned(&mut self, taken: [u8; 2]) -> core::result::Result<Value, Never> {
    Ok(Value::Unsigned16(match self.order {
      Order::Little => u16::from_le_bytes(taken),
      Order::Big => u16::from_be_bytes(taken),
    }))
  }

  fn one_for_order(&mut self, taken: [u8; 8]) -> core::result::Result<i64, Never> {
    Ok(match self.order {
      Order::Little => i64::from_le_bytes(taken),
      Order::Big => i64::from_be_bytes(taken),
    })
  }

  fn check_order(&mut self, taken: [u8; 8]) -> core::result::Result<u64, Never> {
    Ok(match self.order {
      Order::Little => u64::from_le_bytes(taken),
      Order::Big => u64::from_be_bytes(taken),
    })
  }

  fn check_unsigned(&mut self) -> Result<ReadStep, Error> {
    let value = self.unsigned32()?;

    Ok(ReadStep::Read(Value::Truth(match value {
      0 => Truth::No,
      _ => Truth::Yes,
    })))
  }

  fn check_taken(&mut self) -> Result<ReadStep, Error> {
    let taken = self.two()?;

    Ok(ReadStep::Read(Value::Signed16(match self.order {
      Order::Little => i16::from_le_bytes(taken),
      Order::Big => i16::from_be_bytes(taken),
    })))
  }

  fn one_for_taken(&mut self) -> Result<ReadStep, Error> {
    let taken = self.four()?;

    Ok(ReadStep::Read(Value::Signed32(match self.order {
      Order::Little => i32::from_le_bytes(taken),
      Order::Big => i32::from_be_bytes(taken),
    })))
  }

  fn one_with_taken(&mut self, taken: [u8; 8]) -> Result<ReadStep, Error> {
    Ok(ReadStep::Read(Value::Fraction(match self.order {
      Order::Little => f64::from_le_bytes(taken),
      Order::Big => f64::from_be_bytes(taken),
    })))
  }

  fn list(&mut self, shape: &mut Walk) -> Result<ReadStep, Error> {
    let many = self.unsigned32()?;

    match ::core::cmp::PartialOrd::partial_cmp(&(many), &(MAX_ARRAY_BYTES)) {
      Some(::core::cmp::Ordering::Greater) => return Err(Error::ArrayTooLarge),
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    self.list_with_many(shape, many)
  }

  fn list_with_many(&mut self, shape: &mut Walk, many: u32) -> Result<ReadStep, Error> {
    let element = shape.clone();

    onward(shape)?;

    let head = element.clone().head()?;
    let edge = edge(head)?;

    self.onto(edge)?;

    let end = self.at.checked_add(many).ok_or(Error::Short)?;

    Ok(ReadStep::Opened(Reads {
      frame: ReadFrame::List { element, end },
      walking: shape.clone(),
      held: Vec::new(),
    }))
  }

  fn group(&mut self, shape: &mut Walk, close: char) -> Result<ReadStep, Error> {
    self.onto(Edge::Eight)?;

    Ok(ReadStep::Opened(Reads {
      frame: ReadFrame::Group { close },
      walking: shape.clone(),
      held: Vec::new(),
    }))
  }
}

fn closed(open: &mut Vec<Reads>) -> Result<Option<Vec<Value>>, Error> {
  let done = open.pop().ok_or(Error::Short)?;

  let mut held = done.held;

  let (value, walked) = match done.frame {
    ReadFrame::Body => return Ok(Some(held)),
    ReadFrame::List { .. } => (Value::List(held), None),
    ReadFrame::Group { .. } => (Value::Group(held), Some(done.walking)),
    ReadFrame::Variant { shape } => match held.pop() {
      Some(value) => (
        Value::Variant {
          shape,
          value: Box::new(value),
        },
        None,
      ),
      None => return Err(Error::Short),
    },
  };

  closed_with_walked(open, value, walked)
}

fn closed_with_walked(
  open: &mut Vec<Reads>,
  value: Value,
  walked: Option<Walk>,
) -> Result<Option<Vec<Value>>, Error> {
  let parent = open.last_mut().ok_or(Error::Short)?;

  match walked {
    Some(walked_2) => parent.walking = walked_2,
    None => {}
  }

  parent.held.push(value);

  Ok(None)
}

struct Writing {
  bytes: Vec<u8>,
}

impl Writing {
  fn new() -> Result<Writing, Never> {
    Ok(Writing { bytes: Vec::new() })
  }

  fn pad(&mut self, edge: Edge) -> Result<(), Error> {
    let Ok(wide) = edge.size();
    let written = u32::try_from(self.bytes.len()).map_err(|_| Error::MessageTooLarge)?;

    let to = match written.checked_next_multiple_of(wide) {
      Some(to) => to,
      None => return Err(Error::Short),
    };

    let difference = to.checked_sub(written).ok_or(Error::Short)?;
    let Ok(count) = index(difference);
    let padding = [NUL; 7];
    let bytes = padding.get(..count).ok_or(Error::Short)?;

    self.bytes.extend_from_slice(bytes);

    Ok(())
  }

  fn byte(&mut self, value: u8) -> Result<(), Never> {
    self.bytes.push(value);

    Ok(())
  }

  fn unsigned32(&mut self, value: u32) -> Result<(), Error> {
    self.pad(Edge::Four)?;
    self.bytes.extend_from_slice(&value.to_le_bytes());

    Ok(())
  }

  fn word(&mut self, value: &str) -> Result<(), Error> {
    let Ok(many) = fitted::<_, u32>(value.len());

    self.unsigned32(many)?;
    self.bytes.extend_from_slice(value.as_bytes());
    self.bytes.push(NUL);

    Ok(())
  }

  fn shape(&mut self, value: &str) -> Result<(), Never> {
    let Ok(many) = fitted::<_, u8>(value.len());

    self.bytes.push(many);
    self.bytes.extend_from_slice(value.as_bytes());
    self.bytes.push(NUL);

    Ok(())
  }

  fn values(&mut self, shape: &str, value: &[Value]) -> Result<(), Error> {
    let Ok(walking) = Walk::over(shape);
    let open = vec![Writes {
      frame: WriteFrame::Body,
      walking,
      items: value.iter(),
    }];

    let written = iterate((self, open), |(this, mut open_2)| {
      Ok(match this.advanced(&mut open_2) {
        Ok(Finished::Whole) => Step::Halt(Ok(())),
        Ok(Finished::Part) => Step::Again((this, open_2)),
        Err(fault) => Step::Halt(Err(fault)),
      })
    });

    match written {
      Ok(written_2) => written_2,
      Err(Endless) => Err(Error::Short),
    }
  }

  fn advanced(&mut self, open: &mut Vec<Writes<'_>>) -> Result<Finished, Error> {
    let top = open.last_mut().ok_or(Error::Short)?;

    let step = self.step(top)?;

    match step {
      WriteStep::Opened(inner) => open.push(inner),
      WriteStep::Wrote => {}
      WriteStep::Closed => return self.closed(open),
    }

    Ok(Finished::Part)
  }

  fn step<'v>(&mut self, top: &mut Writes<'v>) -> Result<WriteStep<'v>, Error> {
    match &top.frame {
      WriteFrame::Body => match top.walking.next() {
        Some(head) => {
          let value = next_item(&mut top.items)?;

          self.one(head, &mut top.walking, value)
        }
        None => Ok(WriteStep::Closed),
      },
      WriteFrame::Group { close } => {
        let head = top.walking.head()?;

        match Equality::from(head == *close) {
          Equality::Equal => Ok(WriteStep::Closed),
          Equality::Unequal => {
            let value = next_item(&mut top.items)?;

            self.one(head, &mut top.walking, value)
          }
        }
      }
      WriteFrame::List { element, .. } => match top.items.next() {
        Some(value) => {
          top.walking = element.clone();
          let head = top.walking.head()?;

          self.one(head, &mut top.walking, value)
        }
        None => Ok(WriteStep::Closed),
      },
      WriteFrame::Variant => match top.items.next() {
        Some(value) => {
          let head = top.walking.head()?;

          self.one(head, &mut top.walking, value)
        }
        None => Ok(WriteStep::Closed),
      },
    }
  }

  fn closed(&mut self, open: &mut Vec<Writes<'_>>) -> Result<Finished, Error> {
    let done = open.pop().ok_or(Error::Short)?;

    match done.frame {
      WriteFrame::Body => return Ok(Finished::Whole),
      WriteFrame::List { length, .. } => self.counted(length)?,
      WriteFrame::Group { .. } => match open.last_mut() {
        Some(parent) => parent.walking = done.walking,
        None => return Err(Error::Short),
      },
      WriteFrame::Variant => {}
    }

    Ok(Finished::Part)
  }

  fn one<'v>(
    &mut self,
    head: char,
    shape: &mut Walk,
    value: &'v Value,
  ) -> Result<WriteStep<'v>, Error> {
    match (head, value) {
      ('y', Value::Byte(value_2)) => {
        let Ok(()) = self.byte(*value_2);

        Ok(WriteStep::Wrote)
      }
      ('b', Value::Truth(value_3)) => self.check_truth(value_3),
      ('n', Value::Signed16(value_4)) => self.write_aligned(Edge::Two, &value_4.to_le_bytes()),
      ('q', Value::Unsigned16(value_5)) => self.write_aligned(Edge::Two, &value_5.to_le_bytes()),
      ('i', Value::Signed32(value_6)) => self.write_aligned(Edge::Four, &value_6.to_le_bytes()),
      ('u', Value::Unsigned32(value_7)) | ('h', Value::Unsigned32(value_7)) => {
        self.write_aligned(Edge::Four, &value_7.to_le_bytes())
      }
      ('x', Value::Signed64(value_8)) => self.write_aligned(Edge::Eight, &value_8.to_le_bytes()),
      ('t', Value::Unsigned64(value_9)) => {
        self.write_aligned(Edge::Eight, &value_9.to_le_bytes())
      }
      ('d', Value::Fraction(value_10)) => {
        self.write_aligned(Edge::Eight, &value_10.to_le_bytes())
      }
      ('s', Value::Word(value_11)) | ('o', Value::Path(value_11)) => {
        self.word(value_11)?;

        Ok(WriteStep::Wrote)
      }
      ('g', Value::Shape(value_12)) => {
        let Ok(()) = self.shape(value_12);

        Ok(WriteStep::Wrote)
      }
      ('a', Value::List(held)) => self.list(shape, held),
      ('(', Value::Group(held)) => self.group(shape, held, ')'),
      ('{', Value::Group(held)) => self.group(shape, held, '}'),
      (
        'v',
        Value::Variant {
          shape: shape_2,
          value: value_13,
        },
      ) => {
        let Ok(()) = self.shape(shape_2);
        let Ok(walking) = Walk::over(shape_2);
        let items = std::slice::from_ref(value_13.as_ref()).iter();

        Ok(WriteStep::Opened(Writes {
          frame: WriteFrame::Variant,
          walking,
          items,
        }))
      }
      (head_2, _value) => Err(Error::Mismatched(head_2)),
    }
  }

  fn check_truth<'v>(&mut self, value_3: &Truth) -> Result<WriteStep<'v>, Error> {
    self.unsigned32(match value_3 {
      Truth::Yes => 1,
      Truth::No => 0,
    })?;

    Ok(WriteStep::Wrote)
  }

  fn write_aligned<'v>(&mut self, edge: Edge, bytes: &[u8]) -> Result<WriteStep<'v>, Error> {
    self.pad(edge)?;
    self.bytes.extend_from_slice(bytes);

    Ok(WriteStep::Wrote)
  }

  fn list<'v>(&mut self, shape: &mut Walk, held: &'v [Value]) -> Result<WriteStep<'v>, Error> {
    let element = shape.clone();

    onward(shape)?;

    let head = element.clone().head()?;
    let edge = edge(head)?;

    self.pad(Edge::Four)?;

    let Ok(length_at) = fitted::<_, u32>(self.bytes.len());

    self.bytes.extend_from_slice(&0u32.to_le_bytes());
    self.pad(edge)?;

    let Ok(from) = fitted::<_, u32>(self.bytes.len());
    let frame = WriteFrame::List {
      element,
      length: Length {
        at: length_at,
        from,
      },
    };

    Ok(WriteStep::Opened(Writes {
      frame,
      walking: shape.clone(),
      items: held.iter(),
    }))
  }

  fn counted(&mut self, length: Length) -> Result<(), Error> {
    let Length {
      at: length_at,
      from,
    } = length;
    let written = u32::try_from(self.bytes.len()).map_err(|_| Error::ArrayTooLarge)?;
    let many = written.checked_sub(from).ok_or(Error::Short)?;

    match ::core::cmp::PartialOrd::partial_cmp(&(many), &(MAX_ARRAY_BYTES)) {
      Some(::core::cmp::Ordering::Greater) => return Err(Error::ArrayTooLarge),
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    let Ok(at) = index(length_at);
    let room = self
      .bytes
      .get_mut(at..)
      .and_then(<[_]>::first_chunk_mut::<4>)
      .ok_or(Error::Short)?;

    *room = many.to_le_bytes();

    Ok(())
  }

  fn group<'v>(
    &mut self,
    shape: &mut Walk,
    held: &'v [Value],
    close: char,
  ) -> Result<WriteStep<'v>, Error> {
    self.pad(Edge::Eight)?;

    let frame = WriteFrame::Group { close };

    Ok(WriteStep::Opened(Writes {
      frame,
      walking: shape.clone(),
      items: held.iter(),
    }))
  }
}

fn next_item<'v>(items: &mut std::slice::Iter<'v, Value>) -> Result<&'v Value, Error> {
  match items.next() {
    Some(value) => Ok(value),
    None => Err(Error::Short),
  }
}

#[derive(Clone, Debug)]
enum WriteFrame {
  Body,
  List { element: Walk, length: Length },
  Group { close: char },
  Variant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Length {
  at: u32,
  from: u32,
}

struct Writes<'v> {
  frame: WriteFrame,
  walking: Walk,
  items: std::slice::Iter<'v, Value>,
}

enum WriteStep<'v> {
  Opened(Writes<'v>),
  Wrote,
  Closed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Finished {
  Whole,
  Part,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Whom<'a> {
  pub to: &'a str,
  pub at: &'a str,
  pub on: &'a str,
  pub calling: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Signal<'a> {
  pub at: &'a str,
  pub on: &'a str,
  pub name: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ErrorName<'a>(pub &'a str);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValidationError {
  Failed,
  UnknownMethod,
  UnknownInterface,
  UnknownProperty,
  PropertyReadOnly,
  InvalidArgs,
}

impl ValidationError {
  pub fn error_name(self) -> Result<&'static str, Never> {
    Ok(match self {
      ValidationError::Failed => "org.freedesktop.DBus.Error.Failed",
      ValidationError::UnknownMethod => "org.freedesktop.DBus.Error.UnknownMethod",
      ValidationError::UnknownInterface => "org.freedesktop.DBus.Error.UnknownInterface",
      ValidationError::UnknownProperty => "org.freedesktop.DBus.Error.UnknownProperty",
      ValidationError::PropertyReadOnly => "org.freedesktop.DBus.Error.PropertyReadOnly",
      ValidationError::InvalidArgs => "org.freedesktop.DBus.Error.InvalidArgs",
    })
  }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
  pub kind: Kind,
  pub serial: u32,
  pub reply_to: Option<u32>,
  pub path: Option<String>,
  pub interface: Option<String>,
  pub member: Option<String>,
  pub fault: Option<String>,
  pub destination: Option<String>,
  pub sender: Option<String>,
  pub shape: String,
  pub values: Vec<Value>,
}

impl Message {
  pub fn call(whom: &Whom<'_>) -> Result<Message, Never> {
    Ok(Message {
      kind: Kind::Call,
      destination: Some(whom.to.to_string()),
      path: Some(whom.at.to_string()),
      interface: Some(whom.on.to_string()),
      member: Some(whom.calling.to_string()),
      ..Message::default()
    })
  }

  pub fn signal(signal: &Signal<'_>) -> Result<Message, Never> {
    Ok(Message {
      kind: Kind::Signal,
      path: Some(signal.at.to_string()),
      interface: Some(signal.on.to_string()),
      member: Some(signal.name.to_string()),
      ..Message::default()
    })
  }

  pub fn answering(&self) -> Result<Message, Never> {
    Ok(Message {
      kind: Kind::Answer,
      reply_to: Some(self.serial),
      destination: self.sender.clone(),
      ..Message::default()
    })
  }

  pub fn complaining(&self, complaint: ValidationError, why: &str) -> Result<Message, Never> {
    let Ok(named) = complaint.error_name();

    self.failing(ErrorName(named), why)
  }

  pub fn failing(&self, named: ErrorName<'_>, why: &str) -> Result<Message, Never> {
    let Ok(value) = Value::word(why);

    Ok(Message {
      kind: Kind::ErrorReply,
      reply_to: Some(self.serial),
      destination: self.sender.clone(),
      fault: Some(named.0.to_string()),
      shape: "s".to_string(),
      values: vec![value],
      ..Message::default()
    })
  }

  pub fn carrying(mut self, shape: &str, values: Vec<Value>) -> Result<Message, Never> {
    self.shape = shape.to_string();
    self.values = values;

    Ok(self)
  }

  pub fn bytes(&self, serial: u32) -> Result<Vec<u8>, Error> {
    let Ok(mut body) = Writing::new();

    body.values(&self.shape, &self.values)?;

    let length = u32::try_from(body.bytes.len()).map_err(|_| Error::MessageTooLarge)?;
    let Ok(kind) = self.kind.code();

    let Ok(mut whole) = Writing::new();
    let Ok(()) = whole.byte(LITTLE);
    let Ok(()) = whole.byte(kind);
    let Ok(()) = whole.byte(NUL);
    let Ok(()) = whole.byte(VERSION);

    whole.unsigned32(length)?;
    whole.unsigned32(serial)?;

    let mut fields: Vec<Value> = Vec::new();

    for (field, value) in [
      (Field::Path, &self.path),
      (Field::Interface, &self.interface),
      (Field::Member, &self.member),
      (Field::FaultName, &self.fault),
      (Field::Destination, &self.destination),
      (Field::Sender, &self.sender),
    ] {
      let value_3 = match value {
        Some(value_2) => value_2,
        None => continue,
      };

      let Ok(code) = field.code();

      let shape = match field {
        Field::Path => "o",
        Field::Interface | Field::Member | Field::FaultName => "s",
        Field::Destination | Field::Sender => "s",
        Field::ReplyTo | Field::Shape => "s",
      };

      let carried = match field {
        Field::Path => Value::Path(value_3.to_string()),
        Field::Interface
        | Field::Member
        | Field::FaultName
        | Field::Destination
        | Field::Sender
        | Field::ReplyTo
        | Field::Shape => Value::Word(value_3.to_string()),
      };

      let Ok(held) = Value::variant(shape, carried);

      fields.push(Value::Group(vec![Value::Byte(code), held]));
    }

    match self.reply_to {
      Some(serial_2) => {
        let Ok(code) = Field::ReplyTo.code();
        let Ok(held) = Value::variant("u", Value::Unsigned32(serial_2));

        fields.push(Value::Group(vec![Value::Byte(code), held]));
      }
      None => {}
    }

    match self.shape.len() {
      0 => {}
      1.. => {
        let Ok(code) = Field::Shape.code();
        let Ok(held) = Value::variant("g", Value::Shape(self.shape.clone()));

        fields.push(Value::Group(vec![Value::Byte(code), held]));
      }
    }

    whole.values("a(yv)", &[Value::List(fields)])?;
    whole.pad(Edge::Eight)?;

    let Ok(limit) = index(MAX_MESSAGE_BYTES);

    match ::core::cmp::PartialOrd::partial_cmp(
      &(whole.bytes.len().within_limits_add(body.bytes.len())),
      &(limit),
    ) {
      Some(::core::cmp::Ordering::Greater) => return Err(Error::MessageTooLarge),
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    whole.bytes.extend_from_slice(&body.bytes);

    Ok(whole.bytes)
  }
}

pub fn length(bytes: &[u8]) -> Result<u32, Error> {
  let (mut reading, body) = length_reading(bytes)?;
  let to = length_to(&mut reading)?;
  let aligned = to
    .checked_next_multiple_of(8)
    .ok_or(Error::MessageTooLarge)?;

  match aligned.checked_add(body) {
    Some(whole @ 0..=MAX_MESSAGE_BYTES) => Ok(whole),
    Some(_) | None => Err(Error::MessageTooLarge),
  }
}

fn length_reading(bytes: &[u8]) -> Result<(Reading<'_>, u32), Error> {
  let order = order(bytes)?;
  let mut reading = Reading {
    bytes,
    at: 4,
    order,
  };
  let body = reading.unsigned32()?;
  Ok((reading, body))
}

fn length_to(reading: &mut Reading<'_>) -> Result<u32, Error> {
  let _serial = reading.unsigned32()?;
  let fields = reading.unsigned32()?;

  match ::core::cmp::PartialOrd::partial_cmp(&(fields), &(MAX_ARRAY_BYTES)) {
    Some(::core::cmp::Ordering::Greater) => return Err(Error::ArrayTooLarge),
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
  }

  HEAD.checked_add(fields).ok_or(Error::MessageTooLarge)
}

fn order(bytes: &[u8]) -> Result<Order, Error> {
  let mark = match bytes.first() {
    Some(mark) => *mark,
    None => return Err(Error::Short),
  };

  let Ok(order) = Order::marked(mark);

  match order {
    Some(order_2) => Ok(order_2),
    None => Err(Error::Order(mark)),
  }
}

pub fn read(bytes: &[u8]) -> Result<Message, Error> {
  let order = order(bytes)?;

  let code = match bytes.get(1) {
    Some(code) => *code,
    None => return Err(Error::Short),
  };

  let version = match bytes.get(3) {
    Some(version) => *version,
    None => return Err(Error::Short),
  };

  (version == VERSION)
    .then_some(())
    .ok_or(Error::Version(version))?;

  let Ok(kind) = Kind::of(code);

  let kind_3 = match kind {
    Some(kind_2) => kind_2,
    None => return Err(Error::Kind(code)),
  };

  let whole = length(bytes)?;
  let Ok(size) = index(whole);
  let frame = bytes.get(..size).ok_or(Error::Short)?;

  let mut reading = Reading {
    bytes: frame,
    at: 4,
    order,
  };
  let _body = reading.unsigned32()?;
  let serial = reading.unsigned32()?;
  let fields = reading.values("a(yv)")?;

  let mut message = Message {
    kind: kind_3,
    serial,
    ..Message::default()
  };

  for held in fields {
    let held_3 = match held {
      Value::List(held_2) => held_2,
      Value::Byte(_)
      | Value::Truth(_)
      | Value::Signed16(_)
      | Value::Unsigned16(_)
      | Value::Signed32(_)
      | Value::Unsigned32(_)
      | Value::Signed64(_)
      | Value::Unsigned64(_)
      | Value::Fraction(_)
      | Value::Word(_)
      | Value::Path(_)
      | Value::Shape(_)
      | Value::Group(_)
      | Value::Variant { .. } => return Err(Error::Mismatched('a')),
    };

    for one in held_3 {
      let Ok(()) = apply_header_field(&mut message, &one);
    }
  }

  reading.onto(Edge::Eight)?;

  let shape = message.shape.clone();

  let values = reading.values(&shape)?;

  message.values = values;

  Ok(message)
}

fn apply_header_field(message: &mut Message, one: &Value) -> Result<(), Never> {
  let held = match one {
    Value::Group(held) => held,
    Value::Byte(_)
    | Value::Truth(_)
    | Value::Signed16(_)
    | Value::Unsigned16(_)
    | Value::Signed32(_)
    | Value::Unsigned32(_)
    | Value::Signed64(_)
    | Value::Unsigned64(_)
    | Value::Fraction(_)
    | Value::Word(_)
    | Value::Path(_)
    | Value::Shape(_)
    | Value::List(_)
    | Value::Variant { .. } => return Ok(()),
  };

  let code = match held.first() {
    Some(Value::Byte(code)) => *code,
    Some(_) | None => return Ok(()),
  };

  let value = match held.get(1) {
    Some(value) => value,
    None => return Ok(()),
  };

  let Ok(field) = Field::of(code);

  let field_3 = match field {
    Some(field_2) => field_2,
    None => return Ok(()),
  };

  let Ok(text) = value.text();
  let word = text.map(str::to_string);

  match field_3 {
    Field::Path => message.path = word,
    Field::Interface => message.interface = word,
    Field::Member => message.member = word,
    Field::FaultName => message.fault = word,
    Field::Destination => message.destination = word,
    Field::Sender => message.sender = word,
    Field::Shape => {
      message.shape = match word {
        Some(word_2) => word_2,
        None => String::new(),
      }
    }

    Field::ReplyTo => {
      let Ok(()) = apply_reply_to(message, value);
    }
  }

  Ok(())
}

fn apply_reply_to(message: &mut Message, value: &Value) -> Result<(), Never> {
  let Ok(counted) = value.counted();

  message.reply_to = match counted {
    Some(counted_2) => match u32::try_from(counted_2) {
      Ok(serial) => Some(serial),
      Err(_too_large) => None,
    },
    None => None,
  };
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  type Failure = Box<dyn std::error::Error>;

  fn notifying() -> Result<Message, Never> {
    let Ok(call) = Message::call(&Whom {
      to: "org.freedesktop.Notifications",
      at: "/org/freedesktop/Notifications",
      on: "org.freedesktop.Notifications",
      calling: "Notify",
    });

    let hints = Value::List(vec![Value::Group(vec![
      Value::Word("urgency".to_string()),
      Value::Variant {
        shape: "y".to_string(),
        value: Box::new(Value::Byte(2)),
      },
    ])]);

    let Ok(call_2) = call.carrying(
      "susssasa{sv}i",
      vec![
        Value::Word("Console".to_string()),
        Value::Unsigned32(0),
        Value::Word(String::new()),
        Value::Word("Notifications fell over".to_string()),
        Value::Word("console-notify.service stopped".to_string()),
        Value::List(Vec::new()),
        hints,
        Value::Signed32(0),
      ],
    );

    Ok(call_2)
  }

  #[test]
  fn a_message_written_here_is_read_back_as_itself() -> Result<(), Error> {
    let Ok(call) = notifying();
    let bytes = call.bytes(7)?;
    let heard = read(&bytes)?;

    assert_eq!(heard.kind, Kind::Call);
    assert_eq!(heard.serial, 7);
    assert_eq!(heard.member.as_deref(), Some("Notify"));
    assert_eq!(
      heard.path.as_deref(),
      Some("/org/freedesktop/Notifications")
    );
    assert_eq!(heard.shape, "susssasa{sv}i");
    assert_eq!(heard.values, call.values);

    Ok(())
  }

  #[test]
  fn the_length_in_the_head_is_the_length_of_the_whole_message() -> Result<(), Failure> {
    let signal = Signal {
      at: "/a",
      on: "b.c",
      name: "D",
    };
    let Ok(notifying) = notifying();
    let Ok(signalling) = Message::signal(&signal);

    for message in [notifying, signalling] {
      let bytes = message.bytes(3)?;
      let whole = u32::try_from(bytes.len())?;

      assert_eq!(length(&bytes), Ok(whole));
    }

    Ok(())
  }

  #[test]
  fn a_body_starts_at_a_multiple_of_eight() -> Result<(), Failure> {
    let Ok(message) = notifying();
    let bytes = message.bytes(1)?;
    let fields = bytes
      .get(12..16)
      .and_then(|four| four.first_chunk::<4>())
      .ok_or("a head")?;
    let body = HEAD.within_limits_add(u32::from_le_bytes(*fields));
    let whole = u32::try_from(bytes.len())?;
    let Ok(mut counting) = Writing::new();

    counting.values("susssasa{sv}i", &message.values)?;

    let counted = u32::try_from(counting.bytes.len())?;

    assert_eq!(length(&bytes), Ok(whole));
    assert!(body <= whole);
    assert_eq!(whole.checked_sub(body.next_multiple_of(8)), Some(counted));

    Ok(())
  }

  #[test]
  fn a_string_carries_its_length_and_its_nul() -> Result<(), Error> {
    let Ok(mut writing) = Writing::new();

    writing.values("s", &[Value::Word("ok".to_string())])?;

    assert_eq!(writing.bytes, vec![2, 0, 0, 0, b'o', b'k', 0]);

    Ok(())
  }

  #[test]
  fn a_number_after_a_byte_is_padded_out_to_its_own_width() -> Result<(), Error> {
    let Ok(mut writing) = Writing::new();

    writing.values("yu", &[Value::Byte(1), Value::Unsigned32(2)])?;

    assert_eq!(writing.bytes, vec![1, 0, 0, 0, 2, 0, 0, 0]);

    Ok(())
  }

  #[test]
  fn a_structure_after_a_byte_starts_eight_along() -> Result<(), Error> {
    let Ok(mut writing) = Writing::new();
    let group = Value::Group(vec![Value::Byte(9)]);

    writing.values("y(y)", &[Value::Byte(1), group])?;

    assert_eq!(writing.bytes, vec![1, 0, 0, 0, 0, 0, 0, 0, 9]);

    Ok(())
  }

  #[test]
  fn an_empty_list_is_a_length_of_nothing() -> Result<(), Error> {
    let Ok(mut writing) = Writing::new();

    writing.values("as", &[Value::List(Vec::new())])?;

    assert_eq!(writing.bytes, vec![0, 0, 0, 0]);

    Ok(())
  }

  #[test]
  fn a_list_says_how_long_its_contents_are_and_not_how_many_there_are() -> Result<(), Error> {
    let Ok(mut writing) = Writing::new();
    let held = Value::List(vec![Value::Unsigned32(1), Value::Unsigned32(2)]);

    writing.values("au", &[held])?;

    assert_eq!(writing.bytes, vec![8, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]);

    Ok(())
  }

  #[test]
  fn a_list_of_structures_is_padded_before_the_first_one_is_written() -> Result<(), Error> {
    let Ok(mut writing) = Writing::new();
    let held = Value::List(vec![Value::Group(vec![Value::Byte(7)])]);

    writing.values("a(y)", &[held])?;

    assert_eq!(writing.bytes, vec![1, 0, 0, 0, 0, 0, 0, 0, 7]);

    Ok(())
  }

  #[test]
  fn a_variant_carries_the_shape_of_what_is_in_it() -> Result<(), Error> {
    let Ok(mut writing) = Writing::new();
    let held = Value::Variant {
      shape: "u".to_string(),
      value: Box::new(Value::Unsigned32(5)),
    };

    writing.values("v", std::slice::from_ref(&held))?;

    assert_eq!(writing.bytes, vec![1, b'u', 0, 0, 5, 0, 0, 0]);

    let mut reading = Reading {
      bytes: &writing.bytes,
      at: 0,
      order: Order::Little,
    };

    assert_eq!(reading.values("v"), Ok(vec![held]));

    Ok(())
  }

  #[test]
  fn a_hint_this_knows_nothing_about_is_walked_past_rather_than_stopping_the_message()
  -> Result<(), Error> {
    let Ok(mut writing) = Writing::new();
    let odd = Value::Variant {
      shape: "(iiii)".to_string(),
      value: Box::new(Value::Group(vec![
        Value::Signed32(1),
        Value::Signed32(2),
        Value::Signed32(3),
        Value::Signed32(4),
      ])),
    };
    let hints = Value::List(vec![
      Value::Group(vec![Value::Word("color".to_string()), odd]),
      Value::Group(vec![
        Value::Word("value".to_string()),
        Value::Variant {
          shape: "i".to_string(),
          value: Box::new(Value::Signed32(40)),
        },
      ]),
    ]);

    writing.values("a{sv}", std::slice::from_ref(&hints))?;

    let mut reading = Reading {
      bytes: &writing.bytes,
      at: 0,
      order: Order::Little,
    };

    assert_eq!(reading.values("a{sv}"), Ok(vec![hints]));

    Ok(())
  }

  #[test]
  fn the_same_message_read_the_other_way_round_is_the_same_message() -> Result<(), Failure> {
    let Ok(message) = notifying();
    let little = message.bytes(11)?;
    check_little(&little)
  }

  #[cfg(test)]
  fn check_little(little: &[u8]) -> Result<(), Failure> {
    let (start, mut rest) = little.split_first_chunk::<4>().ok_or("a head")?;
    let (_little, kept) = start.split_first().ok_or("a byte order")?;
    let mut big = vec![BIG];

    big.extend_from_slice(kept);

    for _field in ["body", "serial", "fields"] {
      let (word, after) = rest.split_first_chunk::<4>().ok_or("a head")?;

      big.extend(u32::from_le_bytes(*word).to_be_bytes());
      rest = after;
    }

    big.extend_from_slice(rest);

    let whole = u32::try_from(big.len())?;

    assert_eq!(length(&big), Ok(whole));

    Ok(())
  }

  #[test]
  fn a_signature_with_nothing_written_for_it_says_which_letter() {
    let mut reading = Reading {
      bytes: &[0, 0, 0, 0],
      at: 0,
      order: Order::Little,
    };

    assert_eq!(reading.values("Z"), Err(Error::Shape('Z')));
  }

  #[test]
  fn a_message_that_stops_in_the_middle_says_so_rather_than_answering() -> Result<(), Failure> {
    let Ok(message) = notifying();
    let bytes = message.bytes(1)?;

    for many in [1_u32, 5, 16, 40] {
      let Ok(size) = console_core_number_conversion::index(many);
      let part = bytes.get(..size).ok_or("a message longer than that")?;

      assert_eq!(read(part), Err(Error::Short), "{many}");
    }

    Ok(())
  }

  #[test]
  fn a_reply_says_what_it_is_replying_to() -> Result<(), Error> {
    let Ok(call) = notifying();
    let Ok(answer) = call.answering();
    let Ok(answer_2) = answer.carrying("u", vec![Value::Unsigned32(4)]);
    let bytes = answer_2.bytes(2)?;
    let heard = read(&bytes)?;

    assert_eq!(heard.kind, Kind::Answer);
    assert_eq!(heard.reply_to, Some(call.serial));
    assert_eq!(heard.values, vec![Value::Unsigned32(4)]);

    Ok(())
  }

  #[test]
  fn a_complaint_carries_a_name_and_a_sentence() -> Result<(), Error> {
    let Ok(call) = notifying();
    let Ok(fault) = call.complaining(ValidationError::Failed, "no");
    let bytes = fault.bytes(2)?;
    let heard = read(&bytes)?;

    assert_eq!(heard.kind, Kind::ErrorReply);
    assert_eq!(
      heard.fault.as_deref(),
      Some("org.freedesktop.DBus.Error.Failed")
    );
    assert_eq!(heard.values, vec![Value::Word("no".to_string())]);

    Ok(())
  }
}
