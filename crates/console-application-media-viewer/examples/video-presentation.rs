//! Compare the viewer's two frame preparation and Wayland presentation paths.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsSubtract};
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_operating_system_waiting::clock::Instant;
use std::cmp::Ordering;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use console_operating_system_workers::Cores;
use console_core_geometry::Point;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_media_film_decoding::{Effect, Film, Picture, Pictures, Seconds};
use console_operating_system::program_runtime::compute::Vulkan;
use console_panel_user_interface::ui::painting::{Frame, over_picture};
use console_panel_user_interface::ui::surface::standing::DmaBufSupport;
use console_panel_user_interface::ui::surface::{
  Anchor, DmaBufView, Keyboard, Margin, Part, Room, Surface, Under, Visible, Wanted,
};
use console_operating_system_waiting::clock::SystemMonotonicClock;

type Failure = Box<dyn std::error::Error>;

#[derive(Clone, Copy)]
enum Backend<'a> {
  Cpu,
  Vulkan(&'a Vulkan, &'a Path),
}

impl Backend<'_> {
  fn submit(
    self,
    surface: &mut Surface,
    part: Part,
    picture: &Picture,
    cores: Cores,
  ) -> Result<(), Failure> {
    let visible = match self {
      Self::Cpu => Self::cpu(surface, part, picture, cores)?,
      Self::Vulkan(worker, shader) => {
        let frame = picture.export_pixels_at(part.size, cores, worker, shader)?;

        surface.present_dma_buf(
          part,
          DmaBufView {
            fd: frame.fd.as_fd(),
            size: frame.size,
            stride: frame.stride,
          },
        )?
      }
    };

    Self::submit_with_visible(visible)
  }

  fn cpu(
    surface: &mut Surface,
    part: Part,
    picture: &Picture,
    cores: Cores,
  ) -> Result<Visible, Failure> {
    let Ok(bitmap) = picture.color_pixels_at(part.size, cores);
    let Ok(pixels) = bitmap.into_strided();
    let mut painted = Ok(());
    let visible = surface.perform(Surface::draw_layer_with(
      part,
      &mut painted,
      |result, bytes, device, _| {
        let Ok(image) = console_panel_user_interface::ui::shapes::Picture::rectangular(
          Point::default(),
          part.size,
          &pixels,
        );
        *result = over_picture(
          bytes,
          Frame {
            points: part.size,
            device,
          },
          image,
          &[],
        );
        Ok(())
      },
    ))?;
    painted?;
    Ok(visible)
  }

  fn submit_with_visible(visible: Visible) -> Result<(), Failure> {
    match visible {
      Visible::Yes => Ok(()),
      Visible::NotYet => Err(Failure::from(
        "the compositor did not accept the video frame",
      )),
    }
  }
}

fn deadline(now: Instant, delay: Duration) -> Result<Instant, Failure> {
  let time = now
    .checked_add(delay)
    .ok_or("presentation deadline exceeds the clock range")?;
  Ok(time)
}

fn wait_until(surface: &mut Surface, until: Instant) -> Result<(), Failure> {
  iterate(surface, |surface_2| {
    match until.checked_duration_since({
      let Ok(now) =
        console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
      now
    }) {
      Some(left) => match surface_2.perform(Surface::wait(&[], Some(left))) {
        Ok(()) => Ok(Step::Again(surface_2)),
        Err(fault) => Ok(Step::Halt(Err(Failure::from(fault)))),
      },
      None => Ok(Step::Halt(Ok(()))),
    }
  })?
}

#[derive(Clone, Copy)]
struct Output<'a> {
  part: Part,
  backend: Backend<'a>,
  cores: Cores,
  frame: Duration,
}

struct Presentation<'a> {
  output: Output<'a>,
  start: Instant,
  first: Seconds,
}

#[derive(Default)]
struct Measurement {
  ready: Vec<Duration>,
  skipped: u64,
}

