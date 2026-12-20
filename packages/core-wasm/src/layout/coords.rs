//! Coordinate assignment — where along its layer each node sits.
//!
//! Layering decides the row, ordering decides the sequence within it; this
//! decides the actual position. Until now that was "pack from the left": the
//! first table in a layer sat at the start whatever it connected to, so a
//! child was rarely under its parent and every edge leaned.
//!
//! Here each node is pulled toward the median of its neighbours in the
//! adjacent layer, sweeping down and up a few times. Within a layer the
//! ordering is fixed and neighbours must keep a minimum separation, so the
//! pull is a constrained least-squares problem:
//!
//! ```text
//! minimise   Σ wᵢ (xᵢ − dᵢ)²        dᵢ = where node i would like to be
//! subject to xᵢ₊₁ − xᵢ ≥ sᵢ          sᵢ = half widths + gap
//! ```
//!
//! Substituting yᵢ = xᵢ − Σⱼ<ᵢ sⱼ turns the separations into plain ordering,
//! yᵢ ≤ yᵢ₊₁, which is isotonic regression — solved exactly, in one linear
//! pass, by pool-adjacent-violators. So each layer gets the *best* positions
//! for its targets rather than an approximation of them, and the whole thing
//! is deterministic.
//!
//! Placeholder (dummy) nodes on long edges weigh more than tables, so a long
//! edge runs straight and the tables move aside for it rather than the other
//! way round. A node with no neighbour on the side being consulted weighs
//! little and asks to stay where it is, so it yields to the nodes that do have
//! somewhere to be.

/// One thing to position along a layer.
#[derive(Debug, Clone, Copy)]
pub(super) struct Item {
    /// Extent along the layer axis; zero for a placeholder.
    pub size: f32,
    /// A placeholder on a long edge rather than a table.
    pub dummy: bool,
}

/// Down-then-up passes before the final balancing pass. Each pass solves its
/// layers exactly, so this converges quickly; the count only bounds the work.
const SWEEPS: usize = 6;

const TABLE_WEIGHT: f32 = 1.0;
/// Long edges stay straight: a placeholder outweighs a table four to one.
const DUMMY_WEIGHT: f32 = 4.0;
/// A node with no neighbour to aim for barely resists being moved.
const IDLE_WEIGHT: f32 = 0.25;

/// Centre of every item along its layer axis, with the leftmost edge of the
/// whole drawing at zero.
///
/// `order` is the per-layer sequence (from crossing reduction), `upper` and
/// `lower` each item's neighbours in the layer before and after it.
pub(super) fn assign(
    items: &[Item],
    order: &[Vec<usize>],
    upper: &[Vec<usize>],
    lower: &[Vec<usize>],
    gap: f32,
) -> Vec<f32> {
    let mut centre = vec![0.0_f32; items.len()];
    // Seed: each layer packed tight from zero, in its fixed order.
    for row in order {
        for (k, &node) in row.iter().enumerate() {
            centre[node] = match k {
                0 => items[node].size / 2.0,
                _ => centre[row[k - 1]] + separation(items, row[k - 1], node, gap),
            };
        }
    }

    let none: Vec<Vec<usize>> = vec![Vec::new(); items.len()];
    for _ in 0..SWEEPS {
        for row in order.iter().skip(1) {
            settle(items, row, &[upper, &none], gap, &mut centre);
        }
        for row in order.iter().rev().skip(1) {
            settle(items, row, &[lower, &none], gap, &mut centre);
        }
    }
    // A last pass looking both ways, so a node between a parent and a child
    // ends up between them instead of wherever the final sweep left it.
    for row in order {
        settle(items, row, &[upper, lower], gap, &mut centre);
    }

    let left = items
        .iter()
        .zip(&centre)
        .map(|(item, c)| c - item.size / 2.0)
        .fold(f32::INFINITY, f32::min);
    if left.is_finite() {
        for c in &mut centre {
            *c -= left;
        }
    }
    centre
}

/// The minimum centre-to-centre distance between two neighbours in a layer.
///
/// Tables keep the full gap. A placeholder is only a line, so its channel can
/// be narrower — half the gap beside a table, a quarter beside another line —
/// which stops a bundle of long edges from spreading a layer wider than its
/// tables need.
fn separation(items: &[Item], a: usize, b: usize, gap: f32) -> f32 {
    let g = match (items[a].dummy, items[b].dummy) {
        (false, false) => gap,
        (true, true) => gap / 4.0,
        _ => gap / 2.0,
    };
    (items[a].size + items[b].size) / 2.0 + g
}

