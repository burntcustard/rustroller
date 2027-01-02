use rustroller::{BuildOptions, CompressionParams, DEFAULT_MEMORY_MIB, Optimization, Page, Phase, pack_html};
use std::fs;
use std::path::Path;
use std::process::Command;

const INLINE: &str = "<body><script></script>";

#[test]
fn context_budgets() {
    // The full predictor adds eighteen columns. Each doubling of the MiB
    // target adds one bit, and 2,048 MiB is capped below 2 GiB.
    for (limit, width, bytes) in [
        (512, 4, 380_000_000),
        (512, 8, 440_000_000),
        (1024, 4, 740_000_000),
        (1024, 8, 880_000_000),
        (2048, 4, 1_480_000_000),
        (2048, 8, 1_760_000_000),
    ] {
        let mut params = CompressionParams::initial_search(limit);
        params.sparse_selectors = (0..width).collect();
        params.resolve().unwrap();
        assert_eq!(params.context_bytes(), bytes, "limit={limit}, width={width}");
    }

    // Compare the complete array, including successor space and padding.
    for (target, bits, bytes) in [
        (32, 19, 38 << 20),
        (188, 21, 136_000_000),
        (189, 22, 248 << 20),
        (512, 23, 540_000_000),
        (1024, 24, 1_060_000_000),
        (2048, 25, 1984 << 20),
    ] {
        let mut params = CompressionParams::initial_search(target);
        params.resolve().unwrap();
        assert_eq!((params.context_bits, params.table_bytes()), (bits, bytes), "target={target}");
    }

    // The 64th observation needs a seventh count bit. At the same target
    // a 32-bit entry fits half as many contexts as the 16-bit layout.
    for (count, bits, bytes) in [(63, 23, 520_000_000), (64, 22, 520_000_000), (32767, 22, 520_000_000)] {
        let mut params = CompressionParams::initial_search(DEFAULT_MEMORY_MIB);
        params.model_max_count = count;
        let json = serde_json::to_string(&params).unwrap();
        let loaded = CompressionParams::from_json(&json).unwrap().unwrap();
        assert_eq!(loaded.context_bytes(), bytes);
        params.resolve().unwrap();
        assert_eq!(params.context_bits, bits);
        assert_eq!(params.context_bytes(), bytes);
    }

    // A two-digit allocation rounds up to 260,000,000 bytes, still
    // inside the 256 MiB target for all 29 columns at 22 bits.
    let mut tight = CompressionParams::initial_search(256);
    tight.sparse_selectors.pop();
    tight.resolve().unwrap();
    assert_eq!((tight.context_bits, tight.context_bytes()), (22, 260_000_000));

    // At 26 bits the complete allocation exceeds the 2,048 MiB target
    // capped below 2 GiB, so the width is rejected.
    let mut wide = CompressionParams::initial_search(2048);
    wide.context_bits = 26;
    assert!(wide.resolve().is_err());
    assert_eq!(wide.context_bytes(), u64::MAX);

    // Even a larger budget must respect the browser allocation limit.
    wide.max_memory_mib = 5000;
    wide.sparse_selectors.push(123);
    assert!(wide.resolve().is_err());
    assert_eq!(wide.context_bytes(), u64::MAX);

    let mut forced = CompressionParams::initial_search(32);
    forced.context_bits = 24;
    assert!(forced.resolve().is_err());
    assert_eq!(forced.context_bytes(), u64::MAX);
    assert!(CompressionParams::initial_search(0).resolve().is_err());
    for context_bits in [0, 24] {
        for sparse_selectors in [vec![], vec![1 << 31]] {
            let mut invalid = CompressionParams { context_bits, sparse_selectors, ..CompressionParams::default() };
            assert!(invalid.resolve().is_err());
            assert_eq!(invalid.context_bytes(), u64::MAX);
        }
    }

    let mut invalid = CompressionParams::initial_search(32);
    for selectors in [vec![0; 16], vec![u16::MAX; 17], vec![0; 17]] {
        invalid.context_selectors = selectors;
        assert!(invalid.resolve().is_err());
        assert_eq!(invalid.context_bytes(), u64::MAX);
    }
    invalid.context_selectors.clear();
    invalid.dictionary_order = vec![0; 129];
    assert!(invalid.resolve().is_err());

    let mut mixer = CompressionParams::initial_search(32);
    mixer.transition_selectors = vec![0];
    assert!(mixer.resolve().is_err()); // Lag-three pairs use a different transition table.
    mixer.lag3_pairs = false;
    for slots in [vec![0, 1, 2, 3], vec![mixer.sparse_selectors.len() as u8 + 18]] {
        mixer.transition_selectors = slots;
        assert!(mixer.resolve().is_err());
    }
}

