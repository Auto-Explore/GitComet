use super::*;
use gitcomet_core::domain::{Branch, RemoteBranch};

const ON: &str = "1111111111111111111111111111111111111111";
const ELSEWHERE: &str = "2222222222222222222222222222222222222222";

fn local(name: &str, upstream: Option<&str>, target: &str) -> Branch {
    Branch {
        name: name.into(),
        target: CommitId(target.into()),
        upstream: upstream.map(|branch| gitcomet_core::domain::Upstream {
            remote: "origin".into(),
            branch: branch.into(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }
}

fn remote(name: &str, target: &str) -> RemoteBranch {
    RemoteBranch {
        remote: "origin".into(),
        name: name.into(),
        target: CommitId(target.into()),
    }
}

/// A repository on `head` whose `origin` names `default` its default branch.
fn repo(
    head: &str,
    branches: Vec<Branch>,
    remote_branches: Vec<RemoteBranch>,
    default: Option<&str>,
) -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        gitcomet_core::domain::RepoSpec {
            workdir: "/tmp/commit-card-refs".into(),
        },
    );
    repo.head_branch = Loadable::Ready(head.into());
    repo.branches = Loadable::Ready(Arc::new(branches));
    repo.remote_branches = Loadable::Ready(Arc::new(remote_branches));
    repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
        name: "origin".into(),
        url: None,
        default_branch: default.map(str::to_owned),
    }]));
    repo
}

fn local_ref(name: &str) -> CardRef {
    CardRef::Branch(BranchMenuTarget::local(name))
}

fn remote_ref(name: &str) -> CardRef {
    CardRef::Branch(BranchMenuTarget::remote("origin", name))
}

#[test]
fn head_and_remote_default_lead_then_locals_remotes_and_tags_in_list_order() {
    let mut repo = repo(
        "topic",
        vec![
            local("z", None, ON),
            local("a", Some("main"), ON),
            local("topic", None, ON),
        ],
        vec![remote("feature", ON), remote("main", ON)],
        Some("main"),
    );
    repo.tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
        name: "v1".into(),
        target: CommitId(ON.into()),
        created: None,
    }]));
    assert_eq!(
        commit_refs(&repo, &CommitId(ON.into())),
        vec![
            local_ref("topic"),
            remote_ref("main"),
            local_ref("z"),
            local_ref("a"),
            remote_ref("feature"),
            CardRef::Tag("v1".into()),
        ]
    );
}

#[test]
fn only_refs_at_the_commit_appear_even_when_several_locals_track_the_same_remote() {
    let repo = repo(
        "other",
        vec![
            local("dev", Some("dev"), ON),
            local("work", Some("dev"), ON),
            local("feature", Some("feature"), ON),
            local("other", None, ELSEWHERE),
        ],
        vec![remote("dev", ON), remote("feature", ELSEWHERE)],
        None,
    );
    assert_eq!(
        commit_refs(&repo, &CommitId(ON.into())),
        vec![
            local_ref("dev"),
            local_ref("work"),
            local_ref("feature"),
            remote_ref("dev")
        ]
    );
    assert_eq!(
        commit_refs(&repo, &CommitId(ELSEWHERE.into())),
        vec![local_ref("other"), remote_ref("feature")]
    );
}

#[test]
fn tracking_configuration_never_adds_badges_to_sibling_branches_at_the_same_commit() {
    let mut repo = repo(
        "main",
        vec![local("topic", None, ON), local("topic-backup", None, ON)],
        vec![],
        None,
    );
    let expected = vec![local_ref("topic"), local_ref("topic-backup")];
    assert_eq!(commit_refs(&repo, &CommitId(ON.into())), expected);
    repo.remotes = Loadable::Loading;
    assert_eq!(commit_refs(&repo, &CommitId(ON.into())), expected);
}
