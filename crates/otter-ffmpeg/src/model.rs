mod options;
mod preset;

pub use options::{ExtractOption, SubtitleGroup, VideoBatchOption};
pub use preset::Preset;

fn default_true() -> bool {
    true
}
