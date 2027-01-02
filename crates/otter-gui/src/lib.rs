mod app;
mod components;
mod engine;
mod i18n;
mod model;
mod settings;
#[cfg(test)]
mod snapshots;
mod themes;
mod views;
mod window_rounding;

use otter_core::store::Store;

/// 启动 CPUI 桌面 GUI，使用本地数据目录。
pub fn run() -> Result<(), cpui::Error> {
    otter_core::logging::init();
    // cpui::Error 不能在外部构造，数据目录打不开时直接以非零码退出并说明原因。
    let data_dir = otter_core::store::default_data_dir();
    let store = match Store::open_dir(&data_dir) {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(
                error = %error,
                dir = %data_dir.display(),
                "无法打开数据目录；请检查该目录的写入权限，或用环境变量 OTTER_DATA_DIR 指定可写目录"
            );
            std::process::exit(1);
        }
    };
    let shell = app::Shell::new(engine::Engine::new(store));
    let options = settings::options(&shell.settings);
    cpui::run(options, shell)
}
