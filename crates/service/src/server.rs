//! The pipe that the app asks its questions through. Every program on the computer can open it, so
//! nothing that comes in is trusted.

use std::{
    io, mem,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use klarsyn_core::{Hits, Query};
use klarsyn_protocol::{
    Answer, LONGEST_QUERY, LONGEST_QUESTION, MOST_ROWS, Message, PATIENCE, Question, Results, Row,
    Unreadable, read, write,
};
use tokio::{
    io::{AsyncRead, ReadHalf},
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    sync::{Semaphore, mpsc},
    task::spawn_blocking,
    time::timeout,
};
use tracing::warn;

use crate::{
    drive::Drive,
    drives, files,
    people::{Profile, hidden_from, who_is_asking},
};

/// Only Windows itself can make this pipe. Whoever is signed in can use it, but can't make a copy
/// that pretends to be the service.
pub const RIGHTS: &str = "D:P(A;;FA;;;SY)(A;;0x12019b;;;IU)";
/// In development the service isn't Windows itself, so whoever started it can make the pipe too.
pub const RIGHTS_IN_DEVELOPMENT: &str = "D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;0x12019b;;;IU)";

const MOST_CONNECTIONS: usize = 8;
/// How many questions one app can have waiting.
const MOST_WAITING: usize = 8;

type Profiles = dyn Fn() -> windows::core::Result<Vec<Profile>> + Send + Sync;

pub struct Server {
    pub pipe: String,
    pub rights: &'static str,
    pub drives: Arc<[Drive]>,
    pub profiles: Box<Profiles>,
}

impl Server {
    /// Fails when the pipe is there already.
    pub fn open(&self) -> io::Result<NamedPipeServer> {
        self.make_pipe(true)
    }

    /// Answers everybody who connects. This only ends when Windows can't make another pipe.
    pub async fn run(self: Arc<Self>, mut waiting: NamedPipeServer) -> io::Result<()> {
        let places = Arc::new(Semaphore::new(MOST_CONNECTIONS));
        loop {
            let place = places.clone().acquire_owned().await;
            let place = place.map_err(io::Error::other)?;
            let connected = waiting.connect().await;
            // Made before the other one can close. Without any pipe, somebody else could take the name
            let pipe = mem::replace(&mut waiting, self.make_pipe(false)?);
            if connected.is_err() {
                continue; // they were gone again already
            }
            let server = self.clone();
            tokio::spawn(async move {
                match server.talk(pipe).await {
                    Err(error) if !has_left(&error) => warn!("Closed a connection: {error}"),
                    _ => {}
                }
                drop(place);
            });
        }
    }

    fn make_pipe(&self, first: bool) -> io::Result<NamedPipeServer> {
        let rights = files::rights(self.rights)?;
        let mut attributes = files::attributes(&rights);
        // Without a limit from Windows. It counts a pipe until both sides have closed it, so a program
        // that never does would stop this service from making new ones
        // SAFETY: `attributes` is what the call expects, and lives until it is over.
        unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(&self.pipe, (&raw mut attributes).cast())
        }
    }

    async fn talk(self: Arc<Self>, mut pipe: NamedPipeServer) -> io::Result<()> {
        // Whoever connects and says nothing would keep a place from the others
        let first = timeout(PATIENCE, read(&mut pipe, LONGEST_QUESTION)).await??;
        let mut talk = Talk {
            sid: who_is_asking(&pipe)?,
            server: self,
            found: None,
            newest: Arc::default(),
        };
        let newest = talk.newest.clone();
        let (from, mut to) = tokio::io::split(pipe);
        let (send, mut questions) = mpsc::channel(MOST_WAITING);
        let answer = async {
            while let Some(question) = questions.recv().await {
                let work = spawn_blocking(move || {
                    let answer = talk.answer(question);
                    (talk, answer)
                });
                let (back, answer) = work.await.map_err(io::Error::other)?;
                talk = back;
                write(&mut to, &answer?).await?;
            }
            Ok(())
        };
        // At the same time, because a new search must be seen while the last one is still going on
        tokio::try_join!(listen(from, first, &newest, send), answer).map(|_| ())
    }
}

type Asked = Message<Option<Question>>;

/// Passes on every question, and remembers which search is the newest.
async fn listen(
    mut from: ReadHalf<impl AsyncRead>,
    first: Vec<u8>,
    newest: &AtomicU64,
    send: mpsc::Sender<Asked>,
) -> io::Result<()> {
    let mut bytes = first;
    loop {
        let question = match Message::decode(&bytes) {
            Ok(Message { id, content, .. }) => {
                if let Question::Search { .. } = content {
                    newest.fetch_max(id, Relaxed);
                }
                Message::new(id, Some(content))
            }
            Err(Unreadable::OtherVersion { id }) => Message::new(id, None),
            Err(broken) => return Err(io::Error::new(io::ErrorKind::InvalidData, broken)),
        };
        if send.send(question).await.is_err() {
            return Ok(());
        }
        bytes = read(&mut from, LONGEST_QUESTION).await?;
    }
}

