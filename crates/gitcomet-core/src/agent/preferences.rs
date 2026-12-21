use std::collections::{BTreeMap, BTreeSet};
use std::sync::{LazyLock, RwLock};

static ENABLED: LazyLock<RwLock<BTreeSet<String>>> = LazyLock::new(Default::default);
static LAST: LazyLock<RwLock<BTreeMap<String, &'static str>>> = LazyLock::new(Default::default);

pub fn install_distributions(names: BTreeSet<String>) {
    *ENABLED.write().unwrap_or_else(|e| e.into_inner()) = names;
}

pub fn enabled(name: &str) -> bool {
    ENABLED
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&name.to_ascii_lowercase())
}

pub fn set_enabled(name: &str, enabled: bool) {
    let mut names = ENABLED.write().unwrap_or_else(|e| e.into_inner());
    if enabled {
        names.insert(name.to_ascii_lowercase());
    } else {
        names.remove(&name.to_ascii_lowercase());
    }
}

pub(super) fn record(name: &str, status: &'static str) {
    LAST.write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(name.to_ascii_lowercase(), status);
}

pub fn last_launch(name: &str) -> Option<&'static str> {
    LAST.read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&name.to_ascii_lowercase())
        .copied()
}
