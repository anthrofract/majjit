use std::sync::Arc;

use majjit_core::prompt::{Answer, Candidate, Prompt, PromptKind};

use crossterm::event::{KeyCode, KeyEvent};
use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use ratatui::{style::Style, widgets::Block};
use ratatui_textarea::{CursorMove, TextArea};

/// Editing state for the active prompt
pub struct TextInput {
    pub title: &'static str,
    textarea: TextArea<'static>,
    selection: Option<Selection>,
    viewport_height: usize,
}

/// Candidates of a select prompt that match the query, ordered so the best match is last
pub struct Selection {
    pub candidates: Arc<[Candidate]>,
    filtered: Vec<FilteredCandidate>,
    selected: usize,
}

pub struct FilteredCandidate {
    pub candidate_index: usize,
    score: i64,
    pub match_positions: Vec<usize>,
}

impl TextInput {
    pub fn new(prompt: &Prompt) -> Self {
        let (initial, selection) = match &prompt.kind {
            PromptKind::Text { initial } => (initial.clone(), None),
            PromptKind::Select { candidates } => {
                (String::new(), Some(Selection::new(candidates.clone())))
            }
        };
        let mut textarea = TextArea::new(vec![initial]);
        textarea.move_cursor(CursorMove::End);
        textarea.set_cursor_line_style(Style::default());
        textarea.set_block(Block::default());
        Self {
            title: prompt.title,
            textarea,
            selection,
            viewport_height: 0,
        }
    }

    pub fn key(&mut self, key: KeyEvent) {
        if let Some(selection) = &mut self.selection {
            let page = self.viewport_height.max(1);
            match key.code {
                KeyCode::Up | KeyCode::Tab => return selection.move_up(),
                KeyCode::Down | KeyCode::BackTab => return selection.move_down(),
                KeyCode::PageUp => return selection.page_up(page),
                KeyCode::PageDown => return selection.page_down(page),
                _ => {}
            }
        }
        self.textarea.input(key);
        self.refilter();
    }

    /// Inserts pasted text, joining its lines with spaces since the input holds a single line
    pub fn paste(&mut self, text: &str) {
        let lines: Vec<_> = text
            .split(['\r', '\n'])
            .filter(|line| !line.is_empty())
            .collect();
        self.textarea.insert_str(lines.join(" "));
        self.refilter();
    }

    /// The entered text, or the selected candidate; `None` when no candidate matches
    pub fn answer(&self) -> Option<Answer> {
        match &self.selection {
            None => Some(Answer::Text(self.textarea.lines()[0].clone())),
            Some(selection) => selection
                .filtered
                .get(selection.selected)
                .map(|filtered| Answer::Choice(filtered.candidate_index)),
        }
    }

    pub fn textarea(&self) -> &TextArea<'static> {
        &self.textarea
    }

    pub fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    /// Sets how many candidates are visible, which is the distance paging moves
    pub fn set_viewport_height(&mut self, height: usize) {
        self.viewport_height = height;
    }

    fn refilter(&mut self) {
        if let Some(selection) = &mut self.selection {
            selection.refilter(self.textarea.lines()[0].trim());
        }
    }
}

impl Selection {
    fn new(candidates: Arc<[Candidate]>) -> Self {
        let mut selection = Self {
            candidates,
            filtered: Vec::new(),
            selected: 0,
        };
        selection.refilter("");
        selection
    }

    fn refilter(&mut self, query: &str) {
        let candidates = &self.candidates;
        self.filtered = if query.is_empty() {
            (0..candidates.len())
                .map(|candidate_index| FilteredCandidate {
                    candidate_index,
                    score: 0,
                    match_positions: Vec::new(),
                })
                .collect()
        } else {
            let matcher = SkimMatcherV2::default();
            let mut filtered: Vec<FilteredCandidate> = candidates
                .iter()
                .enumerate()
                .filter_map(|(candidate_index, candidate)| {
                    let (score, match_positions) =
                        matcher.fuzzy_indices(&candidate.display, query)?;
                    Some(FilteredCandidate {
                        candidate_index,
                        score,
                        match_positions,
                    })
                })
                .collect();
            filtered.sort_by_key(|filtered| filtered.score);
            filtered
        };
        self.selected = self.filtered.len().saturating_sub(1);
    }

    pub fn filtered(&self) -> &[FilteredCandidate] {
        &self.filtered
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    fn move_up(&mut self) {
        if self.filtered.is_empty() {
            return;
        }
        if self.selected == 0 {
            self.selected = self.filtered.len() - 1;
        } else {
            self.selected -= 1;
        }
    }

    fn move_down(&mut self) {
        if self.filtered.is_empty() {
            return;
        }
        if self.selected >= self.filtered.len() - 1 {
            self.selected = 0;
        } else {
            self.selected += 1;
        }
    }

    fn page_up(&mut self, page: usize) {
        if self.filtered.is_empty() {
            return;
        }
        self.selected = self.selected.saturating_sub(page);
    }

    fn page_down(&mut self, page: usize) {
        if self.filtered.is_empty() {
            return;
        }
        self.selected = (self.selected + page).min(self.filtered.len() - 1);
    }
}
