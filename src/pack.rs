use crate::{
    CompressionParams, DEFAULT_MEMORY_MB,
    archive::archive,
    html::{Execution, Page},
    model::Predictor,
    optimize::{Finalist, Round, Search, discover, refine_fast},
    prepare::{Prepared, Program},
    rans::{encode, encode_many},
    render::render,
    score::{Pass, Scored, parallel, score},
};
use serde::Serialize;
use std::sync::{Arc, atomic::AtomicBool};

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
    /// Budget for prediction cells in decimal MB (default 1024).
    /// Successor storage and padding can make the decoder's array larger.
    pub max_memory_mb: Option<u32>,
    /// Maximum worker threads. Zero selects up to 16 based on available CPUs.
    pub threads: usize,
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

// Retain the chosen parse through search. Only the finalists need their
// Huffman trees tuned and their complete streams written and verified.
pub(crate) struct Candidate {
    pub html: String,
    pub params: CompressionParams,
    pub rounds: Vec<Round>,
    plan: zopfli::Plan,
    screen: Option<Pass>,
    release: Pass,
    script_bytes: usize,
    finish_micros: u64,
}

impl Candidate {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn size(&self) -> usize {
        self.plan.size + crate::archive::OVERHEAD
    }

    pub fn finalize(self) -> Result<BuildResult, String> {
        #[cfg(not(target_arch = "wasm32"))]
        let start = std::time::Instant::now();
        let Self { html, params, rounds, plan, screen, mut release, script_bytes, finish_micros } = self;
        let page = html.as_bytes();
        let zip = archive(page, &plan.encode(page))?;
        #[cfg(not(target_arch = "wasm32"))]
        let finish_micros = finish_micros + start.elapsed().as_micros() as u64;
        let Pass { winner, threads, selected_iterations, .. } = release;
        release.sizes[winner] = Some(zip.len());
        let sizes = release.sizes.clone();
        let scores = Scores { winner, sizes, screen, release, rounds, finish_micros };
        Ok(BuildResult { script_bytes, html, zip, params, scores, threads, selected_iterations })
    }
}

impl Page<'_> {
    pub(crate) fn wrap(&self, script: &str) -> Result<String, String> {
        if script.as_bytes().windows(9).any(|s| {
            s[..8].eq_ignore_ascii_case(b"</script")
                && matches!(s[8], b'\t' | b'\n' | b'\x0c' | b'\r' | b' ' | b'/' | b'>')
        }) {
            return Err("packed script contains an HTML closing script tag".into());
        }

        // A fresh classic script exposes lexical bindings to handlers and sets
        // document.currentScript even when execution waits for parsing to finish.
        let (before, after) = match self.execution {
            Execution::Eval => return Ok([&self.prefix, script, self.suffix].concat()),
            Execution::Classic => ("", ""),
            Execution::Deferred => ("document.addEventListener('readystatechange',()=>", ",{once:true})"),
        };
        let source = script.strip_prefix("eval").ok_or("expected an eval decoder")?;
        Ok(format!(
            "{}((s,t=document.createElement('script'))=>{before}{{for(let a of s.attributes)t.setAttributeNode(a.cloneNode());\
             t.text={source};s.replaceWith(t)}}{after})(document.currentScript){}",
            self.prefix, self.suffix
        ))
    }

    pub(crate) fn render(
        &self,
        prepared: &Prepared,
        params: &CompressionParams,
        masses: &[i32],
        quotes: &[u8],
    ) -> Result<String, String> {
        let payload = encode(masses, params.precision, params.ans_offset);
        self.wrap(&render(prepared, params, &payload, quotes)?)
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

        let max_memory_mb = options.max_memory_mb.unwrap_or(DEFAULT_MEMORY_MB);
        if let Some(mut params) = options.params.clone() {
            // Recalculate the context width when a rebuild changes the memory budget.
            if max_memory_mb != params.max_memory_mb {
                params.max_memory_mb = max_memory_mb;
                params.context_bits = 0;
            }
            return self.rebuild(params, thread_limit)?.finalize();
        }

        #[cfg(target_arch = "wasm32")]
        if options.optimization != Optimization::Fast {
            return Err("extended searches require a native build".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        let start = std::time::Instant::now();

        let initial = CompressionParams::initial_search(max_memory_mb);
        let mut search = discover(self, initial, thread_limit)?;
        // A separate payload block lets all offsets share the compressed
        // decoder. Otherwise every offset costs a whole-page ZIP search.
        let f = &search.finalists[0];
        let html = self.render(&f.input, &f.params, &f.masses, &f.quotes)?;
        let result = if zopfli::payload(html.as_bytes()).is_some() {
            // Preserve the original order for ties. Every refinement has
            // to beat the complete ZIPs of all earlier candidates.
            let extra = refine_fast(self, f, thread_limit)?;
            search.finalists.extend(extra);
            self.finish::<257>(search, thread_limit)
        } else {
            self.finish::<33>(search, thread_limit)
        }?;
        #[cfg(not(target_arch = "wasm32"))]
        if options.optimization != Optimization::Fast {
            return crate::refine::search(self, options, thread_limit.min(16), result, start);
        }
        result.finalize()
    }

    // Score contenders with the same parse search used for saved parameters.
    pub(crate) fn rebuild(&self, mut params: CompressionParams, threads: usize) -> Result<Candidate, String> {
        params.resolve_for_input(self.source.len())?;
        let input = Program::new(&self.source, params.dynamic_models != 0)?
            .abbreviate(params.num_abbreviations, &params.dictionary_order);
        let f = Predictor::default().features(&params, input.code.as_bytes(), threads)?;
        let masses = f.mix(&params);
        let saved = Finalist { params, masses, quotes: f.quotes, input };
        self.finish::<1>(Search { finalists: vec![saved], rounds: vec![] }, threads)
    }

    pub(crate) fn finish<const N: usize>(&self, search: Search, thread_limit: usize) -> Result<Candidate, String> {
        let Search { finalists, rounds } = search;
        // Each finalist's terminal states share its prediction stream.
        let initial = finalists[0].params.ans_offset;
        let states = offsets::<N>(initial);
        let candidate = |i: usize| CompressionParams { ans_offset: states[i % N], ..finalists[i / N].params.clone() };

        let encoded = parallel(finalists.len(), thread_limit, |i| {
            let f = &finalists[i];
            let precision = f.params.precision;
            Ok(encode_many(&f.masses, precision, states))
        })?;
        let payloads: Vec<_> = encoded.into_iter().flatten().collect();
        let render = |i: usize| {
            let finalist = &finalists[i / N];
            self.wrap(&render(&finalist.input, &candidate(i), &payloads[i], &finalist.quotes)?)
        };
        // Bare Wasm has no clock. The web worker times the whole build.
        #[cfg(not(target_arch = "wasm32"))]
        let start = std::time::Instant::now();
        let Scored { screen, release, plan, html } = score(finalists.len(), N, thread_limit, render)?;
        #[cfg(not(target_arch = "wasm32"))]
        let finish_micros = start.elapsed().as_micros() as u64;
        #[cfg(target_arch = "wasm32")]
        let finish_micros = 0;
        let params = candidate(release.winner);
        let script_bytes = html.len() - self.prefix.len() - self.suffix.len();
        Ok(Candidate { html, params, rounds, plan, screen, release, script_bytes, finish_micros })
    }
}
