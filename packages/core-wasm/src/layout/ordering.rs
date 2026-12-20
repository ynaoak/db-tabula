//! Crossing reduction — the order of tables *along* a layer.
//!
//! Layer assignment decides how far down a table sits; this decides where it
//! sits within that row. The two are independent, and until now the second was
//! not decided at all: tables were placed in alphabetical order, which is
//! stable and predictable but blind to the edges. Two tables referencing the
//! same parent could land at opposite ends of a layer with every edge between
//! them crossing something.
//!
//! This is the median heuristic from Sugiyama's framework: sweep down the
//! layers giving each table the median position of its parents, then sweep back
//! up using its children, and keep whichever ordering crossed least.
//!
//! ## Two deliberate simplifications
//!
//! **No dummy nodes.** The textbook algorithm first splits every edge that
//! spans more than one layer into a chain of placeholder nodes, so that each
//! layer pair only ever sees adjacent edges. That is a larger change — it
//! alters what the renderer receives — so a long edge here is treated as a
//! direct neighbour relation between its two real endpoints. To keep positions
//! comparable across layers of different widths, a neighbour's position enters
//! the median as a **fraction of its layer**, not a raw index.
//!
//! **Crossings are counted per layer *pair*.** Two edges cross, for counting
//! purposes, when they join the same two layers in opposite orders. Edges that
//! span different layer pairs can also cross visually, but placing those
//! honestly needs the dummy nodes above; counting them here would optimise a
//! number that does not match what the sweep can actually change.
//!
//! Both are why this reduces crossings rather than minimising them — which is
//! NP-hard even for two layers, so every practical layout engine is doing the
//! same sort of approximation.

use std::collections::HashMap;

/// Down-then-up passes. The median heuristic converges fast; past about three
/// round trips the ordering stops changing on real schemas, and the best-so-far
/// tracking means extra passes cannot make the result worse — only slower.
const SWEEPS: usize = 4;

/// Order the tables inside every layer so that fewer edges cross.
///
/// `layers[i]` is node `i`'s layer, `edges` are `(from, to)` node-index pairs
/// (direction is irrelevant here — a crossing does not care which end is the
/// child), and `initial_order` seeds each layer, giving the result a
/// deterministic starting point and its tie-break. Pass node indices sorted by
/// table name to keep the output stable across runs.
///
/// Returns one `Vec` of node indices per layer, in the order they should be
/// placed. Every index in `initial_order` appears exactly once.
pub(super) fn order_within_layers(
    layers: &[usize],
    max_layer: usize,
    edges: &[(usize, usize)],
    initial_order: &[usize],
) -> Vec<Vec<usize>> {
    let mut per_layer: Vec<Vec<usize>> = vec![Vec::new(); max_layer + 1];
    for &i in initial_order {
        per_layer[layers[i]].push(i);
    }
    if max_layer == 0 || edges.is_empty() {
        // Nothing spans two layers, so nothing can cross: the seed order is
        // already as good as any, and leaving it untouched keeps a schema
        // without foreign keys in plain alphabetical order.
        return per_layer;
    }

    // Neighbours, split by which side they sit on. A node only ever consults
    // the side that is being held fixed for the current sweep direction.
    let n = layers.len();
    let mut earlier: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut later: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b) in edges {
        // A self-reference, or any edge whose ends share a layer, is drawn
        // within one row and crosses nothing that reordering could fix.
        if layers[a] == layers[b] {
            continue;
        }
        let (up, down) = if layers[a] < layers[b] {
            (a, b)
        } else {
            (b, a)
        };
        later[up].push(down);
        earlier[down].push(up);
    }

    let mut best = per_layer.clone();
    let mut best_crossings = count_crossings(layers, &per_layer, edges);

    // Every node's position as a fraction of its own layer, kept current as
    // layers are reordered. Indexed by node rather than rebuilt per layer:
    // rebuilding it was O(layers × nodes) per sweep, which is what a schema
    // with thousands of long-edge placeholders spends its time on.
    let mut position = vec![0.0_f32; n];
    for row in &per_layer {
        record_positions(row, &mut position);
    }

    for _ in 0..SWEEPS {
        for row in per_layer.iter_mut().skip(1) {
            reorder_layer(row, &earlier, &mut position);
        }
        for row in per_layer.iter_mut().rev().skip(1) {
            reorder_layer(row, &later, &mut position);
        }
        let crossings = count_crossings(layers, &per_layer, edges);
        if crossings < best_crossings {
            best_crossings = crossings;
            best = per_layer.clone();
        }
        if best_crossings == 0 {
            break;
        }
    }
    best
}

