use crate::{
    DEFAULT_MEMORY_MB, Settings,
    archive::archive,
    html::{Execution, Page},
    model::Predictor,
    optimize::{Round, discover},
    prepare::{Prepared, prepare},
    rans::encode,
    render::render,
    score::{LEVELS, Pass, parallel, score},
};
use serde::Serialize;

#[derive(Clone, Debug, Default)]
pub struct PackOptions {
    /// Reuse a previous build's parameters. Without them, optimize for this input.
    pub settings: Option<Settings>,
    /// Decoder memory budget for this build. Defaults to 1024 MB.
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

#[derive(Debug)]
pub struct Packed {
    pub script_bytes: usize,
    pub html: String,
    pub zip: Vec<u8>,
    pub settings: Settings,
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
        o: &Settings,
        masses: &[i32],
        quotes: &[u8],
    ) -> Result<String, String> {
        let payload = encode(masses, o.precision, o.ans_offset);
        self.wrap(&render(prepared, o, &payload, quotes)?)
    }
}

// Try the incoming state first. An odd multiplier permutes the entire 22-bit range.
fn offsets(initial: u32) -> impl Iterator<Item = u32> {
    std::iter::once(initial).chain(
        (1u32..).map(|i| i.wrapping_mul(2_654_435_761) & ((1 << 22) - 1)).filter(move |&x| x != initial).take(32),
    )
}

/// Pack one HTML page, resolving local scripts from the working directory.
pub fn pack_html(page: &str, opts: &PackOptions) -> Result<Packed, String> {
    Page::parse(page, std::path::Path::new("."))?.pack(opts)
}

impl Page<'_> {
    pub fn pack(&self, opts: &PackOptions) -> Result<Packed, String> {
        let source = self.source.as_ref();
        if source.is_empty() {
            return Err("no JavaScript to pack".into());
        }

        let thread_limit = match opts.threads {
            0 => std::thread::available_parallelism().map_or(1, |n| n.get().min(16)),
            1..=256 => opts.threads,
            _ => return Err("expected 0-256 threads".into()),
        };

        let memory = opts.max_memory_mb.unwrap_or(DEFAULT_MEMORY_MB);
        let (base, input, rounds) = if let Some(mut base) = opts.settings.clone() {
            // In-memory Rust callers can also pass a previously resolved model.
            if memory != base.max_memory_mb {
                base.max_memory_mb = memory;
                base.context_bits = 0;
            }
            base.resolve()?;

            let input = if base.verbatim {
                Prepared { code: source.to_owned(), abbrs: vec![], max_abbreviations: 0, restore_unicode: false }
            } else {
                prepare(source, base.dynamic_models != 0, base.num_abbreviations)?
            };
            (base, input, vec![])
        } else {
            let initial = Settings::initial_search(memory);
            discover(source, self, initial, thread_limit)?
        };

        // Offsets share a prediction stream. Render pages on demand so the HTML
        // surrounding the script isn't copied into 132 simultaneous buffers.
        let (pairs, states): (&[_], Vec<_>) = if opts.settings.is_some() {
            (&[(base.sse_logit_divisor, base.sse_prefix_stride)], vec![base.ans_offset])
        } else {
            (&[(3, 6), (3, 8), (4, 6), (4, 8)], offsets(base.ans_offset).collect())
        };
        let candidate = |i: usize| {
            let (sse_logit_divisor, sse_prefix_stride) = pairs[i / states.len()];
            Settings { sse_logit_divisor, sse_prefix_stride, ans_offset: states[i % states.len()], ..base.clone() }
        };
        let (masses, quotes) = {
            let features = Predictor::default().features(&base, input.code.as_bytes())?;
            let masses = parallel(pairs.len(), thread_limit, |i| Ok(features.mix(&candidate(i * states.len()))))?;
            (masses, features.quotes)
        };
        let render = |i: usize| self.render(&input, &candidate(i), &masses[i / states.len()], &quotes);
        let total = pairs.len() * states.len();
        let mut ids: Vec<_> = (0..total).collect();
        let score = |ids: &[usize], levels: &[u64]| score(total, ids, thread_limit, levels, render);

        // With one saved page, take the 100-iteration checkpoint inside the final run.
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
        let levels = if screen.is_some() { &LEVELS[1..] } else { LEVELS };
        let mut last = score(&ids, levels)?;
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

        let settings = candidate(winner);
        let script_bytes = html.len() - self.prefix.len() - self.suffix.len();
        let screen = screen.map(|first| first.pass);
        let scores = Scores { winner, sizes, screen, release, rounds, finish_micros };
        Ok(Packed { script_bytes, html, zip, settings, scores, threads, selected_iterations })
    }
}
