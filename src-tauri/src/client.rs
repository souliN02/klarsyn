//! The app's side of the pipe to the search service.

use klarsyn_protocol::{
    Answer, LONGEST_ANSWER, Message, PATIENCE, Question, Unreadable, read, write,
};
use klarsyn_winfs::connect_to_service;
use serde::Serialize;
use tokio::{
    io::split,
    net::windows::named_pipe::NamedPipeClient,
    sync::{Mutex, mpsc, oneshot},
    time::timeout,
};

/// Why the service gives no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    NotRunning,
    /// The service that runs belongs to another version of Klarsyn.
    OtherVersion,
}

type Reply = oneshot::Sender<Result<Answer, Problem>>;
type Asked = (Message<Question>, Reply);

pub struct Client {
    pipe: String,
    /// The other side must be the installed service, and not just any program.
    check: bool,
    connection: Mutex<Option<mpsc::UnboundedSender<Asked>>>,
}

impl Client {
    pub fn new(pipe: &str, check: bool) -> Self {
        Self {
            pipe: pipe.into(),
            check,
            connection: Mutex::default(),
        }
    }

    /// Asks the service, and connects to it first if that is needed.
    pub async fn ask(&self, id: u64, question: Question) -> Result<Answer, Problem> {
        let (reply, answer) = oneshot::channel();
        let question = (Message::new(id, question), reply);
        let sent = self.connection().await?.send(question);
        sent.map_err(|_| Problem::NotRunning)?;
        match timeout(PATIENCE, answer).await {
            // `Err` means that the service has hung up before it answered
            Ok(answer) => answer.unwrap_or(Err(Problem::NotRunning)),
            Err(_) => {
                *self.connection.lock().await = None;
                Err(Problem::NotRunning)
            }
        }
    }

    async fn connection(&self) -> Result<mpsc::UnboundedSender<Asked>, Problem> {
        let mut connection = self.connection.lock().await;
        if let Some(open) = connection.as_ref().filter(|open| !open.is_closed()) {
            return Ok(open.clone());
        }
        let pipe = connect_to_service(&self.pipe, self.check);
        let pipe = pipe.map_err(|_| Problem::NotRunning)?;
        let (send, questions) = mpsc::unbounded_channel();
        tokio::spawn(talk(pipe, questions));
        Ok(connection.insert(send).clone())
    }
}

