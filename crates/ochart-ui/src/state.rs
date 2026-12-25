//! Persistent per-frame toolkit state: focus, pointer capture, text edit buffers, scroll
//! offsets, widget values and overlay state.
//!
//! Widgets keep their state across frames in [`UiState`], keyed by [`Id`]. Application-owned
//! values (checkbox state, selected tab, text contents) are passed in every frame; the toolkit
//! emits [`UiAction`](crate::UiAction)s when the user requests a change.

use std::collections::HashMap;

use ochart_platform::Clipboard;

use crate::action::UiAction;
use crate::command::CommandRegistry;
use crate::id::Id;
use crate::theme::Theme;

/// Snapshot used by text undo / redo stacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TextSnapshot {
    pub text: String,
    pub caret: usize,
    pub anchor: usize,
}

/// Editable single-line text buffer with selection, undo/redo and horizontal scrolling.
#[derive(Clone, Debug, Default)]
pub(crate) struct TextBuffer {
    pub text: String,
    pub caret: usize,
    pub anchor: usize,
    pub undo: Vec<TextSnapshot>,
    pub redo: Vec<TextSnapshot>,
    pub focus_text: Option<String>,
    pub scroll_x: f32,
    pub last_edit_ms: i64,
}

const MAX_UNDO: usize = 200;

impl TextBuffer {
    /// Creates an empty buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a buffer initialised with `text` and the caret at the end.
    pub fn with_text(text: &str) -> Self {
        let mut buffer = Self::new();
        buffer.text = text.to_owned();
        buffer.caret = buffer.text.len();
        buffer.anchor = buffer.caret;
        buffer
    }

