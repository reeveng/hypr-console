#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParseOptions {
    pub suppress_errors: bool,
}

impl ParseOptions {
    #[must_use]
    pub fn strict() -> Self {
        Self {
            suppress_errors: false,
        }
    }

    #[must_use]
    pub fn lenient() -> Self {
        Self {
            suppress_errors: true,
        }
    }
}
