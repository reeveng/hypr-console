use super::{Action, PointerEvent, Press, SingleEffectMachine};
use console_panel_user_interface::ui::press::Activate;

#[test]
fn a_release_activates_at_most_once_and_never_rearms_a_cancelled_press() {
  let at = (8.0, 5.0);
  let down = (PointerEvent::Down { at }, Some(Action::Take));
  let moved = PointerEvent::Moved { at };
  let up = (PointerEvent::Up, None);

  for interruption in [
    (PointerEvent::Cancelled, None),
    (PointerEvent::Left, None),
    (PointerEvent::Pinched { by: 1.0 }, None),
    (moved, Some(Action::Retry)),
    (moved, None),
  ] {
    let mut press = Press::default();

    for request in [down, interruption, (moved, Some(Action::Take)), up, up] {
      assert_eq!(press.observe(request), Ok(None));
    }

    assert_eq!(press.observe(down), Ok(None));
    assert_eq!(
      press.observe((PointerEvent::Scrolled { by: 1.0 }, None)),
      Ok(None)
    );
    assert_eq!(press.observe(up), Ok(Some(Activate(Action::Take))));
    assert_eq!(press.observe(up), Ok(None));
  }
}
