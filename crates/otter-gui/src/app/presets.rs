use otter_ffmpeg::Preset;

use super::Shell;

impl Shell {
    /// 预设页：新建一条自定义预设。
    pub fn create_preset(&mut self) {
        let id = format!("custom-{}", self.engine.presets.len() + 1);
        let mut preset = Preset::new(id, "自定义预设");
        preset.description = "自定义转码配置".into();
        self.append_preset(preset);
    }

    /// 预设页：复制当前选中的预设。
    pub fn duplicate_selected_preset(&mut self) {
        let Some(mut copy) = self.engine.presets.get(self.selected_preset).cloned() else {
            return;
        };
        copy.id = format!("{}-copy-{}", copy.id, self.engine.presets.len());
        copy.name = format!("{} 副本", copy.name);
        copy.builtin = false;
        self.append_preset(copy);
    }

    fn append_preset(&mut self, preset: Preset) {
        self.selected_preset = self.engine.presets.len();
        self.engine.presets.push(preset);
        let _ = self.engine.save_presets();
    }

    /// 预设页：把选中的内置预设恢复为默认值。
    pub fn reset_selected_preset(&mut self) {
        let Some(preset) = self.engine.presets.get(self.selected_preset) else {
            return;
        };
        let Some(original) = otter_core::presets::builtin_presets()
            .into_iter()
            .find(|p| p.id == preset.id)
        else {
            return;
        };
        self.engine.presets[self.selected_preset] = original;
        let _ = self.engine.save_presets();
    }
}
