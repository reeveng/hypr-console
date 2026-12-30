use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::WithinLimitsAdd;
pub use merman_render::family::ThemeDiagnostic;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThemeEvidenceStatus {
    NotApplicable,
    Verified,
    Residual,
    Incomplete,
}

impl ThemeEvidenceStatus {
    pub const ALL: &'static [Self] = &[
        Self::NotApplicable,
        Self::Verified,
        Self::Residual,
        Self::Incomplete,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeEvidenceSummary {
    status: ThemeEvidenceStatus,
    output_mutated: bool,
}

impl ThemeEvidenceSummary {
    #[must_use]
    const fn new(status: ThemeEvidenceStatus, output_mutated: bool) -> Self {
        Self {
            status,
            output_mutated,
        }
    }

    #[must_use]
    pub const fn status(self) -> ThemeEvidenceStatus {
        self.status
    }

    #[must_use]
    pub const fn output_mutated(self) -> bool {
        self.output_mutated
    }

    #[must_use]
    pub const fn is_verified(self) -> bool {
        matches!(self.status, ThemeEvidenceStatus::Verified) && !self.output_mutated
    }

    #[must_use]
    pub const fn is_satisfied(self) -> bool {
        matches!(
            self.status,
            ThemeEvidenceStatus::NotApplicable | ThemeEvidenceStatus::Verified
        ) && !self.output_mutated
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ThemeEvidenceScopeProjection {
    pub(crate) status: ThemeEvidenceStatus,
    pub(crate) required_count: usize,
    pub(crate) accounted_count: usize,
    pub(crate) applied_count: usize,
    pub(crate) not_applicable_count: usize,
    pub(crate) residual_count: usize,
    pub(crate) output_mutated: bool,
}

impl ThemeEvidenceScopeProjection {
    #[must_use]
    pub(crate) const fn incomplete_count(self) -> usize {
        match WithinLimits(self.required_count).subtract(self.accounted_count) {
            Ok(remaining) => remaining,
        }
    }

    #[must_use]
    pub(crate) const fn is_satisfied(self) -> bool {
        matches!(
            self.status,
            ThemeEvidenceStatus::NotApplicable | ThemeEvidenceStatus::Verified
        ) && self.incomplete_count() == 0
            && self.residual_count == 0
            && !self.output_mutated
    }
}

#[cfg(merman_internal_theme_acceptance)]
pub(crate) struct ThemeAcceptanceEvidenceProjection<'a> {
    pub(crate) root: ThemeEvidenceScopeProjection,
    pub(crate) family: ThemeEvidenceScopeProjection,
    pub(crate) source_residual_count: usize,
    pub(crate) mermaid_compatibility_residual_count: usize,
    pub(crate) recipe_report: Option<&'a merman_render::diagram_theme::ThemeRecipeReport>,
    pub(crate) host_admission_report:
        Option<&'a merman_render::diagram_theme::ThemeHostAdmissionReport>,
    pub(crate) effective_theme_resource_policy:
        &'a merman_render::diagram_theme::ThemeResourcePolicy,
}

#[cfg(merman_internal_theme_acceptance)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ThemeAcceptanceEvidenceSnapshot {
    root: ThemeEvidenceScopeProjection,
    family: ThemeEvidenceScopeProjection,
    source_residual_count: usize,
    mermaid_compatibility_residual_count: usize,
}

#[cfg(feature = "native-fonts")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFontDiagnostics {
    identity: String,
    selected_faces: Vec<String>,
}

#[cfg(feature = "native-fonts")]
impl NativeFontDiagnostics {
    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub fn selected_faces(&self) -> &[String] {
        &self.selected_faces
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderEvidence {
    execution_path: super::OperationExecutionPath,
    session: merman_render::environment::RenderSessionReport,
    family_id: merman_model::family::DiagramFamilyId,
    theme_evidence: ThemeEvidenceSummary,
    materialized_theme: Option<merman_model::config::MermaidThemeId>,
    theme_diagnostics: Box<[ThemeDiagnostic]>,
    required_capabilities: Box<[merman_render::RenderCapability]>,
    #[cfg(feature = "native-fonts")]
    native_font_diagnostics: Option<NativeFontDiagnostics>,
    #[cfg(any(feature = "png", feature = "jpeg", feature = "pdf"))]
    root_applied_capabilities: Box<[merman_render::diagram_theme::ThemeCapability]>,
    #[cfg(any(
        feature = "png",
        feature = "jpeg",
        feature = "pdf",
        merman_internal_theme_acceptance
    ))]
    native_filter_receipt: Option<merman_render::__private::NativeSvgFilterReceipt>,
    #[cfg(all(merman_internal_theme_acceptance, feature = "layout-cytoscape"))]
    architecture_text_receipt: Option<merman_render::__private::ArchitectureTextReceipt>,
    #[cfg(merman_internal_theme_acceptance)]
    theme_acceptance: ThemeAcceptanceEvidenceSnapshot,
}

