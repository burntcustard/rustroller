use rustroller::{BuildOptions, CompressionParams, DEFAULT_MEMORY_MB, Page, Phase, pack_html};
use std::fs;
use std::path::Path;
use std::process::Command;

const INLINE: &str = "<body><script></script>";

#[test]
fn context_budgets() {
    let limits = [500, 512, 1000, 1024, 2000, 2048];

    // Five class models, two successor models and the word model add eight columns.
    for (width, expected_mb) in [(8, [420, 420, 810, 810, 1620, 1620]), (12, [252, 510, 510, 1020, 1020, 2040])] {
        for (limit, mb) in limits.into_iter().zip(expected_mb) {
            let mut params = CompressionParams::initial_search(limit);
            params.sparse_selectors = (0..width).collect();
            params.resolve().unwrap();
            assert_eq!(params.max_memory_mb, limit);
            let expected = mb * 1_000_000;
            assert_eq!(params.context_bytes(), expected, "limit={limit}, width={width}");
        }
    }

    for limit in [1, 11, 733, 999, 1536, 4801] {
        let mut params = CompressionParams::initial_search(limit);
        params.resolve().unwrap();
        assert!(params.context_bytes() <= u64::from(limit) * 1_000_000);
    }

    let mut forced = CompressionParams::initial_search(1);
    forced.context_bits = 24;
    assert!(forced.resolve().is_err());
    assert!(CompressionParams::initial_search(0).resolve().is_err());
    let mut invalid = CompressionParams { sparse_selectors: vec![1 << 31], ..CompressionParams::default() };
    assert!(invalid.resolve().is_err());
}

#[test]
fn cli_discovery_is_deterministic_and_replayable() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{}", std::process::id()));
    fs::create_dir_all(dir.join("game")).unwrap();
    fs::write(dir.join("rustroller.json"), "unrelated parameters").unwrap();
    fs::write(dir.join("game/input.js"), "const value = 6 * 7;value+value;").unwrap();
    fs::write(dir.join("game/index.html"), "<body><script src=./input.js></script>").unwrap();
    let params_path = dir.join("game/rustroller.json");

    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rustroller"))
            .current_dir(&dir)
            .arg("game/index.html")
            .args(args)
            .output()
            .unwrap()
    };

    let run = |args: &[&str]| {
        let out = cli(args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stats: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(stats["scriptBytes"], out.stdout.len() - INLINE.len());
        (out.stdout, stats)
    };

    assert!(!cli(&["-o", "game/index.html"]).status.success());
    assert!(!cli(&["--scores", "game/input.js"]).status.success());
    assert!(!cli(&["-o", "game/./rustroller.json"]).status.success());
    assert!(!cli(&["--scores", "./packed.zip"]).status.success());
    assert!(!cli(&["--scores", "-o"]).status.success());
    assert!(!cli(&["--memory=1", "-o", "."]).status.success());
    assert!(!cli(&["-t", "1", "--threads=2"]).status.success());
    let archive = dir.join("packed.zip");
    assert!(!params_path.exists() && !archive.exists());

    let (original, stats) = run(&["--memory=1", "--threads=1", "--scores", "one.json"]);
    let read = |file: &str| fs::read(dir.join(file)).unwrap();
    let json = |file| serde_json::from_slice::<serde_json::Value>(&read(file)).unwrap();
    let serial = json("one.json");
    let zip = read("packed.zip");
    assert_eq!(stats["zipBytes"], zip.len());
    assert_eq!(stats["threads"], 1);
    let rounds = serial["rounds"].as_array().unwrap();
    for round in rounds {
        let params = round["params"].as_array().unwrap();
        assert_eq!(params.len(), round["sizes"].as_array().unwrap().len());
        assert!(round["winner"].as_u64().unwrap() < params.len() as u64);
    }
    let predictors = rounds.iter().find(|r| r["phase"] == "predictors").unwrap();
    for field in
        ["wordModel", "classModels", "byteSuccessor", "pairSuccessor", "mixerBias", "transitionModel", "lag3Pairs"]
    {
        for enabled in [true, false] {
            assert!(predictors["params"].as_array().unwrap().iter().any(|params| params[field] == enabled), "{field}");
        }
    }
    assert_eq!(stats["candidates"], 132);
    assert!(stats["probes"].as_u64().unwrap() > 0);
    assert!(stats["contextBytes"].as_u64().unwrap() <= 1_000_000);
    let winner = fs::read(&params_path).unwrap();
    let params = json("game/rustroller.json");
    assert!(!params.as_object().unwrap().keys().any(|key| key.to_ascii_lowercase().contains("memory")));
    assert!(params.get("contextBits").is_none());

    fs::write(&archive, "old build").unwrap();
    let (replay, stats) = run(&["--memory=1", "--scores", "saved.json"]);
    let saved = json("saved.json");
    assert!(saved.get("screen").is_none());
    assert_eq!(saved["release"]["iterations"], 2000);
    assert_eq!(stats["selectedIterations"], saved["release"]["selectedIterations"]);
    assert_eq!(stats["keptFirst"], stats["selectedIterations"] == 100);
    assert_eq!(read("packed.zip"), zip);
    assert_eq!(replay, original);
    assert_eq!(stats["memoryMB"], 1);
    assert_eq!(stats["probes"], 0);
    assert_eq!(stats["candidates"], 1);

    // Reuse the same parameters at the default budget without a new search.
    let (_, stats) = run(&[]);
    assert_eq!(stats["memoryMB"], 1024);
    assert!((1_000_001..=1_024_000_000).contains(&stats["contextBytes"].as_u64().unwrap()));
    assert_eq!(stats["probes"], 0);
    assert_eq!(fs::read(&params_path).unwrap(), winner);

    #[cfg(unix)]
    {
        fs::hard_link(dir.join("game/input.js"), dir.join("linked.js")).unwrap();
        for flag in ["-o", "--scores"] {
            assert!(!cli(&[flag, "linked.js"]).status.success());
        }
    }

    // Failure to stage any part of the build must leave the previous release intact.
    for locked in [&archive, &params_path] {
        fs::write(locked, "").unwrap();
        let original = fs::metadata(locked).unwrap().permissions();
        let mut permissions = original.clone();
        permissions.set_readonly(true);
        fs::set_permissions(locked, permissions).unwrap();
        assert!(!cli(&["--memory=1", "-o", "out.js", "--scores", "scores.json"]).status.success());
        fs::set_permissions(locked, original).unwrap();
        assert!(!dir.join("out.js").exists() && !dir.join("scores.json").exists());
        assert!(fs::read(locked).unwrap().is_empty());
        if locked == &archive {
            fs::write(&archive, "previous").unwrap();
        }
    }
    assert_eq!(read("packed.zip"), b"previous");
    assert!(!fs::read_dir(&dir).unwrap().any(|f| f.unwrap().path().extension().is_some_and(|e| e == "tmp")));

    fs::remove_file(&params_path).unwrap();
    fs::remove_file(&archive).unwrap();
    run(&["-m", "1", "-t=3", "-s", "three.json", "-o", "three.zip"]);
    let parallel = json("three.json");
    assert_eq!(parallel["screen"]["threads"], 3);
    assert_eq!(serial["rounds"], parallel["rounds"]);
    assert_eq!(serial["screen"]["sizes"], parallel["screen"]["sizes"]);
    assert_eq!(serial["sizes"], parallel["sizes"]);
    assert_eq!(read("three.zip"), zip);
    assert!(!archive.exists());

    for empty in ["", "  \n", "{}"] {
        fs::write(&params_path, empty).unwrap();
        assert_eq!(run(&["--memory=1"]).0, original);
        assert_eq!(fs::read(&params_path).unwrap(), winner);
    }

    assert_eq!(read("rustroller.json"), b"unrelated parameters");

    for invalid in ["{", "[]", r#"{"unknown": true}"#, r#"{"precision": 22}"#, r#"{"ansOffset": 4194304}"#] {
        fs::write(&params_path, invalid).unwrap();
        let out = cli(&[]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("rustroller.json"));
        assert_eq!(fs::read(&params_path).unwrap(), invalid.as_bytes());
    }

    fs::remove_file(&params_path).unwrap();
    for flag in ["--memory=0", "--unknown", "--threads=257"] {
        assert!(!cli(&[flag]).status.success(), "{flag}");
    }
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

    // Pasted input has no directory, even when the referenced file exists.
    assert!(Page::parse_inline("<script src=src/main.rs></script>").is_err());
    assert!(Page::parse_inline("<script>let a=1</script>").is_ok());
}

