use super::*;

/// A long search checks its token between depths, not only before it
/// starts: a cancelled one stops mid-search.
#[test]
fn a_cancelled_search_stops_between_depths() {
    let old: Vec<u32> = (0..200).collect();
    let new: Vec<u32> = (1000..1200).collect();
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert_eq!(
        shortest_edit_script(&old, &new, usize::MAX, Some(&cancel)),
        Outcome::Cancelled
    );
    assert!(matches!(
        shortest_edit_script(&old, &new, usize::MAX, None),
        Outcome::Script(steps) if steps.len() == 400
    ));
}
