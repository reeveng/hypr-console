use console_core_never::Never;
#[cfg(test)]
pub mod test_glyph_defs;

use console_core_font_reading::{
  FontRef,
  tables::colr::{CompositeMode, Extend},
  types::{BoundingBox, GlyphId, Point},
};
use serde::{Deserialize, Serialize};

use console_core_atomic_writes::{LocalFiles, whole};
use console_core_font_reading::types::Scalar;
use std::{env, fmt::Write, string::String};

use crate::{
  MetadataProvider,
  alloc::vec::Vec,
  color::{
    Brush, ColorPainter, ColorStop, transform::Transform, traversal_tests::test_glyph_defs::*,
  },
  setting::VariationSetting,
};

#[derive(Serialize, Deserialize, Default, PartialEq)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  explicit064_no_unvalidated_input,
  reason = "paint operations are read only from the compile-time include_str fixture for this test"
)]
struct PaintDump {
  glyph_id: u32,
  ops: Vec<PaintOps>,
}

impl From<Brush<'_>> for BrushParams {
  fn from(brush: Brush) -> Self {
    match brush {
      Brush::Solid {
        palette_index,
        alpha,
      } => BrushParams::Solid {
        palette_index,
        alpha,
      },
      Brush::LinearGradient {
        p0,
        p1,
        color_stops,
        extend,
      } => BrushParams::LinearGradient {
        p0,
        p1,
        color_stops: color_stops.to_vec(),
        extend,
      },
      Brush::RadialGradient {
        c0,
        r0,
        c1,
        r1,
        color_stops,
        extend,
      } => BrushParams::RadialGradient {
        c0,
        r0,
        c1,
        r1,
        color_stops: color_stops.to_vec(),
        extend,
      },
      Brush::SweepGradient {
        c0,
        start_angle,
        end_angle,
        color_stops,
        extend,
      } => BrushParams::SweepGradient {
        c0,
        start_angle,
        end_angle,
        color_stops: color_stops.to_vec(),
        extend,
      },
    }
  }
}

#[derive(Serialize, Deserialize, PartialEq)]
pub enum BrushParams {
  Solid {
    palette_index: u16,
    alpha: f32,
  },

  LinearGradient {
    p0: Point<f32>,
    p1: Point<f32>,
    color_stops: Vec<ColorStop>,
    extend: Extend,
  },
  RadialGradient {
    c0: Point<f32>,
    r0: f32,
    c1: Point<f32>,
    r1: f32,
    color_stops: Vec<ColorStop>,
    extend: Extend,
  },
  SweepGradient {
    c0: Point<f32>,
    start_angle: f32,
    end_angle: f32,
    color_stops: Vec<ColorStop>,
    extend: Extend,
  },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DumpTransform(Transform);

const NEARLY_EQUAL_TOLERANCE: f32 = 1.0 / 4096.0;

impl PartialEq<DumpTransform> for DumpTransform {
  fn eq(&self, other: &Self) -> bool {
    let a = &self.0;
    let b = &other.0;
    [
      (a.xx, b.xx),
      (a.xy, b.xy),
      (a.yx, b.yx),
      (a.yy, b.yy),
      (a.dx, b.dx),
      (a.dy, b.dy),
    ]
    .into_iter()
    .all(|(left, right)| (left - right).abs() < NEARLY_EQUAL_TOLERANCE)
  }
}

impl From<Transform> for DumpTransform {
  fn from(value: Transform) -> Self {
    Self(value)
  }
}

#[derive(Serialize, Deserialize, PartialEq)]
enum PaintOps {
  PushTransform {
    transform: DumpTransform,
  },
  PopTransform,
  PushClipGlyph {
    gid: u32,
  },
  PushClipBox {
    clip_box: BoundingBox<f32>,
  },
  PopClip,
  FillBrush {
    brush: BrushParams,
  },
  FillGlyph {
    gid: u32,
    transform: DumpTransform,
    brush: BrushParams,
  },
  PushLayer {
    composite_mode: u8,
  },
  PopLayer,
}

impl ColorPainter for PaintDump {
  fn push_transform(&mut self, transform: Transform) {
    self.ops.push(PaintOps::PushTransform {
      transform: <crate::color::traversal_tests::DumpTransform as ::core::convert::From<
        ::console_core_font_reading::types::Matrix<f32>,
      >>::from(transform),
    });
  }

