use rustroller::{DEFAULT_MEMORY_MB, PackOptions, Page, Phase, Settings, pack_html};
use std::fs;
use std::path::Path;
use std::process::Command;

const INLINE: &str = "<body><script></script>";

#[test]
fn context_budgets() {
    let limits = [500, 512, 1000, 1024, 2000, 2048];

    // Four extended contexts and one word model bring these to 16 and 20 columns.
    for (width, expected_mb) in [(11, [420, 420, 810, 810, 1620, 1620]), (15, [252, 510, 510, 1020, 1020, 2040])] {
        for (limit, mb) in limits.into_iter().zip(expected_mb) {
            let mut s = Settings::initial_search(limit);
            s.sparse_selectors = (0..width).collect();
            s.resolve().unwrap();
            let expected = mb * 1_000_000;
            assert_eq!(s.context_bytes(), expected, "limit={limit}, width={width}");
        }
    }

    for limit in [1, 11, 733, 999, 1536, 4801] {
        let mut s = Settings::initial_search(limit);
        s.resolve().unwrap();
        assert!(s.context_bytes() <= u64::from(limit) * 1_000_000);
    }

    let mut forced = Settings::initial_search(1);
    forced.context_bits = 24;
    assert!(forced.resolve().is_err());
    assert!(Settings::initial_search(0).resolve().is_err());
    let mut invalid = Settings { sparse_selectors: vec![1 << 31], ..Settings::default() };
    assert!(invalid.resolve().is_err());
}

