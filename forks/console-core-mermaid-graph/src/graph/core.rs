//! Core graph container implementation.

use console_core_iteration::reject::*;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_perfect_hash::collections::FixedBuildHasher;
use std::{cell::RefCell, collections::BTreeMap, error::Error, fmt};

use super::adj_cache::{DirectedEdgeAdjCache, DirectedNodeAdjacency, UndirectedAdjCache};
use super::edge_key::{EdgeKey, EdgeKeyView};
use super::entries::{EdgeEntry, NodeEntry};
use super::options::GraphOptions;

type HashMap<K, V> = hashbrown::HashMap<K, V, FixedBuildHasher>;
type HashSet<T> = hashbrown::HashSet<T, FixedBuildHasher>;
type DefaultNodeLabel<N> = Box<dyn Fn(&str) -> N + Send + Sync>;
type DefaultEdgeLabel<E> = Box<dyn Fn(&str, &str, Option<&str>) -> E + Send + Sync>;

#[must_use]
fn javascript_array_index(value: &str) -> Option<u32> {
    let bytes = value.as_bytes();

    match {
        ::core::primitive::bool::then_some(bytes.is_empty() || (match <[_]>::first_chunk::<2>(&*bytes) { ::core::option::Option::Some(&[checked_element_0, _]) => checked_element_0 == b'0', ::core::option::Option::None => false }), ())
    } {
        ::core::option::Option::Some(()) => {
            return None;
        },
        ::core::option::Option::None => {},
    }

    let mut parsed = 0u32;

    for &byte in bytes {
        match {
            ::core::primitive::bool::then_some(!byte.is_ascii_digit(), ())
        } {
            ::core::option::Option::Some(()) => {
                return None;
            },
            ::core::option::Option::None => {},
        }

        let checked_value = parsed
            .checked_mul(10)?;
        let checked_value_2 = checked_value
            .checked_add(u32::from(::core::primitive::u8::wrapping_sub(byte, b'0')))?;
        parsed = checked_value_2;
    }

    (parsed != u32::MAX).then_some(parsed)
}

#[must_use]
pub fn is_javascript_array_index(value: &str) -> bool {
    javascript_array_index(value).is_some()
}

const ORDINARY_KEY_TOMBSTONE: usize = usize::MAX;
const ORDINARY_KEY_COMPACT_MIN_SLOTS: usize = 16;

#[derive(Default)]
struct ObjectKeyOrder {



    #[allow(clippy::box_collection)]
    numeric: Option<Box<BTreeMap<u32, usize>>>,
    ordinary: Vec<usize>,
    ordinary_len: usize,
}

impl ObjectKeyOrder {
    #[must_use]
    fn len(&self) -> usize {
        (::core::num::Wrapping(self.numeric.as_deref().map_or(0, BTreeMap::len)) + ::core::num::Wrapping(self.ordinary_len)).0
    }

    #[must_use]
    fn numeric_len(&self) -> usize {
        self.numeric.as_deref().map_or(0, BTreeMap::len)
    }

    #[must_use]
    fn iteration_slot_count(&self) -> usize {
        self.numeric_len().wrapping_add(self.ordinary.len())
    }

    fn reserve_ordinary(&mut self, additional: usize) {
        self.ordinary.reserve(additional);
    }

    #[must_use]
    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.numeric
            .as_deref()
            .into_iter()
            .flat_map(|numeric| numeric.values().copied())
            .chain(
                self.ordinary
                    .iter()
                    .copied()
                    .reject(|&child_ix| child_ix == ORDINARY_KEY_TOMBSTONE),
            )
    }

    fn insert(
        &mut self,
        child_ix: usize,
        array_index: Option<u32>,
        ordinary_positions: &mut [usize],
    ) {
        match array_index {
            Some(array_index_2) => {
                let previous = self
                    .numeric
                    .get_or_insert_with(|| Box::new(BTreeMap::new()))
                    .insert(array_index_2, child_ix);
                debug_assert!(previous.is_none(), "node IDs are unique graph keys");
                return;
            },
            ::core::option::Option::None => {},
        }

        let position = self.ordinary.len();
        self.ordinary.push(child_ix);

        match (1, &mut self.ordinary_len) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        ordinary_positions[child_ix] = position;
    }

    fn remove(
        &mut self,
        child_ix: usize,
        array_index: Option<u32>,
        ordinary_positions: &mut [usize],
    ) -> bool {
        match array_index {
            Some(array_index_2) => {
                let numeric = {
                    let optional_numeric = self.numeric.as_deref_mut();

                    match optional_numeric {
                        Some(matched_numeric) => matched_numeric,
                        ::core::option::Option::None => return false,
                    }
                };

                let removed = numeric.remove(&array_index_2).is_some();

                match {
                    ::core::primitive::bool::then_some(numeric.is_empty(), ())
                } {
                    ::core::option::Option::Some(()) => {
                        self.numeric = None;
                    },
                    ::core::option::Option::None => {},
                }

                return removed;
            },
            ::core::option::Option::None => {},
        }

        let position = {
            let optional_position = ordinary_positions.get_mut(child_ix);

            match optional_position {
                Some(matched_position) => matched_position,
                ::core::option::Option::None => return false,
            }
        };

        match {
            ::core::primitive::bool::then_some(*position == ORDINARY_KEY_TOMBSTONE
            || self.ordinary.get(*position).copied() != Some(child_ix), ())
        } {
            ::core::option::Option::Some(()) => {
                return false;
            },
            ::core::option::Option::None => {},
        }

        self.ordinary[*position] = ORDINARY_KEY_TOMBSTONE;

        *position = ORDINARY_KEY_TOMBSTONE;
        match (1, &mut self.ordinary_len) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_sub(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        self.compact_ordinary_if_sparse(ordinary_positions);
        true
    }

    fn take_ordered(&mut self, ordinary_positions: &mut [usize]) -> Vec<usize> {
        let mut ordered = Vec::with_capacity(self.len());

        match self.numeric.take() {
            Some(numeric) => {
                ordered.extend(numeric.into_values());
            },
            ::core::option::Option::None => {},
        }

        for child_ix in self.ordinary.drain(..) {
            match {
                ::core::primitive::bool::then_some(child_ix == ORDINARY_KEY_TOMBSTONE, ())
            } {
                ::core::option::Option::Some(()) => {
                    continue;
                },
                ::core::option::Option::None => {},
            }

            ordinary_positions[child_ix] = ORDINARY_KEY_TOMBSTONE;
            ordered.push(child_ix);
        }

        self.ordinary_len = 0;
        ordered
    }

    fn compact_ordinary_if_sparse(&mut self, ordinary_positions: &mut [usize]) {
        match {
            ::core::primitive::bool::then_some(self.ordinary.len() < ORDINARY_KEY_COMPACT_MIN_SLOTS
            || self.ordinary.len() <= self.ordinary_len.within_limits_multiply(2), ())
        } {
            ::core::option::Option::Some(()) => {
                return;
            },
            ::core::option::Option::None => {},
        }

        match self.ordinary_len {
            0 => {
                self.ordinary.clear();
                return;
            },
            _ => {},
        }

        let mut write = 0usize;

        for read in 0..self.ordinary.len() {
            let child_ix = self.ordinary[read];

            match {
                ::core::primitive::bool::then_some(child_ix == ORDINARY_KEY_TOMBSTONE, ())
            } {
                ::core::option::Option::Some(()) => {
                    continue;
                },
                ::core::option::Option::None => {},
            }

            self.ordinary[write] = child_ix;
            ordinary_positions[child_ix] = write;
            write = write.wrapping_add(1);
        }

        self.ordinary.truncate(write);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphError {
    NamedEdgeInNonMultigraph,
    ParentCycle { child_ix: usize, parent_ix: usize },
    ParentBatchRequiresUnparentedChild { child_ix: usize },
    ParentBatchRequiresIndependentLeaf { child_ix: usize },
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NamedEdgeInNonMultigraph => {
                f.write_str("Cannot set a named edge when is_multigraph = false")
            }
            Self::ParentCycle {
                child_ix,
                parent_ix,
            } => write!(
                f,
                "Setting node index {parent_ix} as parent of node index {child_ix} would create a cycle"
            ),
            Self::ParentBatchRequiresUnparentedChild { child_ix } => write!(
                f,
                "Batch parent assignment requires node index {child_ix} to be unparented and assigned only once"
            ),
            Self::ParentBatchRequiresIndependentLeaf { child_ix } => write!(
                f,
                "Leaf parent assignment requires node index {child_ix} to be an unparented leaf, assigned only once, and never used as another batch parent"
            ),
        }
    }
}

impl Error for GraphError {}

pub struct Graph<N, E, G>
where
    N: Default + 'static,
    E: Default + 'static,
    G: Default,
{
    options: GraphOptions,

    graph_label: G,
    default_node_label: DefaultNodeLabel<N>,
    default_edge_label: DefaultEdgeLabel<E>,

    nodes: Vec<Option<NodeEntry<N>>>,
    node_len: usize,
    node_index: HashMap<String, usize>,
    node_order: ObjectKeyOrder,
    node_ordinary_positions: Vec<usize>,

    edges: Vec<Option<EdgeEntry<E>>>,
    edge_len: usize,
    edge_index: HashMap<EdgeKey, usize>,






    parent_ix: Vec<Option<usize>>,
    children_ix: Vec<ObjectKeyOrder>,
    root_children: ObjectKeyOrder,
    child_ordinary_positions: Vec<usize>,







    directed_adj_gen: u64,
    directed_edge_adj_cache: RefCell<Option<DirectedEdgeAdjCache>>,
    endpoint_key_adj: DirectedNodeAdjacency,



    undirected_adj_gen: u64,
    undirected_adj_cache: RefCell<Option<UndirectedAdjCache>>,
}

