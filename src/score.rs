//! Score complete ZIPs. Preserve input order for ties, even when threads finish out of order.

use crate::archive::OVERHEAD;
use serde::Serialize;
use std::{
    cmp::Reverse,
    num::NonZeroU64,
    sync::Mutex,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};
use zopfli::PrefixCache;

// The last level is the iteration budget. Earlier levels are checkpoints.
pub const LEVELS: &[u64] = &[100, 200, 500, 1000, 2000];

pub fn parallel<T: Send>(
    len: usize,
    thread_limit: usize,
    task: impl Fn(usize) -> Result<T, String> + Sync,
) -> Result<Vec<T>, String> {
    if thread_limit == 1 || len <= 1 {
        return (0..len).map(task).collect();
    }

    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        let mut handles = Vec::new();
        let worker = || {
            let mut batch = Vec::new();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= len {
                    return Ok::<_, String>(batch);
                }
                batch.push((i, task(i)?));
            }
        };

        let mut status = (0..thread_limit.min(len)).try_for_each(|_| {
            handles.push(thread::Builder::new().spawn_scoped(scope, worker).map_err(|e| e.to_string())?);
            Ok(())
        });

        // Join every worker even on error. The scope would rethrow an unjoined panic.
        let mut results = Vec::with_capacity(len);
        for handle in handles {
            let batch = handle.join().unwrap_or_else(|_| Err("scoring thread failed".into()));
            status = status.and(batch.map(|items| results.extend(items)));
        }
        status?;

        results.sort_unstable_by_key(|p| p.0);
        Ok(results.into_iter().map(|(_, v)| v).collect())
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pass {
    pub winner: usize,
    pub sizes: Vec<Option<usize>>,
    pub threads: usize,
    pub iterations: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept_first: Option<bool>,
    pub selected_iterations: u32,
}

pub struct Scored {
    pub pass: Pass,
    pub stream: Vec<u8>,
    pub html: String,
}

pub fn score(
    total: usize,
    ids: &[usize],
    thread_limit: usize,
    levels: &[u64],
    render: impl Fn(usize) -> Result<String, String> + Sync,
) -> Result<Scored, String> {
    let (&iterations, checkpoints) = levels.split_last().ok_or("missing iteration count")?;
    let count = NonZeroU64::new(iterations).ok_or("zero iterations")?;
    let prefixes = PrefixCache::new(count, checkpoints);
    let mut threads = thread_limit.min(ids.len());
    // Keep only the winning page and stream. Comparing input positions makes
    // ties independent of the order workers finish in.
    let best = Mutex::new(None);
    let record = |i, html: &str, (stream, level): (Vec<u8>, u64)| {
        let size = stream.len() + OVERHEAD;
        let mut best = best.lock().unwrap();
        let key = (size, i, Reverse(level));
        if best.as_ref().is_none_or(|&(old, _, _)| key < old) {
            *best = Some((key, stream, html.to_owned()));
        }
        Ok(size)
    };

    // When there are more workers than finalists, split the pages into
    // independent blocks and start the longest ones first.
    let lengths = if ids.len() < thread_limit && !checkpoints.is_empty() {
        let pages = parallel(ids.len(), thread_limit, |i| render(ids[i]))?;
        let plans = parallel(ids.len(), thread_limit, |i| Ok(prefixes.plan(pages[i].as_bytes())))?;
        let mut tasks = Vec::new();
        for (i, plan) in plans.iter().enumerate() {
            for (block, len) in plan.lengths().enumerate() {
                tasks.push((Reverse(len), i, block));
            }
        }

        tasks.sort_unstable();
        threads = thread_limit.min(tasks.len());
        parallel(tasks.len(), thread_limit, |k| {
            let (_, i, block) = tasks[k];
            plans[i].solve(block);
            Ok(())
        })?;
        // Each distinct parse needs its own second split and final encoding.
        // Use the same thread budget now that the block workers have finished.
        let checks: Vec<_> =
            plans.iter().enumerate().flat_map(|(i, plan)| plan.checkpoints().map(move |c| (i, c))).collect();
        threads = threads.max(thread_limit.min(checks.len()));
        let sizes = parallel(checks.len(), thread_limit, |k| {
            let (i, check) = &checks[k];
            record(*i, &pages[*i], check.encode())
        })?;
        let mut lengths = vec![usize::MAX; ids.len()];
        for ((i, _), size) in checks.into_iter().zip(sizes) {
            lengths[i] = lengths[i].min(size);
        }
        lengths
    } else {
        parallel(ids.len(), thread_limit, |i| {
            let page = render(ids[i])?;
            record(i, &page, prefixes.plan(page.as_bytes()).encode())
        })?
    };

    let mut sizes = vec![None; total];
    for (&id, length) in ids.iter().zip(lengths) {
        sizes[id] = Some(length);
    }
    let ((_, index, Reverse(level)), stream, html) = best.into_inner().unwrap().ok_or("no pages")?;
    let winner = ids[index];
    let iterations = iterations as u32;
    let pass = Pass { winner, sizes, threads, iterations, kept_first: None, selected_iterations: level as u32 };
    Ok(Scored { pass, stream, html })
}

#[test]
fn joins_all_failed_workers() {
    assert_eq!(parallel::<()>(2, 2, |_| panic!()).unwrap_err(), "scoring thread failed");
}

#[test]
fn saved_build_can_keep_the_100_iteration_stream() {
    // Every later checkpoint costs one extra byte for this page.
    let page: String = (0..248).map(|i| format!("let a{i}={};", i * 5)).collect();
    let run = |threads, levels: &[u64]| score(1, &[0], threads, levels, |_| Ok(page.clone())).unwrap();
    let first = run(1, &[100]);

    for threads in [1, 2] {
        let saved = run(threads, LEVELS);
        assert_eq!(saved.pass.selected_iterations, 100);
        assert_eq!(saved.stream, first.stream);
    }
}

#[test]
fn tied_streams_prefer_first_candidate_then_latest_checkpoint() {
    // Iterations 5, 20 and 50 produce equally short streams with different bytes.
    let page: String = (0..23).map(|i| format!("let a{i}={};", i * 5)).collect();
    let run = |threads, levels: &[u64]| score(3, &[2, 0], threads, levels, |_| Ok(page.clone())).unwrap();
    let expected = run(1, &[50]);
    let early = run(1, &[5]);
    assert_eq!(early.stream.len(), expected.stream.len());
    assert_ne!(early.stream, expected.stream);

    for threads in [1, 4] {
        let scored = run(threads, &[1, 2, 5, 10, 20, 50]);
        assert_eq!(scored.pass.winner, 2);
        assert_eq!(scored.pass.selected_iterations, 50);
        assert_eq!(scored.pass.sizes, expected.pass.sizes);
        assert_eq!(scored.stream, expected.stream);
    }
}
