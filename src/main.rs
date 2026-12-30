#![forbid(unsafe_code)]

use rustroller::{BuildOptions, CompressionParams, Optimization, Page};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

const HELP: &str = "rustroller index.html [options]

  -f, --fast-decode [B] Set a ZIP target in bytes for faster decoding (default 13,312)
                        With -m, force the fast decoder and omit the default limit
                        Write the ZIP and warn if it exceeds the limit
  -h, --help            Show usage and options, then exit
  -m, --memory <MB>     Limit space for prediction cells (default 1024 decimal MB)
                        Successor storage and padding can make the array larger
  -o, --output <file>   Set the archive path if the filename ends in .zip
                        Otherwise, save a copy of the finished HTML to this file
  -O1, -01              Fast parameter search (default, targets under 1 second)
  -O2, -02              Thorough parameter search (targets under 20 seconds)
  -OO                   Infinite search (Ctrl+C saves the best ZIP and parameters)
  -s, --scores <file>   Write search parameters, ZIP sizes and winners as JSON
  -t, --threads <n>     Limit worker threads used for compression (1–256)
                        Default: 0 (use up to 16 based on available CPUs)
  -V, --version         Print the Rustroller version and exit

Pass HTML with one inline script or a local script src relative to the page.
Each build writes a ZIP. By default it replaces packed.zip in the working directory.
The finished HTML goes to stdout unless saved separately.
The first build saves rustroller.json beside the HTML. All levels reuse it.
Delete it to search again.
With stdin (-), scripts and rustroller.json use the working directory.";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Arguments {
    input: String,
    flags: HashMap<&'static str, String>,
    fast_decode: bool,
    zip_limit: Option<usize>,
    optimization: Optimization,
}

fn arguments() -> Result<Option<Arguments>> {
    let mut args = std::env::args().skip(1).peekable();
    let mut flags = HashMap::new();
    let mut input = None;
    let mut fast_decode = false;
    let mut zip_limit = None;
    let mut optimization = None;
    let mut literal = false;

    while let Some(arg) = args.next() {
        if literal || !arg.starts_with('-') || arg == "-" {
            if input.replace(arg).is_some() {
                return Err("expected one HTML file with an inline or local script".into());
            }
            continue;
        }

        let level = match arg.as_str() {
            "-O1" | "-01" => Some(Optimization::Fast),
            "-O2" | "-02" => Some(Optimization::Thorough),
            "-OO" => Some(Optimization::Infinite),
            _ => None,
        };
        if let Some(level) = level {
            if optimization.replace(level).is_some() {
                return Err("duplicate optimization level".into());
            }
            continue;
        }

        let (key, value) = arg.split_once('=').map_or((arg.as_str(), None), |(k, v)| (k, Some(v.to_owned())));
        let key = match key {
            "--" if value.is_none() => {
                literal = true;
                continue;
            }
            "-f" | "--fast-decode" => {
                if fast_decode {
                    return Err("duplicate --fast-decode".into());
                }
                fast_decode = true;
                // Leave filenames and flags for the main loop. Use -- before an all-digit filename.
                let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
                if let Some(limit) = value.or_else(|| args.next_if(|arg| digits(arg))) {
                    zip_limit = Some(
                        limit
                            .parse::<usize>()
                            .ok()
                            .filter(|&n| n > 0 && digits(&limit))
                            .ok_or("--fast-decode expects a positive whole number of ZIP bytes")?,
                    );
                }
                continue;
            }
            "-h" | "--help" if value.is_none() => {
                println!("{HELP}");
                return Ok(None);
            }
            "-V" | "--version" if value.is_none() => {
                println!("{}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "-m" | "--memory" => "--memory",
            "-o" | "--output" => "--output",
            "-s" | "--scores" => "--scores",
            "-t" | "--threads" => "--threads",
            _ => return Err(format!("unknown option {arg}").into()),
        };

        let value = value
            .or_else(|| args.next().filter(|s| !s.starts_with('-')))
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("missing value for {key}"))?;
        if flags.insert(key, value).is_some() {
            return Err(format!("duplicate {key}").into());
        }
    }

    Ok(Some(Arguments {
        input: input.ok_or(HELP)?,
        flags,
        fast_decode,
        zip_limit,
        optimization: optimization.unwrap_or_default(),
    }))
}

fn read_params(path: &Path) -> Result<Option<CompressionParams>> {
    let display = path.display();
    let text = match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{display}: {e}").into()),
        Ok(s) => s,
    };

    CompressionParams::from_json(&text).map_err(|e| format!("{display}: {e}").into())
}

