use crate::{
    CompressionParams, DEFAULT_MEMORY_MB,
    archive::archive,
    html::{Execution, Page},
    model::Predictor,
    optimize::{Finalist, Round, Search, discover, refine_fast},
    prepare::{Prepared, Program},
    rans::encode_many,
    render::{PAYLOAD_END, decoder_prefix},
    score::{Pass, Scored, parallel, score},
};
use serde::Serialize;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Search effort for a fresh build. Saved compression parameters bypass the search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Optimization {
    /// Compare a fixed set of candidates and their rANS offsets (-O1).
    #[default]
    Fast,
    /// Explore multiple models and dictionaries, targeting under 20 seconds (-O2).
    Thorough,
    /// Continue until the caller sets BuildOptions::stop (-OO).
    Infinite,
}

/// Controls for one build. The default starts a fresh search.
#[derive(Clone, Debug, Default)]
pub struct BuildOptions {
    pub optimization: Optimization,
    /// Set this flag to finish an extended search and return its best verified build.
    pub stop: Arc<AtomicBool>,
    /// Reuse saved compression parameters or search for them when omitted.
    pub params: Option<CompressionParams>,
    /// Choose a decoder and budget for faster decoding. An explicit memory
    /// budget forces the fast decoder at that budget.
    pub fast_decode: bool,
    /// Target size of the complete ZIP in bytes. Setting a target enables
    /// fast decoding. Automatic selection defaults to 13,312 bytes.
    pub zip_limit: Option<usize>,
    /// Budget for prediction cells in decimal MB (default 1024).
    /// Successor storage and padding can make the decoder's array larger.
    pub max_memory_mb: Option<u32>,
    /// Maximum worker threads. Zero selects up to 16 based on available CPUs.
    pub threads: usize,
}

impl BuildOptions {
    /// The effective ZIP target. Fixed budgets have no implicit size limit.
    pub fn zip_target(&self) -> Option<usize> {
        self.zip_limit.or_else(|| (self.fast_decode && self.max_memory_mb.is_none()).then_some(13_312))
    }
}

#[derive(Debug, Serialize)]
pub struct Scores {
    pub winner: usize,
    pub sizes: Vec<Option<usize>>,
    /// First checkpoint sizes for fresh searches. Every candidate advances.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<Pass>,
    pub release: Pass,
    pub rounds: Vec<Round>,
    pub finish_micros: u64,
}

/// The packed page, its ZIP and the parameters and scores from this build.
#[derive(Debug)]
pub struct BuildResult {
    pub script_bytes: usize,
    pub html: String,
    pub zip: Vec<u8>,
    /// Compression parameters used to produce this ZIP.
    pub params: CompressionParams,
    pub scores: Scores,
    /// Threads assigned to the compression pass that produced the winning ZIP.
    pub threads: usize,
    /// Winning Zopfli checkpoint before the final Huffman tree search.
    pub selected_iterations: u32,
}

impl<'a> Page<'a> {
    // Offsets change only the payload. Its digits (14..=77) cannot close
    // the template literal or spell </script, so check the decoder once.
    pub(crate) fn renderer(
        &'a self,
        prepared: &Prepared,
        params: &CompressionParams,
        quotes: &[u8],
    ) -> Result<impl Fn(&str) -> String + use<'a>, String> {
        let script = decoder_prefix(prepared, params, quotes, 0)?;
        if script.as_bytes().windows(9).any(|s| {
            s[..8].eq_ignore_ascii_case(b"</script")
                && matches!(s[8], b'\t' | b'\n' | b'\x0c' | b'\r' | b' ' | b'/' | b'>')
        }) {
            return Err("packed script contains an HTML closing script tag".into());
        }

