use super::super::tests::test_bounds;
use super::*;
use gpui::{point, px};

#[test]
fn diff_row_text_regions_single_only_hits_inside_text() {
    let text = DiffRowTextRegion {
        region: DiffTextRegion::Inline,
        bounds: test_bounds(5.0, 5.0, 20.0, 10.0),
    };

    assert_eq!(
        text.region_at(point(px(10.0), px(10.0))),
        Some(DiffTextRegion::Inline)
    );
    assert_eq!(text.region_at(point(px(1.0), px(10.0))), None);
}

#[test]
fn diff_row_text_regions_split_maps_left_and_right_regions() {
    let left = DiffRowTextRegion {
        region: DiffTextRegion::SplitLeft,
        bounds: test_bounds(0.0, 0.0, 40.0, 20.0),
    };
    let right = DiffRowTextRegion {
        region: DiffTextRegion::SplitRight,
        bounds: test_bounds(41.0, 0.0, 40.0, 20.0),
    };
    let old_text = point(px(10.0), px(10.0));
    let new_text = point(px(60.0), px(10.0));
    let divider = point(px(40.5), px(10.0));
    assert_eq!(left.region_at(old_text), Some(DiffTextRegion::SplitLeft));
    assert_eq!(right.region_at(new_text), Some(DiffTextRegion::SplitRight));
    assert_eq!(left.region_at(new_text), None);
    assert_eq!(right.region_at(old_text), None);
    assert_eq!(left.region_at(divider), None);
    assert_eq!(right.region_at(divider), None);
}
