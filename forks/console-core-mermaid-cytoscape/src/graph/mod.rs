use console_core_arithmetic::WithinLimitsMultiply;
use crate::error::{Error, Result};
use console_core_perfect_hash::collections::FixedSet;

#[derive(Debug, Clone)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub compounds: Vec<Compound>,
}

impl Graph {
    pub fn validate(&self) -> Result<()> {
        let mut node_exists: FixedSet<&str> = FixedSet::default();
        node_exists.reserve(self.nodes.len().within_limits_multiply(2));

        for n in &self.nodes {
            node_exists.insert(n.id.as_str());
        }

        let mut compound_exists: FixedSet<&str> = FixedSet::default();
        compound_exists.reserve(self.compounds.len().within_limits_multiply(2));

        for c in &self.compounds {
            compound_exists.insert(c.id.as_str());
        }

        for n in &self.nodes {
            if let Some(p) = n.parent.as_deref()
                && !compound_exists.contains(p)
            {
                return Err(Error::MissingEndpoint {
                    edge_id: format!("node-parent:{}/{}", n.id, p),
                });
            }
        }

        for c in &self.compounds {
            if let Some(p) = c.parent.as_deref()
                && !compound_exists.contains(p)
            {
                return Err(Error::MissingEndpoint {
                    edge_id: format!("compound-parent:{}/{}", c.id, p),
                });
            }
        }

        for e in &self.edges {
            match {
                ::core::primitive::bool::then_some(!node_exists.contains(e.source.as_str()) || !node_exists.contains(e.target.as_str()), ())
            } {
                ::core::option::Option::Some(()) => {
                    return Err(Error::MissingEndpoint {
                        edge_id: e.id.clone(),
                    });
                },
                ::core::option::Option::None => {},
            }
        }

        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub id: String,
    pub parent: Option<String>,
    pub width: f64,
    pub height: f64,
    pub x: f64,
    pub y: f64,
    pub bounds_extras: BoundsExtras,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BoundsExtras {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

#[derive(Debug, Clone)]
pub struct Compound {
    pub id: String,
    pub parent: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Edge {
    pub id: String,
    pub source: String,
    pub target: String,
    pub label_width: Option<f64>,
    pub label_height: Option<f64>,
    pub source_anchor: Option<Anchor>,
    pub target_anchor: Option<Anchor>,
    pub ideal_length: f64,
    pub elasticity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Left,
    Right,
    Top,
    Bottom,
}

pub type Point = console_core_geometry::Point<f64>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone)]
pub struct LayoutResult {
    pub positions: std::collections::BTreeMap<String, Point>,
}
