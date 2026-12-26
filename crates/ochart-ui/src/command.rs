//! Command registry, keyboard shortcuts and fuzzy command matching.
//!
//! Applications register [`CommandSpec`]s (id, label, optional shortcut string and enabled flag)
//! once and the toolkit matches them against key events, renders shortcut hints and lists
//! enabled commands in the command palette.

use std::fmt;

use ochart_platform::{Key, Modifiers};

/// Error returned when a shortcut string cannot be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutError {
    message: String,
}

impl ShortcutError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ShortcutError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ShortcutError {}

/// A keyboard shortcut: one logical key plus the exact modifier set that must be held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut {
    /// Logical key (printable keys use lowercased [`Key::Char`]).
    pub key: Key,
    /// Required modifiers (exact match).
    pub modifiers: Modifiers,
}

impl Shortcut {
    /// Creates a shortcut from a key and modifiers.
    pub fn new(key: Key, modifiers: Modifiers) -> Self {
        Self {
            key: normalize_key(key),
            modifiers,
        }
    }

    /// Parses strings such as `"Ctrl+K"`, `"Ctrl+Shift+Z"`, `"F1"`, `"Ctrl+,"` or `"Space"`.
    ///
    /// Modifier names are case-insensitive: `Ctrl`/`Control`, `Shift`, `Alt`. The final
    /// `+`-separated token is one printable character or a named key (`Enter`, `Esc`, `Tab`,
    /// `Space`, `Backspace`, `Delete`, `Insert`, `Left`, `Right`, `Up`, `Down`, `Home`,
    /// `End`, `PageUp`, `PageDown`, `F1`-`F12`).
    pub fn parse(text: &str) -> Result<Self, ShortcutError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(ShortcutError::new("shortcut string is empty"));
        }
        let tokens: Vec<&str> = trimmed.split('+').map(str::trim).collect();
        if tokens.iter().any(|token| token.is_empty()) {
            return Err(ShortcutError::new(format!(
                "shortcut '{text}' contains an empty token"
            )));
        }
        let (key_token, modifier_tokens) = tokens
            .split_last()
            .ok_or_else(|| ShortcutError::new("shortcut string is empty"))?;
        let mut modifiers = Modifiers::NONE;
        for token in modifier_tokens {
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => modifiers = modifiers.with_ctrl(),
                "shift" => modifiers = modifiers.with_shift(),
                "alt" => modifiers = modifiers.with_alt(),
                other => {
                    return Err(ShortcutError::new(format!(
                        "unknown modifier '{other}' in shortcut '{text}'"
                    )));
                }
            }
        }
        let key = parse_key(key_token).ok_or_else(|| {
            ShortcutError::new(format!("unknown key '{key_token}' in shortcut '{text}'"))
        })?;
        Ok(Self { key, modifiers })
    }

    /// True when a key event with `key` and `modifiers` matches this shortcut exactly.
    pub fn matches(&self, key: Key, modifiers: Modifiers) -> bool {
        self.key == normalize_key(key) && self.modifiers == modifiers
    }

    /// Canonical shortcut label such as `"Ctrl+Shift+Z"`.
    pub fn label(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.modifiers.ctrl {
            parts.push(String::from("Ctrl"));
        }
        if self.modifiers.shift {
            parts.push(String::from("Shift"));
        }
        if self.modifiers.alt {
            parts.push(String::from("Alt"));
        }
        parts.push(key_label(self.key));
        parts.join("+")
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.label())
    }
}

fn normalize_key(key: Key) -> Key {
    match key {
        Key::Char(character) => Key::from_char(character),
        other => other,
    }
}

fn parse_key(token: &str) -> Option<Key> {
    let mut chars = token.chars();
    if let (Some(single), None) = (chars.next(), chars.next()) {
        return Some(Key::from_char(single));
    }
    let lower = token.to_ascii_lowercase();
    let key = match lower.as_str() {
        "enter" | "return" => Key::Enter,
        "esc" | "escape" => Key::Escape,
        "tab" => Key::Tab,
        "space" | "spacebar" => Key::Space,
        "backspace" | "bksp" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "left" | "right" | "up" | "down" => match lower.as_str() {
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            _ => Key::Down,
        },
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        _ => return None,
    };
    Some(key)
}

