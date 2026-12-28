//! `icon://` gives the window the pictures that Windows has for files.

use std::{
    collections::HashMap,
    fs,
    os::windows::fs::MetadataExt,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use klarsyn_winfs::{icon_of_file, icon_of_type};
use tauri::{
    Manager, Runtime, UriSchemeContext, UriSchemeResponder, Url,
    async_runtime::spawn_blocking,
    http::{HeaderValue, Request, Response, StatusCode, header::CONTENT_TYPE},
};

/// A picture takes up to 10 KB, so this is about 10 MB.
const MOST: usize = 1000;
/// OFFLINE, RECALL_ON_OPEN and RECALL_ON_DATA_ACCESS. Windows would download such a file first.
const NOT_ON_THIS_COMPUTER: u32 = 0x1000 | 0x4_0000 | 0x40_0000;

/// Empty for a file that Windows has no picture for.
type Picture = Arc<[u8]>;

/// The pictures that were asked for so far, by the whole question.
#[derive(Default)]
pub struct Icons(Mutex<HashMap<String, Picture>>);

impl Icons {
    /// `?path=` asks for the picture of a file and `?type=` for that of an extension. The date of
    /// the file can be in the question too, because a newer version can have another picture.
    fn get(&self, question: &Url) -> Picture {
        let known = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(picture) = known().get(question.as_str()) {
            return picture.clone();
        }
        let asked: HashMap<_, _> = question.query_pairs().collect();
        let part = |name: &str| asked.get(name).map_or("", |part| part);
        let file = Path::new(part("path"));
        let picture = if is_here(file) {
            icon_of_file(file)
        } else {
            let extension = file.extension().map(|end| end.to_string_lossy());
            icon_of_type(&extension.unwrap_or(part("type").into()))
        };
        // The next time there may be one, so this isn't remembered
        let Ok(picture) = picture.map(Picture::from) else {
            return Picture::default();
        };
        let mut known = known();
        if known.len() >= MOST {
            known.clear();
        }
        known.insert(question.to_string(), picture.clone());
        picture
    }
}

fn is_here(file: &Path) -> bool {
    let data = fs::symlink_metadata(file);
    data.is_ok_and(|data| data.file_attributes() & NOT_ON_THIS_COMPUTER == 0)
}

pub fn serve<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = context.app_handle().clone();
    spawn_blocking(move || {
        let question = Url::parse(&request.uri().to_string());
        let picture = question.map(|question| app.state::<Icons>().get(&question));
        let picture = picture.unwrap_or_default();
        let mut response = Response::new(picture.to_vec());
        if picture.is_empty() {
            *response.status_mut() = StatusCode::NOT_FOUND;
        }
        let kind = HeaderValue::from_static("image/bmp");
        response.headers_mut().insert(CONTENT_TYPE, kind);
        responder.respond(response);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_types_have_pictures() {
        let icons = Icons::default();
        let get = |question: &str| {
            icons.get(&Url::parse(&format!("icon://localhost/?{question}")).unwrap())
        };
        let explorer = get("path=C%3A%5CWindows%5Cexplorer.exe&changed=1");
        let regedit = get("path=C%3A%5CWindows%5Cregedit.exe&changed=1");
        assert!(!explorer.is_empty() && explorer != regedit);
        let again = get("path=C%3A%5CWindows%5Cexplorer.exe&changed=1");
        assert!(Arc::ptr_eq(&explorer, &again));
        // A program that isn't there looks like any other program
        assert_eq!(get("path=C%3A%5Cnot%20there.exe"), get("type=exe"));
        assert!(!get("type=xyz").is_empty() && get("type=xyz") != get("type=exe"));
    }
}
