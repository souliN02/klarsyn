// Release builds don't open a console window beside the app
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod client;
mod commands;
mod folders;
mod icons;
mod list;
mod lists;
mod places;
mod search;
mod settings;
#[cfg(test)]
mod stand_in;
mod walk;

use klarsyn_protocol::PIPE;
use tauri::Manager;
use tokio::sync::OnceCell;

use crate::{folders::Folders, icons::Icons, lists::Lists, search::Finder};

fn main() -> tauri::Result<()> {
    tauri::Builder::default()
        // In development the service runs in a console window, and Windows doesn't know that one
        .manage(Finder::new(PIPE, !cfg!(dev)))
        .manage(OnceCell::<Folders>::new())
        .manage(Lists::default())
        .manage(Icons::default())
        .register_asynchronous_uri_scheme_protocol("icon", icons::serve)
        .setup(|app| {
            let app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                Folders::load(&app.state::<OnceCell<Folders>>()).await;
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::status,
            commands::open,
            lists::open_folder,
            lists::open_search,
            lists::check_list,
            lists::list_rows,
            lists::arrange_list,
            lists::ids_between,
            lists::row_starting_with,
            lists::close_list,
            places::name_folders,
            places::drives,
            places::go_to,
            commands::start_service,
            commands::load_settings,
            commands::save_settings,
        ])
        .run(tauri::generate_context!())
}