impl Presentation<'_> {
  fn sample(
    &self,
    surface: &mut Surface,
    picture: &Picture,
    measurement: &mut Measurement,
  ) -> Result<(), Failure> {
    let grace = self.wait_for_frame(surface, picture)?;
    let Ok(now) = SystemMonotonicClock::observe();

    match now.cmp(&grace) {
      Ordering::Greater => {
        measurement.skipped = measurement.skipped.within_limits_add(1);
      }
      Ordering::Less | Ordering::Equal => {
        let Ok(preparing) =
          console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
        self.output.submit(surface, picture)?;
        measurement.ready.push({
          let Ok(elapsed) =
            console_operating_system_waiting::clock::SystemMonotonicClock::elapsed_since(preparing);
          elapsed
        });
      }
    }

    Ok(())
  }

  fn wait_for_frame(&self, surface: &mut Surface, picture: &Picture) -> Result<Instant, Failure> {
    let Ok(at) = picture.at();
    let delay = Duration::try_from_secs_f64((at - self.first.0).max(0.0))?;
    let due = deadline(self.start, delay)?;
    let before = match due.checked_sub(self.output.frame / 2) {
      Some(before) => before,
      None => self.start,
    };
    wait_until(surface, before)?;
    deadline(due, self.output.frame.within_limits_multiply(2))
  }
}

impl Output<'_> {
  fn submit(&self, surface: &mut Surface, picture: &Picture) -> Result<(), Failure> {
    let Ok(caller) = Cores::one();
    self.backend.submit(surface, self.part, picture, caller)
  }

  fn warm_up(&self, surface: &mut Surface, pictures: &mut Pictures) -> Result<(), Failure> {
    for _ in 0..24_u8 {
      self.warm_up_next_picture(surface, pictures)?;
      let Ok(now) = SystemMonotonicClock::observe();
      let until = deadline(now, self.frame)?;
      wait_until(surface, until)?;
    }

    let Ok(now) = SystemMonotonicClock::observe();
    let settle = deadline(now, self.frame.within_limits_multiply(4))?;
    wait_until(surface, settle)
  }

  fn warm_up_next_picture(
    &self,
    surface: &mut Surface,
    pictures: &mut Pictures,
  ) -> Result<(), Failure> {
    let next = Pictures::next_picture().run(pictures)?;
    let picture = next.ok_or("clip is too short to warm up")?;
    self.submit(surface, &picture)
  }
}

impl Output<'_> {
  fn run(self, surface: &mut Surface, film: &Film) -> Result<(), Failure> {
    let video = film.pictures(Seconds(0.0), &self.cores)?;
    let mut pictures = video.ok_or("clip has no video")?;
    let measured = self.measure(surface, &mut pictures);
    let Ok(()) = console_media_film_decoding::run_shared(pictures.close(), &self.cores);
    let (measurement, before) = measured?;
    settle(surface)?;
    let Ok(after) = surface.presentations();
    let committed = after.committed.within_limits_subtract(before.committed);
    let presented = after.presented.within_limits_subtract(before.presented);
    let discarded = after.discarded.within_limits_subtract(before.discarded);
    let counts = Counts {
      committed,
      presented,
      discarded,
    };
    let Ok(unconfirmed) = counts.unconfirmed();
    let Measurement { mut ready, skipped } = measurement;
    let (median, p95) = percentiles(&mut ready)?;
    let Ok(name) = run_backend(self.backend);
    println!(
      "{name:<21} ready p50 {:6.2} ms  p95 {:6.2} ms  scheduled {:3}  presented {:3}  late {:3}  discarded {:3}  unconfirmed {:3}",
      median.as_secs_f64() * 1000.0,
      p95.as_secs_f64() * 1000.0,
      committed.within_limits_add(skipped),
      presented,
      skipped,
      discarded,
      unconfirmed
    );

    counts.confirmed()
  }

  fn measure(
    self,
    surface: &mut Surface,
    pictures: &mut Pictures<'_>,
  ) -> Result<(Measurement, Counts), Failure> {
    self.warm_up(surface, pictures)?;
    let Ok(before) = surface.presentations();
    let baseline = Counts {
      committed: before.committed,
      presented: before.presented,
      discarded: before.discarded,
    };
    let next = Pictures::next_picture().run(pictures)?;
    let first_picture = next.ok_or("empty measurement")?;
    let Ok(first) = first_picture.at();
    let Ok(start) = SystemMonotonicClock::observe();
    let presentation = Presentation {
      output: self,
      start,
      first: Seconds(first),
    };
    let mut measurement = Measurement::default();
    presentation.sample(surface, &first_picture, &mut measurement)?;

    let result = presentation.remaining(surface, pictures, measurement)?;
    Ok((result, baseline))
  }
}