// Stage each file in its own directory so publication never truncates a linked file.
struct Output<'a> {
    path: &'a Path,
    temp: PathBuf,
}

impl<'a> Output<'a> {
    fn stage(path: &'a Path, bytes: &[u8]) -> Result<Self> {
        let error = |e: io::Error| format!("{}: {e}", path.display());
        let permissions = match fs::symlink_metadata(path) {
            Ok(m) if !m.is_file() || m.permissions().readonly() => {
                return Err(format!("{}: expected a writable file", path.display()).into());
            }
            Ok(m) => {
                fs::File::options().write(true).open(path).map_err(error)?;
                Some(m.permissions())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(error(e).into()),
        };

        let mut temp = path.to_path_buf();
        temp.as_mut_os_string().push(format!(".{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&temp).map_err(error)?;
        let staged = Self { path, temp };
        if let Some(permissions) = permissions {
            file.set_permissions(permissions).map_err(error)?;
        }
        file.write_all(bytes).map_err(error)?;
        Ok(staged)
    }

    // Serialize only the final check and rename. In particular, never hold
    // a lock while searching or waiting for a caller to drain stdout.
    fn publish_params(self) -> Result<()> {
        // Publish a missing file atomically without replacing another writer's
        // parameters. Drop removes the temporary name.
        if fs::hard_link(&self.temp, self.path).is_ok() {
            return Ok(());
        }

        // Blank files and filesystems without hard links need a locked recheck.
        let path = self.path.with_extension("json.lock");
        let open = || match fs::File::create_new(&path) {
            Ok(file) => Ok((file, true)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if !path.symlink_metadata()?.is_file() {
                    return Err(io::Error::other("expected a regular lock file"));
                }
                fs::File::open(&path).map(|file| (file, false))
            }
            Err(e) => Err(e),
        };
        let (lock, created) = match open() {
            Ok(lock) => lock,
            // Another writer may finish and remove its lock between create_new and open.
            Err(e) if e.kind() == io::ErrorKind::NotFound && read_params(self.path)?.is_some() => return Ok(()),
            Err(e) => return Err(format!("{}: {e}", path.display()).into()),
        };

        let result = (|| {
            lock.lock()?;
            if read_params(self.path)?.is_none() {
                self.publish()?;
            }
            Ok(())
        })();
        if created {
            let _ = fs::remove_file(path);
        }
        result
    }

    fn publish(mut self) -> Result<()> {
        fs::rename(&self.temp, self.path).map_err(|e| format!("{}: {e}", self.path.display()))?;
        self.temp.clear();
        Ok(())
    }
}

impl Drop for Output<'_> {
    fn drop(&mut self) {
        if !self.temp.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

fn distinct<'a>(files: impl Iterator<Item = &'a Path>) -> Result<()> {
    let mut paths = HashSet::new();
    #[cfg(unix)]
    let mut inodes = HashSet::new();

    for p in files {
        let resolved = if p.exists() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let metadata = fs::metadata(p)?;
                if !inodes.insert((metadata.dev(), metadata.ino())) {
                    return Err("use distinct input and output paths".into());
                }
            }
            fs::canonicalize(p)?
        } else {
            let parent = p.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            fs::canonicalize(parent)?.join(p.file_name().ok_or("expected a file name")?)
        };
        if !paths.insert(resolved) {
            return Err("use distinct input and output paths".into());
        }
    }
    Ok(())
}

fn run() -> Result<()> {
    let Some(Arguments { input, flags, fast_decode, zip_limit, optimization }) = arguments()? else { return Ok(()) };
    let path = |k: &str| flags.get(k).map(String::as_str);
    let dir = Path::new(&input).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let params_path = dir.join("rustroller.json");
    let params = read_params(&params_path)?;
    let (zip, text) = match path("--output").map(Path::new) {
        Some(file) if file.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("zip")) => (file, None),
        file => (Path::new("packed.zip"), file),
    };

