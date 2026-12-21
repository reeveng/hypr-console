use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use merman_model::presentation::PresentationConfig;

use crate::diagram_theme::{
    FamilyThemeDisposition, FamilyThemeMechanismKey, ResolvedDiagramTheme, ThemeCapability,
    ThemeTarget, ThemeVariant,
};
use crate::family::{
    FamilyThemeEvidence, FamilyThemeOutcomes, FamilyThemeResidualReason, TerminalVariantDomain,
    UnsupportedTerminalDomain, reconcile_unsupported_terminal_domains,
};
use crate::model::{GitGraphCommitLayout, GitGraphDiagramLayout};
use crate::resources::{OperationWorkError, OperationWorkMeter};

mod branch_stroke;
mod node_paint;
mod static_paint;
mod text_paint;
mod typography;

use branch_stroke::GitGraphBranchStrokePlan;
pub(crate) use branch_stroke::GitGraphBranchStrokeReceipt;
pub(crate) use node_paint::GitGraphNodePaintCss;
pub(crate) use static_paint::GitGraphStaticPaintPlan;
use text_paint::GitGraphTextPaintPlan;
pub(crate) use typography::{
    GitGraphTypographyCssEmission, GitGraphTypographyThemePlan, gitgraph_commit_label_is_visible,
    gitgraph_tags_in_output_order,
};

pub(crate) const GITGRAPH_PALETTE_SLOT_COUNT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitGraphLabelEvent {
    Commit(usize),
    Tag(usize, usize),
}

impl GitGraphLabelEvent {
    #[must_use]
    fn text(self, layout: &GitGraphDiagramLayout) -> Option<&str> {
        match self {
            Self::Commit(index) => {
                let commit = layout.commits.get(index)?;

                Some(commit.id.as_str())
            }
            Self::Tag(commit_index, output_index) => {
                let commit = layout.commits.get(commit_index)?;
                let tags = &commit.tags;
                tags.get(tags.len().checked_sub(output_index.checked_add(1)?)?)
                    .map(String::as_str)
            }
        }
    }
}

#[derive(Debug)]
struct GitGraphLabelEvents<'a> {
    layout: &'a GitGraphDiagramLayout,
    commit_index: usize,
    label_checked: bool,
    next_tag: usize,
}

impl<'a> GitGraphLabelEvents<'a> {
    #[must_use]
    fn new(layout: &'a GitGraphDiagramLayout) -> Self {
        Self {
            layout,
            commit_index: 0,
            label_checked: false,
            next_tag: 0,
        }
    }
}

impl Iterator for GitGraphLabelEvents<'_> {
    type Item = GitGraphLabelEvent;

    fn next(&mut self) -> Option<Self::Item> {
        while let Some(commit) = self.layout.commits.get(self.commit_index) {
            if !self.label_checked {
                self.label_checked = true;

                if gitgraph_commit_label_is_visible(self.layout, commit) {
                    return Some(GitGraphLabelEvent::Commit(self.commit_index));
                }
            }

            if self.next_tag < commit.tags.len() {
                let tag = self.next_tag;

                match (1, &mut self.next_tag) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                return Some(GitGraphLabelEvent::Tag(self.commit_index, tag));
            }

            match (1, &mut self.commit_index) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            self.label_checked = false;
            self.next_tag = 0;
        }

        None
    }
}

const GIT_COLOR_PATHS: [&str; GITGRAPH_PALETTE_SLOT_COUNT] = [
    "themeVariables.git0",
    "themeVariables.git1",
    "themeVariables.git2",
    "themeVariables.git3",
    "themeVariables.git4",
    "themeVariables.git5",
    "themeVariables.git6",
    "themeVariables.git7",
];

const NODE_BORDER_PATH: &str = "themeVariables.nodeBorder";
const MAIN_BACKGROUND_PATH: &str = "themeVariables.mainBkg";
const PRIMARY_COLOR_PATH: &str = "themeVariables.primaryColor";
const BORDER_COLOR_ARRAY_PATH: &str = "themeVariables.borderColorArray";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitGraphPaletteSurface {
    Commit,
    Arrow,
    BranchLabelBackground,
}

