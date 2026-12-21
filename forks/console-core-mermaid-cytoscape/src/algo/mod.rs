pub mod cose_bilkent;
pub mod fcose;

pub use fcose::{FcoseRandomPolicy, FcoseRandomSource};

#[derive(Debug, Clone)]
pub enum Algorithm {
    CoseBilkent,
    Fcose(FcoseOptions),
}

#[derive(Debug, Clone)]
pub struct FcoseOptions {
    pub random_seed: u64,
    pub random_seed_offset: Option<usize>,
    pub rerun: bool,
    pub randomize: bool,
    pub node_separation: Option<f64>,
    pub num_iter: Option<usize>,
    pub default_edge_length: Option<f64>,
    pub alignment_constraint: Option<AlignmentConstraint>,
    pub relative_placement_constraint: Vec<RelativePlacementConstraint>,
    pub compound_padding: Option<f64>,
    pub relocate_center: Option<(f64, f64)>,
}

impl Default for FcoseOptions {
    fn default() -> Self {
        Self {
            random_seed: 0,
            random_seed_offset: None,
            rerun: false,
            randomize: true,
            node_separation: None,
            num_iter: None,
            default_edge_length: None,
            alignment_constraint: None,
            relative_placement_constraint: Vec::new(),
            compound_padding: None,
            relocate_center: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AlignmentConstraint {
    pub horizontal: Vec<Vec<String>>,
    pub vertical: Vec<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct RelativePlacementConstraint {
    pub left: Option<String>,
    pub right: Option<String>,
    pub top: Option<String>,
    pub bottom: Option<String>,
    pub gap: f64,
}
