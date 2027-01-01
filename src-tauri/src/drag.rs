//! Files that are dragged into the window or out of it.

use std::{
    path::PathBuf,
    sync::{Mutex, PoisonError},
};

use klarsyn_winfs::{Aim, Dragged, Outgoing};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, async_runtime::spawn_blocking};
use tokio::sync::oneshot;

use crate::{actions::Items, lists::Lists};

#[derive(Default)]
pub struct Drag {
    aim: Aim,
    dropped: Mutex<Vec<PathBuf>>,
}

impl Drag {
    /// The files that were dropped on the window last.
    pub fn dropped(&self) -> Vec<PathBuf> {
        let dropped = self.dropped.lock();
        dropped.unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn keep(&self, files: Vec<PathBuf>) {
        let dropped = self.dropped.lock();
        *dropped.unwrap_or_else(PoisonError::into_inner) = files;
    }
}

/// Files that are dragged over the window come to us from now on, and not to Tauri. That always answers
/// "copy" and doesn't say which keys are held.
pub fn receive(window: &WebviewWindow) -> tauri::Result<()> {
    let app = window.app_handle().clone();
    let tell = move |mut dragged| {
        if let Dragged::Dropped { paths, .. } = &mut dragged {
            app.state::<Drag>().keep(std::mem::take(paths));
        }
        // It can only fail when the window is closing
        let _ = app.emit("drag", dragged);
    };
    let handle = window.hwnd()?.0 as isize;
    Ok(window.state::<Drag>().aim.receive(handle, tell)?)
}

/// Drags files out of the window. Done when they were dropped somewhere, or when somebody stopped it.
#[tauri::command]
pub async fn start_drag(items: Items, app: AppHandle) -> Result<(), String> {
    let files = app.clone();
    let outgoing = spawn_blocking(move || Outgoing::new(files_of(items, &files)));
    let outgoing = outgoing.await.map_err(|error| error.to_string())?;
    let (tell, over) = oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = tell.send(outgoing.drag());
    })
    .map_err(|error| error.to_string())?;
    let done = over.await.map_err(|error| error.to_string())?;
    done.map_err(|error| error.to_string())
}

fn files_of(items: Items, app: &AppHandle) -> Vec<PathBuf> {
    match items {
        Items::Rows(rows) => {
            let chosen = app.state::<Lists>().chosen(&rows);
            chosen.into_iter().map(|file| file.path).collect()
        }
        Items::Paths(paths) => paths,
        Items::Dropped => app.state::<Drag>().dropped(),
    }
}

/// The folder that is under the pointer while files are over the window, or nothing. This is done when
/// it is known what a drop there does.
#[tauri::command]
pub async fn aim(folder: Option<PathBuf>, drag: State<'_, Drag>) -> Result<(), String> {
    let aim = drag.aim.clone();
    let found = spawn_blocking(move || aim.at(folder)).await;
    found.map_err(|error| error.to_string())
}
