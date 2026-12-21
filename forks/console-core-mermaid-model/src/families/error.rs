#[cfg(feature = "compat-json")]
pub mod compat;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDiagramModel {
    #[serde(rename = "type")]
    pub diagram_type: String,
    #[serde(
        default,
        rename = "errorMessage",
        skip_serializing_if = "Option::is_none"
    )]
    pub error_message: Option<String>,
}

impl ErrorDiagramModel {
    #[must_use]
    pub fn new(diagram_type: impl Into<String>) -> Self {
        Self {
            diagram_type: <_ as ::core::convert::Into<::std::string::String>>::into(diagram_type),
            error_message: None,
        }
    }
}
