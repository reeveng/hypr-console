//! CPU and shared-memory costs at the Legion Go's 2.5x scale. The nested
//! compositor test measures the independent input-to-output path.
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply};
use std::collections::BTreeMap;
use std::error::Error;
use std::hint::black_box;

use console_compositor::{Filling, Floating, Pinned, Window};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_panel_user_interface::ui::shapes::Pixels;
use console_core_time::Duration;
use console_panel_user_interface::ui::painting::{Frame, onto};
use console_panel_user_interface::ui::surface::standing::PreparedFrame;
use console_application_overview::{
  CachedMetrics, Dragged, PlaceId, Scene, Stroke, TextMetrics, carried, compose, dropped,
  landing, moving_tile, overview, places, render,
};
use criterion::{BatchSize, BenchmarkGroup, Criterion, measurement::WallTime};

const HANDHELD: Frame = Frame {
  points: Size {
    width: 1024,
    height: 640,
  },
  device: Size {
    width: 2560,
    height: 1600,
  },
};

fn windows() -> Result<Vec<Window>, Never> {
  Ok(
    (0_i64..12)
      .map(|id| {
        let workspace = id.within_limits_divide(3).within_limits_add(1);
        Window {
          address: id.to_string(),
          title: String::new(),
          first_class: format!("Application {id}"),
          first_title: String::new(),
          workspace,
          workspace_named: workspace.to_string(),
          monitor: Some(0),
          floating: Floating::No,
          pinned: Pinned::No,
          filling: Filling::None,
          at: (id.wrapping_rem(3).within_limits_multiply(341), 0),
          size: (341, 640),
          pid: 1,
        }
      })
      .collect(),
  )
}

fn prepare(scene: &Scene<'_>, metrics: &CachedMetrics) -> std::io::Result<PreparedFrame> {
  let Ok(shapes) = compose(scene, metrics);
  PreparedFrame::try_paint(HANDHELD.device, |pixels| {
    shapes
      .paint(pixels, HANDHELD, Point::default())
      .map_err(std::io::Error::other)
  })
}

fn painting(
  group: &mut BenchmarkGroup<'_, WallTime>,
  labels: &Scene<'_>,
  pictured: &Scene<'_>,
  dragging: &Scene<'_>,
) -> std::io::Result<()> {
  let cached = CachedMetrics::default();

  for scene in [labels, pictured, dragging] {
    let _verified = prepare(scene, &cached)?;
  }

  group.bench_function("open_label_frame_to_shm", |b| {
    b.iter(|| prepare(black_box(labels), &cached))
  });
  group.bench_function("preview_shapes", |b| {
    b.iter(|| render(black_box(pictured), &TextMetrics))
  });
  group.bench_function("borrowed_preview_shapes", |b| {
    b.iter(|| compose(black_box(pictured), &TextMetrics))
  });
  group.bench_function("cached_preview_shapes", |b| {
    b.iter(|| compose(black_box(pictured), &cached))
  });
  group.bench_function("preview_frame_to_shm", |b| {
    b.iter(|| prepare(black_box(pictured), &cached))
  });

  group.bench_function("borrowed_drag_repaint", |b| {
    b.iter_batched_ref(
      || {
        vec![
          0;
          2560_usize
            .within_limits_multiply(1600)
            .within_limits_multiply(4)
        ]
      },
      |pixels| {
        let Ok(plan) = compose(black_box(dragging), &cached);
        plan.paint(pixels, HANDHELD, Point::default())
      },
      BatchSize::PerIteration,
    )
  });

  for (name, scene) in [("preview_frame", pictured), ("full_drag_repaint", dragging)] {
    group.bench_function(name, |b| {
      b.iter_batched_ref(
        || {
          vec![
            0;
            2560_usize
              .within_limits_multiply(1600)
              .within_limits_multiply(4)
          ]
        },
        |pixels| {
          let Ok(shapes) = render(black_box(scene), &TextMetrics);
          onto(black_box(pixels), HANDHELD, &shapes)
        },
        BatchSize::PerIteration,
      )
    });
  }

  Ok(())
}

fn previews(open: &[Window]) -> Result<BTreeMap<String, Pixels>, Never> {
  Ok(
    open
      .iter()
      .map(|window| {
        let Ok(pixels) = Pixels::packed(
          Size {
            width: 427,
            height: 800,
          },
          vec![
            255;
            427_usize
              .within_limits_multiply(800)
              .within_limits_multiply(4)
          ],
        );
        (window.address.clone(), pixels)
      })
      .collect(),
  )
}

fn pickup(laid: &console_application_overview::Overview) -> Result<Dragged, Box<dyn Error>> {
  let tile = laid
    .cards
    .first()
    .and_then(|card| card.tiles.first())
    .ok_or("missing tile")?;
  Ok(Dragged {
    address: tile.address.clone(),
    frame: tile.frame,
    stroke: Stroke {
      from: tile.frame.at,
      at: Point { x: 550.0, y: 240.0 },
    },
  })
}

fn main() -> Result<(), Box<dyn Error>> {
  let mut criterion = Criterion::default().configure_from_args();
  let wearing = console_device_palette::bundled()?;
  let Ok(open) = windows();
  let Ok(grouped) = places(open.clone());
  let Ok(laid) = overview(&grouped, HANDHELD.points);
  let held = pickup(&laid)?;
  let labels = Scene {
    overview: &laid,
    front: Some(PlaceId(1)),
    pictures: &BTreeMap::new(),
    chosen: None,
    held: None,
    landing: None,
    resizing: None,
    wearing: &wearing,
  };
  let Ok(pictures) = previews(&open);
  let pictured = Scene {
    pictures: &pictures,
    ..labels
  };
  let Ok(target) = landing(&laid, &held);
  let dragging = Scene {
    held: Some(&held),
    landing: target,
    ..pictured
  };
  let mut group = criterion.benchmark_group("overview/12_windows_2560x1600");
  group
    .sample_size(20)
    .warm_up_time(Duration::from_millis(300))
    .measurement_time(Duration::from_secs(2));
  group.bench_function("group_and_layout", |b| {
    b.iter_batched(
      || open.clone(),
      |clients| {
        let Ok(cards) = places(clients);
        overview(&cards, HANDHELD.points)
      },
      BatchSize::SmallInput,
    )
  });
  painting(&mut group, &labels, &pictured, &dragging)?;
  group.bench_function("lift_preview_shapes", |b| {
    b.iter(|| moving_tile(black_box(&dragging), &TextMetrics))
  });
  group.bench_function("motion_target_and_position", |b| {
    b.iter(|| {
      let moving = black_box(&held);
      (landing(&laid, moving), moving.following())
    })
  });
  group.bench_function("drop_to_command", |b| {
    b.iter(|| {
      let Ok(destination) = dropped(&laid, &held.address, black_box(held.stroke.at));
      carried(&held.address, destination)
    })
  });
  group.finish();
  criterion.final_summary();
  Ok(())
}
