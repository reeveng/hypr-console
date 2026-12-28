//! Criterion workloads sharing the public client and protocol checks with the percentile tests.

use console_core_time::DurationArithmetic;
use super::*;
use console_operating_system::wayland::protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1;
use criterion::{Criterion, SamplingMode};

pub(super) enum Suite {
  Commits,
  Surfaces,
  Windows,
  Capture,
  Pointer,
}

pub(super) struct Tile {
  window: Window,
  dark: wl_buffer::WlBuffer,
  light: wl_buffer::WlBuffer,
}

pub(super) fn prepare(client: &mut Client, mode: &ActiveMode) -> Result<Vec<Tile>> {
  let mut tiles = Vec::new();

  match mode {
    ActiveMode::Criterion(Suite::Surfaces) => {
      for _ in 0..96 {
        let Ok(_unmapped) = client.surface();
      }
    }
    ActiveMode::Criterion(Suite::Windows) => {
      prepare_criterion(client, &mut tiles)?;
    }
    ActiveMode::Criterion(Suite::Commits | Suite::Capture | Suite::Pointer)
    | ActiveMode::Throughput(_)
    | ActiveMode::Paced(_)
    | ActiveMode::Input
    | ActiveMode::Pointer => {}
  }

  Ok(tiles)
}

fn prepare_criterion(client: &mut Client, tiles: &mut Vec<Tile>) -> Result<()> {
  for tag in 1..16 {
    client.events.configurations.clear();
    let window = client.configure_window("console-wayland-tile")?;
    let dark = client.color_buffer([0x33, 0x33, 0x33, 0xff])?;
    let light = client.color_buffer([0xbb, 0xbb, 0xbb, 0xff])?;
    frame(client, &window, &dark, tag)?;
    tiles.push(Tile {
      window,
      dark,
      light,
    });
  }

  client.events.configurations.clear();
  Ok(())
}

enum Work<'wire> {
  Batch(u32),
  Tiles(&'wire [Tile]),
  Capture {
    area: [i32; 4],
    damage: [i32; 2],
  },
  Motion {
    wire: &'wire ZwlrVirtualPointerV1,
    backlog: u32,
  },
}

impl WindowBenchmark<'_> {
  pub(super) fn compare(&mut self, suite: Suite, tiles: &[Tile]) -> Result<()> {
    let mut runner = Criterion::default()
      .without_plots()
      .sample_size(30)
      .warm_up_time(Duration::from_millis(500))
      .measurement_time(Duration::from_secs(2));

    match suite {
      Suite::Commits => {
        for size in [0, 1, 16, 128] {
          self.trial(&mut runner, &format!("batch_{size}"), Work::Batch(size))?;
        }
      }
      Suite::Surfaces => {
        for size in [1, 16, 128] {
          self.trial(&mut runner, &format!("surfaces_{size}"), Work::Batch(size))?;
        }
      }
      Suite::Windows => {
        self.compare_for_windows(tiles, &mut runner)?;
      }
      Suite::Capture => {
        self.compare_for_capture(&mut runner)?;
      }
      Suite::Pointer => {
        self.compare_for_pointer(&mut runner)?;
      }
    }

    Ok(())
  }

  fn compare_for_windows(&mut self, tiles: &[Tile], runner: &mut Criterion) -> Result<()> {
    self.trial(runner, "windows_sync", Work::Batch(0))?;
    self.trial(runner, "windows_one", Work::Batch(1))?;
    self.trial(runner, "windows_all", Work::Tiles(tiles))?;
    Ok(())
  }

  fn compare_for_capture(&mut self, runner: &mut Criterion) -> Result<()> {
    let area = capture_area()?;
    let [_, _, width, height] = area;
    let small = Work::Capture {
      area,
      damage: [64, 64],
    };
    self.trial(runner, "scaled_capture", small)?;
    self.prepare_partial_damage()?;
    let patch = Work::Capture {
      area,
      damage: [64, 64],
    };
    self.trial(runner, "partial_capture", patch)?;
    let full = Work::Capture {
      area,
      damage: [width, height],
    };
    self.trial(runner, "full_damage_capture", full)?;
    Ok(())
  }

  fn compare_for_pointer(&mut self, runner: &mut Criterion) -> Result<()> {
    let wire = self.virtual_pointer()?;

    for backlog in [0, 32] {
      let work = Work::Motion {
        wire: &wire,
        backlog,
      };
      self.trial(runner, &format!("pointer_{backlog}"), work)?;
    }

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit047_no_captured_permission",
    expect(
      explicit047_no_captured_permission,
      reason = "Criterion supplies an iteration count and the client owns the live connection"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit004_no_panic",
    expect(
      explicit004_no_panic,
      reason = "Criterion cannot return a protocol error from iter_custom, so a failed sample must fail the test"
    )
  )]
  fn trial(&mut self, runner: &mut Criterion, name: &str, work: Work<'_>) -> Result<()> {
    let mut ordinal = 0;
    let _warmup = self.measure_work(&work, &mut ordinal, 1)?;
    let mut group = runner.benchmark_group("wayland");
    let _sampling = group.sampling_mode(SamplingMode::Flat);
    let _result = group.bench_function(name, |bench| {
      bench.iter_custom(
        |count| match self.measure_work(&work, &mut ordinal, count) {
          Ok(elapsed) => elapsed,
          Err(fault) => panic!("measuring {name}: {fault}"),
        },
      );
    });
    group.finish();

    Ok(())
  }

  fn measure_work(&mut self, work: &Work<'_>, ordinal: &mut u32, count: u64) -> Result<Duration> {
    let Ok(started) = SystemMonotonicClock::observe();
    let mut motion_time = Duration::ZERO;

    for _ in 0..count {
      match *work {
        Work::Batch(size) => self.send_batch(size)?,
        Work::Tiles(tiles) => {
          for tile in tiles {
            let Ok(buffer) = alternating_buffer(*ordinal, [&tile.dark, &tile.light]);
            let Ok(()) = commit(&tile.window, buffer);
          }

          let Ok(buffer) = alternating_buffer(*ordinal, [&self.dark, &self.light]);
          let Ok(()) = commit(&self.window, buffer);
          self.client.roundtrip()?;
        }
        Work::Capture {
          area,
          damage: [width, height],
        } => {
          let Ok(buffer) = alternating_buffer(*ordinal, [&self.dark, &self.light]);
          let surface = &self.window.surface;
          surface.attach(Some(buffer), 0, 0);
          surface.damage(0, 0, width, height);
          surface.commit();
          let _image = desktop_shell::capture_region(self.client, area)?;
        }
        Work::Motion { wire, backlog } => {
          let motion = interaction::Motion {
            backlog,
            ordinal: *ordinal,
          };
          let elapsed = self.motion(wire, motion)?;
          motion_time = motion_time.within_limits_add(elapsed);
        }
      }

      *ordinal = ordinal.wrapping_add(1);
    }

    let Ok(wall) = SystemMonotonicClock::elapsed_since(started);
    Ok(match work {
      Work::Motion { .. } => motion_time,
      Work::Batch(_) | Work::Tiles(_) | Work::Capture { .. } => wall,
    })
  }
}