impl GitGraphPaletteSurface {
    pub(crate) const ALL: [Self; 3] = [Self::Commit, Self::Arrow, Self::BranchLabelBackground];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitGraphPaletteSource {
    Git(usize),
    NodeBorder,
    MainBackground,
    PrimaryColor,
    BorderColorArray,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitGraphCommitPaletteRole {
    BranchSlot,
    State,
}

const NORMAL_COMMIT_PALETTE_ROLES: [GitGraphCommitPaletteRole; 1] =
    [GitGraphCommitPaletteRole::BranchSlot];
const REVERSE_COMMIT_PALETTE_ROLES: [GitGraphCommitPaletteRole; 2] = [
    GitGraphCommitPaletteRole::BranchSlot,
    GitGraphCommitPaletteRole::State,
];
const HIGHLIGHT_COMMIT_PALETTE_ROLES: [GitGraphCommitPaletteRole; 1] =
    [GitGraphCommitPaletteRole::State];
const MERGE_COMMIT_PALETTE_ROLES: [GitGraphCommitPaletteRole; 2] = [
    GitGraphCommitPaletteRole::BranchSlot,
    GitGraphCommitPaletteRole::State,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitGraphCommitKind {
    Normal,
    Reverse,
    Highlight,
    Merge,
    CherryPick,
}

impl GitGraphCommitKind {
    #[must_use]
    pub(crate) fn from_layout(commit: &GitGraphCommitLayout) -> Self {
        match commit.custom_type.unwrap_or(commit.commit_type) {
            1 => Self::Reverse,
            2 => Self::Highlight,
            3 => Self::Merge,
            4 => Self::CherryPick,
            _ => Self::Normal,
        }
    }

    #[must_use]
    pub(crate) const fn class_name(self) -> &'static str {
        match self {
            Self::Normal => "commit-normal",
            Self::Reverse => "commit-reverse",
            Self::Highlight => "commit-highlight",
            Self::Merge => "commit-merge",
            Self::CherryPick => "commit-cherry-pick",
        }
    }

    #[must_use]
    pub(crate) const fn palette_element_roles(self) -> &'static [GitGraphCommitPaletteRole] {
        match self {
            Self::Normal => &NORMAL_COMMIT_PALETTE_ROLES,
            Self::Reverse => &REVERSE_COMMIT_PALETTE_ROLES,
            Self::Highlight => &HIGHLIGHT_COMMIT_PALETTE_ROLES,
            Self::Merge => &MERGE_COMMIT_PALETTE_ROLES,
            Self::CherryPick => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct GitGraphPaletteSurfaceSet {
    commit: bool,
    arrow: bool,
    branch_label_background: bool,
}

impl GitGraphPaletteSurfaceSet {
    fn insert(&mut self, surface: GitGraphPaletteSurface) {
        match surface {
            GitGraphPaletteSurface::Commit => self.commit = true,
            GitGraphPaletteSurface::Arrow => self.arrow = true,
            GitGraphPaletteSurface::BranchLabelBackground => self.branch_label_background = true,
        }
    }

    #[must_use]
    fn contains(self, surface: GitGraphPaletteSurface) -> bool {
        match surface {
            GitGraphPaletteSurface::Commit => self.commit,
            GitGraphPaletteSurface::Arrow => self.arrow,
            GitGraphPaletteSurface::BranchLabelBackground => self.branch_label_background,
        }
    }

    #[must_use]
    fn any(self) -> bool {
        self.commit || self.arrow || self.branch_label_background
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GitGraphPaletteSurfaceOwnership {
    fill_owned_by_slot: [GitGraphPaletteSurfaceSet; GITGRAPH_PALETTE_SLOT_COUNT],
    stroke_owned_by_slot: [GitGraphPaletteSurfaceSet; GITGRAPH_PALETTE_SLOT_COUNT],
}

impl Default for GitGraphPaletteSurfaceOwnership {
    fn default() -> Self {
        Self {
            fill_owned_by_slot: [GitGraphPaletteSurfaceSet::default(); GITGRAPH_PALETTE_SLOT_COUNT],
            stroke_owned_by_slot: [GitGraphPaletteSurfaceSet::default();
                GITGRAPH_PALETTE_SLOT_COUNT],
        }
    }
}

impl GitGraphPaletteSurfaceOwnership {
    pub(crate) fn mark_fill_owned(&mut self, surface: GitGraphPaletteSurface, slot: usize) {
        {
            match self.fill_owned_by_slot.get_mut(slot) {
                Some(owned) => {
                    owned.insert(surface);
                },
                ::core::option::Option::None => {},
            };
        }
    }

    pub(crate) fn mark_stroke_owned(&mut self, surface: GitGraphPaletteSurface, slot: usize) {
        {
            match self.stroke_owned_by_slot.get_mut(slot) {
                Some(owned) => {
                    owned.insert(surface);
                },
                ::core::option::Option::None => {},
            };
        }
    }

    #[must_use]
    fn owns_fill(self, surface: GitGraphPaletteSurface, slot: usize) -> bool {
        self.fill_owned_by_slot
            .get(slot)
            .is_some_and(|owned| owned.contains(surface))
    }

    #[must_use]
    fn owns_stroke(self, surface: GitGraphPaletteSurface, slot: usize) -> bool {
        self.stroke_owned_by_slot
            .get(slot)
            .is_some_and(|owned| owned.contains(surface))
    }
}

#[derive(Debug, Clone, Copy)]
struct GitGraphPaletteSourceOwnership {
    git: [bool; GITGRAPH_PALETTE_SLOT_COUNT],
    node_border: bool,
    main_background: bool,
    primary_color: bool,
    border_color_array: bool,
}

impl Default for GitGraphPaletteSourceOwnership {
    fn default() -> Self {
        Self {
            git: [false; GITGRAPH_PALETTE_SLOT_COUNT],
            node_border: false,
            main_background: false,
            primary_color: false,
            border_color_array: false,
        }
    }
}

impl GitGraphPaletteSourceOwnership {
    #[must_use]
    fn from_config(config: &PresentationConfig) -> Self {
        Self {
            git: std::array::from_fn(|slot| {
                config.config_paint_overrides_typed_default(GIT_COLOR_PATHS[slot])
            }),
            node_border: config.config_paint_overrides_typed_default(NODE_BORDER_PATH),
            main_background: config.config_paint_overrides_typed_default(MAIN_BACKGROUND_PATH),
            primary_color: config.config_paint_overrides_typed_default(PRIMARY_COLOR_PATH),
            border_color_array: config
                .config_paint_overrides_typed_default(BORDER_COLOR_ARRAY_PATH),
        }
    }

    #[must_use]
    fn owns(self, source: GitGraphPaletteSource) -> bool {
        match source {
            GitGraphPaletteSource::Git(slot) => match self.git.get(slot).copied() {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => false,
            },
            GitGraphPaletteSource::NodeBorder => self.node_border,
            GitGraphPaletteSource::MainBackground => self.main_background,
            GitGraphPaletteSource::PrimaryColor => self.primary_color,
            GitGraphPaletteSource::BorderColorArray => self.border_color_array,
        }
    }
}

#[derive(Debug)]
struct GitGraphNodePaletteFill {
    css: String,
    capability: ThemeCapability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExpectedCommitElement {
    commit_index: usize,
    element_index: usize,
    slot: usize,
    role: GitGraphCommitPaletteRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExpectedStylesheetRule {
    surface: GitGraphPaletteSurface,
    slot: usize,
}

#[derive(Debug)]
pub(crate) struct GitGraphNodePalettePlan {
    fills_by_slot: [Option<GitGraphNodePaletteFill>; GITGRAPH_PALETTE_SLOT_COUNT],
    fill_winner_by_slot: [bool; GITGRAPH_PALETTE_SLOT_COUNT],
    branch_stroke: GitGraphBranchStrokePlan,
    text_paint: GitGraphTextPaintPlan,
    evidence: FamilyThemeOutcomes,
    palette_key: Option<FamilyThemeMechanismKey>,
    visible_surfaces: [GitGraphPaletteSurfaceSet; GITGRAPH_PALETTE_SLOT_COUNT],
    mermaid_source_ownership: GitGraphPaletteSourceOwnership,
    expected_branch_label_slots: Vec<usize>,
    expected_arrow_slots: Vec<usize>,
    expected_commit_elements: Vec<ExpectedCommitElement>,
    terminal_ownership: GitGraphPaletteSurfaceOwnership,
    terminal_declarations: [[(bool, bool); 3]; GITGRAPH_PALETTE_SLOT_COUNT],
    terminal_receipt: OnceLock<GitGraphNodePaletteReceipt>,
}

impl GitGraphNodePalettePlan {
    pub(crate) fn resolve(
        theme: Option<&ResolvedDiagramTheme>,
        effective_config: &PresentationConfig,
        layout: &GitGraphDiagramLayout,
        _has_title: bool,
        work_meter: &OperationWorkMeter,
    ) -> Result<Self, OperationWorkError> {
        let mut plan = Self::baseline(layout);

        let theme_2 = match theme {
            Some(matched_theme) => matched_theme,
            ::core::option::Option::None => return Ok(plan),
        };

        plan.evidence = FamilyThemeOutcomes::default();
        let absent = TerminalVariantDomain::uniform(0, ThemeVariant::Default);
        reconcile_unsupported_terminal_domains(
            theme_2,
            &mut plan.evidence,
            &[
                UnsupportedTerminalDomain::direct(ThemeTarget::Marker, absent),
                UnsupportedTerminalDomain::direct(ThemeTarget::Cluster, absent),
                UnsupportedTerminalDomain::direct(ThemeTarget::ClusterLabel, absent),
                UnsupportedTerminalDomain::fallbacks_only(
                    ThemeTarget::Edge,
                    TerminalVariantDomain::uniform(
                        if layout.show_branches {
                            layout.branches.len()
                        } else {
                            0
                        },
                        ThemeVariant::Default,
                    ),
                ),
            ],
            work_meter,
        )?;

        if theme_2
            .ordinal_palette_disposition(ThemeTarget::Node)
            .is_some()
        {
            plan.initialize_palette_occurrences(layout, work_meter)?;
            plan.mermaid_source_ownership =
                GitGraphPaletteSourceOwnership::from_config(effective_config);
            plan.resolve_node_palette(theme_2, work_meter)?;
        }

        let resolve = GitGraphBranchStrokePlan::resolve(
            theme_2,
            effective_config,
            if layout.show_branches {
                layout.branches.len()
            } else {
                0
            },
            work_meter,
            &mut plan.evidence,
        )?;
        plan.branch_stroke = resolve;
        Ok(plan)
    }

    fn resolve_node_palette(
        &mut self,
        theme: &ResolvedDiagramTheme,
        work_meter: &OperationWorkMeter,
    ) -> Result<(), OperationWorkError> {
        let disposition = {
            let optional_disposition = theme.ordinal_palette_disposition(ThemeTarget::Node);

            match optional_disposition {
                Some(matched_disposition) => matched_disposition,
                ::core::option::Option::None => return Ok(()),
            }
        };

        let key = FamilyThemeMechanismKey::OrdinalPalette {
            target: ThemeTarget::Node,
        };

        if !self.has_visible_surface() {
            self.evidence.mark_not_applicable(key);
            return Ok(());
        }

        match disposition {
            FamilyThemeDisposition::TypedAdapter => {
                for slot in 0..GITGRAPH_PALETTE_SLOT_COUNT {
                    if !self.visible_surfaces[slot].any() {
                        continue;
                    }

                    let style = theme.style_with_work_meter(
                        ThemeTarget::Node,
                        ThemeVariant::Default,
                        Some(slot.wrapping_add(1)),
                        work_meter,
                    )?;
                    self.fill_winner_by_slot[slot] = style.fill_resolution().winner().is_some();

                    if !self.slot_has_palette_terminal(slot) {
                        continue;
                    }

                    let Some(color) = theme.series_color(ThemeTarget::Node, slot.wrapping_add(1)) else {
                        self.evidence.mark_residual(
                            key,
                            FamilyThemeResidualReason::UnsupportedOrdinalPalette,
                        );
                        return Ok(());
                    };

                    self.fills_by_slot[slot] = Some(GitGraphNodePaletteFill {
                        css: color.as_css(),
                        capability: if color.is_transparent() {
                            ThemeCapability::TransparentPaint
                        } else {
                            ThemeCapability::SolidPaint
                        },
                    });
                }

                if self.fills_by_slot.iter().all(Option::is_none) {
                    self.evidence.mark_not_applicable(key);
                } else {
                    self.palette_key = Some(key);
                }
            }
            FamilyThemeDisposition::Unsupported => self
                .evidence
                .mark_residual(key, FamilyThemeResidualReason::UnsupportedOrdinalPalette),
        }

        Ok(())
    }

    fn initialize_palette_occurrences(
        &mut self,
        layout: &GitGraphDiagramLayout,
        work_meter: &OperationWorkMeter,
    ) -> Result<(), OperationWorkError> {

        let mut branch_slots = HashMap::new();

        for branch in &layout.branches {
            work_meter.charge(1)?;
            branch_slots.insert(branch.name.as_str(), palette_slot(branch.index));

            if layout.show_branches {
                let slot = palette_slot(branch.index);
                self.visible_surfaces[slot].insert(GitGraphPaletteSurface::BranchLabelBackground);
                self.expected_branch_label_slots.push(slot);
            }
        }

        for arrow in &layout.arrows {
            work_meter.charge(1)?;
            let slot = palette_slot(arrow.class_index);
            self.visible_surfaces[slot].insert(GitGraphPaletteSurface::Arrow);
            self.expected_arrow_slots.push(slot);
        }

        for (commit_index, commit) in layout.commits.iter().enumerate() {
            work_meter.charge(1)?;
            let slot = match branch_slots
                .get(commit.branch.as_str())
                .copied() {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => 0,
            };

            for (element_index, role) in GitGraphCommitKind::from_layout(commit)
                .palette_element_roles()
                .iter()
                .copied()
                .enumerate()
            {
                work_meter.charge(1)?;
                self.visible_surfaces[slot].insert(GitGraphPaletteSurface::Commit);
                self.expected_commit_elements.push(ExpectedCommitElement {
                    commit_index,
                    element_index,
                    slot,
                    role,
                });
            }
        }

        Ok(())
    }

    #[must_use]
    pub(crate) fn baseline(layout: &GitGraphDiagramLayout) -> Self {
        Self {
            fills_by_slot: std::array::from_fn(|_| None),
            fill_winner_by_slot: [false; GITGRAPH_PALETTE_SLOT_COUNT],
            text_paint: GitGraphTextPaintPlan::baseline(),
            branch_stroke: GitGraphBranchStrokePlan::baseline(if layout.show_branches {
                layout.branches.len()
            } else {
                0
            }),
            evidence: FamilyThemeOutcomes::default(),
            palette_key: None,
            visible_surfaces: [GitGraphPaletteSurfaceSet::default(); GITGRAPH_PALETTE_SLOT_COUNT],
            mermaid_source_ownership: GitGraphPaletteSourceOwnership::default(),
            expected_branch_label_slots: Vec::new(),
            expected_arrow_slots: Vec::new(),
            expected_commit_elements: Vec::new(),
            terminal_ownership: GitGraphPaletteSurfaceOwnership::default(),
            terminal_declarations: [[(false, false); 3]; GITGRAPH_PALETTE_SLOT_COUNT],
            terminal_receipt: OnceLock::new(),
        }
    }

    #[must_use]
    pub(crate) fn has_palette_assignment(&self) -> bool {
        self.fills_by_slot.iter().any(Option::is_some)
    }

    pub(crate) fn bind_terminal_palette(&mut self, binding: &super::GitGraphCssBinding) {
        let mut ownership = GitGraphPaletteSurfaceOwnership::default();

        if self.has_palette_assignment() {
            let sources = binding.sources;

            for slot in 0..GITGRAPH_PALETTE_SLOT_COUNT {
                if self.surface_is_visible(GitGraphPaletteSurface::Arrow, slot)
                    && self.mermaid_source_is_owned(sources.branch_slot(slot))
                {
                    ownership.mark_stroke_owned(GitGraphPaletteSurface::Arrow, slot);
                }

                if self.surface_is_visible(GitGraphPaletteSurface::BranchLabelBackground, slot)
                    && sources
                        .branch_label_background(slot)
                        .is_some_and(|source| self.mermaid_source_is_owned(source))
                {
                    ownership.mark_fill_owned(GitGraphPaletteSurface::BranchLabelBackground, slot);
                }
            }

            for (slot, role) in self.commit_palette_elements() {
                let source = match role {
                    GitGraphCommitPaletteRole::BranchSlot => sources.branch_slot(slot),
                    GitGraphCommitPaletteRole::State => sources.state(),
                };

                if self.mermaid_source_is_owned(source) {
                    ownership.mark_fill_owned(GitGraphPaletteSurface::Commit, slot);
                    ownership.mark_stroke_owned(GitGraphPaletteSurface::Commit, slot);
                }
            }
        }

        self.terminal_declarations = std::array::from_fn(|slot| {
            GitGraphPaletteSurface::ALL.map(|surface| {
                (
                    self.terminal_fill_css(surface, slot, ownership).is_some(),
                    self.terminal_stroke_css(surface, slot, ownership).is_some(),
                )
            })
        });
        self.terminal_ownership = ownership;
    }

    #[must_use]
    pub(crate) const fn terminal_ownership(&self) -> GitGraphPaletteSurfaceOwnership {
        self.terminal_ownership
    }

    #[must_use]
    pub(crate) fn prepared_fill_css(
        &self,
        surface: GitGraphPaletteSurface,
        slot: usize,
    ) -> Option<&str> {
        self.prepared_paint_css(surface, slot, false)
    }

    #[must_use]
    pub(crate) fn prepared_stroke_css(
        &self,
        surface: GitGraphPaletteSurface,
        slot: usize,
    ) -> Option<&str> {
        self.prepared_paint_css(surface, slot, true)
    }

    #[must_use]
    fn prepared_paint_css(
        &self,
        surface: GitGraphPaletteSurface,
        slot: usize,
        stroke: bool,
    ) -> Option<&str> {
        let index = match surface {
            GitGraphPaletteSurface::Commit => 0,
            GitGraphPaletteSurface::Arrow => 1,
            GitGraphPaletteSurface::BranchLabelBackground => 2,
        };
        let terminal_declaration = self.terminal_declarations.get(slot)?;
        let &(fill_active, stroke_active) = terminal_declaration.get(index)?;
        (if stroke { stroke_active } else { fill_active })
            .then(|| {
                self.fills_by_slot[slot]
                    .as_ref()
                    .map(|fill| fill.css.as_str())
            })
            .flatten()
    }

    #[must_use]
    fn has_visible_surface(&self) -> bool {
        self.visible_surfaces
            .iter()
            .copied()
            .any(GitGraphPaletteSurfaceSet::any)
    }

    #[must_use]
    pub(crate) fn surface_is_visible(&self, surface: GitGraphPaletteSurface, slot: usize) -> bool {
        self.visible_surfaces
            .get(slot)
            .is_some_and(|visible| visible.contains(surface))
    }

    #[must_use]
    pub(crate) fn terminal_fill_css(
        &self,
        surface: GitGraphPaletteSurface,
        slot: usize,
        ownership: GitGraphPaletteSurfaceOwnership,
    ) -> Option<&str> {
        if !self.surface_is_visible(surface, slot)
            || ownership.owns_fill(surface, slot)
            || surface == GitGraphPaletteSurface::Arrow
            || match self.fill_winner_by_slot.get(slot).copied() {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => false,
            }
        {
            return None;
        }

        self.fills_by_slot
            .get(slot)
            .and_then(Option::as_ref)
            .map(|fill| fill.css.as_str())
    }

    #[must_use]
    pub(crate) fn terminal_stroke_css(
        &self,
        surface: GitGraphPaletteSurface,
        slot: usize,
        ownership: GitGraphPaletteSurfaceOwnership,
    ) -> Option<&str> {
        if !self.surface_is_visible(surface, slot)
            || ownership.owns_stroke(surface, slot)
            || surface == GitGraphPaletteSurface::BranchLabelBackground
        {
            return None;
        }

        self.fills_by_slot
            .get(slot)
            .and_then(Option::as_ref)
            .map(|fill| fill.css.as_str())
    }

    pub(crate) fn resolve_text_paint(
        &mut self,
        theme: Option<&ResolvedDiagramTheme>,
        config: &PresentationConfig,
        title: Option<&str>,
        work: &OperationWorkMeter,
    ) -> crate::Result<()> {
        self.text_paint = { let checked_value = GitGraphTextPaintPlan::resolve(theme, config, title, work)?; checked_value };
        Ok(())
    }

    #[must_use]
    pub(crate) fn text_paint(&self) -> &GitGraphTextPaintPlan {
        &self.text_paint
    }

    #[must_use]
    pub(crate) fn terminal_branch_stroke_css(&self) -> Option<&str> {
        self.branch_stroke.terminal_css()
    }

    #[must_use]
    pub(crate) fn branch_stylesheet_stroke(&self) -> Option<&str> {
        self.branch_stroke.stylesheet_css()
    }

    #[must_use]
    pub(crate) fn mermaid_source_is_owned(&self, source: GitGraphPaletteSource) -> bool {
        self.mermaid_source_ownership.owns(source)
    }

    #[must_use]
    pub(crate) fn commit_palette_elements(
        &self,
    ) -> impl Iterator<Item = (usize, GitGraphCommitPaletteRole)> + '_ {
        self.expected_commit_elements
            .iter()
            .map(|element| (element.slot, element.role))
    }

    #[must_use]
    pub(crate) fn begin_terminal_receipt(
        &self,
        ownership: GitGraphPaletteSurfaceOwnership,
    ) -> Option<GitGraphNodePaletteReceipt> {
        self.palette_key
            .as_ref()
            .map(|_| GitGraphNodePaletteReceipt::new(self, ownership))
    }

    #[must_use]
    pub(crate) fn record_terminal(&self, receipt: GitGraphNodePaletteReceipt) -> bool {
        self.palette_key.is_some()
            && receipt.proves(self)
            && self.terminal_receipt.set(receipt).is_ok()
    }

    #[must_use]
    pub(crate) fn begin_branch_stroke_receipt(&self) -> Option<GitGraphBranchStrokeReceipt> {
        self.branch_stroke.begin_terminal_receipt()
    }

    pub(crate) fn record_branch_line(
        &self,
        receipt: &mut Option<GitGraphBranchStrokeReceipt>,
        emitted_class: &str,
        emitted_style: Option<&str>,
    ) {
        match receipt.as_mut() {
            Some(receipt_2) => {
                receipt_2.record_branch_line(emitted_class, emitted_style);
            },
            ::core::option::Option::None => {},
        }
    }

    #[must_use]
    pub(crate) fn record_branch_stroke_terminal(
        &self,
        receipt: GitGraphBranchStrokeReceipt,
    ) -> bool {
        self.branch_stroke.record_terminal(receipt)
    }

    pub(crate) fn record_evidence(&self, evidence: &mut FamilyThemeEvidence) {
        evidence.merge_borrowed(&self.evidence);

        match self.palette_key.clone() {
            Some(key) => {
                match self.terminal_receipt.get() {
                    Some(receipt) if !receipt.applied_capabilities.is_empty() => {
                        evidence.mark_applied_with_capabilities(
                            key,
                            receipt.applied_capabilities.iter().copied(),
                        );
                    }
                    Some(_) => evidence.mark_not_applicable(key),
                    None => evidence
                        .mark_residual(key, FamilyThemeResidualReason::UnsupportedOrdinalPalette),
                }
            },
            ::core::option::Option::None => {},
        }

        self.branch_stroke.record_evidence(evidence);
    }

    #[must_use]
    fn capability_for_surface(
        &self,
        surface: GitGraphPaletteSurface,
        slot: usize,
        ownership: GitGraphPaletteSurfaceOwnership,
    ) -> Option<ThemeCapability> {
        if self.terminal_fill_css(surface, slot, ownership).is_none()
            && self.terminal_stroke_css(surface, slot, ownership).is_none()
        {
            return None;
        }

        self.fills_by_slot
            .get(slot)
            .and_then(Option::as_ref)
            .map(|fill| fill.capability)
    }

    #[must_use]
    fn slot_has_palette_terminal(&self, slot: usize) -> bool {
        let visible = {
            let optional_visible = self.visible_surfaces.get(slot).copied();

            match optional_visible {
                Some(matched_visible) => matched_visible,
                ::core::option::Option::None => return false,
            }
        };

        let fill_available = !(match self.fill_winner_by_slot.get(slot).copied() {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => false,
        })
            && (visible.contains(GitGraphPaletteSurface::Commit)
                || visible.contains(GitGraphPaletteSurface::BranchLabelBackground));
        let stroke_available = visible.contains(GitGraphPaletteSurface::Commit)
            || visible.contains(GitGraphPaletteSurface::Arrow);
        fill_available || stroke_available
    }
}

#[derive(Debug)]
pub(crate) struct GitGraphNodePaletteReceipt {
    ownership: GitGraphPaletteSurfaceOwnership,
    expected_rules: Vec<ExpectedStylesheetRule>,
    next_rule: usize,
    next_branch_label: usize,
    next_arrow: usize,
    next_commit_element: usize,
    values_match: bool,
    initialized: bool,
    applied_capabilities: BTreeSet<ThemeCapability>,
}

impl GitGraphNodePaletteReceipt {
    #[must_use]
    fn new(plan: &GitGraphNodePalettePlan, ownership: GitGraphPaletteSurfaceOwnership) -> Self {
        let expected_rules = (0..GITGRAPH_PALETTE_SLOT_COUNT)
            .flat_map(|slot| {
                GitGraphPaletteSurface::ALL
                    .into_iter()
                    .filter_map(move |surface| {
                        (plan.terminal_fill_css(surface, slot, ownership).is_some()
                            || plan.terminal_stroke_css(surface, slot, ownership).is_some())
                        .then_some(ExpectedStylesheetRule { surface, slot })
                    })
            })
            .collect();
        Self {
            ownership,
            expected_rules,
            next_rule: 0,
            next_branch_label: 0,
            next_arrow: 0,
            next_commit_element: 0,
            values_match: false,
            initialized: false,
            applied_capabilities: BTreeSet::new(),
        }
    }

    fn initialize(&mut self) {
        if !self.initialized {
            self.initialized = true;
            self.values_match = true;
        }
    }

    pub(crate) fn record_stylesheet_rule(
        &mut self,
        plan: &GitGraphNodePalettePlan,
        surface: GitGraphPaletteSurface,
        slot: usize,
        emitted_fill: Option<&str>,
        emitted_stroke: Option<&str>,
    ) {
        self.initialize();
        self.values_match &= self.expected_rules.get(self.next_rule).copied()
            == Some(ExpectedStylesheetRule { surface, slot })
            && plan.terminal_fill_css(surface, slot, self.ownership) == emitted_fill
            && plan.terminal_stroke_css(surface, slot, self.ownership) == emitted_stroke;

        match (1, &mut self.next_rule) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    pub(crate) fn record_branch_label(&mut self, plan: &GitGraphNodePalettePlan, slot: usize) {
        self.initialize();
        self.values_match &= plan
            .expected_branch_label_slots
            .get(self.next_branch_label)
            .copied()
            == Some(slot);
        self.record_capability(plan, GitGraphPaletteSurface::BranchLabelBackground, slot);

        match (1, &mut self.next_branch_label) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    pub(crate) fn record_arrow(&mut self, plan: &GitGraphNodePalettePlan, slot: usize) {
        self.initialize();
        self.values_match &= plan.expected_arrow_slots.get(self.next_arrow).copied() == Some(slot);
        self.record_capability(plan, GitGraphPaletteSurface::Arrow, slot);

        match (1, &mut self.next_arrow) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    pub(crate) fn record_commit_element(
        &mut self,
        plan: &GitGraphNodePalettePlan,
        commit_index: usize,
        element_index: usize,
        slot: usize,
        role: GitGraphCommitPaletteRole,
    ) {
        self.initialize();
        self.values_match &= plan
            .expected_commit_elements
            .get(self.next_commit_element)
            .copied()
            == Some(ExpectedCommitElement {
                commit_index,
                element_index,
                slot,
                role,
            });
        self.record_capability(plan, GitGraphPaletteSurface::Commit, slot);

        match (1, &mut self.next_commit_element) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    fn record_capability(
        &mut self,
        plan: &GitGraphNodePalettePlan,
        surface: GitGraphPaletteSurface,
        slot: usize,
    ) {
        {
            match plan.capability_for_surface(surface, slot, self.ownership) {
                Some(capability) => {
                    self.applied_capabilities.insert(capability);
                },
                ::core::option::Option::None => {},
            };
        }
    }

    #[must_use]
    fn proves(&self, plan: &GitGraphNodePalettePlan) -> bool {
        self.initialized
            && self.values_match
            && self.next_rule == self.expected_rules.len()
            && self.next_branch_label == plan.expected_branch_label_slots.len()
            && self.next_arrow == plan.expected_arrow_slots.len()
            && self.next_commit_element == plan.expected_commit_elements.len()
    }
}

#[must_use]
pub(crate) fn palette_slot(index: i64) -> usize {
    index.rem_euclid(GITGRAPH_PALETTE_SLOT_COUNT as i64) as usize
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

    use super::*;
    use crate::DiagramFamilyId;
    use crate::diagram_theme::{
        CanvasPaint, DiagramThemeCompiler, DiagramThemeSpec, ThemeRule, ThemeRuleSet,
        ThemeStylePatch,
    };
    use crate::resources::RenderResourcePolicy;

    fn empty_layout() -> GitGraphDiagramLayout {
        GitGraphDiagramLayout {
            bounds: None,
            direction: "LR".to_string(),
            rotate_commit_label: false,
            show_branches: false,
            show_commit_label: false,
            parallel_commits: false,
            diagram_padding: 0.0,
            max_pos: 0.0,
            branches: Vec::new(),
            commits: Vec::new(),
            arrows: Vec::new(),
        }
    }

    fn occurrence_layout() -> GitGraphDiagramLayout {
        serde_json::from_value(serde_json::json!({
            "bounds": null, "direction": "LR", "rotate_commit_label": false,
            "show_branches": true, "show_commit_label": true, "parallel_commits": false,
            "diagram_padding": 0.0, "max_pos": 0.0,
            "branches": [{"name": "main", "index": 0, "pos": 0.0, "bbox_width": 10.0, "bbox_height": 10.0}],
            "arrows": [{"from": "A", "to": "B", "class_index": 0, "d": "M0,0L10,0"}],
            "commits": [{"id": "A", "message": "", "seq": 0, "commit_type": 0,
                "custom_id": true, "tags": ["v1"], "parents": [], "branch": "main",
                "pos": 0.0, "pos_with_offset": 0.0, "x": 0.0, "y": 0.0}]
        })).expect("nonempty palette domain")
    }

    #[test]
    fn unrelated_themes_do_not_allocate_palette_occurrence_state() {
        use crate::diagram_theme::{FontStack, ThemeTextStyle, TypographySpec};
        let layout = occurrence_layout();
        let typography =
            ThemeTextStyle::default().with_font_stack(FontStack::single("GitGraphFont").unwrap());
        let patches = [
            DiagramThemeSpec::default(),
            DiagramThemeSpec::default().with_typography(
                TypographySpec::default().with_family_style(DiagramFamilyId::GIT_GRAPH, typography),
            ),
            DiagramThemeSpec::default().with_styles(ThemeRuleSet::default().with_rule(
                ThemeRule::new(
                    ThemeTarget::Text,
                    ThemeStylePatch::default().with_fill(CanvasPaint::solid("#123456").unwrap()),
                ),
            )),
            DiagramThemeSpec::default().with_styles(ThemeRuleSet::default().with_rule(
                ThemeRule::new(
                    ThemeTarget::Edge,
                    ThemeStylePatch::default().with_stroke(CanvasPaint::solid("#123456").unwrap()),
                ),
            )),
            DiagramThemeSpec::default().with_styles(ThemeRuleSet::default().with_rule(
                ThemeRule::new(
                    ThemeTarget::Node,
                    ThemeStylePatch::default().with_fill(CanvasPaint::solid("#123456").unwrap()),
                ),
            )),
        ];
        let themes = patches
            .into_iter()
            .map(|spec| {
                DiagramThemeCompiler::new()
                    .compile(spec)
                    .unwrap()
                    .resolve(DiagramFamilyId::GIT_GRAPH)
            })
            .collect::<Vec<_>>();
        for theme in std::iter::once(None).chain(themes.iter().map(Some)) {
            let plan = GitGraphNodePalettePlan::resolve(
                theme,
                &PresentationConfig::default(),
                &layout,
                false,
                &work_meter(),
            )
            .unwrap();
            assert_eq!(plan.expected_branch_label_slots.capacity(), 0);
            assert_eq!(plan.expected_arrow_slots.capacity(), 0);
            assert_eq!(plan.expected_commit_elements.capacity(), 0);
            assert!(!plan.has_visible_surface());
            assert!(!plan.has_palette_assignment());
            assert!(
                plan.begin_terminal_receipt(GitGraphPaletteSurfaceOwnership::default())
                    .is_none()
            );
        }
    }

    #[test]
    fn palette_occurrence_preparation_is_metered_before_allocation() {
        use crate::diagram_theme::{OrdinalPalette, ThemeColorValue};
        use crate::resources::ResourceLimitId;
        let layout = occurrence_layout();
        let theme = DiagramThemeCompiler::new()
            .compile(DiagramThemeSpec::default().with_styles(
                ThemeRuleSet::default().with_ordinal_palette(
                    ThemeTarget::Node,
                    OrdinalPalette::new([ThemeColorValue::parse("#123456").unwrap()]).unwrap(),
                ),
            ))
            .unwrap()
            .resolve(DiagramFamilyId::GIT_GRAPH);
        let plan = GitGraphNodePalettePlan::resolve(
            Some(&theme),
            &PresentationConfig::default(),
            &layout,
            false,
            &work_meter(),
        )
        .unwrap();
        assert_eq!(plan.expected_branch_label_slots, [0]);
        assert_eq!(plan.expected_arrow_slots, [0]);
        assert_eq!(plan.expected_commit_elements.len(), 1);
        assert!(plan.has_palette_assignment());
        assert!(
            plan.begin_terminal_receipt(GitGraphPaletteSurfaceOwnership::default())
                .is_some()
        );

        let limited = OperationWorkMeter::new(
            RenderResourcePolicy::unbounded_for_trusted_input()
                .with_limit(ResourceLimitId::MaxLayoutWorkUnits, 1)
                .unwrap(),
        );
        let mut baseline = GitGraphNodePalettePlan::baseline(&layout);
        assert!(
            baseline
                .initialize_palette_occurrences(&layout, &limited)
                .is_err()
        );
        assert!(baseline.expected_arrow_slots.is_empty());
        assert_eq!(baseline.expected_arrow_slots.capacity(), 0);
        assert_eq!(baseline.expected_commit_elements.capacity(), 0);
    }

    fn unsupported_fill_theme(target: ThemeTarget) -> ResolvedDiagramTheme {
        let styles = ThemeRuleSet::default().with_rule(
            ThemeRule::new(
                target,
                ThemeStylePatch::default().with_fill(CanvasPaint::solid("#123456").unwrap()),
            )
            .for_family(DiagramFamilyId::GIT_GRAPH),
        );
        DiagramThemeCompiler::new()
            .compile(DiagramThemeSpec::new().with_styles(styles))
            .expect("compile GitGraph terminal fixture")
            .resolve(DiagramFamilyId::GIT_GRAPH)
    }

    fn work_meter() -> OperationWorkMeter {
        OperationWorkMeter::new(RenderResourcePolicy::unbounded_for_trusted_input())
    }

    fn receipt_plan() -> GitGraphNodePalettePlan {
        let solid = GitGraphNodePaletteFill {
            css: "#123456".to_string(),
            capability: ThemeCapability::SolidPaint,
        };
        let transparent = GitGraphNodePaletteFill {
            css: "transparent".to_string(),
            capability: ThemeCapability::TransparentPaint,
        };
        let mut visible_surfaces =
            [GitGraphPaletteSurfaceSet::default(); GITGRAPH_PALETTE_SLOT_COUNT];
        visible_surfaces[0].insert(GitGraphPaletteSurface::Commit);
        visible_surfaces[0].insert(GitGraphPaletteSurface::BranchLabelBackground);
        visible_surfaces[1].insert(GitGraphPaletteSurface::Commit);
        visible_surfaces[1].insert(GitGraphPaletteSurface::Arrow);
        visible_surfaces[1].insert(GitGraphPaletteSurface::BranchLabelBackground);
        GitGraphNodePalettePlan {
            fills_by_slot: std::array::from_fn(|slot| match slot {
                0 => Some(GitGraphNodePaletteFill {
                    css: solid.css.clone(),
                    capability: solid.capability,
                }),
                1 => Some(GitGraphNodePaletteFill {
                    css: transparent.css.clone(),
                    capability: transparent.capability,
                }),
                _ => None,
            }),
            fill_winner_by_slot: [false; GITGRAPH_PALETTE_SLOT_COUNT],
            branch_stroke: GitGraphBranchStrokePlan::baseline(0),
            text_paint: GitGraphTextPaintPlan::baseline(),
            evidence: FamilyThemeOutcomes::default(),
            palette_key: Some(FamilyThemeMechanismKey::OrdinalPalette {
                target: ThemeTarget::Node,
            }),
            visible_surfaces,
            mermaid_source_ownership: GitGraphPaletteSourceOwnership::default(),
            expected_branch_label_slots: vec![0, 1],
            expected_arrow_slots: vec![1],
            expected_commit_elements: vec![
                ExpectedCommitElement {
                    commit_index: 0,
                    element_index: 0,
                    slot: 0,
                    role: GitGraphCommitPaletteRole::BranchSlot,
                },
                ExpectedCommitElement {
                    commit_index: 1,
                    element_index: 0,
                    slot: 1,
                    role: GitGraphCommitPaletteRole::BranchSlot,
                },
            ],
            terminal_ownership: GitGraphPaletteSurfaceOwnership::default(),
            terminal_declarations: [[(false, false); 3]; GITGRAPH_PALETTE_SLOT_COUNT],
            terminal_receipt: OnceLock::new(),
        }
    }

    #[test]
    fn prepared_palette_shares_property_local_ownership_and_masks() {
        let config =
            crate::test_support::presentation_config(serde_json::json!({"theme": "default"}));
        let typography = GitGraphTypographyThemePlan::resolve(None, &config);
        let mut plan = receipt_plan();
        plan.fill_winner_by_slot[0] = true;
        plan.mermaid_source_ownership.git[1] = true;
        plan.bind_terminal_palette(typography.css_binding());

        assert_eq!(
            plan.prepared_fill_css(GitGraphPaletteSurface::Commit, 0),
            None
        );
        assert_eq!(
            plan.prepared_stroke_css(GitGraphPaletteSurface::Commit, 0),
            Some("#123456")
        );
        assert_eq!(
            plan.prepared_fill_css(GitGraphPaletteSurface::Arrow, 0),
            None
        );
        for surface in GitGraphPaletteSurface::ALL {
            assert_eq!(plan.prepared_fill_css(surface, 1), None);
            assert_eq!(plan.prepared_stroke_css(surface, 1), None);
        }

        let mut receipt = plan
            .begin_terminal_receipt(plan.terminal_ownership())
            .unwrap();
        receipt.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            0,
            None,
            Some("#ffffff"),
        );
        assert!(!receipt.values_match);
    }

    #[test]
    fn terminal_receipt_requires_every_rule_and_visible_occurrence_in_order() {
        let plan = receipt_plan();
        let mut receipt =
            GitGraphNodePaletteReceipt::new(&plan, GitGraphPaletteSurfaceOwnership::default());
        receipt.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            0,
            Some("#123456"),
            Some("#123456"),
        );
        receipt.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::BranchLabelBackground,
            0,
            Some("#123456"),
            None,
        );
        receipt.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            1,
            Some("transparent"),
            Some("transparent"),
        );
        receipt.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Arrow,
            1,
            None,
            Some("transparent"),
        );
        receipt.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::BranchLabelBackground,
            1,
            Some("transparent"),
            None,
        );
        receipt.record_branch_label(&plan, 0);
        receipt.record_branch_label(&plan, 1);
        receipt.record_arrow(&plan, 1);
        receipt.record_commit_element(&plan, 0, 0, 0, GitGraphCommitPaletteRole::BranchSlot);
        receipt.record_commit_element(&plan, 1, 0, 1, GitGraphCommitPaletteRole::BranchSlot);

        assert!(receipt.proves(&plan));
        assert_eq!(
            receipt.applied_capabilities,
            BTreeSet::from([
                ThemeCapability::SolidPaint,
                ThemeCapability::TransparentPaint,
            ])
        );
    }

    #[test]
    fn absent_gitgraph_marker_is_not_applicable() {
        let theme = unsupported_fill_theme(ThemeTarget::Marker);
        let evidence = collect_evidence(&theme, |evidence| {
            GitGraphNodePalettePlan::resolve(
                Some(&theme),
                &PresentationConfig::default(),
                &empty_layout(),
                false,
                &work_meter(),
            )
            .expect("resolve absent GitGraph marker evidence")
            .record_evidence(evidence);
        });

        assert_eq!(
            evidence.not_applicable_mechanisms(),
            &[FamilyThemeMechanismKey::Rule {
                index: 0,
                target: ThemeTarget::Marker,
            }]
        );
        assert!(evidence.residuals().is_empty());
    }

    #[test]
    fn gitgraph_palette_leaves_title_to_its_terminal_text_plan() {
        let theme = unsupported_fill_theme(ThemeTarget::Title);
        let evidence = collect_evidence(&theme, |evidence| {
            GitGraphNodePalettePlan::resolve(
                Some(&theme),
                &PresentationConfig::default(),
                &empty_layout(),
                true,
                &work_meter(),
            )
            .expect("resolve visible GitGraph title evidence")
            .record_evidence(evidence);
        });

        assert!(evidence.residuals().is_empty());
        assert!(evidence.applied().is_empty());
        assert!(evidence.not_applicable_mechanisms().is_empty());
    }

    #[test]
    fn terminal_receipt_rejects_missing_duplicate_and_mismatched_checkpoints() {
        let plan = receipt_plan();

        let mut missing =
            GitGraphNodePaletteReceipt::new(&plan, GitGraphPaletteSurfaceOwnership::default());
        missing.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            0,
            Some("#123456"),
            Some("#123456"),
        );
        assert!(!missing.proves(&plan));

        let mut duplicate =
            GitGraphNodePaletteReceipt::new(&plan, GitGraphPaletteSurfaceOwnership::default());
        duplicate.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            0,
            Some("#123456"),
            Some("#123456"),
        );
        duplicate.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            0,
            Some("#123456"),
            Some("#123456"),
        );
        assert!(!duplicate.proves(&plan));

        let mut mismatch =
            GitGraphNodePaletteReceipt::new(&plan, GitGraphPaletteSurfaceOwnership::default());
        mismatch.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            0,
            Some("#abcdef"),
            Some("#123456"),
        );
        mismatch.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::BranchLabelBackground,
            0,
            Some("#123456"),
            None,
        );
        mismatch.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            1,
            Some("transparent"),
            Some("transparent"),
        );
        mismatch.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Arrow,
            1,
            None,
            Some("transparent"),
        );
        mismatch.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::BranchLabelBackground,
            1,
            Some("transparent"),
            None,
        );
        mismatch.record_branch_label(&plan, 0);
        mismatch.record_branch_label(&plan, 1);
        mismatch.record_arrow(&plan, 1);
        mismatch.record_commit_element(&plan, 0, 0, 0, GitGraphCommitPaletteRole::BranchSlot);
        mismatch.record_commit_element(&plan, 1, 0, 1, GitGraphCommitPaletteRole::BranchSlot);
        assert!(!mismatch.proves(&plan));
    }

    #[test]
    fn terminal_receipt_rejects_wrong_fill_or_stroke_for_a_partially_owned_surface() {
        let mut plan = receipt_plan();
        plan.fills_by_slot[1] = None;
        plan.visible_surfaces[1] = GitGraphPaletteSurfaceSet::default();
        plan.visible_surfaces[0].insert(GitGraphPaletteSurface::Arrow);
        plan.expected_branch_label_slots = vec![0];
        plan.expected_arrow_slots = vec![0];
        plan.expected_commit_elements.truncate(1);

        let mut ownership = GitGraphPaletteSurfaceOwnership::default();
        ownership.mark_stroke_owned(GitGraphPaletteSurface::Commit, 0);
        ownership.mark_stroke_owned(GitGraphPaletteSurface::Arrow, 0);

        let record_occurrences = |receipt: &mut GitGraphNodePaletteReceipt| {
            receipt.record_branch_label(&plan, 0);
            receipt.record_arrow(&plan, 0);
            receipt.record_commit_element(&plan, 0, 0, 0, GitGraphCommitPaletteRole::BranchSlot);
        };

        let mut correct = GitGraphNodePaletteReceipt::new(&plan, ownership);
        correct.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            0,
            Some("#123456"),
            None,
        );
        correct.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::BranchLabelBackground,
            0,
            Some("#123456"),
            None,
        );
        record_occurrences(&mut correct);
        assert!(correct.proves(&plan));

        let mut wrong_fill = GitGraphNodePaletteReceipt::new(&plan, ownership);
        wrong_fill.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            0,
            Some("#abcdef"),
            None,
        );
        wrong_fill.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::BranchLabelBackground,
            0,
            Some("#123456"),
            None,
        );
        record_occurrences(&mut wrong_fill);
        assert!(!wrong_fill.proves(&plan));

        let mut wrong_stroke = GitGraphNodePaletteReceipt::new(&plan, ownership);
        wrong_stroke.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::Commit,
            0,
            Some("#123456"),
            Some("#123456"),
        );
        wrong_stroke.record_stylesheet_rule(
            &plan,
            GitGraphPaletteSurface::BranchLabelBackground,
            0,
            Some("#123456"),
            None,
        );
        record_occurrences(&mut wrong_stroke);
        assert!(!wrong_stroke.proves(&plan));
    }

    #[test]
    fn palette_slots_follow_the_eight_slot_visible_ring() {
        assert_eq!(palette_slot(0), 0);
        assert_eq!(palette_slot(7), 7);
        assert_eq!(palette_slot(8), 0);
        assert_eq!(palette_slot(15), 7);
    }
}