impl RenderEvidence {
    #[must_use]
    pub(super) fn from_family(
        family: merman_render::family::FamilyRenderReport,
        required_capabilities: Vec<merman_render::RenderCapability>,
    ) -> Self {
        let family_id = family.family_id();
        let materialized_theme = family.materialized_theme();
        let (root, family_scope, family_evidence) = theme_evidence_scopes(&family);
        let source_residual_count = family_evidence.source_residual_count();
        let mermaid_compatibility_residual_count =
            family_evidence.mermaid_compatibility_residual_count();
        let theme_evidence = summarize_theme_evidence(
            root,
            family_scope,
            source_residual_count,
            mermaid_compatibility_residual_count,
        );
        #[cfg(any(feature = "png", feature = "jpeg", feature = "pdf"))]
        let root_applied_capabilities =
            merman_render::__private::root_applied_capabilities(&family);
        #[cfg(any(
            feature = "png",
            feature = "jpeg",
            feature = "pdf",
            merman_internal_theme_acceptance
        ))]
        let native_filter_receipt = merman_render::__private::family_native_filter_receipt(&family);
        #[cfg(all(merman_internal_theme_acceptance, feature = "layout-cytoscape"))]
        let architecture_text_receipt =
            merman_render::__private::architecture_text_receipt(&family).cloned();
        let (session, theme_diagnostics) =
            merman_render::__private::into_session_and_theme_diagnostics(family);
        Self {
            execution_path: super::OperationExecutionPath::Renderer,
            session,
            family_id,
            theme_evidence,
            materialized_theme,
            theme_diagnostics,
            required_capabilities: required_capabilities.into_boxed_slice(),
            #[cfg(feature = "native-fonts")]
            native_font_diagnostics: None,
            #[cfg(any(feature = "png", feature = "jpeg", feature = "pdf"))]
            root_applied_capabilities,
            #[cfg(any(
                feature = "png",
                feature = "jpeg",
                feature = "pdf",
                merman_internal_theme_acceptance
            ))]
            native_filter_receipt,
            #[cfg(all(merman_internal_theme_acceptance, feature = "layout-cytoscape"))]
            architecture_text_receipt,
            #[cfg(merman_internal_theme_acceptance)]
            theme_acceptance: ThemeAcceptanceEvidenceSnapshot {
                root,
                family: family_scope,
                source_residual_count,
                mermaid_compatibility_residual_count,
            },
        }
    }

    #[cfg(feature = "native-fonts")]
    pub(super) fn with_native_font_diagnostics(
        mut self,
        context: Option<&merman_export::NativeFontContext>,
    ) -> Self {
        self.native_font_diagnostics = context.map(|context| NativeFontDiagnostics {
            identity: context.identity().to_owned(),
            selected_faces: context.selected_faces(),
        });
        self
    }

    #[cfg(feature = "native-fonts")]
    pub fn native_font_diagnostics(&self) -> Option<&NativeFontDiagnostics> {
        self.native_font_diagnostics.as_ref()
    }

    #[must_use]
    pub const fn execution_path(&self) -> super::OperationExecutionPath {
        self.execution_path
    }

    #[must_use]
    pub(super) const fn session(&self) -> &merman_render::environment::RenderSessionReport {
        &self.session
    }

    #[must_use]
    pub(super) fn portability_requirement(
        &self,
    ) -> merman_render::diagram_theme::ThemePortabilityRequirement {
        self.session().portability_requirement()
    }

    #[cfg(any(
        feature = "png",
        feature = "jpeg",
        feature = "pdf",
        merman_internal_theme_acceptance
    ))]
    pub(crate) fn native_filter_receipt(
        &self,
    ) -> Option<merman_render::__private::NativeSvgFilterReceipt> {
        self.native_filter_receipt
    }

    #[cfg(all(merman_internal_theme_acceptance, feature = "layout-cytoscape"))]
    pub(crate) fn architecture_text_receipt(
        &self,
    ) -> Option<&merman_render::__private::ArchitectureTextReceipt> {
        self.architecture_text_receipt.as_ref()
    }

    #[must_use]
    pub fn measurement_routes(&self) -> &[merman_render::environment::TextMeasurementRoute; 4] {
        self.session().measurement_routes()
    }

    #[must_use]
    pub fn measurement(&self) -> &merman_render::environment::TextMeasurementReport {
        self.session().measurement()
    }

    #[must_use]
    pub fn operation_context(&self) -> &merman_model::runtime::OperationContext {
        self.session().operation_context()
    }

    #[must_use]
    pub const fn unix_millis(&self) -> i64 {
        self.session().unix_millis()
    }

    #[must_use]
    pub const fn local_date(&self) -> merman_model::time::CivilDate {
        self.session().local_date()
    }

    #[must_use]
    pub fn local_time_zone(&self) -> &merman_model::time::LocalTimeZoneProvenance {
        self.session().local_time_zone()
    }

    #[must_use]
    pub fn render_seed(&self) -> std::num::NonZeroU64 {
        self.session().render_seed()
    }

    #[must_use]
    pub const fn layout_work_units(&self) -> usize {
        self.session().layout_work_units()
    }

    #[must_use]
    pub const fn family_id(&self) -> merman_model::family::DiagramFamilyId {
        self.family_id
    }

    #[must_use]
    pub fn theme_recipe_fingerprint(
        &self,
    ) -> Option<merman_render::diagram_theme::ThemeRecipeFingerprint> {
        self.session().theme_recipe_fingerprint()
    }

    #[must_use]
    pub const fn font_catalogue_fingerprint(
        &self,
    ) -> merman_render::diagram_theme::FontCatalogueFingerprint {
        self.session().font_catalogue_fingerprint()
    }

    #[must_use]
    pub fn theme_diagnostics(&self) -> &[ThemeDiagnostic] {
        &self.theme_diagnostics
    }

    #[must_use]
    pub const fn theme_evidence(&self) -> ThemeEvidenceSummary {
        self.theme_evidence
    }

    #[must_use]
    pub const fn materialized_theme(&self) -> Option<merman_model::config::MermaidThemeId> {
        self.materialized_theme
    }

    #[must_use]
    pub fn required_capabilities(&self) -> &[merman_render::RenderCapability] {
        &self.required_capabilities
    }

    #[cfg(any(feature = "png", feature = "jpeg", feature = "pdf"))]
    pub(crate) fn root_applied_capabilities(
        &self,
    ) -> &[merman_render::diagram_theme::ThemeCapability] {
        &self.root_applied_capabilities
    }

    #[cfg(merman_internal_theme_acceptance)]
    pub(crate) fn theme_acceptance_evidence(&self) -> ThemeAcceptanceEvidenceProjection<'_> {
        ThemeAcceptanceEvidenceProjection {
            root: self.theme_acceptance.root,
            family: self.theme_acceptance.family,
            source_residual_count: self.theme_acceptance.source_residual_count,
            mermaid_compatibility_residual_count: self
                .theme_acceptance
                .mermaid_compatibility_residual_count,
            recipe_report: self.session().theme_recipe_report(),
            host_admission_report: self.session().theme_host_admission_report(),
            effective_theme_resource_policy:
                merman_render::__private::effective_theme_resource_policy(self.session()),
        }
    }
}

