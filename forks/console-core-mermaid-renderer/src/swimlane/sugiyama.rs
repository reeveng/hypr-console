use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
use super::config::SwimlaneConfig;
use super::deterministic_identifier_cmp;
use super::working::{WorkingEdge, WorkingLayout, WorkingNode, WorkingNodeKind};
use crate::model::SwimlaneDirection;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

#[path = "sugiyama/labels.rs"]
mod labels;

#[derive(Debug)]
struct CycleResult {
    edges: Vec<WorkingEdge>,
    reversed_logical_ids: HashSet<String>,
}

#[derive(Debug)]
struct Layering {
    layers: Vec<Vec<String>>,
    rank_of: HashMap<String, usize>,
    dummy: HashSet<String>,
}

#[derive(Debug, Clone)]
struct ProperEdge {
    chain_id: String,
    from: String,
    to: String,
    ref_from: String,
    ref_to: String,
}

#[derive(Debug, Clone)]
struct WeightedLaneEdge {
    left: String,
    right: String,
    weight: usize,
}

#[derive(Debug, Clone)]
struct LaneOrderCandidate {
    order: Vec<String>,
    cost: usize,
    source_distance: usize,
}

#[must_use]
fn weighted_lane_edges(layout: &WorkingLayout) -> Vec<WeightedLaneEdge> {
    let source_index: HashMap<&str, usize> = layout
        .top_lane_order
        .iter()
        .enumerate()
        .map(|(index, lane)| (lane.as_str(), index))
        .collect();
    let mut weights: HashMap<(String, String), usize> = HashMap::new();

    for edge in &layout.original_edges {
        let (source_lane, target_lane) = {
            let outcome_source_lane = (layout.top_lane_of(&edge.from), layout.top_lane_of(&edge.to));

            match outcome_source_lane {
                (Some(matched_source_lane), Some(matched_target_lane)) => (matched_source_lane, matched_target_lane),
                (::core::option::Option::None, _)
                | (_, ::core::option::Option::None) => continue,
            }
        };

        if source_lane == target_lane {
            continue;
        }

        let (source_position, target_position) = {
            let outcome_source_position = (source_index.get(source_lane), source_index.get(target_lane));

            match outcome_source_position {
                (Some(&matched_source_position), Some(&matched_target_position)) => (matched_source_position, matched_target_position),
                (::core::option::Option::None, _)
                | (_, ::core::option::Option::None) => continue,
            }
        };

        let pair = if source_position <= target_position {
            (source_lane.to_string(), target_lane.to_string())
        } else {
            (target_lane.to_string(), source_lane.to_string())
        };

        match (1, &mut *weights.entry(pair).or_default()) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    let mut output: Vec<WeightedLaneEdge> = weights
        .into_iter()
        .map(|((left, right), weight)| WeightedLaneEdge {
            left,
            right,
            weight,
        })
        .collect();
    output.sort_by(|a, b| {
        deterministic_identifier_cmp(&a.left, &b.left)
            .then_with(|| deterministic_identifier_cmp(&a.right, &b.right))
    });
    output
}

#[must_use]
fn lane_arrangement_cost(order: &[String], weights: &[WeightedLaneEdge]) -> usize {
    let positions: HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(index, lane)| (lane.as_str(), index))
        .collect();
    weights
        .iter()
        .flat_map(|edge| {
            Some(
                edge.weight.wrapping_mul(positions
                        .get(edge.left.as_str())?
                        .abs_diff(*positions.get(edge.right.as_str())?)),
            )
        })
        .sum()
}

#[must_use]
fn lane_source_distance(order: &[String], source_index: &HashMap<&str, usize>) -> usize {
    order
        .iter()
        .enumerate()
        .map(|(index, lane)| {
            index.abs_diff(match source_index.get(lane.as_str()).copied() {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => index,
            })
        })
        .sum()
}

#[must_use]
fn greedy_lane_switch(
    start: &[String],
    weights: &[WeightedLaneEdge],
    source_index: &HashMap<&str, usize>,
) -> LaneOrderCandidate {
    let mut order = start.to_vec();
    let mut cost = lane_arrangement_cost(&order, weights);

    for _ in 0..order.len().max(1) {
        let mut changed = false;

        for index in 0..order.len().within_limits_subtract(1) {
            order.swap(index, index.wrapping_add(1));
            let next = lane_arrangement_cost(&order, weights);

            if next < cost {
                cost = next;
                changed = true;
            } else {
                order.swap(index, index.wrapping_add(1));
            }
        }

        if !changed {
            break;
        }
    }

    LaneOrderCandidate {
        source_distance: lane_source_distance(&order, source_index),
        order,
        cost,
    }
}

#[must_use]
fn fnv1a_utf16(input: &str) -> u32 {
    let Ok(hash) = console_core_checksums::fnv1a::of_utf16(input);
    hash
}

fn mulberry32(state: &mut u32) -> f64 {
    *state = state.wrapping_add(0x6d2b_79f5);
    let mut value = *state;
    value = (value ^ ::core::primitive::u32::wrapping_shr(value, 15_u32)).wrapping_mul(value | 1);
    value ^= value.wrapping_add((value ^ ::core::primitive::u32::wrapping_shr(value, 7_u32)).wrapping_mul(value | 61));
    f64::from(value ^ ::core::primitive::u32::wrapping_shr(value, 14_u32)) / 4_294_967_296.0
}

