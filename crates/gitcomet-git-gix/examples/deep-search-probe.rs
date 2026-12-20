//! Times a Deep search on a real repository, source by source.
//! Usage: deep-search-probe REPO QUERY [--sources paths,messages,contents,changes]
//!        [--all-worktrees] [--all-branches] [--regex] [--match-case] [--runs N]
//!
//! Build with --release --features benchmarks. Prints one JSON line when each
//! source finishes, then a summary per run. A second run shows the warm-cache
//! cost: the operating system's page cache and gix's object cache are warm.
use gitcomet_core::deep_search::{
    DeepSearchEvent, DeepSearchQuery, DeepSearchReach, DeepSearchRequest, DeepSearchSources,
};
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_git_gix::GixBackend;
use serde_json::json;
use std::{io::Write as _, path::PathBuf, time::Instant};

fn parse_sources(list: &str) -> DeepSearchSources {
    let mut sources = DeepSearchSources {
        paths: false,
        contents: false,
        messages: false,
        changes: false,
    };
    for name in list.split(',') {
        match name.trim() {
            "paths" => sources.paths = true,
            "contents" => sources.contents = true,
            "messages" => sources.messages = true,
            "changes" => sources.changes = true,
            other => panic!("unknown source {other:?}"),
        }
    }
    sources
}

fn main() {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().expect("REPO"));
    let mut query = DeepSearchQuery {
        text: args.next().expect("QUERY"),
        ..DeepSearchQuery::default()
    };
    let mut runs = 2;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--sources" => query.sources = parse_sources(&args.next().expect("source list")),
            "--all-worktrees" => query.reach = DeepSearchReach::AllWorktrees,
            "--all-branches" => query.all_branches = true,
            "--regex" => query.options.regex = true,
            "--match-case" => query.options.match_case = true,
            "--runs" => runs = args.next().expect("run count").parse().expect("number"),
            other => panic!("unknown argument {other:?}"),
        }
    }
    let repo = GixBackend.open(&root).expect("open repository");
    let request = DeepSearchRequest {
        query,
        within: None,
    };
    for run in 0..runs {
        let started = Instant::now();
        let mut hits = [0usize; 4];
        let mut warnings = 0usize;
        let result = repo.deep_search(
            &request,
            &CancellationToken::new(),
            &mut |event| match event {
                DeepSearchEvent::Chunk(chunk) => {
                    for group in &chunk.groups {
                        hits[group.source.index()] += (group.hits.end - group.hits.start) as usize;
                    }
                }
                DeepSearchEvent::SourceDone(source) => {
                    println!(
                        "{}",
                        json!({
                            "run": run,
                            "source": source.label(),
                            "hits": hits[source.index()],
                            "elapsed_ms": started.elapsed().as_secs_f64() * 1000.0,
                        })
                    );
                    std::io::stdout().flush().expect("flush");
                }
                DeepSearchEvent::Warning(_) => warnings += 1,
                DeepSearchEvent::Progress(_) => {}
            },
        );
        println!(
            "{}",
            json!({
                "run": run,
                "total_ms": started.elapsed().as_secs_f64() * 1000.0,
                "hits": hits.iter().sum::<usize>(),
                "warnings": warnings,
                "result": result.map(|()| "ok".to_owned()).unwrap_or_else(|error| error.to_string()),
            })
        );
    }
}
