use console_core_iteration::reject::*;
use crate::config::presentation::SourcePresentationConfig;
use crate::{
    DetectorRegistry, Error, MermaidConfig, MermaidThemeId, OperationControl,
    OperationControlResult, ParsedDiagramRender, RenderDiagramRegistry, Result, generated, theme,
    time,
};
#[cfg(all(feature = "compat-json", feature = "editor-facts"))]
use crate::{
    DiagramParseOutcome, DiagramParseSnapshot, DiagramSnapshotCapture, EditorSemanticFacts,
    ParsedEditorFacts, family,
};
#[cfg(feature = "compat-json")]
use crate::{DiagramRegistry, ParsedDiagram};
use merman_model::presentation::PresentationMetadata;
#[cfg(test)]
use merman_model::presentation::ThemeCompatibilityRecipe;

#[path = "parse_pipeline.rs"]
pub(crate) mod parse_pipeline;

#[path = "theme_plan.rs"]
mod theme_plan;
pub use theme_plan::{ThemeCompatibilityPlan, ThemeCompatibilityPlanError};

#[derive(Clone)]
struct SiteConfigInitialization {
    site_config: SourcePresentationConfig,
    initialization_inputs: SourcePresentationConfig,
    default_effective_config:
        std::result::Result<SourcePresentationConfig, theme::ThemeResolutionError>,
}

impl SiteConfigInitialization {
    #[must_use]
    fn for_pristine_install(&self, overrides: &SourcePresentationConfig) -> Self {
        let mut initialized = self.clone();
        initialized
            .initialization_inputs
            .refresh_initialization_mutations_after(overrides);
        initialized
            .site_config
            .refresh_initialization_mutations_after(&generated::default_presentation_config());

        match &mut initialized.default_effective_config {
            Ok(effective) => {
                effective.inherit_initialization_mutation_epochs(&initialized.site_config);
            },
            ::core::result::Result::Err(_) => {},
        }

        initialized
    }

    #[must_use]
    fn new(
        theme_config: Option<SourcePresentationConfig>,
        overrides: &SourcePresentationConfig,
    ) -> Self {
        let mut site_config = generated::default_presentation_config();
        let mut initialization_inputs = SourcePresentationConfig::empty_object();

        match theme_config {
            Some(theme_config_2) => {
                initialization_inputs.deep_merge(theme_config_2.as_value());
                merge_theme_compatibility_config(&mut site_config, theme_config_2);
            },
            ::core::option::Option::None => {},
        }

        initialization_inputs.deep_merge(overrides.as_value());
        merge_site_config_override(&mut site_config, overrides.clone());
        let default_effective_config = build_default_effective_config(&site_config);
        Self {
            site_config,
            initialization_inputs,
            default_effective_config,
        }
    }
}

fn build_default_effective_config(
    site_config: &SourcePresentationConfig,
) -> std::result::Result<SourcePresentationConfig, theme::ThemeResolutionError> {
    let mut effective_config = site_config.clone();
    theme::apply_theme_defaults(&mut effective_config)?;
    Ok(effective_config)
}

fn merge_site_config_override(
    target: &mut SourcePresentationConfig,
    mut site_config: SourcePresentationConfig,
) {
    site_config.mirror_legacy_font_family();


    if site_config.as_value().get("theme").is_some_and(|value| {
        !value.is_null()
            && !value
                .as_str()
                .is_some_and(|name| name == "null" || MermaidThemeId::NAMES.contains(&name))
    }) && let Some(theme) = generated::upstream_default_config().as_value().get("theme")
    {
        site_config.set_value("theme", theme.clone());
    }

    let explicit_secure_policy = site_config
        .as_value()
        .get("secure")
        .reject(|value| !value.is_array())
        .map(crate::json_value::clone_value_nonrecursive);
    target.deep_merge_explicit(site_config.as_value());




    match explicit_secure_policy {
        Some(secure) => {
            target.set_value_explicit("secure", secure);
        },
        ::core::option::Option::None => {},
    }
}