/// Goes on until one of the two sides has had enough, and closes the pipe then. That must happen at
/// once when the service is gone, also while nobody asks anything: as long as this side is open,
/// Windows says that the pipe exists, and a new service can't make its own.
async fn talk(pipe: NamedPipeClient, mut questions: mpsc::UnboundedReceiver<Asked>) {
    let (mut from, mut to) = split(pipe);
    let (wait, mut waiting) = mpsc::unbounded_channel::<(u64, Reply)>();
    let ask = async {
        while let Some((question, reply)) = questions.recv().await {
            wait.send((question.id, reply)).ok()?;
            write(&mut to, &question).await.ok()?;
        }
        None::<()>
    };
    let listen = async {
        loop {
            let bytes = read(&mut from, LONGEST_ANSWER).await.ok()?;
            let (id, reply) = waiting.recv().await?;
            let answer = match Message::decode(&bytes) {
                Err(Unreadable::OtherVersion { .. }) => Err(Problem::OtherVersion),
                Ok(message) if message.id != id => return None::<()>,
                Ok(message) => match message.content {
                    Answer::OtherVersion => Err(Problem::OtherVersion),
                    answer => Ok(answer),
                },
                Err(Unreadable::Broken(_)) => return None,
            };
            let _ = reply.send(answer); // nobody waits when the window was closed
        }
    };
    tokio::select! {
        _ = ask => {}
        _ = listen => {}
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        time::{Duration, Instant},
    };

    use klarsyn_protocol::{LONGEST_QUESTION, PIPE, State, Status};
    use tokio::{
        io::AsyncWriteExt,
        net::windows::named_pipe::{NamedPipeServer, ServerOptions},
        task::JoinHandle,
    };

    use super::*;

    fn answer(names: usize) -> Answer {
        let state = State::UpToDate;
        Answer::Status(Status { names, state })
    }

    /// A service that gives these answers to one client, and then stops.
    fn service(pipe: &str, answers: Vec<Vec<u8>>) -> JoinHandle<()> {
        let mut options = ServerOptions::new();
        let server: NamedPipeServer = options.first_pipe_instance(true).create(pipe).unwrap();
        tokio::spawn(async move {
            let mut server = server;
            server.connect().await.unwrap();
            for answer in answers {
                read(&mut server, LONGEST_QUESTION).await.unwrap();
                server.write_all(&answer).await.unwrap();
                server.flush().await.unwrap();
            }
        })
    }

    fn bytes(text: &str) -> Vec<u8> {
        [&(text.len() as u32).to_le_bytes()[..], text.as_bytes()].concat()
    }

    fn message(id: u64, answer: Answer) -> Vec<u8> {
        bytes(&serde_json::to_string(&Message::new(id, answer)).unwrap())
    }

    #[tokio::test]
    async fn it_connects_again_after_the_service_was_started_again() {
        let pipe = format!(r"\\.\pipe\klarsyn-test-{}-client", std::process::id());
        let client = Client::new(&pipe, false);
        let ask = |id| client.ask(id, Question::Status);
        assert_eq!(ask(1).await, Err(Problem::NotRunning));

        let first = service(&pipe, vec![message(2, answer(5)), message(3, answer(6))]);
        assert_eq!(ask(2).await, Ok(answer(5)));
        assert_eq!(ask(3).await, Ok(answer(6)));
        first.await.unwrap();
        assert_eq!(ask(4).await, Err(Problem::NotRunning));

        // A new service can make the pipe right after the old one is gone, while nobody asks
        let second = service(&pipe, vec![message(5, answer(7))]);
        assert_eq!(ask(5).await, Ok(answer(7)));
        second.await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _third = service(&pipe, vec![message(6, answer(8))]);
        assert_eq!(ask(6).await, Ok(answer(8)));
    }

    /// The only test with the real service, which runs as Windows itself.
    #[tokio::test]
    #[ignore = "needs the installed service, see scripts/test-installer.ps1"]
    async fn the_installed_service_finds_a_new_file() {
        let client = Client::new(PIPE, true);
        // The first scan takes a while
        let start = Instant::now();
        loop {
            let answer = client.ask(0, Question::Status).await;
            if matches!(&answer, Ok(Answer::Status(status)) if status.state == State::UpToDate) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(300), "{answer:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let folder = std::env::temp_dir().join("klarsyn-sandbox");
        fs::create_dir_all(&folder).unwrap();
        let name = format!("new file {}.txt", std::process::id());
        let mut id = 0;
        for exists in [true, false] {
            if exists {
                fs::write(folder.join(&name), "").unwrap();
            } else {
                fs::remove_file(folder.join(&name)).unwrap();
            }
            let start = Instant::now();
            loop {
                id += 1;
                let (query, limit) = (format!("\"{name}\""), 9);
                let answer = client.ask(id, Question::Search { query, limit }).await;
                let Ok(Answer::Results(results)) = answer else {
                    panic!("{answer:?}");
                };
                if (results.total == 1) == exists {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(5), "{results:?}");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            println!("Noticed after {:.0?}", start.elapsed());
        }
    }

    #[tokio::test]
    async fn strange_answers_are_never_taken_for_real_ones() {
        let other = r#"{"v":2,"id":1,"type":"something new"}"#;
        for (number, (reply, expected)) in [
            (bytes(other), Problem::OtherVersion),
            (message(1, Answer::OtherVersion), Problem::OtherVersion),
            (message(9, answer(5)), Problem::NotRunning),
            (bytes("hello"), Problem::NotRunning),
        ]
        .into_iter()
        .enumerate()
        {
            let pipe = format!(r"\\.\pipe\klarsyn-test-{}-odd-{number}", std::process::id());
            let _service = service(&pipe, vec![reply]);
            let client = Client::new(&pipe, false);
            assert_eq!(client.ask(1, Question::Status).await, Err(expected));
        }
    }
}
