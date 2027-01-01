//! Written by Fleetify for its copy of tinyasr, under the same licence as the files
//! beside it (`LICENSE`). It is not a part of tinyasr: its only sources are those files
//! and the documentation of the instructions (Rust's `std::arch`, Intel's).
//!
//! The kernels for x86-64 processors that have SSE4.1 and no AVX2: Intel's before
//! about 2013, its Pentium and Celeron models until about 2020. What they compute is
//! what the plain functions in `kernels.rs` compute (`tile_scalar`, `quant8`,
//! `kernel_q8`), to the same bits. Nothing newer than SSE4.1 is used.
//!
//! - Integer weights times activations (`int`). `_mm_maddubs_epi16` multiplies 16 pairs
//!   of bytes at once, one side unsigned. An int4 weight n (-8..=7) goes in as n + 8
//!   (0..=15); that adds 8 x (the sum of the activations) to the product, which comes
//!   off at the end of the group. A 16-bit lane holds the sum of 16 such products
//!   (16 x 15 x 128 = 30720 < 2^15), so 64 steps of k go by between two widenings.
//! - Rows are taken one by one. Additions of integers take one cycle, so more sums side
//!   by side would not wait less, and 8 outputs of one row need few registers.
//! - The f32 product stays with the plain functions: a version of it for these registers
//!   made no difference that could be measured.

use super::{ActX, NR, Quant, QuantF};
use alloc::vec::Vec;
use core::arch::x86_64::*;
use core::array::from_fn;

/// From this many rows on, a panel of int4 weights is spread to bytes once for all of
/// them; for fewer it is done on the way.
const SPREAD_FROM: usize = 3;

/// 8 steps of k for the 8 outputs of a panel, a byte per weight: vector p holds output
/// 2p in its low half and 2p + 1 in its high half.
type Step = [__m128i; 4];

#[inline(always)]
fn load(v: &[f32; 4]) -> __m128 {
    // SAFETY: SSE is part of every x86-64, and v is 16 readable bytes (at any address).
    unsafe { _mm_loadu_ps(v.as_ptr()) }
}

#[inline(always)]
fn store(to: &mut [f32; 4], v: __m128) {
    // SAFETY: SSE is part of every x86-64, and `to` is 16 writable bytes (at any address).
    unsafe { _mm_storeu_ps(to.as_mut_ptr(), v) }
}

#[inline(always)]
fn load_bytes(v: &[u8; 16]) -> __m128i {
    // SAFETY: SSE2 is part of every x86-64, and v is 16 readable bytes (at any address).
    unsafe { _mm_loadu_si128(v.as_ptr().cast()) }
}

/// 8 activations, in both halves.
#[inline]
#[target_feature(enable = "sse4.1")]
fn twice(v: &[i8; 8]) -> __m128i {
    // SAFETY: v is 8 readable bytes (at any address).
    _mm_castpd_si128(unsafe { _mm_loaddup_pd(v.as_ptr().cast()) })
}

/// 8 bytes as 16-bit numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
fn widened(v: &[i8; 8]) -> __m128i {
    _mm_cvtepi8_epi16(_mm_cvtsi64_si128(i64::from_le_bytes(v.map(|b| b as u8))))
}

// ------------------------------------------------------------------ activations