  fn pop_transform(&mut self) {
    self.ops.push(PaintOps::PopTransform);
  }

  fn push_clip_glyph(&mut self, glyph: GlyphId) {
    self.ops.push(PaintOps::PushClipGlyph {
      gid: ({
        let Ok(value) = glyph.to_u32();
        value
      }),
    });
  }

  fn push_clip_box(&mut self, clip_box: BoundingBox<f32>) {
    self.ops.push(PaintOps::PushClipBox { clip_box });
  }

  fn pop_clip(&mut self) {
    self.ops.push(PaintOps::PopClip);
  }

  fn fill(&mut self, brush: Brush) {
    self.ops.push(PaintOps::FillBrush {
      brush: <crate::color::traversal_tests::BrushParams as ::core::convert::From<
        crate::color::Brush<'_>,
      >>::from(brush),
    });
  }

  fn fill_glyph(
    &mut self,
    glyph_id: GlyphId,
    transform: Option<Transform>,
    brush: Brush,
  ) -> Result<(), Never> {
    self.ops.push(PaintOps::FillGlyph {
      gid: ({
        let Ok(value) = glyph_id.to_u32();
        value
      }),
      transform: <crate::color::traversal_tests::DumpTransform as ::core::convert::From<
        ::console_core_font_reading::types::Matrix<f32>,
      >>::from(match transform {
        Some(matrix) => matrix,
        None => Transform::default(),
      }),
      brush: <crate::color::traversal_tests::BrushParams as ::core::convert::From<
        crate::color::Brush<'_>,
      >>::from(brush),
    });

    Ok(())
  }

  fn push_layer(&mut self, composite_mode: CompositeMode) {
    self.ops.push(PaintOps::PushLayer {
      composite_mode: {
        let Ok(raw) = composite_mode.to_raw();
        let Ok(value) = u8::from_raw(raw);
        value
      },
    });
  }

  fn pop_layer(&mut self) -> Result<(), Never> {
    self.ops.push(PaintOps::PopLayer);

    Ok(())
  }
}

impl PaintDump {
  #[must_use]
  pub fn new(gid: u32) -> Result<Self, Never> {
    Ok(Self {
      glyph_id: gid,
      ..Default::default()
    })
  }
}

#[must_use]
fn location_to_filename<I>(set_name: &str, settings: I) -> Result<String, Never>
where
  I: IntoIterator,
  I::Item: Into<VariationSetting>,
{
  let formatted_settings: Vec<String> = settings
    .into_iter()
    .map(|entry| {
      let entry_setting = <_ as ::core::convert::Into<crate::setting::Setting<f32>>>::into(entry);
      format!("{:}_{:}", entry_setting.selector, entry_setting.value)
    })
    .collect();
  let Ok(fixed_index) = console_core_number_conversion::fixed_index(formatted_settings.len());
  let suffix = match fixed_index {
    0 => String::new(),
    _ => format!("_{}", formatted_settings.join("_")),
  };

  Ok(format!("colrv1_{}{}", set_name.to_lowercase(), suffix))
}

#[allow(
  unknown_lints,
  explicit026_env_read_once,
  reason = "REBASELINE_COLRV1_TESTS is the opt-in switch owned by these color glyph fixture tests"
)]
fn should_rebaseline() -> Result<crate::explicit_answers::Rebaseline, Never> {
  use crate::explicit_answers::Rebaseline;
  Ok(match env::var("REBASELINE_COLRV1_TESTS") {
    Ok(_requested) => Rebaseline::Required,
    Err(env::VarError::NotPresent | env::VarError::NotUnicode(_)) => Rebaseline::Unneeded,
  })
}

