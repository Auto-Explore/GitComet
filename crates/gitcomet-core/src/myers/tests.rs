use super::*;

#[test]
fn a_one_sided_edit_obeys_the_depth_limit_in_both_directions() {
    let items = [1, 2, 3];
    for (old, new) in [(&items[..], &[][..]), (&[][..], &items[..])] {
        assert_eq!(shortest_edit_script(old, new, 2, None), Outcome::TooDeep);
        assert!(matches!(
            shortest_edit_script(old, new, 3, None),
            Outcome::Script(steps) if steps.len() == 3
        ));
    }
}

#[test]
fn a_cancelled_search_stops_between_depths() {
    // Cancel on the first comparison, after the initial token check.
    #[derive(Clone, Copy)]
    struct Item<'a>(u8, &'a CancellationToken);
    impl PartialEq for Item<'_> {
        fn eq(&self, other: &Self) -> bool {
            self.1.cancel();
            self.0 == other.0
        }
    }

    let cancel = CancellationToken::new();
    let old = [Item(0, &cancel); 200];
    let new = [Item(1, &cancel); 200];
    assert_eq!(
        shortest_edit_script(&old, &new, usize::MAX, Some(&cancel)),
        Outcome::Cancelled
    );
    assert!(matches!(
        shortest_edit_script(&old, &new, usize::MAX, None),
        Outcome::Script(steps) if steps.len() == 400
    ));
}