#[must_use]
fn deterministic_shuffle(order: &[String], seed: u32) -> Vec<String> {
    let mut shuffled = order.to_vec();
    let mut state = seed;

    for index in (1..shuffled.len()).rev() {
        let swap_index = (mulberry32(&mut state) * ::core::primitive::usize::wrapping_add(index, 1) as f64).floor() as usize;
        shuffled.swap(index, swap_index);
    }

    shuffled
}

#[must_use]
fn optimized_lane_order(layout: &WorkingLayout) -> Vec<String> {
    let source_order = layout.top_lane_order.clone();

    if source_order.len() < 2 {
        return source_order;
    }

    let weights = weighted_lane_edges(layout);

    if weights.is_empty() {
        return source_order;
    }

    let source_index: HashMap<&str, usize> = source_order
        .iter()
        .enumerate()
        .map(|(index, lane)| (lane.as_str(), index))
        .collect();
    let mut best = greedy_lane_switch(&source_order, &weights, &source_index);
    let weight_signature = weights
        .iter()
        .map(|edge| format!("{}:{}:{}", edge.left, edge.right, edge.weight))
        .collect::<Vec<_>>()
        .join("|");

    for restart in 0..8 {
        let seed = fnv1a_utf16(&format!(
            "{}#{}#{}",
            source_order.join("|"),
            weight_signature,
            restart
        ));
        let start = deterministic_shuffle(&source_order, seed);
        let candidate = greedy_lane_switch(&start, &weights, &source_index);

        if candidate.cost < best.cost
            || (candidate.cost == best.cost && candidate.source_distance < best.source_distance)
        {
            best = candidate;
        }
    }

    best.order
}

#[must_use]
fn normalized_edges(layout: &WorkingLayout) -> Vec<WorkingEdge> {
    let mut seen = HashSet::new();
    layout
        .graph_edges
        .iter()
        .reject(|edge| !layout.nodes.contains_key(&edge.from) || !layout.nodes.contains_key(&edge.to))
        .reject(|edge| edge.from == edge.to)
        .reject(|edge| !seen.insert(edge.layout_key()))
        .cloned()
        .collect()
}

#[must_use]
fn remove_cycles(layout: &WorkingLayout) -> CycleResult {
    let edges = normalized_edges(layout);
    let mut outgoing: HashMap<&str, Vec<usize>> = HashMap::new();

    for id in layout.nodes.keys() {
        outgoing.entry(id).or_default();
    }

    for (index, edge) in edges.iter().enumerate() {
        outgoing.entry(&edge.from).or_default().push(index);
    }

    for indices in outgoing.values_mut() {
        indices.sort_by(|left, right| {
            let a = &edges[*left];
            let b = &edges[*right];
            deterministic_identifier_cmp(&a.to, &b.to)
                .then_with(|| deterministic_identifier_cmp(&a.id, &b.id))
        });
    }

    fn visit(
        node: &str,
        outgoing: &HashMap<&str, Vec<usize>>,
        edges: &[WorkingEdge],
        colors: &mut HashMap<String, u8>,
        reversed: &mut HashSet<usize>,
    ) {
        colors.insert(node.to_string(), 1);

        match outgoing.get(node) {
            Some(indices) => {
                for &index in indices {
                    let edge = &edges[index];

                    match match colors.get(&edge.to).copied() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0,
                    } {
                        0 => visit(&edge.to, outgoing, edges, colors, reversed),
                        1 => {
                            reversed.insert(index);
                        }
                        _ => {}
                    }
                }
            },
            ::core::option::Option::None => {},
        }

        colors.insert(node.to_string(), 2);
    }

    let mut node_ids: Vec<&str> = layout.nodes.keys().map(String::as_str).collect();
    node_ids.sort_by(|left, right| deterministic_identifier_cmp(left, right));
    let mut colors = HashMap::new();
    let mut reversed_indices = HashSet::new();

    for id in node_ids {
        if (match colors.get(id).copied() {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => 0,
        }) == 0 {
            visit(id, &outgoing, &edges, &mut colors, &mut reversed_indices);
        }
    }

    let mut reversed_logical_ids = HashSet::new();
    let edges_2 = edges
        .into_iter()
        .enumerate()
        .map(|(index, mut edge)| {
            if reversed_indices.contains(&index) {
                std::mem::swap(&mut edge.from, &mut edge.to);
                edge.reversed_for_layout = true;
                reversed_logical_ids.insert(edge.reference_id.clone());
            }

            edge
        })
        .collect();
    CycleResult {
        edges: edges_2,
        reversed_logical_ids,
    }
}

#[must_use]
fn successor_map(
    node_ids: impl Iterator<Item = String>,
    edges: &[WorkingEdge],
) -> HashMap<String, Vec<String>> {
    let mut successors: HashMap<String, Vec<String>> =
        node_ids.map(|id| (id, Vec::new())).collect();

    for edge in edges {
        successors
            .entry(edge.from.clone())
            .or_default()
            .push(edge.to.clone());
    }

    for values in successors.values_mut() {
        values.sort_by(|left, right| deterministic_identifier_cmp(left, right));
    }

    successors
}