    /// Normalised selection range `(start, end)` or `None` when nothing is selected.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let caret = clamp_boundary(&self.text, self.caret);
        let anchor = clamp_boundary(&self.text, self.anchor);
        if caret == anchor {
            None
        } else if caret < anchor {
            Some((caret, anchor))
        } else {
            Some((anchor, caret))
        }
    }

    /// Selected substring, if any.
    pub fn selected_text(&self) -> Option<&str> {
        self.selection().map(|(start, end)| &self.text[start..end])
    }

    /// Clears selection.
    pub fn clear_selection(&mut self) {
        self.anchor = self.caret;
    }

    fn snapshot(&self) -> TextSnapshot {
        TextSnapshot {
            text: self.text.clone(),
            caret: self.caret,
            anchor: self.anchor,
        }
    }

    fn push_undo(&mut self) {
        self.undo.push(self.snapshot());
        if self.undo.len() > MAX_UNDO {
            let overflow = self.undo.len() - MAX_UNDO;
            self.undo.drain(0..overflow);
        }
        self.redo.clear();
    }

    fn restore(&mut self, snapshot: TextSnapshot) {
        self.text = snapshot.text;
        self.caret = clamp_boundary(&self.text, snapshot.caret);
        self.anchor = clamp_boundary(&self.text, snapshot.anchor);
        self.scroll_x = 0.0;
    }

    /// Replaces the whole buffer (application sync) and resets edit history.
    pub fn set_text(&mut self, text: &str) {
        self.text = text.to_owned();
        self.caret = self.text.len();
        self.anchor = self.caret;
        self.undo.clear();
        self.redo.clear();
        self.scroll_x = 0.0;
        self.focus_text = None;
    }

    /// Records the value shown when focus was gained (for Escape revert).
    pub fn begin_focus(&mut self) {
        self.focus_text = Some(self.text.clone());
    }

    /// Reverts to the value recorded at focus time; returns true when it changed.
    pub fn revert(&mut self) -> bool {
        let Some(previous) = self.focus_text.take() else {
            return false;
        };
        if previous == self.text {
            return false;
        }
        self.push_undo();
        self.text = previous;
        self.caret = self.text.len();
        self.anchor = self.caret;
        self.scroll_x = 0.0;
        true
    }

    /// Inserts `insert` at the caret, replacing any selection.
    pub fn insert(&mut self, insert: &str, now_ms: i64) -> bool {
        let filtered: String = insert
            .chars()
            .filter(|character| !character.is_control())
            .collect();
        if filtered.is_empty() {
            return false;
        }
        let (start, end) = match self.selection() {
            Some((start, end)) => (start, end),
            None => (self.caret, self.caret),
        };
        self.push_undo();
        self.text.replace_range(start..end, &filtered);
        self.caret = start + filtered.len();
        self.anchor = self.caret;
        self.last_edit_ms = now_ms;
        true
    }

    /// Deletes the selected range, or one character before the caret.
    pub fn backspace(&mut self, now_ms: i64) -> bool {
        if let Some((start, end)) = self.selection() {
            self.push_undo();
            self.text.replace_range(start..end, "");
            self.caret = start;
            self.anchor = start;
            self.last_edit_ms = now_ms;
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let previous = prev_boundary(&self.text, self.caret);
        self.push_undo();
        self.text.replace_range(previous..self.caret, "");
        self.caret = previous;
        self.anchor = previous;
        self.last_edit_ms = now_ms;
        true
    }

    /// Deletes a whole word before the caret (Ctrl+Backspace).
    pub fn backspace_word(&mut self, now_ms: i64) -> bool {
        if self.selection().is_some() {
            return self.backspace(now_ms);
        }
        if self.caret == 0 {
            return false;
        }
        let target = word_left(&self.text, self.caret);
        self.push_undo();
        self.text.replace_range(target..self.caret, "");
        self.caret = target;
        self.anchor = target;
        self.last_edit_ms = now_ms;
        true
    }

    /// Deletes the selected range, or one character after the caret.
    pub fn delete(&mut self, now_ms: i64) -> bool {
        if let Some((start, end)) = self.selection() {
            self.push_undo();
            self.text.replace_range(start..end, "");
            self.caret = start;
            self.anchor = start;
            self.last_edit_ms = now_ms;
            return true;
        }
        if self.caret >= self.text.len() {
            return false;
        }
        let next = next_boundary(&self.text, self.caret);
        self.push_undo();
        self.text.replace_range(self.caret..next, "");
        self.anchor = self.caret;
        self.last_edit_ms = now_ms;
        true
    }

    /// Deletes a whole word after the caret (Ctrl+Delete).
    pub fn delete_word(&mut self, now_ms: i64) -> bool {
        if self.selection().is_some() {
            return self.delete(now_ms);
        }
        if self.caret >= self.text.len() {
            return false;
        }
        let target = word_right(&self.text, self.caret);
        self.push_undo();
        self.text.replace_range(self.caret..target, "");
        self.anchor = self.caret;
        self.last_edit_ms = now_ms;
        true
    }

    /// Moves the caret one character (or word) left; extends the selection when `shift` is set.
    pub fn move_left(&mut self, shift: bool, ctrl: bool) {
        let target = if ctrl {
            word_left(&self.text, self.caret)
        } else {
            prev_boundary(&self.text, self.caret)
        };
        self.move_caret_to(target, shift);
    }

    /// Moves the caret one character (or word) right.
    pub fn move_right(&mut self, shift: bool, ctrl: bool) {
        let target = if ctrl {
            word_right(&self.text, self.caret)
        } else {
            next_boundary(&self.text, self.caret)
        };
        self.move_caret_to(target, shift);
    }

    /// Moves the caret to the start of the text.
    pub fn move_home(&mut self, shift: bool) {
        self.move_caret_to(0, shift);
    }

    /// Moves the caret to the end of the text.
    pub fn move_end(&mut self, shift: bool) {
        let end = self.text.len();
        self.move_caret_to(end, shift);
    }

    /// Moves the caret to `target`, extending the selection when `shift` is set.
    pub fn move_caret_to(&mut self, target: usize, shift: bool) {
        self.caret = clamp_boundary(&self.text, target);
        if !shift {
            self.anchor = self.caret;
        }
    }

    /// Selects the whole text.
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// Undoes the last edit.
    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.redo.push(current);
        self.restore(snapshot);
        true
    }

    /// Redoes the last undone edit.
    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.undo.push(current);
        self.restore(snapshot);
        true
    }

    /// Copies the selection to the clipboard; returns true when something was copied.
    pub fn copy(&mut self, clipboard: &mut dyn Clipboard) -> bool {
        if let Some(text) = self.selected_text() {
            let owned = text.to_owned();
            clipboard.set_text(&owned);
            true
        } else {
            false
        }
    }

    /// Cuts the selection to the clipboard; returns true when something was cut.
    pub fn cut(&mut self, clipboard: &mut dyn Clipboard, now_ms: i64) -> bool {
        let Some(selected) = self.selected_text().map(str::to_owned) else {
            return false;
        };
        clipboard.set_text(&selected);
        let (start, end) = self.selection().unwrap_or((self.caret, self.caret));
        self.push_undo();
        self.text.replace_range(start..end, "");
        self.caret = start;
        self.anchor = start;
        self.last_edit_ms = now_ms;
        true
    }

    /// Inserts clipboard text at the caret; returns true when the buffer changed.
    pub fn paste(&mut self, clipboard: &mut dyn Clipboard, now_ms: i64) -> bool {
        let Some(text) = clipboard.get_text() else {
            return false;
        };
        let single_line: String = text
            .chars()
            .filter(|character| *character != '\n' && *character != '\r' && !character.is_control())
            .collect();
        if single_line.is_empty() {
            return false;
        }
        self.insert(&single_line, now_ms)
    }
}

