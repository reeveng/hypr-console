//! Packs the Adobe Glyph List into the trie read by `ps::agl`.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_schema::Text;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::io;

use console_core_font_reading::Presence;
use console_core_never::Never;
use console_core_number_conversion::index;

type Failure = Box<dyn std::error::Error>;

#[derive(Clone, Copy)]
struct NodeIndex(u32);

impl NodeIndex {
  const ROOT: Self = Self(0);
}

#[derive(Default)]
struct Node {
  letters: Vec<u8>,
  value: Option<u16>,
  children: BTreeMap<u8, NodeIndex>,
  offset: u16,
}

struct Trie {
  nodes: Vec<Node>,
}

impl Trie {
  fn new() -> Result<Self, Never> {
    Ok(Self {
      nodes: vec![Node::default()],
    })
  }

  fn node(&self, NodeIndex(position): NodeIndex) -> io::Result<&Node> {
    let Ok(slot) = index(position);
    self
      .nodes
      .get(slot)
      .ok_or_else(|| io::Error::other("invalid glyph trie node"))
  }

  fn node_mut(&mut self, NodeIndex(position): NodeIndex) -> io::Result<&mut Node> {
    let Ok(slot) = index(position);
    self
      .nodes
      .get_mut(slot)
      .ok_or_else(|| io::Error::other("invalid glyph trie node"))
  }

  fn insert(&mut self, name: &[u8], value: u16) -> Result<(), Failure> {
    let mut current = NodeIndex::ROOT;

    for &letter in name {
      self.insert_for_letter(&mut current, letter)?;
    }

    let terminal = self.node_mut(current)?;
    terminal.value = Some(value);

    Ok(())
  }

  fn insert_for_letter(&mut self, current: &mut NodeIndex, letter: u8) -> Result<(), Failure> {
    let parent = self.node(*current)?;
    *current = match parent.children.get(&letter) {
      Some(&child) => child,
      None => {
        let position = u32::try_from(self.nodes.len())?;
        let child = NodeIndex(position);
        self.nodes.push(Node {
          letters: vec![letter],
          ..Node::default()
        });
        let parent_node = self.node_mut(*current)?;
        let _ = parent_node.children.insert(letter, child);
        child
      }
    };
    Ok(())
  }

  fn compress(&mut self) -> Result<(), Failure> {
    let count = u32::try_from(self.nodes.len())?;

    for position in (1..count).rev() {
      let parent_key = NodeIndex(position);
      let parent = self.node(parent_key)?;
      let Ok(child_key) = Self::compress_child_key(parent);

      match child_key {
        Some((_, &key)) => {
          self.compress_for_key(parent_key, key)?;
        }
        None => {}
      }
    }

    Ok(())
  }

  fn compress_child_key(parent: &Node) -> Result<Option<(&u8, &NodeIndex)>, Never> {
    Ok(match (&parent.value, parent.children.len()) {
      (None, 1) => parent.children.first_key_value(),
      _ => None,
    })
  }

  fn compress_for_key(&mut self, parent_key: NodeIndex, key: NodeIndex) -> Result<(), Failure> {
    let child_node = self.node_mut(key)?;
    let child = std::mem::take(child_node);
    let parent_node = self.node_mut(parent_key)?;
    parent_node.letters.extend(child.letters);
    parent_node.value = child.value;
    parent_node.children = child.children;
    Ok(())
  }

  fn locate(&mut self) -> Result<Vec<NodeIndex>, Failure> {
    let mut seen = Vec::new();
    let mut pending = vec![NodeIndex::ROOT];
    let mut offset: u32 = 0;
    let count = u32::try_from(self.nodes.len())?;

    for _entry in 0..count {
      let next = match pending.pop() {
        Some(entry) => entry,
        None => break,
      };
      let node = self.node_mut(next)?;
      let (letters, children) = Self::locate_letters(offset, node)?;
      let Ok(value) = Self::locate_node(node);
      offset = offset
        .within_limits_add(letters.max(1))
        .within_limits_add(1)
        .within_limits_add(value)
        .within_limits_add(children.within_limits_multiply(2));

      seen.push(next);
      pending.extend(node.children.values().copied().rev());
    }

    Ok(seen)
  }

  fn locate_letters(offset: u32, node: &mut Node) -> Result<(u32, u32), Failure> {
    let encoded_offset = u16::try_from(offset)?;
    node.offset = encoded_offset;
    let letters = u32::try_from(node.letters.len())?;
    let children = u32::try_from(node.children.len())?;
    Ok((letters, children))
  }

  fn locate_node(node: &mut Node) -> Result<u32, Never> {
    Ok(match Presence::from(node.value.is_some()) {
      Presence::Present => 2,
      Presence::Absent => 0,
    })
  }