#[must_use]
fn indegrees(
    node_ids: impl Iterator<Item = String>,
    edges: &[WorkingEdge],
) -> HashMap<String, usize> {
    let mut indegree: HashMap<String, usize> = node_ids.map(|id| (id, 0)).collect();

    for edge in edges {
        match (1, &mut *indegree.entry(edge.to.clone()).or_default()) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    indegree
}

#[must_use]
fn topo_order(layout: &WorkingLayout, edges: &[WorkingEdge], by_generation: bool) -> Vec<String> {
    let node_ids = || {
        layout
            .nodes
            .values()
            .reject(|node| node.kind == WorkingNodeKind::EdgeLabel)
            .map(|node| node.id.clone())
    };
    let mut indegree = indegrees(node_ids(), edges);
    let successors = successor_map(node_ids(), edges);
    let mut frontier: Vec<String> = indegree
        .iter()
        .reject(|(_, degree)| **degree != 0)
        .map(|(id, _)| id.clone())
        .collect();
    frontier.sort_by(|left, right| deterministic_identifier_cmp(left, right));



    let linked: HashSet<&str> = edges
        .iter()
        .flat_map(|edge| [edge.from.as_str(), edge.to.as_str()])
        .collect();
    let is_unconnected = |id: &str| {
        !linked.contains(id) && layout.nodes.get(id).is_some_and(|node| !node.is_group())
    };
    let unconnected = layout
        .nodes
        .keys()
        .reject(|id| indegree.get(*id) != Some(&0) || !is_unconnected(id))
        .cloned();

    for (slot, id) in frontier
        .iter_mut()
        .reject(|id| !is_unconnected(id))
        .zip(unconnected)
    {
        *slot = id;
    }

    let mut output = Vec::with_capacity(layout.nodes.len());

    while !frontier.is_empty() {
        let current_generation: Vec<String> = if by_generation {
            std::mem::take(&mut frontier)
        } else {
            vec![frontier.remove(0)]
        };

        for id in &current_generation {
            output.push(id.clone());
        }

        let mut next = Vec::new();

        for id in current_generation {
            for successor in successors.get(&id).into_iter().flatten() {
                let degree = indegree.entry(successor.clone()).or_default();

                *degree = degree.within_limits_subtract(1);
                if *degree == 0 {
                    if by_generation {
                        next.push(successor.clone());
                    } else {
                        let insertion = frontier
                            .iter()
                            .position(|candidate| {
                                !deterministic_identifier_cmp(candidate, successor).is_lt()
                            })
                            .unwrap_or(frontier.len());
                        frontier.insert(insertion, successor.clone());
                    }
                }
            }
        }

        if by_generation {
            next.sort_by(|left, right| deterministic_identifier_cmp(left, right));
            frontier = next;
        }
    }

    if output.len() == indegree.len() {
        output
    } else {
        let mut fallback: Vec<String> = node_ids().collect();
        fallback.sort_by(|left, right| deterministic_identifier_cmp(left, right));
        fallback
    }
}

#[must_use]
fn incoming<'a>(edges: &'a [WorkingEdge], node: &str) -> impl Iterator<Item = &'a WorkingEdge> {
    edges.iter().reject(move |edge| edge.to != node)
}

#[must_use]
fn build_layers(
    layout: &WorkingLayout,
    order: &[String],
    rank_of: &HashMap<String, usize>,
) -> Vec<Vec<String>> {
    let max_rank = match order
        .iter()
        .reject(|id| {
            !layout
                .nodes
                .get(*id)
                .is_some_and(WorkingNode::is_layout_node)
        })
        .map(|id| match rank_of.get(id).copied() {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => 0,
        })
        .max() {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => 0,
    };
    let mut layers = vec![Vec::new(); ::core::primitive::usize::wrapping_add(max_rank, 1)];

    for id in order {
        if !layout
            .nodes
            .get(id)
            .is_some_and(WorkingNode::is_layout_node)
        {
            continue;
        }

        layers[match rank_of.get(id).copied() {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => 0,
        }].push(id.clone());
    }

    layers
}

#[must_use]
fn lane_aware_layering(
    layout: &WorkingLayout,
    edges: &[WorkingEdge],
    config: SwimlaneConfig,
) -> Layering {
    let order = topo_order(layout, edges, layout.direction == SwimlaneDirection::Lr);
    let mut rank_of: HashMap<String, usize> = HashMap::new();
    let mut next_free: HashMap<String, usize> = HashMap::new();

    for id in &order {
        let node = {
            let optional_node = layout.nodes.get(id);

            match optional_node {
                Some(matched_node) => matched_node,
                ::core::option::Option::None => continue,
            }
        };

        if node.is_group() {
            continue;
        }

        let lane = node.top_lane_id.clone().unwrap_or_else(|| node.id.clone());
        let mut base = 0;

        for edge in incoming(edges, id) {
            let predecessor_rank = match rank_of.get(&edge.from).copied() {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => 0,
            };
            let predecessor_lane = layout.top_lane_of(&edge.from).unwrap_or(edge.from.as_str());
            let weight = if config.ignore_cross_lane_edges && predecessor_lane != lane {
                0
            } else {
                1
            };
            base = base.max(::core::primitive::usize::wrapping_add(predecessor_rank, weight));
        }

        let layer = base.max(match next_free.get(&lane).copied() {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => 0,
        });
        rank_of.insert(id.clone(), layer);
        next_free.insert(lane, ::core::primitive::usize::wrapping_add(layer, 1));
    }

    let layers = build_layers(layout, &order, &rank_of);
    Layering {
        layers,
        rank_of,
        dummy: HashSet::new(),
    }
}