/// The activations as `quant8` rounds them (max / 127 per group, half away from zero),
/// row by row: codes into `q`, max / 127 into `s`, the sum of a group's codes into `sum`.
#[target_feature(enable = "sse4.1")]
pub(super) fn act(a: &[f32], g: usize, q: &mut [i8], s: &mut [f32], sum: &mut [i32]) {
    assert!(
        g > 0
            && g.is_multiple_of(16)
            && a.len() == q.len()
            && a.len() == s.len() * g
            && s.len() == sum.len()
    );
    let sign = _mm_set1_ps(-0.0);
    let half = _mm_set1_ps(0.5);
    let (least, most) = (_mm_set1_ps(-128.0), _mm_set1_ps(127.0));
    let groups = a.chunks_exact(g).zip(q.chunks_exact_mut(g));
    for ((x, q), (s, sum)) in groups.zip(s.iter_mut().zip(sum)) {
        let x = x.as_chunks::<4>().0.as_chunks::<4>().0;
        // `_mm_max_ps` gives its second operand when one is not a number: such a value is
        // passed over, as in `absmax`.
        let mut top = [_mm_setzero_ps(); 4];
        for x in x {
            for (top, x) in top.iter_mut().zip(x) {
                *top = _mm_max_ps(_mm_andnot_ps(sign, load(x)), *top);
            }
        }
        let top = _mm_max_ps(_mm_max_ps(top[0], top[1]), _mm_max_ps(top[2], top[3]));
        let top = _mm_max_ps(top, _mm_movehl_ps(top, top));
        let max = _mm_cvtss_f32(_mm_max_ss(top, _mm_movehdup_ps(top)));

        let inv = _mm_set1_ps(if max > 0.0 { 127.0 / max } else { 0.0 });
        let mut total = _mm_setzero_si128();
        for (x, q) in x.iter().zip(q.as_chunks_mut::<16>().0) {
            let mut n = [_mm_setzero_si128(); 4];
            for (n, x) in n.iter_mut().zip(x) {
                let r = _mm_mul_ps(load(x), inv);
                let r = _mm_add_ps(r, _mm_or_ps(half, _mm_and_ps(r, sign)));
                // As `as i8` does it: too large ends at the last code, not a number is 0.
                let inside = _mm_max_ps(_mm_min_ps(r, most), least);
                *n = _mm_cvttps_epi32(_mm_and_ps(inside, _mm_cmpord_ps(r, r)));
            }
            let codes = _mm_packs_epi16(_mm_packs_epi32(n[0], n[1]), _mm_packs_epi32(n[2], n[3]));
            // SAFETY: q is 16 writable bytes (at any address).
            unsafe { _mm_storeu_si128(q.as_mut_ptr().cast(), codes) };
            let pairs = _mm_maddubs_epi16(_mm_set1_epi8(1), codes);
            total = _mm_add_epi32(total, _mm_madd_epi16(pairs, _mm_set1_epi16(1)));
        }
        *s = max / 127.0;
        *sum = across(total);
    }
}

/// The sum of the four numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
fn across(v: __m128i) -> i32 {
    let v = _mm_add_epi32(v, _mm_unpackhi_epi64(v, v));
    _mm_cvtsi128_si32(_mm_add_epi32(v, _mm_shuffle_epi32::<1>(v)))
}

// ------------------------------------------------------------------ integer weights

/// The int4 weights of 8 steps of k as n + 8, out of 16 steps as they are packed: half 0
/// is their low nibbles, half 1 the high ones.
#[inline]
#[target_feature(enable = "sse4.1")]
fn nibbles(v: &[u8; 16], h: usize) -> __m128i {
    let v = load_bytes(v);
    let v = if h == 1 { _mm_srli_epi16::<4>(v) } else { v };
    _mm_xor_si128(_mm_and_si128(v, _mm_set1_epi8(15)), _mm_set1_epi8(8))
}

/// A row's group sums d (outputs 0..4 and 4..8) added to f as `tile_scalar` does it.
#[inline]
#[target_feature(enable = "sse4.1")]
fn scaled(f: [__m128; 2], d: [__m128i; 2], s: __m128, sw: &[f32; 8]) -> [__m128; 2] {
    let sw = sw.as_chunks::<4>().0;
    from_fn(|h| {
        let by = _mm_mul_ps(s, load(&sw[h]));
        _mm_add_ps(f[h], _mm_mul_ps(_mm_cvtepi32_ps(d[h]), by))
    })
}

/// One row times P panels of int4 weights with the scales `sw`. A block is 16 steps of k:
/// `weights(block, h, j, p)` is vector p (see `Step`) of its half h for panel j.
#[inline]
#[target_feature(enable = "sse4.1")]
fn row_int4<const P: usize, B>(
    row: &Row,
    sw: [&[[f32; 8]]; P],
    g: usize,
    blocks: &[B],
    weights: impl Fn(&B, usize, usize, usize) -> __m128i,
) -> [[__m128; 2]; P] {
    let mut f = [[_mm_setzero_ps(); 2]; P];
    for (c, (a, blocks)) in row
        .q
        .chunks_exact(g)
        .zip(blocks.chunks_exact(g / 16))
        .enumerate()
    {
        let mut d = [[_mm_setzero_si128(); 4]; P];
        for (a, blocks) in a.chunks(64).zip(blocks.chunks(4)) {
            // Whole arrays are put together anew at each step: written into one by one, they
            // would be kept in memory instead of registers.
            let mut near = [[_mm_setzero_si128(); 4]; P];
            for (a, block) in a.as_chunks::<8>().0.as_chunks::<2>().0.iter().zip(blocks) {
                let a = [twice(&a[0]), twice(&a[1])];
                near = from_fn(|j| {
                    from_fn(|p| {
                        let low = _mm_maddubs_epi16(weights(block, 0, j, p), a[0]);
                        let high = _mm_maddubs_epi16(weights(block, 1, j, p), a[1]);
                        _mm_add_epi16(_mm_add_epi16(near[j][p], low), high)
                    })
                });
            }
            // The kernels take int4 weights times 16.
            d = from_fn(|j| {
                from_fn(|p| _mm_add_epi32(d[j][p], _mm_madd_epi16(near[j][p], _mm_set1_epi16(16))))
            });
        }
        let extra = _mm_set1_epi32(16 * 8 * row.sum[c]);
        let s = _mm_set1_ps(row.s[c]);
        f = from_fn(|j| {
            let sums = |p: usize| _mm_sub_epi32(_mm_hadd_epi32(d[j][p], d[j][p + 1]), extra);
            scaled(f[j], [sums(0), sums(2)], s, &sw[j][c])
        });
    }
    f
}

