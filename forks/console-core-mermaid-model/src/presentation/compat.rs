//! Borrowed values and local errors for Mermaid-compatible JSON projection.

use crate::MermaidConfig;

#[derive(Debug, Clone, Copy)]
pub struct CompatJsonMetadata<'a> {
    pub diagram_type: &'a str,
    pub config: &'a MermaidConfig,
    pub authored_config: &'a MermaidConfig,
    pub title: Option<&'a str>,
}

impl<'a> From<&'a super::PresentationMetadata> for CompatJsonMetadata<'a> {
    fn from(metadata: &'a super::PresentationMetadata) -> Self {
        Self {
            diagram_type: &metadata.diagram_type,
            config: metadata.effective_config.as_config(),
            authored_config: &metadata.config,
            title: metadata.title.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Compatibility projection error ({diagram_type}): {message}")]
pub struct CompatProjectionError {
    diagram_type: String,
    message: String,
}

impl CompatProjectionError {
    #[must_use]
    pub fn invalid_model(diagram_type: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            diagram_type: <_ as ::core::convert::Into<::std::string::String>>::into(diagram_type),
            message: <_ as ::core::convert::Into<::std::string::String>>::into(message),
        }
    }

    #[must_use]
    pub fn diagram_type(&self) -> &str {
        &self.diagram_type
    }

    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    #[must_use]
    pub fn into_parts(self) -> (String, String) {
        (self.diagram_type, self.message)
    }
}