#[must_use]
fn gravity_layering(
    layout: &WorkingLayout,
    edges: &[WorkingEdge],
    config: SwimlaneConfig,
) -> Layering {
    let order = topo_order(layout, edges, false);
    let mut rank_of: HashMap<String, usize> = HashMap::new();

    for id in &order {
        let node = {
            let optional_node = layout.nodes.get(id);

            match optional_node {
                Some(matched_node) => matched_node,
                ::core::option::Option::None => continue,
            }
        };

        if node.is_group() {
            continue;
        }

        let predecessors: Vec<&WorkingEdge> = incoming(edges, id).collect();
        let rank = if predecessors.is_empty() {
            0
        } else if predecessors.len() == 1 {
            let edge = predecessors[0];
            let source_lane = layout.top_lane_of(&edge.from);
            let target_lane = layout.top_lane_of(id);

            if source_lane != target_lane {
                match rank_of.get(&edge.from).copied() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0,
                }
            } else {
                ::core::primitive::usize::wrapping_add(match rank_of.get(&edge.from).copied() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0,
                } , 1)
            }
        } else {
            match predecessors
                .iter()
                .map(|edge| ::core::primitive::usize::wrapping_add(match rank_of.get(&edge.from).copied() {
                    ::core::option::Option::Some(option_value) => option_value,
                    ::core::option::Option::None => 0,
                } , 1))
                .max() {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => 0,
            }
        };
        rank_of.insert(id.clone(), rank);
    }


    let mut predecessors: HashMap<String, Vec<String>> = HashMap::new();
    let mut successors: HashMap<String, Vec<String>> = HashMap::new();

    for id in layout.nodes.keys() {
        predecessors.insert(id.clone(), Vec::new());
        successors.insert(id.clone(), Vec::new());
    }

    for edge in edges {
        predecessors
            .entry(edge.to.clone())
            .or_default()
            .push(edge.from.clone());
        successors
            .entry(edge.from.clone())
            .or_default()
            .push(edge.to.clone());
    }

    for _ in 0..8 {
        let mut changed = false;

        for traversal in [order.clone(), order.iter().rev().cloned().collect()] {
            'over_id_3: for id in traversal {
                if layout.nodes.get(&id).is_some_and(WorkingNode::is_group) {
                    continue 'over_id_3;
                }

                let preds = predecessors.get(&id).map(Vec::as_slice).unwrap_or(&[]);
                let succs = successors.get(&id).map(Vec::as_slice).unwrap_or(&[]);

                if preds.is_empty() && succs.is_empty() {
                    continue 'over_id_3;
                }

                let lower = match preds
                    .iter()
                    .map(|pred| ::core::primitive::usize::wrapping_add(match rank_of.get(pred).copied() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0,
                    } , 1))
                    .max() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0,
                };
                let upper = succs
                    .iter()
                    .flat_map(|succ| {
                        rank_of
                            .get(succ)
                            .copied()
                            .map(|rank| rank.within_limits_subtract(1))
                    })
                    .min();
                let pred_average = match preds {
                    [] => {
                        (match rank_of.get(&id).copied() {
                            ::core::option::Option::Some(option_value) => option_value,
                            ::core::option::Option::None => 0,
                        }) as f64
                    },
                    [_, ..] => {
                        preds
                            .iter()
                            .map(|pred| (match rank_of.get(pred).copied() {
                                ::core::option::Option::Some(option_value) => option_value,
                                ::core::option::Option::None => 0,
                            }) as f64 + 1.0)
                            .sum::<f64>()
                            / preds.len() as f64
                    },
                };
                let succ_average = match succs {
                    [] => {
                        (match rank_of.get(&id).copied() {
                            ::core::option::Option::Some(option_value) => option_value,
                            ::core::option::Option::None => 0,
                        }) as f64
                    },
                    [_, ..] => {
                        succs
                            .iter()
                            .map(|succ| (match rank_of.get(succ).copied() {
                                ::core::option::Option::Some(option_value) => option_value,
                                ::core::option::Option::None => 0,
                            }) as f64 - 1.0)
                            .sum::<f64>()
                            / succs.len() as f64
                    },
                };
                let desired = ((pred_average + succ_average) / 2.0).round().max(0.0) as usize;
                let next = upper.map_or(desired.max(lower), |upper_2| {
                    desired.clamp(lower, upper_2.max(lower))
                });

                if rank_of.insert(id.clone(), next) != Some(next) {
                    changed = true;
                }
            }
        }

        if !changed {
            break;
        }
    }

    if config.optimize_ranks_by_crossings {
        optimize_ranks_by_crossings(layout, edges, &order, &mut rank_of);
    }

    let layers = build_layers(layout, &order, &rank_of);
    Layering {
        layers,
        rank_of,
        dummy: HashSet::new(),
    }
}

#[must_use]
fn rank_crossing_score(
    layout: &WorkingLayout,
    edges: &[WorkingEdge],
    order: &[String],
    rank_of: &HashMap<String, usize>,
) -> usize {
    let layers = build_layers(layout, order, rank_of);
    let mut score = 0;

    for index in 0..layers.len().within_limits_subtract(1) {
        let upper_index: HashMap<&str, usize> = layers[index]
            .iter()
            .enumerate()
            .map(|(position, id)| (id.as_str(), position))
            .collect();
        let lower_index: HashMap<&str, usize> = layers[index.wrapping_add(1)]
            .iter()
            .enumerate()
            .map(|(position, id)| (id.as_str(), position))
            .collect();
        let mut pairs: Vec<(usize, usize)> = edges
            .iter()
            .flat_map(|edge| {
                Some((
                    *upper_index.get(edge.from.as_str())?,
                    *lower_index.get(edge.to.as_str())?,
                ))
            })
            .collect();
        pairs.sort_unstable();

        for left in 0..pairs.len() {
            for right in left.wrapping_add(1)..pairs.len() {
                match (usize::from(pairs[left].1 > pairs[right].1), &mut score) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
            }
        }
    }

    score
}

