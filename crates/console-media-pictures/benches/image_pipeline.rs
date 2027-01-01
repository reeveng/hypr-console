use console_core_arithmetic::WithinLimitsAdd;
use std::hint::black_box;
use std::num::NonZeroU32;
use std::path::Path;

use console_operating_system_workers::Cores;
use console_core_geometry::Size;
use console_media_pictures::LocalPictureSources;
use console_media_pictures::transcode::{Encoding, Tone, Transcode};
use criterion::Criterion;

const FIXTURES: [(&str, &str); 2] = [
  (
    "progressive_jpeg_to_png",
    concat!(
      env!("CARGO_MANIFEST_DIR"),
      "/../console-core-joint-photographic-experts-group-files/tests/pictures/tall-progressive.jpg"
    ),
  ),
  (
    "lossy_webp_to_png",
    concat!(
      env!("CARGO_MANIFEST_DIR"),
      "/../console-core-webp-files/tests/pictures/lossy-tall.webp"
    ),
  ),
];

fn to_png(cores: Cores, path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
  let within = Size {
    width: 512,
    height: 512,
  };
  let png = LocalPictureSources::run(
    Transcode {
      source: path,
      within,
      cores,
      encoding: Encoding::Png,
      tone: Tone::Color,
    }
    .effect(),
  )?;

  Ok(png)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
  let mut criterion = Criterion::default().configure_from_args();
  let mut group = criterion.benchmark_group("image_pipeline");
  let Ok(cores) = Cores::limited(NonZeroU32::MIN.within_limits_add(3));

  for (name, fixture) in FIXTURES {
    let path = Path::new(fixture);
    to_png(cores, path)?;
    group.bench_function(name, |bencher| {
      bencher.iter(|| to_png(cores, black_box(path)));
    });
  }

  group.finish();
  criterion.final_summary();

  Ok(())
}
