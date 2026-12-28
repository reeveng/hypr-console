use console_core_audio_samples::{FromSample, i24};
use std::hint::black_box;

#[test]
#[ignore = "million-item release benchmark"]
fn million_sample_conversions() {
  let samples: Vec<_> = (0..16)
    .flat_map(|_| i16::MIN..=i16::MAX)
    .take(1_000_000)
    .collect();
  let floats: Vec<_> = black_box(&samples)
    .iter()
    .copied()
    .map(f32::from_sample)
    .collect();
  let packed: Vec<_> = black_box(&floats)
    .iter()
    .copied()
    .map(i24::from_sample)
    .collect();
  let restored: Vec<_> = black_box(&packed)
    .iter()
    .copied()
    .map(i16::from_sample)
    .collect();
  assert_eq!(samples, restored);
}