fn merge_theme_compatibility_config(
    target: &mut SourcePresentationConfig,
    mut theme_config: SourcePresentationConfig,
) {
    theme_config.mirror_legacy_font_family();
    let before = target.clone();
    target.deep_merge(theme_config.as_value());
    theme_config.retain_theme_compatibility_paths_applied_after(target, &before);
    target.adopt_tracking_theme_compatibility_from(&mut theme_config);
}

fn generated_default_effective_config()
-> std::result::Result<SourcePresentationConfig, theme::ThemeResolutionError> {
    static DEFAULT_EFFECTIVE_CONFIG: std::sync::OnceLock<
        std::result::Result<SourcePresentationConfig, theme::ThemeResolutionError>,
    > = std::sync::OnceLock::new();
    DEFAULT_EFFECTIVE_CONFIG
        .get_or_init(|| build_default_effective_config(&generated::default_presentation_config()))
        .clone()
}

pub use crate::ParseOptions;

#[derive(Debug, Clone)]
pub struct SourcePresentationMetadata {
    pub diagram_type: String,
    pub config: MermaidConfig,
    pub effective_config: SourcePresentationConfig,
    pub title: Option<String>,
}

impl SourcePresentationMetadata {
    #[cfg(feature = "compat-json")]
    pub(crate) fn compat_json_metadata(
        &self,
    ) -> merman_model::presentation::compat::CompatJsonMetadata<'_> {
        merman_model::presentation::compat::CompatJsonMetadata {
            diagram_type: &self.diagram_type,
            config: self.effective_config.as_config(),
            authored_config: &self.config,
            title: self.title.as_deref(),
        }
    }

    pub(crate) fn freeze_controlled(
        self,
        control: &OperationControl,
    ) -> OperationControlResult<Result<PresentationMetadata>> {
        use crate::config::presentation::{
            presentation_config_error, source_config_construction_policy,
        };
        let presentation_config_controlled = self
            .effective_config
            .into_presentation_config_controlled(&source_config_construction_policy(), control)?;
        let effective_config = match presentation_config_controlled
        {
            Ok(config) => config,
            Err(error) => return Ok(Err(presentation_config_error(error))),
        };
        control.checkpoint()?;
        Ok(Ok(PresentationMetadata {
            diagram_type: self.diagram_type,
            config: self.config,
            effective_config,
            title: self.title,
        }))
    }
}

#[derive(Debug, Clone)]
pub struct MermaidEngine {
    registry: DetectorRegistry,
    #[cfg(feature = "compat-json")]
    diagram_registry: DiagramRegistry,
    render_diagram_registry: RenderDiagramRegistry,
    site_config: SourcePresentationConfig,
    site_config_overrides: SourcePresentationConfig,
    theme_compatibility_config: Option<SourcePresentationConfig>,
    initialization_inputs: SourcePresentationConfig,
    default_effective_config:
        std::result::Result<SourcePresentationConfig, theme::ThemeResolutionError>,
    runtime_policy: merman_model::runtime::RuntimePolicy,
}

impl Default for MermaidEngine {
    fn default() -> Self {
        let site_config = generated::default_presentation_config();
        let default_effective_config = generated_default_effective_config();

        Self {
            registry: DetectorRegistry::pinned_mermaid_baseline(),
            #[cfg(feature = "compat-json")]
            diagram_registry: DiagramRegistry::pinned_mermaid_baseline(),
            render_diagram_registry: RenderDiagramRegistry::pinned_mermaid_baseline(),
            site_config,
            site_config_overrides: SourcePresentationConfig::empty_object(),
            theme_compatibility_config: None,
            initialization_inputs: SourcePresentationConfig::empty_object(),
            default_effective_config,
            runtime_policy: merman_model::runtime::RuntimePolicy::deterministic(),
        }
    }
}

impl MermaidEngine {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn try_native() -> std::result::Result<Self, merman_model::runtime::RuntimePolicyError> {
        Ok(Self::new().with_runtime_policy({ let checked_value = merman_model::runtime::RuntimePolicy::try_native()?; checked_value }))
    }

