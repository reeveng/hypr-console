//! Exercise independent controls and the combined live frame path.

use super::*;
use console_core_number_conversion::fixed_index;

struct Signal(u32);

impl Signal {
  fn next(&mut self, Amplitude(amplitude): Amplitude) -> Result<f32, Never> {
    self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
    let [_, _, low, high] = self.0.to_le_bytes();
    let value = i16::from_le_bytes([low, high]);
    Ok(amplitude * f32::from(value) / 32768.)
  }
}

fn peak(frame: &Capture) -> Result<u16, Never> {
  Ok(
    frame
      .iter()
      .fold(0, |largest, sample| largest.max(sample.unsigned_abs())),
  )
}

#[test]
fn bypass_is_bit_exact_and_invalid_playback_cannot_poison_subsequent_frames() {
  let Ok(mut raw) = Voice::new(Processing::default());
  let mut frame = [i16::MIN; 960];
  let Ok(()) = raw.process(&mut frame, Some(&[f32::NAN; 960]));
  assert_eq!(frame, [i16::MIN; 960]);

  let Ok(mut echo) = Voice::new(Processing {
    echo_cancellation: Switch::On,
    ..Processing::default()
  });

  for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
    let Ok(()) = echo.process(&mut frame, Some(&[bad; 960]));
    assert_eq!(frame, [i16::MIN; 960]);
  }

  let Ok(()) = echo.process(&mut frame, None);
  assert_eq!(frame, [i16::MIN; 960]);
}

#[test]
fn suppresses_stationary_hiss_while_preserving_louder_foreground() {
  let Ok(mut noise) = Voice::new(Processing {
    noise_suppression: Switch::On,
    ..Processing::default()
  });
  let mut random = Signal(42);
  let mut frame = [0; 960];

  for _ in 0..180 {
    for sample in &mut frame {
      let Ok(value) = random.next(Amplitude(400.));
      let Ok(count) = whole_i16(f64::from(value));
      *sample = count;
    }

    let Ok(()) = noise.process(&mut frame, None);
  }

  let Ok(residual) = peak(&frame);
  assert!(matches!(residual, 0..120));

  for pair in frame.as_chunks_mut::<2>().0 {
    *pair = [4200, 3800];
  }

  let Ok(()) = noise.process(&mut frame, None);
  let Ok(foreground) = peak(&frame);
  assert!(matches!(foreground, 3600..4200));
}

#[test]
fn gain_recovers_gradually_but_limits_the_first_loud_sample() {
  let Ok(mut gain) = Voice::new(Processing {
    automatic_gain_control: Switch::On,
    ..Processing::default()
  });
  let mut frame = [1200; 960];
  let Ok(()) = gain.process(&mut frame, None);
  let Ok(first) = peak(&frame);
  assert!(matches!(first, 1201..1300));

  for _ in 0..50 {
    frame.fill(1200);
    let Ok(()) = gain.process(&mut frame, None);
  }

  let Ok(steady) = peak(&frame);
  assert!(matches!(steady, 3200..3300));
  frame.fill(0);
  let [spike, ..] = &mut frame;
  *spike = i16::MIN;
  let Ok(()) = gain.process(&mut frame, None);
  let Ok(limited) = peak(&frame);
  assert!(matches!(limited, 30000..32000));
  frame.fill(0);
  let Ok(()) = gain.process(&mut frame, None);
  assert_eq!(frame, [0; 960]);
}

#[test]
fn delay_limits_and_reset_preserve_the_streaming_allocation() -> Result<(), DelayError> {
  for samples in [0, 24_000] {
    let mut voice = Voice::with_delay(Processing::default(), samples)?;
    let Ok(count) = index(samples);
    assert_eq!(voice.delay.len(), count);
    let Ok(before) = fixed_index(voice.delay.capacity());
    let Ok(()) = voice.reset();
    let Ok(after) = fixed_index(voice.delay.capacity());
    assert_eq!(voice.delay.len(), count);
    assert_eq!(after, before);
  }

  Ok(())
}

#[test]
fn learns_changing_playback_with_a_delay_longer_than_one_block() -> Result<(), DelayError> {
  let settings = Processing {
    echo_cancellation: Switch::On,
    ..Processing::default()
  };
  assert!(matches!(
    Voice::with_delay(settings, 24001),
    Err(DelayError::TooLong)
  ));

  let mut processor = Voice::with_delay(settings, 1260)?;
  let mut signal = Signal(7);
  let mut playback = [0.; 960];
  let mut capture = [0; 960];
  let mut room = VecDeque::from([0_f32; 1297]);

  for _ in 0..10 {
    for (speaker, mic) in playback.iter_mut().zip(&mut capture) {
      let Ok(next) = signal.next(Amplitude(0.5));
      *speaker = next;
      let previous = room.pop_front().ok_or(DelayError::Capacity)?;
      room.push_back(next);
      let Ok(reflected) = whole_i16(f64::from(previous) * 16384.);
      *mic = reflected;
    }

    let Ok(()) = processor.process(&mut capture, Some(&playback));
  }

  let Ok(remaining) = peak(&capture);
  assert!(matches!(remaining, 0..100));
  let Ok(()) = processor.reset();

  for _ in 0..3 {
    let mut speech = [1234; 960];
    let Ok(()) = processor.process(&mut speech, None);
    assert_eq!(speech, [1234; 960]);
  }

  Ok(())
}

#[test]
fn a_quiet_playback_floor_cannot_train_the_canceller_on_near_end_speech() {
  let Ok(mut voice) = Voice::new(Processing {
    echo_cancellation: Switch::On,
    ..Processing::default()
  });
  let mut speech = [6000; 960];
  let Ok(()) = voice.process(&mut speech, Some(&[0.0005; 960]));
  let [.., last] = speech;
  assert_eq!(last, 6000);
  let mut silence = [0; 960];
  let Ok(()) = voice.process(&mut silence, Some(&[0.25; 960]));
  assert_eq!(peak(&silence), Ok(0));
}
