#[cfg(feature = "presentation")]
use merman_model::presentation::{PresentationDiagram, PresentationMetadata};
use std::sync::Arc;

use super::{OperationControl, RenderError, RenderOutput, RenderRequest, RenderTarget, Renderer};
use crate::operation_runner::{Operation, PresentationArtifact};
use merman_core::{ParseOptions, ParsedDiagramRender};
use merman_model::resources::{InputResourcePolicy, ModelComplexity};
use merman_model::runtime::OperationContext;
#[cfg(feature = "svg")]
use merman_render::diagram_theme::DiagramTheme;

#[derive(Debug, Clone)]
pub struct PreparedSource {
    state: Arc<PreparedSourceState>,
}

#[derive(Debug)]
struct PreparedSourceState {
    parsed: ParsedDiagramRender,
    parse_context: OperationContext,
    parse_options: ParseOptions,
    source_bytes: usize,
    complexity: ModelComplexity,
    #[cfg(feature = "svg")]
    theme: Option<DiagramTheme>,
}

impl PreparedSource {
    #[must_use]
    pub(crate) fn new(
        parsed: ParsedDiagramRender,
        parse_context: OperationContext,
        parse_options: ParseOptions,
        source_bytes: usize,
        complexity: ModelComplexity,
        #[cfg(feature = "svg")] theme: Option<DiagramTheme>,
    ) -> Self {
        Self {
            state: Arc::new(PreparedSourceState {
                parsed,
                parse_context,
                parse_options,
                source_bytes,
                complexity,
                #[cfg(feature = "svg")]
                theme,
            }),
        }
    }

    #[must_use]
    pub fn metadata(&self) -> &PresentationMetadata {
        self.state.parsed.metadata()
    }

    #[must_use]
    pub fn semantic_kind(&self) -> &'static str {
        self.state.parsed.model().kind()
    }

    #[must_use]
    pub fn family_id(&self) -> Option<merman_model::family::DiagramFamilyId> {
        self.state.parsed.family_id()
    }

    #[must_use]
    pub fn parse_context(&self) -> &OperationContext {
        &self.state.parse_context
    }

    #[must_use]
    pub fn parse_options(&self) -> ParseOptions {
        self.state.parse_options
    }

    #[must_use]
    pub fn source_bytes(&self) -> usize {
        self.state.source_bytes
    }

    #[must_use]
    pub(crate) fn model_complexity(&self) -> ModelComplexity {
        self.state.complexity
    }

    #[cfg(feature = "svg")]
    #[must_use]
    pub(crate) fn theme(&self) -> Option<&DiagramTheme> {
        self.state.theme.as_ref()
    }

    #[must_use]
    pub(crate) fn parsed(&self) -> &PresentationDiagram {
        self.state.parsed.presentation()
    }
}

#[derive(Debug, Clone)]
pub struct PrepareSourceRequest<'a> {
    source: &'a str,
    control: OperationControl,
    parse_options: Option<ParseOptions>,
    resources: Option<InputResourcePolicy>,
    #[cfg(feature = "svg")]
    theme: Option<DiagramTheme>,
}

impl<'a> PrepareSourceRequest<'a> {
    #[must_use]
    pub fn new(source: &'a str, control: OperationControl) -> Self {
        Self {
            source,
            control,
            parse_options: None,
            resources: None,
            #[cfg(feature = "svg")]
            theme: None,
        }
    }

    #[must_use]
    pub fn with_parse_options(mut self, options: ParseOptions) -> Self {
        self.parse_options = Some(options);
        self
    }

    #[must_use]
    pub fn with_resource_policy(mut self, resources: InputResourcePolicy) -> Self {
        self.resources = Some(resources);
        self
    }

    #[cfg(feature = "svg")]
    #[must_use]
    pub fn with_theme(mut self, theme: DiagramTheme) -> Self {
        self.theme = Some(theme);
        self
    }
}

impl Renderer {
    pub fn prepare_source(
        &self,
        request: PrepareSourceRequest<'_>,
    ) -> Result<Option<PreparedSource>, RenderError> {
        let request = RenderRequest {
            source: request.source,
            target: RenderTarget::Presentation,
            control: request.control,
            parse_options: request.parse_options,
            resources: request.resources,
            #[cfg(feature = "svg")]
            theme: request.theme,
        };
        let (semantic, _) = self.parse_presentation_request(request)?;
        Ok(semantic.map(PresentationArtifact::into_prepared_source))
    }

    pub fn render_prepared(
        &self,
        prepared: &PreparedSource,
        target: RenderTarget,
        control: OperationControl,
    ) -> Result<RenderOutput, RenderError> {
        let resources = if self.resources_explicit {
            self.resources
        } else {
            target.svg_input_resource_policy().unwrap_or(self.resources)
        };
        self.render_prepared_with_resource_policy(prepared, target, control, resources)
    }

    #[cfg(feature = "svg")]
    pub fn render_prepared_svg_data(
        &self,
        prepared: &PreparedSource,
        request: super::SvgRequest,
        control: OperationControl,
    ) -> Result<String, RenderError> {
        let target = RenderTarget::Svg(request);
        let resources = if self.resources_explicit {
            self.resources
        } else {
            target.svg_input_resource_policy().unwrap_or(self.resources)
        };
        let semantic = Operation::resume_prepared(
            self.presentation_engine().runtime_policy(),
            prepared,
            control,
            resources,
        )?;

        let RenderTarget::Svg(request_2) = semantic.admit_target(target)? else {
            unreachable!("prepared SVG retains its admitted target");
        };

        super::render_svg_data_target(semantic, request_2)
    }

    pub fn render_prepared_with_resource_policy(
        &self,
        prepared: &PreparedSource,
        target: RenderTarget,
        control: OperationControl,
        resources: InputResourcePolicy,
    ) -> Result<RenderOutput, RenderError> {
        let resume_prepared = Operation::resume_prepared(
            self.presentation_engine().runtime_policy(),
            prepared,
            control,
            resources,
        )?;

        resume_prepared
        .render(target)
    }
}
