//! The modifier that platform shortcuts are built on.

use gpui::{
    Action, App, InvalidKeystrokeError, KeyBinding, KeyBindingContextPredicate, Keystroke,
    Modifiers, OperatingSystem,
};

/// Whether the shortcut modifier is held: Cmd on macOS, Ctrl elsewhere. The
/// same answer as GPUI's own `secondary`, for code that has no app to ask.
pub fn is_secondary(modifiers: &Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.platform
    } else {
        modifiers.control
    }
}

/// [`is_secondary`]'s modifier, held on its own.
pub fn secondary() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::command()
    } else {
        Modifiers::control()
    }
}

/// Parses a keystroke, reading `secondary-` as the modifier [`is_secondary`]
/// looks for.
pub fn parse_keystroke(source: &str) -> Result<Keystroke, InvalidKeystrokeError> {
    let os = if cfg!(target_os = "macos") {
        OperatingSystem::Mac
    } else {
        OperatingSystem::Linux
    };
    Keystroke::parse_with_os(source, os)
}

/// Like [`KeyBinding::new`], for keystrokes that use `secondary-` or are not
/// known at compile time. Panics on ones that do not parse, as it does.
pub fn key_binding(
    keystrokes: &str,
    action: impl Action,
    context: Option<&str>,
    cx: &App,
) -> KeyBinding {
    let context = context.map(|context| {
        KeyBindingContextPredicate::parse(context)
            .expect("a key binding's context should parse")
            .into()
    });
    KeyBinding::load(keystrokes, Box::new(action), context, false, None, cx)
        .expect("a key binding's keystrokes should parse")
}
