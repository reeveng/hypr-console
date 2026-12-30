use euclid::default::Point2D;
use euclid::Trig;
use num_traits::{Float, FromPrimitive};
use console_core_color::Srgba;
use std::fmt;
use std::sync::{Arc, Mutex};

#[derive(Clone, PartialEq, Debug, Copy, Eq)]
pub enum FillStyle {
    Solid,
    Hachure,
    ZigZag,
    CrossHatch,
    Dots,
    Dashed,
    ZigZagLine,
}

impl fmt::Display for FillStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            FillStyle::Solid => "Solid",
            FillStyle::Hachure => "Hachure",
            FillStyle::ZigZag => "ZigZag",
            FillStyle::CrossHatch => "CrossHatch",
            FillStyle::Dots => "Dots",
            FillStyle::Dashed => "Dashed",
            FillStyle::ZigZagLine => "ZigZagLine",
        };
        f.write_str(s)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LineJoin {
    Miter { limit: f64 },
    Round,
    Bevel,
}

impl LineJoin {
    pub const DEFAULT_MITER_LIMIT: f64 = 10.0;
}

impl Default for LineJoin {
    fn default() -> Self {
        LineJoin::Miter {
            limit: LineJoin::DEFAULT_MITER_LIMIT,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RoughJsSeed {
    number_bits: u64,
}

impl RoughJsSeed {
    #[must_use]
    pub const fn new(number: f64) -> Self {
        Self {
            number_bits: number.to_bits(),
        }
    }

    #[must_use]
    pub const fn number(self) -> f64 {
        f64::from_bits(self.number_bits)
    }

    #[must_use]
    pub fn may_use_math_random(self) -> bool {
        #[must_use]
        fn reaches_fallback(number: f64) -> bool {
            !javascript_truthy(number) || javascript_to_uint32(number) == 0
        }

        let number = self.number();
        reaches_fallback(number) || (javascript_truthy(number) && reaches_fallback(number + 1.0))
    }

    #[must_use]
    pub(crate) fn for_second_stroke(self) -> Self {
        let number = self.number();
        let number_2 = match {
            let _explicit_decision = ::core::primitive::bool::then_some(javascript_truthy(number), ());
            _explicit_decision
        } {
            ::core::option::Option::Some(()) => {
                number + 1.0
            },
            ::core::option::Option::None => {
                number
            },
        };
        Self::new(number_2)
    }
}

#[derive(Clone, Debug)]
struct DeterministicMathRandom {
    state: u64,
}

impl DeterministicMathRandom {
    #[must_use]
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next(&mut self) -> f64 {

        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.state;
        value = (value ^ ::core::primitive::u64::wrapping_shr(value, 30_u32)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ ::core::primitive::u64::wrapping_shr(value, 27_u32)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^= ::core::primitive::u64::wrapping_shr(value, 31_u32);
        (::core::primitive::u64::wrapping_shr(value, 11_u32) as f64) / 9_007_199_254_740_992.0
    }
}

#[derive(Clone, Debug)]
pub struct RoughMathRandom {
    initial_seed: u64,
    state: Arc<Mutex<DeterministicMathRandom>>,
    #[cfg(feature = "host-random")]
    uses_host_random: bool,
}

impl RoughMathRandom {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self {
            initial_seed: seed,
            state: Arc::new(Mutex::new(DeterministicMathRandom::new(seed))),
            #[cfg(feature = "host-random")]
            uses_host_random: false,
        }
    }

    #[cfg(feature = "host-random")]
    fn host() -> Self {
        Self {
            initial_seed: 0,
            state: Arc::new(Mutex::new(DeterministicMathRandom::new(0))),
            uses_host_random: true,
        }
    }

    #[must_use]
    fn legacy(seed: u64) -> Self {
        #[cfg(feature = "host-random")]
        {
            let _ = seed;
            Self::host()
        }

        #[cfg(not(feature = "host-random"))]
        {
            Self::new(seed)
        }
    }

    #[must_use]
    pub const fn initial_seed(&self) -> u64 {
        self.initial_seed
    }

    #[must_use]
    pub fn isolated_copy(&self) -> Self {
        #[cfg(feature = "host-random")]
        if self.uses_host_random {
            return Self::host();
        }
        Self::new(self.initial_seed)
    }

    #[must_use]
    fn next(&self) -> f64 {
        #[cfg(feature = "host-random")]
        if self.uses_host_random {
            return rand::random();
        }
        self.state
            .lock()
            .expect("Rough Math.random stream mutex poisoned")
            .next()
    }
}

#[derive(Clone, Debug)]
pub struct RoughRandomness {
    seed: RoughJsSeed,
    math_random: RoughMathRandom,
}

impl RoughRandomness {
    #[must_use]
    pub fn new(seed: RoughJsSeed, math_random: RoughMathRandom) -> Self {
        Self { seed, math_random }
    }

    #[must_use]
    pub const fn seed(&self) -> RoughJsSeed {
        self.seed
    }

    #[must_use]
    pub const fn math_random(&self) -> &RoughMathRandom {
        &self.math_random
    }

    #[must_use]
    pub fn isolated_copy(&self) -> Self {
        Self::new(self.seed, self.math_random.isolated_copy())
    }

    #[must_use]
    pub(crate) fn for_second_stroke(&self) -> Self {
        Self {
            seed: self.seed.for_second_stroke(),
            math_random: self.math_random.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RoughRandomizer {
    number: f64,
    math_random: RoughMathRandom,
}

impl RoughRandomizer {
    #[must_use]
    fn new(randomness: &RoughRandomness) -> Self {
        Self {
            number: randomness.seed.number(),
            math_random: randomness.math_random.clone(),
        }
    }

    fn next(&mut self) -> f64 {
        match {
            let _explicit_decision = ::core::primitive::bool::then_some(!javascript_truthy(self.number), ());
            _explicit_decision
        } {
            ::core::option::Option::Some(()) => {
                return self.math_random.next();
            },
            ::core::option::Option::None => {},
        }



        let product = 48_271_u32.wrapping_mul(javascript_to_uint32(self.number));
        let signed = ::core::primitive::u32::cast_signed(product);
        self.number = f64::from(signed);
        f64::from(signed & 0x7fff_ffff) / 2_147_483_648.0
    }
}

#[must_use]
fn javascript_truthy(number: f64) -> bool {
    !::core::matches!(::core::primitive::f64::classify(number), ::core::num::FpCategory::Zero) && !number.is_nan()
}

#[must_use]
fn javascript_to_uint32(number: f64) -> u32 {
    match {
        let _explicit_decision = ::core::primitive::bool::then_some(!number.is_finite() || ::core::matches!(::core::primitive::f64::classify(number), ::core::num::FpCategory::Zero), ());
        _explicit_decision
    } {
        ::core::option::Option::Some(()) => {
            return 0;
        },
        ::core::option::Option::None => {},
    }



    let bits = number.to_bits();
    let negative = ::core::primitive::u64::wrapping_shr(bits, 63_u32) != 0;
    let exponent = ::core::primitive::i32::wrapping_sub((::core::primitive::u64::wrapping_shr(bits, 52_u32) & 0x7ff) as i32, 1023);

    match {
        let _explicit_decision = ::core::primitive::bool::then_some(exponent < 0, ());
        _explicit_decision
    } {
        ::core::option::Option::Some(()) => {
            return 0;
        },
        ::core::option::Option::None => {},
    }

    let significand = ::core::primitive::u64::wrapping_shl(1_u64, 52_u32) | (bits & ::core::primitive::u64::wrapping_sub(::core::primitive::u64::wrapping_shl(1_u64, 52_u32), 1));
    let shift = ::core::primitive::i32::wrapping_sub(exponent, 52);
    let magnitude = match {
        let _explicit_decision = ::core::primitive::bool::then_some(shift >= 32, ());
        _explicit_decision
    } {
        ::core::option::Option::Some(()) => {
            0
        },
        ::core::option::Option::None => match {
            let _explicit_decision = ::core::primitive::bool::then_some(shift >= 0, ());
            _explicit_decision
        } {
            ::core::option::Option::Some(()) => {
                (significand as u32).wrapping_shl(::core::primitive::i32::cast_unsigned(shift))
            },
            ::core::option::Option::None => {
                ::core::primitive::u64::wrapping_shr(significand, ::core::primitive::i32::cast_unsigned(::core::primitive::i32::wrapping_neg(shift))) as u32
            },
        },
    };

    match ::core::primitive::bool::then_some(negative, ()) {
        ::core::option::Option::Some(()) => {
            magnitude.wrapping_neg()
        },
        ::core::option::Option::None => {
            magnitude
        },
    }
}

#[derive(Clone)]
pub struct Options {
    pub max_randomness_offset: Option<f32>,
    pub roughness: Option<f32>,
    pub bowing: Option<f32>,
    pub stroke: Option<Srgba>,
    pub stroke_width: Option<f32>,
    pub curve_fitting: Option<f32>,
    pub curve_tightness: Option<f32>,
    pub curve_step_count: Option<f32>,
    pub fill: Option<Srgba>,
    pub fill_style: Option<FillStyle>,
    pub fill_weight: Option<f32>,
    pub hachure_angle: Option<f32>,
    pub hachure_gap: Option<f32>,
    pub simplification: Option<f32>,
    pub dash_offset: Option<f32>,
    pub dash_gap: Option<f32>,
    pub zigzag_offset: Option<f32>,
    pub randomness: RoughRandomness,
    pub stroke_line_dash: Option<Vec<f64>>,
    pub stroke_line_dash_offset: Option<f64>,
    pub line_cap: Option<LineCap>,
    pub line_join: Option<LineJoin>,
    pub fill_line_dash: Option<Vec<f64>>,
    pub fill_line_dash_offset: Option<f64>,
    pub disable_multi_stroke: Option<bool>,
    pub disable_multi_stroke_fill: Option<bool>,
    pub preserve_vertices: Option<bool>,
    pub fixed_decimal_place_digits: Option<f32>,


    pub(crate) randomizer: Option<RoughRandomizer>,
}

#[derive(Clone, Debug)]
pub struct OptionsBuilder {
    max_randomness_offset: Option<f32>,
    roughness: Option<f32>,
    bowing: Option<f32>,
    stroke: Option<Srgba>,
    stroke_width: Option<f32>,
    curve_fitting: Option<f32>,
    curve_tightness: Option<f32>,
    curve_step_count: Option<f32>,
    fill: Option<Srgba>,
    fill_style: Option<FillStyle>,
    fill_weight: Option<f32>,
    hachure_angle: Option<f32>,
    hachure_gap: Option<f32>,
    simplification: Option<f32>,
    dash_offset: Option<f32>,
    dash_gap: Option<f32>,
    zigzag_offset: Option<f32>,
    randomness: Option<RoughRandomness>,
    stroke_line_dash: Option<Vec<f64>>,
    stroke_line_dash_offset: Option<f64>,
    line_cap: Option<LineCap>,
    line_join: Option<LineJoin>,
    fill_line_dash: Option<Vec<f64>>,
    fill_line_dash_offset: Option<f64>,
    disable_multi_stroke: Option<bool>,
    disable_multi_stroke_fill: Option<bool>,
    preserve_vertices: Option<bool>,
    fixed_decimal_place_digits: Option<f32>,
}

impl Default for OptionsBuilder {
    fn default() -> Self {
        Self {
            max_randomness_offset: Some(2.0),
            roughness: Some(1.0),
            bowing: Some(2.0),
            stroke: Some(Srgba::from([0.0, 0.0, 0.0, 1.0])),
            stroke_width: Some(1.0),
            curve_fitting: Some(0.95),
            curve_tightness: Some(0.0),
            curve_step_count: Some(9.0),
            fill: None,
            fill_style: None,
            fill_weight: Some(-1.0),
            hachure_angle: Some(-41.0),
            hachure_gap: Some(-1.0),
            simplification: Some(1.0),
            dash_offset: Some(-1.0),
            dash_gap: Some(-1.0),
            zigzag_offset: Some(-1.0),
            randomness: None,
            stroke_line_dash: None,
            stroke_line_dash_offset: None,
            line_cap: None,
            line_join: None,
            fill_line_dash: None,
            fill_line_dash_offset: None,
            disable_multi_stroke: Some(false),
            disable_multi_stroke_fill: Some(false),
            preserve_vertices: Some(false),
            fixed_decimal_place_digits: None,
        }
    }
}

macro_rules! options_builder_setters {
    ($($field:ident: $value:ty),+ $(,)?) => {
        impl OptionsBuilder {
            $(
                pub fn $field(&mut self, value: $value) -> &mut Self {
                    self.$field = Some(value);
                    self
                }
            )+
        }
    };
}

options_builder_setters! {
    max_randomness_offset: f32,
    roughness: f32,
    bowing: f32,
    stroke: Srgba,
    stroke_width: f32,
    curve_fitting: f32,
    curve_tightness: f32,
    curve_step_count: f32,
    fill: Srgba,
    fill_style: FillStyle,
    fill_weight: f32,
    hachure_angle: f32,
    hachure_gap: f32,
    simplification: f32,
    dash_offset: f32,
    dash_gap: f32,
    zigzag_offset: f32,
    randomness: RoughRandomness,
    stroke_line_dash: Vec<f64>,
    stroke_line_dash_offset: f64,
    line_cap: LineCap,
    line_join: LineJoin,
    fill_line_dash: Vec<f64>,
    fill_line_dash_offset: f64,
    disable_multi_stroke: bool,
    disable_multi_stroke_fill: bool,
    preserve_vertices: bool,
    fixed_decimal_place_digits: f32,
}

impl OptionsBuilder {
    pub fn seed(&mut self, value: u64) -> &mut Self {
        self.randomness = Some(RoughRandomness::new(
            RoughJsSeed::new(value as f64),
            RoughMathRandom::legacy(value),
        ));
        self
    }

    pub fn build(&self) -> Result<Options, OptionsBuilderError> {
        let randomness = self
            .randomness
            .clone()
            .ok_or(OptionsBuilderError::MissingRandomness)?;
        Ok(Options {
            max_randomness_offset: self.max_randomness_offset,
            roughness: self.roughness,
            bowing: self.bowing,
            stroke: self.stroke,
            stroke_width: self.stroke_width,
            curve_fitting: self.curve_fitting,
            curve_tightness: self.curve_tightness,
            curve_step_count: self.curve_step_count,
            fill: self.fill,
            fill_style: self.fill_style,
            fill_weight: self.fill_weight,
            hachure_angle: self.hachure_angle,
            hachure_gap: self.hachure_gap,
            simplification: self.simplification,
            dash_offset: self.dash_offset,
            dash_gap: self.dash_gap,
            zigzag_offset: self.zigzag_offset,
            randomness,
            stroke_line_dash: self.stroke_line_dash.clone(),
            stroke_line_dash_offset: self.stroke_line_dash_offset,
            line_cap: self.line_cap,
            line_join: self.line_join,
            fill_line_dash: self.fill_line_dash.clone(),
            fill_line_dash_offset: self.fill_line_dash_offset,
            disable_multi_stroke: self.disable_multi_stroke,
            disable_multi_stroke_fill: self.disable_multi_stroke_fill,
            preserve_vertices: self.preserve_vertices,
            fixed_decimal_place_digits: self.fixed_decimal_place_digits,
            randomizer: None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionsBuilderError {
    MissingRandomness,
}

impl fmt::Display for OptionsBuilderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingRandomness => formatter.write_str(
                "randomness must be supplied through the operation-owned RoughRandomness contract",
            ),
        }
    }
}

impl std::error::Error for OptionsBuilderError {}

impl Options {
    pub fn random(&mut self) -> f64 {




        self.randomizer
            .get_or_insert_with(|| RoughRandomizer::new(&self.randomness))
            .next()
    }

    pub fn set_hachure_angle(&mut self, angle: Option<f32>) -> &mut Self {
        self.hachure_angle = angle;
        self
    }

    pub fn set_hachure_gap(&mut self, gap: Option<f32>) -> &mut Self {
        self.hachure_gap = gap;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{
        javascript_to_uint32, Options, OptionsBuilder, RoughJsSeed, RoughMathRandom,
        RoughRandomness,
    };

    fn sequence(seed: f64) -> Vec<f64> {
        let mut options = OptionsBuilder::default()
            .randomness(RoughRandomness::new(
                RoughJsSeed::new(seed),
                RoughMathRandom::new(7),
            ))
            .build()
            .unwrap();
        (0..4).map(|_| options.random()).collect()
    }

    #[test]
    fn options_require_an_explicit_randomness_contract() {
        assert!(OptionsBuilder::default().build().is_err());
    }

    #[test]
    fn falsy_seed_uses_a_stable_nonconstant_fallback_sequence() {
        let first = sequence(0.0);
        assert_eq!(first, sequence(0.0));
        assert!(first.windows(2).all(|pair| pair[0] != pair[1]));
        assert_ne!(first, sequence(1.0));
    }

    #[test]
    fn cloned_math_random_handles_continue_one_shared_ordered_stream() {
        let shared = RoughMathRandom::new(7);
        let mut first = OptionsBuilder::default()
            .randomness(RoughRandomness::new(RoughJsSeed::new(0.0), shared.clone()))
            .build()
            .unwrap();
        let mut second = OptionsBuilder::default()
            .randomness(RoughRandomness::new(RoughJsSeed::new(0.0), shared))
            .build()
            .unwrap();
        let split = [
            first.random(),
            first.random(),
            second.random(),
            second.random(),
        ];

        let mut continuous = OptionsBuilder::default()
            .randomness(RoughRandomness::new(
                RoughJsSeed::new(0.0),
                RoughMathRandom::new(7),
            ))
            .build()
            .unwrap();
        let expected = [
            continuous.random(),
            continuous.random(),
            continuous.random(),
            continuous.random(),
        ];
        assert_eq!(split, expected);
    }

    #[test]
    fn javascript_number_is_coerced_only_when_imul_runs() {
        let fallback = sequence(0.0);
        let power_of_two = sequence(4_294_967_296.0);
        assert_eq!(power_of_two[0], 0.0);
        assert_eq!(&power_of_two[1..], &fallback[..3]);

        assert_eq!(sequence(-1.0), sequence(4_294_967_295.0));
        assert_eq!(sequence(1.75), sequence(1.0));
    }

    #[test]
    fn javascript_to_uint32_covers_signed_and_large_number_boundaries() {
        assert_eq!(javascript_to_uint32(-1.0), u32::MAX);
        assert_eq!(javascript_to_uint32(-1.75), u32::MAX);
        assert_eq!(javascript_to_uint32(4_294_967_295.0), u32::MAX);
        assert_eq!(javascript_to_uint32(4_294_967_296.0), 0);
        assert_eq!(javascript_to_uint32(4_294_967_297.0), 1);
        assert_eq!(javascript_to_uint32(f64::INFINITY), 0);
        assert_eq!(javascript_to_uint32(f64::NAN), 0);
    }

    #[test]
    fn roughjs_random_seed_1_matches_known_sequence() {

        let denom = 2147483648.0_f64;
        let expected_out: [u32; 10] = [
            48_271,
            182_605_793,
            1_291_342_511,
            1_533_981_633,
            1_591_223_503,
            902_075_297,
            1_698_214_639,
            773_027_713,
            144_866_575,
            647_683_937,
        ];
        let expected: Vec<f64> = expected_out.iter().map(|&n| (n as f64) / denom).collect();

        let mut opts: Options = OptionsBuilder::default()
            .randomness(RoughRandomness::new(
                RoughJsSeed::new(1.0),
                RoughMathRandom::new(7),
            ))
            .build()
            .unwrap();
        let got: Vec<f64> = (0..expected.len()).map(|_| opts.random()).collect();

        assert_eq!(got, expected);
    }

    #[test]
    fn legacy_seed_builder_matches_the_seeded_random_sequence() {
        let explicit = sequence(1.0);
        let mut legacy = OptionsBuilder::default().seed(1_u64).build().unwrap();
        let actual: Vec<f64> = (0..explicit.len()).map(|_| legacy.random()).collect();

        assert_eq!(actual, explicit);
    }
}

#[derive(Clone, PartialEq, Debug, Eq)]
pub enum OpType {
    Move,
    BCurveTo,
    LineTo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpSetType {
    Path,
    FillPath,
    FillSketch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Op<F: Float + Trig> {
    pub op: OpType,
    pub data: Vec<F>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpSet<F: Float + Trig> {
    pub op_set_type: OpSetType,
    pub ops: Vec<Op<F>>,
    pub size: Option<Point2D<F>>,
    pub path: Option<String>,
}

pub struct Drawable<F: Float + Trig> {
    pub shape: String,
    pub options: Options,
    pub sets: Vec<OpSet<F>>,
}

pub struct PathInfo {
    pub d: String,
    pub stroke: Option<Srgba>,
    pub stroke_width: Option<f32>,
    pub fill: Option<Srgba>,
}

#[must_use]
pub fn _c<U: Float + FromPrimitive>(inp: f32) -> U {
    U::from(inp).expect("can not parse from f32")
}

#[must_use]
pub fn _cc<U: Float + FromPrimitive>(inp: f64) -> U {
    U::from(inp).expect("can not parse from f64")
}