/// Numeric input state (effective value plus the last value the application passed).
#[derive(Clone, Debug, Default)]
pub(crate) struct NumericState {
    pub value: f64,
    pub last_passed: Option<f64>,
    pub editing: bool,
    pub focus_value: f64,
    pub has_value: bool,
}

/// Slider state (effective value plus the last value the application passed).
#[derive(Clone, Debug, Default)]
pub(crate) struct SliderState {
    pub value: f32,
    pub last_passed: Option<f32>,
    pub has_value: bool,
}

/// Virtual list state (selection plus the last selection the application passed).
#[derive(Clone, Debug, Default)]
pub(crate) struct ListState {
    pub selected: Option<usize>,
    pub last_passed: Option<Option<usize>>,
    pub initialized: bool,
    /// Last selection that was automatically scrolled into view (avoids re-pinning scroll).
    pub last_auto_scroll: Option<Option<usize>>,
    /// Last item count seen (a count change re-checks visibility once).
    pub last_count: Option<usize>,
}

/// Splitter state (effective size plus the last size the application passed).
#[derive(Clone, Debug, Default)]
pub(crate) struct SplitState {
    pub size: f32,
    pub last_passed: Option<f32>,
    pub default_size: f32,
    pub initialized: bool,
}

/// Toast lifetime state.
#[derive(Clone, Debug, Default)]
pub(crate) struct ToastState {
    pub shown_ms: Option<i64>,
    pub hovered: bool,
    pub dismissed: bool,
    /// Previous frame time, used to pause the dwell timer while hovered.
    pub last_frame_ms: Option<i64>,
    /// Frame number in which the toast was last built (re-showing after absence restarts it).
    pub last_built_frame: Option<u64>,
}

/// Persistent state attached to one widget id.
#[derive(Clone, Debug, Default)]
pub(crate) struct NodeState {
    pub text: Option<TextBuffer>,
    pub numeric: Option<NumericState>,
    pub slider: Option<SliderState>,
    pub list: Option<ListState>,
    pub split: Option<SplitState>,
    pub toast: ToastState,
    pub scroll: f32,
    pub scroll_initialized: bool,
    pub scroll_last_ms: Option<i64>,
    pub hover_start_ms: Option<i64>,
    pub menu_pos: Option<(f32, f32)>,
}

/// Pointer capture target while a drag is in progress.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Capture {
    Slider(Id),
    Splitter(Id),
    ScrollThumb { owner: Id, grab: f32 },
    TextSelect(Id),
}

/// Kind of an open popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PopupKind {
    Dropdown,
    Menu,
}

/// State of the open dropdown or menu popup.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PopupState {
    pub owner: Id,
    pub kind: PopupKind,
    pub highlight: usize,
}