#[must_use]
fn theme_evidence_scopes(
    report: &merman_render::family::FamilyRenderReport,
) -> (
    ThemeEvidenceScopeProjection,
    ThemeEvidenceScopeProjection,
    merman_render::__private::FamilyEvidenceSummary,
) {
    theme_evidence_scope_projections(
        merman_render::__private::root_evidence(report),
        merman_render::__private::family_evidence(report),
    )
}

#[must_use]
pub(super) fn theme_evidence_from_summaries(
    root: merman_render::__private::RootEvidenceSummary,
    family: merman_render::__private::FamilyEvidenceSummary,
) -> ThemeEvidenceSummary {
    let (root_2, family_scope, family_2) = theme_evidence_scope_projections(root, family);
    summarize_theme_evidence(
        root_2,
        family_scope,
        family_2.source_residual_count(),
        family_2.mermaid_compatibility_residual_count(),
    )
}

#[must_use]
fn theme_evidence_scope_projections(
    root: merman_render::__private::RootEvidenceSummary,
    family: merman_render::__private::FamilyEvidenceSummary,
) -> (
    ThemeEvidenceScopeProjection,
    ThemeEvidenceScopeProjection,
    merman_render::__private::FamilyEvidenceSummary,
) {
    let root_status = match root.status() {
        merman_render::diagram_theme::RootThemeVerification::NotApplicable => {
            ThemeEvidenceStatus::NotApplicable
        }
        merman_render::diagram_theme::RootThemeVerification::Verified => {
            ThemeEvidenceStatus::Verified
        }
        merman_render::diagram_theme::RootThemeVerification::Unverified => {
            ThemeEvidenceStatus::Residual
        }
        merman_render::diagram_theme::RootThemeVerification::Incomplete => {
            ThemeEvidenceStatus::Incomplete
        }
        _ => ThemeEvidenceStatus::Incomplete,
    };

    let family_status = match family.status() {
        merman_render::__private::FamilyEvidenceStatus::NotApplicable => {
            ThemeEvidenceStatus::NotApplicable
        }
        merman_render::__private::FamilyEvidenceStatus::Verified => ThemeEvidenceStatus::Verified,
        merman_render::__private::FamilyEvidenceStatus::Unverified => ThemeEvidenceStatus::Residual,
        merman_render::__private::FamilyEvidenceStatus::Unadapted
        | merman_render::__private::FamilyEvidenceStatus::Incomplete => {
            ThemeEvidenceStatus::Incomplete
        }
    };

    (
        ThemeEvidenceScopeProjection {
            status: root_status,
            required_count: root.required_count(),
            accounted_count: root.accounted_count(),
            applied_count: root.applied_count(),
            not_applicable_count: 0,
            residual_count: root.residual_count(),
            output_mutated: root.output_mutated(),
        },
        ThemeEvidenceScopeProjection {
            status: family_status,
            required_count: family.required_count(),
            accounted_count: family.accounted_count(),
            applied_count: family.applied_count(),
            not_applicable_count: family.not_applicable_count(),
            residual_count: family.theme_residual_count(),
            output_mutated: family.output_mutated(),
        },
        family,
    )
}

