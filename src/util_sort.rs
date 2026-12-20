//! Shared non-generic stable index merge sort to eliminate monomorphized
//! `core::slice::sort` code bloat while preserving O(N log N) worst-case time,
//! strict stability, and zero-Clone in-place permutation application.

use core::cmp::Ordering;

const SMALL_RUN: usize = 16;

/// Returns a stable permutation `perm` of `0..len` ordered by `cmp`.
/// Equal elements (`cmp(a, b) != Ordering::Greater`) always keep their
/// original relative order. Worst-case O(N log N) time.
#[inline(never)]
pub(crate) fn stable_sort_indices(
    len: usize,
    cmp: &mut dyn FnMut(usize, usize) -> Ordering,
) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..len).collect();
    if len <= 1 {
        return idx;
    }

    let mut lo = 0usize;
    while lo < len {
        let hi = lo.saturating_add(SMALL_RUN).min(len);
        let mut i = lo + 1;
        while i < hi {
            let key = idx[i];
            let mut j = i;
            while j > lo && cmp(idx[j - 1], key) == Ordering::Greater {
                idx[j] = idx[j - 1];
                j -= 1;
            }
            idx[j] = key;
            i += 1;
        }
        lo = hi;
    }

    if len <= SMALL_RUN {
        return idx;
    }

    let mut scratch = vec![0usize; len];
    let mut width = SMALL_RUN;
    while width < len {
        let mut left = 0usize;
        while left < len {
            let mid = left.saturating_add(width).min(len);
            let right = mid.saturating_add(width).min(len);
            if mid < right {
                if cmp(idx[mid - 1], idx[mid]) != Ordering::Greater {
                    scratch[left..right].copy_from_slice(&idx[left..right]);
                } else {
                    let (mut a, mut b, mut dst) = (left, mid, left);
                    while a < mid && b < right {
                        if cmp(idx[a], idx[b]) != Ordering::Greater {
                            scratch[dst] = idx[a];
                            a += 1;
                        } else {
                            scratch[dst] = idx[b];
                            b += 1;
                        }
                        dst += 1;
                    }
                    if a < mid {
                        scratch[dst..right].copy_from_slice(&idx[a..mid]);
                    } else if b < right {
                        scratch[dst..right].copy_from_slice(&idx[b..right]);
                    }
                }
            } else {
                scratch[left..right].copy_from_slice(&idx[left..right]);
            }
            left = right;
        }
        core::mem::swap(&mut idx, &mut scratch);
        width = width.saturating_mul(2);
    }
    idx
}

/// Applies bijection `perm` (`new[i] = old[perm[i]]`) in-place via cycles.
fn apply_perm<T>(slice: &mut [T], perm: &mut [usize]) {
    let n = slice.len();
    for i in 0..n {
        let mut cur = i;
        while perm[cur] != i {
            let next = perm[cur];
            slice.swap(cur, next);
            perm[cur] = cur;
            cur = next;
        }
        perm[cur] = cur;
    }
}

/// Stably sorts `slice` in-place using comparator `cmp` with zero `T: Clone`.
pub(crate) fn sort_stable_by<T, F: FnMut(&T, &T) -> Ordering>(slice: &mut [T], mut cmp: F) {
    if slice.len() <= 1 {
        return;
    }
    let mut perm = stable_sort_indices(slice.len(), &mut |i, j| cmp(&slice[i], &slice[j]));
    apply_perm(slice, &mut perm);
}

/// Stably sorts `slice` in-place using extracted key `key`.
pub(crate) fn sort_stable_by_key<T, K: Ord, F: FnMut(&T) -> K>(slice: &mut [T], mut key: F) {
    sort_stable_by(slice, |a, b| key(a).cmp(&key(b)));
}

/// Stably sorts `slice` in-place using `Ord`.
pub(crate) fn sort_stable<T: Ord>(slice: &mut [T]) {
    sort_stable_by(slice, Ord::cmp);
}

/// Stably sorts `f64` values in-place using `f64::total_cmp`.
#[inline(never)]
pub(crate) fn sort_stable_f64(slice: &mut [f64]) {
    sort_stable_by(slice, f64::total_cmp);
}