fn key_label(key: Key) -> String {
    match key {
        Key::Escape => String::from("Esc"),
        Key::Enter => String::from("Enter"),
        Key::Tab => String::from("Tab"),
        Key::Backspace => String::from("Backspace"),
        Key::Delete => String::from("Del"),
        Key::Insert => String::from("Ins"),
        Key::Left => String::from("Left"),
        Key::Right => String::from("Right"),
        Key::Up => String::from("Up"),
        Key::Down => String::from("Down"),
        Key::Home => String::from("Home"),
        Key::End => String::from("End"),
        Key::PageUp => String::from("PgUp"),
        Key::PageDown => String::from("PgDn"),
        Key::Space => String::from("Space"),
        Key::F1 => String::from("F1"),
        Key::F2 => String::from("F2"),
        Key::F3 => String::from("F3"),
        Key::F4 => String::from("F4"),
        Key::F5 => String::from("F5"),
        Key::F6 => String::from("F6"),
        Key::F7 => String::from("F7"),
        Key::F8 => String::from("F8"),
        Key::F9 => String::from("F9"),
        Key::F10 => String::from("F10"),
        Key::F11 => String::from("F11"),
        Key::F12 => String::from("F12"),
        Key::Char(character) => character.to_ascii_uppercase().to_string(),
    }
}

/// One registered command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    /// Stable command identifier emitted in [`UiAction::Command`](crate::UiAction::Command).
    pub id: String,
    /// Human-readable label shown in menus and the command palette.
    pub label: String,
    /// Primary keyboard shortcut.
    pub shortcut: Option<Shortcut>,
    /// Additional alternative shortcuts that fire the same command (for example
    /// `Backspace` alongside `Delete`).
    pub extra_shortcuts: Vec<Shortcut>,
    /// Disabled commands do not fire shortcuts and are hidden from the palette.
    pub enabled: bool,
}

impl CommandSpec {
    /// Creates an enabled command without a shortcut.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            shortcut: None,
            extra_shortcuts: Vec::new(),
            enabled: true,
        }
    }

    /// Attaches a parsed primary shortcut.
    pub fn with_shortcut(mut self, shortcut: Shortcut) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    /// Attaches an alternative shortcut (ignored when it duplicates an existing binding).
    pub fn with_extra_shortcut(mut self, shortcut: Shortcut) -> Self {
        if self.shortcut != Some(shortcut) && !self.extra_shortcuts.contains(&shortcut) {
            self.extra_shortcuts.push(shortcut);
        }
        self
    }

    /// Parses `text` and attaches it as an alternative shortcut.
    ///
    /// # Errors
    ///
    /// Returns [`ShortcutError`] when the shortcut string is invalid.
    pub fn with_extra_shortcut_str(mut self, text: &str) -> Result<Self, ShortcutError> {
        let shortcut = Shortcut::parse(text)?;
        if self.shortcut != Some(shortcut) && !self.extra_shortcuts.contains(&shortcut) {
            self.extra_shortcuts.push(shortcut);
        }
        Ok(self)
    }

    /// True when `key` + `modifiers` match the primary shortcut or any alternative binding.
    pub fn matches_shortcut(&self, key: Key, modifiers: Modifiers) -> bool {
        self.shortcut
            .iter()
            .chain(self.extra_shortcuts.iter())
            .any(|shortcut| shortcut.matches(key, modifiers))
    }

    /// All shortcut hints joined for display (for example `"Del / Backspace"`), when bound.
    pub fn shortcut_hint(&self) -> Option<String> {
        let mut labels = self
            .shortcut
            .iter()
            .chain(self.extra_shortcuts.iter())
            .map(|shortcut| shortcut.label());
        let first = labels.next()?;
        let rest: Vec<String> = labels.collect();
        if rest.is_empty() {
            Some(first)
        } else {
            Some(format!("{first} / {}", rest.join(" / ")))
        }
    }

    /// Parses `text` and attaches it as the shortcut.
    ///
    /// # Errors
    ///
    /// Returns [`ShortcutError`] when the shortcut string is invalid.
    pub fn with_shortcut_str(mut self, text: &str) -> Result<Self, ShortcutError> {
        self.shortcut = Some(Shortcut::parse(text)?);
        Ok(self)
    }

    /// Marks the command disabled.
    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }
}