        // A fresh classic script exposes lexical bindings to handlers and sets
        // document.currentScript even when execution waits for parsing to finish.
        let source = script.strip_prefix("eval").ok_or("expected an eval decoder")?;
        let classic = |before: &str, after: &str| {
            (
                format!(
                    "((s,t=document.createElement('script'))=>{before}{{for(let a of s.attributes)t.setAttributeNode(a.cloneNode());\
                     t.text={source}"
                ),
                format!(";s.replaceWith(t)}}{after})(document.currentScript)"),
            )
        };
        let (prefix, suffix) = match self.execution {
            Execution::Eval => (script, String::new()),
            Execution::Classic => classic("", ""),
            Execution::Deferred => classic("document.addEventListener('readystatechange',()=>", ",{once:true})"),
        };
        Ok(move |payload: &str| [self.prefix.as_ref(), &prefix, payload, PAYLOAD_END, &suffix, self.suffix].concat())
    }
}

// Try the incoming state first. An odd multiplier permutes the entire 22-bit range.
pub(crate) fn offsets<const N: usize>(initial: u32) -> [u32; N] {
    let mut rest = (1u32..).map(|i| i.wrapping_mul(2_654_435_761) & ((1 << 22) - 1)).filter(|&x| x != initial);
    std::array::from_fn(|i| if i == 0 { initial } else { rest.next().unwrap() })
}

/// Pack one HTML page, resolving local scripts from the working directory.
pub fn pack_html(page: &str, options: &BuildOptions) -> Result<BuildResult, String> {
    Page::parse(page, std::path::Path::new("."))?.pack(options)
}