fn colrv1_traversal_test(
  set_name: &str,
  test_chars: &[char],
  settings: &[(&str, f32)],
  required_format: crate::color::ColorGlyphFormat,
) -> Result<(), std::io::Error> {
  use crate::explicit_answers::Rebaseline;
  let font =
    FontRef::new(console_core_font_fixtures::COLRV0V1_VARIABLE).map_err(std::io::Error::other)?;
  let Ok(location) = font.axes().location(settings);
  let Ok(coords) = location.coords();
  let Ok(mode) = should_rebaseline();
  let expected = match mode {
    Rebaseline::Required => "",
    Rebaseline::Unneeded => console_core_font_fixtures::colrv1_json::expected(set_name, settings)
      .map_err(std::io::Error::other)?,
  };
  let mut lines = expected.lines();
  let mut replacement = String::new();

  for codepoint in test_chars {
    let Ok(mapped) = font.charmap().map(*codepoint);
    let gid =
      mapped.ok_or_else(|| std::io::Error::other(format!("no glyph for {codepoint:?}")))?;
    let Ok(identifier) = gid.to_u32();
    let Ok(mut actual) = PaintDump::new(identifier);
    let Ok(entry) = font.color_glyphs().get_with_format(gid, required_format);
    let glyph =
      entry.ok_or_else(|| std::io::Error::other(format!("missing color glyph {identifier}")))?;
    glyph.paint(coords, &mut actual).map_err(|fault| {
      std::io::Error::other(format!("glyph {identifier} failed to paint with {fault:?}"))
    })?;

    match mode {
      Rebaseline::Required => {
        let json = serde_json::to_string(&actual).map_err(std::io::Error::other)?;
        writeln!(replacement, "{json}").map_err(std::io::Error::other)?;
      }
      Rebaseline::Unneeded => {
        let line = lines.next().ok_or_else(|| {
          std::io::Error::other(format!("missing expectation for glyph {identifier}"))
        })?;
        let reference = serde_json::from_str::<PaintDump>(line).map_err(std::io::Error::other)?;
        assert!(
          reference == actual,
          "unexpected paint operations for glyph {identifier} in {set_name}"
        );
      }
    }
  }

  match mode {
    Rebaseline::Required => {
      let Ok(name) = location_to_filename(set_name, settings);
      let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| std::io::Error::other("missing crate parent"))?;
      let mut components = std::path::Path::new(&name).components();
      let file = match (components.next(), components.next()) {
        (Some(std::path::Component::Normal(file)), None) => file,
        (None, _)
        | (Some(_), Some(_))
        | (
          Some(
            std::path::Component::ParentDir
            | std::path::Component::CurDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_),
          ),
          None,
        ) => return Err(std::io::Error::other("invalid color fixture name")),
      };
      #[cfg_attr(
        dylint_lib = "explicit086_no_climbing_join",
        expect(
          explicit086_no_climbing_join,
          reason = "the component check above accepts exactly one normal file name"
        )
      )]
      let path = root
        .join("console-core-font-fixtures/test_data/colrv1_json")
        .join(file);
      LocalFiles::run(whole(&path, replacement.as_bytes())).map_err(std::io::Error::other)
    }
    Rebaseline::Unneeded => {
      assert_eq!(lines.next(), None);
      Ok(())
    }
  }
}

#[allow(
  unknown_lints,
  explicit080_macro_budget,
  reason = "one row supplies the name, glyph set and variation coordinates for each of the 48 separately runnable COLRv1 tests"
)]
macro_rules! colrv1_traversal_tests {
        ($($test_name:ident: $glyph_set:ident, $settings:expr,)*) => {
        $(
            #[test]
            fn $test_name() -> Result<(), std::io::Error> {
                colrv1_traversal_test(stringify!($glyph_set), $glyph_set, $settings, crate::color::ColorGlyphFormat::ColrV1)
            }
        )*
    }
}

