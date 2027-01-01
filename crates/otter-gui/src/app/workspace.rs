//! 工作区交互状态。引擎管理目录缓存，界面按路径保留勾选、光标和连选起点。

use super::Shell;
use crate::engine::Engine;
use crate::i18n::tr;
use crate::model::FileEntry;
use crate::tf;
use cpui::Ui;
use std::collections::HashSet;
use std::path::PathBuf;

pub(crate) struct WorkspaceState {
    pub files: Vec<FileEntry>,
    pub cursor: Option<usize>,
    /// Shift 连选起点，独立于自动聚焦的预览行。
    pub anchor: Option<usize>,
    pub query: String,
    pub expanded: HashSet<PathBuf>,
    pub info_width: Option<f32>,
    pub show_info: bool,
    pub dir_input: String,
    pub delete_target: Option<PathBuf>,
}

impl WorkspaceState {
    pub(super) fn new(engine: &Engine) -> Self {
        let mut state = Self {
            files: Vec::new(),
            cursor: None,
            anchor: None,
            query: String::new(),
            expanded: HashSet::new(),
            info_width: None,
            show_info: true,
            dir_input: String::new(),
            delete_target: None,
        };
        state.reset_tree(engine);
        state
    }

    pub fn selected_sources(&self) -> impl Iterator<Item = &FileEntry> {
        self.files
            .iter()
            .filter(|file| file.selected && !file.product)
    }

    pub fn focused_file(&self) -> Option<&FileEntry> {
        self.cursor.and_then(|index| self.files.get(index))
    }

    pub fn focused_source(&self) -> Option<&FileEntry> {
        self.focused_file().filter(|file| !file.product)
    }

    /// 仅在重新加载根目录时回填路径，展开子目录不干扰正在输入的文字。
    pub fn reset_tree(&mut self, engine: &Engine) {
        self.dir_input = engine.workspace_dir.to_string_lossy().into_owned();
        self.expanded.clear();
        self.sync_files(engine);
    }

    /// 收起时保留缓存和勾选，首次展开才读取目录并重建索引。
    pub fn toggle_dir(&mut self, engine: &mut Engine, path: PathBuf) {
        if self.expanded.remove(&path) {
            return;
        }
        if engine.load_workspace_dir(&path) {
            self.sync_files(engine);
        }
        self.expanded.insert(path);
    }

    pub fn sync_files(&mut self, engine: &Engine) {
        let output_dir = engine.workspace_dir.join("result");
        let selected: HashSet<_> = self.selected_sources().map(|file| &file.path).collect();
        let files: Vec<_> = engine
            .files
            .iter()
            .map(|path| {
                let mut file = FileEntry::from_path(path, &output_dir);
                file.selected = !file.product && selected.contains(path);
                file
            })
            .collect();
        let remap = |index: usize| {
            let previous = self.files.get(index)?;
            files.iter().position(|file| file.path == previous.path)
        };
        self.cursor = self.cursor.and_then(remap);
        self.anchor = self.anchor.and_then(remap);
        self.files = files;
    }
}

impl Shell {
    pub(crate) fn apply_workspace_path(&mut self, ui: &mut Ui<'_>, path: PathBuf) {
        let lang = self.settings.lang;
        if !self.engine.set_workspace_dir(&path) {
            let shown = path.display();
            ui.toast(tf!(
                lang,
                "目录不存在：{shown}",
                "Folder not found: {shown}"
            ))
            .danger();
            return;
        }
        self.workspace.anchor = None;
        self.workspace.reset_tree(&self.engine);
        ui.toast(tr(lang, "已切换工作区目录", "Workspace folder switched"))
            .success();
    }
}
