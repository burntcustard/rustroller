//! Compact mixer for searches with folded transitions and equal learning rates.
//! Store only the rows visited by this input. Pad each row to 32 columns so
//! vector operations can process it without a partial final vector.

use super::{Features, ODDS, SCALE, rounded};
use crate::CompressionParams;

const W: usize = 32;
type Row = [f64; W];

#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Aligned(Row);

struct Plan<const ROWS: usize> {
    bytes: Vec<[u32; 4]>,
    trans: Vec<[[u32; 7]; ROWS]>,
    len: usize,
}

fn plan<const ROWS: usize>(input: &[u8], history_rows: &[[u16; 3]], keys: &[[u16; ROWS]]) -> Plan<ROWS> {
    // Give each table a disjoint range. The four rows shared by all seven
    // bits can then stay local while transition rows are updated in place.
    const STACK: usize = 8192;
    const CHARS: usize = STACK + 4096;
    const PAIRS: usize = CHARS + 128;
    const TRANS: usize = PAIRS + 16384;
    let mut ids = vec![u32::MAX; TRANS + 32768];
    let mut len = 0u32;
    let mut id = |slot: usize| {
        let v = &mut ids[slot];
        if *v == u32::MAX {
            *v = len;
            len += 1;
        }
        *v
    };
    let mut bytes = Vec::with_capacity(input.len());
    let mut trans = Vec::with_capacity(input.len());
    let (mut prev, mut older) = (0usize, 0usize);
    for (position, &byte) in input.iter().enumerate() {
        let [pair, class, bracket] = history_rows[position].map(usize::from);
        bytes.push([id(class), id(STACK + bracket), id(CHARS + prev), id(PAIRS + prev * 128 + older)]);
        let key: [usize; ROWS] = if keys.is_empty() { [pair; ROWS] } else { keys[position].map(usize::from) };
        let mut t = [[0; 7]; ROWS];
        for (j, shift) in (1..=7).rev().enumerate() {
            // The decoder starts with 1 and appends the first j bits.
            // The encoder already knows those bits when it plans the rows.
            let prefix = (128 | byte as usize) >> shift;
            for r in 0..ROWS {
                t[r][j] = id(TRANS + ((key[r] + prefix) & 32767));
            }
        }
        trans.push(t);
        (older, prev) = (prev, byte as usize);
    }
    Plan { bytes, trans, len: len as usize }
}

impl Features<'_> {
    pub(super) fn mix_fast(&self, params: &CompressionParams) -> Vec<i32> {
        match (params.columns(), params.transition_selectors.len()) {
            (29, 0 | 1) => self.fast::<29, 1>(params),
            (30, 0 | 1) => self.fast::<30, 1>(params),
            (29, 2) => self.fast::<29, 2>(params),
            (30, 2) => self.fast::<30, 2>(params),
            (29, 3) => self.fast::<29, 3>(params),
            (30, 3) => self.fast::<30, 3>(params),
            _ => self.mix_prepared(params, None),
        }
    }

    fn fast<const M: usize, const ROWS: usize>(&self, params: &CompressionParams) -> Vec<i32> {
        debug_assert!(params.folded_transitions() && params.pair_recip_learning_rate == params.recip_learning_rate);
        let other;
        let history_rows = if params.history_columns() == self.history_columns {
            &self.history_rows
        } else {
            other = self.contexts.mixer_rows(params);
            &other
        };
        let input = self.contexts.data;
        let n = input.len();
        let columns: Vec<&[u16]> = params.predictors().map(|c| self.column(c)).collect();
        assert_eq!(columns.len(), M);
        let mut hashes = Vec::new();
        // The default transition key already lives in the pair history.
        // Multi-key trials can select the same predictor more than once.
        if ROWS > 1 || params.transition_selectors.first().is_some_and(|&x| x != 0) {
            hashes.resize(n, [0u16; ROWS]);
            for (i, &slot) in params.transition_selectors.iter().enumerate() {
                let col = params.predictors().nth(slot as usize).unwrap();
                for (row, h) in hashes.iter_mut().zip(self.contexts.hashes(col)) {
                    row[i] = h as u16;
                }
            }
        }
        let plan = plan::<ROWS>(input, history_rows, &hashes);
        let mut arena = vec![Aligned([0.; W]); plan.len];
        let mut prefixes = [Aligned([0.; W]); 128];
        let odds = &*ODDS;
        let theta = 2i32 << params.precision;
        let lr = params.recip_learning_rate as f64;
        let bias = if params.mixer_bias { 0.14 } else { 0. };
        let word = params.word_model;
        let mut output = vec![0; n * 7];
        let mut x = [Aligned([0.; W]); 7];
        for (position, ((&byte, ids), tids)) in input.iter().zip(&plan.bytes).zip(&plan.trans).enumerate() {
            for (i, column) in columns.iter().enumerate() {
                let preds: &[u16; 7] = column[position * 7..].first_chunk().unwrap();
                for j in 0..7 {
                    x[j].0[i] = odds[preds[j] as usize & (SCALE as usize - 1)];
                }
            }
            let [gi, si, ci, pi] = ids.map(|v| v as usize);
            let (mut g, mut s, mut c, mut p) = (arena[gi].0, arena[si].0, arena[ci].0, arena[pi].0);
            let mut comb = [0.; W];
            for i in 0..W {
                comb[i] = g[i] + s[i] + bias + c[i] + p[i];
            }
            let out: &mut [i32; 7] = (&mut output[position * 7..position * 7 + 7]).try_into().unwrap();
            let mut prefix = 1usize;
            for j in 0..7 {
                let bit = (byte >> (6 - j)) & 1;
                let xs = &x[j].0;
                let rows = tids.map(|r| r[j] as usize);
                let pre = &mut prefixes[prefix & 127].0;
                let mut w = [0.; W];
                for i in 0..W {
                    w[i] = comb[i] + pre[i];
                }
                for &row in &rows {
                    let t = &arena[row].0;
                    for i in 0..W {
                        w[i] += t[i];
                    }
                }
                for i in 0..W {
                    w[i] *= xs[i];
                }
                // Match the decoder's reduction order, excluding padding.
                // Only the word model repeats the final column's contribution.
                let mut logit = 0.;
                for &v in &w[..M] {
                    logit -= v;
                }
                if word {
                    logit -= w[M - 1] * 3.;
                }
                let prob = (((theta - 1) as f64 / (1. + rounded(logit).exp())) as i32) | 1;
                out[j] = if bit == 1 { prob } else { prob - theta };
                let error = (i32::from(bit) * theta - prob) as f64 / (f64::from(theta) * lr);
                // Keys can collide. Each addition must round separately in
                // selector order before the final double-rate update.
                for &row in &rows[..ROWS - 1] {
                    let t = &mut arena[row].0;
                    for i in 0..W {
                        t[i] += error * xs[i];
                    }
                }
                let mut d = [0.; W];
                for i in 0..W {
                    d[i] = error * xs[i];
                }
                for i in 0..W {
                    g[i] += d[i];
                    s[i] += d[i];
                    c[i] += d[i] * 0.5;
                    p[i] += d[i];
                    pre[i] += d[i];
                    comb[i] = g[i] + s[i] + bias + c[i] + p[i];
                }
                let t = &mut arena[rows[ROWS - 1]].0;
                for i in 0..W {
                    t[i] += d[i] * 2.;
                }
                prefix = prefix * 2 + bit as usize;
            }
            (arena[gi].0, arena[si].0, arena[ci].0, arena[pi].0) = (g, s, c, p);
        }
        output
    }
}

