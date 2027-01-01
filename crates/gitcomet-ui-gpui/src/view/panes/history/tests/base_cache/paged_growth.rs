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

// A lower bound on the cost of incremental paging. This experiment handles
// a single, unstyled lane. A merge or a reordered parent needs the ordinary
// walk to correct earlier joins. Keep it out of the production cache.
#[derive(Clone)]
struct LinearChunk {
    page: Arc<LogPage>,
    base: std::rc::Rc<HistoryBaseCache>,
    offset: usize,
    shown: std::ops::Range<usize>,
}

fn append_linear(
    previous: &[LinearChunk],
    mut incoming: Vec<Commit>,
    mut key: HistoryBaseCacheRequest,
) -> Option<Vec<LinearChunk>> {
    if incoming.len() < 2
        || incoming.last()?.parent_ids.len() > 1
        || !incoming
            .windows(2)
            .all(|pair| pair[0].parent_ids.as_slice() == std::slice::from_ref(&pair[1].id))
    {
        return None;
    }
    let mut next = previous.to_vec();
    let mut offset = 0;
    let mut begin = 0;
    if let Some(last) = next.last_mut() {
        let end = last.shown.end;
        let edge = &last.page.commits[end - 1];
        if edge.parent_ids.as_slice() != std::slice::from_ref(&incoming[0].id) {
            return None;
        }
        // Re-evaluate the old tip's outgoing edge and the last author's
        // initials with a neighbour on either side. Preserve the lane colour.
        let mut tail = Vec::with_capacity(incoming.len() + 2);
        tail.extend_from_slice(&last.page.commits[end - 2..end]);
        tail.append(&mut incoming);
        incoming = tail;
        let mut style = HistoryGraphStyle::default();
        style.tip_colors.by_commit.insert(
            incoming[0].id.0.clone(),
            last.base.graph_rows[end - 2].node_color_ix,
        );
        key.graph_style = Arc::new(style);
        offset = last.offset + end - 2;
        begin = 1;
        last.shown.end -= 1;
    }
    let page = Arc::new(log_page(incoming, None));
    key.log_source = Arc::as_ptr(&page) as usize;
    let base = build_history_base_cache_styled(key, &page, None, &[], &[], &[]);
    next.push(LinearChunk {
        offset,
        shown: begin..page.commits.len(),
        page,
        base: std::rc::Rc::new(base),
    });
    Some(next)
}

#[test]
fn the_linear_paging_experiment_rejects_merges_and_missing_links() {
    let key = author_run_base(Vec::new()).0.request;
    let first = vec![commit("a", &["b"], "one"), commit("b", &["c"], "two")];
    let shown = append_linear(&[], first, key.clone()).unwrap();
    for incoming in [
        vec![commit("c", &["d", "e"], "merge"), commit("d", &[], "side")],
        vec![
            commit("other", &["d"], "unrelated"),
            commit("d", &[], "end"),
        ],
    ] {
        assert!(append_linear(&shown, incoming, key.clone()).is_none());
    }
}

#[test]
#[ignore = "compare immutable chunks with the paged presentation baseline"]
fn paged_history_linear_frontier_growth() {
    const BATCH: usize = 200;
    const LIMIT: usize = 50_000;
    let key = author_run_base(Vec::new()).0.request;
    let mut shown: Vec<LinearChunk> = Vec::new();
    let mut times = Vec::new();
    let mut rebuilt = 0;
    let mut all = Vec::new();
    for start in (0..LIMIT).step_by(BATCH) {
        let incoming = (start..start + BATCH)
            .map(|i| {
                commit(
                    &format!("{i:040x}"),
                    &[&format!("{:040x}", i + 1)],
                    "Change a line",
                )
            })
            .collect::<Vec<_>>();
        all.extend_from_slice(&incoming);
        let now = Instant::now();
        let next = append_linear(&shown, incoming, key.clone()).unwrap();
        times.push(now.elapsed().as_nanos());
        let tail = next.last().unwrap();
        rebuilt += tail.base.row_vms.len();
        if let Some(old) = shown.last() {
            let anchor = &old.page.commits[old.shown.end - 1].id;
            assert_eq!(
                tail.offset + tail.base.visible_ix_by_commit[anchor],
                start - 1
            );
            assert!(tail.base.row_vms[tail.shown.start].author_run_interior);
            assert!(!old.base.row_vms.last().unwrap().author_run_interior);
            assert!(std::rc::Rc::ptr_eq(&old.base, &next[shown.len() - 1].base));
        }
        shown = next;
    }
    let (fresh, reference) = author_run_base(all);
    let mut total = 0;
    for chunk in &shown {
        for ix in chunk.shown.clone() {
            let row = chunk.offset + ix;
            assert_eq!(row, total);
            assert_eq!(chunk.page.commits[ix], reference.commits[row]);
            assert_eq!(chunk.base.graph_rows[ix], fresh.graph_rows[row]);
            assert_eq!(
                chunk.base.row_vms[ix].author_run_interior,
                fresh.row_vms[row].author_run_interior
            );
            total += 1;
        }
    }
    assert_eq!(total, LIMIT);
    assert_eq!(rebuilt, LIMIT + 2 * (LIMIT / BATCH - 1));
    let last = *times.last().unwrap();
    times.sort_unstable();
    eprintln!(
        "linear chunks rows={rebuilt} total_ns={} p50_ns={} p95_ns={} last_ns={last}",
        times.iter().sum::<u128>(),
        times[times.len() / 2],
        times[times.len() * 95 / 100]
    );
}
