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

/// The modifiers held right now, whichever application has the keyboard.
///
/// GPUI hears of no key while the system runs a drag, be it one from another
/// application or its own that left the window, so the ones it last heard of
/// may be long released. Linux tells only the window that has the keyboard:
/// `None` there, and in a deterministic run.
pub fn held_now() -> Option<Modifiers> {
    if crate::ui_runtime::current().reads_held_keys() {
        ask_system()
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn ask_system() -> Option<Modifiers> {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags};
    let flags = NSEvent::modifierFlags_class();
    Some(Modifiers {
        control: flags.contains(NSEventModifierFlags::Control),
        alt: flags.contains(NSEventModifierFlags::Option),
        shift: flags.contains(NSEventModifierFlags::Shift),
        platform: flags.contains(NSEventModifierFlags::Command),
        function: flags.contains(NSEventModifierFlags::Function),
    })
}

#[cfg(target_os = "windows")]
fn ask_system() -> Option<Modifiers> {
    let keys = gitcomet_win32_window_utils::HeldKeys::read();
    Some(Modifiers {
        control: keys.control,
        alt: keys.alt,
        shift: keys.shift,
        platform: keys.windows,
        function: false,
    })
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn ask_system() -> Option<Modifiers> {
    None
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