struct Counts {
  committed: u64,
  presented: u64,
  discarded: u64,
}

impl Presentation<'_> {
  fn next_sample(
    &self,
    surface: &mut Surface,
    pictures: &mut Pictures<'_>,
    measurement: &mut Measurement,
  ) -> Result<Step<(), ()>, Failure> {
    let next = Pictures::next_picture().run(pictures)?;

    match next {
      Some(picture) => {
        self.sample(surface, &picture, measurement)?;
        Ok(Step::Again(()))
      }
      None => Ok(Step::Halt(())),
    }
  }

  fn remaining(
    &self,
    surface: &mut Surface,
    pictures: &mut Pictures<'_>,
    measurement: Measurement,
  ) -> Result<Measurement, Failure> {
    iterate(
      (surface, pictures, measurement),
      |(surface_2, pictures_2, mut measurement_2)| -> Result<_, Never> {
        Ok(
          match self.next_sample(surface_2, pictures_2, &mut measurement_2) {
            Ok(Step::Again(())) => Step::Again((surface_2, pictures_2, measurement_2)),
            Ok(Step::Halt(())) => Step::Halt(Ok(measurement_2)),
            Err(fault) => Step::Halt(Err(fault)),
          },
        )
      },
    )?
  }
}

fn settle(surface: &mut Surface) -> Result<(), Failure> {
  let Ok(now) = SystemMonotonicClock::observe();
  let until = deadline(now, Duration::from_millis(250))?;
  wait_until(surface, until)
}

impl Counts {
  fn unconfirmed(&self) -> Result<u64, Never> {
    Ok(
      self
        .committed
        .within_limits_subtract(self.presented.within_limits_add(self.discarded)),
    )
  }

  fn confirmed(&self) -> Result<(), Failure> {
    let Ok(unconfirmed) = self.unconfirmed();

    match (self.committed, unconfirmed, self.presented) {
      (0, _, _) | (_, _, 0) => Err(Failure::from(
        "the compositor did not confirm the measurement",
      )),
      (_, 0, _) => Ok(()),
      (_, _, _) => Err(Failure::from(
        "the compositor left presentation feedback pending",
      )),
    }
  }
}

fn run_film(
  clip: &Path,
) -> Result<(console_media_film_decoding::Film, console_media_film_decoding::Facts), Failure> {
  let opened = console_media_film_decoding::LocalFilmFiles::run(console_media_film_decoding::open(clip))?;
  let film = opened.ok_or("unsupported clip")?;
  let Ok(timing) = film.facts();
  let facts = timing.ok_or("clip has no timing")?;
  Ok((film, facts))
}

fn run_backend(backend: Backend<'_>) -> Result<&str, Never> {
  Ok(match backend {
    Backend::Cpu => "CPU / shared memory",
    Backend::Vulkan(..) => "Vulkan / DMA-BUF",
  })
}

fn percentiles(ready: &mut [Duration]) -> Result<(Duration, Duration), Failure> {
  ready.sort_unstable();
  let Ok(count) = fitted::<_, u64>(ready.len());
  let Ok(mid) = index(count.within_limits_divide(2));
  let rank = count.within_limits_subtract(count.within_limits_divide(20));
  let Ok(percentile) = index(rank.within_limits_subtract(1));
  let median = ready.get(mid).ok_or("every frame was skipped")?;
  let p95 = ready
    .get(percentile)
    .ok_or("the 95th percentile sample is missing")?;
  Ok((*median, *p95))
}