    pub(crate) fn default_effective_config(&self) -> Result<SourcePresentationConfig> {
        self.default_effective_config.clone().map_err(Error::from)
    }

    #[must_use]
    pub fn with_fixed_today(mut self, today: Option<time::CivilDate>) -> Self {
        self.runtime_policy = self.runtime_policy.with_fixed_today(today);
        self
    }

    pub fn try_with_fixed_local_offset_minutes(
        mut self,
        offset_minutes: i32,
    ) -> std::result::Result<Self, merman_model::runtime::RuntimePolicyError> {
        self.runtime_policy = { let checked_value = self
            .runtime_policy
            .try_with_fixed_local_offset_minutes(offset_minutes)?; checked_value };
        Ok(self)
    }

    #[must_use]
    pub fn with_local_time_zone(mut self, time_zone: time::LocalTimeZone) -> Self {
        self.runtime_policy = self.runtime_policy.with_local_time_zone(time_zone);
        self
    }

    #[must_use]
    pub fn with_runtime_policy(mut self, policy: merman_model::runtime::RuntimePolicy) -> Self {
        self.runtime_policy = policy;
        self
    }

    #[must_use]
    pub fn with_operation_context(self, context: merman_model::runtime::OperationContext) -> Self {
        self.with_runtime_policy(
            merman_model::runtime::RuntimePolicy::from_operation_context(context),
        )
    }

    #[must_use]
    pub fn runtime_policy(&self) -> &merman_model::runtime::RuntimePolicy {
        &self.runtime_policy
    }

    pub fn begin_operation(
        &self,
    ) -> std::result::Result<
        merman_model::runtime::OperationContext,
        merman_model::runtime::RuntimePolicyError,
    > {
        self.runtime_policy.begin_operation()
    }

    #[must_use]
    pub fn fixed_local_offset_minutes(&self) -> Option<i32> {
        self.runtime_policy.fixed_local_offset_minutes()
    }

    #[must_use]
    pub fn local_time_zone(&self) -> &time::LocalTimeZone {
        self.runtime_policy.local_time_zone()
    }

    #[must_use]
    pub fn with_site_config(mut self, site_config: SourcePresentationConfig) -> Self {
        if site_config.is_empty_object() && !site_config.has_tracking_theme_compatibility() {
            return self;
        }

        merge_site_config_override(&mut self.site_config_overrides, site_config);
        self.rebuild_site_config();
        self
    }

    #[must_use]
    pub fn with_theme_plan(self, plan: &ThemeCompatibilityPlan) -> Self {
        plan.install(self)
    }

    #[cfg(test)]
    pub(crate) fn with_theme_compatibility(mut self, binding: ThemeCompatibilityRecipe) -> Self {
        self.theme_compatibility_config = Some(
            SourcePresentationConfig::from_theme_compatibility_recipe(binding),
        );
        self.rebuild_site_config();
        self
    }

    #[must_use]
    pub fn with_exact_site_config(mut self, site_config: Option<SourcePresentationConfig>) -> Self {
        self.site_config_overrides = SourcePresentationConfig::empty_object();

        match site_config {
            Some(site_config_2) => {
                merge_site_config_override(&mut self.site_config_overrides, site_config_2);
            },
            ::core::option::Option::None => {},
        }

        self.rebuild_site_config();
        self
    }

    fn rebuild_site_config(&mut self) {
        let initialized = SiteConfigInitialization::new(
            self.theme_compatibility_config.clone(),
            &self.site_config_overrides,
        );
        self.site_config = initialized.site_config;
        self.initialization_inputs = initialized.initialization_inputs;
        self.default_effective_config = initialized.default_effective_config;
    }

    #[must_use]
    pub fn registry(&self) -> &DetectorRegistry {
        &self.registry
    }

    pub fn registry_mut(&mut self) -> &mut DetectorRegistry {
        &mut self.registry
    }

    #[cfg(feature = "compat-json")]
    pub fn diagram_registry(&self) -> &DiagramRegistry {
        &self.diagram_registry
    }

    #[cfg(feature = "compat-json")]
    pub fn diagram_registry_mut(&mut self) -> &mut DiagramRegistry {
        &mut self.diagram_registry
    }

