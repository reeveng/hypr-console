//! Bind the portable drawing contract to the active native framebuffer.
use crate::{Presentation, Screen};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_program_contract::services::desktop::{self, DrawingSurface};

pub struct Frame<'a, 'b>(pub &'a mut Screen<'b>);

fn shown(result: Presentation) -> Result<desktop::Presentation, Never> {
  Ok(match result {
    Presentation::Presented => desktop::Presentation::Presented,
    Presentation::Skipped => desktop::Presentation::Discarded,
  })
}

impl DrawingSurface for Frame<'_, '_> {
  fn picture_size(&self) -> Result<Size<u64>, Never> {
    self.0.picture_size()
  }

  fn magnification(&self) -> Result<u64, Never> {
    self.0.magnification()
  }

  fn graphics(&self) -> Result<desktop::Presentation, Never> {
    let Ok(result) = self.0.graphics();
    shown(result)
  }

  fn messages_below(
    &mut self,
    origin: Point<u64>,
    background: u32,
  ) -> Result<desktop::Presentation, Never> {
    let Ok(result) = self.0.messages_below(origin, background);
    shown(result)
  }

  fn rectangle(&mut self, origin: Point<u64>, size: Size<u64>, colour: u32) -> Result<(), Never> {
    self.0.rectangle(origin, size, colour)
  }

  fn letter(
    &mut self,
    origin: Point<u64>,
    character: char,
    scale: u64,
    colour: u32,
  ) -> Result<(), Never> {
    self.0.letter(origin, character, scale, colour)
  }
}
