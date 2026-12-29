//! A small search service for tests. It knows the names that a test gives it, and it keeps the last
//! list of every connection, as the real one does.

use std::sync::{Arc, Mutex};

use klarsyn_protocol::{
    Answer, LONGEST_QUESTION, MOST_ROWS, Message, Question, Results, Row, State, Status, read,
    write,
};
use tauri::async_runtime::{JoinHandle, block_on, spawn};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

#[derive(Clone)]
struct Known {
    rows: Arc<Mutex<Vec<Row>>>,
    state: Arc<Mutex<State>>,
    talks: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

pub struct StandIn {
    pub pipe: String,
    known: Known,
    waiter: JoinHandle<()>,
}

/// A file of this size. With a `\` at the end it is a folder.
pub fn row(path: &str, size: u64) -> Row {
    Row {
        path: path.trim_end_matches('\\').to_owned(),
        is_folder: path.ends_with('\\'),
        size,
        modified: 1,
    }
}

impl StandIn {
    pub fn start(name: &str, rows: Vec<Row>) -> Self {
        let pipe = format!(r"\\.\pipe\klarsyn-test-{}-{name}", std::process::id());
        let known = Known {
            rows: Arc::new(Mutex::new(rows)),
            state: Arc::new(Mutex::new(State::UpToDate)),
            talks: Arc::default(),
        };
        let first = block_on(async { ServerOptions::new().create(&pipe).unwrap() });
        let waiter = spawn(wait(pipe.clone(), first, known.clone()));
        Self {
            pipe,
            known,
            waiter,
        }
    }

    pub fn change(&self, change: impl FnOnce(&mut Vec<Row>)) {
        change(&mut self.known.rows.lock().unwrap());
    }

    pub fn set_state(&self, state: State) {
        *self.known.state.lock().unwrap() = state;
    }
}

/// The service stops.
impl Drop for StandIn {
    fn drop(&mut self) {
        self.waiter.abort();
        for talk in self.known.talks.lock().unwrap().drain(..) {
            talk.abort();
        }
    }
}

async fn wait(pipe: String, mut waiting: NamedPipeServer, known: Known) {
    while waiting.connect().await.is_ok() {
        let next = ServerOptions::new().create(&pipe).unwrap();
        let connected = std::mem::replace(&mut waiting, next);
        let talk = spawn(talk(connected, known.clone()));
        known.talks.lock().unwrap().push(talk);
    }
}

async fn talk(mut pipe: NamedPipeServer, known: Known) {
    let mut found = (0, Vec::new());
    while let Ok(bytes) = read(&mut pipe, LONGEST_QUESTION).await {
        let Message { id, content, .. } = Message::<Question>::decode(&bytes).unwrap();
        let answer = answer(id, content, &mut found, &known);
        if write(&mut pipe, &Message::new(id, answer)).await.is_err() {
            return;
        }
    }
}

fn answer(id: u64, question: Question, found: &mut (u64, Vec<Row>), known: &Known) -> Answer {
    let state = known.state.lock().unwrap().clone();
    let rows = known.rows.lock().unwrap();
    let is_in_system = |row: &Row| row.path.starts_with(r"C:\Windows");
    match question {
        Question::Status => Answer::Status(Status {
            names: rows.len(),
            state,
        }),
        Question::Search { query, limit } => {
            let (folder, typed) = match query.strip_prefix("in:\"") {
                Some(rest) => rest.split_once('"').unwrap(),
                None => ("", &*query),
            };
            let fits = |row: &&Row| {
                let name = row.path.rsplit('\\').next().unwrap_or_default();
                !query.is_empty() && row.path.starts_with(folder) && name.contains(typed.trim())
            };
            let mut hits: Vec<Row> = rows.iter().filter(fits).cloned().collect();
            hits.sort_by_key(is_in_system);
            let first = hits.iter().take(limit.min(MOST_ROWS));
            let results = Results {
                total: hits.len(),
                in_system_folders: hits.iter().filter(|row| is_in_system(row)).count(),
                state,
                rows: first.cloned().map(Some).collect(),
            };
            *found = (id, hits);
            Answer::Results(results)
        }
        Question::Rows {
            search,
            start,
            count,
        } if search == found.0 => {
            let rows = found.1.iter().skip(start).take(count.min(MOST_ROWS));
            Answer::Rows {
                rows: rows.cloned().map(Some).collect(),
            }
        }
        Question::Rows { .. } => Answer::Expired,
    }
}
