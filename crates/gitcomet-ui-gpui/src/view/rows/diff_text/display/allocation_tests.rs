use super::*;
use crate::perf_alloc::{in_allocation_test_process, measure_allocations};

fn prepare_rows(rows: &[(SharedString, CachedDiffStyledText)]) {
    for (source, styled) in rows {
        std::hint::black_box(display_plain_text(source.clone()));
        std::hint::black_box(display_diff_text(None, source.clone()));
        std::hint::black_box(display_diff_text(Some(styled), source.clone()));
        // One middle slice straddles the interior CR in the third fixture;
        // the last slice includes the hidden terminator where present.
        std::hint::black_box(display_styled_slice(styled, 20_352..20_608, false));
        std::hint::black_box(display_styled_slice(
            styled,
            styled.text.len() - 256..styled.text.len(),
            true,
        ));
    }
}

#[test]
fn warmed_display_rows_and_wrap_slices_allocate_nothing() {
    in_allocation_test_process(
        concat!(
            module_path!(),
            "::warmed_display_rows_and_wrap_slices_allocate_nothing"
        ),
        || {
            let half = "x".repeat(20 * 1024);
            let rows = [
                format!("{half}{half}"),
                format!("{half}{half}\r"),
                format!("{half}\r{half}\r"),
            ]
            .into_iter()
            .map(|text| {
                let source: SharedString = text.into();
                let styled =
                    build_cached_diff_styled_text_from_relative_highlights(4, &source, &[]);
                (source, styled)
            })
            .collect::<Vec<_>>();

            let _ = measure_allocations(|| {});
            let samples: [_; 3] = std::array::from_fn(|_| {
                tests::reset_cache();
                prepare_rows(&rows);
                let (_, allocations) = measure_allocations(|| {
                    for _ in 0..100 {
                        prepare_rows(&rows);
                    }
                });
                allocations
            });
            assert!(
                samples.iter().filter(|sample| sample.is_zero()).count() >= 2,
                "expected two allocation-free samples even if libtest starts waiting during one, got {samples:?}"
            );
        },
    );
}
