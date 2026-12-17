use crate::domain::CommitId;
use crate::git_flow::inputs::{FlowStateFiles, ForeignStateFile};
use crate::git_flow::plan::{FlowCommand, FlowPlan, FlowStep, ReadTip};
use crate::git_flow::record::{
    CreatedTag, FlowOperationRecord, FlowPause, NextMergeState, PausedOperation, StateFile,
    parse_avh_merge_base,
};
use crate::services::{GitHooks, MergeFastForward, TagSigning};

fn id(fill: char) -> CommitId {
    CommitId(fill.to_string().repeat(40).into())
}

fn plan() -> FlowPlan {
    FlowPlan {
        command: FlowCommand::Finish {
            type_id: "release".to_owned(),
            branch: "release/1.4".to_owned(),
            worktree: None,
        },
        steps: vec![
            FlowStep::Merge {
                branch: "release/1.4".to_owned(),
                into: "main".to_owned(),
                fast_forward: MergeFastForward::Never,
                message: "Merge branch 'release/1.4' into main".to_owned(),
                hooks: GitHooks::Skip,
            },
            FlowStep::Tag {
                tag: "v1.4".to_owned(),
                on: "main".to_owned(),
                message: "v1.4".to_owned(),
                signing: TagSigning::Sign {
                    key: Some("ABC".to_owned()),
                },
            },
        ],
        reads: vec![ReadTip {
            branch: "release/1.4".to_owned(),
            tip: id('a'),
        }],
    }
}

fn record() -> FlowOperationRecord {
    FlowOperationRecord::new(
        plan(),
        vec![
            ("main".to_owned(), id('a')),
            ("release/1.4".to_owned(), id('c')),
        ],
    )
}

#[test]
fn test_record_round_trips_through_json() {
    let mut record = record();
    record.next_step = 1;
    record.pause = Some(FlowPause::Merge);
    record.branches[0].current = Some(id('d'));
    record.branches[1].current = None;
    record.created_tag = Some(CreatedTag {
        name: "v1.4".to_owned(),
        target: id('d'),
    });
    record.squash_base = Some(id('a'));
    record.deleted_base = Some("develop".to_owned());

    assert_eq!(
        FlowOperationRecord::parse(record.to_json().unwrap().as_bytes()),
        Ok(record)
    );
}

#[test]
fn test_record_parse_refuses_unknown_fields_versions_and_steps() {
    let json = record().to_json().unwrap();
    let unknown = json.replacen('{', "{\"surprise\": 1,", 1);
    assert!(FlowOperationRecord::parse(unknown.as_bytes()).is_err());
    let newer = json.replace("\"version\": 1", "\"version\": 2");
    assert!(FlowOperationRecord::parse(newer.as_bytes()).is_err());
    let past_the_end = json.replace("\"next_step\": 0", "\"next_step\": 3");
    assert!(FlowOperationRecord::parse(past_the_end.as_bytes()).is_err());
    assert!(FlowOperationRecord::parse(b"not json").is_err());
}

#[test]
fn test_record_is_unfinished_until_every_step_is_done_and_nothing_paused() {
    let mut record = record();
    assert!(record.is_unfinished());
    record.next_step = 2;
    assert!(!record.is_unfinished());
    record.pause = Some(FlowPause::Push);
    assert!(record.is_unfinished());
}

const NEXT_MERGE_JSON: &str = r#"{
    "action": "finish",
    "branchType": "release",
    "branchName": "1.4",
    "currentStep": "update_children",
    "parentBranch": "main",
    "mergeStrategy": "merge",
    "fullBranchName": "release/1.4",
    "childBranches": ["develop"],
    "updatedBranches": [],
    "currentChildBranch": "develop",
    "squashMessage": "",
    "shouldTag": true,
    "tagName": "v1.4",
    "tagMessage": "Release 1.4",
    "shouldSign": true,
    "signingKey": "",
    "noVerify": true,
    "keepWorktree": false
}"#;

#[test]
fn test_next_merge_state_reads_the_finish_fields_loosely() {
    assert_eq!(
        NextMergeState::parse(NEXT_MERGE_JSON.as_bytes()),
        Ok(NextMergeState {
            action: "finish".to_owned(),
            branch_type: "release".to_owned(),
            current_step: "update_children".to_owned(),
            parent_branch: "main".to_owned(),
            merge_strategy: "merge".to_owned(),
            full_branch_name: "release/1.4".to_owned(),
            child_branches: vec!["develop".to_owned()],
            updated_branches: Vec::new(),
            current_child_branch: "develop".to_owned(),
            child_strategies: Default::default(),
            squash_message: None,
            merge_message: None,
            update_message: None,
            should_tag: true,
            tag_name: Some("v1.4".to_owned()),
            tag_message: Some("Release 1.4".to_owned()),
            should_sign: true,
            signing_key: None,
            no_verify: true,
        })
    );
    assert!(NextMergeState::parse(b"\"finish\"").is_err());
}

#[test]
fn test_avh_merge_base_is_its_first_line() {
    assert_eq!(
        parse_avh_merge_base(b"develop\n"),
        Some("develop".to_owned())
    );
    assert_eq!(parse_avh_merge_base(b"  \n"), None);
    assert_eq!(parse_avh_merge_base(b""), None);
}

#[test]
fn test_paused_operation_prefers_an_unfinished_own_record() {
    let mut finished = record();
    finished.next_step = 2;
    let files =
        |own: Option<&FlowOperationRecord>, next: Option<&str>, avh: Option<&str>| FlowStateFiles {
            own_operation: own.map(|record| record.to_json().unwrap().into_bytes()),
            next_merge: next.map(|json| json.as_bytes().to_vec()),
            avh_merge_base: avh.map(|target| target.as_bytes().to_vec()),
        };
    let next = NextMergeState::parse(NEXT_MERGE_JSON.as_bytes()).unwrap();
    let update_json = NEXT_MERGE_JSON.replace("\"finish\"", "\"update\"");
    let cases = [
        (
            files(Some(&record()), Some(NEXT_MERGE_JSON), Some("develop")),
            Some(PausedOperation::Own {
                command: plan().command,
                pause: None,
                moved: Vec::new(),
                tag: None,
            }),
        ),
        (
            files(Some(&finished), Some(NEXT_MERGE_JSON), None),
            Some(PausedOperation::GitFlowNext(Box::new(next))),
        ),
        (
            files(Some(&finished), Some(&update_json), Some("develop\n")),
            Some(PausedOperation::Avh {
                target: "develop".to_owned(),
            }),
        ),
        (files(Some(&finished), None, None), None),
        (files(None, None, None), None),
    ];
    for (files, expected) in cases {
        assert_eq!(PausedOperation::from_state_files(&files), Ok(expected));
    }
    let own = FlowStateFiles {
        own_operation: Some(b"{".to_vec()),
        next_merge: Some(b"{".to_vec()),
        ..FlowStateFiles::default()
    };
    let next = FlowStateFiles {
        next_merge: Some(b"{".to_vec()),
        ..FlowStateFiles::default()
    };
    for (files, file) in [
        (own, StateFile::Own),
        (next, StateFile::Foreign(ForeignStateFile::NextMerge)),
    ] {
        let unreadable = PausedOperation::from_state_files(&files).unwrap_err();
        assert_eq!(unreadable.file, file);
    }
}
