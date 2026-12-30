//! Absolute, single-contact input on the dedicated QEMU tablet interface.
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_screen_orientation::Mounted;

#[derive(Default)]
pub struct Contact(Phase);

#[derive(Default)]
enum Phase {
  #[default]
  Released,
  Held,
  Invalid,
}

#[derive(Clone, Copy)]
pub struct Raw(Point<u32>, Edge);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
  Press,
  Release,
}

#[derive(Clone, Copy)]
pub struct Touch {
  pub position: Point<u32>,
  pub edge: Edge,
}

impl Contact {
  pub fn report(
    &mut self,
    [buttons, xl, xh, yl, yh, _, _, _]: [u8; 8],
  ) -> Result<Option<Raw>, Never> {
    let position = Point {
      x: u16::from_le_bytes([xl, xh]),
      y: u16::from_le_bytes([yl, yh]),
    };
    self.sample(buttons, position)
  }

  #[doc = "Apply the same contact validation to decoded USB and VM input."]
  pub fn sample(&mut self, buttons: u8, position: Point<u16>) -> Result<Option<Raw>, Never> {
    let x = u32::from(position.x);
    let y = u32::from(position.y);
    let (phase, tap) = match (&self.0, buttons, x, y) {
      (Phase::Released, 1, 0..=32767, 0..=32767) => {
        (Phase::Held, Some(Raw(Point { x, y }, Edge::Press)))
      }
      (Phase::Held, 0, 0..=32767, 0..=32767) => {
        (Phase::Released, Some(Raw(Point { x, y }, Edge::Release)))
      }
      (_, 0, _, _) => (Phase::Released, None),
      (Phase::Held, 1, 0..=32767, 0..=32767) => (Phase::Held, None),
      _ => (Phase::Invalid, None),
    };
    self.0 = phase;
    Ok(tap)
  }
}

pub use console_program_contract::services::desktop::controls::{Panel, Target};

impl Raw {
  pub fn oriented(self, panel: Size<u64>) -> Result<Touch, Never> {
    let Ok(mounted) = Mounted::of(panel);
    let Ok(transform) = mounted.transform();
    let Ok(point) = transform.pixel_on_picture(
      Size {
        width: 32768,
        height: 32768,
      },
      self.0,
    );
    Ok(Touch {
      position: point,
      edge: self.1,
    })
  }
}

impl Touch {
  pub fn target(self) -> Result<Target, Never> {
    Target::at(self.position)
  }
}

#[derive(Default)]
pub struct Menu(Option<Panel>);

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
  Open(Panel),
  Dismiss,
  Activate(Panel),
  Ignore,
}

impl Menu {
  pub fn selected(&self) -> Result<Option<Panel>, Never> {
    Ok(self.0)
  }

  fn decide(&self, hit: Target) -> Result<Decision, Never> {
    let selected = self.0.map(Target::Tab);

    Ok(match (self.0, hit, selected == Some(hit)) {
      (_, Target::Tab(_), true) => Decision::Dismiss,
      (_, Target::Tab(next), false) => Decision::Open(next),
      (Some(active), Target::Control, _) => Decision::Activate(active),
      (Some(_), Target::Outside, _) => Decision::Dismiss,
      (None, Target::Outside | Target::Control, _) => Decision::Ignore,
    })
  }

  pub fn tap(&mut self, hit: Target) -> Result<Decision, Never> {
    let Ok(action) = self.decide(hit);

    match action {
      Decision::Open(next) => self.0 = Some(next),
      Decision::Dismiss => self.0 = None,
      Decision::Activate(_) | Decision::Ignore => {}
    }

    Ok(action)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_column_hits_the_same_tab_after_rotation() {
    for x in 0..=32767u32 {
      let Ok(straight) = Raw(Point { x, y: 800 }, Edge::Press).oriented(Size {
        width: 2560,
        height: 1600,
      });
      let Ok(rotated) = Raw(
        Point {
          x: 800,
          y: 32767_u32.abs_diff(x),
        },
        Edge::Press,
      )
      .oriented(Size {
        width: 1600,
        height: 2560,
      });
      let Ok(normal) = straight.target();
      let Ok(turned) = rotated.target();
      assert_eq!(normal, turned);
      let expected = match x.div_euclid(8192) {
        0 => Panel::Network,
        1 => Panel::Sound,
        2 => Panel::Power,
        _ => Panel::Clock,
      };
      assert_eq!(normal, Target::Tab(expected));
    }
  }

  #[test]
  fn decoded_coordinates_follow_the_same_contact_lifetime_as_usb() {
    let mut decoded = Contact::default();
    let mut usb = Contact::default();
    for (buttons, x, y) in [
      (1, 123_u16, 456_u16),
      (1, 300, 900),
      (0, 32767, 32767),
      (1, 32768, 0),
      (1, 0, 0),
      (0, 0, 0),
      (1, 0, 0),
    ] {
      let [xl, xh] = x.to_le_bytes();
      let [yl, yh] = y.to_le_bytes();
      let Ok(expected) = usb.report([buttons, xl, xh, yl, yh, 0, 0, 0]);
      let Ok(actual) = decoded.sample(buttons, Point { x, y });
      let unpack = |Raw(position, edge)| (position, edge);
      assert_eq!(actual.map(unpack), expected.map(unpack));
    }
  }

  #[test]
  fn one_finger_is_one_press_even_if_it_crosses_an_edge() {
    let mut contact = Contact::default();
    let Ok(first) = contact.report([1, 0, 0, 0, 0, 0, 0, 0]);
    assert!(first.is_some());
    let Ok(drag) = contact.report([1, 0, 0, 0, 125, 0, 0, 0]);
    assert!(drag.is_none());
    let Ok(end) = contact.report([0; 8]);
    assert!(matches!(end, Some(Raw(_, Edge::Release))));
    let Ok(bad) = contact.report([1, 0, 128, 0, 0, 0, 0, 0]);
    assert!(bad.is_none());
    let Ok(recovered) = contact.report([1, 0, 0, 0, 0, 0, 0, 0]);
    assert!(recovered.is_none());
  }

  #[test]
  fn each_reopen_routes_the_first_control_to_the_new_owner() {
    for tab in [Panel::Network, Panel::Sound, Panel::Power, Panel::Clock] {
      for next in [Panel::Network, Panel::Sound, Panel::Power, Panel::Clock] {
        let mut menu = Menu::default();

        for (tap, expected) in [
          (Target::Control, Decision::Ignore),
          (Target::Tab(tab), Decision::Open(tab)),
          (Target::Tab(tab), Decision::Dismiss),
          (Target::Tab(next), Decision::Open(next)),
          (Target::Control, Decision::Activate(next)),
          (Target::Outside, Decision::Dismiss),
          (Target::Control, Decision::Ignore),
        ] {
          assert_eq!(menu.tap(tap), Ok(expected));
        }
      }
    }
  }
}
