use super::super::{StructuralBudgetComparator, StructuralBudgetSpec};

pub(crate) const STRUCTURAL_BUDGETS: &[StructuralBudgetSpec] = &[
    StructuralBudgetSpec {
        bench: "merge_tool/open/large",
        metric: "lines",
        comparator: StructuralBudgetComparator::AtLeast,
        threshold: 55_000.0,
    },
    StructuralBudgetSpec {
        bench: "merge_tool/open/large",
        metric: "changes",
        comparator: StructuralBudgetComparator::Exactly,
        threshold: 1_000.0,
    },
    StructuralBudgetSpec {
        bench: "merge_tool/open/large",
        metric: "conflicts",
        comparator: StructuralBudgetComparator::Exactly,
        threshold: 500.0,
    },
];
