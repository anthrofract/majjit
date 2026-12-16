use ratatui::{
    layout::{Position, Rect},
    text::Text,
};

const SCROLL_PADDING: usize = 5;

#[derive(Default)]
pub struct LogListState {
    selected: usize,
    offset: usize,
    area: Rect,
    node_starts: Vec<usize>,
    line_count: usize,
}

impl LogListState {
    pub fn reindex(&mut self, nodes: &[Text<'_>]) {
        self.node_starts.clear();
        self.node_starts.reserve(nodes.len());
        self.line_count = 0;
        for node in nodes {
            self.node_starts.push(self.line_count);
            self.line_count += node.height();
        }
        self.selected = self.selected.min(nodes.len().saturating_sub(1));
        self.offset = self.offset.min(self.max_offset());
    }

    pub fn set_area(&mut self, area: Rect) {
        let resized = self.area.height != area.height;
        self.area = area;
        if resized {
            self.reveal_selection();
        }
    }

    fn height(&self) -> usize {
        self.area.height as usize
    }

    fn max_offset(&self) -> usize {
        self.line_count.saturating_sub(self.height())
    }

    fn node_at(&self, line: usize) -> usize {
        self.node_starts.partition_point(|&start| start <= line) - 1
    }

    pub fn first_visible(&self) -> (usize, usize) {
        if self.line_count == 0 {
            return (0, 0);
        }
        let node = self.node_at(self.offset);
        (node, self.offset - self.node_starts[node])
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn select(&mut self, node: usize) {
        self.selected = node.min(self.node_starts.len().saturating_sub(1));
        self.reveal_selection();
    }

    fn reveal_selection(&mut self) {
        let height = self.height();
        if height == 0 || self.line_count == 0 {
            return;
        }
        let start = self.node_starts[self.selected];
        let end = self
            .node_starts
            .get(self.selected + 1)
            .copied()
            .unwrap_or(self.line_count);
        let padding = SCROLL_PADDING.min(height.saturating_sub(end - start) / 2);
        self.offset = self
            .offset
            .max((end + padding).saturating_sub(height))
            .min(start.saturating_sub(padding))
            .min(self.max_offset());
    }

    pub fn select_next(&mut self) {
        self.select(self.selected + 1);
    }

    pub fn select_previous(&mut self) {
        self.select(self.selected.saturating_sub(1));
    }

    pub fn select_at(&mut self, position: Position) -> bool {
        if !self.area.contains(position) {
            return false;
        }
        let line = self.offset + usize::from(position.y - self.area.y);
        if line >= self.line_count {
            return false;
        }
        self.select(self.node_at(line));
        true
    }

    pub fn scroll(&mut self, lines: isize) {
        let height = self.height();
        let offset = self
            .offset
            .saturating_add_signed(lines)
            .min(self.max_offset());
        if height == 0 || offset == self.offset {
            return;
        }
        self.offset = offset;
        // Move the selection only when it leaves the padded viewport
        let padding = SCROLL_PADDING.min((height - 1) / 2);
        if lines > 0 {
            self.selected = self.selected.max(self.node_at(offset + padding));
        } else {
            self.selected = self
                .selected
                .min(self.node_at(offset + height - 1 - padding));
        }
    }

    pub fn page_down(&mut self) {
        self.page(self.area.height as isize);
    }

    pub fn page_up(&mut self) {
        self.page(-(self.area.height as isize));
    }

    fn page(&mut self, lines: isize) {
        if self.line_count == 0 || lines == 0 {
            return;
        }
        let anchor = self.node_starts[self.selected].max(self.offset);
        self.selected = self.node_at(anchor.saturating_add_signed(lines).min(self.line_count - 1));
        self.scroll(lines);
    }
}