#[test]
fn cli_discovery_is_deterministic_and_replayable() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{}", std::process::id()));
    fs::create_dir_all(dir.join("game")).unwrap();
    fs::write(dir.join("rustroller.json"), "unrelated parameters").unwrap();
    fs::write(dir.join("game/input.js"), "const value = 6 * 7;value+value;").unwrap();
    fs::write(dir.join("game/index.html"), "<body><script src=./input.js></script>").unwrap();
    let params_path = dir.join("game/rustroller.json");

    let command = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustroller"));
        cmd.current_dir(&dir);
        cmd
    };
    let cli = |args: &[&str]| command().arg("game/index.html").args(args).output().unwrap();

    for flag in ["-h", "--help", "-V", "--version"] {
        let out = cli(&[flag]);
        assert!(out.status.success());
        assert!(out.stderr.is_empty());
        let text = String::from_utf8(out.stdout).unwrap();
        if matches!(flag, "-h" | "--help") {
            assert!(text.starts_with("rustroller index.html [options]"));
            assert!(text.contains("-f, --fast-decode [B]"));
        } else {
            assert_eq!(text.trim_end(), env!("CARGO_PKG_VERSION"));
        }
    }
    assert!(!params_path.exists() && !dir.join("packed.zip").exists());

    let run = |args: &[&str]| {
        let out = cli(args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stats: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(stats["scriptBytes"], out.stdout.len() - INLINE.len());
        (out.stdout, stats)
    };

    let reject = |args: &[&str]| assert_eq!(cli(args).status.code(), Some(2), "{args:?}");
    reject(&["-o", "game/index.html"]);
    reject(&["--scores", "game/input.js"]);
    reject(&["-o", "game/./rustroller.json"]);
    reject(&["--scores", "./packed.zip"]);
    reject(&["--scores", "-o"]);
    reject(&["--memory=32", "-o", "."]);
    reject(&["-t", "1", "--threads=2"]);
    reject(&["--fast-decode", "--fast-decode"]);
    reject(&["-f", "--fast-decode"]);
    reject(&["--fast-decode", "-f"]);
    reject(&["-f", "123", "--fast-decode=123"]);
    for invalid in ["", "false", "0", "-1", "+2", "1.5", "13,312", "18446744073709551616"] {
        reject(&[&format!("--fast-decode={invalid}")]);
        reject(&["-f", invalid]);
    }
    reject(&["-O1", "-01"]);
    reject(&["-O2", "-OO"]);
    for flag in [
        "-O0",
        "-00",
        "-O3",
        "-O1=2",
        "--memory=0",
        "--memory=31",
        "--memory=2049",
        "--memory=8192",
        "--unknown",
        "--threads=257",
    ] {
        reject(&[flag]);
    }
    let archive = dir.join("packed.zip");
    assert!(!params_path.exists() && !archive.exists());

    let (original, stats) = run(&["-O1", "--memory=32", "--threads=1", "--scores", "one.json"]);
    let read = |file: &str| fs::read(dir.join(file)).unwrap();
    let json = |file| serde_json::from_slice::<serde_json::Value>(&read(file)).unwrap();
    let serial = json("one.json");
    let zip = read("packed.zip");
    assert_eq!(stats["zipBytes"], zip.len());
    assert_eq!(stats["threads"], 1);
    assert_eq!(stats["fastDecode"], false);
    assert_eq!(stats.get("zipLimit"), Some(&serde_json::Value::Null));
    assert_eq!(stats["overLimitBytes"], 0);
    assert!(stats.get("warning").is_none());
    assert!(stats["probes"].as_u64().unwrap() > 0);
    assert_eq!(stats["tableBytes"], 38 << 20);
    let winner = fs::read(&params_path).unwrap();
    let params = json("game/rustroller.json");
    assert!(!params.as_object().unwrap().keys().any(|key| key.to_ascii_lowercase().contains("memory")));
    assert!(params.get("contextBits").is_none());
    assert!(params.get("fastDecode").is_none());
    assert!(params.get("zipLimit").is_none());
    assert!(params.get("optimization").is_none());

    fs::write(&archive, "old build").unwrap();
    let (replay, stats) = run(&["-O2", "--memory=32", "--scores", "saved.json"]);
    let saved = json("saved.json");
    assert!(saved.get("screen").is_none());
    assert_eq!(saved["release"]["iterations"], zopfli::ITERATIONS);
    assert_eq!(stats["selectedIterations"], saved["release"]["selectedIterations"]);
    assert_eq!(stats["keptFirst"], stats["selectedIterations"] == zopfli::STEP);
    assert_eq!(read("packed.zip"), zip);
    assert_eq!(replay, original);
    assert_eq!(stats["memoryMiB"], 32);
    assert_eq!(stats["probes"], 0);
    assert_eq!(stats["candidates"], 1);

    let (fast, stats) = run(&["--fast-decode", "--memory=32"]);
    assert_ne!(fast, original);
    assert_eq!(stats["fastDecode"], true);
    assert_eq!(stats["memoryMiB"], 32);
    assert_eq!(stats.get("zipLimit"), Some(&serde_json::Value::Null));
    assert_eq!(stats["probes"], 0);
    assert_eq!(stats["tableBytes"], 38 << 20);
    let fast_zip = read("packed.zip");
    let (short, stats) = run(&["-f", "--memory=32"]);
    assert_eq!(stats["fastDecode"], true);
    assert_eq!(short, fast);
    assert_eq!(read("packed.zip"), fast_zip);

    // An explicit budget forces the fast decoder even if the ZIP exceeds the limit.
    let limit = fast_zip.len() - 1;
    let (forced, stats) = run(&["-m", "32", &format!("-f={limit}")]);
    assert_eq!(forced, fast);
    assert_eq!(read("packed.zip"), fast_zip);
    assert_eq!(stats["fastDecode"], true);
    assert_eq!(stats["memoryMiB"], 32);
    assert_eq!(stats["zipLimit"], limit);
    assert_eq!(stats["overLimitBytes"], 1);
    assert_eq!(stats["warning"], "ZIP exceeds the limit by 1 byte.");

    let (auto, stats) = run(&["-f"]);
    assert_eq!(stats["fastDecode"], true);
    assert_eq!(stats["memoryMiB"], 32);
    assert_eq!(stats["zipLimit"], 13_312);
    assert_eq!(stats["overLimitBytes"], 0);
    assert_eq!(stats["probes"], 0);
    let auto_zip = read("packed.zip");
    let (exact, stats) = run(&["--fast-decode", &auto_zip.len().to_string()]);
    assert_eq!(exact, auto);
    assert_eq!(read("packed.zip"), auto_zip);
    assert_eq!(stats["zipLimit"], auto_zip.len());
    assert_eq!(stats["overLimitBytes"], 0);
    assert!(stats.get("warning").is_none());

    // A filename can follow the flag directly. Use -- for a numeric filename.
    fs::copy(dir.join("game/index.html"), dir.join("game/123")).unwrap();
    for args in [&["-f", "index.html"][..], &["-f", "--", "123"]] {
        let out = command().current_dir(dir.join("game")).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.stdout, auto);
    }

    let (smallest, stats) = run(&["--fast-decode=1"]);
    let smallest_zip = read("packed.zip");
    let over = smallest_zip.len() - 1;
    assert_eq!(stats["zipLimit"], 1);
    assert_eq!(stats["overLimitBytes"], over);
    assert_eq!(stats["warning"], format!("ZIP exceeds the limit by {over} bytes."));
    let memory = format!("--memory={}", stats["memoryMiB"]);
    let mut selected = vec![memory.as_str()];
    if stats["fastDecode"] == true {
        selected.push("-f");
    }
    assert_eq!(run(&selected).0, smallest);
    assert_eq!(read("packed.zip"), smallest_zip);
    assert!(smallest_zip.len() < auto_zip.len());
    let (fitting, stats) = run(&["-f", &smallest_zip.len().to_string(), "-t", "1"]);
    assert_eq!(fitting, smallest);
    assert_eq!(read("packed.zip"), smallest_zip);
    assert_eq!(stats["overLimitBytes"], 0);
    assert!(stats.get("warning").is_none());

    // Reuse the same parameters at the default budget without a new search.
    let (_, stats) = run(&[]);
    assert_eq!(stats["memoryMiB"], DEFAULT_MEMORY_MIB);
    assert_eq!(stats["tableBytes"], 540_000_000);
    assert_eq!(stats["probes"], 0);
    assert_eq!(fs::read(&params_path).unwrap(), winner);

    #[cfg(unix)]
    {
        fs::hard_link(dir.join("game/input.js"), dir.join("linked.js")).unwrap();
        for flag in ["-o", "--scores"] {
            reject(&[flag, "linked.js"]);
        }
    }

    // Failure to stage any part of the build must leave the previous release intact.
    for locked in [&archive, &params_path] {
        fs::write(locked, "").unwrap();
        let original = fs::metadata(locked).unwrap().permissions();
        let mut permissions = original.clone();
        permissions.set_readonly(true);
        fs::set_permissions(locked, permissions).unwrap();
        reject(&["--memory=32", "-o", "out.js", "--scores", "scores.json"]);
        fs::set_permissions(locked, original).unwrap();
        assert!(!dir.join("out.js").exists() && !dir.join("scores.json").exists());
        assert!(fs::read(locked).unwrap().is_empty());
        if locked == &archive {
            fs::write(&archive, "previous").unwrap();
        }
    }
    assert_eq!(read("packed.zip"), b"previous");
    assert!(!fs::read_dir(&dir).unwrap().any(|f| f.unwrap().path().extension().is_some_and(|e| e == "tmp")));

    // A blank parameter file must trigger the same search as a missing file.
    fs::write(&params_path, "  \n").unwrap();
    fs::remove_file(&archive).unwrap();
    let (html, _) = run(&["-01", "-m", "32", "-t=3", "-s", "three.json", "-o", "three.zip"]);
    assert_eq!(html, original);
    assert_eq!(fs::read(&params_path).unwrap(), winner);
    let parallel = json("three.json");
    assert_eq!(parallel["screen"]["threads"], 3);
    assert_eq!(serial["rounds"], parallel["rounds"]);
    assert_eq!(serial["screen"]["sizes"], parallel["screen"]["sizes"]);
    assert_eq!(serial["sizes"], parallel["sizes"]);
    assert_eq!(read("three.zip"), zip);
    assert!(!archive.exists());

    assert_eq!(read("rustroller.json"), b"unrelated parameters");

    for invalid in ["{", "[]", r#"{"unknown": true}"#, r#"{"precision": 22}"#, r#"{"ansOffset": 4194304}"#] {
        fs::write(&params_path, invalid).unwrap();
        let out = cli(&[]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("rustroller.json"));
        assert_eq!(fs::read(&params_path).unwrap(), invalid.as_bytes());
    }

    fs::write(&params_path, "{}").unwrap();
    // At 186 MiB dropping one selector lets each column grow from 21 to 22 bits.
    let (refined, stats) = run(&["-02", "--memory=186", "--threads=2", "-s", "refined.json"]);
    let report = json("refined.json");
    assert_eq!(stats["candidates"], 1);
    assert_eq!(stats["threads"], report["release"]["threads"]);
    assert!(report.get("screen").is_none());
    assert_eq!(report["rounds"][2]["phase"], "predictors");
    assert_eq!(report["rounds"][2]["params"].as_array().unwrap().len(), 45);
    let extra = &report["rounds"][3];
    assert_eq!(extra["phase"], "refine");
    let sizes = extra["sizes"].as_array().unwrap();
    assert!(sizes.len() > 1);
    let i = extra["winner"].as_u64().unwrap() as usize;
    assert_eq!(stats["zipBytes"], sizes[i]);
    assert_eq!(stats["zipBytes"].as_u64(), sizes.iter().filter_map(serde_json::Value::as_u64).min());
    let params = json("game/rustroller.json");
    assert_eq!(extra["params"][i], params);
    assert_eq!(params["sparseSelectors"].as_array().unwrap().len(), 11);
    let zip = read("packed.zip");
    let (replay, stats) = run(&["-OO", "-m", "186"]);
    assert_eq!(stats["probes"], 0);
    assert_eq!(refined, replay);
    assert_eq!(read("packed.zip"), zip);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rejects_invalid_script_inputs() {
    let options = BuildOptions::default();
    for page in [
        INLINE,
        "<!--<script>1</script>-->",
        "<script src=https://example.org/app.js></script>",
        "<script src=../outside.js></script>",
        "<script>1",
        "<script>1</script><script>2</script>",
    ] {
        assert!(pack_html(page, &options).is_err());
        assert!(Page::parse_inline(page).is_err());
    }

    // Module metadata is valid in the original script but unavailable inside eval.
    let saved = BuildOptions { params: Some(CompressionParams::default()), ..Default::default() };
    for module in [
        "<script type=module>if(true){} /x/.test('x'); console.log(import.meta.url)</script>",
        "<script type=module>const n=false ? 1 : {} / import.meta.url.length / 2</script>",
        "<script type=module>const n=function(){} / import.meta.url.length / 2</script>",
    ] {
        let page = Page::parse_inline(module).unwrap();
        assert!(page.pack(&options).unwrap_err().contains("bundle import.meta"));
        assert!(page.pack(&saved).unwrap_err().contains("bundle import.meta"));
    }

    // Pasted input has no directory, even when the referenced file exists.
    assert!(Page::parse_inline("<script src=src/main.rs></script>").is_err());
    assert!(Page::parse_inline("<script>let a=1</script>").is_ok());
}