fn optimize_ranks_by_crossings(
    layout: &WorkingLayout,
    edges: &[WorkingEdge],
    order: &[String],
    rank_of: &mut HashMap<String, usize>,
) {
    let mut best = rank_crossing_score(layout, edges, order, rank_of);

    for _ in 0..4 {
        let mut changed = false;
        let mut nodes: Vec<String> = layout
            .nodes
            .values()
            .reject(|node| !node.is_layout_node())
            .map(|node| node.id.clone())
            .collect();
        nodes.sort_by(|left, right| {
            match rank_of
                .get(right)
                .copied() {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => 0,
            }
                .cmp(&(match rank_of.get(left).copied() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0,
                }))
                .then_with(|| deterministic_identifier_cmp(left, right))
        });

        'over_id_2: for id in nodes {
            let current = match rank_of.get(&id).copied() {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => 0,
            };

            match current {
                0 => {
                    continue 'over_id_2;
                },
                _ => {},
            }

            let lower = match incoming(edges, &id)
                .map(|edge| ::core::primitive::usize::wrapping_add(match rank_of.get(&edge.from).copied() {
                    ::core::option::Option::Some(option_value) => option_value,
                    ::core::option::Option::None => 0,
                } , 1))
                .max() {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => 0,
            };

            if lower >= current {
                continue 'over_id_2;
            }

            rank_of.insert(id.clone(), lower);
            let candidate = rank_crossing_score(layout, edges, order, rank_of);

            if candidate < best {
                best = candidate;
                changed = true;
            } else {
                rank_of.insert(id, current);
            }
        }

        if !changed {
            break;
        }
    }
}

fn make_proper_layering(
    layout: &mut WorkingLayout,
    mut layering: Layering,
    edges: &[WorkingEdge],
) -> (Layering, Vec<ProperEdge>) {
    let mut sorted = edges.to_vec();
    sorted.sort_by(|a, b| {
        deterministic_identifier_cmp(&a.id, &b.id)
            .then_with(|| deterministic_identifier_cmp(&a.from, &b.from))
            .then_with(|| deterministic_identifier_cmp(&a.to, &b.to))
    });
    let mut proper_edges = Vec::new();
    let mut dummy_sequence = 0;

    for edge in sorted {
        let source_rank = match layering.rank_of.get(&edge.from).copied() {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => 0,
        };
        let target_rank = match layering.rank_of.get(&edge.to).copied() {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => 0,
        };

        if target_rank <= ::core::primitive::usize::wrapping_add(source_rank, 1) {
            proper_edges.push(ProperEdge {
                chain_id: edge.id.clone(),
                from: edge.from.clone(),
                to: edge.to.clone(),
                ref_from: edge.from,
                ref_to: edge.to,
            });
            continue;
        }

        let mut previous = edge.from.clone();
        let ref_from = edge.from.clone();
        let ref_to = edge.to.clone();

        for rank in ::core::primitive::usize::wrapping_add(source_rank, 1)..target_rank {
            let id = format!("placeholder-{dummy_sequence}");
            dummy_sequence = ::core::primitive::i32::wrapping_add(dummy_sequence, 1);
            layout.nodes.insert(
                id.clone(),
                WorkingNode {
                    id: id.clone(),
                    label: String::new(),
                    label_type: "text".to_string(),
                    shape: "rect".to_string(),
                    kind: WorkingNodeKind::Dummy,
                    producer_lane_role: None,
                    parent_id: None,
                    top_lane_id: None,
                    requested_dir: None,
                    padding: 0.0,
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 0.0,
                    label_width: 0.0,
                    label_height: 0.0,
                    layer: rank,
                    order: 0,
                    content_top: None,
                    title_rect: None,
                },
            );

            while layering.layers.len() <= rank {
                layering.layers.push(Vec::new());
            }

            layering.layers[rank].push(id.clone());
            layering.rank_of.insert(id.clone(), rank);
            layering.dummy.insert(id.clone());
            proper_edges.push(ProperEdge {
                chain_id: edge.id.clone(),
                from: previous,
                to: id.clone(),
                ref_from: ref_from.clone(),
                ref_to: ref_to.clone(),
            });
            previous = id;
        }

        proper_edges.push(ProperEdge {
            chain_id: edge.id,
            from: previous,
            to: edge.to,
            ref_from,
            ref_to,
        });
    }

    (layering, proper_edges)
}

#[must_use]
fn median(mut values: Vec<usize>) -> f64 {
    if values.is_empty() {
        return f64::INFINITY;
    }

    values.sort_unstable();

    if values.len().wrapping_rem(2) == 1 {
        values[values.len().wrapping_div(2)] as f64
    } else {
        ::core::primitive::usize::wrapping_add(values[values.len().wrapping_div(2).wrapping_sub(1)], values[values.len().wrapping_div(2)]) as f64 / 2.0
    }
}

#[must_use]
fn barycenter(values: &[usize]) -> f64 {
    match values {
        [] => {
            f64::INFINITY
        },
        [_, ..] => {
            values.iter().sum::<usize>() as f64 / values.len() as f64
        },
    }
}