/// One row times one panel of int8 weights, widened to 16 bits: a sum per output.
#[inline]
#[target_feature(enable = "sse4.1")]
fn row_int8(row: &Row, sw: &[[f32; 8]], g: usize, w: &[[u8; 16]]) -> [__m128; 2] {
    let steps = w.as_flattened().as_chunks::<8>().0.as_chunks::<8>().0;
    let mut f = [_mm_setzero_ps(); 2];
    for ((c, a), w) in row
        .q
        .chunks_exact(g)
        .enumerate()
        .zip(steps.chunks_exact(g / 8))
    {
        let mut d = [_mm_setzero_si128(); 8];
        for (a, w) in a.as_chunks::<8>().0.iter().zip(w) {
            let a = widened(a);
            d = from_fn(|o| {
                _mm_add_epi32(d[o], _mm_madd_epi16(widened(&w[o].map(|b| b as i8)), a))
            });
        }
        let four = |o: usize| {
            _mm_hadd_epi32(
                _mm_hadd_epi32(d[o], d[o + 1]),
                _mm_hadd_epi32(d[o + 2], d[o + 3]),
            )
        };
        f = scaled(f, [four(0), four(4)], _mm_set1_ps(row.s[c]), &sw[c]);
    }
    f
}

/// A row of `ActX`.
struct Row<'a> {
    q: &'a [i8],
    s: &'a [f32],
    sum: &'a [i32],
}

/// Panels jp0..jp1 of `q` times all rows of `act`, + `init` (a value per output), into
/// `o`: row r from r * stride on, panel jp from (jp - jp0) * 8, the first `cols` columns.
///
/// # Safety
/// `o` must be valid for writes of `cols` values in each of these rows, which nobody else
/// reads or writes meanwhile.
#[target_feature(enable = "sse4.1")]
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn int(
    q: &Quant,
    act: &ActX,
    init: &[f32],
    jp0: usize,
    jp1: usize,
    cols: usize,
    o: *mut f32,
    stride: usize,
) {
    let (k, g, ng, pb) = (q.k, q.group, q.k / q.group, q.panel_bytes());
    assert!(act.k == k && act.ng == ng && cols <= (jp1 - jp0) * 8);
    let m = act.rows();
    let last = jp1.min(jp0 + cols.div_ceil(8));
    let row = |r: usize| Row {
        q: &act.q[r * k..(r + 1) * k],
        s: &act.s[r * ng..(r + 1) * ng],
        sum: &act.sum[r * ng..(r + 1) * ng],
    };
    let packed = |jp: usize| {
        q.w[jp * pb..(jp + 1) * pb]
            .as_chunks::<16>()
            .0
            .as_chunks::<4>()
            .0
    };
    let scales = |jp: usize| q.s[jp * ng * 8..(jp + 1) * ng * 8].as_chunks::<8>().0;
    let put = |r: usize, jp: usize, f: [__m128; 2]| {
        let init = init[jp * 8..(jp + 1) * 8].as_chunks::<4>().0;
        let mut out = [[0f32; 4]; 2];
        for ((out, f), init) in out.iter_mut().zip(f).zip(init) {
            store(out, _mm_add_ps(f, load(init)));
        }
        let from = (jp - jp0) * 8;
        // SAFETY: at most 8 values, all within the first `cols` columns of row r of `o`,
        // which the caller vouches for.
        unsafe {
            core::ptr::copy_nonoverlapping(
                out.as_ptr().cast::<f32>(),
                o.add(r * stride + from),
                (cols - from).min(8),
            )
        };
    };

    let mut jp = jp0;
    if q.int4 && m >= SPREAD_FROM {
        // Two panels at a time share what is done per row.
        let mut spread: Vec<[[Step; 2]; 2]> = Vec::with_capacity(k / 16);
        while jp + 2 <= last {
            spread.clear();
            spread.extend(packed(jp).iter().zip(packed(jp + 1)).map(|(a, b)| {
                [
                    [
                        a.each_ref().map(|v| nibbles(v, 0)),
                        b.each_ref().map(|v| nibbles(v, 0)),
                    ],
                    [
                        a.each_ref().map(|v| nibbles(v, 1)),
                        b.each_ref().map(|v| nibbles(v, 1)),
                    ],
                ]
            }));
            let sw = [scales(jp), scales(jp + 1)];
            for r in 0..m {
                let f = row_int4(&row(r), sw, g, &spread, |b, h, j, p| b[h][j][p]);
                put(r, jp, f[0]);
                put(r, jp + 1, f[1]);
            }
            jp += 2;
        }
    }
    for jp in jp..last {
        for r in 0..m {
            let f = if q.int4 {
                row_int4(&row(r), [scales(jp)], g, packed(jp), |b, h, _, p| {
                    nibbles(&b[p], h)
                })[0]
            } else {
                row_int8(&row(r), scales(jp), g, packed(jp).as_flattened())
            };
            put(r, jp, f);
        }
    }
}

