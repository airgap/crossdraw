use super::MAX_BYTES;
use std::{collections::VecDeque, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

const MAX_EDITS: usize = 64;

#[derive(Clone)]
struct State {
    text: String,
    selection: Range<usize>,
}

/// Logical UTF-8 offsets match the source clusters returned by the shaper.
pub struct Editor {
    current: State,
    undo: VecDeque<State>,
    redo: Vec<State>,
}

impl Editor {
    pub fn new(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Text exceeds 64 KiB".into());
        }
        Ok(Self {
            current: State {
                text: text.into(),
                selection: text.len()..text.len(),
            },
            undo: VecDeque::new(),
            redo: Vec::new(),
        })
    }

    pub fn text(&self) -> &str {
        &self.current.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.current.selection.clone()
    }

    pub fn select(&mut self, range: Range<usize>) -> Result<(), String> {
        let boundary = |offset| {
            offset == self.text().len()
                || self.text().grapheme_indices(true).any(|(i, _)| i == offset)
        };
        if range.start > range.end || !boundary(range.start) || !boundary(range.end) {
            return Err("Selection must start and end on grapheme boundaries".into());
        }
        self.current.selection = range;
        Ok(())
    }

    pub fn replace_selection(&mut self, insert: &str) -> Result<bool, String> {
        self.replace(self.selection(), insert)
    }

    pub fn backspace(&mut self) -> Result<bool, String> {
        let mut range = self.selection();
        if range.is_empty() {
            let Some((start, _)) = self.text()[..range.end].grapheme_indices(true).next_back()
            else {
                return Ok(false);
            };
            range.start = start;
        }
        self.replace(range, "")
    }

    fn replace(&mut self, range: Range<usize>, insert: &str) -> Result<bool, String> {
        if insert.len() > MAX_BYTES - (self.text().len() - range.len()) {
            return Err("Text exceeds 64 KiB".into());
        }
        if &self.text()[range.clone()] == insert {
            return Ok(false);
        }

        let after = range.start + insert.len();
        let mut text = self.text().to_owned();
        text.replace_range(range, insert);
        // A joining character can merge the insertion with the following cluster.
        let caret = text
            .grapheme_indices(true)
            .find(|(i, _)| *i >= after)
            .map_or(text.len(), |(i, _)| i);
        let next = State {
            text,
            selection: caret..caret,
        };
        if self.undo.len() == MAX_EDITS {
            self.undo.pop_front();
        }
        self.undo
            .push_back(std::mem::replace(&mut self.current, next));
        self.redo.clear();
        Ok(true)
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop_back() else {
            return false;
        };
        self.redo
            .push(std::mem::replace(&mut self.current, previous));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo
            .push_back(std::mem::replace(&mut self.current, next));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_restore_selection_and_respect_graphemes() {
        let mut editor = Editor::new("אe\u{301}👩‍🎨🇯🇵\r\n").unwrap();
        for cluster in ["\r\n", "🇯🇵", "👩‍🎨", "e\u{301}", "א"] {
            let start = editor.text().len() - cluster.len();
            let end = editor.text().len();
            assert!(editor.select(start + 1..end).is_err());
            assert_eq!(editor.selection(), end..end);
            assert!(editor.backspace().unwrap());
            assert_eq!(editor.selection(), start..start);
            assert!(editor.undo());
            assert_eq!(editor.selection(), end..end);
            assert_eq!(&editor.text()[start..], cluster);
            assert!(editor.redo());
        }
        assert!(!editor.backspace().unwrap());
        assert_eq!(editor.text(), "");
    }

    #[test]
    fn joining_insert_redo_branch_and_failed_edit() {
        let mut editor = Editor::new("👩#🎨").unwrap();
        editor.select(4..5).unwrap();
        assert!(editor.replace_selection("\u{200d}").unwrap());
        assert_eq!(editor.text(), "👩‍🎨");
        assert_eq!(editor.selection(), 11..11);
        assert!(editor.undo());
        assert_eq!(editor.selection(), 4..5);
        assert!(editor.replace_selection(&"A".repeat(MAX_BYTES)).is_err());
        assert!(!editor.replace_selection("#").unwrap());
        assert!(editor.redo());
        assert!(editor.undo());
        assert!(editor.replace_selection(" and ").unwrap());
        assert_eq!(editor.text(), "👩 and 🎨");
        assert!(!editor.redo());
    }

    #[test]
    fn history_and_input_are_bounded() {
        assert!(Editor::new(&"a".repeat(MAX_BYTES + 1)).is_err());
        let mut editor = Editor::new("").unwrap();
        for _ in 0..=MAX_EDITS {
            assert!(editor.replace_selection("x").unwrap());
        }
        for _ in 0..MAX_EDITS {
            assert!(editor.undo());
        }
        assert!(!editor.undo());
        assert_eq!(editor.text(), "x");
    }
}