    #[must_use]
    pub fn render_diagram_registry(&self) -> &RenderDiagramRegistry {
        &self.render_diagram_registry
    }

    pub fn render_diagram_registry_mut(&mut self) -> &mut RenderDiagramRegistry {
        &mut self.render_diagram_registry
    }

    pub fn parse_metadata_sync(&self, text: &str) -> Result<PresentationMetadata> {
        parse_pipeline::ParsePipeline::detect(self, text, ParseOptions::strict()).metadata()
    }

    pub fn parse_metadata_with_type_sync(
        &self,
        diagram_type: &str,
        text: &str,
    ) -> Result<PresentationMetadata> {
        parse_pipeline::ParsePipeline::known_type(self, diagram_type, text, ParseOptions::strict())
            .metadata()
    }

    #[cfg(feature = "compat-json")]
    #[cfg(feature = "editor-facts")]
    pub fn parse_editor_semantic_facts_with_type_sync(
        &self,
        diagram_type: &str,
        text: &str,
    ) -> Result<Option<EditorSemanticFacts>> {
        let Some(snapshot) = self.parse_diagram_snapshot_with_type_sync(diagram_type, text)? else {
            return Ok(None);
        };
        let (_, outcome, editor_facts) = snapshot.into_parts();
        match editor_facts {
            ParsedEditorFacts::Available(facts) => Ok(Some(facts)),
            ParsedEditorFacts::Unavailable => match outcome {
                DiagramParseOutcome::Failed(error @ Error::UnsupportedDiagram { .. })
                    if family::is_builtin_diagram_type(diagram_type) =>
                {
                    Err(error)
                }
                _ => Ok(None),
            },
        }
    }

    pub async fn parse_metadata(&self, text: &str) -> Result<PresentationMetadata> {
        self.parse_metadata_sync(text)
    }

    pub async fn parse_metadata_with_type(
        &self,
        diagram_type: &str,
        text: &str,
    ) -> Result<PresentationMetadata> {
        self.parse_metadata_with_type_sync(diagram_type, text)
    }

    #[cfg(feature = "compat-json")]
    pub fn parse_diagram_sync(
        &self,
        text: &str,
        options: ParseOptions,
    ) -> Result<Option<ParsedDiagram>> {
        parse_pipeline::ParsePipeline::detect(self, text, options)
            .parse_json(parse_pipeline::ParseTiming::Json)
    }

    #[cfg(feature = "compat-json")]
    #[cfg(feature = "editor-facts")]
    pub fn parse_diagram_snapshot_sync(&self, text: &str) -> Result<Option<DiagramParseSnapshot>> {
        let control = OperationControl::new();
        self.parse_diagram_snapshot_controlled_sync(text, &control)
            .map_err(Error::from)?
    }

    #[cfg(feature = "compat-json")]
    #[cfg(feature = "editor-facts")]
    pub fn parse_diagram_snapshot_controlled_sync(
        &self,
        text: &str,
        control: &OperationControl,
    ) -> OperationControlResult<Result<Option<DiagramParseSnapshot>>> {
        parse_pipeline::ParsePipeline::detect(self, text, ParseOptions::strict())
            .parse_editor_snapshot_controlled(parse_pipeline::ParseTiming::Json, control)
    }

    #[cfg(feature = "compat-json")]
    #[cfg(feature = "editor-facts")]
    pub fn capture_diagram_snapshot_controlled_sync(
        &self,
        text: &str,
        control: &OperationControl,
    ) -> OperationControlResult<DiagramSnapshotCapture> {
        parse_pipeline::ParsePipeline::detect(self, text, ParseOptions::strict())
            .capture_editor_snapshot_controlled(parse_pipeline::ParseTiming::Json, control)
    }

    #[cfg(feature = "compat-json")]
    #[cfg(feature = "editor-facts")]
    pub fn parse_diagram_snapshot_with_type_sync(
        &self,
        diagram_type: &str,
        text: &str,
    ) -> Result<Option<DiagramParseSnapshot>> {
        parse_pipeline::ParsePipeline::known_type(self, diagram_type, text, ParseOptions::strict())
            .parse_editor_snapshot(parse_pipeline::ParseTiming::Json)
    }