// ------------------------------------------------------------------ int8 weights times f32

/// `kernel_q8` for R rows.
#[inline]
#[target_feature(enable = "sse4.1")]
fn tile_q8<const R: usize>(
    a: &[f32],
    k: usize,
    panel: &[[i8; NR]],
    scale: &[f32; NR],
    init: &[f32; NR],
) -> [[__m128; 4]; R] {
    let rows: [&[f32]; R] = from_fn(|r| &a[r * k..(r + 1) * k]);
    let mut acc = [[_mm_setzero_ps(); 4]; R];
    for (p, q) in panel[..k].iter().enumerate() {
        let x: [__m128; R] = from_fn(|r| _mm_set1_ps(rows[r][p]));
        let q = q.as_chunks::<4>().0;
        let q: [__m128; 4] = from_fn(|v| {
            _mm_cvtepi32_ps(_mm_cvtepi8_epi32(_mm_cvtsi32_si128(i32::from_le_bytes(
                q[v].map(|b| b as u8),
            ))))
        });
        acc = from_fn(|r| from_fn(|v| _mm_add_ps(acc[r][v], _mm_mul_ps(q[v], x[r]))));
    }
    let (scale, init) = (scale.as_chunks::<4>().0, init.as_chunks::<4>().0);
    acc.map(|acc| from_fn(|v| _mm_add_ps(load(&init[v]), _mm_mul_ps(acc[v], load(&scale[v])))))
}

/// `QuantF::panels_small` for one or two rows. (For more of them the plain function is
/// as fast: it widens the weights once for four.)
#[target_feature(enable = "sse4.1")]
pub(super) fn panels_small(
    q: &QuantF,
    a: &[f32],
    m: usize,
    bias: Option<&[f32]>,
    jp0: usize,
    jp1: usize,
    o: &mut [f32],
) {
    assert!(m == 1 || m == 2);
    let (k, w) = (q.k, (jp1 - jp0) * NR);
    let a = &a[..m * k];
    let scales = q.s.as_chunks::<NR>().0;
    for jp in jp0..jp1 {
        let mut init = [0f32; NR];
        if let Some(bias) = bias {
            let bias = &bias[jp * NR..q.n.min((jp + 1) * NR)];
            init[..bias.len()].copy_from_slice(bias);
        }
        let panel = q.q[jp * k * NR..(jp + 1) * k * NR].as_chunks::<NR>().0;
        let mut put = |r: usize, acc: [__m128; 4]| {
            let to = r * w + (jp - jp0) * NR;
            for (to, acc) in o[to..to + NR].as_chunks_mut::<4>().0.iter_mut().zip(acc) {
                store(to, acc);
            }
        };
        if m == 2 {
            let [one, two] = tile_q8(a, k, panel, &scales[jp], &init);
            put(0, one);
            put(1, two);
        } else {
            let [one] = tile_q8(a, k, panel, &scales[jp], &init);
            put(0, one);
        }
    }
}
