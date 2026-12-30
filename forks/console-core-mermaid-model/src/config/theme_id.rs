use std::fmt;
use std::str::FromStr;


macro_rules! define_mermaid_theme_ids {
    ($(($variant:ident, $name:literal)),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[non_exhaustive]
        pub enum MermaidThemeId {
            $( $variant, )+
        }

        impl MermaidThemeId {
            pub const ALL: &'static [Self] = &[
                $(Self::$variant,)+
            ];

            pub const NAMES: &'static [&'static str] = &[
                $($name,)+
            ];

            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }

            pub fn parse(value: &str) -> Result<Self, MermaidThemeIdParseError> {
                value.parse()
            }

            pub const fn is_dark(self) -> bool {
                matches!(
                    self,
                    Self::Dark | Self::NeoDark | Self::ReduxDark | Self::ReduxDarkColor
                )
            }
        }

        impl Default for MermaidThemeId {
            fn default() -> Self {
                Self::Default
            }
        }

        impl fmt::Display for MermaidThemeId {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(self.as_str())
            }
        }

        impl FromStr for MermaidThemeId {
            type Err = MermaidThemeIdParseError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                match value {
                    $($name => Ok(Self::$variant),)+
                    _ => Err(MermaidThemeIdParseError::new(value)),
                }
            }
        }

    };
}

define_mermaid_theme_ids![
    (Default, "default"),
    (Base, "base"),
    (Dark, "dark"),
    (Forest, "forest"),
    (Neutral, "neutral"),
    (Neo, "neo"),
    (NeoDark, "neo-dark"),
    (Redux, "redux"),
    (ReduxDark, "redux-dark"),
    (ReduxColor, "redux-color"),
    (ReduxDarkColor, "redux-dark-color"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MermaidThemeIdParseError {
    input: String,
}

impl MermaidThemeIdParseError {
    #[must_use]
    fn new(input: &str) -> Self {
        Self {
            input: input.to_string(),
        }
    }

    #[must_use]
    pub fn input(&self) -> &str {
        &self.input
    }
}

impl fmt::Display for MermaidThemeIdParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "unsupported Mermaid theme `{}`", self.input)
    }
}

impl std::error::Error for MermaidThemeIdParseError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_theme_names_match_typed_catalogue() {
        assert_eq!(
            MermaidThemeId::NAMES,
            &[
                "default",
                "base",
                "dark",
                "forest",
                "neutral",
                "neo",
                "neo-dark",
                "redux",
                "redux-dark",
                "redux-color",
                "redux-dark-color"
            ]
        );
        assert_eq!(MermaidThemeId::ALL.len(), MermaidThemeId::NAMES.len());
        assert_eq!(
            MermaidThemeId::ALL
                .iter()
                .copied()
                .map(MermaidThemeId::as_str)
                .collect::<Vec<_>>(),
            MermaidThemeId::NAMES
        );
    }

    #[test]
    fn typed_theme_ids_round_trip_without_fallback() {
        for &theme in MermaidThemeId::ALL {
            assert_eq!(MermaidThemeId::parse(theme.as_str()).unwrap(), theme);
            assert_eq!(theme.to_string(), theme.as_str());
        }

        for invalid in ["unknown", "null"] {
            let error = MermaidThemeId::parse(invalid).unwrap_err();
            assert_eq!(error.input(), invalid);
            assert_eq!(
                error.to_string(),
                format!("unsupported Mermaid theme `{invalid}`")
            );
        }
    }
}