    #[cfg(feature = "compat-json")]
    pub async fn parse_diagram(
        &self,
        text: &str,
        options: ParseOptions,
    ) -> Result<Option<ParsedDiagram>> {
        self.parse_diagram_sync(text, options)
    }

    pub fn parse_diagram_for_render_model_sync(
        &self,
        text: &str,
        options: ParseOptions,
    ) -> Result<Option<ParsedDiagramRender>> {
        parse_pipeline::ParsePipeline::detect(self, text, options).parse_render_model()
    }

    pub fn parse_diagram_for_render_model_controlled_sync(
        &self,
        text: &str,
        options: ParseOptions,
        operation: &OperationControl,
    ) -> OperationControlResult<Result<Option<ParsedDiagramRender>>> {
        parse_pipeline::ParsePipeline::detect(self, text, options)
            .parse_render_model_controlled(operation)
    }

    #[doc(hidden)]
    pub fn parse_diagram_for_render_model_controlled_in_context_sync(
        &self,
        text: &str,
        options: ParseOptions,
        operation: &OperationControl,
        operation_context: &merman_model::runtime::OperationContext,
    ) -> OperationControlResult<Result<Option<ParsedDiagramRender>>> {
        parse_pipeline::ParsePipeline::detect(self, text, options)
            .parse_render_model_controlled_in_context(operation, operation_context)
    }

    pub async fn parse_diagram_for_render_model(
        &self,
        text: &str,
        options: ParseOptions,
    ) -> Result<Option<ParsedDiagramRender>> {
        self.parse_diagram_for_render_model_sync(text, options)
    }

    pub fn parse_diagram_for_render_model_with_type_sync(
        &self,
        diagram_type: &str,
        text: &str,
        options: ParseOptions,
    ) -> Result<Option<ParsedDiagramRender>> {
        parse_pipeline::ParsePipeline::known_type(self, diagram_type, text, options)
            .parse_render_model()
    }

    pub fn parse_diagram_for_render_model_with_type_controlled_sync(
        &self,
        diagram_type: &str,
        text: &str,
        options: ParseOptions,
        operation: &OperationControl,
    ) -> OperationControlResult<Result<Option<ParsedDiagramRender>>> {
        parse_pipeline::ParsePipeline::known_type(self, diagram_type, text, options)
            .parse_render_model_controlled(operation)
    }

    #[doc(hidden)]
    pub fn parse_diagram_for_render_model_with_type_controlled_in_context_sync(
        &self,
        diagram_type: &str,
        text: &str,
        options: ParseOptions,
        operation: &OperationControl,
        operation_context: &merman_model::runtime::OperationContext,
    ) -> OperationControlResult<Result<Option<ParsedDiagramRender>>> {
        parse_pipeline::ParsePipeline::known_type(self, diagram_type, text, options)
            .parse_render_model_controlled_in_context(operation, operation_context)
    }

    pub async fn parse_diagram_for_render_model_with_type(
        &self,
        diagram_type: &str,
        text: &str,
        options: ParseOptions,
    ) -> Result<Option<ParsedDiagramRender>> {
        self.parse_diagram_for_render_model_with_type_sync(diagram_type, text, options)
    }

    #[cfg(feature = "compat-json")]
    pub fn parse_diagram_with_type_sync(
        &self,
        diagram_type: &str,
        text: &str,
        options: ParseOptions,
    ) -> Result<Option<ParsedDiagram>> {
        parse_pipeline::ParsePipeline::known_type(self, diagram_type, text, options)
            .parse_json(parse_pipeline::ParseTiming::None)
    }

    #[cfg(feature = "compat-json")]
    pub async fn parse_diagram_with_type(
        &self,
        diagram_type: &str,
        text: &str,
        options: ParseOptions,
    ) -> Result<Option<ParsedDiagram>> {
        self.parse_diagram_with_type_sync(diagram_type, text, options)
    }
}
