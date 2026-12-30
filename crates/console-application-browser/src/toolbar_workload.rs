//! Prepare toolbar inputs outside the timer and replay one benchmark step.

use std::error::Error;
use std::hint::black_box;
use std::io;

use console_core_color::palette::Wearing;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_web_engine::FrameLayout;
use console_input_key_symbols::{KeyPress, Keysym};
use console_panel_user_interface::ui::browsing::{Navigation, WindowInput};
use console_panel_user_interface::ui::painting::Frame;

use crate::renderer::Renderer;
use crate::toolbar::{self, Action, ButtonAvailability, Status, TabLabel, Toolbar};

pub const POINTS: Size<u32> = Size {
  width: 1100,
  height: toolbar::HEIGHT,
};

const ADDRESS: &str = "https://example.org/guide/browsing";
const MAX_BUFFER: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy)]
pub enum Work {
  Paint,
  Edit,
}

enum Step {
  Paint,
  Type,
  Erase,
}

pub struct Workload {
  toolbar: Toolbar,
  frame: Frame,
  pixels: Vec<u8>,
  next: Step,
}

impl Workload {
  pub fn new(
    colors: Wearing,
    titles: &[&str],
    device: Size<u32>,
    work: Work,
  ) -> Result<Self, Box<dyn Error>> {
    let Ok(mut toolbar) = toolbar(colors, titles);
    let frame = Frame {
      points: POINTS,
      device,
    };
    let pixels = buffer(device)?;
    let next = match work {
      Work::Paint => Step::Paint,
      Work::Edit => {
        start_edit(&mut toolbar)?;

        Step::Type
      }
    };

    Ok(Self {
      toolbar,
      frame,
      pixels,
      next,
    })
  }

  pub fn step(&mut self) -> Result<(), Box<dyn Error>> {
    self.next = match self.next {
      Step::Paint => Step::Paint,
      Step::Type => {
        let Ok(()) = self.toolbar.text(black_box("s"));

        Step::Erase
      }
      Step::Erase => {
        let Ok(press) = KeyPress::unmodified(Keysym::BackSpace);
        let Ok(action) = self.toolbar.input(WindowInput::Edit(press), ADDRESS);
        let _observed = black_box(action);

        Step::Type
      }
    };
    self
      .toolbar
      .paint(black_box(&mut self.pixels), self.frame)?;

    Ok(())
  }
}

fn toolbar(colors: Wearing, titles: &[&str]) -> Result<Toolbar, Never> {
  let Ok(mut toolbar) = Toolbar::with_palette(&[Renderer::WebKit, Renderer::Chromium], colors);
  let tabs = (1u32..)
    .zip(titles)
    .map(|(id, &title)| TabLabel {
      id,
      title: title.to_owned(),
    })
    .collect();
  let Ok(_changed) = toolbar.tabs(tabs, 1);
  let Ok(_address) = toolbar.address(ADDRESS);
  let Ok(_status) = toolbar.status(Status {
    back: ButtonAvailability::Enabled,
    ..Status::default()
  });

  Ok(toolbar)
}

fn buffer(size: Size<u32>) -> Result<Vec<u8>, Box<dyn Error>> {
  let layout = FrameLayout::rgba(size)
    .map_err(|fault| io::Error::other(format!("invalid benchmark framebuffer: {fault:?}")))?;
  let () = (layout.bytes <= MAX_BUFFER)
    .then_some(())
    .ok_or_else(|| io::Error::other("oversized toolbar benchmark frame"))?;
  let length = console_core_number_conversion::checked_index(layout.bytes)?;

  Ok(vec![0; length.min(4_194_304)])
}

fn start_edit(toolbar: &mut Toolbar) -> Result<(), io::Error> {
  let Ok(action) = toolbar.navigation(Navigation::Location);
  let () = matches!(action, Action::Handled)
    .then_some(())
    .ok_or_else(|| io::Error::other("the location command must begin address editing"))?;
  let Ok(()) = toolbar.text(ADDRESS);

  Ok(())
}