/// Move one layer's nodes as close to their neighbours' median as the
/// ordering and separations allow.
fn settle(items: &[Item], row: &[usize], sides: &[&[Vec<usize>]; 2], gap: f32, centre: &mut [f32]) {
    if row.is_empty() {
        return;
    }
    let mut desired = Vec::with_capacity(row.len());
    let mut weight = Vec::with_capacity(row.len());
    for &node in row {
        let mut seen: Vec<f32> = sides
            .iter()
            .flat_map(|side| side[node].iter().map(|&n| centre[n]))
            .collect();
        match median(&mut seen) {
            Some(target) => {
                desired.push(target);
                weight.push(if items[node].dummy {
                    DUMMY_WEIGHT
                } else {
                    TABLE_WEIGHT
                });
            }
            None => {
                desired.push(centre[node]);
                weight.push(IDLE_WEIGHT);
            }
        }
    }
    let gaps: Vec<f32> = row
        .windows(2)
        .map(|pair| separation(items, pair[0], pair[1], gap))
        .collect();
    for (&node, x) in row.iter().zip(project(&desired, &weight, &gaps)) {
        centre[node] = x;
    }
}

/// Median of `values`; two middle values average, which is what centres a
/// node with two parents between them.
fn median(values: &mut [f32]) -> Option<f32> {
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

/// Weighted least-squares positions for `desired`, keeping each consecutive
/// pair at least `gaps[i]` apart — pool-adjacent-violators on the
/// gap-shifted targets.
fn project(desired: &[f32], weight: &[f32], gaps: &[f32]) -> Vec<f32> {
    let n = desired.len();
    let mut offset = vec![0.0_f32; n];
    for i in 1..n {
        offset[i] = offset[i - 1] + gaps[i - 1];
    }

    // Each block: (total weight, weighted sum of shifted targets, members).
    let mut blocks: Vec<(f32, f32, usize)> = Vec::with_capacity(n);
    for i in 0..n {
        blocks.push((weight[i], weight[i] * (desired[i] - offset[i]), 1));
        // Merge while the previous block wants to sit after this one: an
        // ordering violation, resolved by giving both their pooled mean.
        while blocks.len() >= 2 {
            let (w2, s2, _) = blocks[blocks.len() - 1];
            let (w1, s1, _) = blocks[blocks.len() - 2];
            if s1 / w1 <= s2 / w2 {
                break;
            }
            let Some((w, s, len)) = blocks.pop() else {
                break;
            };
            if let Some(prev) = blocks.last_mut() {
                prev.0 += w;
                prev.1 += s;
                prev.2 += len;
            }
        }
    }

    let mut out = Vec::with_capacity(n);
    for (w, s, len) in blocks {
        let mean = s / w;
        for _ in 0..len {
            let i = out.len();
            out.push(mean + offset[i]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(size: f32) -> Item {
        Item { size, dummy: false }
    }

    #[test]
    fn projection_keeps_targets_that_already_fit() {
        assert_eq!(
            project(&[0.0, 100.0], &[1.0, 1.0], &[50.0]),
            vec![0.0, 100.0]
        );
    }

    #[test]
    fn projection_splits_a_collision_evenly_for_equal_weights() {
        // Both want 0, they must be 100 apart: −50 and +50 is the least-squares
        // answer.
        assert_eq!(
            project(&[0.0, 0.0], &[1.0, 1.0], &[100.0]),
            vec![-50.0, 50.0]
        );
    }

    #[test]
    fn projection_moves_the_lighter_node_further() {
        let out = project(&[0.0, 0.0], &[4.0, 1.0], &[100.0]);
        assert!(
            (out[0] - -20.0).abs() < 1e-4 && (out[1] - 80.0).abs() < 1e-4,
            "{out:?}"
        );
    }

    #[test]
    fn projection_never_breaks_the_order_or_the_gap() {
        let out = project(
            &[50.0, 10.0, 30.0, -5.0],
            &[1.0, 2.0, 1.0, 3.0],
            &[20.0, 30.0, 10.0],
        );
        for (i, w) in out.windows(2).enumerate() {
            assert!(w[1] - w[0] >= [20.0, 30.0, 10.0][i] - 1e-4, "{out:?}");
        }
    }

    #[test]
    fn a_child_is_centred_under_its_parent() {
        // Layer 0: one wide table. Layer 1: a narrow child, which packed from
        // the left would sit at the parent's left edge.
        let items = [table(300.0), table(100.0)];
        let order = vec![vec![0], vec![1]];
        let upper = vec![vec![], vec![0]];
        let lower = vec![vec![1], vec![]];
        let c = assign(&items, &order, &upper, &lower, 64.0);
        assert!((c[0] - c[1]).abs() < 1e-3, "parent {} child {}", c[0], c[1]);
    }

    #[test]
    fn a_parent_is_centred_over_its_children() {
        let items = [table(100.0), table(100.0), table(100.0)];
        let order = vec![vec![0], vec![1, 2]];
        let upper = vec![vec![], vec![0], vec![0]];
        let lower = vec![vec![1, 2], vec![], vec![]];
        let c = assign(&items, &order, &upper, &lower, 64.0);
        assert!((c[0] - (c[1] + c[2]) / 2.0).abs() < 1e-3, "{c:?}");
    }

    #[test]
    fn the_drawing_starts_at_zero() {
        let items = [table(100.0), table(100.0)];
        let order = vec![vec![0, 1]];
        let none = vec![vec![], vec![]];
        let c = assign(&items, &order, &none, &none, 64.0);
        assert_eq!(c[0] - 50.0, 0.0);
        assert_eq!(c[1] - c[0], 164.0);
    }
}