/// Ordered collection of commands addressable by id.
#[derive(Clone, Debug, Default)]
pub struct CommandRegistry {
    commands: Vec<CommandSpec>,
}

impl CommandRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a command, replacing any existing command with the same id in place.
    pub fn register(&mut self, spec: CommandSpec) {
        if let Some(existing) = self.commands.iter_mut().find(|item| item.id == spec.id) {
            *existing = spec;
        } else {
            self.commands.push(spec);
        }
    }

    /// Removes the command with `id`; returns true when one was removed.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.commands.len();
        self.commands.retain(|item| item.id != id);
        self.commands.len() != before
    }

    /// Enables or disables the command with `id`.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        if let Some(command) = self.commands.iter_mut().find(|item| item.id == id) {
            command.enabled = enabled;
        }
    }

    /// Looks up a command by id.
    pub fn get(&self, id: &str) -> Option<&CommandSpec> {
        self.commands.iter().find(|item| item.id == id)
    }

    /// Looks up a command by id for modification.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut CommandSpec> {
        self.commands.iter_mut().find(|item| item.id == id)
    }

    /// Iterates over all commands in registration order.
    pub fn iter(&self) -> impl Iterator<Item = &CommandSpec> {
        self.commands.iter()
    }

    /// Number of registered commands.
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// True when no command is registered.
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Canonical shortcut label for a registered command, if it has one.
    pub fn shortcut_for(&self, id: &str) -> Option<String> {
        self.get(id)
            .and_then(|command| command.shortcut)
            .map(|shortcut| shortcut.label())
    }

    /// Finds the first enabled command whose primary or alternative shortcut matches the key
    /// event exactly.
    pub fn match_shortcut(&self, key: Key, modifiers: Modifiers) -> Option<&CommandSpec> {
        self.commands
            .iter()
            .find(|command| command.enabled && command.matches_shortcut(key, modifiers))
    }

    /// Lists enabled commands whose label fuzzy-matches `query` (case-insensitive subsequence).
    pub fn filter(&self, query: &str) -> Vec<&CommandSpec> {
        self.commands
            .iter()
            .filter(|command| command.enabled && fuzzy_match(&command.label, query))
            .collect()
    }
}

