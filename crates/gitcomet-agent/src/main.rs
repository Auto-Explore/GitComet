//! One repository per process. stdout is reserved for framed replies.
use gitcomet_core::agent::{PROTOCOL, Reply, Request, read_frame, write_frame};
use gitcomet_core::domain::{BlameSource, RepoStatus};
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use gitcomet_git_gix::GixBackend;
use std::{
    io,
    path::{Component, Path},
    sync::Arc,
};

fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

fn execute(repo: &dyn GitRepository, request: Request) -> Reply {
    let token = CancellationToken::new();
    match request {
        Request::Stats(None) => repo.uncommitted_line_stats(&token).map(Reply::Stats),
        Request::Stats(Some(entries)) if entries.iter().all(|e| relative(&e.path)) => {
            let status = RepoStatus {
                unstaged: Arc::new(entries),
                ..Default::default()
            };
            repo.uncommitted_line_stats_for_status(&status, &token)
                .map(Reply::Stats)
        }
        Request::Blame(path, source) if relative(&path) => match source {
            BlameSource::Revision(rev) => repo.blame_file(&path, rev.as_deref()),
            BlameSource::WorkingTree(area) => repo.blame_worktree_file(&path, area),
        }
        .map(Reply::Blame),
        _ => return Reply::Unavailable,
    }
    .unwrap_or(Reply::Unavailable)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [version, mode, root] = args.as_slice() else {
        return Err("expected protocol, mode and repository".into());
    };
    if version != PROTOCOL || !Path::new(root).is_absolute() {
        return Err("invalid protocol or repository".into());
    }
    // The host owns repository recovery. Open a handle without running
    // recovery a second time in a separate process.
    let repo = GixBackend.open_for_settings(Path::new(root))?;
    write_frame(&mut io::stdout(), &PROTOCOL)?;
    match mode.as_str() {
        "watch" => gitcomet_state::store::agent_watch::serve(Arc::new(GixBackend), root.into())?,
        "read" => {
            let mut input = io::stdin().lock();
            let mut output = io::stdout().lock();
            while let Ok(request) = read_frame(&mut input) {
                write_frame(&mut output, &execute(&*repo, request))?;
            }
        }
        _ => return Err("invalid mode".into()),
    }
    Ok(())
}