#[must_use]
fn summarize_theme_evidence(
    root: ThemeEvidenceScopeProjection,
    family: ThemeEvidenceScopeProjection,
    source_residual_count: usize,
    mermaid_compatibility_residual_count: usize,
) -> ThemeEvidenceSummary {
    let extra_residual_count =
        source_residual_count.within_limits_add(mermaid_compatibility_residual_count);
    let residual_count = root
        .residual_count
        .within_limits_add(family.residual_count)
        .within_limits_add(extra_residual_count);
    let output_mutated = root.output_mutated || family.output_mutated;
    let status = if root.status == ThemeEvidenceStatus::NotApplicable
        && family.status == ThemeEvidenceStatus::NotApplicable
        && residual_count == 0
        && !output_mutated
    {
        ThemeEvidenceStatus::NotApplicable
    } else if root.is_satisfied()
        && family.is_satisfied()
        && extra_residual_count == 0
        && !output_mutated
    {
        ThemeEvidenceStatus::Verified
    } else if root.status == ThemeEvidenceStatus::Incomplete
        || family.status == ThemeEvidenceStatus::Incomplete
        || root.incomplete_count() != 0
        || family.incomplete_count() != 0
    {
        ThemeEvidenceStatus::Incomplete
    } else if residual_count != 0
        || output_mutated
        || root.status == ThemeEvidenceStatus::Residual
        || family.status == ThemeEvidenceStatus::Residual
    {
        ThemeEvidenceStatus::Residual
    } else {
        ThemeEvidenceStatus::Incomplete
    };

    ThemeEvidenceSummary::new(status, output_mutated)
}

#[cfg(test)]
mod tests {
    use super::{
        ThemeEvidenceScopeProjection, ThemeEvidenceStatus, ThemeEvidenceSummary,
        summarize_theme_evidence,
    };

    #[test]
    fn theme_evidence_status_exposes_the_complete_coarse_catalogue() {
        assert_eq!(
            ThemeEvidenceStatus::ALL,
            &[
                ThemeEvidenceStatus::NotApplicable,
                ThemeEvidenceStatus::Verified,
                ThemeEvidenceStatus::Residual,
                ThemeEvidenceStatus::Incomplete,
            ]
        );
    }

    #[test]
    fn theme_evidence_summary_rejects_output_mutation() {
        let summary = ThemeEvidenceSummary::new(ThemeEvidenceStatus::Verified, true);

        assert!(!summary.is_verified());
        assert!(!summary.is_satisfied());
    }

    #[test]
    fn not_applicable_theme_evidence_is_satisfied_but_not_verified() {
        let summary = ThemeEvidenceSummary::new(ThemeEvidenceStatus::NotApplicable, false);

        assert!(!summary.is_verified());
        assert!(summary.is_satisfied());
    }

    #[test]
    fn incomplete_theme_evidence_takes_precedence_over_residuals() {
        let root = ThemeEvidenceScopeProjection {
            status: ThemeEvidenceStatus::Incomplete,
            required_count: 2,
            accounted_count: 1,
            applied_count: 0,
            not_applicable_count: 0,
            residual_count: 1,
            output_mutated: false,
        };
        let family = ThemeEvidenceScopeProjection {
            status: ThemeEvidenceStatus::Residual,
            required_count: 1,
            accounted_count: 1,
            applied_count: 0,
            not_applicable_count: 0,
            residual_count: 1,
            output_mutated: false,
        };

        let summary = summarize_theme_evidence(root, family, 1, 1);

        assert_eq!(summary.status(), ThemeEvidenceStatus::Incomplete);
        assert!(!summary.is_satisfied());
    }
}
