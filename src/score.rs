//! Score complete ZIPs. Preserve input order for ties, even when threads finish out of order.

use crate::archive::OVERHEAD;
use serde::Serialize;
use std::{
    sync::Mutex,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};
use zopfli::PrefixCache;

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
    pub screen: Option<Pass>,
    pub release: Pass,
    pub plan: zopfli::Plan,
    pub html: String,
}

pub fn score(
    prefixes: &PrefixCache,
    pages: usize,
    offsets: usize,
    thread_limit: usize,
    render: impl Fn(usize) -> String + Sync,
) -> Result<Scored, String> {
    let total = pages * offsets;
    let best = Mutex::new(None);
    // Interleave pages so each distinct decoder can start on its own worker.
    let lengths = parallel(total, thread_limit, |task| {
        let i = task % pages * offsets + task / pages;
        let html = render(i);
        // The plan already includes the fitted prefix and the cheaper
        // payload encoding. Only the winning stream needs to be emitted.
        let plan = prefixes.plan(html.as_bytes());
        let sizes = (i, plan.first_size + OVERHEAD, plan.size + OVERHEAD);
        let mut best = best.lock().unwrap();
        let key = (plan.size, i);
        if best.as_ref().is_none_or(|&(old, _, _)| key < old) {
            *best = Some((key, plan, html));
        }
        Ok(sizes)
    })?;

    let ((_, winner), plan, html) = best.into_inner().unwrap().ok_or("no pages")?;
    let threads = thread_limit.min(total);
    let mut first = vec![None; total];
    let mut sizes = vec![None; total];
    for (i, initial, size) in lengths {
        first[i] = Some(initial);
        sizes[i] = Some(size);
    }
    // The first checkpoint is diagnostic only. All offsets get the full search.
    let screen = (total > 1).then(|| Pass {
        winner: (0..total).min_by_key(|&i| first[i]).unwrap(),
        sizes: first,
        threads,
        iterations: zopfli::STEP,
        kept_first: None,
        selected_iterations: zopfli::STEP,
    });
    let release = Pass {
        winner,
        sizes,
        threads,
        iterations: zopfli::ITERATIONS,
        kept_first: Some(plan.selected_iterations == zopfli::STEP),
        selected_iterations: plan.selected_iterations,
    };
    Ok(Scored { screen, release, plan, html })
}

#[test]
fn joins_all_failed_workers() {
    assert_eq!(parallel::<()>(2, 2, |_| panic!()).unwrap_err(), "scoring thread failed");
}

#[test]
fn ties_prefer_first_page_then_latest_checkpoint() {
    // No matches, so every search produces the same stream.
    let prefixes = PrefixCache::default();
    // A speculative prefix must not affect whole-page compression.
    prefixes.prepare(b"abc");
    let scored = score(&prefixes, 2, 3, 4, |_| "abcdef".into()).unwrap();
    assert_eq!(scored.release.winner, 0);
    assert_eq!(scored.release.selected_iterations, zopfli::ITERATIONS);
    let stream = scored.plan.encode(scored.html.as_bytes());
    assert_eq!(scored.release.sizes, vec![Some(stream.len() + OVERHEAD); 6]);

    // These prefixes tie at the first checkpoint. Fitting the dynamic
    // tree saves a byte on the second page, so the tie must not stand.
    let render = |i: usize| {
        let mut page: String = (0..9 + i).map(|j| format!("let a{j}={};", j * 5)).collect();
        page.push_str("(`");
        page.extend((14..78).map(char::from));
        if i == 0 {
            page.extend((14..18).map(char::from));
        }
        page.push_str("`))</script>");
        page
    };
    let archives = [0, 1].map(|i| {
        let page = render(i);
        let stream = PrefixCache::default().plan(page.as_bytes()).encode(page.as_bytes());
        crate::archive::archive(page.as_bytes(), &stream).unwrap()
    });
    assert!(archives[1].len() < archives[0].len());
    for threads in [1, 2] {
        let prefixes = PrefixCache::default();
        if threads > 1 {
            let page = render(1);
            let (start, _) = zopfli::payload(page.as_bytes()).unwrap();
            prefixes.prepare(&page.as_bytes()[..start]);
        }
        let scored = score(&prefixes, 2, 1, threads, render).unwrap();
        let screen = scored.screen.unwrap();
        assert_eq!(screen.sizes[0], screen.sizes[1]);
        assert_eq!(screen.winner, 0);
        assert_eq!(scored.release.sizes, archives.each_ref().map(|zip| Some(zip.len())));
        assert_eq!(scored.release.winner, 1);
        let page = scored.html.as_bytes();
        assert_eq!(crate::archive::archive(page, &scored.plan.encode(page)).unwrap(), archives[1]);
    }
}