/// The conversation with one app.
struct Talk {
    server: Arc<Server>,
    /// The user who is asking.
    sid: String,
    /// The number of the last search and what it found, for whoever scrolls through it.
    found: Option<(u64, Hits)>,
    /// The highest number of a search that came in. The app counts up, but two questions that are
    /// asked at the same time can come in the wrong order.
    newest: Arc<AtomicU64>,
}

impl Talk {
    fn answer(&mut self, question: Asked) -> io::Result<Message<Answer>> {
        let Message { id, content, .. } = question;
        let drives = &self.server.drives;
        let answer = match content {
            None => Answer::OtherVersion,
            Some(Question::Status) => Answer::Status(drives::status(drives)),
            Some(Question::Search { query, limit }) => self.search(id, &query, limit)?,
            Some(Question::Rows {
                search,
                start,
                count,
            }) => {
                let wanted = start..start.saturating_add(count.min(MOST_ROWS));
                let found = self.found.as_mut().filter(|(id, _)| *id == search);
                match found.and_then(|(_, hits)| drives::rows(drives, hits, wanted)) {
                    Some(rows) => Answer::Rows { rows: shown(rows) },
                    None => Answer::Expired,
                }
            }
        };
        Ok(Message::new(id, answer))
    }

    fn search(&mut self, id: u64, typed: &str, limit: usize) -> io::Result<Answer> {
        if typed.chars().count() > LONGEST_QUERY {
            let reason = "a search is too long";
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        }
        self.found = None;
        let is_old = || self.newest.load(Relaxed) != id;
        if is_old() {
            return Ok(Answer::Dropped);
        }
        let mut query = Query::parse(typed);
        // Asked every time, because somebody can sign in for the first time while this goes on
        let profiles = (self.server.profiles)()?;
        for folder in hidden_from(&self.sid, &profiles) {
            query.hide(&folder);
        }
        let drives = &self.server.drives;
        // From before the search, so it never says more than was true for all of it
        let state = drives::status(drives).state;
        let found = drives::search(drives, &query, limit.min(MOST_ROWS), is_old);
        let Some((hits, rows)) = found else {
            return Ok(Answer::Dropped);
        };
        let results = Results {
            total: hits.total(),
            in_system_folders: hits.in_system_folders(),
            state,
            rows: shown(rows),
        };
        self.found = Some((id, hits));
        Ok(Answer::Results(results))
    }
}

fn shown(rows: drives::Rows) -> Vec<Option<Row>> {
    let rows = rows.into_iter().map(|row| {
        row.map(|row| Row {
            path: row.path,
            is_folder: row.is_folder,
            size: row.details.size,
            modified: row.details.modified,
        })
    });
    rows.collect()
}