#[must_use]
fn crossings_between(upper: &[String], lower: &[String], edges: &[ProperEdge]) -> usize {
    let upper_index: HashMap<&str, usize> = upper
        .iter()
        .enumerate()
        .map(|(index, id)| (id.as_str(), index))
        .collect();
    let lower_index: HashMap<&str, usize> = lower
        .iter()
        .enumerate()
        .map(|(index, id)| (id.as_str(), index))
        .collect();
    let mut pairs: Vec<(usize, usize)> = edges
        .iter()
        .flat_map(|edge| {
            Some((
                *upper_index.get(edge.from.as_str())?,
                *lower_index.get(edge.to.as_str())?,
            ))
        })
        .collect();
    pairs.sort_unstable();
    let mut crossings = 0;

    for left in 0..pairs.len() {
        for right in left.wrapping_add(1)..pairs.len() {
            if pairs[left].1 > pairs[right].1 {
                crossings = ::core::primitive::usize::wrapping_add(crossings, 1);
            }
        }
    }

    crossings
}

#[must_use]
fn reorder_layer(
    layout: &WorkingLayout,
    fixed: &[String],
    target: &[String],
    edges: &[ProperEdge],
    downward: bool,
) -> Vec<String> {
    let fixed_index: HashMap<&str, usize> = fixed
        .iter()
        .enumerate()
        .map(|(index, id)| (id.as_str(), index))
        .collect();
    let current_index: HashMap<&str, usize> = target
        .iter()
        .enumerate()
        .map(|(index, id)| (id.as_str(), index))
        .collect();
    let mut neighbors: HashMap<&str, Vec<usize>> =
        target.iter().map(|id| (id.as_str(), Vec::new())).collect();

    for edge in edges {
        let (fixed_id, target_id) = if downward {
            (edge.from.as_str(), edge.to.as_str())
        } else {
            (edge.to.as_str(), edge.from.as_str())
        };

        {
            match (fixed_index.get(fixed_id), neighbors.get_mut(target_id)) {
                (Some(&position), Some(bucket)) => {
                    bucket.push(position);
                },
                (::core::option::Option::None, _) | (_, ::core::option::Option::None) => {},
            };
        }
    }

    let mut by_lane: HashMap<Option<&str>, Vec<String>> = HashMap::new();

    for id in target {
        by_lane
            .entry(layout.top_lane_of(id))
            .or_default()
            .push(id.clone());
    }

    let sort_bucket = |bucket: &mut Vec<String>| {
        bucket.sort_by(|a, b| {
            let score_a = median(match neighbors.get(a.as_str()).cloned() {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => ::std::vec::Vec::new(),
            });
            let score_b = median(match neighbors.get(b.as_str()).cloned() {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => ::std::vec::Vec::new(),
            });
            match score_a
                .partial_cmp(&score_b) {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => Ordering::Equal,
            }
                .then_with(|| {
                    current_index
                        .get(a.as_str())
                        .cmp(&current_index.get(b.as_str()))
                })
                .then_with(|| deterministic_identifier_cmp(a, b))
        });
    };

    let mut output = Vec::with_capacity(target.len());

    for lane in &layout.top_lane_order {
        {
            match by_lane.remove(&Some(lane.as_str())) {
                Some(mut bucket) => {
                    sort_bucket(&mut bucket);
                    output.extend(bucket);
                },
                ::core::option::Option::None => {},
            };
        }
    }

    match by_lane.remove(&None) {
        Some(mut bucket) => {
            sort_bucket(&mut bucket);

            for id in bucket {
                let score = barycenter(neighbors.get(id.as_str()).map(Vec::as_slice).unwrap_or(&[]));
                let insertion = if score.is_finite() {
                    output
                        .iter()
                        .position(|placed| {
                            score
                                < barycenter(
                                    neighbors
                                        .get(placed.as_str())
                                        .map(Vec::as_slice)
                                        .unwrap_or(&[]),
                                )
                        })
                        .unwrap_or(output.len())
                } else {
                    output.len()
                };
                output.insert(insertion, id);
            }
        },
        ::core::option::Option::None => {},
    }

    let mut remaining: Vec<Vec<String>> = by_lane.into_values().collect();
    remaining.sort_by(|a, b| {
        a.first()
            .zip(b.first())
            .map_or(Ordering::Equal, |(left, right)| {
                deterministic_identifier_cmp(left, right)
            })
    });

    for mut bucket in remaining {
        sort_bucket(&mut bucket);
        output.extend(bucket);
    }

    output
}

fn transpose_improve(
    layout: &WorkingLayout,
    fixed: &[String],
    current: &mut [String],
    other: Option<&[String]>,
    edges: &[ProperEdge],
    fixed_is_upper: bool,
) {
    let score = |order: &[String]| {
        let fixed_score = if fixed_is_upper {
            crossings_between(fixed, order, edges)
        } else {
            crossings_between(order, fixed, edges)
        };
        let other_score = other.map_or(0, |other_2| {
            if fixed_is_upper {
                crossings_between(order, other_2, edges)
            } else {
                crossings_between(other_2, order, edges)
            }
        });
        ::core::primitive::usize::wrapping_add(fixed_score, other_score)
    };
    let mut best = score(current);
    let mut improved = true;

    while improved {
        improved = false;

        'over_index_2: for index in 0..current.len().within_limits_subtract(1) {
            if layout.top_lane_of(&current[index]) != layout.top_lane_of(&current[index.wrapping_add(1)]) {
                continue 'over_index_2;
            }

            current.swap(index, index.wrapping_add(1));
            let candidate = score(current);

            if candidate < best {
                best = candidate;
                improved = true;
            } else {
                current.swap(index, index.wrapping_add(1));
            }
        }
    }
}