#[test]
fn finish_rescores_first_and_tied_winners() {
    let mut options = BuildOptions { max_memory_mb: Some(1), threads: 3, ..Default::default() };
    let source = "<body><script>let abc=4;abc*=abc;</script>";
    let result = pack_html(source, &options).unwrap();
    let scores = result.scores;
    let first = &scores.rounds[0];
    assert_eq!(first.phase, Phase::Proposals);
    assert_eq!(first.params.len(), 8);
    let (on, off) = first.params.split_at(4);
    for (a, b) in on.iter().zip(off) {
        assert!(a.surprise && !b.surprise);
        assert_eq!(
            *b,
            CompressionParams { surprise: false, model_recip_base_count: b.model_recip_base_count, ..a.clone() }
        );
    }

    let screen = scores.screen.unwrap();
    let release = scores.release;
    assert_eq!((screen.iterations, release.iterations), (100, 2000));

    let best = screen.sizes[screen.winner].unwrap();
    assert_eq!(screen.sizes.len(), 132);
    for (i, size) in release.sizes.iter().enumerate() {
        assert_eq!(size.is_some(), i == 0 || screen.sizes[i] == Some(best));
    }
    assert!(result.zip.len() <= best);
    assert_eq!(scores.sizes[scores.winner], Some(result.zip.len()));
    assert!(result.html.starts_with("<body><script>") && result.html.ends_with("</script>"));

    options.params = Some(result.params);
    let replay = pack_html(source, &options).unwrap();
    assert!(replay.scores.rounds.is_empty());
    assert_eq!(replay.zip, result.zip);

    options.max_memory_mb = None;
    let resized = pack_html(source, &options).unwrap();
    assert!(resized.scores.rounds.is_empty());
    assert_eq!(resized.params.max_memory_mb, DEFAULT_MEMORY_MB);
    assert!(resized.params.context_bits > replay.params.context_bits);
}
