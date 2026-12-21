use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::finite::ContainsNonFiniteNumber;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
#[expect(
    clippy::large_enum_variant,
    reason = "Rules dominate the bounded style list; keep their patches inline without an allocation per rule"
)]
pub enum ThemeRuleSetWireV1 {
    Rule {
        target: String,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        family: Option<String>,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        variant: Option<String>,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        ordinal: Option<ThemeOrdinalSelectorWireV1>,
        style: ThemeStylePatchWireV1,
    },
    OrdinalPalette {
        target: String,
        colors: Vec<String>,
    },
}

#[derive(Debug, Default, Clone, PartialEq)]
pub enum SpecifiedWireV1<T> {
    #[default]
    Unspecified,
    Clear,
    Value(T),
}

impl<T> SpecifiedWireV1<T> {
    #[must_use]
    pub const fn is_unspecified(&self) -> bool {
        matches!(self, Self::Unspecified)
    }
}

impl<T> Serialize for SpecifiedWireV1<T>
where
    T: Serialize,
{
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Unspecified => Err(S::Error::custom(
                "an unspecified style facet must be omitted by its containing wire object",
            )),
            Self::Clear => serializer.serialize_none(),
            Self::Value(value) => value.serialize(serializer),
        }
    }
}

impl<'de, T> Deserialize<'de> for SpecifiedWireV1<T>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Option::<T>::deserialize(deserializer).map(|value| match value {
            Some(value_2) => Self::Value(value_2),
            None => Self::Clear,
        })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeStylePatchWireV1 {
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub fill: SpecifiedWireV1<ThemeCanvasPaintWireV1>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub opacity: SpecifiedWireV1<f32>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub fill_opacity: SpecifiedWireV1<f32>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub stroke: Option<ThemeStrokePatchWireV1>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub radius: SpecifiedWireV1<f32>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub padding: SpecifiedWireV1<ThemeInsetsWireV1>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub typography: Option<ThemeTextStylePatchWireV1>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub effect: SpecifiedWireV1<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeStrokePatchWireV1 {
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub paint: SpecifiedWireV1<ThemeCanvasPaintWireV1>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub width: SpecifiedWireV1<f32>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub dasharray: SpecifiedWireV1<Vec<f32>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub linecap: SpecifiedWireV1<String>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub linejoin: SpecifiedWireV1<String>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub opacity: SpecifiedWireV1<f32>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeTextStylePatchWireV1 {
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub font_stack: SpecifiedWireV1<Vec<String>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub font_size_px: SpecifiedWireV1<f32>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub font_weight: SpecifiedWireV1<u16>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub font_style: SpecifiedWireV1<String>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub line_height: SpecifiedWireV1<ThemeLineHeightWireV1>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub letter_spacing_px: SpecifiedWireV1<f32>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub word_spacing_px: SpecifiedWireV1<f32>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub transform: SpecifiedWireV1<String>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub decoration: SpecifiedWireV1<String>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub text_align: SpecifiedWireV1<String>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub white_space: SpecifiedWireV1<String>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub wrap: SpecifiedWireV1<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ThemeCanvasPaintWireV1 {
    Color(String),
    Structured(ThemeCanvasPaintObjectWireV1),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ThemeCanvasPaintObjectWireV1 {
    Transparent,
    Solid {
        color: String,
    },
    LinearGradient {
        angle_degrees: f32,
        stops: Vec<ThemeGradientStopWireV1>,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        repetition: Option<ThemeLinearGradientRepetitionWireV1>,
    },
    RadialGradient {
        center_x: ThemeLengthWireV1,
        center_y: ThemeLengthWireV1,
        radius: ThemeLengthWireV1,
        stops: Vec<ThemeGradientStopWireV1>,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        repetition: Option<ThemeRadialGradientRepetitionWireV1>,
    },
    Pattern {
        pattern: String,
        cell_width: f32,
        cell_height: f32,
        foreground: String,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        background: Option<String>,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        angle_degrees: Option<f32>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ThemeLinearGradientRepetitionWireV1 {
    Repeating {
        period_px: f32,
    },
    Tiled {
        width_px: f32,
        height_px: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ThemeRadialGradientRepetitionWireV1 {
    Repeating,
    Tiled {
        width_px: f32,
        height_px: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeGradientStopWireV1 {
    pub offset: f32,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ThemeLengthWireV1 {
    PxValue(f32),
    Px {
        px: f32,
    },
    Percent {
        percent: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ThemeInsetsWireV1 {
    All(f32),
    Sides {
        top: f32,
        right: f32,
        bottom: f32,
        left: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ThemeLineHeightWireV1 {
    Keyword(String),
    Multiplier(f32),
    Px {
        px: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ThemeOrdinalSelectorWireV1 {
    Exact {
        exact: u32,
    },
    Cycle {
        cycle: ThemeOrdinalCycleWireV1,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeOrdinalCycleWireV1 {
    pub period: u32,
    pub offset: u32,
}

pub(crate) fn deserialize_optional_non_null<'de, D, T>(
    deserializer: D,
) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

impl ContainsNonFiniteNumber for ThemeRuleSetWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Rule {
                target: _,
                family: _,
                variant: _,
                ordinal: _,
                style,
            } => style.contains_non_finite_number(),
            Self::OrdinalPalette {
                target: _,
                colors: _,
            } => false,
        }
    }
}

impl ContainsNonFiniteNumber for ThemeStylePatchWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        let Self {
            fill,
            opacity,
            fill_opacity,
            stroke,
            radius,
            padding,
            typography,
            effect: _,
        } = self;

        fill.contains_non_finite_number()
            || opacity.contains_non_finite_number()
            || fill_opacity.contains_non_finite_number()
            || stroke.contains_non_finite_number()
            || radius.contains_non_finite_number()
            || padding.contains_non_finite_number()
            || typography.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeStrokePatchWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        let Self {
            paint,
            width,
            dasharray,
            linecap: _,
            linejoin: _,
            opacity,
        } = self;

        paint.contains_non_finite_number()
            || width.contains_non_finite_number()
            || dasharray.contains_non_finite_number()
            || opacity.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeTextStylePatchWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        let Self {
            font_stack: _,
            font_size_px,
            font_weight: _,
            font_style: _,
            line_height,
            letter_spacing_px,
            word_spacing_px,
            transform: _,
            decoration: _,
            text_align: _,
            white_space: _,
            wrap: _,
        } = self;

        font_size_px.contains_non_finite_number()
            || line_height.contains_non_finite_number()
            || letter_spacing_px.contains_non_finite_number()
            || word_spacing_px.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeCanvasPaintWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Color(_) => false,
            Self::Structured(paint) => paint.contains_non_finite_number(),
        }
    }
}

impl ContainsNonFiniteNumber for ThemeCanvasPaintObjectWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Transparent => false,
            Self::Solid { color: _ } => false,
            Self::LinearGradient {
                angle_degrees,
                stops,
                repetition,
            } => {
                angle_degrees.contains_non_finite_number()
                    || stops.contains_non_finite_number()
                    || repetition.contains_non_finite_number()
            }
            Self::RadialGradient {
                center_x,
                center_y,
                radius,
                stops,
                repetition,
            } => {
                center_x.contains_non_finite_number()
                    || center_y.contains_non_finite_number()
                    || radius.contains_non_finite_number()
                    || stops.contains_non_finite_number()
                    || repetition.contains_non_finite_number()
            }
            Self::Pattern {
                pattern: _,
                cell_width,
                cell_height,
                foreground: _,
                background: _,
                angle_degrees,
            } => {
                cell_width.contains_non_finite_number()
                    || cell_height.contains_non_finite_number()
                    || angle_degrees.contains_non_finite_number()
            }
        }
    }
}

impl ContainsNonFiniteNumber for ThemeLinearGradientRepetitionWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Repeating { period_px } => period_px.contains_non_finite_number(),
            Self::Tiled {
                width_px,
                height_px,
            } => width_px.contains_non_finite_number() || height_px.contains_non_finite_number(),
        }
    }
}

impl ContainsNonFiniteNumber for ThemeRadialGradientRepetitionWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Repeating => false,
            Self::Tiled {
                width_px,
                height_px,
            } => width_px.contains_non_finite_number() || height_px.contains_non_finite_number(),
        }
    }
}

impl ContainsNonFiniteNumber for ThemeGradientStopWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        let Self { offset, color: _ } = self;

        offset.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeLengthWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::PxValue(value) | Self::Px { px: value } | Self::Percent { percent: value } => {
                value.contains_non_finite_number()
            }
        }
    }
}

impl ContainsNonFiniteNumber for ThemeInsetsWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::All(value) => value.contains_non_finite_number(),
            Self::Sides {
                top,
                right,
                bottom,
                left,
            } => {
                top.contains_non_finite_number()
                    || right.contains_non_finite_number()
                    || bottom.contains_non_finite_number()
                    || left.contains_non_finite_number()
            }
        }
    }
}

impl ContainsNonFiniteNumber for ThemeLineHeightWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Keyword(_) => false,
            Self::Multiplier(value) | Self::Px { px: value } => value.contains_non_finite_number(),
        }
    }
}
