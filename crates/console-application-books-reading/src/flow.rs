//! A chapter, as the paragraphs a page is made of.
//!
//! What a chapter's markup says about how it looks is a stylesheet's worth of
//! decisions -- a face, a margin, an indent, a drop capital -- and on a screen
//! held at arm's length every one of them is either what this reader already
//! does or something it does not want. What the markup says about what the
//! chapter *is* comes to three things: a heading, a paragraph, and a picture
//! standing on its own. So that is what is kept.
//!
//! A paragraph ends where a block ends, whichever block it was: a `p`, a `div`,
//! a list item, a heading. Words outside any block -- which a chapter written
//! by hand has plenty of -- are a paragraph of their own rather than lost. Runs
//! of white space are one space, because in markup a line break is where the
//! author's editor wrapped rather than where the author meant one, and a `br`
//! is the line break that was meant. What is inside the head, a script or a
//! style is not the chapter at all.
//!
//! A picture is named by the path the markup gives, which is relative to the
//! chapter; [`resolved`] turns it into the name the book's zip knows it by.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_markup_tokens::Token;
use console_core_never::Never;

pub use console_core_electronic_publication_files::{Relative, resolve};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
  Heading(String),
  Paragraph(String),
  Picture(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Element {
  Block,
  Heading,
  Hidden,
  Inline(Inline),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Inline {
  Break,
  Picture,
  Text,
}

fn element(name: &str) -> Result<Element, Never> {
  Ok(match name {
    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Element::Heading,
    "p" | "div" | "li" | "blockquote" | "section" | "article" | "tr" | "dt" | "dd" | "pre"
    | "figure" | "figcaption" | "td" | "th" | "aside" | "header" | "footer" | "hr" | "table"
    | "ul" | "ol" | "body" => Element::Block,
    "head" | "script" | "style" | "title" => Element::Hidden,
    _ => {
      let Ok(content) = inline(name);
      Element::Inline(content)
    }
  })
}

fn inline(name: &str) -> Result<Inline, Never> {
  Ok(match name {
    "br" => Inline::Break,
    "img" | "image" => Inline::Picture,
    _ => Inline::Text,
  })
}

#[derive(Debug, Default)]
struct BlockBuilder {
  contents: String,
  heading: u32,
  hidden: u32,
  blocks: Vec<Block>,
}

impl BlockBuilder {
  fn text(&mut self, words: &str) -> Result<(), Never> {
    match self.hidden {
      0 => {}
      _ => return Ok(()),
    }

    for letter in words.chars() {
      let Ok(()) = self.text_for_letter(letter);
    }

    Ok(())
  }

  fn text_for_letter(&mut self, letter: char) -> Result<(), Never> {
    match (
      (letter.is_whitespace(), letter != '\u{a0}') == (true, true),
      matches!(self.contents.as_bytes().last(), None | Some(b' ' | b'\n')),
    ) {
      (true, true) => {}
      (true, false) => self.contents.push(' '),
      (false, _) => self.contents.push(letter),
    }

    Ok(())
  }

  fn line_break(&mut self) -> Result<(), Never> {
    let kept = self.contents.trim_end_matches(' ').to_string();

    self.contents = kept;

    match self.contents.len() {
      0 => {}
      1.. => self.contents.push('\n'),
    }

    Ok(())
  }

  fn end_block(&mut self) -> Result<(), Never> {
    let text = self.contents.trim().to_string();

    self.contents.clear();

    match (text.is_empty(), self.heading) {
      (true, _) => {}
      (false, 0) => self.blocks.push(Block::Paragraph(text)),
      (false, _) => self.blocks.push(Block::Heading(text)),
    }

    Ok(())
  }

  fn start_tag(&mut self, name: &str, attributes: &[(String, String)]) -> Result<(), Never> {
    let Ok(element) = element(name);

    match element {
      Element::Heading => {
        let Ok(()) = self.end_block();

        self.heading = self.heading.within_limits_add(1);
      }
      Element::Block => {
        let Ok(()) = self.end_block();
      }
      Element::Hidden => self.hidden = self.hidden.within_limits_add(1),
      Element::Inline(content) => return self.start_inline(content, attributes),
    }

    Ok(())
  }

  fn start_inline(
    &mut self,
    content: Inline,
    attributes: &[(String, String)],
  ) -> Result<(), Never> {
    match content {
      Inline::Break => self.line_break(),
      Inline::Picture => self.start_tag_for_picture(attributes),
      Inline::Text => Ok(()),
    }
  }

  fn start_tag_for_picture(&mut self, attributes: &[(String, String)]) -> Result<(), Never> {
    let Ok(source) = console_core_markup_tokens::attribute(attributes, "src");
    let Ok(linked) = console_core_markup_tokens::attribute(attributes, "href");

    match (source.or(linked), self.hidden) {
      (Some(named), 0) => {
        let Ok(()) = self.end_block();

        self.blocks.push(Block::Picture(named.to_string()));
      }
      (Some(_), _) | (None, _) => {}
    }

    Ok(())
  }

  fn end_tag(&mut self, name: &str) -> Result<(), Never> {
    let Ok(element) = element(name);

    match element {
      Element::Heading => {
        let Ok(()) = self.end_block();

        self.heading = self.heading.within_limits_subtract(1);
      }
      Element::Block => {
        let Ok(()) = self.end_block();
      }
      Element::Hidden => self.hidden = self.hidden.within_limits_subtract(1),
      Element::Inline(_) => {}
    }

    Ok(())
  }
}

pub fn blocks(page: &str) -> Result<Vec<Block>, Never> {
  let Ok(tokens) = console_core_markup_tokens::tokenize(page);
  let mut builder = BlockBuilder::default();

  for piece in &tokens {
    let Ok(()) = match piece {
      Token::StartTag { name, attributes } => builder.start_tag(name, attributes),
      Token::EndTag { name } => builder.end_tag(name),
      Token::Text(words) => builder.text(words),
    };
  }

  let Ok(()) = builder.end_block();

  Ok(builder.blocks)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_chapter_is_its_headings_and_paragraphs_with_the_head_left_out() {
    let page = "<html><head><title>One</title><style>p { x }</style></head><body>\
            <h1>Chapter <i>One</i></h1>\n<p>It was the best\n   of times,</p><p>it was the <b>worst</b>.</p></body></html>";

    assert_eq!(
      blocks(page),
      Ok(vec![
        Block::Heading("Chapter One".to_string()),
        Block::Paragraph("It was the best of times,".to_string()),
        Block::Paragraph("it was the worst.".to_string()),
      ])
    );
  }

  #[test]
  fn a_break_is_a_line_and_a_picture_stands_between_paragraphs() {
    let page = "<p>Roses are red,<br/>violets are blue</p><div><img src=\"../img/rose.jpg\" alt=\"\"/></div><p>End</p>";

    assert_eq!(
      blocks(page),
      Ok(vec![
        Block::Paragraph("Roses are red,\nviolets are blue".to_string()),
        Block::Picture("../img/rose.jpg".to_string()),
        Block::Paragraph("End".to_string()),
      ])
    );
  }

  #[test]
  fn words_outside_any_block_are_still_read() {
    assert_eq!(
      blocks("<body>Just words</body>"),
      Ok(vec![Block::Paragraph("Just words".to_string())])
    );
  }
}
