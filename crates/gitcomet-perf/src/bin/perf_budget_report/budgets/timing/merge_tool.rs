use super::super::{NANOS_PER_MILLISECOND, PerfBudgetSpec};

/// The large file has 55,000 lines with 1,000 changes, half of them conflicts.
pub(crate) const PERF_BUDGETS: &[PerfBudgetSpec] = &[
    // The texts of a conflict become the changes between them and the result,
    // all read for their editors.
    PerfBudgetSpec {
        label: "merge_tool/open/small",
        estimate_path: "merge_tool/open/small/new/estimates.json",
        threshold_ns: 10.0 * NANOS_PER_MILLISECOND,
    },
    PerfBudgetSpec {
        label: "merge_tool/open/large",
        estimate_path: "merge_tool/open/large/new/estimates.json",
        threshold_ns: 400.0 * NANOS_PER_MILLISECOND,
    },
    // The same, and the first frame.
    PerfBudgetSpec {
        label: "merge_tool/show/small",
        estimate_path: "merge_tool/show/small/new/estimates.json",
        threshold_ns: 100.0 * NANOS_PER_MILLISECOND,
    },
    PerfBudgetSpec {
        label: "merge_tool/show/large",
        estimate_path: "merge_tool/show/large/new/estimates.json",
        threshold_ns: 800.0 * NANOS_PER_MILLISECOND,
    },
    // One frame, however long the file is.
    PerfBudgetSpec {
        label: "merge_tool/scroll/small",
        estimate_path: "merge_tool/scroll/small/new/estimates.json",
        threshold_ns: 16.0 * NANOS_PER_MILLISECOND,
    },
    PerfBudgetSpec {
        label: "merge_tool/scroll/large",
        estimate_path: "merge_tool/scroll/large/new/estimates.json",
        threshold_ns: 16.0 * NANOS_PER_MILLISECOND,
    },
    // Two frames: a side is taken and taken back.
    PerfBudgetSpec {
        label: "merge_tool/decide/small",
        estimate_path: "merge_tool/decide/small/new/estimates.json",
        threshold_ns: 40.0 * NANOS_PER_MILLISECOND,
    },
    PerfBudgetSpec {
        label: "merge_tool/decide/large",
        estimate_path: "merge_tool/decide/large/new/estimates.json",
        threshold_ns: 80.0 * NANOS_PER_MILLISECOND,
    },
    // Two frames: a letter comes and goes.
    PerfBudgetSpec {
        label: "merge_tool/type/small",
        estimate_path: "merge_tool/type/small/new/estimates.json",
        threshold_ns: 40.0 * NANOS_PER_MILLISECOND,
    },
    PerfBudgetSpec {
        label: "merge_tool/type/large",
        estimate_path: "merge_tool/type/large/new/estimates.json",
        threshold_ns: 80.0 * NANOS_PER_MILLISECOND,
    },
    // Two frames: the unchanged lines are folded and shown again.
    PerfBudgetSpec {
        label: "merge_tool/fold/small",
        estimate_path: "merge_tool/fold/small/new/estimates.json",
        threshold_ns: 40.0 * NANOS_PER_MILLISECOND,
    },
    PerfBudgetSpec {
        label: "merge_tool/fold/large",
        estimate_path: "merge_tool/fold/large/new/estimates.json",
        threshold_ns: 80.0 * NANOS_PER_MILLISECOND,
    },
    // All three texts, on a worker thread.
    PerfBudgetSpec {
        label: "merge_tool/search/small",
        estimate_path: "merge_tool/search/small/new/estimates.json",
        threshold_ns: 10.0 * NANOS_PER_MILLISECOND,
    },
    PerfBudgetSpec {
        label: "merge_tool/search/large",
        estimate_path: "merge_tool/search/large/new/estimates.json",
        threshold_ns: 150.0 * NANOS_PER_MILLISECOND,
    },
    // The result with markers around the open conflicts.
    PerfBudgetSpec {
        label: "merge_tool/save/small",
        estimate_path: "merge_tool/save/small/new/estimates.json",
        threshold_ns: 5.0 * NANOS_PER_MILLISECOND,
    },
    PerfBudgetSpec {
        label: "merge_tool/save/large",
        estimate_path: "merge_tool/save/large/new/estimates.json",
        threshold_ns: 50.0 * NANOS_PER_MILLISECOND,
    },
    // Two frames: long lines go on below, and beyond the edge again.
    PerfBudgetSpec {
        label: "merge_tool/wrap/small",
        estimate_path: "merge_tool/wrap/small/new/estimates.json",
        threshold_ns: 80.0 * NANOS_PER_MILLISECOND,
    },
    PerfBudgetSpec {
        label: "merge_tool/wrap/large",
        estimate_path: "merge_tool/wrap/large/new/estimates.json",
        threshold_ns: 160.0 * NANOS_PER_MILLISECOND,
    },
    // One frame, with lines whose rows nobody has counted yet.
    PerfBudgetSpec {
        label: "merge_tool/scroll_wrapped/small",
        estimate_path: "merge_tool/scroll_wrapped/small/new/estimates.json",
        threshold_ns: 16.0 * NANOS_PER_MILLISECOND,
    },
    PerfBudgetSpec {
        label: "merge_tool/scroll_wrapped/large",
        estimate_path: "merge_tool/scroll_wrapped/large/new/estimates.json",
        threshold_ns: 16.0 * NANOS_PER_MILLISECOND,
    },
];
