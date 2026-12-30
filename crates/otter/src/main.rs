#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    if matches!(
        std::env::args().nth(1).as_deref(),
        Some("--version") | Some("-V")
    ) {
        println!("otter {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    otter_gui::run().map_err(|error| Box::new(error) as Box<dyn Error>)
}