#[must_use]
fn order_layers(
    layout: &WorkingLayout,
    mut layers: Vec<Vec<String>>,
    edges: &[ProperEdge],
) -> Vec<Vec<String>> {
    for _ in 0..3 {
        for index in 1..layers.len() {
            let reordered = reorder_layer(layout, &layers[index.wrapping_sub(1)], &layers[index], edges, true);
            layers[index] = reordered;
            let fixed = layers[index.wrapping_sub(1)].clone();
            let other = layers.get(index.wrapping_add(1)).cloned();
            transpose_improve(
                layout,
                &fixed,
                &mut layers[index],
                other.as_deref(),
                edges,
                true,
            );
        }

        for index in (0..layers.len().within_limits_subtract(1)).rev() {
            let reordered = reorder_layer(layout, &layers[::core::primitive::usize::wrapping_add(index, 1)], &layers[index], edges, false);
            layers[index] = reordered;
            let fixed = layers[::core::primitive::usize::wrapping_add(index, 1)].clone();
            let other = index
                .checked_sub(1)
                .and_then(|other| layers.get(other))
                .cloned();
            transpose_improve(
                layout,
                &fixed,
                &mut layers[index],
                other.as_deref(),
                edges,
                false,
            );
        }
    }

    layers
}

fn assign_coordinates(
    layout: &mut WorkingLayout,
    layers: &[Vec<String>],
    edges: &[ProperEdge],
    config: SwimlaneConfig,
) {
    let is_horizontal = matches!(
        layout.direction,
        SwimlaneDirection::Lr | SwimlaneDirection::Rl
    );
    let mut layer_heights: Vec<f64> = layers
        .iter()
        .map(|layer| {
            layer
                .iter()
                .flat_map(|id| layout.nodes.get(id))
                .map(|node| node.height)
                .fold(0.0, f64::max)
        })
        .collect();
    let mut extra_gaps = vec![0.0; layers.len()];
    let mut used_lanes = HashSet::new();
    let mut has_null_lane = false;

    for id in layers.iter().flatten() {
        if let Some(lane) = layout.top_lane_of(id) {
            used_lanes.insert(lane.to_string());
        } else {
            has_null_lane = true;
        }
    }

    let mut lane_columns: Vec<Option<String>> = Vec::new();

    if has_null_lane {
        lane_columns.push(None);
    }

    lane_columns.extend(
        layout
            .top_lane_order
            .iter()
            .reject(|lane| !used_lanes.contains(*lane))
            .cloned()
            .map(Some),
    );
    let label_placement = labels::LabelPlacement::new(layout, layers, &lane_columns);
    label_placement.reserve_flow(layout, &mut layer_heights, &mut extra_gaps);

    if is_horizontal {
        for index in 0..layers.len().within_limits_subtract(1) {
            let max_width = |layer: &[String]| {
                layer
                    .iter()
                    .flat_map(|id| layout.nodes.get(id))
                    .map(|node| node.width)
                    .fold(0.0, f64::max)
            };
            let normal = layer_heights[index] / 2.0 + layer_heights[index.wrapping_add(1)] / 2.0;
            let required = (max_width(&layers[index]) + max_width(&layers[index.wrapping_add(1)])) / 2.0;
            extra_gaps[index] += (required - normal - config.layer_gap).max(0.0);
        }
    }

    let mut lane_width: HashMap<Option<String>, f64> = HashMap::new();

    for layer in layers {
        let mut by_lane: HashMap<Option<String>, Vec<&WorkingNode>> = HashMap::new();

        'over_id_2: for id in layer {
            let node = {
                let optional_node = layout.nodes.get(id);

                match optional_node {
                    Some(matched_node) => matched_node,
                    ::core::option::Option::None => continue 'over_id_2,
                }
            };

            by_lane
                .entry(node.top_lane_id.clone())
                .or_default()
                .push(node);
        }

        for (lane, nodes) in by_lane {
            let width = nodes.iter().map(|node| node.width).sum::<f64>()
                + config.node_gap * nodes.len().within_limits_subtract(1) as f64;
            lane_width
                .entry(lane)
                .and_modify(|current| *current = current.max(width))
                .or_insert(width);
        }
    }

    label_placement.reserve_lanes(layout, config.node_gap, &mut lane_width);
    let widths: Vec<f64> = lane_columns
        .iter()
        .map(|lane| match lane_width.get(lane).copied() {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => 0.0,
        })
        .collect();
    let lane_gap = config.node_gap * 2.0;
    let total_width =
        widths.iter().sum::<f64>() + lane_gap * lane_columns.len().within_limits_subtract(1) as f64;
    let mut cursor = -total_width / 2.0;
    let mut lane_centers = HashMap::new();

    for (index, lane) in lane_columns.iter().enumerate() {
        lane_centers.insert(lane.clone(), cursor + widths[index] / 2.0);
        cursor += widths[index];

        if index.wrapping_add(1) < lane_columns.len() {
            cursor += lane_gap;
        }
    }

    let mut y_offset = 0.0;
    let mut gap_centers = Vec::with_capacity(layers.len());

    for (layer_index, layer) in layers.iter().enumerate() {
        let layer_height = layer_heights[layer_index];
        let mut by_lane: HashMap<Option<String>, Vec<String>> = HashMap::new();

        for id in layer {
            let lane = layout
                .nodes
                .get(id)
                .and_then(|node| node.top_lane_id.clone());
            by_lane.entry(lane).or_default().push(id.clone());
        }

        'over_lane_2: for lane in &lane_columns {
            let ids = match by_lane.get(lane).cloned() {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => ::std::vec::Vec::new(),
            };

            let center = {
                let optional_center = lane_centers.get(lane).copied();

                match optional_center {
                    Some(matched_center) => matched_center,
                    ::core::option::Option::None => continue 'over_lane_2,
                }
            };

            let width = ids
                .iter()
                .flat_map(|id| layout.nodes.get(id))
                .map(|node| node.width)
                .sum::<f64>()
                + config.node_gap * ids.len().within_limits_subtract(1) as f64;
            let mut x = center - width / 2.0;

            for (order, id) in ids.iter().enumerate() {
                {
                    match layout.nodes.get_mut(id) {
                        Some(node) => {
                            node.x = x + node.width / 2.0;
                            node.y = y_offset + layer_height / 2.0;
                            node.layer = layer_index;
                            node.order = order;
                            x += node.width + config.node_gap;
                        },
                        ::core::option::Option::None => {},
                    };
                }
            }
        }

        let gap = config.layer_gap + extra_gaps[layer_index];
        gap_centers.push(y_offset + layer_height + gap / 2.0);
        y_offset += layer_height + gap;
    }

    label_placement.place(layout, &gap_centers, config.node_gap);

    let mut chains: HashMap<&str, Vec<&ProperEdge>> = HashMap::new();

    for edge in edges {
        chains.entry(&edge.chain_id).or_default().push(edge);
    }

    for chain in chains.values() {
        let first = {
            let optional_first = chain.first();

            match optional_first {
                Some(matched_first) => matched_first,
                ::core::option::Option::None => continue,
            }
        };

        let source = {
            let optional_source = layout.nodes.get(&first.ref_from);

            match optional_source {
                Some(matched_source) => matched_source,
                ::core::option::Option::None => continue,
            }
        };

        let target = {
            let optional_target = layout.nodes.get(&first.ref_to);

            match optional_target {
                Some(matched_target) => matched_target,
                ::core::option::Option::None => continue,
            }
        };

        let midpoint = ((source.x + target.x) / 2.0).round();
        let mut involved = HashSet::new();

        for edge in chain {
            involved.insert(edge.from.clone());
            involved.insert(edge.to.clone());
        }

        for id in involved {
            if let Some(node) = layout.nodes.get_mut(&id)
                && node.kind == WorkingNodeKind::Dummy
            {
                node.x = midpoint;
            }
        }
    }
}

