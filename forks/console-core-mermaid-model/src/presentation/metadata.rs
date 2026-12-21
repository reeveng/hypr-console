//! Frozen metadata used to interpret existing presentation data.

use super::PresentationConfig;
use crate::MermaidConfig;

#[derive(Debug, Clone)]
pub struct PresentationMetadata {
    pub diagram_type: String,
    pub config: MermaidConfig,
    pub effective_config: PresentationConfig,
    pub title: Option<String>,
}