impl Page<'_> {
    pub fn pack(&self, options: &BuildOptions) -> Result<BuildResult, String> {
        if self.source.is_empty() {
            return Err("no JavaScript to pack".into());
        }

        let thread_limit = match options.threads {
            0 => std::thread::available_parallelism().map_or(1, |n| n.get().min(16)),
            1..=256 => options.threads,
            _ => return Err("expected 0-256 threads".into()),
        };

        let target = options.zip_target();
        if target == Some(0) {
            return Err("expected a positive ZIP limit".into());
        }
        let auto = target.filter(|_| options.max_memory_mb.is_none());
        let max_memory_mb = options.max_memory_mb.unwrap_or(if auto.is_some() { 32 } else { DEFAULT_MEMORY_MB });
        let fast_decode = options.fast_decode || target.is_some();
        if let Some(mut params) = options.params.clone() {
            params.fast_decode = fast_decode;
            // Recalculate the context width when a rebuild changes the memory budget.
            if auto.is_some() || max_memory_mb != params.max_memory_mb {
                params.max_memory_mb = max_memory_mb;
                params.context_bits = 0;
            }
            let result = self.rebuild(params, thread_limit)?;
            return match auto {
                Some(limit) => self.choose_decoder(result, limit, thread_limit, || false),
                None => Ok(result),
            };
        }

        #[cfg(target_arch = "wasm32")]
        if options.optimization != Optimization::Fast {
            return Err("extended searches require a native build".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        let start = std::time::Instant::now();

        let stopped = || options.optimization != Optimization::Fast && options.stop.load(Ordering::Relaxed);
        let mut result = self.opening(max_memory_mb, fast_decode, thread_limit)?;
        if let Some(limit) = auto {
            result = self.choose_decoder(result, limit, thread_limit, stopped)?;
            // A model tuned for a tiny table can miss a target that the
            // ordinary search meets. Give that search a chance before warning.
            if result.zip.len() > limit && !stopped() {
                let regular = self.opening(DEFAULT_MEMORY_MB, false, thread_limit)?;
                let alternative = self.choose_decoder(regular, limit, thread_limit, stopped)?;
                if alternative.zip.len() < result.zip.len() {
                    result = alternative;
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if options.optimization != Optimization::Fast {
            let opening_size = result.zip.len();
            // A stopped decoder sweep already has a verified ZIP. Avoid
            // starting even the first rebuild of the extended search.
            if auto.is_none() || !stopped() {
                result = crate::refine::search(self, options, thread_limit.min(16), result, start)?;
            }
            // Improved parameters may now fit a faster layout.
            if let Some(limit) = auto
                && result.zip.len() < opening_size
                && !stopped()
            {
                result = self.choose_decoder(result, limit, thread_limit, stopped)?;
            }
            // Extended searches report one release candidate, even when the winner
            // came from an offset sweep with multiple checkpoints.
            let scores = &mut result.scores;
            scores.screen = None;
            scores.winner = 0;
            scores.sizes = vec![Some(result.zip.len())];
            scores.release.winner = 0;
            scores.release.sizes = scores.sizes.clone();
        }
        Ok(result)
    }

    fn opening(&self, max_memory_mb: u32, fast_decode: bool, thread_limit: usize) -> Result<BuildResult, String> {
        let initial = CompressionParams { fast_decode, ..CompressionParams::initial_search(max_memory_mb) };
        let (mut search, separate_payload) = discover(self, initial, thread_limit)?;
        // A separate payload block lets all offsets share the compressed
        // decoder. Otherwise every offset costs a whole-page ZIP search.
        if separate_payload {
            // Preserve the original order for ties. Every refinement has
            // to beat the complete ZIPs of all earlier candidates.
            let extra = refine_fast(self, &search.finalists[0], thread_limit)?;
            search.finalists.extend(extra);
            self.finish::<257>(search, thread_limit)
        } else {
            self.finish::<33>(search, thread_limit)
        }
    }

    // Score contenders with the same parse search used for saved parameters.
    pub(crate) fn rebuild(&self, mut params: CompressionParams, threads: usize) -> Result<BuildResult, String> {
        params.resolve_for_input(self.source.len())?;
        let input = Program::new(&self.source, params.dynamic_models != 0)?
            .abbreviate(params.num_abbreviations, &params.dictionary_order);
        let f = Predictor::default().features(&params, input.code.as_bytes(), threads)?;
        let masses = f.mix(&params);
        let saved = Finalist { params, masses, quotes: f.quotes, input };
        self.finish::<1>(Search { finalists: vec![saved], rounds: vec![] }, threads)
    }

    pub(crate) fn finish<const N: usize>(&self, search: Search, thread_limit: usize) -> Result<BuildResult, String> {
        let Search { mut finalists, rounds } = search;
        // Each finalist's terminal states share its prediction stream.
        let initial = finalists[0].params.ans_offset;
        let states = offsets::<N>(initial);
        let encoded = parallel(finalists.len(), thread_limit, |i| {
            let f = &finalists[i];
            let render = self.renderer(&f.input, &f.params, &f.quotes)?;
            Ok((render, encode_many(&f.masses, f.params.precision, states)))
        })?;
        let render = |i: usize| {
            let (render, payloads) = &encoded[i / N];
            render(&payloads[i % N])
        };
        // Bare Wasm has no clock. The web worker times the whole build.
        #[cfg(not(target_arch = "wasm32"))]
        let start = std::time::Instant::now();
        let Scored { screen, release, plan, html } = score(finalists.len(), N, thread_limit, render)?;
        let page = html.as_bytes();
        let zip = archive(page, &plan.encode(page))?;
        let Pass { winner, threads, selected_iterations, .. } = release;
        let sizes = release.sizes.clone();
        if sizes[winner] != Some(zip.len()) {
            return Err("scored size differs from the finished ZIP".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        let finish_micros = start.elapsed().as_micros() as u64;
        #[cfg(target_arch = "wasm32")]
        let finish_micros = 0;
        let mut params = finalists.swap_remove(winner / N).params;
        params.ans_offset = states[winner % N];
        let script_bytes = html.len() - self.prefix.len() - self.suffix.len();
        let scores = Scores { winner, sizes, screen, release, rounds, finish_micros };
        Ok(BuildResult { script_bytes, html, zip, params, scores, threads, selected_iterations })
    }
}
