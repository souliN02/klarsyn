// Release builds don't open a console window beside the app
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod client;
mod commands;
mod folders;
mod settings;

use klarsyn_protocol::PIPE;
use tokio::sync::OnceCell;

use crate::{client::Client, folders::Folders};

fn main() -> tauri::Result<()> {
    tauri::Builder::default()
        // In development the service runs in a console window, and Windows doesn't know that one
        .manage(Client::new(PIPE, !cfg!(dev)))
        .manage(OnceCell::<Folders>::new())
        .setup(|app| {
            tauri::async_runtime::spawn(commands::load_folders(app.handle().clone()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::status,
            commands::search,
            commands::rows,
            commands::open,
            commands::show_in_folder,
            commands::start_service,
            commands::load_settings,
            commands::save_settings,
        ])
        .run(tauri::generate_context!())
}
