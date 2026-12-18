use super::*;

#[test]
#[ignore = "page-by-page history presentation measurement"]
fn paged_history_presentation_growth() {
    const BATCH: usize = 200;
    const LIMIT: usize = 50_000;
    let mut previous: Option<(Arc<LogPage>, HistoryBaseCache)> = None;
    let request = author_run_base(Vec::new()).0.request;
    let mut times = Vec::new();
    let mut built = 0;
    for start in (0..LIMIT).step_by(BATCH) {
        let end = start + BATCH;
        let mut commits = previous
            .as_ref()
            .map(|(page, _)| page.commits.clone())
            .unwrap_or_default();
        commits.extend((start..end).map(|i| {
            commit(
                &format!("{i:040x}"),
                &[&format!("{:040x}", i + 1)],
                "Change a line",
            )
        }));
        let cursor = (end < LIMIT).then(|| format!("{:040x}", end - 1));
        let page = Arc::new(log_page(commits, cursor.as_deref()));
        let mut key = request.clone();
        key.log_source = Arc::as_ptr(&page) as usize;
        let now = Instant::now();
        let current =
            build_history_base_cache(key, &page, AppTheme::gitcomet_dark(), None, &[], &[], &[]);
        times.push(now.elapsed().as_nanos());
        assert_eq!(current.row_vms.len(), end);
        assert_eq!(current.graph_rows.len(), end);
        assert!(!current.row_vms[end - 1].author_run_interior);
        if let Some((old_page, old)) = &previous {
            assert_eq!(old_page.commits.len(), start);
            assert!(!old.row_vms[start - 1].author_run_interior);
            assert!(current.row_vms[start - 1].author_run_interior);
            let anchor = &old_page.commits[start - 1].id;
            assert_eq!(
                current.visible_ix_by_commit[anchor],
                old.visible_ix_by_commit[anchor]
            );
        }
        built += current.row_vms.len();
        previous = Some((page, current));
    }
    let last = *times.last().unwrap();
    times.sort_unstable();
    eprintln!(
        "presentation rows={built} total_ns={} p50_ns={} p95_ns={} last_ns={last}",
        times.iter().sum::<u128>(),
        times[times.len() / 2],
        times[times.len() * 95 / 100]
    );
}
