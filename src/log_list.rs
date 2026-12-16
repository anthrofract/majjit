use crate::log_render::LogRenderer;
use indexmap::IndexMap;
use majjit_core::{NodeId, VisibleNode};
use ratatui::{
    layout::{Position, Rect},
    text::Text,
};

const SCROLL_PADDING: usize = 5;

/// Rendered visible nodes in display order, with their line positions and the viewport over them
#[derive(Default)]
pub struct LogListState {
    nodes: IndexMap<NodeId, Text<'static>>,
    offset: usize,
    area: Rect,
    node_starts: Vec<usize>,
    line_count: usize,
}

impl LogListState {
    pub fn reindex<'a>(
        &mut self,
        nodes: impl IntoIterator<Item = VisibleNode<'a>>,
    ) -> Result<(), ansi_to_tui::Error> {
        self.nodes.clear();
        self.node_starts.clear();
        self.line_count = 0;
        let mut renderer = LogRenderer::default();
        for node in nodes {
            let text = renderer.render(&node)?;
            self.node_starts.push(self.line_count);
            self.line_count += text.height();
            self.nodes.insert(node.id, text);
        }
        self.offset = self.offset.min(self.max_offset());
        Ok(())
    }

    pub fn nodes(&self) -> &IndexMap<NodeId, Text<'static>> {
        &self.nodes
    }

    pub fn set_area(&mut self, area: Rect, selected: Option<&NodeId>) {
        let resized = self.area.height != area.height;
        self.area = area;
        if resized {
            self.reveal_selection(selected);
        }
    }

    fn height(&self) -> usize {
        self.area.height as usize
    }

    fn max_offset(&self) -> usize {
        self.line_count.saturating_sub(self.height())
    }

    fn index_of(&self, id: Option<&NodeId>) -> Option<usize> {
        self.nodes.get_index_of(id?)
    }

    fn id_at(&self, index: usize) -> Option<&NodeId> {
        self.nodes.get_index(index).map(|(id, _)| id)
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

    pub fn reveal_selection(&mut self, selected: Option<&NodeId>) {
        let height = self.height();
        let Some(selected) = self.index_of(selected) else {
            return;
        };
        if height == 0 || self.line_count == 0 {
            return;
        }
        let start = self.node_starts[selected];
        let end = self
            .node_starts
            .get(selected + 1)
            .copied()
            .unwrap_or(self.line_count);
        let padding = SCROLL_PADDING.min(height.saturating_sub(end - start) / 2);
        self.offset = self
            .offset
            .max((end + padding).saturating_sub(height))
            .min(start.saturating_sub(padding))
            .min(self.max_offset());
    }

    pub fn node_at_position(&self, position: Position) -> Option<&NodeId> {
        if !self.area.contains(position) {
            return None;
        }
        let line = self.offset + usize::from(position.y - self.area.y);
        if line < self.line_count {
            self.id_at(self.node_at(line))
        } else {
            None
        }
    }

    /// Returns the node `delta` rows away from `selected`, clamped to the list
    pub fn step(&self, selected: Option<&NodeId>, delta: isize) -> Option<&NodeId> {
        let selected = self.index_of(selected)?;
        self.id_at(
            selected
                .saturating_add_signed(delta)
                .min(self.nodes.len() - 1),
        )
    }

    /// Returns `selected`, moved only when it leaves the padded viewport
    pub fn scroll(&mut self, lines: isize, selected: Option<&NodeId>) -> Option<&NodeId> {
        let selected = self.index_of(selected)?;
        let selected = self.scroll_index(lines, selected);
        self.id_at(selected)
    }

    fn scroll_index(&mut self, lines: isize, selected: usize) -> usize {
        let height = self.height();
        let offset = self
            .offset
            .saturating_add_signed(lines)
            .min(self.max_offset());
        if height == 0 || offset == self.offset {
            return selected;
        }
        self.offset = offset;
        let padding = SCROLL_PADDING.min((height - 1) / 2);
        if lines > 0 {
            selected.max(self.node_at(offset + padding))
        } else {
            selected.min(self.node_at(offset + height - 1 - padding))
        }
    }

    pub fn page_down(&mut self, selected: Option<&NodeId>) -> Option<&NodeId> {
        self.page(self.area.height as isize, selected)
    }

    pub fn page_up(&mut self, selected: Option<&NodeId>) -> Option<&NodeId> {
        self.page(-(self.area.height as isize), selected)
    }

    fn page(&mut self, lines: isize, selected: Option<&NodeId>) -> Option<&NodeId> {
        let mut selected = self.index_of(selected)?;
        if self.line_count != 0 && lines != 0 {
            let anchor = self.node_starts[selected].max(self.offset);
            selected = self.node_at(anchor.saturating_add_signed(lines).min(self.line_count - 1));
            selected = self.scroll_index(lines, selected);
        }
        self.id_at(selected)
    }
}