#[test]
fn compact_mixing_matches_independent_predictions() {
    use super::Predictor;

    // Exercise every 7-bit symbol, repeated prefixes, and irregular contexts.
    let mut input: Vec<u8> = (0..=127).collect();
    let mut random = 131u32;
    for _ in 0..160 {
        input.extend_from_slice(b"const e={f:'abc',g:[0]};");
        for _ in 0..9 {
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            input.push((random >> 25) as u8);
        }
    }
    let mut base = CompressionParams { lag3_pairs: false, ..CompressionParams::initial_search(32) };
    base.init_contexts();
    base.resolve().unwrap();
    let mut predictor = Predictor::default();
    let shared = predictor.features(&base, &input, 4).unwrap();
    for width in [29, 30] {
        for remap in [false, true] {
            let mut p = base.clone();
            if width == 29 {
                p.sparse_selectors.pop();
            }
            if remap {
                p.context_selectors.swap(0, 4);
                p.context_selectors.swap(1, 3);
                p.mixer_bias = false;
                p.fast_decode = true;
                p.precision = 14;
                p.recip_learning_rate = 321;
                p.pair_recip_learning_rate = p.recip_learning_rate;
            }
            assert_eq!(p.columns(), width);
            let independent = predictor.features(&p, &input, 1).unwrap();
            for keys in [vec![], vec![0], vec![28], vec![1, 3], vec![0, 0], vec![0, 0, 0], vec![7, 28, 3]] {
                p.transition_selectors = keys;
                p.validate().unwrap();
                let expected = independent.mix_prepared(&p, None);
                let actual = shared.mix(&p);
                assert_eq!(actual.len(), expected.len());
                let mismatch = actual.iter().zip(&expected).position(|(a, b)| a != b);
                assert_eq!(mismatch, None, "width={width} remap={remap} keys={:?}", p.transition_selectors);
            }
        }
    }

    // Without the word model the final sparse column gets ordinary weight.
    // Check both precision limits with the first and last transition aliased.
    let mut p = CompressionParams {
        lag3_pairs: false,
        word_model: false,
        transition_selectors: vec![1, 28, 1],
        ..CompressionParams::initial_search(32)
    };
    p.sparse_selectors.extend([63, 127, 255, 511, 1023]);
    p.resolve().unwrap();
    assert_eq!(p.columns(), 29);
    for data in [&input[..0], &input[..]] {
        let features = predictor.features(&p, data, 1).unwrap();
        for precision in [1, 21] {
            p.precision = precision;
            assert_eq!(features.mix(&p), features.mix_prepared(&p, None));
        }
    }
}