#[test]
fn finish_scores_every_offset_and_replays_the_winner() {
    let mut options = BuildOptions { max_memory_mib: Some(32), threads: 3, ..Default::default() };
    let source = "<body><script>let abc=4;abc*=abc;</script>";
    let result = pack_html(source, &options).unwrap();
    let scores = result.scores;
    let rounds = &scores.rounds;
    assert!(rounds.iter().map(|r| r.phase).eq([Phase::Proposals, Phase::Contexts, Phase::Predictors]));
    for round in rounds {
        assert_eq!(round.params.len(), round.sizes.len());
        assert_eq!(round.sizes[round.winner], *round.sizes.iter().min().unwrap());
    }

    let screen = scores.screen.unwrap();
    let release = scores.release;
    assert_eq!((screen.iterations, release.iterations), (24, 96));
    assert_eq!(release.sizes.len(), 7 * 33);
    for (first, last) in screen.sizes.iter().zip(&release.sizes) {
        assert!(last.unwrap() <= first.unwrap());
    }
    assert_eq!(release.sizes.iter().flatten().min(), Some(&result.zip.len()));
    assert_eq!(scores.sizes[scores.winner], Some(result.zip.len()));
    assert!(result.html.starts_with("<body><script>") && result.html.ends_with("</script>"));

    options.params = Some(result.params);
    let replay = pack_html(source, &options).unwrap();
    assert!(replay.scores.rounds.is_empty());
    assert_eq!(replay.zip, result.zip);

    options.max_memory_mib = None;
    let resized = pack_html(source, &options).unwrap();
    assert!(resized.scores.rounds.is_empty());
    assert_eq!(resized.params.max_memory_mib, DEFAULT_MEMORY_MIB);
    assert!(resized.params.context_bits > replay.params.context_bits);

    // Switching decoders alone must preserve the resolved prediction table.
    let width = resized.params.context_bits;
    let bytes = resized.params.context_bytes();
    options.params = Some(resized.params);
    options.max_memory_mib = Some(DEFAULT_MEMORY_MIB);
    options.fast_decode = true;
    let fast = pack_html(source, &options).unwrap();
    assert!(fast.params.fast_decode);
    assert_eq!(fast.params.context_bits, width);
    assert_eq!(fast.params.context_bytes(), bytes);
    assert_ne!(fast.html, resized.html);
    let json = serde_json::to_value(&fast.params).unwrap();
    assert!(json.get("fastDecode").is_none());
    options.params = Some(fast.params);
    assert_eq!(pack_html(source, &options).unwrap().zip, fast.zip);
    options.fast_decode = false;
    assert_eq!(pack_html(source, &options).unwrap().zip, resized.zip);

    // A missed target can trigger a second search with the regular decoder.
    // Saved parameters should reproduce the smallest ZIP even on a size tie.
    let mut automatic = BuildOptions { zip_limit: Some(1), threads: 4, ..Default::default() };
    let smallest = pack_html(source, &automatic).unwrap();
    assert!(!smallest.scores.rounds.is_empty());

    // The opening ZIP is ready even if cancellation precedes the first
    // layout batch. A missed target must not start a fallback search.
    let stopped = BuildOptions { optimization: Optimization::Infinite, zip_limit: Some(1), ..Default::default() };
    stopped.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let interrupted = pack_html(source, &stopped).unwrap();
    let first = BuildOptions { max_memory_mib: Some(32), fast_decode: true, ..Default::default() };
    let opening = pack_html(source, &first).unwrap();
    assert_eq!(interrupted.zip, opening.zip);
    assert_eq!(interrupted.params, opening.params);
    assert_eq!(interrupted.scores.rounds.len(), opening.scores.rounds.len());
    assert_eq!(interrupted.scores.sizes, [Some(opening.zip.len())]);
    assert_eq!(interrupted.scores.release.sizes, interrupted.scores.sizes);
    assert!(interrupted.scores.screen.is_none());

    // Reusing parameters must honor the same stop before the layout sweep.
    let saved = BuildOptions { params: Some(opening.params.clone()), ..stopped };
    let interrupted = pack_html(source, &saved).unwrap();
    assert_eq!(interrupted.zip, opening.zip);
    assert_eq!(interrupted.params, opening.params);
    assert!(interrupted.scores.rounds.is_empty());

    automatic.params = Some(smallest.params.clone());
    automatic.threads = 1;
    let replay = pack_html(source, &automatic).unwrap();
    assert!(replay.scores.rounds.is_empty());
    assert_eq!(replay.zip, smallest.zip);
    assert_eq!(replay.params, smallest.params);

    // A strong dictionary saving lets the search skip unabridged proposals.
    let names = (0..32).map(|i| format!("object.property{i}++;")).collect::<String>();
    let repeated = format!("<script>{}</script>", names.repeat(4));
    let mut options = BuildOptions { max_memory_mib: Some(32), threads: 1, ..Default::default() };
    for fast_decode in [false, true] {
        let options = BuildOptions { fast_decode, ..options.clone() };
        let built = pack_html(&repeated, &options).unwrap();
        assert!(built.scores.rounds[0].params.iter().all(|p| p.num_abbreviations > 0));
        // Even with no calls, sixteen repeated names can fill the marker
        // groups. Keep the four estimates and both original layouts as well.
        assert_eq!(built.scores.sizes.len(), (4 + 2 + 4) * 33);
        let parallel = pack_html(&repeated, &BuildOptions { threads: 4, ..options.clone() }).unwrap();
        assert_eq!(parallel.scores.sizes, built.scores.sizes);
        assert_eq!(parallel.zip, built.zip);
        let saved = BuildOptions { params: Some(built.params), ..options.clone() };
        assert_eq!(pack_html(&repeated, &saved).unwrap().zip, built.zip);
        assert_eq!(parallel.params, saved.params.unwrap());
    }

    // With no repeated words and a separate payload block, the four best
    // estimates compete with two opening layouts and twelve refinements.
    let data: Vec<_> = (0u32..256).map(|i| i.wrapping_mul(2_654_435_761)).collect();
    let source = format!("<script>let values={data:?}</script>");
    let serial = pack_html(&source, &options).unwrap();
    assert_eq!(serial.scores.sizes.len(), (4 + 2 + 12) * 257);
    assert_eq!(serial.scores.release.sizes, serial.scores.sizes);
    assert_eq!(serial.scores.sizes[serial.scores.winner], Some(serial.zip.len()));
    // Stopping immediately leaves the parallel opening and one serial
    // rebuild. The one reported candidate keeps its winning pass's threads.
    let stopped = BuildOptions { optimization: Optimization::Infinite, threads: 3, ..options.clone() };
    stopped.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let longer = pack_html(&source, &stopped).unwrap();
    assert!(longer.zip.len() <= serial.zip.len());
    let last = longer.scores.rounds.last().unwrap();
    assert_eq!(last.sizes.len(), 2);
    assert_eq!(last.params.last(), Some(&serial.params));
    assert_eq!(last.sizes.last(), Some(&serial.zip.len()));
    assert_eq!(last.sizes[last.winner], longer.zip.len());
    assert_eq!(last.params[last.winner], longer.params);
    assert_eq!(last.sizes.iter().min(), Some(&longer.zip.len()));
    assert!(longer.scores.screen.is_none());
    assert_eq!(longer.scores.sizes, [Some(longer.zip.len())]);
    assert_eq!(longer.scores.release.sizes, longer.scores.sizes);
    assert_eq!(longer.scores.release.threads, longer.threads);
    if longer.zip.len() == serial.zip.len() {
        assert_eq!(longer.threads, stopped.threads);
        assert_eq!(longer.selected_iterations, serial.selected_iterations);
        assert_eq!(last.winner, last.sizes.len() - 1);
        assert_eq!(longer.zip, serial.zip);
    } else {
        assert_eq!(longer.threads, 1);
    }
    let anchor = BuildOptions { params: Some(last.params[0].clone()), ..options.clone() };
    assert_eq!(pack_html(&source, &anchor).unwrap().zip.len(), last.sizes[0]);
    let replay = BuildOptions { params: Some(longer.params), ..options.clone() };
    assert_eq!(pack_html(&source, &replay).unwrap().zip, longer.zip);
    // A small limit runs consecutive stages. With spare workers the
    // opening and mixer work overlaps other trials.
    for threads in [3, 16, 32] {
        options.threads = threads;
        let parallel = pack_html(&source, &options).unwrap();
        assert_eq!(serial.scores.rounds.len(), parallel.scores.rounds.len());
        for (a, b) in serial.scores.rounds.iter().zip(&parallel.scores.rounds) {
            assert_eq!(a.params, b.params);
            assert_eq!(a.sizes, b.sizes);
            assert_eq!(a.winner, b.winner);
        }
        assert_eq!(serial.scores.sizes, parallel.scores.sizes);
        assert_eq!(serial.params, parallel.params);
        assert_eq!(serial.zip, parallel.zip);
    }
    options.params = Some(serial.params);
    assert_eq!(pack_html(&source, &options).unwrap().zip, serial.zip);
}
