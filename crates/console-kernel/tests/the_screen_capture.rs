use console_kernel::screen::{
  Appearance, Capture, Panel, Pixels, Presentation, Screen, ScreenError,
};

#[test]
fn snapshot_survives_redraw_and_forgetting_prevents_replay() -> Result<(), ScreenError> {
  let mut pixels = [0; 320];
  let panel = Panel {
    width: Pixels(8),
    height: Pixels(32),
    scan_line: Pixels(10),
  };
  let mut expected = [0; 320];
  let mut reference = Screen::new(&mut expected, panel)?;
  let Ok(()) = reference.print("A");
  let mut screen = Screen::new(&mut pixels, panel)?;
  assert_eq!(
    screen.prepare_capture(|_| Ok(Some(Box::new([0; 320])))),
    Ok(Presentation::Presented)
  );
  assert_eq!(screen.capture(Capture::Show), Ok(Presentation::Skipped));
  let Ok(()) = screen.print("A");
  assert_eq!(screen.capture(Capture::Save), Ok(Presentation::Presented));
  let Ok(()) = screen.reset();
  let Ok(()) = screen.print("B");
  assert_eq!(screen.capture(Capture::Show), Ok(Presentation::Presented));
  assert_eq!(screen.capture(Capture::Forget), Ok(Presentation::Presented));
  assert_eq!(screen.capture(Capture::Show), Ok(Presentation::Skipped));
  assert_eq!(pixels, expected);
  Ok(())
}

#[test]
fn unavailable_or_short_storage_disables_capture() -> Result<(), ScreenError> {
  let mut pixels = [0; 320];
  let panel = Panel {
    width: Pixels(8),
    height: Pixels(32),
    scan_line: Pixels(10),
  };
  let mut screen = Screen::new(&mut pixels, panel)?;
  assert_eq!(
    screen.prepare_capture(|_| Ok(None)),
    Ok(Presentation::Skipped)
  );
  assert_eq!(screen.capture(Capture::Save), Ok(Presentation::Skipped));
  assert_eq!(
    screen.prepare_capture(|_| Ok(Some(Box::new([0; 319])))),
    Ok(Presentation::Skipped)
  );
  assert_eq!(screen.capture(Capture::Show), Ok(Presentation::Skipped));
  Ok(())
}

#[test]
fn only_the_four_supported_display_settings_round_trip() {
  let mut accepted = [[1, 50], [1, 100], [2, 50], [2, 100]].into_iter();

  for bits in 0..=u16::MAX {
    let bytes = bits.to_be_bytes();

    match Appearance::try_from(bytes) {
      Ok(style) => {
        assert_eq!(<[u8; 2]>::from(style), bytes);
        assert_eq!(accepted.next(), Some(bytes));
      }
      Err(fault) => assert_eq!(fault, ScreenError::Overflow),
    }
  }

  assert_eq!(accepted.next(), None);
  assert_eq!(<[u8; 2]>::from(Appearance::DEFAULT), [1, 100]);
}

#[test]
fn the_host_can_reserve_the_padded_pair_before_installation() -> Result<(), ScreenError> {
  let mut pixels = [0; 320];
  let panel = Panel {
    width: Pixels(8),
    height: Pixels(32),
    scan_line: Pixels(10),
  };
  let mut screen = Screen::new(&mut pixels, panel)?;
  let Ok(size) = screen.capture_pixels();
  assert_eq!(size, Pixels(320));

  for (second, expected) in [
    (None, Presentation::Skipped),
    (Some(Box::new([0; 320])), Presentation::Presented),
  ] {
    let mut supplied = [Some(Box::new([0; 320])), second].into_iter();
    let result = screen.prepare_capture(move |count| {
      assert_eq!(count, size.0);
      Ok(
        supplied
          .next()
          .flatten()
          .map(|buffer| -> Box<[u32]> { buffer }),
      )
    });
    assert_eq!(result, Ok(expected));
    assert_eq!(screen.capture(Capture::Save), Ok(expected));
  }

  Ok(())
}