/// Case-insensitive subsequence match used by the command palette.
pub fn fuzzy_match(haystack: &str, needle: &str) -> bool {
    let mut wanted = needle.chars().flat_map(char::to_lowercase).peekable();
    if wanted.peek().is_none() {
        return true;
    }
    for character in haystack.chars().flat_map(char::to_lowercase) {
        if Some(&character) == wanted.peek() {
            wanted.next();
            if wanted.peek().is_none() {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_parse_and_label_round_trip() {
        let shortcut = Shortcut::parse("Ctrl+Shift+Z").expect("valid");
        assert!(shortcut.modifiers.ctrl && shortcut.modifiers.shift && !shortcut.modifiers.alt);
        assert_eq!(shortcut.key, Key::Char('z'));
        assert_eq!(shortcut.label(), "Ctrl+Shift+Z");
        assert!(shortcut.matches(Key::Char('Z'), Modifiers::new(true, true, false)));
        assert!(!shortcut.matches(Key::Char('z'), Modifiers::NONE));

        let palette = Shortcut::parse("Ctrl+K").expect("valid");
        assert_eq!(palette.label(), "Ctrl+K");
        assert!(palette.matches(Key::Char('k'), Modifiers::NONE.with_ctrl()));

        assert_eq!(Shortcut::parse("F1").expect("valid").label(), "F1");
        assert_eq!(Shortcut::parse("Ctrl+,").expect("valid").label(), "Ctrl+,");
        assert_eq!(
            Shortcut::parse("Ctrl+O").expect("valid").to_string(),
            "Ctrl+O"
        );
        assert_eq!(Shortcut::parse("Space").expect("valid").key, Key::Space);
        assert_eq!(Shortcut::parse("Alt+F4").expect("valid").label(), "Alt+F4");
        assert_eq!(
            Shortcut::parse("ctrl+pgdn").expect("valid").label(),
            "Ctrl+PgDn"
        );
        assert_eq!(
            Shortcut::parse("Ctrl+Enter").expect("valid").key,
            Key::Enter
        );
    }

    #[test]
    fn shortcut_parse_rejects_bad_input() {
        assert!(Shortcut::parse("").is_err());
        assert!(Shortcut::parse("Ctrl+").is_err());
        assert!(Shortcut::parse("Meta+K").is_err());
        assert!(Shortcut::parse("Ctrl+NotAKey").is_err());
    }

    #[test]
    fn registry_matches_enabled_commands_and_filters() {
        let mut registry = CommandRegistry::new();
        registry.register(
            CommandSpec::new("save", "Save snapshot")
                .with_shortcut_str("Ctrl+S")
                .expect("shortcut"),
        );
        registry.register(
            CommandSpec::new("import", "Import data...")
                .with_shortcut_str("Ctrl+Shift+I")
                .expect("shortcut"),
        );
        registry.register(CommandSpec::new("hidden", "Hidden command").disabled());
        assert_eq!(registry.len(), 3);
        assert_eq!(registry.shortcut_for("save").as_deref(), Some("Ctrl+S"));
        assert!(registry.shortcut_for("hidden").is_none());

        let matched = registry
            .match_shortcut(Key::Char('s'), Modifiers::NONE.with_ctrl())
            .map(|command| command.id.as_str());
        assert_eq!(matched, Some("save"));
        assert!(
            registry
                .match_shortcut(Key::Char('s'), Modifiers::new(true, true, false))
                .is_none()
        );

        let ids: Vec<&str> = registry.filter("").iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["save", "import"]);
        let ids: Vec<&str> = registry
            .filter("imp")
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(ids, vec!["import"]);
        assert!(registry.filter("zzz").is_empty());

        registry.set_enabled("hidden", true);
        assert!(registry.match_shortcut(Key::F1, Modifiers::NONE).is_none());
        registry.register(
            CommandSpec::new("save", "Save again")
                .with_shortcut(Shortcut::parse("F2").expect("valid")),
        );
        assert_eq!(registry.len(), 3);
        assert_eq!(
            registry.get("save").map(|c| c.label.as_str()),
            Some("Save again")
        );
        assert!(registry.remove("hidden"));
        assert!(!registry.remove("hidden"));
        assert_eq!(registry.filter("").len(), 2);
        let ids: Vec<String> = registry.iter().map(|c| c.id.clone()).collect();
        assert_eq!(ids, vec!["save", "import"]);
        assert!(fuzzy_match("Import data...", "IDA"));
        assert!(!fuzzy_match("Import data...", "xyz"));
        assert!(fuzzy_match("anything", ""));
        let _ = &mut registry.get_mut("save").expect("exists");

        // Alternative shortcuts fire the same command; primary lookup/hint stay stable.
        registry.register(
            CommandSpec::new("delete", "Delete drawing")
                .with_shortcut_str("Delete")
                .expect("shortcut")
                .with_extra_shortcut_str("Backspace")
                .expect("shortcut")
                .with_extra_shortcut_str("Delete")
                .expect("duplicate is ignored"),
        );
        let delete = registry.get("delete").expect("delete registered");
        assert_eq!(delete.extra_shortcuts.len(), 1);
        assert_eq!(delete.shortcut_hint().as_deref(), Some("Del / Backspace"));
        assert_eq!(
            registry
                .match_shortcut(Key::Delete, Modifiers::NONE)
                .map(|command| command.id.as_str()),
            Some("delete")
        );
        assert_eq!(
            registry
                .match_shortcut(Key::Backspace, Modifiers::NONE)
                .map(|command| command.id.as_str()),
            Some("delete")
        );
        assert!(
            registry
                .match_shortcut(Key::Backspace, Modifiers::NONE.with_ctrl())
                .is_none()
        );
        registry.set_enabled("delete", false);
        assert!(
            registry
                .match_shortcut(Key::Backspace, Modifiers::NONE)
                .is_none()
        );
        registry.set_enabled("delete", true);
    }
}