/// Reorder one layer by the median position of each node's neighbours in
/// `reference` (the side being held fixed), then record the new positions.
///
/// A node with no neighbour there keeps its own position as its key, so it
/// stays where it is instead of being swept to one end — the classic failure
/// mode of a plain barycenter pass, which would bunch every unconnected table
/// at position zero.
fn reorder_layer(row: &mut Vec<usize>, reference: &[Vec<usize>], position: &mut [f32]) {
    let mut keyed: Vec<(f32, usize, usize)> = row
        .iter()
        .enumerate()
        .map(|(slot, &node)| {
            let key = median(&reference[node], position).unwrap_or(position[node]);
            (key, slot, node)
        })
        .collect();
    // Sorting on (key, current slot) makes the pass stable without relying on
    // sort_by's stability guarantee, and keeps ties in seed order.
    keyed.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    *row = keyed.into_iter().map(|(_, _, node)| node).collect();
    record_positions(row, position);
}

/// Store each node's position as a fraction of its layer, so that a median
/// can mix neighbours from layers of very different widths.
fn record_positions(row: &[usize], position: &mut [f32]) {
    let len = row.len() as f32;
    for (slot, &node) in row.iter().enumerate() {
        position[node] = (slot as f32 + 0.5) / len;
    }
}

/// Median of the neighbours' fractional positions, or `None` when there are
/// none. An even count averages the middle two, which is what keeps a node with
/// two parents centred between them rather than biased to one.
fn median(neighbours: &[usize], position: &[f32]) -> Option<f32> {
    let mut values: Vec<f32> = neighbours.iter().map(|&n| position[n]).collect();
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = values.len() / 2;
    Some(if values.len() % 2 == 1 {
        values[mid]
    } else {
        (values[mid - 1] + values[mid]) / 2.0
    })
}

