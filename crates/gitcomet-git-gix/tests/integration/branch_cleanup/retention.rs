use super::*;

#[test]
fn reftable_cleanup_preserves_a_tag_named_like_the_missing_ref() {
    if !crate::formats::reftable_available() {
        return;
    }
    let f = fixture();
    let w = &f.work;
    run_git(w, &["refs", "migrate", "--ref-format=reftable"]);
    run_git(w, &["branch", "topic"]);
    worktree(&f, "topic");
    run_git(w, &["tag", "refs/heads/topic", "main"]);
    let outcomes = clean_up_interrupted(&f, &CancellationToken::new(), || {
        run_git(w, &["update-ref", "-d", "refs/heads/topic"]);
    });
    assert!(!outcomes[0].deleted(), "{outcomes:?}");
    assert_eq!(git_stdout(w, &["tag"]), "refs/heads/topic", "{outcomes:?}");
}