/// Persistent toolkit state kept across frames.
#[derive(Debug, Default)]
pub(crate) struct UiState {
    pub nodes: HashMap<Id, NodeState>,
    pub focus: Option<Id>,
    pub focus_visible: bool,
    pub hover: Option<Id>,
    pub pressed: Option<Id>,
    pub capture: Option<Capture>,
    pub pointer: Option<(f32, f32)>,
    pub pointer_inside: bool,
    pub last_modals: Vec<Id>,
    pub modal_restore_focus: Option<Id>,
    pub dismissed_modal: Option<(u64, Id)>,
    pub palette_open: bool,
    pub palette_restore_focus: Option<Id>,
    pub palette: TextBuffer,
    pub palette_selected: usize,
    pub popup: Option<PopupState>,
    pub frame: u64,
    pub last_actions: Vec<UiAction>,
    pub tooltip_suppressed: bool,
    pub last_click_id: Option<Id>,
    pub last_click_index: Option<usize>,
    pub last_click_ms: Option<i64>,
    /// Pending toast action press: `(toast id, action id)` emitted on release inside the action.
    pub toast_press: Option<(Id, Id)>,
}

impl UiState {
    /// Returns (creating if needed) the state entry for `id`.
    pub fn node(&mut self, id: Id) -> &mut NodeState {
        self.nodes.entry(id).or_default()
    }

    /// Borrows the state entry for `id` when it exists.
    pub fn node_ref(&self, id: Id) -> Option<&NodeState> {
        self.nodes.get(&id)
    }
}

/// Runtime configuration and registries owned by [`Ui`](crate::Ui).
#[derive(Debug)]
pub(crate) struct UiConfig {
    pub theme: Theme,
    pub commands: CommandRegistry,
    pub reduced_motion: bool,
    pub text_scale: f32,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: Theme::dark(),
            commands: CommandRegistry::new(),
            reduced_motion: false,
            text_scale: 1.0,
        }
    }
}

/// Clamps `index` to a UTF-8 character boundary of `text`.
pub(crate) fn clamp_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// Byte offset of the character boundary before `index`.
pub(crate) fn prev_boundary(text: &str, index: usize) -> usize {
    let index = clamp_boundary(text, index);
    if index == 0 {
        return 0;
    }
    let mut previous = index - 1;
    while previous > 0 && !text.is_char_boundary(previous) {
        previous -= 1;
    }
    previous
}

/// Byte offset of the character boundary after `index`.
pub(crate) fn next_boundary(text: &str, index: usize) -> usize {
    let index = clamp_boundary(text, index);
    if index >= text.len() {
        return text.len();
    }
    let mut next = index + 1;
    while next < text.len() && !text.is_char_boundary(next) {
        next += 1;
    }
    next
}

fn is_word_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// Byte offset of the start of the word before `index`.
pub(crate) fn word_left(text: &str, index: usize) -> usize {
    let mut current = clamp_boundary(text, index);
    // Skip non-word characters immediately before the caret.
    while current > 0 {
        let previous = prev_boundary(text, current);
        let Some(character) = text[previous..current].chars().next() else {
            break;
        };
        if is_word_char(character) {
            break;
        }
        current = previous;
    }
    while current > 0 {
        let previous = prev_boundary(text, current);
        let Some(character) = text[previous..current].chars().next() else {
            break;
        };
        if !is_word_char(character) {
            break;
        }
        current = previous;
    }
    current
}

