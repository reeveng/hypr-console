use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use merman_model::OperationPhase;
use merman_model::presentation::PresentationConfig;

use crate::diagram_theme::{
    FamilyThemeDisposition, FamilyThemeMechanism, FamilyThemeMechanismKey, FamilyThemeRuleFacet,
    ResolvedDiagramTheme, ResolvedStyleProperty, ThemeCapability, ThemeTarget, ThemeVariant,
};
use crate::family::{
    DirectPaintExpectation, DirectStaticPaint, DirectStaticSelectorDomain, FamilyThemeEvidence,
    FamilyThemeOutcomes, FamilyThemeResidualReason, InheritedFontStackOutcome,
    InheritedFontStackPlan, SingleTitleFillPlan, TerminalVariantDomain, UnsupportedTerminalDomain,
    reconcile_unsupported_terminal_domains, resolve_direct_static_fill,
    resolved_style_property_for_facet, unsupported_residual_for_facet,
};
use crate::model::TreemapDiagramLayout;
use crate::resources::{OperationWorkMeter, PreparedTextRetainedReservation};

mod node_visual;

#[derive(Debug, Clone, Default)]
enum TreemapSourceTextOverride<T> {
    #[default]
    Generated,
    Inherited,
    Value(T),
    Unverified,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum TreemapVerification {
    #[default]
    Verified,
    Unverified,
}

impl TreemapVerification {
    fn record(&mut self, evidence: Self) {
        match evidence {
            Self::Verified => {}
            Self::Unverified => *self = Self::Unverified,
        }
    }
}

impl From<bool> for TreemapVerification {
    fn from(evidence: bool) -> Self {
        match evidence {
            true => Self::Verified,
            false => Self::Unverified,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct TreemapSourceTextStyle {
    visual: node_visual::TreemapNodeVisual,
    font_family: TreemapSourceTextOverride<Box<str>>,
    font_size_px: TreemapSourceTextOverride<f64>,
    font_weight: TreemapSourceTextOverride<Box<str>>,
    font_style: TreemapSourceTextOverride<Box<str>>,
    typography_verification: TreemapVerification,
}

impl TreemapSourceTextStyle {
    #[must_use]
    fn resolve(
        &self,
        root_font_family_css: &str,
        root_font_size_px: f64,
        generated_font_size_px: f64,
        generated_font_weight: Option<&str>,
        generated_font_style: Option<&str>,
    ) -> TreemapResolvedTextStyle {
        let mut verification = self.typography_verification;
        let (font_family, ownership) = match &self.font_family {
            TreemapSourceTextOverride::Generated | TreemapSourceTextOverride::Inherited => (
                Some(root_font_family_css.to_string()),
                crate::mermaid_style::CssFontFamilyOwnership::Inherited,
            ),
            TreemapSourceTextOverride::Value(font_family) => (
                Some(font_family.to_string()),
                crate::mermaid_style::CssFontFamilyOwnership::SourceOwned,
            ),
            TreemapSourceTextOverride::Unverified => {
                verification = TreemapVerification::Unverified;
                (
                    Some(root_font_family_css.to_string()),
                    crate::mermaid_style::CssFontFamilyOwnership::Unverified,
                )
            }
        };
        let font_size = match &self.font_size_px {
            TreemapSourceTextOverride::Generated => generated_font_size_px,
            TreemapSourceTextOverride::Inherited => root_font_size_px,
            TreemapSourceTextOverride::Value(font_size_px) => *font_size_px,
            TreemapSourceTextOverride::Unverified => {
                verification = TreemapVerification::Unverified;
                generated_font_size_px
            }
        };
        let font_weight = match &self.font_weight {
            TreemapSourceTextOverride::Generated => generated_font_weight.map(str::to_owned),
            TreemapSourceTextOverride::Inherited => None,
            TreemapSourceTextOverride::Value(font_weight) => Some(font_weight.to_string()),
            TreemapSourceTextOverride::Unverified => {
                verification = TreemapVerification::Unverified;
                generated_font_weight.map(str::to_owned)
            }
        };
        let font_style = match &self.font_style {
            TreemapSourceTextOverride::Generated => generated_font_style.map(str::to_owned),
            TreemapSourceTextOverride::Inherited => None,
            TreemapSourceTextOverride::Value(font_style) => Some(font_style.to_string()),
            TreemapSourceTextOverride::Unverified => {
                verification = TreemapVerification::Unverified;
                generated_font_style.map(str::to_owned)
            }
        };
        TreemapResolvedTextStyle {
            style: crate::text::TextStyle {
                font_family,
                font_size,
                font_weight,
                font_style,
            },
            font_family_ownership: ownership,
            verification,
        }
    }

    #[must_use]
    fn retained_bytes(&self) -> Option<usize> {
        #[must_use]
        fn override_bytes(value: &TreemapSourceTextOverride<Box<str>>) -> usize {
            match value {
                TreemapSourceTextOverride::Value(value) => value.len(),
                TreemapSourceTextOverride::Generated
                | TreemapSourceTextOverride::Inherited
                | TreemapSourceTextOverride::Unverified => 0,
            }
        }

        std::mem::size_of::<Self>()
            .checked_add(override_bytes(&self.font_family))?
            .checked_add(override_bytes(&self.font_weight))?
            .checked_add(override_bytes(&self.font_style))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TreemapResolvedTextStyle {
    style: crate::text::TextStyle,
    font_family_ownership: crate::mermaid_style::CssFontFamilyOwnership,
    verification: TreemapVerification,
}

impl TreemapResolvedTextStyle {
    #[must_use]
    pub(crate) const fn style(&self) -> &crate::text::TextStyle {
        &self.style
    }

    #[must_use]
    pub(crate) const fn font_family_ownership(
        &self,
    ) -> crate::mermaid_style::CssFontFamilyOwnership {
        self.font_family_ownership
    }

    #[must_use]
    pub(crate) fn with_font_size_px(&self, font_size_px: f64) -> Self {
        let mut resolved = self.clone();
        resolved.style.font_size = font_size_px;
        resolved
    }

    #[must_use]
    pub(crate) fn matches_measurement(&self, actual: &crate::text::TextStyle) -> bool {
        actual.font_family == self.style.font_family
            && <::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&actual.font_size, &self.style.font_size) == ::core::option::Option::Some(::core::cmp::Ordering::Equal)
            && actual.font_weight == self.style.font_weight
            && actual.font_style == self.style.font_style
    }
}

/// Final inherited Treemap font stack shared by CSS emission, text fitting, and evidence.
///
/// Treemap's other text sizes are role-local values from Mermaid (`14px`, `12px`, `10px`, and
/// the adaptive leaf sizes), so base `FontSize` remains intentionally unsupported. The inherited
/// stack is nevertheless a real consumer: Mermaid uses it for the title and all section/leaf text
/// while measuring those same terminals through `getComputedTextLength()`.
#[derive(Debug)]
pub(crate) struct TreemapTypographyThemePlan {
    css: super::css_binding::TreemapCssBinding,
    inherited_font_stack: InheritedFontStackPlan,
    text_fill: Option<DirectStaticPaint>,
    label_config_owns_text_fill: bool,
    value_config_owns_text_fill: bool,
    root_font_size_px: f64,
    section_source_styles: Box<[TreemapSourceTextStyle]>,
    leaf_source_styles: Box<[TreemapSourceTextStyle]>,
    possible_participating_text_count: usize,
    node_paint_requested: bool,
    node_label_requested: bool,
    node_pending: BTreeMap<FamilyThemeMechanismKey, BTreeSet<ThemeCapability>>,
    evidence: FamilyThemeOutcomes,
    terminal_receipt: OnceLock<TreemapTypographyTerminalSeal>,
    _retained_reservation: PreparedTextRetainedReservation,
    _visual_retained_reservation: Option<PreparedTextRetainedReservation>,
}

impl TreemapTypographyThemePlan {
    #[cfg(test)]
    pub(crate) fn resolve(
        theme: Option<&ResolvedDiagramTheme>,
        effective_config: &PresentationConfig,
        layout: &TreemapDiagramLayout,
        work_meter: std::sync::Arc<OperationWorkMeter>,
    ) -> crate::Result<Self> {
        Self::resolve_with_title_fill(theme, effective_config, layout, work_meter, None)
    }

    pub(crate) fn resolve_with_title_fill(
        theme: Option<&ResolvedDiagramTheme>,
        effective_config: &PresentationConfig,
        layout: &TreemapDiagramLayout,
        work_meter: std::sync::Arc<OperationWorkMeter>,
        title_fill: Option<&str>,
    ) -> crate::Result<Self> {
        let inherited_font_stack =
            InheritedFontStackPlan::resolve_property_local(theme, effective_config);
        let text_style = theme
            .map(|theme_2| {
                theme_2.style_with_work_meter(
                    ThemeTarget::Text,
                    ThemeVariant::Default,
                    None,
                    &work_meter,
                )
            })
            .transpose()?;
        let text_fill = theme.zip(text_style.as_ref()).and_then(|(theme_3, style)| {
            resolve_direct_static_fill(
                theme_3,
                style,
                &[ThemeTarget::Text],
                DirectStaticSelectorDomain::Default,
            )
        });
        let theme_text_color_is_source_owned =
            effective_config.config_paint_overrides_typed_default("themeVariables.textColor");
        let label_config_owns_text_fill = theme_text_color_is_source_owned
            || effective_config.config_paint_overrides_typed_default("treemap.labelColor");
        let value_config_owns_text_fill = theme_text_color_is_source_owned
            || effective_config.config_paint_overrides_typed_default("treemap.valueColor");
        let root_font_size_px = crate::config::config_theme_font_size_css_or_root_number_px(
            effective_config.as_value(),
            16.0,
        );
        let retained_upper_bound = treemap_source_style_retained_upper_bound(
            layout,
            inherited_font_stack.font_family_css().len(),
            work_meter.as_ref(),
        )?;
        let mut retained_reservation = work_meter
            .reserve_prepared_text_retained_bytes(retained_upper_bound)
            .map_err(crate::Error::from)?;




        let tracks_typography_evidence =
            theme.is_some() && inherited_font_stack.typography_requested();
        let mut possible_participating_text_count = if tracks_typography_evidence {
            usize::from(
                layout
                    .title
                    .as_deref()
                    .is_some_and(|title| !title.trim().is_empty()),
            )
        } else {
            0
        };
        let mut section_source_styles = Vec::with_capacity(layout.sections.len());

        for section in &layout.sections {
            let style = resolve_treemap_source_text_style(
                match section.css_compiled_styles.as_deref() {
                    ::core::option::Option::Some(option_value) => option_value,
                    ::core::option::Option::None => &[],
                },
                root_font_size_px,
                work_meter.as_ref(),
            )?;

            if tracks_typography_evidence {
                possible_participating_text_count = possible_participating_text_count
                    .saturating_add(
                        ::core::primitive::usize::wrapping_add(usize::from(section.depth != 0 && !section.name.trim().is_empty()), usize::from(
                                layout.show_values && section.depth != 0 && !::core::matches!(::core::primitive::f64::classify(section.value), ::core::num::FpCategory::Zero),
                            )),
                    );
            }

            section_source_styles.push(style);
        }

        let mut leaf_source_styles = Vec::with_capacity(layout.leaves.len());

        for leaf in &layout.leaves {
            let style = resolve_treemap_source_text_style(
                match leaf.css_compiled_styles.as_deref() {
                    ::core::option::Option::Some(option_value) => option_value,
                    ::core::option::Option::None => &[],
                },
                root_font_size_px,
                work_meter.as_ref(),
            )?;

            if tracks_typography_evidence {
                possible_participating_text_count = possible_participating_text_count
                    .saturating_add(
                        ::core::primitive::usize::wrapping_add(usize::from(!leaf.name.trim().is_empty()), usize::from(layout.show_values && !::core::matches!(::core::primitive::f64::classify(leaf.value), ::core::num::FpCategory::Zero))),
                    );
            }

            leaf_source_styles.push(style);
        }

        let retained_bytes = section_source_styles
            .iter()
            .chain(&leaf_source_styles)
            .try_fold(
                inherited_font_stack.font_family_css().len(),
                |retained, style| retained.checked_add(style.retained_bytes()?),
            )
            .ok_or_else(|| crate::Error::from(work_meter.arithmetic_overflow()))?;
        retained_reservation.reconcile_downward(retained_bytes);

        let mut css = super::css_binding::TreemapCssBinding::new(
            effective_config.as_value(),
            inherited_font_stack.font_family_css(),
        )?;

        match title_fill {
            Some(fill) => {
                css.title_color = fill.to_owned();
            },
            ::core::option::Option::None => {},
        }

        match text_fill.as_ref() {
            Some(fill) => {
                if !label_config_owns_text_fill {
                    css.label_color = fill.css().to_owned();
                }

                if !value_config_owns_text_fill {
                    css.value_color = fill.css().to_owned();
                }
            },
            ::core::option::Option::None => {},
        }

        Self {
            css,
            inherited_font_stack,
            text_fill,
            label_config_owns_text_fill,
            value_config_owns_text_fill,
            root_font_size_px,
            section_source_styles: section_source_styles.into_boxed_slice(),
            leaf_source_styles: leaf_source_styles.into_boxed_slice(),
            possible_participating_text_count,
            node_paint_requested: false,
            node_label_requested: false,
            node_pending: BTreeMap::new(),
            evidence: FamilyThemeOutcomes::default(),
            terminal_receipt: OnceLock::new(),
            _retained_reservation: retained_reservation,
            _visual_retained_reservation: None,
        }
        .prepare_node_visuals(layout, &work_meter, theme, effective_config)
    }

    #[must_use]
    pub(crate) fn font_family_css(&self) -> &str {
        self.css.common.font_family()
    }

    #[must_use]
    pub(crate) fn css_binding(&self) -> &super::css_binding::TreemapCssBinding {
        &self.css
    }

    #[must_use]
    pub(crate) fn section_visual(&self, index: usize) -> Option<&node_visual::TreemapNodeVisual> {
        self.section_source_styles
            .get(index)
            .map(|source| &source.visual)
    }

    #[must_use]
    pub(crate) fn leaf_visual(&self, index: usize) -> Option<&node_visual::TreemapNodeVisual> {
        self.leaf_source_styles
            .get(index)
            .map(|source| &source.visual)
    }

    #[must_use]
    pub(crate) fn label_text_fill_css(&self) -> Option<&str> {
        (!self.label_config_owns_text_fill)
            .then_some(self.text_fill.as_ref())
            .flatten()
            .map(DirectStaticPaint::css)
    }

    #[must_use]
    pub(crate) fn value_text_fill_css(&self) -> Option<&str> {
        (!self.value_config_owns_text_fill)
            .then_some(self.text_fill.as_ref())
            .flatten()
            .map(DirectStaticPaint::css)
    }

    #[must_use]
    pub(crate) fn title_text_style(&self, title_font_size_css: &str) -> TreemapResolvedTextStyle {
        let title_font_size_css_2 = crate::mermaid_style::strip_css_important(title_font_size_css);
        let title_font_size_px = if title_font_size_css_2.eq_ignore_ascii_case("inherit") {
            Some(self.root_font_size_px)
        } else {
            crate::mermaid_style::resolve_mermaid_font_size_px(
                title_font_size_css_2,
                crate::mermaid_style::CssFontSizeContext::new(
                    self.root_font_size_px,
                    self.root_font_size_px,
                ),
            )
        };
        let mut resolved = TreemapSourceTextStyle::default().resolve(
            self.font_family_css(),
            self.root_font_size_px,
            match title_font_size_px {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => 14.0,
            },
            None,
            None,
        );
        resolved
            .verification
            .record(TreemapVerification::from(title_font_size_px.is_some()));
        resolved
    }

    #[must_use]
    pub(crate) fn section_text_style(
        &self,
        index: usize,
        generated_font_size_px: f64,
        generated_font_weight: Option<&str>,
        generated_font_style: Option<&str>,
    ) -> TreemapResolvedTextStyle {
        self.section_source_styles
            .get(index)
            .map(|style| {
                style.resolve(
                    self.font_family_css(),
                    self.root_font_size_px,
                    generated_font_size_px,
                    generated_font_weight,
                    generated_font_style,
                )
            })
            .unwrap_or_else(|| TreemapResolvedTextStyle {
                style: crate::text::TextStyle {
                    font_family: Some(self.font_family_css().to_string()),
                    font_size: generated_font_size_px,
                    font_weight: generated_font_weight.map(str::to_owned),
                    font_style: generated_font_style.map(str::to_owned),
                },
                font_family_ownership: crate::mermaid_style::CssFontFamilyOwnership::Unverified,
                verification: TreemapVerification::Unverified,
            })
    }

    #[must_use]
    pub(crate) fn leaf_text_style(
        &self,
        index: usize,
        generated_font_size_px: f64,
    ) -> TreemapResolvedTextStyle {
        self.leaf_source_styles
            .get(index)
            .map(|style| {
                style.resolve(
                    self.font_family_css(),
                    self.root_font_size_px,
                    generated_font_size_px,
                    None,
                    None,
                )
            })
            .unwrap_or_else(|| TreemapResolvedTextStyle {
                style: crate::text::TextStyle {
                    font_family: Some(self.font_family_css().to_string()),
                    font_size: generated_font_size_px,
                    font_weight: None,
                    font_style: None,
                },
                font_family_ownership: crate::mermaid_style::CssFontFamilyOwnership::Unverified,
                verification: TreemapVerification::Unverified,
            })
    }

    #[must_use]
    pub(crate) fn begin_terminal_receipt(
        &self,
        layout: &TreemapDiagramLayout,
    ) -> Option<TreemapTypographyThemeReceipt<'_>> {
        (self.inherited_font_stack.typography_requested()
            || self.node_paint_requested
            || self.node_label_requested)
            .then(|| TreemapTypographyThemeReceipt::new(self, layout))
    }

    pub(crate) fn record_terminal(
        &self,
        mut receipt: TreemapTypographyThemeReceipt<'_>,
        theme: Option<&ResolvedDiagramTheme>,
        work_meter: &OperationWorkMeter,
    ) -> crate::Result<()> {
        let invalid_receipt = || crate::Error::InvalidModel {
            message: "Treemap typography receipt did not match the terminal SVG".to_string(),
        };
        let node_label_terminals = receipt.node_label_terminals.take();
        let mut seal = receipt.seal().ok_or_else(invalid_receipt)?;

        let mut fallback_evidence = FamilyThemeOutcomes::default();

        match node_label_terminals {
            Some(terminals) => {
                let theme = theme.ok_or_else(invalid_receipt)?;

                node_visual::record_text_paint_evidence(
                    theme,
                    &terminals,
                    &mut fallback_evidence,
                    work_meter,
                )?;
            },
            ::core::option::Option::None => {},
        }

        seal.fallback_evidence = Some(fallback_evidence);
        self.terminal_receipt.set(seal).map_err(|_| invalid_receipt())
    }

    pub(crate) fn record_evidence(&self, evidence: &mut FamilyThemeEvidence) {
        evidence.merge_borrowed(&self.evidence);

        for (key, capabilities) in &self.node_pending {
            if self.terminal_receipt.get().is_some() {
                evidence.mark_applied_with_capabilities(key.clone(), capabilities.iter().copied());
            } else {
                evidence.mark_residual(key.clone(), FamilyThemeResidualReason::UnsupportedPaint);
            }
        }

        let Some(receipt) = self.terminal_receipt.get() else {
            self.inherited_font_stack
                .record_unsupported_typography_evidence(
                    evidence,
                    self.possible_participating_text_count != 0,
                );

            if self.inherited_font_stack.typed_font_stack_requested()
                && self.possible_participating_text_count != 0
            {
                evidence.mark_residual(
                    FamilyThemeMechanismKey::Typography(
                        crate::diagram_theme::ThemeTypographyProperty::FontStack,
                    ),
                    FamilyThemeResidualReason::UnsupportedTypography,
                );
            }

            return;
        };

        match &receipt.fallback_evidence {
            Some(fallback) => {
                evidence.merge_borrowed(fallback);
            },
            ::core::option::Option::None => {},
        }

        if self.inherited_font_stack.typography_requested() {
            self.inherited_font_stack
                .record_unsupported_typography_evidence(evidence, receipt.participating_count != 0);

            if self.inherited_font_stack.typed_font_stack_requested() {
                let key = FamilyThemeMechanismKey::Typography(
                    crate::diagram_theme::ThemeTypographyProperty::FontStack,
                );

                match self.inherited_font_stack.outcome() {
                    InheritedFontStackOutcome::ConfigOwned => evidence.mark_not_applicable(key),
                    InheritedFontStackOutcome::Typed
                        if receipt.participating_count == 0
                            && receipt.source_owned_count == 0
                            && receipt.unverified_count == 0 =>
                    {
                        evidence.mark_not_applicable(key)
                    }
                    InheritedFontStackOutcome::Typed
                        if receipt.source_owned_count == receipt.participating_count
                            && receipt.unverified_count == 0 =>
                    {
                        evidence.mark_not_applicable(key)
                    }
                    InheritedFontStackOutcome::Typed
                        if receipt.participating_count != 0 && receipt.unverified_count == 0 =>
                    {
                        evidence.mark_applied_with_capabilities(key, [ThemeCapability::Typography])
                    }
                    InheritedFontStackOutcome::Typed | InheritedFontStackOutcome::Unsupported => {
                        evidence
                            .mark_residual(key, FamilyThemeResidualReason::UnsupportedTypography)
                    }
                    InheritedFontStackOutcome::Inactive => {}
                }
            }
        }
    }
}

fn treemap_source_style_retained_upper_bound(
    layout: &TreemapDiagramLayout,
    root_font_family_bytes: usize,
    work_meter: &OperationWorkMeter,
) -> crate::Result<usize> {
    let item_count = layout
        .sections
        .len()
        .checked_add(layout.leaves.len())
        .ok_or_else(|| crate::Error::from(work_meter.arithmetic_overflow()))?;
    let mut retained_bytes = item_count
        .checked_mul(std::mem::size_of::<TreemapSourceTextStyle>())
        .and_then(|bytes| bytes.checked_add(root_font_family_bytes))
        .ok_or_else(|| crate::Error::from(work_meter.arithmetic_overflow()))?;

    for declaration_lists in layout
        .sections
        .iter()
        .map(|section| match section.css_compiled_styles.as_deref() {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => &[],
        })
        .chain(
            layout
                .leaves
                .iter()
                .map(|leaf| match leaf.css_compiled_styles.as_deref() {
                    ::core::option::Option::Some(option_value) => option_value,
                    ::core::option::Option::None => &[],
                }),
        )
    {
        work_meter.charge(1)?;

        for declaration_list in declaration_lists {
            work_meter.charge(1)?;
            retained_bytes = retained_bytes
                .checked_add(declaration_list.len())
                .ok_or_else(|| crate::Error::from(work_meter.arithmetic_overflow()))?;
        }
    }

    Ok(retained_bytes)
}

/// CSS facts returned after successful writes, borrowing the prepared values. The typography
/// receipt never reparses the final stylesheet.
#[derive(Debug, Clone)]
pub(crate) struct TreemapTypographyCssEmission<'a> {
    font_family_css: &'a str,
    base_typography_emitted: bool,
    root_typography_emitted: bool,
    label_text_fill_css: &'a str,
    value_text_fill_css: &'a str,
}

impl<'a> TreemapTypographyCssEmission<'a> {
    #[must_use]
    pub(crate) fn new(
        font_family_css: &'a str,
        base_typography_emitted: bool,
        root_typography_emitted: bool,
        label_text_fill_css: &'a str,
        value_text_fill_css: &'a str,
    ) -> Self {
        Self {
            font_family_css,
            base_typography_emitted,
            root_typography_emitted,
            label_text_fill_css,
            value_text_fill_css,
        }
    }

    #[must_use]
    pub(crate) fn font_family_css(&self) -> &str {
        self.font_family_css
    }

    #[must_use]
    pub(crate) const fn base_typography_emitted(&self) -> bool {
        self.base_typography_emitted
    }

    #[must_use]
    pub(crate) const fn root_typography_emitted(&self) -> bool {
        self.root_typography_emitted
    }

    #[must_use]
    pub(crate) fn label_text_fill_css(&self) -> &str {
        self.label_text_fill_css
    }

    #[must_use]
    pub(crate) fn value_text_fill_css(&self) -> &str {
        self.value_text_fill_css
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TreemapTextRole {
    Title,
    SectionLabel,
    SectionValue,
    LeafLabel,
    LeafValue,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum TreemapTextFillOwnership {
    #[default]
    Generated,
    SourceOwned,
    Unverified,
}

#[derive(Debug, PartialEq, Eq)]
enum TreemapStylesheetVerification {
    Pending,
    Verified,
    Unverified,
}

#[derive(Debug)]
pub(crate) struct TreemapTypographyThemeReceipt<'a> {
    plan: &'a TreemapTypographyThemePlan,
    expected_font_family_css: &'a str,
    expected_label_text_fill_css: Option<&'a str>,
    expected_value_text_fill_css: Option<&'a str>,
    title_expected: bool,
    section_count: usize,
    leaf_count: usize,
    show_values: bool,
    next_role: usize,
    stylesheet: TreemapStylesheetVerification,
    terminals: TreemapVerification,
    participating_count: usize,
    config_owned_text_fill: [bool; 2],
    source_owned_count: usize,
    unverified_count: usize,
    next_node: usize,
    node_label_terminals: Option<Vec<node_visual::TreemapLabelTerminal>>,
}

#[derive(Debug)]
struct TreemapTypographyTerminalSeal {
    fallback_evidence: Option<FamilyThemeOutcomes>,
    participating_count: usize,
    source_owned_count: usize,
    unverified_count: usize,
}

impl<'a> TreemapTypographyThemeReceipt<'a> {
    #[must_use]
    fn new(plan: &'a TreemapTypographyThemePlan, layout: &TreemapDiagramLayout) -> Self {
        Self {
            plan,
            expected_font_family_css: plan.font_family_css(),
            expected_label_text_fill_css: plan.label_text_fill_css(),
            expected_value_text_fill_css: plan.value_text_fill_css(),
            title_expected: layout
                .title
                .as_deref()
                .is_some_and(|title| !title.trim().is_empty()),
            section_count: layout.sections.len(),
            leaf_count: layout.leaves.len(),
            show_values: layout.show_values,
            next_role: 0,
            stylesheet: TreemapStylesheetVerification::Pending,
            terminals: TreemapVerification::Verified,
            participating_count: 0,
            config_owned_text_fill: [
                plan.label_config_owns_text_fill,
                plan.value_config_owns_text_fill,
            ],
            source_owned_count: 0,
            unverified_count: 0,
            next_node: 0,
            node_label_terminals: plan.node_label_requested.then(|| {
                Vec::with_capacity(
                    layout
                        .sections
                        .len()
                        .saturating_add(layout.leaves.len())
                        .saturating_mul(::core::primitive::usize::wrapping_add(1, usize::from(layout.show_values))),
                )
            }),
        }
    }

    pub(crate) fn record_css_emission(&mut self, emission: TreemapTypographyCssEmission<'_>) {
        self.stylesheet = if self.stylesheet == TreemapStylesheetVerification::Pending
            && emission.base_typography_emitted()
            && emission.root_typography_emitted()
            && emission.font_family_css() == self.expected_font_family_css
            && self.expected_label_text_fill_css
                .is_none_or(|expected| emission.label_text_fill_css() == expected)
            && self.expected_value_text_fill_css
                .is_none_or(|expected| emission.value_text_fill_css() == expected)
        {
            TreemapStylesheetVerification::Verified
        } else {
            TreemapStylesheetVerification::Unverified
        };
    }

    #[must_use]
    fn expected_role(&self, terminal_index: usize) -> Option<TreemapTextRole> {
        let mut index = terminal_index;

        if self.title_expected {
            match index {
                0 => {
                    return Some(TreemapTextRole::Title);
                },
                _ => {},
            }

            index = index.saturating_sub(1);
        }

        let stride = usize::from(self.show_values).saturating_add(1);
        let section_terminals = self.section_count.saturating_mul(stride);

        if index < section_terminals {
            return Some(if self.show_values && index % stride == 1 {
                TreemapTextRole::SectionValue
            } else {
                TreemapTextRole::SectionLabel
            });
        }

        index = index.saturating_sub(section_terminals);
        let leaf_terminals = self.leaf_count.saturating_mul(stride);

        if index < leaf_terminals {
            return Some(if self.show_values && index % stride == 1 {
                TreemapTextRole::LeafValue
            } else {
                TreemapTextRole::LeafLabel
            });
        }

        None
    }

    #[must_use]
    fn expected_terminal_count(&self) -> usize {
        let stride = usize::from(self.show_values).saturating_add(1);
        usize::from(self.title_expected)
            .saturating_add(self.section_count.saturating_mul(stride))
            .saturating_add(self.leaf_count.saturating_mul(stride))
    }

    pub(crate) fn record_node(
        &mut self,
        section: bool,
        index: usize,
        fill: &str,
        stroke: &str,
        style: &str,
    ) {
        let ordinal = if section {
            index
        } else {
            self.section_count + index
        };
        self.terminals.record(TreemapVerification::from(
            self.stylesheet != TreemapStylesheetVerification::Pending && ordinal == self.next_node,
        ));
        let visual = if section {
            self.plan.section_visual(index)
        } else {
            self.plan.leaf_visual(index)
        };
        self.terminals.record(TreemapVerification::from(visual.is_some_and(|visual| {
            visual.fill == fill && visual.stroke == stroke && visual.rect_style == style
        })));
        self.next_node = self.next_node.saturating_add(1);
    }

    pub(crate) fn record_text(
        &mut self,
        role: TreemapTextRole,
        participates: bool,
        fill_ownership: TreemapTextFillOwnership,
        resolved: &TreemapResolvedTextStyle,
        measurement_matches: bool,
        emitted_fill: &str,
    ) {
        let stride = ::core::primitive::usize::wrapping_add(1, usize::from(self.show_values));
        let index = self
            .next_role
            .saturating_sub(usize::from(self.title_expected)).wrapping_div(stride);
        let visual = if role == TreemapTextRole::Title {
            None
        } else if index < self.section_count {
            self.plan.section_visual(index)
        } else {
            self.plan
                .leaf_visual(index.saturating_sub(self.section_count))
        };
        let value_role = matches!(
            role,
            TreemapTextRole::SectionValue | TreemapTextRole::LeafValue
        );
        let role_owns_fill = visual.is_some_and(|visual_2| visual_2.node_label_winner);
        let expected_paint = visual.and_then(|visual_3| {
            if value_role {
                visual_3.value_paint.as_ref()
            } else {
                visual_3.label_paint.as_ref()
            }
        });

        if participates {
            match visual {
                Some(visual_4) => {
                    let (plain, fitted) = if value_role {
                        (&visual_4.value_fill, &visual_4.fitted_value_fill)
                    } else {
                        (&visual_4.label_fill, &visual_4.fitted_label_fill)
                    };
                    self.terminals.record(TreemapVerification::from(
                        emitted_fill == plain || emitted_fill == fitted,
                    ));
                },
                ::core::option::Option::None => {},
            }

            if role != TreemapTextRole::Title
                && let Some(terminals) = &mut self.node_label_terminals
            {
                terminals.push(node_visual::TreemapLabelTerminal {
                    ordinal: visual.map_or(0, |visual_5| visual_5.ordinal),
                    source_owned: self.config_owned_text_fill[usize::from(value_role)]
                        || fill_ownership == TreemapTextFillOwnership::SourceOwned
                        || visual.is_some_and(|visual_6| visual_6.label_palette_owned),
                    unverified: fill_ownership == TreemapTextFillOwnership::Unverified,
                    paint: expected_paint
                        .map(|paint| (paint.rule_index(), paint.capability()))
                        .or_else(|| {
                            (!role_owns_fill)
                                .then_some(self.plan.text_fill.as_ref())
                                .flatten()
                                .map(|paint| (paint.rule_index(), paint.capability()))
                        }),
                });
            }
        }

        self.terminals.record(TreemapVerification::from(
            self.expected_role(self.next_role) == Some(role)
                && self.stylesheet != TreemapStylesheetVerification::Pending,
        ));
        self.next_role = self.next_role.saturating_add(1);

        if !participates {
            return;
        }

        self.participating_count = self.participating_count.saturating_add(1);
        let inherited_matches = resolved.font_family_ownership()
            != crate::mermaid_style::CssFontFamilyOwnership::Inherited
            || resolved.style().font_family.as_deref() == Some(self.expected_font_family_css);

        if resolved.verification == TreemapVerification::Unverified
            || !measurement_matches
            || !inherited_matches
        {
            self.unverified_count = self.unverified_count.saturating_add(1);
            return;
        }

        match resolved.font_family_ownership() {
            crate::mermaid_style::CssFontFamilyOwnership::Inherited => {}
            crate::mermaid_style::CssFontFamilyOwnership::SourceOwned => {
                self.source_owned_count = self.source_owned_count.saturating_add(1)
            }
            crate::mermaid_style::CssFontFamilyOwnership::Unverified => {
                self.unverified_count = self.unverified_count.saturating_add(1)
            }
        }
    }

    #[must_use]
    fn seal(self) -> Option<TreemapTypographyTerminalSeal> {
        (self.stylesheet == TreemapStylesheetVerification::Verified
            && self.terminals == TreemapVerification::Verified
            && self.next_role == self.expected_terminal_count()
            && (!self.plan.node_paint_requested
                || self.next_node == self.section_count + self.leaf_count))
            .then_some(TreemapTypographyTerminalSeal {
                fallback_evidence: None,
                participating_count: self.participating_count,
                source_owned_count: self.source_owned_count,
                unverified_count: self.unverified_count,
            })
    }
}

fn resolve_treemap_source_text_style(
    declaration_lists: &[String],
    root_font_size_px: f64,
    work_meter: &OperationWorkMeter,
) -> crate::Result<TreemapSourceTextStyle> {
    let mut style = TreemapSourceTextStyle::default();
    let font_size_context =
        crate::mermaid_style::CssFontSizeContext::new(root_font_size_px, root_font_size_px);

    for declaration_list in declaration_lists {
        work_meter.charge(1usize.saturating_add(declaration_list.len().div_ceil(64)))?;
        let mut checkpoint = || work_meter.checkpoint(OperationPhase::Layout);
        crate::mermaid_style::visit_style_declaration_boundaries_with_checkpoints(
            declaration_list,
            &mut checkpoint,
            |boundary| {
                work_meter.charge(1)?;
                let raw = boundary.raw();

                let Some(declaration) = crate::mermaid_style::parse_style_declaration(raw) else {
                    let property = raw
                        .split_once(':')
                        .map(|(property, _)| property.trim())
                        .unwrap_or_else(|| raw.trim());

                    match property {
                        "font-family" => style.font_family = TreemapSourceTextOverride::Unverified,
                        "font-size" => style.font_size_px = TreemapSourceTextOverride::Unverified,
                        "font-weight" => style.font_weight = TreemapSourceTextOverride::Unverified,
                        "font-style" => style.font_style = TreemapSourceTextOverride::Unverified,
                        "text-transform" | "letter-spacing" | "word-spacing" | "white-space" => {
                            style.typography_verification = TreemapVerification::Unverified
                        }
                        _ => {}
                    }

                    return Ok(true);
                };




                match declaration.property_source().trim() {
                    "font-family" => {
                        style.font_family = if declaration.important() {


                            TreemapSourceTextOverride::Unverified
                        } else if declaration.inherits_property_value() {
                            TreemapSourceTextOverride::Inherited
                        } else if crate::mermaid_style::is_static_css_font_family_list(
                            declaration.value(),
                        ) {
                            TreemapSourceTextOverride::Value(<::std::boxed::Box<::core::primitive::str> as ::core::convert::From<&::core::primitive::str>>::from(declaration.value()))
                        } else {
                            TreemapSourceTextOverride::Unverified
                        };
                    }
                    "font-size" => {
                        style.font_size_px = if declaration.important() {
                            TreemapSourceTextOverride::Unverified
                        } else if declaration.inherits_property_value() {
                            TreemapSourceTextOverride::Inherited
                        } else if let Some(font_size_px) =
                            declaration.resolve_font_size_px(font_size_context)
                        {
                            if font_size_px.is_finite() && font_size_px >= 0.0 {
                                TreemapSourceTextOverride::Value(font_size_px)
                            } else {
                                TreemapSourceTextOverride::Unverified
                            }
                        } else {
                            TreemapSourceTextOverride::Unverified
                        };
                    }
                    "font-weight" => {
                        style.font_weight = if declaration.important() {
                            TreemapSourceTextOverride::Unverified
                        } else if declaration.inherits_property_value() {
                            TreemapSourceTextOverride::Inherited
                        } else if crate::mermaid_style::is_supported_css_font_weight_value(
                            declaration.value(),
                        ) {
                            TreemapSourceTextOverride::Value(<::std::boxed::Box<::core::primitive::str> as ::core::convert::From<&::core::primitive::str>>::from(declaration.value()))
                        } else {
                            TreemapSourceTextOverride::Unverified
                        };
                    }
                    "font-style" => {
                        style.font_style = if declaration.important() {
                            TreemapSourceTextOverride::Unverified
                        } else if declaration.inherits_property_value() {
                            TreemapSourceTextOverride::Inherited
                        } else if crate::mermaid_style::is_supported_css_font_style_value(
                            declaration.value(),
                        ) {
                            TreemapSourceTextOverride::Value(<::std::boxed::Box<::core::primitive::str> as ::core::convert::From<&::core::primitive::str>>::from(declaration.value()))
                        } else {
                            TreemapSourceTextOverride::Unverified
                        };
                    }
                    "text-transform" => {
                        style.typography_verification.record(TreemapVerification::from(
                            !declaration.important()
                                && (declaration.inherits_property_value()
                                    || declaration.value().eq_ignore_ascii_case("none")),
                        ));
                    }
                    "letter-spacing" => {
                        style.typography_verification.record(TreemapVerification::from(
                            !declaration.important()
                                && (declaration.inherits_property_value()
                                    || declaration.value().eq_ignore_ascii_case("normal")
                                    || declaration.svg_number_or_px() == Some(0.0)),
                        ));
                    }
                    "word-spacing" => {
                        style.typography_verification.record(TreemapVerification::from(
                            !declaration.important()
                                && (declaration.inherits_property_value()
                                    || declaration.value().eq_ignore_ascii_case("normal")
                                    || declaration.svg_number_or_px() == Some(0.0)),
                        ));
                    }
                    "white-space" => {
                        style.typography_verification.record(TreemapVerification::from(
                            !declaration.important()
                                && (declaration.inherits_property_value()
                                    || declaration.value().eq_ignore_ascii_case("normal")),
                        ));
                    }
                    _ => {}
                }

                Ok(true)
            },
        )?;
    }

    Ok(style)
}

/// Final Treemap title fill shared by stylesheet emission and terminal evidence.
#[derive(Debug)]
pub(crate) struct TreemapTitleThemePlan {
    fill: SingleTitleFillPlan,
}

impl TreemapTitleThemePlan {
    pub(crate) fn resolve(
        theme: Option<&ResolvedDiagramTheme>,
        effective_config: &PresentationConfig,
        title: Option<&str>,
        work_meter: &OperationWorkMeter,
    ) -> crate::Result<Self> {
        let Some(theme_2) = theme else {
            return Ok(Self {
                fill: SingleTitleFillPlan::default(),
            });
        };

        let title_present = title.is_some_and(|title_2| !title_2.trim().is_empty());
        let config_owns_fill = effective_config
            .config_paint_overrides_typed_default("treemap.titleColor")
            || effective_config.config_paint_overrides_typed_default("themeVariables.titleColor");
        let fill = SingleTitleFillPlan::resolve(
            theme_2,
            title_present,
            config_owns_fill,
            FamilyThemeOutcomes::default(),
            work_meter,
        )?;
        Ok(Self { fill })
    }

    #[must_use]
    pub(crate) fn fill_css(&self) -> Option<&str> {
        self.fill.fill_css()
    }

    #[must_use]
    pub(crate) fn begin_terminal_receipt(&self) -> Option<TreemapTitleThemeReceipt<'_>> {
        self.fill.fill_css().map(TreemapTitleThemeReceipt::new)
    }

    pub(crate) fn record_terminal(&self, receipt: TreemapTitleThemeReceipt<'_>) -> crate::Result<()> {
        if self.fill
            .fill_css()
            .is_some_and(|fill_css| receipt.proves(fill_css) && self.fill.record_proven_terminal())
        {
            Ok(())
        } else {
            Err(crate::Error::InvalidModel {
                message: "Treemap title theme receipt did not match the terminal SVG".to_string(),
            })
        }
    }

    pub(crate) fn record_evidence(&self, evidence: &mut FamilyThemeEvidence) {
        self.fill.record_evidence(evidence);
    }
}

/// Writer-owned proof that the selected title fill reached both the stylesheet and title node.
#[derive(Debug)]
pub(crate) struct TreemapTitleThemeReceipt<'a> {
    expected_fill: &'a str,
    css_emitted: bool,
    title_text_count: usize,
    terminals: TreemapVerification,
}

impl<'a> TreemapTitleThemeReceipt<'a> {
    #[must_use]
    fn new(expected_fill: &'a str) -> Self {
        Self {
            expected_fill,
            css_emitted: false,
            title_text_count: 0,
            terminals: TreemapVerification::Verified,
        }
    }

    pub(crate) fn record_stylesheet(&mut self, emitted_class: &str, emitted_fill: &str) {
        if self.css_emitted {
            self.terminals = TreemapVerification::Unverified;
            return;
        }

        self.terminals.record(TreemapVerification::from(
            emitted_class == super::TREEMAP_TITLE_CLASS && emitted_fill == self.expected_fill,
        ));
        self.css_emitted = true;
    }

    pub(crate) fn record_title_text(&mut self, emitted_class: &str) {
        self.title_text_count = self.title_text_count.saturating_add(1);
        self.terminals
            .record(TreemapVerification::from(emitted_class == super::TREEMAP_TITLE_CLASS));
    }

    #[must_use]
    fn proves(&self, expected_fill: &str) -> bool {
        self.expected_fill == expected_fill
            && self.css_emitted
            && self.title_text_count == 1
            && self.terminals == TreemapVerification::Verified
    }
}

#[cfg(test)]
mod tests {
    fn collect_evidence(
        theme: &crate::diagram_theme::ResolvedDiagramTheme,
        record: impl FnOnce(&mut crate::family::FamilyThemeEvidence),
    ) -> crate::family::FamilyThemeEvidence {
        let mut evidence = crate::family::FamilyThemeEvidence::from_theme(Some(theme));
        record(&mut evidence);
        evidence
    }

    use super::{TreemapTitleThemePlan, TreemapTitleThemeReceipt, TreemapTypographyThemePlan};
    use crate::DiagramFamilyId;
    use crate::diagram_theme::{
        CanvasPaint, DiagramThemeCompiler, DiagramThemeSpec, OrdinalPalette, ThemeColorValue,
        ThemeRule, ThemeRuleSet, ThemeStylePatch, ThemeTarget,
    };
    use crate::model::{TreemapDiagramLayout, TreemapLeafLayout, TreemapSectionLayout};
    use crate::resources::{OperationWorkMeter, RenderResourcePolicy};
    use serde_json::json;

    #[test]
    fn unthemed_typography_plan_skips_evidence_only_participating_text_scan() {
        let layout = TreemapDiagramLayout {
            title_height: 30.0,
            width: 960.0,
            height: 500.0,
            use_max_width: true,
            diagram_padding: 8.0,
            show_values: true,
            value_format: ",".to_string(),
            acc_title: None,
            acc_descr: None,
            title: Some("A title that still needs ordinary rendering".to_string()),
            sections: vec![TreemapSectionLayout {
                name: "A section".to_string(),
                depth: 1,
                value: 3.0,
                x0: 0.0,
                y0: 0.0,
                x1: 100.0,
                y1: 100.0,
                class_selector: None,
                css_compiled_styles: None,
            }],
            leaves: vec![TreemapLeafLayout {
                name: "A leaf".to_string(),
                value: 2.0,
                parent_name: Some("A section".to_string()),
                x0: 0.0,
                y0: 0.0,
                x1: 50.0,
                y1: 50.0,
                class_selector: None,
                css_compiled_styles: None,
            }],
        };
        let meter = OperationWorkMeter::new(RenderResourcePolicy::unbounded_for_trusted_input());
        let config = crate::test_support::presentation_config(json!({}));
        let plan = TreemapTypographyThemePlan::resolve(None, &config, &layout, meter.into())
            .expect("resolve unthemed Treemap typography plan");

        assert_eq!(plan.possible_participating_text_count, 0);
        assert!(plan.begin_terminal_receipt(&layout).is_none());
    }

    #[test]
    fn title_receipt_requires_one_matching_stylesheet_and_title_checkpoint() {
        let mut complete = TreemapTitleThemeReceipt::new("#123456");
        complete.record_stylesheet(super::super::TREEMAP_TITLE_CLASS, "#123456");
        complete.record_title_text("treemapTitle");
        assert!(complete.proves("#123456"));
        assert!(!complete.proves("#abcdef"));
        complete.record_title_text("treemapTitle");
        assert!(!complete.proves("#123456"));

        let mut missing_stylesheet = TreemapTitleThemeReceipt::new("#123456");
        missing_stylesheet.record_title_text("treemapTitle");
        assert!(!missing_stylesheet.proves("#123456"));

        let mut duplicate_stylesheet = TreemapTitleThemeReceipt::new("#123456");
        duplicate_stylesheet.record_stylesheet(super::super::TREEMAP_TITLE_CLASS, "#123456");
        duplicate_stylesheet.record_title_text("treemapTitle");
        duplicate_stylesheet.record_stylesheet(super::super::TREEMAP_TITLE_CLASS, "#123456");
        assert!(!duplicate_stylesheet.proves("#123456"));

        let mut empty_fill = TreemapTitleThemeReceipt::new("");
        empty_fill.record_stylesheet(super::super::TREEMAP_TITLE_CLASS, "");
        empty_fill.record_title_text("treemapTitle");
        assert!(empty_fill.proves(""));

        let mut missing_title = TreemapTitleThemeReceipt::new("#123456");
        missing_title.record_stylesheet(super::super::TREEMAP_TITLE_CLASS, "#123456");
        assert!(!missing_title.proves("#123456"));

        let mut wrong_fill = TreemapTitleThemeReceipt::new("#123456");
        wrong_fill.record_stylesheet(super::super::TREEMAP_TITLE_CLASS, "#abcdef");
        wrong_fill.record_title_text("treemapTitle");
        assert!(!wrong_fill.proves("#123456"));
        wrong_fill.record_stylesheet(super::super::TREEMAP_TITLE_CLASS, "#123456");
        assert!(!wrong_fill.proves("#123456"));

        let mut wrong_class = TreemapTitleThemeReceipt::new("#123456");
        wrong_class.record_stylesheet("otherTitle", "#123456");
        wrong_class.record_title_text("treemapTitle");
        assert!(!wrong_class.proves("#123456"));
        wrong_class.record_stylesheet(super::super::TREEMAP_TITLE_CLASS, "#123456");
        assert!(!wrong_class.proves("#123456"));
    }

    #[test]
    fn typed_title_fill_shadows_unsupported_ordinal_palette() {
        let palette = OrdinalPalette::new([
            ThemeColorValue::parse("#abcdef").expect("valid Treemap ordinal palette color")
        ])
        .expect("non-empty Treemap ordinal palette");
        let resolved = DiagramThemeCompiler::new()
            .compile(
                DiagramThemeSpec::new().with_styles(
                    ThemeRuleSet::default()
                        .with_rule(ThemeRule::new(
                            ThemeTarget::Title,
                            ThemeStylePatch::default().with_fill(
                                CanvasPaint::solid("#123456").expect("valid Treemap title fill"),
                            ),
                        ))
                        .with_ordinal_palette(ThemeTarget::Title, palette),
                ),
            )
            .expect("compile Treemap title fill and palette theme")
            .resolve(DiagramFamilyId::TREEMAP);
        let meter = OperationWorkMeter::new(RenderResourcePolicy::unbounded_for_trusted_input());
        let config = crate::test_support::presentation_config(json!({}));
        let plan = TreemapTitleThemePlan::resolve(Some(&resolved), &config, Some("Title"), &meter)
            .expect("resolve Treemap title theme");
        let mut receipt = plan.begin_terminal_receipt().expect("typed title receipt");
        receipt.record_stylesheet(super::super::TREEMAP_TITLE_CLASS, "#123456");
        receipt.record_title_text(super::super::TREEMAP_TITLE_CLASS);
        plan.record_terminal(receipt).expect("record typed title receipt");

        let evidence = collect_evidence(&resolved, |evidence| plan.record_evidence(evidence));
        assert_eq!(evidence.required_mechanisms().len(), 2);
        assert_eq!(evidence.applied().len(), 1);
        assert_eq!(evidence.not_applicable_mechanisms().len(), 1);
        assert!(evidence.residuals().is_empty());
    }
}