pub(super) fn run(layout: &mut WorkingLayout, config: SwimlaneConfig) -> HashSet<String> {
    if config.automatic_lane_ordering {
        layout.top_lane_order = optimized_lane_order(layout);
    }

    let cycle_result = remove_cycles(layout);
    let layering = if config.ignore_cross_lane_edges {
        lane_aware_layering(layout, &cycle_result.edges, config)
    } else {
        gravity_layering(layout, &cycle_result.edges, config)
    };
    let (proper, proper_edges) = make_proper_layering(layout, layering, &cycle_result.edges);
    let ordered = order_layers(layout, proper.layers, &proper_edges);
    assign_coordinates(layout, &ordered, &proper_edges, config);
    cycle_result.reversed_logical_ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_frontier_refills_only_disconnected_content_slots_in_source_order() {


        let nodes = ["Z", "E", "D", "A", "C", "B", "M", "X", "Y"]
            .into_iter()
            .map(|id| {
                (
                    id.to_string(),
                    WorkingNode {
                        id: id.to_string(),
                        label: id.to_string(),
                        label_type: "text".to_string(),
                        shape: "rect".to_string(),
                        kind: if matches!(id, "B" | "D") {
                            WorkingNodeKind::Group
                        } else {
                            WorkingNodeKind::Content
                        },
                        producer_lane_role: None,
                        parent_id: None,
                        top_lane_id: None,
                        requested_dir: None,
                        padding: 0.0,
                        x: 0.0,
                        y: 0.0,
                        width: 0.0,
                        height: 0.0,
                        label_width: 0.0,
                        label_height: 0.0,
                        layer: 0,
                        order: 0,
                        content_top: None,
                        title_rect: None,
                    },
                )
            })
            .collect();
        let edges = [("C", "Y"), ("E", "X")]
            .into_iter()
            .map(|(from, to)| WorkingEdge {
                id: format!("{from}_{to}"),
                from: from.to_string(),
                to: to.to_string(),
                reference_id: format!("{from}_{to}"),
                label_node_id: None,
                reversed_for_layout: false,
                points: Vec::new(),
            })
            .collect::<Vec<_>>();
        let layout = WorkingLayout {
            direction: SwimlaneDirection::Tb,
            nodes,
            graph_edges: edges.clone(),
            original_edges: edges.clone(),
            top_lane_order: Vec::new(),
        };

        for by_generation in [false, true] {
            assert_eq!(
                topo_order(&layout, &edges, by_generation),
                ["Z", "B", "C", "D", "E", "A", "M", "X", "Y"],
                "by_generation={by_generation}"
            );
        }
    }
}