impl<N, E, G> Graph<N, E, G>
where
    N: Default + 'static,
    E: Default + 'static,
    G: Default,
{
    fn insert_node_entry(&mut self, id: String, label: N) -> usize {
        self.invalidate_adj();
        let idx = self.nodes.len();
        let array_index = javascript_array_index(&id);
        self.nodes.push(Some(NodeEntry {
            id: id.clone(),
            label,
        }));

        match (1, &mut self.node_len) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        self.node_index.insert(id, idx);
        self.node_ordinary_positions.push(ORDINARY_KEY_TOMBSTONE);
        self.node_order
            .insert(idx, array_index, &mut self.node_ordinary_positions);
        self.parent_ix.push(None);
        self.children_ix.push(ObjectKeyOrder::default());
        self.child_ordinary_positions.push(ORDINARY_KEY_TOMBSTONE);

        match {
            ::core::primitive::bool::then_some(self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                self.insert_child_in_object_key_order(None, idx);
            },
            ::core::option::Option::None => {},
        }

        self.endpoint_key_adj.add_node();
        idx
    }

    fn remove_node_from_object_key_order(&mut self, node_ix: usize) {
        let array_index = self
            .nodes
            .get(node_ix)
            .and_then(Option::as_ref)
            .and_then(|node| javascript_array_index(&node.id));
        self.node_order
            .remove(node_ix, array_index, &mut self.node_ordinary_positions);
    }

    #[must_use]
    fn child_array_index(&self, child_ix: usize) -> Option<u32> {
        self.node_id_by_ix(child_ix)
            .and_then(javascript_array_index)
    }

    fn insert_child_in_object_key_order(&mut self, parent_ix: Option<usize>, child_ix: usize) {
        let array_index = self.child_array_index(child_ix);
        let positions = &mut self.child_ordinary_positions;

        match parent_ix {
            Some(parent_ix_2) => {
                self.children_ix[parent_ix_2].insert(child_ix, array_index, positions);
            }
            None => self.root_children.insert(child_ix, array_index, positions),
        }
    }

    fn remove_child_from_object(&mut self, parent_ix: Option<usize>, child_ix: usize) {
        let array_index = self.child_array_index(child_ix);
        let positions = &mut self.child_ordinary_positions;

        match parent_ix {
            Some(parent_ix_2) => {
                self.children_ix[parent_ix_2].remove(child_ix, array_index, positions);
            }
            None => {
                self.root_children.remove(child_ix, array_index, positions);
            }
        }
    }

    fn take_children_in_object_key_order(&mut self, parent_ix: usize) -> Vec<usize> {
        self.children_ix[parent_ix].take_ordered(&mut self.child_ordinary_positions)
    }

    fn trim_trailing_node_tombstones(&mut self) {
        while matches!(self.nodes.last(), Some(None)) {
            self.nodes.pop();
            self.node_ordinary_positions.pop();
            self.parent_ix.pop();
            self.children_ix.pop();
            self.child_ordinary_positions.pop();
            self.endpoint_key_adj.truncate_nodes(self.nodes.len());
        }
    }

    fn trim_trailing_edge_tombstones(&mut self) {
        while matches!(self.edges.last(), Some(None)) {
            self.edges.pop();
        }
    }

    pub fn compact_if_sparse(&mut self, max_capacity_factor: f64) -> bool {




        let nodes_sparse = match self.node_len {
            0 => {
                !self.nodes.is_empty()
            },
            _ => {
                max_capacity_factor > 1.0
                    && (self.nodes.len() as f64) > (self.node_len as f64) * max_capacity_factor
            },
        };
        let edges_sparse = match self.edge_len {
            0 => {
                !self.edges.is_empty()
            },
            _ => {
                max_capacity_factor > 1.0
                    && (self.edges.len() as f64) > (self.edge_len as f64) * max_capacity_factor
            },
        };

        match {
            ::core::primitive::bool::then_some(!(nodes_sparse || edges_sparse), ())
        } {
            ::core::option::Option::Some(()) => {
                return false;
            },
            ::core::option::Option::None => {},
        }

        self.compact();
        true
    }

    fn compact(&mut self) {
        self.invalidate_adj();

        match self.node_len {
            0 => {
                self.nodes.clear();
                self.node_index.clear();
                self.node_order = ObjectKeyOrder::default();
                self.node_ordinary_positions.clear();
                self.node_len = 0;

                self.edges.clear();
                self.edge_index.clear();
                self.edge_len = 0;

                self.parent_ix.clear();
                self.children_ix.clear();
                self.root_children = ObjectKeyOrder::default();
                self.child_ordinary_positions.clear();
                self.endpoint_key_adj.clear();
                return;
            },
            _ => {},
        }

        let old_nodes = std::mem::take(&mut self.nodes);
        let mut old_children_ix = std::mem::take(&mut self.children_ix);
        let mut old_root_children = std::mem::take(&mut self.root_children);
        let mut old_child_ordinary_positions = std::mem::take(&mut self.child_ordinary_positions);
        let old_root_order = old_root_children.take_ordered(&mut old_child_ordinary_positions);
        let old_child_orders = old_children_ix
            .iter_mut()
            .map(|children| children.take_ordered(&mut old_child_ordinary_positions))
            .collect::<Vec<_>>();
        let mut node_remap: Vec<Option<usize>> = vec![None; old_nodes.len()];

        let mut new_nodes: Vec<Option<NodeEntry<N>>> = Vec::with_capacity(self.node_len);
        let mut new_node_index: HashMap<String, usize> = HashMap::default();
        let mut new_node_order = ObjectKeyOrder::default();
        new_node_order.reserve_ordinary(self.node_len);
        let mut new_node_ordinary_positions = Vec::with_capacity(self.node_len);

        for (old_ix, slot) in old_nodes.into_iter().enumerate() {
            let node = match slot {
                Some(matched_node) => matched_node,
                ::core::option::Option::None => continue,
            };

            let new_ix = new_nodes.len();
            new_node_index.insert(node.id.clone(), new_ix);
            let array_index = javascript_array_index(&node.id);
            new_node_ordinary_positions.push(ORDINARY_KEY_TOMBSTONE);
            new_node_order.insert(new_ix, array_index, &mut new_node_ordinary_positions);
            node_remap[old_ix] = Some(new_ix);
            new_nodes.push(Some(node));
        }

        self.nodes = new_nodes;
        self.node_index = new_node_index;
        self.node_order = new_node_order;
        self.node_ordinary_positions = new_node_ordinary_positions;
        self.node_len = self.nodes.len();
        self.endpoint_key_adj.remap(&node_remap, self.nodes.len());

        self.parent_ix = vec![None; self.nodes.len()];
        self.children_ix = (0..self.nodes.len())
            .map(|_| ObjectKeyOrder::default())
            .collect();
        self.root_children = ObjectKeyOrder::default();
        self.child_ordinary_positions = vec![ORDINARY_KEY_TOMBSTONE; self.nodes.len()];

        match {
            ::core::primitive::bool::then_some(self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                for old_child in old_root_order {
                    let new_child = {
                        let optional_new_child = node_remap.get(old_child).copied().flatten();

                        match optional_new_child {
                            Some(matched_new_child) => matched_new_child,
                            ::core::option::Option::None => continue,
                        }
                    };

                    self.insert_child_in_object_key_order(None, new_child);
                }

                for (old_parent, old_children) in old_child_orders.into_iter().enumerate() {
                    let new_parent = {
                        let optional_new_parent = node_remap.get(old_parent).copied().flatten();

                        match optional_new_parent {
                            Some(matched_new_parent) => matched_new_parent,
                            ::core::option::Option::None => continue,
                        }
                    };

                    'over_old_child_2: for old_child in old_children {
                        let new_child = {
                            let optional_new_child = node_remap.get(old_child).copied().flatten();

                            match optional_new_child {
                                Some(matched_new_child) => matched_new_child,
                                ::core::option::Option::None => continue 'over_old_child_2,
                            }
                        };

                        self.parent_ix[new_child] = Some(new_parent);
                        self.insert_child_in_object_key_order(Some(new_parent), new_child);
                    }
                }
            },
            ::core::option::Option::None => {},
        }

        let old_edges = std::mem::take(&mut self.edges);
        let mut new_edges: Vec<Option<EdgeEntry<E>>> = Vec::with_capacity(self.edge_len);
        let mut new_edge_index: HashMap<EdgeKey, usize> = HashMap::default();
        let mut new_edge_len: usize = 0;

        for slot in old_edges.into_iter() {
            let mut edge = match slot {
                Some(matched_edge) => matched_edge,
                ::core::option::Option::None => continue,
            };

            let v_ix = {
                let optional_v_ix = node_remap.get(edge.v_ix).copied().flatten();

                match optional_v_ix {
                    Some(matched_v_ix) => matched_v_ix,
                    ::core::option::Option::None => continue,
                }
            };

            let w_ix = {
                let optional_w_ix = node_remap.get(edge.w_ix).copied().flatten();

                match optional_w_ix {
                    Some(matched_w_ix) => matched_w_ix,
                    ::core::option::Option::None => continue,
                }
            };

            edge.v_ix = v_ix;
            edge.w_ix = w_ix;

            let new_ix = new_edges.len();
            new_edge_index.insert(edge.key.clone(), new_ix);
            new_edges.push(Some(edge));
            new_edge_len = (::core::num::Wrapping(new_edge_len) + ::core::num::Wrapping(1)).0;
        }

        self.edges = new_edges;
        self.edge_index = new_edge_index;
        self.edge_len = new_edge_len;
    }

    fn invalidate_directed_adj(&mut self) {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return;
            },
            ::core::option::Option::None => {},
        }

        self.directed_adj_gen = self.directed_adj_gen.wrapping_add(1);
        *self.directed_edge_adj_cache.get_mut() = None;
    }

    fn invalidate_undirected_adj(&mut self) {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return;
            },
            ::core::option::Option::None => {},
        }

        self.undirected_adj_gen = self.undirected_adj_gen.wrapping_add(1);
        *self.undirected_adj_cache.get_mut() = None;
    }

    fn invalidate_adj(&mut self) {
        self.invalidate_directed_adj();
        self.invalidate_undirected_adj();
    }

    #[must_use]
    fn ensure_directed_edge_adj<'a>(&'a self) -> std::cell::RefMut<'a, DirectedEdgeAdjCache> {
        debug_assert!(self.options.directed);
        let generation = self.directed_adj_gen;
        let mut cache = self.directed_edge_adj_cache.borrow_mut();
        let stale = match cache
            .as_ref()
            .map(|c| c.generation != generation) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => true,
        };

        match ::core::primitive::bool::then_some(stale, ()) {
            ::core::option::Option::Some(()) => {


                let node_slots = self.nodes.len();
                let mut out_offsets: Vec<usize> = vec![0; node_slots.wrapping_add(1)];
                let mut in_offsets: Vec<usize> = vec![0; node_slots.wrapping_add(1)];

                for e in self.edges.iter().flat_map(|e| e.as_ref()) {
                    match (1, &mut out_offsets[e.v_ix.wrapping_add(1)]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    match (1, &mut in_offsets[e.w_ix.wrapping_add(1)]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
                }

                for i in 1..=node_slots {
                    match (out_offsets[i.wrapping_sub(1)], &mut out_offsets[i]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    match (in_offsets[i.wrapping_sub(1)], &mut in_offsets[i]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
                }

                let mut out_edges: Vec<usize> = vec![0; out_offsets[node_slots]];
                let mut in_edges: Vec<usize> = vec![0; in_offsets[node_slots]];
                let mut out_cursors = out_offsets.clone();
                let mut in_cursors = in_offsets.clone();

                for (edge_idx, e) in self.edges.iter().enumerate() {
                    let e_2 = {
                        let optional_e = e.as_ref();

                        match optional_e {
                            Some(matched_e) => matched_e,
                            ::core::option::Option::None => continue,
                        }
                    };

                    let out_pos = out_cursors[e_2.v_ix];
                    out_edges[out_pos] = edge_idx;

                    match (1, &mut out_cursors[e_2.v_ix]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    let in_pos = in_cursors[e_2.w_ix];
                    in_edges[in_pos] = edge_idx;

                    match (1, &mut in_cursors[e_2.w_ix]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
                }

                *cache = Some(DirectedEdgeAdjCache {
                    generation,
                    out_offsets,
                    out_edges,
                    in_offsets,
                    in_edges,
                });
            },
            ::core::option::Option::None => {},
        }

        std::cell::RefMut::map(cache, |c| {
            c.get_or_insert_with(|| DirectedEdgeAdjCache {
                generation,
                out_offsets: vec![0; self.nodes.len().wrapping_add(1)],
                out_edges: Vec::new(),
                in_offsets: vec![0; self.nodes.len().wrapping_add(1)],
                in_edges: Vec::new(),
            })
        })
    }

    #[must_use]
    fn ensure_undirected_adj<'a>(&'a self) -> std::cell::RefMut<'a, UndirectedAdjCache> {
        debug_assert!(!self.options.directed);
        let generation = self.undirected_adj_gen;
        let mut cache = self.undirected_adj_cache.borrow_mut();
        let stale = match cache
            .as_ref()
            .map(|c| c.generation != generation) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => true,
        };

        match ::core::primitive::bool::then_some(stale, ()) {
            ::core::option::Option::Some(()) => {
                let node_slots = self.nodes.len();
                let mut offsets: Vec<usize> = vec![0; node_slots.wrapping_add(1)];

                for e in self.edges.iter().flat_map(|e| e.as_ref()) {
                    match (1, &mut offsets[e.v_ix.wrapping_add(1)]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    match (1, &mut offsets[e.w_ix.wrapping_add(1)]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
                }

                for i in 1..=node_slots {
                    match (offsets[i.wrapping_sub(1)], &mut offsets[i]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
                }

                let mut edges: Vec<usize> = vec![0; offsets[node_slots]];
                let mut cursors = offsets.clone();

                for (edge_idx, e) in self.edges.iter().enumerate() {
                    let e_2 = {
                        let optional_e = e.as_ref();

                        match optional_e {
                            Some(matched_e) => matched_e,
                            ::core::option::Option::None => continue,
                        }
                    };

                    let v_pos = cursors[e_2.v_ix];
                    edges[v_pos] = edge_idx;

                    match (1, &mut cursors[e_2.v_ix]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    let w_pos = cursors[e_2.w_ix];
                    edges[w_pos] = edge_idx;

                    match (1, &mut cursors[e_2.w_ix]) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
                }

                *cache = Some(UndirectedAdjCache {
                    generation,
                    offsets,
                    edges,
                });
            },
            ::core::option::Option::None => {},
        }

        std::cell::RefMut::map(cache, |c| {
            c.get_or_insert_with(|| UndirectedAdjCache {
                generation,
                offsets: vec![0; self.nodes.len().wrapping_add(1)],
                edges: Vec::new(),
            })
        })
    }

    #[must_use]
    fn edge_key_view<'a>(&self, v: &'a str, w: &'a str, name: Option<&'a str>) -> EdgeKeyView<'a> {
        let (v_2, w_2) = match {
            ::core::primitive::bool::then_some(self.options.directed || v <= w, ())
        } {
            ::core::option::Option::Some(()) => {
                (v, w)
            },
            ::core::option::Option::None => {
                (w, v)
            },
        };
        EdgeKeyView { v: v_2, w: w_2, name }
    }

    #[must_use]
    fn edge_key_view_from_key<'a>(&self, key: &'a EdgeKey) -> EdgeKeyView<'a> {
        let mut v = key.v.as_str();
        let mut w = key.w.as_str();

        match {
            ::core::primitive::bool::then_some(!self.options.directed && v > w, ())
        } {
            ::core::option::Option::Some(()) => {
                (v, w) = (w, v);
            },
            ::core::option::Option::None => {},
        }

        let name = key.name.as_deref();
        EdgeKeyView { v, w, name }
    }

    #[must_use]
    fn edge_index_of_view(&self, view: EdgeKeyView<'_>) -> Option<usize> {
        self.edge_index.get(&view).copied()
    }

    #[must_use]
    fn canonicalize_endpoints(&self, v: String, w: String) -> (String, String) {
        match {
            ::core::primitive::bool::then_some(self.options.directed || v <= w, ())
        } {
            ::core::option::Option::Some(()) => {
                (v, w)
            },
            ::core::option::Option::None => {
                (w, v)
            },
        }
    }

    fn canonicalize_name(&self, name: Option<String>) -> Result<Option<String>, GraphError> {
        match {
            ::core::primitive::bool::then_some(name.is_some() && !self.options.multigraph, ())
        } {
            ::core::option::Option::Some(()) => {
                return Err(GraphError::NamedEdgeInNonMultigraph);
            },
            ::core::option::Option::None => {},
        }

        Ok(name)
    }

    fn canonicalize_key(&self, mut key: EdgeKey) -> Result<EdgeKey, GraphError> {
        match {
            ::core::primitive::bool::then_some(!self.options.directed && key.v > key.w, ())
        } {
            ::core::option::Option::Some(()) => {
                (key.v, key.w) = (key.w, key.v);
            },
            ::core::option::Option::None => {},
        }

        key.name = { let checked_value = self.canonicalize_name(key.name)?; checked_value };
        Ok(key)
    }

    #[must_use]
    pub fn new(options: GraphOptions) -> Self {
        Self {
            options,
            graph_label: G::default(),
            default_node_label: Box::new(|_| N::default()),
            default_edge_label: Box::new(|_, _, _| E::default()),
            nodes: Vec::new(),
            node_len: 0,
            node_index: HashMap::default(),
            node_order: ObjectKeyOrder::default(),
            node_ordinary_positions: Vec::new(),
            edges: Vec::new(),
            edge_len: 0,
            edge_index: HashMap::default(),
            parent_ix: Vec::new(),
            children_ix: Vec::new(),
            root_children: ObjectKeyOrder::default(),
            child_ordinary_positions: Vec::new(),
            directed_adj_gen: 0,
            directed_edge_adj_cache: RefCell::new(None),
            endpoint_key_adj: DirectedNodeAdjacency::default(),
            undirected_adj_gen: 0,
            undirected_adj_cache: RefCell::new(None),
        }
    }

    #[must_use]
    pub fn with_capacity(
        options: GraphOptions,
        node_capacity: usize,
        edge_capacity: usize,
    ) -> Self {
        let mut g = Self::new(options);
        g.nodes.reserve(node_capacity);
        g.edges.reserve(edge_capacity);
        g.node_index.reserve(node_capacity);
        g.node_order.reserve_ordinary(node_capacity);
        g.node_ordinary_positions.reserve(node_capacity);
        g.edge_index.reserve(edge_capacity);
        g.parent_ix.reserve(node_capacity);
        g.children_ix.reserve(node_capacity);

        match {
            ::core::primitive::bool::then_some(options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                g.root_children.reserve_ordinary(node_capacity);
            },
            ::core::option::Option::None => {},
        }

        g.child_ordinary_positions.reserve(node_capacity);
        g.endpoint_key_adj.reserve_nodes(node_capacity);
        g.endpoint_key_adj.reserve_edges(edge_capacity);
        g
    }

    #[must_use]
    pub fn options(&self) -> GraphOptions {
        self.options
    }

    #[must_use]
    pub fn is_multigraph(&self) -> bool {
        self.options.multigraph
    }

    #[must_use]
    pub fn is_compound(&self) -> bool {
        self.options.compound
    }

    #[must_use]
    pub fn is_directed(&self) -> bool {
        self.options.directed
    }

    pub fn set_graph(&mut self, label: G) -> &mut Self {
        self.graph_label = label;
        self
    }

    #[must_use]
    pub fn graph(&self) -> &G {
        &self.graph_label
    }

    pub fn graph_mut(&mut self) -> &mut G {
        &mut self.graph_label
    }

    pub fn set_default_node_label<F>(&mut self, f: F) -> &mut Self
    where
        F: Fn() -> N + Send + Sync + 'static,
    {
        self.default_node_label = Box::new(move |_| f());
        self
    }

    pub fn set_default_node_label_with_id<F>(&mut self, f: F) -> &mut Self
    where
        F: Fn(&str) -> N + Send + Sync + 'static,
    {
        self.default_node_label = Box::new(f);
        self
    }

    pub fn set_default_edge_label<F>(&mut self, f: F) -> &mut Self
    where
        F: Fn() -> E + Send + Sync + 'static,
    {
        self.default_edge_label = Box::new(move |_, _, _| f());
        self
    }

    pub fn set_default_edge_label_with_endpoints<F>(&mut self, f: F) -> &mut Self
    where
        F: Fn(&str, &str, Option<&str>) -> E + Send + Sync + 'static,
    {
        self.default_edge_label = Box::new(f);
        self
    }

    #[must_use]
    pub fn has_node(&self, id: &str) -> bool {
        self.node_index.contains_key(id)
    }

    #[must_use]
    pub fn node_ix(&self, id: &str) -> Option<usize> {
        self.node_index.get(id).copied()
    }

    #[must_use]
    pub fn node_id_by_ix(&self, ix: usize) -> Option<&str> {
        self.nodes
            .get(ix)
            .and_then(|n| n.as_ref())
            .map(|n| n.id.as_str())
    }

    #[must_use]
    pub fn node_label_by_ix(&self, ix: usize) -> Option<&N> {
        self.nodes
            .get(ix)
            .and_then(|n| n.as_ref())
            .map(|n| &n.label)
    }

    pub fn node_label_mut_by_ix(&mut self, ix: usize) -> Option<&mut N> {
        self.nodes
            .get_mut(ix)
            .and_then(|n| n.as_mut())
            .map(|n| &mut n.label)
    }

    #[must_use]
    pub fn has_edge_ix(&self, v_ix: usize, w_ix: usize) -> bool {
        self.edge_by_endpoints_ix(v_ix, w_ix).is_some()
    }

    #[must_use]
    pub fn edge_by_endpoints_ix(&self, v_ix: usize, w_ix: usize) -> Option<&E> {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                let cache = self.ensure_directed_edge_adj();

                for &edge_idx in cache.out_edges(v_ix) {
                    let e = {
                        let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                        match optional_e {
                            Some(matched_e) => matched_e,
                            ::core::option::Option::None => continue,
                        }
                    };

                    debug_assert_eq!(e.v_ix, v_ix);

                    match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(e.w_ix), &::core::convert::identity(w_ix)); _explicit_ordering } {
                        ::core::cmp::Ordering::Equal => {
                            return Some(&e.label);
                        },
                        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {},
                    }
                }

                return None;
            },
            ::core::option::Option::None => {},
        }

        for e in self.edges.iter().flat_map(|e| e.as_ref()) {
            match {
                ::core::primitive::bool::then_some((e.v_ix == v_ix && e.w_ix == w_ix) || (e.v_ix == w_ix && e.w_ix == v_ix), ())
            } {
                ::core::option::Option::Some(()) => {
                    return Some(&e.label);
                },
                ::core::option::Option::None => {},
            }
        }

        None
    }

    pub fn set_node(&mut self, id: impl Into<String>, label: N) -> &mut Self {
        let id_2 = <_ as ::core::convert::Into<::std::string::String>>::into(id);

        match self.node_index.get(&id_2) {
            Some(&idx) => {
                match self.nodes.get_mut(idx).and_then(|n| n.as_mut()) {
                    Some(node) => {
                        node.label = label;
                    },
                    ::core::option::Option::None => {},
                }

                return self;
            },
            ::core::option::Option::None => {},
        }

        let _ = self.insert_node_entry(id_2, label);
        self
    }

    pub fn set_nodes(&mut self, ids: &[&str]) -> &mut Self {
        for id in ids {
            self.ensure_node_ref(id);
        }

        self
    }

    pub fn set_nodes_with_label(&mut self, ids: &[&str], label: N) -> &mut Self
    where
        N: Clone,
    {
        for id in ids {
            self.set_node(*id, label.clone());
        }

        self
    }

    pub fn ensure_node(&mut self, id: impl Into<String>) -> &mut Self {
        let id_2 = <_ as ::core::convert::Into<::std::string::String>>::into(id);

        match {
            ::core::primitive::bool::then_some(self.node_index.contains_key(&id_2), ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        let label = (self.default_node_label)(&id_2);
        self.set_node(id_2, label)
    }

    pub fn ensure_node_ref(&mut self, id: &str) -> &mut Self {
        match {
            ::core::primitive::bool::then_some(self.node_index.contains_key(id), ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        let label = (self.default_node_label)(id);
        self.set_node(id.to_string(), label)
    }

    #[must_use]
    pub fn node(&self, id: &str) -> Option<&N> {
        let idx = ::core::option::Option::<&_>::copied(self.node_index.get(id))?;
        self.nodes
            .get(idx)
            .and_then(|n| n.as_ref())
            .map(|n| &n.label)
    }

    pub fn node_mut(&mut self, id: &str) -> Option<&mut N> {
        let idx = ::core::option::Option::<&_>::copied(self.node_index.get(id))?;
        self.nodes
            .get_mut(idx)
            .and_then(|n| n.as_mut())
            .map(|n| &mut n.label)
    }

    #[must_use]
    pub fn node_count(&self) -> usize {
        self.node_len
    }

    #[must_use]
    pub fn node_slot_count(&self) -> usize {
        self.nodes.len()
    }

    #[must_use]
    pub fn node_order_slot_count(&self) -> usize {
        self.node_order.iteration_slot_count()
    }

    #[must_use]
    pub fn array_index_node_count(&self) -> usize {
        self.node_order.numeric_len()
    }

    #[doc(hidden)]
    #[must_use]
    pub fn javascript_array_index_by_node_ix(&self, node_ix: usize) -> Option<u32> {
        self.node_id_by_ix(node_ix).and_then(javascript_array_index)
    }

    #[must_use]
    pub fn directed_array_index_adjacency_entry_count(&self) -> usize {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                self.endpoint_key_adj.numeric_ordered_entry_count()
            },
            ::core::option::Option::None => {
                0
            },
        }
    }

    #[doc(hidden)]
    #[must_use]
    pub fn pinned_array_index_adjacency_entry_count(&self) -> usize {
        self.endpoint_key_adj.numeric_ordered_entry_count()
    }

    #[must_use]
    fn node_indices_in_object_key_order(&self) -> impl Iterator<Item = usize> + '_ {
        self.node_order.iter()
    }

    #[must_use]
    pub fn nodes(&self) -> impl Iterator<Item = &str> {
        self.node_indices_in_object_key_order()
            .flat_map(|node_ix| self.node_id_by_ix(node_ix))
    }

    #[must_use]
    pub fn node_ids(&self) -> Vec<String> {
        self.nodes().map(str::to_owned).collect()
    }

    #[must_use]
    pub fn edge_count(&self) -> usize {
        self.edge_len
    }

    #[must_use]
    pub fn edge_slot_count(&self) -> usize {
        self.edges.len()
    }

    #[doc(hidden)]
    #[must_use]
    pub fn is_adjacency_cache_current(&self) -> bool {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                let generation = self.directed_adj_gen;
                self.directed_edge_adj_cache
                    .borrow()
                    .as_ref()
                    .is_some_and(|cache| cache.generation == generation)
            },
            ::core::option::Option::None => {
                let generation = self.undirected_adj_gen;
                self.undirected_adj_cache
                    .borrow()
                    .as_ref()
                    .is_some_and(|cache| cache.generation == generation)
            },
        }
    }

    #[doc(hidden)]
    pub fn prepare_adjacency_cache(&self) {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                drop(self.ensure_directed_edge_adj());
            },
            ::core::option::Option::None => {
                drop(self.ensure_undirected_adj());
            },
        }
    }

    #[must_use]
    pub fn edge_key_by_ix(&self, edge_ix: usize) -> Option<&EdgeKey> {
        self.edges
            .get(edge_ix)
            .and_then(|e| e.as_ref())
            .map(|e| &e.key)
    }

    #[must_use]
    pub fn edges(&self) -> impl Iterator<Item = &EdgeKey> {
        self.edges.iter().flat_map(|e| e.as_ref().map(|e_2| &e_2.key))
    }

    pub fn for_each_edge<F>(&self, mut f: F)
    where
        F: FnMut(&EdgeKey, &E),
    {
        for e in &self.edges {
            let e_2 = {
                let optional_e = e.as_ref();

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            f(&e_2.key, &e_2.label);
        }
    }

    pub fn for_each_edge_ix<F>(&self, mut f: F)
    where
        F: FnMut(usize, usize, &EdgeKey, &E),
    {
        for e in &self.edges {
            let e_2 = {
                let optional_e = e.as_ref();

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            f(e_2.v_ix, e_2.w_ix, &e_2.key, &e_2.label);
        }
    }

    pub fn for_each_edge_entry_ix<F>(&self, mut f: F)
    where
        F: FnMut(usize, usize, usize, &EdgeKey, &E),
    {
        for (edge_ix, e) in self.edges.iter().enumerate() {
            let e_2 = {
                let optional_e = e.as_ref();

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            f(edge_ix, e_2.v_ix, e_2.w_ix, &e_2.key, &e_2.label);
        }
    }

    pub fn for_each_edge_mut<F>(&mut self, mut f: F)
    where
        F: FnMut(&EdgeKey, &mut E),
    {
        for e in &mut self.edges {
            let e_2 = {
                let optional_e = e.as_mut();

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            f(&e_2.key, &mut e_2.label);
        }
    }

    pub fn for_each_node<F>(&self, mut f: F)
    where
        F: FnMut(&str, &N),
    {
        for node_ix in self.node_indices_in_object_key_order() {
            let node = {
                let optional_node = self.nodes.get(node_ix).and_then(Option::as_ref);

                match optional_node {
                    Some(matched_node) => matched_node,
                    ::core::option::Option::None => continue,
                }
            };

            f(&node.id, &node.label);
        }
    }

    pub fn for_each_node_ix<F>(&self, mut f: F)
    where
        F: FnMut(usize, &str, &N),
    {
        for node_ix in self.node_indices_in_object_key_order() {
            let node = {
                let optional_node = self.nodes.get(node_ix).and_then(Option::as_ref);

                match optional_node {
                    Some(matched_node) => matched_node,
                    ::core::option::Option::None => continue,
                }
            };

            f(node_ix, &node.id, &node.label);
        }
    }

    pub fn for_each_node_mut<F>(&mut self, mut f: F)
    where
        F: FnMut(&str, &mut N),
    {
        let node_order = &self.node_order;
        let nodes = &mut self.nodes;

        for node_ix in node_order.iter() {
            let node = {
                let optional_node = nodes.get_mut(node_ix).and_then(Option::as_mut);

                match optional_node {
                    Some(matched_node) => matched_node,
                    ::core::option::Option::None => continue,
                }
            };

            f(&node.id, &mut node.label);
        }
    }

    #[must_use]
    pub fn edge_keys(&self) -> Vec<EdgeKey> {
        self.edges
            .iter()
            .flat_map(|e| e.as_ref().map(|e_2| e_2.key.clone()))
            .collect()
    }

    #[must_use]
    pub fn reject_nodes<F>(&self, mut reject: F) -> Self
    where
        N: Clone,
        E: Clone,
        G: Clone,
        F: FnMut(&str) -> bool,
    {
        let mut copy = Self::new(self.options);
        copy.set_graph(self.graph_label.clone());

        for node_ix in self.node_indices_in_object_key_order() {
            let node = self.nodes[node_ix]
                .as_ref()
                .expect("the node order contains only live nodes");

            match reject(&node.id) {
                true => {}
                false => {
                    copy.set_node(node.id.clone(), node.label.clone());
                }
            }
        }

        for edge in self.edges.iter().flat_map(|e| e.as_ref()) {
            match {
                ::core::primitive::bool::then_some(copy.has_node(&edge.key.v) && copy.has_node(&edge.key.w), ())
            } {
                ::core::option::Option::Some(()) => {
                    copy.set_edge_named(
                        edge.key.v.clone(),
                        edge.key.w.clone(),
                        edge.key.name.clone(),
                        Some(edge.label.clone()),
                    );
                },
                ::core::option::Option::None => {},
            }
        }

        match {
            ::core::primitive::bool::then_some(self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                let copied_ids = copy.nodes().map(str::to_owned).collect::<Vec<_>>();

                for id in copied_ids {
                    let mut parent = self.parent(&id);

                    'inner_while_2: while let Some(parent_id) = parent {
                        match {
                            ::core::primitive::bool::then_some(copy.has_node(parent_id), ())
                        } {
                            ::core::option::Option::Some(()) => {
                                copy.set_parent_ref(&id, parent_id);
                                break 'inner_while_2;
                            },
                            ::core::option::Option::None => {},
                        }

                        parent = self.parent(parent_id);
                    }
                }
            },
            ::core::option::Option::None => {},
        }

        copy
    }

    pub fn set_edge(&mut self, v: impl Into<String>, w: impl Into<String>) -> &mut Self {
        self.set_edge_named(v, w, None::<String>, None)
    }

    pub fn set_edge_with_label(
        &mut self,
        v: impl Into<String>,
        w: impl Into<String>,
        label: E,
    ) -> &mut Self {
        self.set_edge_named(v, w, None::<String>, Some(label))
    }

    pub fn set_edge_named(
        &mut self,
        v: impl Into<String>,
        w: impl Into<String>,
        name: Option<impl Into<String>>,
        label: Option<E>,
    ) -> &mut Self {
        let _ = self.try_set_edge_named(v, w, name, label);
        self
    }

    pub fn try_set_edge_named(
        &mut self,
        v: impl Into<String>,
        w: impl Into<String>,
        name: Option<impl Into<String>>,
        label: Option<E>,
    ) -> Result<&mut Self, GraphError> {
        let (v_2, w_2) = self.canonicalize_endpoints(<_ as ::core::convert::Into<::std::string::String>>::into(v), <_ as ::core::convert::Into<::std::string::String>>::into(w));
        let name_2 = self.canonicalize_name(name.map(Into::into))?;
        let key = EdgeKey { v: v_2, w: w_2, name: name_2 };

        Ok(self.set_edge_canonical(key, label))
    }

    fn set_edge_canonical(&mut self, key: EdgeKey, label: Option<E>) -> &mut Self {
        let v = key.v.clone();
        let w = key.w.clone();
        self.ensure_node(v.clone());
        self.ensure_node(w.clone());

        match self.edge_index.get(&key) {
            Some(&idx) => {
                if let Some(label_2) = label
                    && let Some(edge) = self.edges.get_mut(idx).and_then(|e| e.as_mut())
                {
                    edge.label = label_2;
                }

                return self;
            },
            ::core::option::Option::None => {},
        }

        let v_ix = {
            let optional_v_ix = self.node_index.get(&key.v);

            match optional_v_ix {
                Some(&matched_v_ix) => matched_v_ix,
                ::core::option::Option::None => return self,
            }
        };

        let w_ix = {
            let optional_w_ix = self.node_index.get(&key.w);

            match optional_w_ix {
                Some(&matched_w_ix) => matched_w_ix,
                ::core::option::Option::None => return self,
            }
        };

        let v_array_index = javascript_array_index(&key.v);
        let w_array_index = javascript_array_index(&key.w);

        let edge_label = label.unwrap_or_else(|| {
            (self.default_edge_label)(key.v.as_str(), key.w.as_str(), key.name.as_deref())
        });
        self.invalidate_adj();
        self.endpoint_key_adj
            .add_edge(v_ix, w_ix, v_array_index, w_array_index);
        let idx = self.edges.len();
        self.edges.push(Some(EdgeEntry {
            key: key.clone(),
            v_ix,
            w_ix,
            label: edge_label,
        }));

        match (1, &mut self.edge_len) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        self.edge_index.insert(key, idx);
        self
    }

    pub fn set_path(&mut self, nodes: &[&str]) -> &mut Self {
        match {
            ::core::primitive::bool::then_some(nodes.len() < 2, ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        for [pair_0, pair_1] in <[_]>::array_windows::<2>(nodes) {
            let v = *pair_0;
            let w = *pair_1;
            self.set_edge(v, w);
        }

        self
    }

    pub fn set_path_with_label(&mut self, nodes: &[&str], label: E) -> &mut Self
    where
        E: Clone,
    {
        match {
            ::core::primitive::bool::then_some(nodes.len() < 2, ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        for [pair_0, pair_1] in <[_]>::array_windows::<2>(nodes) {
            let v = *pair_0;
            let w = *pair_1;
            self.set_edge_with_label(v, w, label.clone());
        }

        self
    }

    #[must_use]
    pub fn has_edge(&self, v: &str, w: &str, name: Option<&str>) -> bool {
        let view = self.edge_key_view(v, w, name);
        self.edge_index_of_view(view).is_some()
    }

    #[must_use]
    pub fn edge(&self, v: &str, w: &str, name: Option<&str>) -> Option<&E> {
        let view = self.edge_key_view(v, w, name);
        let idx = self.edge_index_of_view(view)?;
        self.edges
            .get(idx)
            .and_then(|e| e.as_ref())
            .map(|e| &e.label)
    }

    pub fn edge_mut(&mut self, v: &str, w: &str, name: Option<&str>) -> Option<&mut E> {
        let view = self.edge_key_view(v, w, name);
        let idx = self.edge_index_of_view(view)?;
        self.edges
            .get_mut(idx)
            .and_then(|e| e.as_mut())
            .map(|e| &mut e.label)
    }

    #[must_use]
    pub fn edge_by_key(&self, key: &EdgeKey) -> Option<&E> {
        let view = self.edge_key_view_from_key(key);
        let idx = self.edge_index_of_view(view)?;
        self.edges
            .get(idx)
            .and_then(|e| e.as_ref())
            .map(|e| &e.label)
    }

    pub fn edge_mut_by_key(&mut self, key: &EdgeKey) -> Option<&mut E> {
        let view = self.edge_key_view_from_key(key);
        let idx = self.edge_index_of_view(view)?;
        self.edges
            .get_mut(idx)
            .and_then(|e| e.as_mut())
            .map(|e| &mut e.label)
    }

    fn remove_edge_at_index(&mut self, idx: usize) {
        let edge = {
            let optional_edge = self.edges.get(idx).and_then(|e| e.as_ref());

            match optional_edge {
                Some(matched_edge) => matched_edge,
                ::core::option::Option::None => return,
            }
        };

        let key = edge.key.clone();
        let (v_ix, w_ix) = (edge.v_ix, edge.w_ix);
        self.invalidate_adj();
        self.endpoint_key_adj.remove_edge(v_ix, w_ix);
        let _ = self.edge_index.remove_entry(&key);
        self.edges[idx] = None;
        self.edge_len = self.edge_len.within_limits_subtract(1);
        self.trim_trailing_edge_tombstones();
    }

    pub fn remove_edge_key(&mut self, key: &EdgeKey) -> bool {
        let view = self.edge_key_view_from_key(key);

        let idx = {
            let optional_idx = self.edge_index_of_view(view);

            match optional_idx {
                Some(matched_idx) => matched_idx,
                ::core::option::Option::None => return false,
            }
        };

        self.remove_edge_at_index(idx);
        true
    }

    pub fn remove_edge(&mut self, v: &str, w: &str, name: Option<&str>) -> bool {
        let view = self.edge_key_view(v, w, name);

        let idx = {
            let optional_idx = self.edge_index_of_view(view);

            match optional_idx {
                Some(matched_idx) => matched_idx,
                ::core::option::Option::None => return false,
            }
        };

        self.remove_edge_at_index(idx);
        true
    }

    pub fn remove_node(&mut self, id: &str) -> bool {
        let idx = {
            let optional_idx = self.node_index.get(id);

            match optional_idx {
                Some(&matched_idx) => matched_idx,
                ::core::option::Option::None => return false,
            }
        };

        let mut incident_edges: Vec<usize> = match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                let cache = self.ensure_directed_edge_adj();
                let out_edges = cache.out_edges(idx);
                let in_edges = cache.in_edges(idx);
                let mut edge_indices = Vec::with_capacity(out_edges.len().wrapping_add(in_edges.len()));
                edge_indices.extend_from_slice(out_edges);
                edge_indices.extend_from_slice(in_edges);
                edge_indices
            },
            ::core::option::Option::None => {
                let cache = self.ensure_undirected_adj();
                cache.edges(idx).to_vec()
            },
        };

        match {
            ::core::primitive::bool::then_some(incident_edges.len() > 1, ())
        } {
            ::core::option::Option::Some(()) => {
                incident_edges.sort_unstable();
                incident_edges.dedup();
            },
            ::core::option::Option::None => {},
        }

        match {
            ::core::primitive::bool::then_some(self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                let previous_parent = self.parent_ix.get(idx).copied().flatten();
                self.remove_child_from_object(previous_parent, idx);

                let promoted_children = self.take_children_in_object_key_order(idx);

                for &child_ix in &promoted_children {
                    match {
                        ::core::primitive::bool::then_some(self.parent_ix.get(child_ix).copied().flatten() == Some(idx), ())
                    } {
                        ::core::option::Option::Some(()) => {
                            self.parent_ix[child_ix] = None;
                        },
                        ::core::option::Option::None => {},
                    }

                    self.insert_child_in_object_key_order(None, child_ix);
                }

                self.parent_ix[idx] = None;
            },
            ::core::option::Option::None => {},
        }

        self.remove_node_from_object_key_order(idx);
        let _ = self.node_index.remove(id);
        self.invalidate_adj();

        if let Some(slot) = self.nodes.get_mut(idx)
            && slot.is_some()
        {
            *slot = None;
            self.node_len = self.node_len.within_limits_subtract(1);
        }


        for edge_idx in incident_edges {
            let edge = {
                let optional_edge = self.edges.get(edge_idx).and_then(|slot| slot.as_ref());

                match optional_edge {
                    Some(matched_edge) => matched_edge,
                    ::core::option::Option::None => continue,
                }
            };

            let key = edge.key.clone();
            let (v_ix, w_ix) = (edge.v_ix, edge.w_ix);
            self.endpoint_key_adj.remove_edge(v_ix, w_ix);
            let _ = self.edge_index.remove_entry(&key);
            self.edges[edge_idx] = None;
            self.edge_len = self.edge_len.within_limits_subtract(1);
        }

        self.trim_trailing_edge_tombstones();
        self.trim_trailing_node_tombstones();

        true
    }

    pub fn remove_nodes<'a, I>(&mut self, ids: I) -> usize
    where
        I: IntoIterator<Item = &'a str>,
    {
        match self.node_len {
            0 => {
                return 0;
            },
            _ => {},
        }

        let mut removed_indices: HashSet<usize> = HashSet::default();
        let mut removed_order = Vec::new();

        for id in ids {
            let idx = {
                let optional_idx = self.node_index.get(id);

                match optional_idx {
                    Some(&matched_idx) => matched_idx,
                    ::core::option::Option::None => continue,
                }
            };

            match {
                ::core::primitive::bool::then_some(removed_indices.insert(idx), ())
            } {
                ::core::option::Option::Some(()) => {
                    removed_order.push(idx);
                },
                ::core::option::Option::None => {},
            }
        }

        let removed_count = removed_indices.len();

        match removed_count {
            0 => {
                return 0;
            },
            _ => {},
        }

        let mut removed_by_ix = vec![false; self.nodes.len()];

        for idx in removed_indices {
            removed_by_ix[idx] = true;
        }

        match {
            ::core::primitive::bool::then_some(self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {



                for &node_ix in &removed_order {
                    let previous_parent = self.parent_ix[node_ix];
                    self.remove_child_from_object(previous_parent, node_ix);
                    let promoted_children = self.take_children_in_object_key_order(node_ix);
                    self.parent_ix[node_ix] = None;

                    for child_ix in promoted_children {
                        match {
                            ::core::primitive::bool::then_some(self.parent_ix[child_ix] == Some(node_ix), ())
                        } {
                            ::core::option::Option::Some(()) => {
                                self.parent_ix[child_ix] = None;
                            },
                            ::core::option::Option::None => {},
                        }

                        self.insert_child_in_object_key_order(None, child_ix);
                    }
                }
            },
            ::core::option::Option::None => {},
        }



        self.node_index.retain(|_, idx| !removed_by_ix[*idx]);
        self.invalidate_adj();

        for (idx, removed) in removed_by_ix.iter().copied().enumerate() {
            match {
                ::core::primitive::bool::then_some(!removed, ())
            } {
                ::core::option::Option::Some(()) => {
                    continue;
                },
                ::core::option::Option::None => {},
            }

            self.remove_node_from_object_key_order(idx);

            match {
                ::core::primitive::bool::then_some(self.nodes.get_mut(idx).and_then(Option::take).is_some(), ())
            } {
                ::core::option::Option::Some(()) => {
                    self.node_len = self.node_len.within_limits_subtract(1);
                },
                ::core::option::Option::None => {},
            }
        }

        self.endpoint_key_adj.remove_incident_edges(&removed_by_ix);

        for edge_ix in 0..self.edges.len() {
            let should_remove = self.edges[edge_ix]
                .as_ref()
                .is_some_and(|edge| removed_by_ix[edge.v_ix] || removed_by_ix[edge.w_ix]);

            match {
                ::core::primitive::bool::then_some(!should_remove, ())
            } {
                ::core::option::Option::Some(()) => {
                    continue;
                },
                ::core::option::Option::None => {},
            }

            let edge = {
                let optional_edge = self.edges[edge_ix].take();

                match optional_edge {
                    Some(matched_edge) => matched_edge,
                    ::core::option::Option::None => continue,
                }
            };

            let _ = self.edge_index.remove_entry(&edge.key);
            self.edge_len = self.edge_len.within_limits_subtract(1);
        }

        self.trim_trailing_edge_tombstones();
        self.trim_trailing_node_tombstones();
        removed_count
    }

    #[must_use]
    pub fn successors(&self, v: &str) -> Vec<&str> {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return self.adjacent_nodes(v);
            },
            ::core::option::Option::None => {},
        }

        let v_idx = {
            let optional_v_idx = self.node_index.get(v);

            match optional_v_idx {
                Some(&matched_v_idx) => matched_v_idx,
                ::core::option::Option::None => return Vec::new(),
            }
        };

        self.endpoint_key_adj
            .successors(v_idx)
            .flat_map(|node_ix| self.node_id_by_ix(node_ix))
            .collect()
    }

    #[must_use]
    pub fn predecessors(&self, v: &str) -> Vec<&str> {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return self.adjacent_nodes(v);
            },
            ::core::option::Option::None => {},
        }

        let v_idx = {
            let optional_v_idx = self.node_index.get(v);

            match optional_v_idx {
                Some(&matched_v_idx) => matched_v_idx,
                ::core::option::Option::None => return Vec::new(),
            }
        };

        self.endpoint_key_adj
            .predecessors(v_idx)
            .flat_map(|node_ix| self.node_id_by_ix(node_ix))
            .collect()
    }

    #[must_use]
    pub fn first_successor<'a>(&'a self, v: &str) -> Option<&'a str> {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return self.adjacent_nodes(v).into_iter().next();
            },
            ::core::option::Option::None => {},
        }

        let &v_idx = self.node_index.get(v)?;
        let node_ix = self.endpoint_key_adj.first_successor(v_idx)?;
        self.node_id_by_ix(node_ix)
    }

    #[must_use]
    pub fn first_predecessor<'a>(&'a self, v: &str) -> Option<&'a str> {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return self.adjacent_nodes(v).into_iter().next();
            },
            ::core::option::Option::None => {},
        }

        let &v_idx = self.node_index.get(v)?;
        let node_ix = self.endpoint_key_adj.first_predecessor(v_idx)?;
        self.node_id_by_ix(node_ix)
    }

    pub fn extend_successors<'a>(&'a self, v: &str, out: &mut Vec<&'a str>) {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                out.extend(self.adjacent_nodes(v));
                return;
            },
            ::core::option::Option::None => {},
        }

        let v_idx = {
            let optional_v_idx = self.node_index.get(v);

            match optional_v_idx {
                Some(&matched_v_idx) => matched_v_idx,
                ::core::option::Option::None => return,
            }
        };

        out.reserve(self.endpoint_key_adj.successor_count(v_idx));

        for node_ix in self.endpoint_key_adj.successors(v_idx) {
            {
                match self.node_id_by_ix(node_ix) {
                    Some(node) => {
                        out.push(node);
                    },
                    ::core::option::Option::None => {},
                };
            }
        }
    }

    pub fn extend_predecessors<'a>(&'a self, v: &str, out: &mut Vec<&'a str>) {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                out.extend(self.adjacent_nodes(v));
                return;
            },
            ::core::option::Option::None => {},
        }

        let v_idx = {
            let optional_v_idx = self.node_index.get(v);

            match optional_v_idx {
                Some(&matched_v_idx) => matched_v_idx,
                ::core::option::Option::None => return,
            }
        };

        out.reserve(self.endpoint_key_adj.predecessor_count(v_idx));

        for node_ix in self.endpoint_key_adj.predecessors(v_idx) {
            {
                match self.node_id_by_ix(node_ix) {
                    Some(node) => {
                        out.push(node);
                    },
                    ::core::option::Option::None => {},
                };
            }
        }
    }

    pub fn for_each_successor<'a, F>(&'a self, v: &str, mut f: F)
    where
        F: FnMut(&'a str),
    {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                for w in self.adjacent_nodes(v) {
                    f(w);
                }

                return;
            },
            ::core::option::Option::None => {},
        }

        let v_idx = {
            let optional_v_idx = self.node_index.get(v);

            match optional_v_idx {
                Some(&matched_v_idx) => matched_v_idx,
                ::core::option::Option::None => return,
            }
        };

        for node_ix in self.endpoint_key_adj.successors(v_idx) {
            {
                match self.node_id_by_ix(node_ix) {
                    Some(node) => {
                        f(node);
                    },
                    ::core::option::Option::None => {},
                };
            }
        }
    }

    pub fn for_each_predecessor<'a, F>(&'a self, v: &str, mut f: F)
    where
        F: FnMut(&'a str),
    {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                for u in self.adjacent_nodes(v) {
                    f(u);
                }

                return;
            },
            ::core::option::Option::None => {},
        }

        let v_idx = {
            let optional_v_idx = self.node_index.get(v);

            match optional_v_idx {
                Some(&matched_v_idx) => matched_v_idx,
                ::core::option::Option::None => return,
            }
        };

        for node_ix in self.endpoint_key_adj.predecessors(v_idx) {
            {
                match self.node_id_by_ix(node_ix) {
                    Some(node) => {
                        f(node);
                    },
                    ::core::option::Option::None => {},
                };
            }
        }
    }

    #[must_use]
    pub fn neighbors(&self, v: &str) -> Vec<&str> {
        let v_idx = {
            let optional_v_idx = self.node_index.get(v);

            match optional_v_idx {
                Some(&matched_v_idx) => matched_v_idx,
                ::core::option::Option::None => return Vec::new(),
            }
        };

        let mut out: Vec<&str> = Vec::new();
        let mut seen: HashSet<usize> = HashSet::default();



        for node_ix in self.endpoint_key_adj.predecessors(v_idx) {
            if seen.insert(node_ix)
                && let Some(node) = self.node_id_by_ix(node_ix)
            {
                out.push(node);
            }
        }

        for node_ix in self.endpoint_key_adj.successors(v_idx) {
            if seen.insert(node_ix)
                && let Some(node) = self.node_id_by_ix(node_ix)
            {
                out.push(node);
            }
        }

        out
    }

    #[must_use]
    fn adjacent_nodes(&self, v: &str) -> Vec<&str> {
        debug_assert!(!self.options.directed);

        let v_ix = {
            let optional_v_ix = self.node_index.get(v);

            match optional_v_ix {
                Some(&matched_v_ix) => matched_v_ix,
                ::core::option::Option::None => return Vec::new(),
            }
        };

        let cache = self.ensure_undirected_adj();
        let mut seen: HashSet<usize> = HashSet::default();
        let mut out: Vec<&str> = Vec::new();

        for &edge_idx in cache.edges(v_ix) {
            let e = {
                let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            let other_ix = match {
                ::core::primitive::bool::then_some(e.v_ix == v_ix, ())
            } {
                ::core::option::Option::Some(()) => { e.w_ix },
                ::core::option::Option::None => { e.v_ix },
            };

            match {
                ::core::primitive::bool::then_some(!seen.insert(other_ix), ())
            } {
                ::core::option::Option::Some(()) => {
                    continue;
                },
                ::core::option::Option::None => {},
            }

            let other = {
                let optional_other = self.node_id_by_ix(other_ix);

                match optional_other {
                    Some(matched_other) => matched_other,
                    ::core::option::Option::None => continue,
                }
            };

            out.push(other);
        }

        out
    }

    #[must_use]
    pub fn out_edges(&self, v: &str, w: Option<&str>) -> Vec<EdgeKey> {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                let v_idx = {
                    let optional_v_idx = self.node_index.get(v);

                    match optional_v_idx {
                        Some(&matched_v_idx) => matched_v_idx,
                        ::core::option::Option::None => return Vec::new(),
                    }
                };

                let cache = self.ensure_directed_edge_adj();
                let out_edges = cache.out_edges(v_idx);
                let mut out: Vec<EdgeKey> = Vec::with_capacity(out_edges.len());

                for &edge_idx in out_edges {
                    let e = {
                        let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                        match optional_e {
                            Some(matched_e) => matched_e,
                            ::core::option::Option::None => continue,
                        }
                    };

                    match {
                        ::core::primitive::bool::then_some(w.is_none_or(|w_2| e.key.w == w_2), ())
                    } {
                        ::core::option::Option::Some(()) => {
                            out.push(e.key.clone());
                        },
                        ::core::option::Option::None => {},
                    }
                }

                return out;
            },
            ::core::option::Option::None => {},
        }

        let v_ix = {
            let optional_v_ix = self.node_index.get(v);

            match optional_v_ix {
                Some(&matched_v_ix) => matched_v_ix,
                ::core::option::Option::None => return Vec::new(),
            }
        };

        let cache = self.ensure_undirected_adj();
        let mut out: Vec<EdgeKey> = Vec::new();

        for &edge_idx in cache.edges(v_ix) {
            let e = {
                let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            match w {
                Some(w_3) => {
                    let other_ix = match {
                        ::core::primitive::bool::then_some(e.v_ix == v_ix, ())
                    } {
                        ::core::option::Option::Some(()) => { e.w_ix },
                        ::core::option::Option::None => { e.v_ix },
                    };

                    match {
                        ::core::primitive::bool::then_some(self.node_id_by_ix(other_ix).is_some_and(|id| id == w_3), ())
                    } {
                        ::core::option::Option::Some(()) => {
                            out.push(e.key.clone());
                        },
                        ::core::option::Option::None => {},
                    }
                },
                ::core::option::Option::None => {
                    out.push(e.key.clone());
                },
            }
        }

        out
    }

    #[must_use]
    pub fn in_edges(&self, v: &str, w: Option<&str>) -> Vec<EdgeKey> {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                let v_idx = {
                    let optional_v_idx = self.node_index.get(v);

                    match optional_v_idx {
                        Some(&matched_v_idx) => matched_v_idx,
                        ::core::option::Option::None => return Vec::new(),
                    }
                };

                let cache = self.ensure_directed_edge_adj();
                let in_edges = cache.in_edges(v_idx);
                let mut out: Vec<EdgeKey> = Vec::with_capacity(in_edges.len());

                for &edge_idx in in_edges {
                    let e = {
                        let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                        match optional_e {
                            Some(matched_e) => matched_e,
                            ::core::option::Option::None => continue,
                        }
                    };

                    match {
                        ::core::primitive::bool::then_some(w.is_none_or(|w_2| e.key.v == w_2), ())
                    } {
                        ::core::option::Option::Some(()) => {
                            out.push(e.key.clone());
                        },
                        ::core::option::Option::None => {},
                    }
                }

                return out;
            },
            ::core::option::Option::None => {},
        }

        self.out_edges(v, w)
    }

    pub fn for_each_out_edge<F>(&self, v: &str, w: Option<&str>, mut f: F)
    where
        F: FnMut(&EdgeKey, &E),
    {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                let v_idx = {
                    let optional_v_idx = self.node_index.get(v);

                    match optional_v_idx {
                        Some(&matched_v_idx) => matched_v_idx,
                        ::core::option::Option::None => return,
                    }
                };

                let cache = self.ensure_directed_edge_adj();

                for &edge_idx in cache.out_edges(v_idx) {
                    let e = {
                        let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                        match optional_e {
                            Some(matched_e) => matched_e,
                            ::core::option::Option::None => continue,
                        }
                    };

                    match {
                        ::core::primitive::bool::then_some(w.is_none_or(|w_2| e.key.w == w_2), ())
                    } {
                        ::core::option::Option::Some(()) => {
                            f(&e.key, &e.label);
                        },
                        ::core::option::Option::None => {},
                    }
                }

                return;
            },
            ::core::option::Option::None => {},
        }

        let v_ix = {
            let optional_v_ix = self.node_index.get(v);

            match optional_v_ix {
                Some(&matched_v_ix) => matched_v_ix,
                ::core::option::Option::None => return,
            }
        };

        let cache = self.ensure_undirected_adj();

        for &edge_idx in cache.edges(v_ix) {
            let e = {
                let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            match w {
                Some(w_3) => {
                    let other_ix = match {
                        ::core::primitive::bool::then_some(e.v_ix == v_ix, ())
                    } {
                        ::core::option::Option::Some(()) => { e.w_ix },
                        ::core::option::Option::None => { e.v_ix },
                    };

                    match {
                        ::core::primitive::bool::then_some(self.node_id_by_ix(other_ix).is_some_and(|id| id == w_3), ())
                    } {
                        ::core::option::Option::Some(()) => {
                            f(&e.key, &e.label);
                        },
                        ::core::option::Option::None => {},
                    }
                },
                ::core::option::Option::None => {
                    f(&e.key, &e.label);
                },
            }
        }
    }

    pub fn for_each_in_edge<F>(&self, v: &str, w: Option<&str>, mut f: F)
    where
        F: FnMut(&EdgeKey, &E),
    {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                let v_idx = {
                    let optional_v_idx = self.node_index.get(v);

                    match optional_v_idx {
                        Some(&matched_v_idx) => matched_v_idx,
                        ::core::option::Option::None => return,
                    }
                };

                let cache = self.ensure_directed_edge_adj();

                for &edge_idx in cache.in_edges(v_idx) {
                    let e = {
                        let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                        match optional_e {
                            Some(matched_e) => matched_e,
                            ::core::option::Option::None => continue,
                        }
                    };

                    match {
                        ::core::primitive::bool::then_some(w.is_none_or(|w_2| e.key.v == w_2), ())
                    } {
                        ::core::option::Option::Some(()) => {
                            f(&e.key, &e.label);
                        },
                        ::core::option::Option::None => {},
                    }
                }

                return;
            },
            ::core::option::Option::None => {},
        }

        self.for_each_out_edge(v, w, f);
    }

    pub fn set_edge_key(&mut self, key: EdgeKey, label: E) -> &mut Self {
        let _ = self.try_set_edge_key(key, label);
        self
    }

    pub fn try_set_edge_key(&mut self, key: EdgeKey, label: E) -> Result<&mut Self, GraphError> {
        let key_2 = self.canonicalize_key(key)?;
        Ok(self.set_edge_canonical(key_2, Some(label)))
    }

    pub fn for_each_out_edge_ix<F>(&self, v_ix: usize, w_ix: Option<usize>, mut f: F)
    where
        F: FnMut(usize, usize, &EdgeKey, &E),
    {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return;
            },
            ::core::option::Option::None => {},
        }

        let cache = self.ensure_directed_edge_adj();

        for &edge_idx in cache.out_edges(v_ix) {
            let e = {
                let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            debug_assert_eq!(e.v_ix, v_ix);

            match {
                ::core::primitive::bool::then_some(w_ix.is_none_or(|w_ix_2| e.w_ix == w_ix_2), ())
            } {
                ::core::option::Option::Some(()) => {
                    f(e.v_ix, e.w_ix, &e.key, &e.label);
                },
                ::core::option::Option::None => {},
            }
        }
    }

    #[must_use]
    pub fn out_edge_count_ix(&self, v_ix: usize) -> usize {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return 0;
            },
            ::core::option::Option::None => {},
        }

        self.ensure_directed_edge_adj().out_edges(v_ix).len()
    }

    #[doc(hidden)]
    #[must_use]
    pub fn out_edge_entry_ix_at(
        &self,
        v_ix: usize,
        position: usize,
    ) -> Option<(usize, usize, &EdgeKey, &E)> {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return None;
            },
            ::core::option::Option::None => {},
        }

        let edge_ix = {
            let cache = self.ensure_directed_edge_adj();
            ::core::option::Option::<&_>::copied(cache.out_edges(v_ix).get(position))?
        };
        let checked_value = self.edges.get(edge_ix)?;
        let edge = checked_value.as_ref()?;
        Some((edge.v_ix, edge.w_ix, &edge.key, &edge.label))
    }

    pub fn for_each_undirected_edge_ix<F>(&self, v_ix: usize, mut f: F)
    where
        F: FnMut(usize, usize, &EdgeKey, &E),
    {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return;
            },
            ::core::option::Option::None => {},
        }

        let cache = self.ensure_undirected_adj();

        for &edge_ix in cache.edges(v_ix) {
            let edge = {
                let optional_edge = self.edges.get(edge_ix).and_then(|edge| edge.as_ref());

                match optional_edge {
                    Some(matched_edge) => matched_edge,
                    ::core::option::Option::None => continue,
                }
            };

            let other_ix = match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(edge.v_ix), &::core::convert::identity(v_ix)); _explicit_ordering } {
                ::core::cmp::Ordering::Equal => {
                    edge.w_ix
                },
                ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
                    edge.v_ix
                },
            };
            f(v_ix, other_ix, &edge.key, &edge.label);
        }
    }

    #[must_use]
    pub fn undirected_edge_count_ix(&self, v_ix: usize) -> usize {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return 0;
            },
            ::core::option::Option::None => {},
        }

        self.ensure_undirected_adj().edges(v_ix).len()
    }

    #[doc(hidden)]
    #[must_use]
    pub fn undirected_edge_entry_ix_at(
        &self,
        v_ix: usize,
        position: usize,
    ) -> Option<(usize, usize, &EdgeKey, &E)> {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return None;
            },
            ::core::option::Option::None => {},
        }

        let edge_ix = {
            let cache = self.ensure_undirected_adj();
            ::core::option::Option::<&_>::copied(cache.edges(v_ix).get(position))?
        };
        let checked_value = self.edges.get(edge_ix)?;
        let edge = checked_value.as_ref()?;
        Some((edge.v_ix, edge.w_ix, &edge.key, &edge.label))
    }

    pub fn for_each_out_edge_entry_ix<F>(&self, v_ix: usize, w_ix: Option<usize>, mut f: F)
    where
        F: FnMut(usize, usize, usize, &EdgeKey, &E),
    {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return;
            },
            ::core::option::Option::None => {},
        }

        let cache = self.ensure_directed_edge_adj();

        for &edge_ix in cache.out_edges(v_ix) {
            let e = {
                let optional_e = self.edges.get(edge_ix).and_then(|e| e.as_ref());

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            debug_assert_eq!(e.v_ix, v_ix);

            match {
                ::core::primitive::bool::then_some(w_ix.is_none_or(|w_ix_2| e.w_ix == w_ix_2), ())
            } {
                ::core::option::Option::Some(()) => {
                    f(edge_ix, e.v_ix, e.w_ix, &e.key, &e.label);
                },
                ::core::option::Option::None => {},
            }
        }
    }

    pub fn for_each_neighbor_ix<F>(&self, v_ix: usize, mut f: F)
    where
        F: FnMut(usize),
    {
        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                let cache = self.ensure_directed_edge_adj();

                for &edge_idx in cache.out_edges(v_ix) {
                    let e = {
                        let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                        match optional_e {
                            Some(matched_e) => matched_e,
                            ::core::option::Option::None => continue,
                        }
                    };

                    debug_assert_eq!(e.v_ix, v_ix);
                    f(e.w_ix);
                }

                for &edge_idx in cache.in_edges(v_ix) {
                    let e = {
                        let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                        match optional_e {
                            Some(matched_e) => matched_e,
                            ::core::option::Option::None => continue,
                        }
                    };

                    debug_assert_eq!(e.w_ix, v_ix);
                    f(e.v_ix);
                }

                return;
            },
            ::core::option::Option::None => {},
        }

        let cache = self.ensure_undirected_adj();

        for &edge_idx in cache.edges(v_ix) {
            let e = {
                let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            let other_ix = match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(e.v_ix), &::core::convert::identity(v_ix)); _explicit_ordering } {
                ::core::cmp::Ordering::Equal => { e.w_ix },
                ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => { e.v_ix },
            };
            f(other_ix);
        }
    }

    #[doc(hidden)]
    pub fn for_each_pinned_predecessor_ix<F>(&self, v_ix: usize, mut f: F)
    where
        F: FnMut(usize),
    {
        for node_ix in self.endpoint_key_adj.predecessors(v_ix) {
            f(node_ix);
        }
    }

    #[doc(hidden)]
    pub fn for_each_pinned_successor_ix<F>(&self, v_ix: usize, mut f: F)
    where
        F: FnMut(usize),
    {
        for node_ix in self.endpoint_key_adj.successors(v_ix) {
            f(node_ix);
        }
    }

    pub fn for_each_in_edge_ix<F>(&self, v_ix: usize, w_ix: Option<usize>, mut f: F)
    where
        F: FnMut(usize, usize, &EdgeKey, &E),
    {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return;
            },
            ::core::option::Option::None => {},
        }

        let cache = self.ensure_directed_edge_adj();

        for &edge_idx in cache.in_edges(v_ix) {
            let e = {
                let optional_e = self.edges.get(edge_idx).and_then(|e| e.as_ref());

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            debug_assert_eq!(e.w_ix, v_ix);

            match {
                ::core::primitive::bool::then_some(w_ix.is_none_or(|w_ix_2| e.v_ix == w_ix_2), ())
            } {
                ::core::option::Option::Some(()) => {
                    f(e.v_ix, e.w_ix, &e.key, &e.label);
                },
                ::core::option::Option::None => {},
            }
        }
    }

    #[must_use]
    pub fn in_edge_count_ix(&self, v_ix: usize) -> usize {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return 0;
            },
            ::core::option::Option::None => {},
        }

        self.ensure_directed_edge_adj().in_edges(v_ix).len()
    }

    #[doc(hidden)]
    #[must_use]
    pub fn in_edge_entry_ix_at(
        &self,
        v_ix: usize,
        position: usize,
    ) -> Option<(usize, usize, &EdgeKey, &E)> {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return None;
            },
            ::core::option::Option::None => {},
        }

        let edge_ix = {
            let cache = self.ensure_directed_edge_adj();
            ::core::option::Option::<&_>::copied(cache.in_edges(v_ix).get(position))?
        };
        let checked_value = self.edges.get(edge_ix)?;
        let edge = checked_value.as_ref()?;
        Some((edge.v_ix, edge.w_ix, &edge.key, &edge.label))
    }

    pub fn for_each_in_edge_entry_ix<F>(&self, v_ix: usize, w_ix: Option<usize>, mut f: F)
    where
        F: FnMut(usize, usize, usize, &EdgeKey, &E),
    {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return;
            },
            ::core::option::Option::None => {},
        }

        let cache = self.ensure_directed_edge_adj();

        for &edge_ix in cache.in_edges(v_ix) {
            let e = {
                let optional_e = self.edges.get(edge_ix).and_then(|e| e.as_ref());

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            debug_assert_eq!(e.w_ix, v_ix);

            match {
                ::core::primitive::bool::then_some(w_ix.is_none_or(|w_ix_2| e.v_ix == w_ix_2), ())
            } {
                ::core::option::Option::Some(()) => {
                    f(edge_ix, e.v_ix, e.w_ix, &e.key, &e.label);
                },
                ::core::option::Option::None => {},
            }
        }
    }

    pub fn set_parent(&mut self, child: impl Into<String>, parent: impl Into<String>) -> &mut Self {
        match {
            ::core::primitive::bool::then_some(!self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        let child_2 = <_ as ::core::convert::Into<::std::string::String>>::into(child);
        let parent_2 = <_ as ::core::convert::Into<::std::string::String>>::into(parent);
        self.ensure_node(child_2.clone());
        self.ensure_node(parent_2.clone());

        let child_ix = {
            let optional_child_ix_2 = self.node_index.get(&child_2);

            match optional_child_ix_2 {
                Some(&matched_child_ix_2) => matched_child_ix_2,
                ::core::option::Option::None => return self,
            }
        };

        let parent_ix = {
            let optional_parent_ix_2 = self.node_index.get(&parent_2);

            match optional_parent_ix_2 {
                Some(&matched_parent_ix_2) => matched_parent_ix_2,
                ::core::option::Option::None => return self,
            }
        };

        self.set_parent_ix(child_ix, parent_ix);
        self
    }

    pub fn set_parent_ref(&mut self, child: &str, parent: &str) -> &mut Self {
        match {
            ::core::primitive::bool::then_some(!self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        self.ensure_node_ref(child);
        self.ensure_node_ref(parent);

        let child_ix = {
            let optional_child_ix = self.node_index.get(child);

            match optional_child_ix {
                Some(&matched_child_ix) => matched_child_ix,
                ::core::option::Option::None => return self,
            }
        };

        let parent_ix = {
            let optional_parent_ix = self.node_index.get(parent);

            match optional_parent_ix {
                Some(&matched_parent_ix) => matched_parent_ix,
                ::core::option::Option::None => return self,
            }
        };

        self.set_parent_ix(child_ix, parent_ix);
        self
    }

    pub fn set_parent_ix(&mut self, child_ix: usize, parent_ix: usize) -> &mut Self {
        match {
            ::core::primitive::bool::then_some(!self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        match {
            ::core::primitive::bool::then_some(self.nodes.get(child_ix).and_then(Option::as_ref).is_none()
            || self.nodes.get(parent_ix).and_then(Option::as_ref).is_none(), ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        assert!(
            !self.would_create_parent_cycle(child_ix, parent_ix),
            "set_parent would create a cycle"
        );

        let prev = self.parent_ix.get(child_ix).copied().flatten();

        match {
            ::core::primitive::bool::then_some(prev == Some(parent_ix) && self.child_array_index(child_ix).is_some(), ())
        } {
            ::core::option::Option::Some(()) => {



                return self;
            },
            ::core::option::Option::None => {},
        }

        self.remove_child_from_object(prev, child_ix);

        match self.parent_ix.get_mut(child_ix) {
            Some(slot) => {
                *slot = Some(parent_ix);
            },
            ::core::option::Option::None => {},
        }




        self.insert_child_in_object_key_order(Some(parent_ix), child_ix);
        self
    }

    #[doc(hidden)]
    pub fn try_set_unparented_leaf_parents_ix(
        &mut self,
        assignments: &[(usize, usize)],
    ) -> Result<&mut Self, GraphError> {
        match {
            ::core::primitive::bool::then_some(!self.options.compound || assignments.is_empty(), ())
        } {
            ::core::option::Option::Some(()) => {
                return Ok(self);
            },
            ::core::option::Option::None => {},
        }

        let mut leaf_children: HashSet<usize> = HashSet::with_capacity_and_hasher(
            assignments.len().min(self.nodes.len()),
            FixedBuildHasher::default(),
        );
        let mut leaf_parents: HashSet<usize> = HashSet::with_capacity_and_hasher(
            assignments.len().min(self.nodes.len()),
            FixedBuildHasher::default(),
        );
        let mut valid_assignments = Vec::with_capacity(assignments.len().min(self.nodes.len()));

        for &(child_ix, parent_ix) in assignments {
            match {
                ::core::primitive::bool::then_some(self.nodes.get(child_ix).and_then(Option::as_ref).is_none()
                || self.nodes.get(parent_ix).and_then(Option::as_ref).is_none(), ())
            } {
                ::core::option::Option::Some(()) => {
                    continue;
                },
                ::core::option::Option::None => {},
            }

            match {
                ::core::primitive::bool::then_some(self.parent_ix[child_ix].is_some()
                || self.children_ix[child_ix].len() != 0
                || leaf_children.contains(&child_ix), ())
            } {
                ::core::option::Option::Some(()) => {
                    return Err(GraphError::ParentBatchRequiresIndependentLeaf { child_ix });
                },
                ::core::option::Option::None => {},
            }

            match {
                ::core::primitive::bool::then_some(child_ix == parent_ix || leaf_parents.contains(&child_ix), ())
            } {
                ::core::option::Option::Some(()) => {
                    return Err(GraphError::ParentBatchRequiresIndependentLeaf { child_ix });
                },
                ::core::option::Option::None => {},
            }

            match {
                ::core::primitive::bool::then_some(leaf_children.contains(&parent_ix), ())
            } {
                ::core::option::Option::Some(()) => {
                    return Err(GraphError::ParentBatchRequiresIndependentLeaf {
                        child_ix: parent_ix,
                    });
                },
                ::core::option::Option::None => {},
            }

            leaf_children.insert(child_ix);
            leaf_parents.insert(parent_ix);
            valid_assignments.push((child_ix, parent_ix));
        }

        self.apply_unparented_parent_assignments(&valid_assignments);
        Ok(self)
    }

    pub fn try_set_unparented_parents_ix(
        &mut self,
        assignments: &[(usize, usize)],
    ) -> Result<&mut Self, GraphError> {
        match {
            ::core::primitive::bool::then_some(!self.options.compound || assignments.is_empty(), ())
        } {
            ::core::option::Option::Some(()) => {
                return Ok(self);
            },
            ::core::option::Option::None => {},
        }

        fn find(parents: &mut [usize], mut index: usize) -> usize {
            let mut root = index;

            while parents[root] != root {
                root = parents[root];
            }

            while parents[index] != index {
                let next = parents[index];
                parents[index] = root;
                index = next;
            }

            root
        }

        fn union_roots(
            parents: &mut [usize],
            ranks: &mut [u8],
            left_root: usize,
            right_root: usize,
        ) {
            match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(left_root), &::core::convert::identity(right_root)); _explicit_ordering } {
                ::core::cmp::Ordering::Equal => {
                    return;
                },
                ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {},
            }

            match {
                ::core::primitive::bool::then_some(ranks[left_root] < ranks[right_root], ())
            } {
                ::core::option::Option::Some(()) => {
                    parents[left_root] = right_root;
                },
                ::core::option::Option::None => {
                    parents[right_root] = left_root;

                    match {
                        ::core::primitive::bool::then_some(ranks[left_root] == ranks[right_root], ())
                    } {
                        ::core::option::Option::Some(()) => {
                            ranks[left_root] = ranks[left_root].within_limits_add(1);
                        },
                        ::core::option::Option::None => {},
                    }
                },
            }
        }

        fn union(parents: &mut [usize], ranks: &mut [u8], left: usize, right: usize) {
            let left_root = find(parents, left);
            let right_root = find(parents, right);
            union_roots(parents, ranks, left_root, right_root);
        }

        let slot_count = self.nodes.len();
        let mut component_parents = (0..slot_count).collect::<Vec<_>>();
        let mut component_ranks = vec![0u8; slot_count];

        for (child_ix, parent_ix) in self.parent_ix.iter().copied().enumerate() {
            let parent_ix_2 = match parent_ix {
                Some(matched_parent_ix) => matched_parent_ix,
                ::core::option::Option::None => continue,
            };

            match {
                ::core::primitive::bool::then_some(self.nodes.get(child_ix).and_then(Option::as_ref).is_some()
                && self.nodes.get(parent_ix_2).and_then(Option::as_ref).is_some(), ())
            } {
                ::core::option::Option::Some(()) => {
                    union(
                        &mut component_parents,
                        &mut component_ranks,
                        child_ix,
                        parent_ix_2,
                    );
                },
                ::core::option::Option::None => {},
            }
        }

        let mut assigned = vec![false; slot_count];
        let mut valid_assignments = Vec::with_capacity(assignments.len().min(slot_count));

        for &(child_ix, parent_ix) in assignments {
            match {
                ::core::primitive::bool::then_some(self.nodes.get(child_ix).and_then(Option::as_ref).is_none()
                || self.nodes.get(parent_ix).and_then(Option::as_ref).is_none(), ())
            } {
                ::core::option::Option::Some(()) => {
                    continue;
                },
                ::core::option::Option::None => {},
            }

            match {
                ::core::primitive::bool::then_some(self.parent_ix[child_ix].is_some() || assigned[child_ix], ())
            } {
                ::core::option::Option::Some(()) => {
                    return Err(GraphError::ParentBatchRequiresUnparentedChild { child_ix });
                },
                ::core::option::Option::None => {},
            }

            let child_root = find(&mut component_parents, child_ix);
            let parent_root = find(&mut component_parents, parent_ix);

            match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(child_root), &::core::convert::identity(parent_root)); _explicit_ordering } {
                ::core::cmp::Ordering::Equal => {
                    return Err(GraphError::ParentCycle {
                        child_ix,
                        parent_ix,
                    });
                },
                ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {},
            }



            union_roots(
                &mut component_parents,
                &mut component_ranks,
                child_root,
                parent_root,
            );
            assigned[child_ix] = true;
            valid_assignments.push((child_ix, parent_ix));
        }

        match {
            ::core::primitive::bool::then_some(valid_assignments.is_empty(), ())
        } {
            ::core::option::Option::Some(()) => {
                return Ok(self);
            },
            ::core::option::Option::None => {},
        }

        self.apply_unparented_parent_assignments(&valid_assignments);
        Ok(self)
    }

    fn apply_unparented_parent_assignments(&mut self, assignments: &[(usize, usize)]) {
        for &(child_ix, parent_ix) in assignments {
            self.remove_child_from_object(None, child_ix);
            self.parent_ix[child_ix] = Some(parent_ix);
            self.insert_child_in_object_key_order(Some(parent_ix), child_ix);
        }
    }

    #[must_use]
    fn would_create_parent_cycle(&self, child_ix: usize, parent_ix: usize) -> bool {
        let mut seen: HashSet<usize> = HashSet::default();
        let mut current = Some(parent_ix);

        while let Some(ix) = current {
            match {
                ::core::primitive::bool::then_some(ix == child_ix, ())
            } {
                ::core::option::Option::Some(()) => {
                    return true;
                },
                ::core::option::Option::None => {},
            }

            match {
                ::core::primitive::bool::then_some(!seen.insert(ix), ())
            } {
                ::core::option::Option::Some(()) => {
                    return true;
                },
                ::core::option::Option::None => {},
            }

            current = self.parent_ix.get(ix).copied().flatten();
        }

        false
    }

    pub fn clear_parent(&mut self, child: &str) -> &mut Self {
        match {
            ::core::primitive::bool::then_some(!self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        let child_ix = {
            let optional_child_ix = self.node_index.get(child);

            match optional_child_ix {
                Some(&matched_child_ix) => matched_child_ix,
                ::core::option::Option::None => return self,
            }
        };

        self.clear_parent_ix(child_ix)
    }

    pub fn clear_parent_ix(&mut self, child_ix: usize) -> &mut Self {
        match {
            ::core::primitive::bool::then_some(!self.options.compound || self.nodes.get(child_ix).and_then(Option::as_ref).is_none(), ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        let prev_parent_ix = self.parent_ix.get(child_ix).copied().flatten();

        match {
            ::core::primitive::bool::then_some(prev_parent_ix.is_none() && self.child_array_index(child_ix).is_some(), ())
        } {
            ::core::option::Option::Some(()) => {
                return self;
            },
            ::core::option::Option::None => {},
        }

        self.remove_child_from_object(prev_parent_ix, child_ix);
        self.parent_ix[child_ix] = None;
        self.insert_child_in_object_key_order(None, child_ix);
        self
    }

    #[must_use]
    pub fn parent(&self, child: &str) -> Option<&str> {
        match {
            ::core::primitive::bool::then_some(!self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                return None;
            },
            ::core::option::Option::None => {},
        }

        let &child_ix = self.node_index.get(child)?;
        let parent_ix = self.parent_ix.get(child_ix).copied().flatten()?;
        self.node_id_by_ix(parent_ix)
    }

    #[must_use]
    pub fn children_iter<'a>(&'a self, parent: &str) -> impl Iterator<Item = &'a str> + 'a {
        let children = match {
            ::core::primitive::bool::then_some(self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                self.node_index
                    .get(parent)
                    .and_then(|&p_ix| self.children_ix.get(p_ix))
            },
            ::core::option::Option::None => {
                None
            },
        };
        children
            .into_iter()
            .flat_map(ObjectKeyOrder::iter)
            .flat_map(|child_ix| self.node_id_by_ix(child_ix))
    }

    #[must_use]
    pub fn child_count(&self, parent: &str) -> usize {
        match {
            ::core::primitive::bool::then_some(!self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                return 0;
            },
            ::core::option::Option::None => {},
        }

        self.node_index
            .get(parent)
            .and_then(|&parent_ix| self.children_ix.get(parent_ix))
            .map_or(0, ObjectKeyOrder::len)
    }

    #[must_use]
    pub fn child_order_slot_count(&self, parent: &str) -> usize {
        match {
            ::core::primitive::bool::then_some(!self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                return 0;
            },
            ::core::option::Option::None => {},
        }

        self.node_index
            .get(parent)
            .and_then(|&parent_ix| self.children_ix.get(parent_ix))
            .map_or(0, ObjectKeyOrder::iteration_slot_count)
    }

    #[must_use]
    pub fn array_index_child_count(&self, parent: &str) -> usize {
        match {
            ::core::primitive::bool::then_some(!self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                return 0;
            },
            ::core::option::Option::None => {},
        }

        self.node_index
            .get(parent)
            .and_then(|&parent_ix| self.children_ix.get(parent_ix))
            .map_or(0, ObjectKeyOrder::numeric_len)
    }

    #[must_use]
    pub fn root_child_order_slot_count(&self) -> usize {
        match {
            ::core::primitive::bool::then_some(self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                self.root_children.iteration_slot_count()
            },
            ::core::option::Option::None => {
                self.node_order_slot_count()
            },
        }
    }

    #[must_use]
    pub fn root_array_index_child_count(&self) -> usize {
        match {
            ::core::primitive::bool::then_some(self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                self.root_children.numeric_len()
            },
            ::core::option::Option::None => {
                self.array_index_node_count()
            },
        }
    }

    #[must_use]
    pub fn children(&self, parent: &str) -> Vec<&str> {
        self.children_iter(parent).collect()
    }

    #[must_use]
    pub fn children_opt(&self, parent: &str) -> Option<Vec<&str>> {
        match {
            ::core::primitive::bool::then_some(!self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                return self.has_node(parent).then(Vec::new);
            },
            ::core::option::Option::None => {},
        }

        let &parent_ix = self.node_index.get(parent)?;
        let children = self.children_ix.get(parent_ix)?;
        let mut out = Vec::with_capacity(children.len());

        for child_ix in children.iter() {
            {
                match self.node_id_by_ix(child_ix) {
                    Some(id) => {
                        out.push(id);
                    },
                    ::core::option::Option::None => {},
                };
            }
        }

        Some(out)
    }

    #[must_use]
    pub fn children_root(&self) -> Vec<&str> {
        match {
            ::core::primitive::bool::then_some(!self.options.compound, ())
        } {
            ::core::option::Option::Some(()) => {
                return self.nodes().collect();
            },
            ::core::option::Option::None => {},
        }

        self.root_children
            .iter()
            .flat_map(|child_ix| self.node_id_by_ix(child_ix))
            .collect()
    }

    #[must_use]
    pub fn sources(&self) -> Vec<&str> {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return self.nodes().collect();
            },
            ::core::option::Option::None => {},
        }

        self.node_indices_in_object_key_order()
            .reject(|&node_ix| self.endpoint_key_adj.predecessor_count(node_ix) != 0)
            .flat_map(|node_ix| self.node_id_by_ix(node_ix))
            .collect()
    }

    #[must_use]
    pub fn sinks(&self) -> Vec<&str> {
        match {
            ::core::primitive::bool::then_some(!self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return self.nodes().collect();
            },
            ::core::option::Option::None => {},
        }

        self.node_indices_in_object_key_order()
            .reject(|&node_ix| self.endpoint_key_adj.successor_count(node_ix) != 0)
            .flat_map(|node_ix| self.node_id_by_ix(node_ix))
            .collect()
    }

    #[must_use]
    pub fn is_leaf(&self, v: &str) -> bool {
        match {
            ::core::primitive::bool::then_some(!self.has_node(v), ())
        } {
            ::core::option::Option::Some(()) => {
                return false;
            },
            ::core::option::Option::None => {},
        }

        match {
            ::core::primitive::bool::then_some(self.options.directed, ())
        } {
            ::core::option::Option::Some(()) => {
                return self.first_successor(v).is_none();
            },
            ::core::option::Option::None => {},
        }

        self.neighbors(v).is_empty()
    }

    #[must_use]
    pub fn node_edges(&self, v: &str) -> Vec<EdgeKey> {
        let mut out: Vec<EdgeKey> = Vec::new();
        let mut seen: HashSet<EdgeKey> = HashSet::default();

        for e in &self.edges {
            let e_2 = {
                let optional_e = e.as_ref();

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            match {
                ::core::primitive::bool::then_some((e_2.key.v == v || e_2.key.w == v) && seen.insert(e_2.key.clone()), ())
            } {
                ::core::option::Option::Some(()) => {
                    out.push(e_2.key.clone());
                },
                ::core::option::Option::None => {},
            }
        }

        out
    }

    #[must_use]
    pub fn node_edges_between(&self, v: &str, w: &str) -> Vec<EdgeKey> {
        let mut out: Vec<EdgeKey> = Vec::new();
        let mut seen: HashSet<EdgeKey> = HashSet::default();

        for e in &self.edges {
            let e_2 = {
                let optional_e = e.as_ref();

                match optional_e {
                    Some(matched_e) => matched_e,
                    ::core::option::Option::None => continue,
                }
            };

            let touches_both = (e_2.key.v == v && e_2.key.w == w) || (e_2.key.v == w && e_2.key.w == v);

            match {
                ::core::primitive::bool::then_some(touches_both && seen.insert(e_2.key.clone()), ())
            } {
                ::core::option::Option::Some(()) => {
                    out.push(e_2.key.clone());
                },
                ::core::option::Option::None => {},
            }
        }

        out
    }
}
