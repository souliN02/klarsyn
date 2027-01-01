// Release builds don't open a console window beside the app
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod client;
mod commands;
mod drag;
mod folders;
mod icons;
mod jobs;
mod list;
mod lists;
mod overlay;
mod places;
mod plan;
mod search;
mod settings;
#[cfg(test)]
mod stand_in;
#[cfg(test)]
#[path = "../../crates/winfs/src/testing.rs"]
mod testing;
mod walk;
mod work;

use klarsyn_protocol::PIPE;
use tauri::{Manager, WindowEvent};
use tokio::sync::OnceCell;

use crate::{drag::Drag, folders::Folders, icons::Icons, jobs::Jobs, lists::Lists, search::Finder};

fn main() -> tauri::Result<()> {
    let lists = Lists::default();
    let jobs = Jobs::new(lists.overlay.clone());
    tauri::Builder::default()
        // In development the service runs in a console window, and Windows doesn't know that one
        .manage(Finder::new(PIPE, !cfg!(dev)))
        .manage(OnceCell::<Folders>::new())
        .manage(lists)
        .manage(jobs)
        .manage(Icons::default())
        .manage(Drag::default())
        .register_asynchronous_uri_scheme_protocol("icon", icons::serve)
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.state::<Jobs>().close_window(window.app_handle())
            {
                api.prevent_close();
            }
        })
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                klarsyn_winfs::set_owner(window.hwnd()?.0 as isize);
                // Without it nothing can be dropped here, and everything else still works
                let _ = drag::receive(&window);
            }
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
            lists::find_rows,
            lists::chosen_rows,
            lists::close_list,
            places::name_folders,
            places::drives,
            places::go_to,
            jobs::start_action,
            jobs::jobs,
            jobs::answer_job,
            jobs::stop_job,
            jobs::put_on_clipboard,
            jobs::copy_paths,
            jobs::can_paste,
            drag::start_drag,
            drag::aim,
            commands::open_with,
            commands::show_properties,
            commands::open_terminal,
            commands::open_code,
            commands::has_code,
            commands::start_service,
            commands::load_settings,
            commands::save_settings,
        ])
        .run(tauri::generate_context!())
}
