use super::common::*;

type Step = fn(&mut MergeToolFixture);

/// The merge tool in a small and in a large file. A million lines take
/// `GITCOMET_BENCH_MERGE_LINES=1000000 GITCOMET_BENCH_MERGE_CHANGES=20000`.
pub(crate) fn bench_merge_tool(c: &mut Criterion) {
    let large_lines = env_usize("GITCOMET_BENCH_MERGE_LINES", 55_000);
    let large_changes = env_usize("GITCOMET_BENCH_MERGE_CHANGES", 1_000);
    let steps: [(&str, Step); 10] = [
        ("open", |fixture| {
            std::hint::black_box(fixture.open());
        }),
        ("show", MergeToolFixture::show),
        ("scroll", MergeToolFixture::scroll),
        ("decide", MergeToolFixture::decide),
        ("type", MergeToolFixture::type_letter),
        ("fold", |fixture| {
            for collapse in [true, false] {
                fixture.collapse_unchanged(collapse);
            }
        }),
        ("search", |fixture| {
            std::hint::black_box(fixture.search("changed_"));
        }),
        ("save", |fixture| {
            std::hint::black_box(fixture.save());
        }),
        ("wrap", |fixture| {
            for word_wrap in [true, false] {
                fixture.word_wrap(word_wrap);
            }
        }),
        // Last, since the lines stay wrapped.
        ("scroll_wrapped", |fixture| {
            fixture.word_wrap(true);
            fixture.scroll();
        }),
    ];

    let mut group = c.benchmark_group("merge_tool");
    group.sample_size(10);
    group.warm_up_time(Duration::from_secs(1));
    for (size, lines, changes) in [("small", 600, 100), ("large", large_lines, large_changes)] {
        let mut fixture = MergeToolFixture::new(lines, changes);
        let metrics = fixture.metrics();
        for (step, run) in steps {
            group.bench_function(BenchmarkId::new(step, size), |b| {
                b.iter(|| run(&mut fixture))
            });
            measure_sidecar_allocations(|| run(&mut fixture));
            emit_merge_tool_sidecar(&format!("merge_tool/{step}/{size}"), &metrics);
        }
    }
    group.finish();
}
