use crate::{
    CompressionParams, DEFAULT_MEMORY_MB,
    archive::archive,
    html::{Execution, Page},
    model::Predictor,
    optimize::{Finalist, Round, Search, discover},
    prepare::{Prepared, prepare},
    rans::encode,
    render::render,
    score::{LEVELS, Pass, score},
};
use serde::Serialize;

/// Controls for one build. The default starts a fresh search.
#[derive(Clone, Debug, Default)]
pub struct BuildOptions {
    /// Reuse saved compression parameters or search for them when omitted.
    pub params: Option<CompressionParams>,
    /// Combined limit for the decoder's two context arrays in decimal MB. Defaults to 1024.
    pub max_memory_mb: Option<u32>,
    /// Maximum worker threads. Zero selects up to 16 based on available CPUs.
    pub threads: usize,
}

#[derive(Debug, Serialize)]
pub struct Scores {
    pub winner: usize,
    pub sizes: Vec<Option<usize>>,
    /// Only a fresh search needs to rank multiple pages.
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
    pub selected_iterations: u32,
}

impl Page<'_> {
    fn wrap(&self, script: &str) -> Result<String, String> {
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
fn offsets(initial: u32) -> impl Iterator<Item = u32> {
    std::iter::once(initial).chain(
        (1u32..).map(|i| i.wrapping_mul(2_654_435_761) & ((1 << 22) - 1)).filter(move |&x| x != initial).take(32),
    )
}

/// Pack one HTML page, resolving local scripts from the working directory.
pub fn pack_html(page: &str, options: &BuildOptions) -> Result<BuildResult, String> {
    Page::parse(page, std::path::Path::new("."))?.pack(options)
}

impl Page<'_> {
    pub fn pack(&self, options: &BuildOptions) -> Result<BuildResult, String> {
        let source = self.source.as_ref();
        if source.is_empty() {
            return Err("no JavaScript to pack".into());
        }

        let thread_limit = match options.threads {
            0 => std::thread::available_parallelism().map_or(1, |n| n.get().min(16)),
            1..=256 => options.threads,
            _ => return Err("expected 0-256 threads".into()),
        };

        let max_memory_mb = options.max_memory_mb.unwrap_or(DEFAULT_MEMORY_MB);
        let Search { finalists, rounds } = if let Some(mut params) = options.params.clone() {
            // Recalculate the context width when a rebuild changes the memory budget.
            if max_memory_mb != params.max_memory_mb {
                params.max_memory_mb = max_memory_mb;
                params.context_bits = 0;
            }
            params.resolve()?;

            let input = prepare(source, params.dynamic_models != 0, params.num_abbreviations)?;
            let f = Predictor::default().features(&params, input.code.as_bytes(), thread_limit)?;
            let masses = f.mix(&params);
            let saved = Finalist { params, masses, quotes: f.quotes, input };
            Search { finalists: vec![saved], rounds: vec![] }
        } else {
            let initial = CompressionParams::initial_search(max_memory_mb);
            discover(source, self, initial, thread_limit)?
        };

        // Each finalist's terminal states share its prediction stream.
        let initial = finalists[0].params.ans_offset;
        let states: Vec<_> = if rounds.is_empty() { vec![initial] } else { offsets(initial).collect() };
        let candidate = |i: usize| CompressionParams {
            ans_offset: states[i % states.len()],
            ..finalists[i / states.len()].params.clone()
        };
        let render = |i: usize| {
            let finalist = &finalists[i / states.len()];
            self.render(&finalist.input, &candidate(i), &finalist.masses, &finalist.quotes)
        };
        let total = finalists.len() * states.len();
        let mut ids: Vec<_> = (0..total).collect();
        let score = |ids: &[usize], levels: &[u64]| score(total, ids, thread_limit, levels, render);

        // Screening skips the extra Huffman search. Revisit its checkpoint in
        // every release run so saved parameters reproduce the same stream.
        let mut screen = if ids.len() > 1 {
            let first = score(&ids, &LEVELS[..1])?;
            let pass = &first.pass;
            ids.retain(|&i| i == 0 || pass.sizes[i] == pass.sizes[pass.winner]);
            Some(first)
        } else {
            None
        };

        // Bare Wasm has no clock. The web worker times the whole build.
        #[cfg(not(target_arch = "wasm32"))]
        let start = std::time::Instant::now();
        let mut last = score(&ids, LEVELS)?;
        #[cfg(not(target_arch = "wasm32"))]
        let finish_micros = start.elapsed().as_micros() as u64;
        #[cfg(target_arch = "wasm32")]
        let finish_micros = 0;
        let best = match &mut screen {
            Some(first) if first.stream.len() < last.stream.len() => first,
            _ => &mut last,
        };
        let Pass { winner, threads, selected_iterations, .. } = best.pass;
        let html = std::mem::take(&mut best.html);
        let zip = archive(html.as_bytes(), &best.stream)?;
        let mut release = last.pass;
        let mut sizes = release.sizes.clone();
        sizes[winner] = Some(zip.len());
        release.kept_first = Some(u64::from(selected_iterations) == LEVELS[0]);

        let params = candidate(winner);
        let script_bytes = html.len() - self.prefix.len() - self.suffix.len();
        let screen = screen.map(|first| first.pass);
        let scores = Scores { winner, sizes, screen, release, rounds, finish_micros };
        Ok(BuildResult { script_bytes, html, zip, params, scores, threads, selected_iterations })
    }
}
