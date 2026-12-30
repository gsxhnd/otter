mod options;
mod preset;

pub use options::{ExtractOption, SubtitleGroup, VideoBatchOption};
pub use preset::{Preset, PresetList};

fn default_true() -> bool {
    true
}