#[test]
fn cli_discovery_is_deterministic_and_replayable() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{}", std::process::id()));
    fs::create_dir_all(dir.join("game")).unwrap();
    fs::write(dir.join("rustroller.json"), "unrelated settings").unwrap();
    fs::write(dir.join("game/input.js"), "const value = 6 * 7;value+value;").unwrap();
    fs::write(dir.join("game/index.html"), "<body><script src=./input.js></script>").unwrap();
    let config = dir.join("game/rustroller.json");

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
    assert!(!cli(&["--scores", "./game.zip"]).status.success());
    assert!(!cli(&["--scores", "-o"]).status.success());
    assert!(!cli(&["--memory=1", "-o", "."]).status.success());
    assert!(!cli(&["-t", "1", "--threads=2"]).status.success());
    let archive = dir.join("game.zip");
    assert!(!config.exists() && !archive.exists());

    let (original, stats) = run(&["--memory=1", "--threads=1", "--scores", "one.json"]);
    let read = |file: &str| fs::read(dir.join(file)).unwrap();
    let json = |file| serde_json::from_slice::<serde_json::Value>(&read(file)).unwrap();
    let serial = json("one.json");
    let zip = read("game.zip");
    assert_eq!(stats["zipBytes"], zip.len());
    assert_eq!(stats["threads"], 1);
    assert_eq!(serial["rounds"].as_array().unwrap().len(), 6);
    assert_eq!(stats["candidates"], 132);
    assert!(stats["probes"].as_u64().unwrap() > 0);
    assert!(stats["contextBytes"].as_u64().unwrap() <= 1_000_000);
    let winner = fs::read(&config).unwrap();
    let parameters = json("game/rustroller.json");
    assert!(parameters.get("allowFreeVars").is_none());
    assert!(parameters.get("maxMemoryMB").is_none());
    assert!(parameters.get("contextBits").is_none());

    fs::write(&archive, "old build").unwrap();
    let (replay, stats) = run(&["--memory=1", "--scores", "saved.json"]);
    let saved = json("saved.json");
    assert!(saved.get("screen").is_none());
    assert_eq!(saved["release"]["iterations"], 2000);
    assert_eq!(stats["selectedIterations"], saved["release"]["selectedIterations"]);
    assert_eq!(stats["keptFirst"], stats["selectedIterations"] == 100);
    assert_eq!(read("game.zip"), zip);
    assert_eq!(replay, original);
    assert_eq!(stats["memoryMB"], 1);
    assert_eq!(stats["probes"], 0);
    assert_eq!(stats["candidates"], 1);

    // Reuse the same parameters at the default budget without a new search.
    let (default_html, stats) = run(&[]);
    assert_eq!(stats["memoryMB"], 1024);
    assert!((1_000_001..=1_024_000_000).contains(&stats["contextBytes"].as_u64().unwrap()));
    assert_eq!(stats["probes"], 0);
    assert_eq!(fs::read(&config).unwrap(), winner);

    #[cfg(unix)]
    {
        fs::hard_link(dir.join("game/input.js"), dir.join("linked.js")).unwrap();
        for flag in ["-o", "--scores"] {
            assert!(!cli(&[flag, "linked.js"]).status.success());
        }
    }

    // Failure to stage any part of the build must leave the previous release intact.
    for locked in [&archive, &config] {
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
    assert_eq!(read("game.zip"), b"previous");
    assert!(!fs::read_dir(&dir).unwrap().any(|f| f.unwrap().path().extension().is_some_and(|e| e == "tmp")));

    fs::remove_file(&config).unwrap();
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
        fs::write(&config, empty).unwrap();
        assert_eq!(run(&["--memory=1"]).0, original);
        assert_eq!(fs::read(&config).unwrap(), winner);
    }

    let mut legacy = parameters;
    legacy["allowFreeVars"] = true.into();
    legacy["maxMemoryMB"] = 1.into();
    legacy["contextBits"] = 10.into();
    fs::write(&config, legacy.to_string()).unwrap();
    assert_eq!(run(&[]).0, default_html);
    assert_eq!(run(&["--memory=1"]).0, original);
    assert_eq!(json("game/rustroller.json"), legacy);
    assert_eq!(read("rustroller.json"), b"unrelated settings");

    for invalid in ["{", "[]", r#"{"unknown": true}"#, r#"{"precision": 22}"#, r#"{"ansOffset": 4194304}"#] {
        fs::write(&config, invalid).unwrap();
        let out = cli(&[]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("rustroller.json"));
        assert_eq!(fs::read(&config).unwrap(), invalid.as_bytes());
    }

    fs::remove_file(&config).unwrap();
    for flag in ["--memory=0", "--allow-free-vars", "--unknown", "--threads=257"] {
        assert!(!cli(&[flag]).status.success(), "{flag}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rejects_invalid_script_inputs_and_non_ascii_verbatim() {
    let mut opts = PackOptions::default();
    for page in [
        INLINE,
        "<!--<script>1</script>-->",
        "<script src=https://example.org/app.js></script>",
        "<script src=../outside.js></script>",
        "<script>1",
        "<script>1</script><script>2</script>",
    ] {
        assert!(pack_html(page, &opts).is_err());
        assert!(Page::parse_inline(page).is_err());
    }

    // Pasted input has no directory, even when the referenced file exists.
    assert!(Page::parse_inline("<script src=src/main.rs></script>").is_err());
    assert!(Page::parse_inline("<script>let a=1</script>").is_ok());

    opts.settings = Some(Settings { verbatim: true, ..Default::default() });
    assert!(pack_html("<script>☕</script>", &opts).is_err());
}

#[test]
fn finish_rescores_first_and_tied_winners() {
    let mut opts = PackOptions { max_memory_mb: Some(1), threads: 3, ..Default::default() };
    let source = "<body><script>let abc=4;abc*=abc;</script>";
    let result = pack_html(source, &opts).unwrap();
    let scores = result.scores;
    let first = &scores.rounds[0];
    assert_eq!(first.phase, Phase::Proposals);
    assert_eq!(first.models.len(), 16);
    let (on, off) = first.models.split_at(8);
    for (a, b) in on.iter().zip(off) {
        assert!(a.surprise && !b.surprise);
        assert_eq!(*b, Settings { surprise: false, model_recip_base_count: b.model_recip_base_count, ..a.clone() });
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

    opts.settings = Some(result.settings);
    let replay = pack_html(source, &opts).unwrap();
    assert!(replay.scores.rounds.is_empty());
    assert_eq!(replay.zip, result.zip);

    opts.max_memory_mb = None;
    let resized = pack_html(source, &opts).unwrap();
    assert!(resized.scores.rounds.is_empty());
    assert_eq!(resized.settings.max_memory_mb, DEFAULT_MEMORY_MB);
    assert!(resized.settings.context_bits > replay.settings.context_bits);
}