/// Byte offset of the end of the word after `index`.
pub(crate) fn word_right(text: &str, index: usize) -> usize {
    let mut current = clamp_boundary(text, index);
    while current < text.len() {
        let Some(character) = text[current..].chars().next() else {
            break;
        };
        if is_word_char(character) {
            break;
        }
        current += character.len_utf8();
    }
    while current < text.len() {
        let Some(character) = text[current..].chars().next() else {
            break;
        };
        if !is_word_char(character) {
            break;
        }
        current += character.len_utf8();
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestClipboard {
        text: Option<String>,
    }

    impl Clipboard for TestClipboard {
        fn get_text(&mut self) -> Option<String> {
            self.text.clone()
        }
        fn set_text(&mut self, text: &str) {
            self.text = Some(text.to_owned());
        }
    }

    #[test]
    fn text_buffer_editing_selection_undo_clipboard() {
        let mut clipboard = TestClipboard { text: None };
        let mut buffer = TextBuffer::with_text("hello world");
        assert_eq!(buffer.selection(), None);

        buffer.move_caret_to(0, false);
        buffer.move_right(true, false);
        buffer.move_right(true, false);
        assert_eq!(buffer.selection(), Some((0, 2)));
        assert_eq!(buffer.selected_text(), Some("he"));
        assert!(buffer.copy(&mut clipboard));
        assert_eq!(clipboard.get_text().as_deref(), Some("he"));
        assert!(buffer.cut(&mut clipboard, 10));
        assert_eq!(buffer.text, "llo world");
        assert_eq!(buffer.caret, 0);

        buffer.move_end(false);
        assert!(buffer.paste(&mut clipboard, 20));
        assert_eq!(buffer.text, "llo worldhe");
        assert_eq!(buffer.caret, buffer.text.len());

        assert!(buffer.undo());
        assert_eq!(buffer.text, "llo world");
        assert!(buffer.undo());
        assert_eq!(buffer.text, "hello world");
        assert!(!buffer.undo());
        assert!(buffer.redo());
        assert_eq!(buffer.text, "llo world");
        assert!(buffer.redo());
        assert_eq!(buffer.text, "llo worldhe");
        assert!(!buffer.redo());

        buffer.select_all();
        assert!(buffer.insert("new", 30));
        assert_eq!(buffer.text, "new");
        assert!(buffer.backspace(31));
        assert_eq!(buffer.text, "ne");
        buffer.move_caret_to(0, false);
        assert!(buffer.delete(32));
        assert_eq!(buffer.text, "e");
        assert!(!buffer.backspace(33));
        assert!(buffer.delete(34));
        assert_eq!(buffer.text, "");
        assert!(!buffer.delete(35));
        assert!(!buffer.copy(&mut clipboard));
    }

    #[test]
    fn word_movement_and_punctuation_clamping() {
        let mut buffer = TextBuffer::with_text("alpha beta_gamma  delta");
        buffer.move_end(false);
        buffer.move_left(false, true);
        assert_eq!(&buffer.text[buffer.caret..], "delta");
        buffer.move_left(false, true);
        assert_eq!(&buffer.text[buffer.caret..], "beta_gamma  delta");
        buffer.move_right(false, true);
        assert_eq!(buffer.caret, 16);
        buffer.move_home(false);
        buffer.move_right(false, true);
        assert_eq!(buffer.caret, 5);
        buffer.move_right(false, true);
        assert_eq!(buffer.caret, 16);
        buffer.move_right(false, true);
        assert_eq!(buffer.caret, buffer.text.len());
        buffer.select_all();
        assert!(buffer.backspace_word(1));
        assert_eq!(buffer.text, "");
        let mut unicode = TextBuffer::with_text("aé中b");
        unicode.move_end(false);
        unicode.move_left(false, false);
        assert_eq!(&unicode.text[unicode.caret..], "b");
        unicode.move_left(false, false);
        assert_eq!(&unicode.text[unicode.caret..], "中b");
        unicode.move_caret_to(999, false);
        assert_eq!(unicode.caret, unicode.text.len());
        unicode.move_caret_to(2, false);
        assert!(unicode.text.is_char_boundary(unicode.caret));
    }

    #[test]
    fn focus_revert_and_sanitising() {
        let mut buffer = TextBuffer::with_text("abc");
        buffer.begin_focus();
        assert!(buffer.insert("d", 1));
        assert!(!buffer.insert("\n\t", 2));
        assert_eq!(buffer.text, "abcd");
        assert!(buffer.revert());
        assert_eq!(buffer.text, "abc");
        assert!(!buffer.revert());
        buffer.set_text("z");
        assert_eq!(
            (buffer.text.as_str(), buffer.caret, buffer.anchor),
            ("z", 1, 1)
        );
    }
}
