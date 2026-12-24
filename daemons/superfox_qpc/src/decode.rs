// SPDX-License-Identifier: CC0-1.0
//! Successive cancellation list (SCL) decoder for the q-ary polar code, with the CRC choosing from the list.
//!
//! # Input
//!
//! For every one of the 127 sent symbols, a probability for each of the 128 values (any positive scale).
//!
//! # The recursion
//!
//! A node of length n holds `x = (G a, G a ^ G b)`, where `a` is the lower half of its `u` and `b` the upper half.
//! With `L` and `R` the distributions of the left and right halves of `x`:
//!
//! * `c = G b` is `left ^ right`, so `P(c = s) = sum over t of L(t) R(t ^ s)`: an XOR convolution, done with three
//!   Walsh-Hadamard transforms.  `b` is decoded FIRST (with this transform's orientation the upper indices are
//!   the weaker channels).
//! * then, `c` being decided, `d = G a` satisfies `left = d`, `right = d ^ c`, so `P(d = s) = L(s) R(s ^ c)`.
//!
//! Every distribution is normalised, so a path's metric (sum of log probabilities of its decisions) is the log of
//! its posterior probability under the model.  A subtree with only frozen symbols needs no recursion: its codeword
//! is all zero and its probability is the product of `P(0)`.  At an information leaf every path is extended by all
//! 128 values and the best `list` paths survive.
//!
//! The list is then searched, best metric first, for a word whose CRC-21 is right.  Each examined word is a chance
//! of a false accept of about 2^-21; [`crate::rx`] also applies a signal-energy test.

use crate::{crc, polar_transform, INFO_POSITIONS, K, N, Q};

// [@ANCHOR: superfox_qpc_dist]
/// One symbol's distribution over the 128 values.
pub type Dist = [f32; Q];

const FLOOR: f32 = 1e-20;

// [@ANCHOR: superfox_qpc_wht]
fn wht(v: &mut Dist) {
    let mut h = 1;
    while h < Q {
        for block in v.chunks_exact_mut(2 * h) {
            let (lo, hi) = block.split_at_mut(h);
            for (a, b) in lo.iter_mut().zip(hi) {
                let (x, y) = (*a, *b);
                *a = x + y;
                *b = x - y;
            }
        }
        h *= 2;
    }
}

// [@ANCHOR: superfox_qpc_normalize]
fn normalize(v: &mut Dist) {
    let sum: f32 = v.iter().sum();
    if sum > 0.0 {
        v.iter_mut().for_each(|p| *p = (*p / sum).max(FLOOR));
    } else {
        v.fill(1.0 / Q as f32);
    }
}

// [@ANCHOR: superfox_qpc_survivor]
/// A surviving path of a node: which input path it grew from, its codeword for this node, and its metric.
struct Survivor {
    parent: usize,
    x: Vec<u8>,
    metric: f32,
}

// [@ANCHOR: superfox_qpc_decoder]
struct Decoder {
    list: usize,
    info: [bool; N],
}

impl Decoder {
    // [@ANCHOR: superfox_qpc_decoder_node]
    /// `paths[p]` is the distribution of each of this node's `len` code symbols as seen by path `p`.
    fn node(
        &self,
        offset: usize,
        len: usize,
        paths: &[Vec<Dist>],
        metrics: &[f32],
    ) -> Vec<Survivor> {
        if !self.info[offset..offset + len].iter().any(|&i| i) {
            return paths
                .iter()
                .zip(metrics)
                .enumerate()
                .map(|(parent, (d, &m))| Survivor {
                    parent,
                    x: vec![0; len],
                    metric: m + d.iter().map(|d| d[0].ln()).sum::<f32>(),
                })
                .collect();
        }
        if len == 1 {
            let mut all: Vec<(f32, usize, u8)> = Vec::with_capacity(paths.len() * Q);
            for (p, d) in paths.iter().enumerate() {
                for (s, &prob) in d[0].iter().enumerate() {
                    all.push((metrics[p] + prob.ln(), p, s as u8));
                }
            }
            let keep = self.list.min(all.len());
            let order = |a: &(f32, usize, u8), b: &(f32, usize, u8)| {
                b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2))
            };
            if keep < all.len() {
                all.select_nth_unstable_by(keep - 1, order);
                all.truncate(keep);
            }
            all.sort_unstable_by(order);
            return all
                .into_iter()
                .map(|(metric, parent, s)| Survivor {
                    parent,
                    x: vec![s],
                    metric,
                })
                .collect();
        }
        let half = len / 2;
        // c = left ^ right
        let upper: Vec<Vec<Dist>> = paths
            .iter()
            .map(|d| {
                (0..half)
                    .map(|j| {
                        let (mut l, mut r) = (d[j], d[j + half]);
                        wht(&mut l);
                        wht(&mut r);
                        l.iter_mut().zip(&r).for_each(|(a, b)| *a *= b);
                        wht(&mut l);
                        normalize(&mut l);
                        l
                    })
                    .collect()
            })
            .collect();
        let first = self.node(offset + half, half, &upper, metrics);
        // d, given each survivor's c
        let lower: Vec<Vec<Dist>> = first
            .iter()
            .map(|s| {
                let d = &paths[s.parent];
                (0..half)
                    .map(|j| {
                        let c = usize::from(s.x[j]);
                        let mut out: Dist = std::array::from_fn(|v| d[j][v] * d[j + half][v ^ c]);
                        normalize(&mut out);
                        out
                    })
                    .collect()
            })
            .collect();
        let m: Vec<f32> = first.iter().map(|s| s.metric).collect();
        self.node(offset, half, &lower, &m)
            .into_iter()
            .map(|s| {
                let c = &first[s.parent];
                let mut x = Vec::with_capacity(len);
                x.extend_from_slice(&s.x);
                x.extend(s.x.iter().zip(&c.x).map(|(d, c)| d ^ c));
                Survivor {
                    parent: c.parent,
                    x,
                    metric: s.metric,
                }
            })
            .collect()
    }
}

// [@ANCHOR: superfox_qpc_list_decode]
/// The list of candidate information words, most probable first, for the 127 sent symbols' distributions.
pub fn list_decode(channel: &[Dist], list: usize) -> Vec<[u8; K]> {
    assert_eq!(channel.len(), N - 1, "one distribution per sent symbol");
    let mut root: Vec<Dist> = Vec::with_capacity(N);
    root.push([1.0 / Q as f32; Q]); // x[0] is punctured: nothing was received
    for d in channel {
        let mut d = *d;
        normalize(&mut d);
        root.push(d);
    }
    let mut info = [false; N];
    INFO_POSITIONS.iter().for_each(|&p| info[p] = true);
    let decoder = Decoder {
        list: list.max(1),
        info,
    };
    let mut out = decoder.node(0, N, &[root], &[0.0]);
    out.sort_by(|a, b| b.metric.total_cmp(&a.metric));
    out.into_iter()
        .map(|s| {
            let mut u = [0u8; N];
            u.copy_from_slice(&s.x);
            polar_transform(&mut u); // the transform is its own inverse
            std::array::from_fn(|k| u[INFO_POSITIONS[k]])
        })
        .collect()
}

// [@ANCHOR: superfox_qpc_decode]
/// The most probable listed word whose CRC is right.
pub fn decode(channel: &[Dist], list: usize) -> Option<[u8; K]> {
    list_decode(channel, list)
        .into_iter()
        .find(|w| crc::check(w).is_some())
}