colrv1_traversal_tests!(
clipbox_default:CLIPBOX,&[],
clipbox_var_1:CLIPBOX, &[("CLIO", 200.0)],
comp_mode_default:COMPOSITE_MODE,&[],
extend_mode_default:EXTEND_MODE,&[],
extend_mode_var1:EXTEND_MODE,&[("COL1", -0.25), ("COL3", 0.25)],
extend_mode_var2:EXTEND_MODE,&[("COL1", 0.5), ("COL3", -0.5)],
extend_mode_var3:EXTEND_MODE,&[("COL3", 0.5)],
extend_mode_var4:EXTEND_MODE,&[("COL3", 1.0)],
extend_mode_var5:EXTEND_MODE,&[("COL1", -1.5)],
extend_mode_var6:EXTEND_MODE,&[("GRR0", -200.0), ("GRR1", -300.0)],
extend_mode_var7:EXTEND_MODE,&[("GRX0", -1000.0), ("GRX1", -1000.0), ("GRR0", -1000.0), ("GRR1", -900.0)],
extend_mode_var8:EXTEND_MODE,&[("GRX0", 1000.0), ("GRX1", -1000.0), ("GRR0", -1000.0), ("GRR1", 200.0)],
extend_mode_var9:EXTEND_MODE,&[("GRR0", -50.0), ("COL3", -2.0), ("COL2", -2.0), ("COL1", -0.9)],
extend_mode_var10:EXTEND_MODE,&[("GRR0", -50.0), ("COL3", -2.0), ("COL2", -2.0), ("COL1", -1.1)],
extend_mode_var11:EXTEND_MODE,&[("COL3", 1.0), ("COL2", 1.5), ("COL1", 2.0)],
extend_mode_var12:EXTEND_MODE,&[("COL2", -0.3)],
extend_mode_var13:EXTEND_MODE,&[("GRR0", 430.0), ("GRR1", 40.0)],
foreground_color_default:FOREGROUND_COLOR,&[],
gradient_skewed:GRADIENT_P2_SKEWED,&[],
gradient_stops_repeat:GRADIENT_STOPS_REPEAT,&[],
paint_rotate_default:PAINT_ROTATE,&[],
paint_rotate_var1:PAINT_ROTATE,&[("ROTA", 40.0)],
paint_rotate_var2:PAINT_ROTATE,&[("ROTX", -250.0), ("ROTY", -250.0)],
paint_scale_default:PAINT_SCALE,&[],
paint_scale_var1:PAINT_SCALE,&[("SCOX", 200.0), ("SCOY", 200.0)],
paint_scale_var2:PAINT_SCALE,&[("SCSX", 0.25), ("SCOY", 0.25)],
paint_scale_var3:PAINT_SCALE,&[("SCSX", -1.0), ("SCOY", -1.0)],
paint_skew_default:PAINT_SKEW,&[],
paint_skew_var1:PAINT_SKEW,&[("SKXA", 20.0)],
paint_skew_var2:PAINT_SKEW,&[("SKYA", 20.0)],
paint_skew_var3:PAINT_SKEW,&[("SKCX", 200.0),("SKCY", 200.0)],
paint_transform_default:PAINT_TRANSFORM,&[],
paint_translate_default:PAINT_TRANSLATE,&[],
paint_translate_var_1:PAINT_TRANSLATE,&[("TLDX", 100.0), ("TLDY", 100.0)],
paint_sweep_default:SWEEP_VARSWEEP,&[],
paint_sweep_var1:SWEEP_VARSWEEP,&[("SWPS", 0.0)],
paint_sweep_var2:SWEEP_VARSWEEP,&[("SWPS", 90.0)],
paint_sweep_var3:SWEEP_VARSWEEP,&[("SWPE", -90.0)],
paint_sweep_var4:SWEEP_VARSWEEP,&[("SWPE", -45.0)],
paint_sweep_var5:SWEEP_VARSWEEP,&[("SWPS", -45.0),("SWPE", 45.0)],
paint_sweep_var6:SWEEP_VARSWEEP,&[("SWC1", -0.25), ("SWC2", 0.083333333), ("SWC3", 0.083333333), ("SWC4", 0.25)],
paint_sweep_var7:SWEEP_VARSWEEP,&[("SWPS", 45.0), ("SWPE", -45.0), ("SWC1", -0.25), ("SWC2", -0.416687), ("SWC3", -0.583313), ("SWC4", -0.75)],
variable_alpha_default:VARIABLE_ALPHA,&[],
variable_alpha_var1:VARIABLE_ALPHA,&[("APH1", -0.7)],
variable_alpha_var2:VARIABLE_ALPHA,&[("APH2", -0.7), ("APH3", -0.2)],
nocycle_multi_colrglyph:NO_CYCLE_MULTI_COLRGLYPH,&[],
sweep_coincident:SWEEP_COINCIDENT,&[],
paint_glyph_nested:PAINT_GLYPH_NESTED,&[],
);

#[test]
fn colored_circles() -> Result<(), std::io::Error> {
  colrv1_traversal_test(
    "COLORED_CIRCLES_V0",
    COLORED_CIRCLES_V0,
    &[],
    crate::color::ColorGlyphFormat::ColrV0,
  )
}
