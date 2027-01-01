use crate::git_flow::settings::FlowPreset;
use crate::git_flow::setup::{
    BaseCreation, BaseSource, MissingTrunk, default_production_branch, missing_base_branches,
};

#[test]
fn test_default_production_branch_takes_the_first_candidate_that_exists() {
    let cases: [(&[&str], &[&str], &str); 6] = [
        (&["master", "main", "production"], &[], "production"),
        (&["master", "main"], &[], "main"),
        (&["master", "develop"], &[], "master"),
        (&["develop"], &["master"], "master"),
        (&["master"], &["production"], "production"),
        (&["develop"], &[], "main"),
    ];
    for (local, remote, expected) in cases {
        assert_eq!(
            default_production_branch(local.iter().copied(), remote.iter().copied()),
            expected,
            "{local:?} {remote:?}"
        );
    }
}

fn creation(name: &str, source: BaseSource) -> BaseCreation {
    BaseCreation {
        name: name.to_owned(),
        source,
    }
}

#[test]
fn test_missing_base_branches_come_from_the_remote_copy_first() {
    let classic = FlowPreset::Classic.config("main");
    assert_eq!(
        missing_base_branches(&classic, ["main", "develop"], []),
        Ok(vec![])
    );
    assert_eq!(
        missing_base_branches(&classic, ["main"], ["develop"]),
        Ok(vec![creation("develop", BaseSource::Remote)])
    );
    assert_eq!(
        missing_base_branches(&classic, ["main"], []),
        Ok(vec![creation(
            "develop",
            BaseSource::Parent("main".to_owned())
        )])
    );
    assert_eq!(
        missing_base_branches(&classic, [], ["main"]),
        Ok(vec![
            creation("main", BaseSource::Remote),
            creation("develop", BaseSource::Parent("main".to_owned())),
        ])
    );
}

#[test]
fn test_missing_base_branches_fail_only_when_the_trunk_exists_nowhere() {
    let classic = FlowPreset::Classic.config("main");
    assert_eq!(
        missing_base_branches(&classic, ["develop"], ["develop"]),
        Err(MissingTrunk {
            name: "main".to_owned()
        })
    );
    assert_eq!(
        missing_base_branches(&classic, [], []),
        Err(MissingTrunk {
            name: "main".to_owned()
        })
    );
}

#[test]
fn test_missing_base_branches_create_a_chain_parents_first() {
    let mut gitlab = FlowPreset::GitLabFlow.config("main");
    gitlab.bases.reverse();
    assert_eq!(
        missing_base_branches(&gitlab, ["production"], []),
        Ok(vec![
            creation("staging", BaseSource::Parent("production".to_owned())),
            creation("main", BaseSource::Parent("staging".to_owned())),
        ])
    );
}
