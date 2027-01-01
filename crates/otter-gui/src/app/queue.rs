//! 队列的筛选与选择状态。选中项始终使用任务列表中的原始索引。

use super::Shell;
use crate::model::Page;

pub(crate) struct QueueState {
    pub selected: usize,
    pub filter: usize,
    pub query: String,
    pub width: f32,
    pub detail_tab: usize,
    pub subtask: Option<usize>,
}

impl Default for QueueState {
    fn default() -> Self {
        Self {
            selected: 0,
            filter: 0,
            query: String::new(),
            width: 286.0,
            detail_tab: 0,
            subtask: None,
        }
    }
}

impl QueueState {
    /// 筛选隐藏当前任务时显示第一个匹配项；清空结果时保留上一次任务位置。
    pub fn visible_selection(&mut self, visible: &[usize]) -> Option<usize> {
        if visible.contains(&self.selected) {
            return Some(self.selected);
        }
        self.reset_detail();
        self.selected = *visible.first()?;
        Some(self.selected)
    }

    /// 再次点击同一任务时从子任务返回，其他情况下保留当前详情标签。
    pub fn select_row(&mut self, index: usize) -> bool {
        if self.selected == index && self.subtask.is_none() {
            return false;
        }
        self.selected = index;
        self.reset_detail();
        true
    }

    pub fn reconcile(&mut self, task_count: usize) {
        self.subtask = None;
        self.selected = self.selected.min(task_count.saturating_sub(1));
    }

    fn reset_detail(&mut self) {
        self.detail_tab = 0;
        self.subtask = None;
    }
}

impl Shell {
    /// 从侧栏或任务表单定位到任务时，解除可能隐藏它的筛选条件。
    pub(crate) fn select_task(&mut self, id: &str) {
        if let Some(index) = self.engine.tasks.iter().position(|task| task.id == id) {
            self.queue.selected = index;
        }
        self.queue.filter = 0;
        self.queue.query.clear();
        self.queue.reset_detail();
        self.page = Page::Queue;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtering_preserves_visible_selection_and_resets_hidden_details() {
        let mut state = QueueState {
            selected: 4,
            detail_tab: 2,
            subtask: Some(3),
            ..QueueState::default()
        };
        assert_eq!(state.visible_selection(&[2, 4]), Some(4));
        assert_eq!(state.subtask, Some(3));
        assert_eq!(state.visible_selection(&[2, 5]), Some(2));
        assert_eq!((state.detail_tab, state.subtask), (0, None));
        assert_eq!(state.visible_selection(&[]), None);
        assert_eq!(state.visible_selection(&[0, 2]), Some(2));
        state.reconcile(0);
        assert_eq!(state.selected, 0);
    }

    #[test]
    fn clicking_the_current_row_only_resets_an_open_subtask() {
        let mut state = QueueState {
            detail_tab: 2,
            ..QueueState::default()
        };
        assert!(!state.select_row(0));
        assert_eq!(state.detail_tab, 2);
        state.subtask = Some(1);
        assert!(state.select_row(0));
        assert_eq!(state.subtask, None);
        assert_eq!(state.detail_tab, 0);
    }
}