fn main() -> Result<(), Failure> {
  const USAGE: &str = "usage: video-presentation CLIP WORKER COLOUR.spv";
  let args: Vec<_> = std::env::args_os().skip(1).collect();
  let (clip, worker, shader) = match args.as_slice() {
    [switch] => match switch.to_str() {
      Some("--emit-shader") => {
        return emit_shader();
      }
      Some(_) | None => return Err(Failure::from(USAGE)),
    },
    [clip, worker, shader] => (clip, worker, shader),
    _ => return Err(Failure::from(USAGE)),
  };
  let clip_path = Path::new(clip);
  main_with_clip_path(worker, shader, clip_path)
}

fn emit_shader() -> Result<(), Failure> {
  let glsl = console_media_film_decoding::colour_glsl()?;
  print!("{glsl}");
  Ok(())
}

fn main_with_clip_path(
  worker: &std::ffi::OsString,
  shader: &std::ffi::OsString,
  clip_path: &Path,
) -> Result<(), Failure> {
  let (film, facts) = run_film(clip_path)?;
  let mut surface = benchmark_surface(facts.size)?;
  surface.perform(Surface::draw(|pixels, _, _| {
    pixels.fill(0);
    Ok(())
  }))?;
  let Ok(logical) = surface.logical();
  let room = logical.ok_or("benchmark window did not configure")?;
  let size = facts.size;
  let part = main_part(room, size)?;
  main_wait_until(&mut surface)?;

  println!("{}×{} at {:.2} fps", size.width, size.height, facts.rate.0);
  let Ok(device) = Vulkan::new(PathBuf::from(worker));
  let gpu = Backend::Vulkan(&device, Path::new(shader));

  let frame = Duration::try_from_secs_f64(1.0 / facts.rate.0)?;
  let Ok(cores) = SystemProcessorBudget::run(cores());
  for backend in [Backend::Cpu, gpu, gpu, Backend::Cpu] {
    let output = Output {
      part,
      backend,
      cores,
      frame,
    };
    output.run(&mut surface, &film)?;
  }
  Ok(())
}

fn benchmark_surface(size: console_core_geometry::Size<u32>) -> Result<Surface, Failure> {
  let mut surface = Surface::run(Surface::connect())?;
  surface.perform(Surface::show(&Wanted {
    namespace: String::from("org.console.VideoBenchmark"),
    anchor: Anchor::Whole,
    size,
    margin: Margin::default(),
    keyboard: Keyboard::Declines,
    room: Room::Over,
    under: Under::None,
  }))?;
  Ok(surface)
}

fn main_part(
  room: console_core_geometry::Size<u32>,
  size: console_core_geometry::Size<u32>,
) -> Result<Part, Failure> {
  let (margin_width, margin_height) = match (
    room.width.checked_sub(size.width),
    room.height.checked_sub(size.height),
  ) {
    (Some(width), Some(height)) => (width, height),
    (None, _) | (_, None) => {
      return Err(Failure::from(format!(
        "benchmark needs a {}×{} viewport, but the output is {}×{}",
        size.width, size.height, room.width, room.height
      )));
    }
  };
  let x = i32::try_from(margin_width.within_limits_divide(2))?;
  let y = i32::try_from(margin_height.within_limits_divide(2))?;
  Ok(Part {
    at: Point { x, y },
    size,
  })
}

fn main_wait_until(surface: &mut Surface) -> Result<(), Failure> {
  let until = deadline(
    {
      let Ok(now) =
        console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
      now
    },
    Duration::from_millis(250),
  )?;
  wait_until(surface, until)?;
  let Ok(support) = surface.dma_buf_support();

  match support {
    DmaBufSupport::Available => {}
    DmaBufSupport::Unavailable => {
      return Err(Failure::from(
        "the compositor does not advertise linear RGBA DMA-BUF",
      ));
    }
  }

  Ok(())
}
