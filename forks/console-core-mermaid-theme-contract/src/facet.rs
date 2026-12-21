use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeRuleFacetV1 {
    Fill,
    Opacity,
    FillOpacity,
    StrokePaint,
    StrokeWidth,
    StrokeDasharray,
    StrokeLineCap,
    StrokeLineJoin,
    StrokeOpacity,
    Radius,
    Padding,
    FontStack,
    FontSize,
    FontWeight,
    FontStyle,
    LineHeight,
    LetterSpacing,
    WordSpacing,
    TextTransform,
    TextDecoration,
    TextAlign,
    WhiteSpace,
    Wrap,
    Effect,
}

impl ThemeRuleFacetV1 {
    pub const ALL: &'static [Self] = &[
        Self::Fill,
        Self::Opacity,
        Self::FillOpacity,
        Self::StrokePaint,
        Self::StrokeWidth,
        Self::StrokeDasharray,
        Self::StrokeLineCap,
        Self::StrokeLineJoin,
        Self::StrokeOpacity,
        Self::Radius,
        Self::Padding,
        Self::FontStack,
        Self::FontSize,
        Self::FontWeight,
        Self::FontStyle,
        Self::LineHeight,
        Self::LetterSpacing,
        Self::WordSpacing,
        Self::TextTransform,
        Self::TextDecoration,
        Self::TextAlign,
        Self::WhiteSpace,
        Self::Wrap,
        Self::Effect,
    ];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Opacity => "opacity",
            Self::FillOpacity => "fill-opacity",
            Self::StrokePaint => "stroke-paint",
            Self::StrokeWidth => "stroke-width",
            Self::StrokeDasharray => "stroke-dasharray",
            Self::StrokeLineCap => "stroke-line-cap",
            Self::StrokeLineJoin => "stroke-line-join",
            Self::StrokeOpacity => "stroke-opacity",
            Self::Radius => "radius",
            Self::Padding => "padding",
            Self::FontStack => "font-stack",
            Self::FontSize => "font-size",
            Self::FontWeight => "font-weight",
            Self::FontStyle => "font-style",
            Self::LineHeight => "line-height",
            Self::LetterSpacing => "letter-spacing",
            Self::WordSpacing => "word-spacing",
            Self::TextTransform => "text-transform",
            Self::TextDecoration => "text-decoration",
            Self::TextAlign => "text-align",
            Self::WhiteSpace => "white-space",
            Self::Wrap => "wrap",
            Self::Effect => "effect",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|facet| facet.id() == id)
    }
}