/// Count crossings between edges that join the same two layers.
///
/// Two such edges cross exactly when their endpoints are in opposite orders at
/// the two ends — an inversion. Quadratic in the number of edges sharing a
/// layer pair, which even for a hub table referenced by everything is a few
/// tens of thousands of comparisons per pass.
fn count_crossings(layers: &[usize], per_layer: &[Vec<usize>], edges: &[(usize, usize)]) -> usize {
    let mut slot: Vec<Option<usize>> = vec![None; layers.len()];
    for row in per_layer {
        for (i, &node) in row.iter().enumerate() {
            slot[node] = Some(i);
        }
    }

    // Group by the (upper, lower) layer pair each edge joins, normalised so
    // both ends are read in the same direction.
    let mut groups: HashMap<(usize, usize), Vec<(usize, usize)>> = HashMap::new();
    for &(a, b) in edges {
        if layers[a] == layers[b] {
            continue;
        }
        let (up, down) = if layers[a] < layers[b] {
            (a, b)
        } else {
            (b, a)
        };
        let (Some(su), Some(sd)) = (slot[up], slot[down]) else {
            continue;
        };
        groups
            .entry((layers[up], layers[down]))
            .or_default()
            .push((su, sd));
    }

    let mut total = 0;
    for ends in groups.values() {
        for (i, &(u1, d1)) in ends.iter().enumerate() {
            for &(u2, d2) in &ends[i + 1..] {
                if (u1 < u2 && d1 > d2) || (u1 > u2 && d1 < d2) {
                    total += 1;
                }
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `layers` for a two-layer graph: `parents` nodes on top, then children.
    fn two_layers(parents: usize, children: usize) -> Vec<usize> {
        let mut l = vec![0; parents];
        l.extend(std::iter::repeat_n(1, children));
        l
    }

    fn seed(n: usize) -> Vec<usize> {
        (0..n).collect()
    }

    #[test]
    fn a_crossed_pair_is_untangled() {
        // 0,1 on top; 2,3 below. 2→1 and 3→0 cross in index order.
        let layers = two_layers(2, 2);
        let edges = [(2, 1), (3, 0)];
        assert_eq!(
            count_crossings(&layers, &[vec![0, 1], vec![2, 3]], &edges),
            1
        );

        let out = order_within_layers(&layers, 1, &edges, &seed(4));
        assert_eq!(count_crossings(&layers, &out, &edges), 0);
    }

    #[test]
    fn a_fully_reversed_layer_is_fully_untangled() {
        // Eight children referencing eight parents in exactly reverse order:
        // every pair of edges crosses, so the seed is the worst case.
        const N: usize = 8;
        let layers = two_layers(N, N);
        let edges: Vec<(usize, usize)> = (0..N).map(|i| (N + i, N - 1 - i)).collect();
        let seeded: Vec<Vec<usize>> = vec![(0..N).collect(), (N..2 * N).collect()];
        assert_eq!(
            count_crossings(&layers, &seeded, &edges),
            N * (N - 1) / 2,
            "every pair should cross before ordering"
        );

        let out = order_within_layers(&layers, 1, &edges, &seed(2 * N));
        assert_eq!(count_crossings(&layers, &out, &edges), 0);
    }

    #[test]
    fn every_node_survives_exactly_once() {
        let layers = two_layers(3, 4);
        let edges = [(3, 2), (4, 0), (5, 1), (6, 2)];
        let out = order_within_layers(&layers, 1, &edges, &seed(7));

        let mut all: Vec<usize> = out.iter().flatten().copied().collect();
        all.sort_unstable();
        assert_eq!(all, seed(7), "no node may be dropped or duplicated");
        for (layer, row) in out.iter().enumerate() {
            assert!(row.iter().all(|&n| layers[n] == layer));
        }
    }

    #[test]
    fn without_edges_the_seed_order_is_kept() {
        // Nothing can cross, so a schema with no foreign keys must stay in the
        // plain alphabetical order the caller seeded.
        let layers = two_layers(3, 0);
        let out = order_within_layers(&layers, 0, &[], &seed(3));
        assert_eq!(out, vec![vec![0, 1, 2]]);
    }

    #[test]
    fn an_unconnected_node_keeps_its_place() {
        // Parents 0,1 over children 2,3,4. Edges 2→1 and 4→0 cross; node 3
        // references nothing. Having no median of its own, it must hold the
        // middle slot the seed gave it — neither swept to an end (what a plain
        // barycenter pass does with a zero score) nor blocking the untangling.
        let layers = two_layers(2, 3);
        let edges = [(2, 1), (4, 0)];
        let out = order_within_layers(&layers, 1, &edges, &seed(5));
        assert_eq!(
            out[1].iter().position(|&n| n == 3),
            Some(1),
            "the unconnected node should stay in the middle: {:?}",
            out[1]
        );
        assert_eq!(count_crossings(&layers, &out, &edges), 0);
    }

    #[test]
    fn a_self_reference_is_ignored() {
        let layers = two_layers(2, 1);
        // (0,0) is a self-reference and (0,1) joins two nodes in one layer:
        // neither can be fixed by reordering, and neither may panic.
        let edges = [(0, 0), (0, 1), (2, 1)];
        let out = order_within_layers(&layers, 1, &edges, &seed(3));
        assert_eq!(out.iter().flatten().count(), 3);
    }

    /// Deterministic xorshift, so the "realistic" graph below is the same
    /// every run and a regression is a regression, not a reroll.
    fn xorshift(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    #[test]
    fn a_realistic_graph_loses_most_of_its_crossings() {
        // 60 tables over 6 layers with 140 references drawn at random — the
        // shape of a real schema, where the alphabetical seed has no reason to
        // line anything up.
        const TABLES: usize = 60;
        const LAYERS: usize = 6;
        let per = TABLES / LAYERS;
        let layers: Vec<usize> = (0..TABLES).map(|i| i / per).collect();

        let mut rng = 0x2545_F491_4F6C_DD1D_u64;
        let mut edges = Vec::new();
        while edges.len() < 140 {
            let a = (xorshift(&mut rng) % TABLES as u64) as usize;
            let b = (xorshift(&mut rng) % TABLES as u64) as usize;
            if layers[a] != layers[b] {
                edges.push((a, b));
            }
        }

        let mut seeded: Vec<Vec<usize>> = vec![Vec::new(); LAYERS];
        for i in 0..TABLES {
            seeded[layers[i]].push(i);
        }
        let before = count_crossings(&layers, &seeded, &edges);
        let out = order_within_layers(&layers, LAYERS - 1, &edges, &seed(TABLES));
        let after = count_crossings(&layers, &out, &edges);

        assert!(
            after * 2 < before,
            "expected the sweep to remove most crossings, got {before} → {after}"
        );
    }

    #[test]
    fn the_result_is_deterministic() {
        let layers = two_layers(4, 4);
        let edges = [(4, 3), (5, 1), (6, 0), (7, 2), (4, 0)];
        let first = order_within_layers(&layers, 1, &edges, &seed(8));
        for _ in 0..5 {
            assert_eq!(order_within_layers(&layers, 1, &edges, &seed(8)), first);
        }
    }

    #[test]
    fn ordering_never_returns_a_worse_arrangement_than_the_seed() {
        // The sweep keeps the best it has seen, so the result can only match or
        // beat the order it started from.
        let layers = two_layers(5, 5);
        let edges = [(5, 4), (6, 2), (7, 0), (8, 3), (9, 1), (7, 4)];
        let seeded: Vec<Vec<usize>> = vec![(0..5).collect(), (5..10).collect()];
        let before = count_crossings(&layers, &seeded, &edges);
        let after = count_crossings(
            &layers,
            &order_within_layers(&layers, 1, &edges, &seed(10)),
            &edges,
        );
        assert!(
            after <= before,
            "{after} crossings must not exceed {before}"
        );
    }
}