    let number =
        |key: &str| path(key).map(|s| s.parse::<u32>().map_err(|_| format!("invalid value for {key}"))).transpose();
    let max_memory_mb = number("--memory")?;
    if max_memory_mb == Some(0) {
        return Err("--memory requires a positive number of decimal MB".into());
    }
    let options = BuildOptions {
        params,
        fast_decode,
        zip_limit,
        max_memory_mb,
        threads: number("--threads")?.unwrap_or(0) as usize,
        optimization,
        ..Default::default()
    };

    // Node can't send a catchable SIGINT on Windows. The npm API and benchmark
    // can leave stdin open after the HTML and close it to request a finish.
    let input_bytes = if optimization == Optimization::Infinite {
        std::env::var("RUSTROLLER_STDIN_BYTES").ok().map(|n| n.parse()).transpose()?
    } else {
        None
    };
    let html = if input == "-" {
        io::read_to_string(io::stdin().take(input_bytes.unwrap_or(u64::MAX)))?
    } else {
        fs::read_to_string(&input).map_err(|e| format!("{input}: {e}"))?
    };
    let page = Page::parse(&html, dir)?;
    distinct(
        path("--scores")
            .into_iter()
            .chain((input != "-").then_some(input.as_str()))
            .map(Path::new)
            .chain(page.script_path())
            .chain(text)
            .chain([params_path.as_path(), zip]),
    )?;

    #[cfg(not(target_arch = "wasm32"))]
    if options.params.is_none() && optimization == Optimization::Infinite {
        use std::sync::atomic::Ordering;

        signal_hook::flag::register(signal_hook::consts::SIGINT, options.stop.clone())?;
        if input_bytes.is_some() {
            let stop = options.stop.clone();
            std::thread::Builder::new().spawn(move || {
                let _ = io::stdin().read(&mut [0]);
                stop.store(true, Ordering::Relaxed);
            })?;
        }
    }

    let result = page
        .pack(&options)
        .map_err(|e| if options.params.is_some() { format!("using {}: {e}", params_path.display()) } else { e })?;
    let params = &result.params;
    let scores = &result.scores;

    // Stage everything, then resolve the parameter file lock before publishing other files. Publish the ZIP last.
    let mut files = Vec::new();
    if options.params.is_none() && read_params(&params_path)?.is_none() {
        files.push(Output::stage(&params_path, &serde_json::to_vec_pretty(params)?)?);
    }
    if let Some(file) = path("--scores") {
        files.push(Output::stage(Path::new(file), &serde_json::to_vec(scores)?)?);
    }
    if let Some(file) = text {
        files.push(Output::stage(file, result.html.as_bytes())?);
    }
    files.push(Output::stage(zip, &result.zip)?);

    if text.is_none() {
        let mut stdout = io::stdout().lock();
        stdout.write_all(result.html.as_bytes())?;
        stdout.flush()?;
    }
    for file in files {
        if file.path == params_path {
            file.publish_params()?;
        } else {
            file.publish()?;
        }
    }

    let zip_limit = options.zip_target();
    let over_limit = zip_limit.map_or(0, |limit| result.zip.len().saturating_sub(limit));
    let mut summary = json!({
        "encoder":"rust","scorer":"rust","threads":result.threads,"candidates":scores.sizes.len(),
        "finalists":scores.sizes.iter().flatten().count(),"finishMicros":scores.finish_micros,
        "selectedIterations":result.selected_iterations,"memoryMB":params.max_memory_mb,"contextBytes":params.context_bytes(),
        "fastDecode":params.fast_decode,"probes":scores.rounds.iter().map(|r|r.sizes.len()).sum::<usize>(),
        "zipLimit":zip_limit,"overLimitBytes":over_limit,
        "scriptBytes":result.script_bytes,"zipBytes":result.zip.len(),
        "ansOffset":params.ans_offset,"keptFirst":scores.release.kept_first
    });
    if over_limit > 0 {
        let unit = if over_limit == 1 { "byte" } else { "bytes" };
        summary["warning"] = json!(format!("ZIP exceeds the limit by {over_limit} {unit}."));
    }
    eprintln!("{summary}");
    Ok(())
}

fn main() -> ExitCode {
    // Keep the target and version in the executable so cross-platform packaging
    // can check a prebuilt binary without running it on the build host.
    std::hint::black_box(concat!("rustroller-bin:", env!("CARGO_PKG_VERSION"), ":", env!("RUSTROLLER_TARGET"), ";"));

    if let Err(err) = run() {
        eprintln!("rustroller: {err}");
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}