/// The app was closed, which is nothing to write in the log.
fn has_left(error: &io::Error) -> bool {
    use io::ErrorKind::{BrokenPipe, UnexpectedEof};
    matches!(error.kind(), BrokenPipe | UnexpectedEof)
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::AtomicUsize,
        thread,
        time::{Duration, Instant},
    };

    use klarsyn_core::{Details, Index, ROOT};
    use klarsyn_protocol::{LONGEST_ANSWER, State, Status, VERSION};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::windows::named_pipe::{ClientOptions, NamedPipeClient},
    };

    use super::*;

    const FOLDER: u32 = 0x10;

    /// Two people with a file each, one file for everybody, and 600 with the same kind of name.
    fn index() -> Index {
        let mut index = Index::new("C:");
        let id = |number: u64| 1 << 48 | number;
        let mut add = |number, parent, name: &str, attributes| {
            let details = Details {
                size: number,
                modified: number as u32,
                attributes,
                old: false,
            };
            index.add(id(number), parent, name, details).unwrap();
        };
        add(100, ROOT, "Users", FOLDER);
        add(101, id(100), "me", FOLDER);
        add(102, id(100), "anna", FOLDER);
        add(103, id(101), "my secret.txt", 0);
        add(104, id(102), "her secret.txt", 0);
        add(105, ROOT, "$Recycle.Bin", FOLDER);
        add(106, id(105), "S-1-5-21-1-1002", FOLDER);
        add(107, id(106), "deleted secret.txt", 0);
        (1000..1600).for_each(|number| add(number, ROOT, &format!("row {number}"), 0));
        index
    }

    fn own_sid() -> String {
        let own = std::env::var("USERPROFILE").unwrap();
        let mut profiles = crate::people::profiles().unwrap().into_iter();
        let mine = profiles.find(|profile| profile.folder.eq_ignore_ascii_case(&own));
        mine.unwrap().sid
    }

    /// Whoever runs the test has the folder `me` on that drive, and somebody else has `anna`.
    fn server(name: &str) -> Server {
        let sid = own_sid();
        let profiles = move || {
            let profile = |sid: &str, folder: &str| Profile {
                sid: sid.into(),
                folder: folder.into(),
            };
            Ok(vec![
                profile(&sid, r"C:\Users\me"),
                profile("S-1-5-21-1-1002", r"C:\Users\anna"),
            ])
        };
        Server {
            pipe: format!(r"\\.\pipe\klarsyn-test-{}-{name}", std::process::id()),
            rights: RIGHTS_IN_DEVELOPMENT,
            drives: Arc::new([Drive::with(index(), "C:")]),
            profiles: Box::new(profiles),
        }
    }

    fn start(server: Server) -> Arc<Server> {
        let server = Arc::new(server);
        let first = server.open().unwrap();
        tokio::spawn(server.clone().run(first));
        server
    }

    struct App(NamedPipeClient);

    impl App {
        /// Between two connections there can be a moment without a free pipe.
        async fn connect(server: &Server) -> Self {
            for _ in 0..100 {
                if let Ok(pipe) = ClientOptions::new().open(&server.pipe) {
                    return Self(pipe);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("no free pipe");
        }

        async fn send(&mut self, id: u64, question: Question) {
            write(&mut self.0, &Message::new(id, question))
                .await
                .unwrap();
        }

        async fn answer(&mut self) -> io::Result<Message<Answer>> {
            let bytes = read(&mut self.0, LONGEST_ANSWER).await?;
            Ok(Message::decode(&bytes).unwrap())
        }

        async fn ask(&mut self, id: u64, question: Question) -> Answer {
            self.send(id, question).await;
            let answer = self.answer().await.unwrap();
            assert_eq!((answer.id, answer.v), (id, VERSION));
            answer.content
        }

        async fn find(&mut self, id: u64, query: &str) -> Results {
            let query = query.to_owned();
            match self.ask(id, Question::Search { query, limit: 200 }).await {
                Answer::Results(results) => results,
                other => panic!("{other:?}"),
            }
        }

        /// The service has hung up.
        async fn is_closed(&mut self) -> bool {
            matches!(self.0.read(&mut [0; 1]).await, Ok(0) | Err(_))
        }
    }

    fn paths(rows: &[Option<Row>]) -> Vec<&str> {
        rows.iter().flatten().map(|row| &*row.path).collect()
    }

    #[tokio::test]
    async fn nobody_else_can_make_the_same_pipe() {
        let mut server = server("copy");
        server.rights = RIGHTS;
        let _pipe = server.open().unwrap();
        for first in [true, false] {
            let copy = ServerOptions::new()
                .first_pipe_instance(first)
                .create(&server.pipe);
            let refused = copy.unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        }
        // But everybody who is signed in can connect to the real one
        ClientOptions::new().open(&server.pipe).unwrap();
    }

    #[tokio::test]
    async fn other_peoples_files_do_not_come_back() {
        let server = start(server("people"));
        let mut app = App::connect(&server).await;
        let found = app.find(1, "secret").await;
        assert_eq!(paths(&found.rows), [r"C:\Users\me\my secret.txt"]);
        assert_eq!((found.total, found.in_system_folders), (1, 0));
        for query in [r"in:C:\Users\anna", r"users\anna\her", "in:S-1-5-21-1-1002"] {
            assert_eq!(app.find(2, query).await.total, 0, "{query}");
        }
    }

    #[tokio::test]
    async fn the_rest_of_the_list_comes_page_by_page() {
        let server = start(server("pages"));
        let mut app = App::connect(&server).await;
        let rows = |start, count| Question::Rows {
            search: 2,
            start,
            count,
        };
        assert_eq!(app.ask(1, rows(0, 9)).await, Answer::Expired);

        let first = app.find(2, "row").await;
        assert_eq!((first.total, first.rows.len()), (600, 200));
        assert_eq!(first.state, State::UpToDate);
        let row = Row {
            path: r"C:\row 1599".into(),
            is_folder: false,
            size: 1599,
            modified: 1599,
        };
        assert_eq!(first.rows[0], Some(row));
        let mut all = first.rows;
        while all.len() < 600 {
            let Answer::Rows { rows } = app.ask(3, rows(all.len(), 150)).await else {
                panic!("no rows");
            };
            all.extend(rows);
        }
        let newest_first: Vec<_> = (1000..1600).rev().map(|n| format!(r"C:\row {n}")).collect();
        assert_eq!(paths(&all), newest_first);
        let Answer::Rows { rows: most } = app.ask(4, rows(0, usize::MAX)).await else {
            panic!("no rows");
        };
        assert_eq!(most.len(), MOST_ROWS);

        // A scan in the meantime gives everything other numbers
        *server.drives[0].index_mut() = index();
        assert_eq!(app.ask(5, rows(200, 9)).await, Answer::Expired);
        assert_eq!(app.find(6, "row").await.total, 600);
        // Nobody gets rows of another search than the one they are looking at
        assert_eq!(app.ask(7, rows(200, 9)).await, Answer::Expired);
        // An older search that comes too late doesn't take the place of a newer one
        let (query, limit) = ("r".into(), 9);
        let late = app.ask(5, Question::Search { query, limit }).await;
        assert_eq!(late, Answer::Dropped);
    }

    #[tokio::test]
    async fn every_answer_says_how_complete_the_index_is() {
        let server = start(server("state"));
        let mut app = App::connect(&server).await;
        server.drives[0].is_now(State::Building(40));
        let status = Status {
            names: 608,
            state: State::Building(40),
        };
        assert_eq!(app.ask(1, Question::Status).await, Answer::Status(status));
        assert_eq!(app.find(2, "row").await.state, State::Building(40));
    }

    #[tokio::test]
    async fn a_newer_search_stops_the_older_ones() {
        let mut server = server("newer");
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        // A search takes so long that others come before it is done
        server.profiles = Box::new(move || {
            count.fetch_add(1, Relaxed);
            thread::sleep(Duration::from_millis(300));
            Ok(Vec::new())
        });
        let server = start(server);
        let mut app = App::connect(&server).await;
        for (id, query) in [(1, "r"), (2, "ro"), (3, "row")] {
            let query = query.into();
            app.send(id, Question::Search { query, limit: 9 }).await;
            while calls.load(Relaxed) == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        for id in [1, 2] {
            let answer = app.answer().await.unwrap();
            assert_eq!((answer.id, answer.content), (id, Answer::Dropped));
        }
        let answer = app.answer().await.unwrap();
        assert!(matches!(answer.content, Answer::Results(found) if found.total == 600));
        assert_eq!(calls.load(Relaxed), 2, "the second one never even began");
    }

    #[tokio::test]
    async fn bad_messages_close_the_connection_and_nothing_else() {
        let server = start(server("bad"));
        let mut good = App::connect(&server).await;
        good.find(1, "row").await;

        let too_long = (LONGEST_QUESTION as u32 + 1).to_le_bytes().to_vec();
        let no_sense = [&5_u32.to_le_bytes()[..], b"hello"].concat();
        let delete = br#"{"v":1,"id":1,"type":"delete","path":"C:\\a"}"#;
        let unknown = [&(delete.len() as u32).to_le_bytes()[..], delete].concat();
        for bytes in [too_long, no_sense, unknown] {
            let mut bad = App::connect(&server).await;
            bad.0.write_all(&bytes).await.unwrap();
            assert!(bad.is_closed().await);
        }
        let mut app = App::connect(&server).await;
        assert_eq!(app.find(1, &"å".repeat(LONGEST_QUERY)).await.total, 0);
        let query = "a".repeat(LONGEST_QUERY + 1);
        app.send(2, Question::Search { query, limit: 9 }).await;
        assert!(app.is_closed().await);

        assert_eq!(good.find(2, "row").await.total, 600);
    }

    #[tokio::test]
    async fn an_app_from_another_version_is_told_so() {
        let server = start(server("version"));
        let mut app = App::connect(&server).await;
        let newer = br#"{"v":2,"id":7,"type":"something new"}"#;
        let bytes = [&(newer.len() as u32).to_le_bytes()[..], newer].concat();
        app.0.write_all(&bytes).await.unwrap();
        let answer = app.answer().await.unwrap();
        assert_eq!(answer, Message::new(7, Answer::OtherVersion));
    }

    #[tokio::test]
    async fn eight_can_talk_and_the_silent_ones_lose_their_place() {
        let server = start(server("places"));
        let mut talking = Vec::new();
        for _ in 0..MOST_CONNECTIONS - 1 {
            let mut app = App::connect(&server).await;
            app.ask(1, Question::Status).await;
            talking.push(app);
        }
        let start = Instant::now();
        let mut silent = App::connect(&server).await;
        // The ninth has to wait until somebody leaves
        let mut ninth = App::connect(&server).await;
        ninth.send(1, Question::Status).await;
        let early = timeout(PATIENCE / 2, ninth.answer()).await;
        assert!(early.is_err(), "{early:?}");
        assert!(silent.is_closed().await);
        assert!(start.elapsed() > PATIENCE / 2);
        ninth.answer().await.unwrap();
        // Whoever has said something can be quiet for as long as they like
        talking[0].ask(2, Question::Status).await;
    }
}
