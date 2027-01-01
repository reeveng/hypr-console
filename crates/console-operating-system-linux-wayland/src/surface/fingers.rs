//! The surface accepts numbered contacts from `wl_touch`.

pub use console_core_pointer::{Fingers, Touch};

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_never::Never;
  use console_core_pointer::PointerEvent;

  fn handle_touches(
    fingers: &mut Fingers,
    touches: &[Touch],
  ) -> Result<Vec<PointerEvent>, Never> {
    let mut events = Vec::new();

    for touch in touches {
      let Ok(event) = fingers.handle_touch(*touch);

      events.extend(event);
    }

    Ok(events)
  }

  #[test]
  fn one_finger_is_the_pointer() {
    let mut fingers = Fingers::default();

    assert_eq!(
      handle_touches(
        &mut fingers,
        &[
          Touch::Down {
            id: 4,
            at: (10.0, 10.0)
          },
          Touch::Moved {
            id: 4,
            at: (20.0, 10.0)
          },
          Touch::Up { id: 4 },
        ]
      ),
      Ok(vec![
        PointerEvent::Down { at: (10.0, 10.0) },
        PointerEvent::Moved { at: (20.0, 10.0) },
        PointerEvent::Up,
      ]),
    );
  }

  #[test]
  fn two_fingers_moving_apart_is_a_pinch_by_how_much_further_apart_they_are() {
    let mut fingers = Fingers::default();

    assert_eq!(
      handle_touches(
        &mut fingers,
        &[
          Touch::Down {
            id: 1,
            at: (100.0, 100.0)
          },
          Touch::Down {
            id: 2,
            at: (200.0, 100.0)
          },
          Touch::Moved {
            id: 2,
            at: (300.0, 100.0)
          },
          Touch::Moved {
            id: 1,
            at: (200.0, 100.0)
          },
        ]
      ),
      Ok(vec![
        PointerEvent::Down { at: (100.0, 100.0) },
        PointerEvent::Cancelled,
        PointerEvent::Pinched { by: 2.0 },
        PointerEvent::Pinched { by: 0.5 },
      ]),
    );
  }

  #[test]
  fn a_second_finger_cancels_the_press_until_the_last_finger_lifts() {
    let mut fingers = Fingers::default();

    assert_eq!(
      handle_touches(
        &mut fingers,
        &[
          Touch::Down {
            id: 1,
            at: (0.0, 0.0)
          },
          Touch::Down {
            id: 2,
            at: (50.0, 0.0)
          },
          Touch::Up { id: 1 },
          Touch::Moved {
            id: 2,
            at: (120.0, 0.0)
          },
          Touch::Up { id: 2 },
        ]
      ),
      Ok(vec![
        PointerEvent::Down { at: (0.0, 0.0) },
        PointerEvent::Cancelled,
        PointerEvent::Up,
      ]),
    );
  }

  #[test]
  fn protocol_cancellation_clears_the_contact_without_releasing_it() {
    let mut fingers = Fingers::default();
    let down = Touch::Down {
      id: 4,
      at: (10.0, 10.0),
    };

    assert_eq!(
      handle_touches(
        &mut fingers,
        &[
          down,
          Touch::Cancelled,
          Touch::Up { id: 4 },
          down,
          Touch::Up { id: 4 }
        ],
      ),
      Ok(vec![
        PointerEvent::Down { at: (10.0, 10.0) },
        PointerEvent::Cancelled,
        PointerEvent::Down { at: (10.0, 10.0) },
        PointerEvent::Up,
      ]),
    );
  }

  #[test]
  fn reusing_a_contact_after_an_interrupted_pinch_starts_a_new_press() {
    let mut fingers = Fingers::default();
    let icon = (950.0, 20.0);
    let tile = (220.0, 320.0);

    assert_eq!(
      handle_touches(
        &mut fingers,
        &[
          Touch::Down { id: 0, at: tile },
          Touch::Down { id: 1, at: icon },
          Touch::Down { id: 0, at: icon },
          Touch::Up { id: 0 },
          Touch::Down { id: 0, at: tile },
          Touch::Up { id: 1 },
          Touch::Moved { id: 0, at: icon },
          Touch::Up { id: 0 },
        ],
      ),
      Ok(vec![
        PointerEvent::Down { at: tile },
        PointerEvent::Cancelled,
        PointerEvent::Down { at: icon },
        PointerEvent::Up,
        PointerEvent::Down { at: tile },
        PointerEvent::Moved { at: icon },
        PointerEvent::Up,
      ]),
    );
  }

  #[test]
  fn a_finger_whose_lift_never_came_does_not_turn_the_next_tap_into_a_pinch() {
    let mut fingers = Fingers::default();

    assert_eq!(
      handle_touches(
        &mut fingers,
        &[
          Touch::Down {
            id: 0,
            at: (10.0, 10.0)
          },
          Touch::Down {
            id: 0,
            at: (40.0, 10.0)
          },
          Touch::Up { id: 0 },
        ]
      ),
      Ok(vec![
        PointerEvent::Down { at: (10.0, 10.0) },
        PointerEvent::Down { at: (40.0, 10.0) },
        PointerEvent::Up,
      ]),
    );
  }
}
