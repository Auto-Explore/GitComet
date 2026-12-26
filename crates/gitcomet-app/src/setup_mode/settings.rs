//! The same commands behind the buttons in the settings, for the whole user
//! account.

use super::{
    ConfigEntry, ConfigSnapshot, ToolNames, build_config_entries, current_exe_path,
    executable_path_for_shell, run_setup, run_uninstall, tool_names,
};
use gitcomet_ui_gpui::{GitToolSetup, GitToolUse};

pub(crate) struct GitTools;

impl GitToolSetup for GitTools {
    fn current(&self) -> Result<GitToolUse, String> {
        let program = executable_path_for_shell(&current_exe_path()?)?;
        let entries = build_config_entries(&program);
        let keys: Vec<_> = entries.iter().map(|entry| entry.key).collect();
        let config = ConfigSnapshot::read("--global", &keys)?;
        Ok(tools_in(&config, &entries, tool_names()))
    }

    fn set_up(&self) -> Result<(), String> {
        run_setup(false, false).map(drop)
    }

    fn remove(&self) -> Result<(), String> {
        run_uninstall(false, false).map(drop)
    }
}

/// Which tools `config` selects as setup writes them. How they behave, such as
/// whether Git asks before each file, is up to the user.
fn tools_in(config: &ConfigSnapshot, entries: &[ConfigEntry], names: &ToolNames) -> GitToolUse {
    let selects = |keys: [&str; 4]| {
        let mut wanted = entries.iter().filter(|entry| keys.contains(&entry.key));
        // The last value of a key is the one that counts.
        wanted.all(|entry| config.get(entry.key).last() == Some(&entry.value))
    };
    GitToolUse {
        merge: selects([
            "merge.tool",
            names.mergetool_cmd,
            "merge.guitool",
            names.gui_mergetool_cmd,
        ]),
        diff: selects([
            "diff.tool",
            names.difftool_cmd,
            "diff.guitool",
            names.gui_difftool_cmd,
        ]),
    }
}

#[cfg(test)]
mod tests {
    use super::super::build_config_entries_for;
    use super::*;

    /// What Git tells about these settings.
    fn config(settings: &[(&str, &str)]) -> ConfigSnapshot {
        let output: String = settings
            .iter()
            .map(|(key, value)| format!("{key}\n{value}\0"))
            .collect();
        ConfigSnapshot::parse(output.as_bytes()).unwrap()
    }

    #[test]
    fn the_settings_tell_which_tools_open_this_program() {
        let names = tool_names();
        let entries = build_config_entries_for(names, "/opt/gitcomet");
        let set_up: Vec<_> = entries
            .iter()
            .map(|entry| (entry.key, entry.value.as_str()))
            .collect();
        let tools = |settings: &[(&str, &str)]| {
            let tools = tools_in(&config(settings), &entries, names);
            (tools.merge, tools.diff)
        };
        assert_eq!(tools(&set_up), (true, true));
        assert_eq!(tools(&[]), (false, false));

        for (key, expected) in [
            ("merge.tool", (false, true)),
            ("merge.guitool", (false, true)),
            (names.mergetool_cmd, (false, true)),
            (names.gui_mergetool_cmd, (false, true)),
            ("diff.tool", (true, false)),
            ("diff.guitool", (true, false)),
            (names.difftool_cmd, (true, false)),
            (names.gui_difftool_cmd, (true, false)),
            ("mergetool.prompt", (true, true)),
        ] {
            let mut settings = set_up.clone();
            settings.push((key, "meld"));
            assert_eq!(tools(&settings), expected, "{key}");
        }

        // Another copy of the program, such as the one before an update.
        let moved = build_config_entries_for(names, "/home/user/gitcomet");
        let moved: Vec<_> = moved
            .iter()
            .map(|entry| (entry.key, entry.value.as_str()))
            .collect();
        assert_eq!(tools(&moved), (false, false));

        let mut nameless = set_up.clone();
        nameless.retain(|(key, _)| !key.ends_with(".cmd"));
        assert_eq!(tools(&nameless), (false, false), "names without commands");
    }
}