  fn emit(&self, ordered: &[NodeIndex]) -> Result<Vec<u8>, Failure> {
    let mut out = Vec::new();

    for &key in ordered {
      let node = self.node(key)?;
      let position = u32::try_from(out.len())?;

      let count = Self::emit_key(&mut out, node, position)?;

      self.emit_on_key(&mut out, node, count)?;
    }

    Ok(out)
  }

  fn emit_key(out: &mut Vec<u8>, node: &Node, position: u32) -> Result<u8, Failure> {
    match position.cmp(&u32::from(node.offset)) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        return Err(Failure::from(io::Error::new(
          io::ErrorKind::InvalidData,
          "glyph trie offset mismatch",
        )));
      }
    }

    match node.letters.split_last() {
      Some((&last, prefix)) => {
        out.extend(prefix.iter().map(|letter| letter | 0x80));
        out.push(last);
      }
      None => out.push(0),
    }

    let count = u8::try_from(node.children.len())?;
    Ok(count)
  }

  fn emit_on_key(&self, out: &mut Vec<u8>, node: &Node, count: u8) -> Result<(), Failure> {
    match node.value {
      Some(value) => {
        out.push(count | 0x80);
        out.extend(value.to_be_bytes());
      }
      None => out.push(count),
    }

    for &child_key in node.children.values() {
      let child = self.node(child_key)?;
      out.extend(child.offset.to_be_bytes());
    }

    Ok(())
  }
}

struct InvalidGlyphName;

const GLYPH_NAME: Text<InvalidGlyphName> = Text(|name| match name.len() {
  0 => Err(InvalidGlyphName),
  1.. => name.bytes().try_for_each(|byte| match byte {
    b'!'..=b'~' => Ok(()),
    _other => Err(InvalidGlyphName),
  }),
});

fn generate(glyphs: &str) -> Result<String, Failure> {
  let Ok(mut trie) = Trie::new();
  let mut multis = BTreeMap::new();
  let mut max_length = 0_u32;

  for line in glyphs.lines() {
    match line.as_bytes() {
      [] | [b'#', ..] => continue,
      _entry => {}
    }

    let (name, points) = line.split_once(';').ok_or("missing glyph-list separator")?;
    GLYPH_NAME
      .validate_str(name)
      .map_err(|InvalidGlyphName| Failure::from(format!("invalid glyph name {name:?}")))?;

    let length = u32::try_from(name.len())?;
    max_length = max_length.max(length);
    let parsed = points
      .split_ascii_whitespace()
      .map(|point| u16::from_str_radix(point, 16))
      .collect::<Result<Vec<_>, _>>()?;

    match parsed.as_slice() {
      [] => return Err(Failure::from(format!("missing code points for {name}"))),
      [value] => trie.insert(name.as_bytes(), *value)?,
      _ => {
        multis.insert(name, points);
      }
    }
  }

  trie.compress()?;
  let ordered = trie.locate()?;
  let bytes = trie.emit(&ordered)?;
  let size = u32::try_from(bytes.len())?;

  let mut output = String::new();
  writeln!(
    output,
    "pub const MAX_NAME_LEN: ::console_core_application_programming_interface_compatibility::NativeSize = {};",
    max_length.within_limits_add(1)
  )?;
  writeln!(
    output,
    "\n#[rustfmt::skip]\nstatic AGL_TRIE: [u8; {size}] = ["
  )?;

  for line in bytes.chunks(32) {
    output.push_str("   ");

    for byte in line {
      write!(output, " {byte:3},")?;
    }

    output.push('\n');
  }

  writeln!(
    output,
    "];\n\n#[rustfmt::skip]\nstatic AGL_MULTIS: [(&str, &[u16]); {}] = [",
    multis.len()
  )?;

  for (name, points) in multis {
    let literals = points
      .split_ascii_whitespace()
      .map(|point| format!("0x{point}"))
      .collect::<Vec<_>>();
    writeln!(output, "    ({name:?}, &[{}]),", literals.join(", "))?;
  }

  writeln!(output, "];")?;
  Ok(output)
}

fn main() -> Result<(), Failure> {
  let mut args = std::env::args_os().skip(1);
  let source = args.next();

  (!(args.next().is_some()))
    .then_some(())
    .ok_or_else(|| Failure::from("usage: generate_agl [glyphlist.txt]"))?;

  let glyphs = match source {
    Some(path) => console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(path),
    )?,
    None => include_str!("../data/glyphlist.txt").to_string(),
  };
  main_with_glyphs(&glyphs)
}

fn main_with_glyphs(glyphs: &str) -> Result<(), Failure> {
  let packed = generate(glyphs)?;
  io::Write::write_all(&mut io::stdout().lock(), packed.as_bytes())?;
  Ok(())
}
