//! Myers' O(ND) difference algorithm, for any two sequences of comparable
//! items: file lines, or the atoms layout comparison matches.

use crate::services::CancellationToken;

/// How often, in edit depths, a cancellable search checks its token.
const CANCEL_CHECK_DEPTHS: usize = 64;

/// One step of an edit script, by index into each side.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Step {
    Equal { old: usize, new: usize },
    Delete { old: usize },
    Insert { new: usize },
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    Script(Vec<Step>),
    /// The sides differ by more than the search may follow.
    TooDeep,
    Cancelled,
}

/// The shortest edit script from `old` to `new`. A search past `max_depth`
/// edits gives up, and so does one whose `cancel` fires.
pub(crate) fn shortest_edit_script<T: PartialEq>(
    old: &[T],
    new: &[T],
    max_depth: usize,
    cancel: Option<&CancellationToken>,
) -> Outcome {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Outcome::Cancelled;
    }
    // Even a pure insertion or deletion needs this many steps. Check before
    // materializing its script or allocating the search frontier.
    if old.len().abs_diff(new.len()) > max_depth {
        return Outcome::TooDeep;
    }
    // An empty side has a fully determined script, so take GNU diff's
    // "handle simple cases" branch instead of searching for it. The search
    // would find the same answer at depth D = max(n, m) while storing a
    // D*(D+1)/2 trace, which is gigabytes for a file-sized deletion.
    if old.is_empty() || new.is_empty() {
        return Outcome::Script(
            (0..old.len())
                .map(|old| Step::Delete { old })
                .chain((0..new.len()).map(|new| Step::Insert { new }))
                .collect(),
        );
    }
    // The trace stores positions as u32 and the search indexes diagonals as
    // isize; past either, give up.
    let Some(max) = old.len().checked_add(new.len()) else {
        return Outcome::TooDeep;
    };
    if max > isize::MAX as usize || max > u32::MAX as usize {
        return Outcome::TooDeep;
    }

    let n = old.len() as isize;
    let m = new.len() as isize;
    let limit = max.min(max_depth);
    let offset = limit as isize;
    let Some(v_size) = limit.checked_mul(2).and_then(|v| v.checked_add(1)) else {
        return Outcome::TooDeep;
    };
    let mut v = vec![0u32; v_size];

    // Compact trace: store only active diagonals per depth.
    // At depth d, active diagonals are -d, -d+2, ..., d (d+1 values).
    // Depth d starts at flat index d*(d+1)/2.
    // This eliminates per-depth Vec allocations and reduces trace memory from
    // d * (2*(n+m)+1) to d*(d+1)/2 elements.
    let mut trace = Vec::<u32>::new();

    {
        let mut x = 0isize;
        let mut y = 0isize;
        while x < n && y < m && old[x as usize] == new[y as usize] {
            x += 1;
            y += 1;
        }
        v[offset as usize] = x as u32;
    }
    // Store depth 0: only diagonal 0
    trace.push(v[offset as usize]);

    let mut last_d = 0usize;
    if v[offset as usize] < n as u32 || v[offset as usize] < m as u32 {
        let mut found = false;
        'outer: for d in 1..=limit {
            if d % CANCEL_CHECK_DEPTHS == 0 && cancel.is_some_and(CancellationToken::is_cancelled) {
                return Outcome::Cancelled;
            }
            let d_isize = d as isize;

            // Update v in-place: at depth d, writes go to diagonals with
            // the same parity as d, reads come from the opposite parity
            // (depth d-1 values), so there is no aliasing.
            for k in (-d_isize..=d_isize).step_by(2) {
                let k_idx = (offset + k) as usize;

                let x = if k == -d_isize
                    || (k != d_isize && v[(offset + k - 1) as usize] < v[(offset + k + 1) as usize])
                {
                    v[(offset + k + 1) as usize]
                } else {
                    v[(offset + k - 1) as usize] + 1
                };

                let mut x = x as isize;
                let mut y = x - k;
                while x < n && y < m && old[x as usize] == new[y as usize] {
                    x += 1;
                    y += 1;
                }
                v[k_idx] = x as u32;

                if x >= n && y >= m {
                    // Backtracking starts at the preceding depth.
                    last_d = d;
                    found = true;
                    break 'outer;
                }
            }

            for k2 in (-d_isize..=d_isize).step_by(2) {
                trace.push(v[(offset + k2) as usize]);
            }
        }
        if !found {
            return Outcome::TooDeep;
        }
    }

    Outcome::Script(backtrack(&trace, last_d, n, m))
}

/// The script the search's `trace` leads to, walked back from the end.
fn backtrack(trace: &[u32], last_d: usize, n: isize, m: isize) -> Vec<Step> {
    let mut x = n;
    let mut y = m;
    // Each equal step consumes an item from both sides.
    let equal = ((n + m) as usize - last_d) / 2;
    let mut rev: Vec<Step> = Vec::with_capacity(last_d + equal);

    for d in (1..=last_d).rev() {
        let prev_depth = d - 1;
        let d_isize = d as isize;
        let k = x - y;

        let prev_k = if k == -d_isize
            || (k != d_isize
                && compact_trace_get(trace, prev_depth, k - 1)
                    < compact_trace_get(trace, prev_depth, k + 1))
        {
            k + 1
        } else {
            k - 1
        };

        let prev_x = compact_trace_get(trace, prev_depth, prev_k) as isize;
        let prev_y = prev_x - prev_k;

        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            rev.push(Step::Equal {
                old: x as usize,
                new: y as usize,
            });
        }

        if x == prev_x {
            y -= 1;
            rev.push(Step::Insert { new: y as usize });
        } else {
            x -= 1;
            rev.push(Step::Delete { old: x as usize });
        }
    }

    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        rev.push(Step::Equal {
            old: x as usize,
            new: y as usize,
        });
    }
    while x > 0 {
        x -= 1;
        rev.push(Step::Delete { old: x as usize });
    }
    while y > 0 {
        y -= 1;
        rev.push(Step::Insert { new: y as usize });
    }

    rev.reverse();
    rev
}

/// Access diagonal `k` at `depth` in the compact trace buffer.
/// At depth d, active diagonals are -d, -d+2, ..., d (d+1 values).
/// Base offset = d*(d+1)/2, index within depth = (k+d)/2.
#[inline]
fn compact_trace_get(trace: &[u32], depth: usize, k: isize) -> u32 {
    let d = depth as isize;
    let base = depth * (depth + 1) / 2;
    let idx = ((k + d) / 2) as usize;
    trace[base + idx]
}

#[cfg(test)]
mod tests;
