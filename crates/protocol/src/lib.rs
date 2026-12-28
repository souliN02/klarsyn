//! The messages between the app and the search service. Each is a length of four bytes, and then
//! JSON. The app asks, and gets one answer to every question, in the same order.
#![forbid(unsafe_code)]

use std::{io, time::Duration};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};

/// Goes up when a message changes. The app can be newer than the service that is still running.
pub const VERSION: u32 = 1;
pub const PIPE: &str = r"\\.\pipe\klarsyn-v1";
/// What Windows calls the service.
pub const SERVICE: &str = "KlarsynSearch";

pub const LONGEST_QUESTION: usize = 64 << 10;
/// In characters.
pub const LONGEST_QUERY: usize = 512;
pub const MOST_ROWS: usize = 500;
/// Enough for that many of the longest paths that Windows allows.
pub const LONGEST_ANSWER: usize = 64 << 20;
/// How long the other side may take for one message.
pub const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message<T> {
    pub v: u32,
    pub id: u64,
    #[serde(flatten)]
    pub content: T,
}

/// The service only reads and answers. Nothing in here may ever change a file or start a program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Question {
    Status,
    /// Finds names. This stops an older search that is still going on.
    Search {
        query: String,
        limit: usize,
    },
    /// More rows from the search with this number, if that was the last one.
    Rows {
        search: u64,
        start: usize,
        count: usize,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Answer {
    Status(Status),
    Results(Results),
    /// A file that is gone by now has no row.
    Rows {
        rows: Vec<Option<Row>>,
    },
    /// A newer search came before this one was done.
    Dropped,
    /// The list isn't there any more, so the search must be done again.
    Expired,
    /// The question came from another version of Klarsyn.
    OtherVersion,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Status {
    /// How many names are in the index.
    pub names: usize,
    pub state: State,
}

/// How complete the index is. Every answer says this, so nobody thinks a file is gone while it
/// just isn't in the index yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// How many percent of the drives is read.
    Building(u8),
    /// About how many changes are still to be read.
    CatchingUp(u64),
    UpToDate,
    /// The drive that can't be read, such as `D:`.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Results {
    /// Everything that was found, also when there are fewer rows.
    pub total: usize,
    /// How many of those come last, under their own heading, because they are in a system folder.
    pub in_system_folders: usize,
    pub state: State,
    pub rows: Vec<Option<Row>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub path: String,
    pub is_folder: bool,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum Unreadable {
    #[error("the message is from another version")]
    OtherVersion { id: u64 },
    /// Says no more than this, because a log may not hold what somebody searched for.
    #[error("the message makes no sense")]
    Broken(#[from] serde_json::Error),
}

impl<T> Message<T> {
    pub fn new(id: u64, content: T) -> Self {
        let v = VERSION;
        Self { v, id, content }
    }
}

impl<T: DeserializeOwned> Message<T> {
    pub fn decode(bytes: &[u8]) -> Result<Self, Unreadable> {
        /// The part that stays the same in every version.
        #[derive(Deserialize)]
        struct Header {
            v: u32,
            id: u64,
        }
        let Header { v, id } = serde_json::from_slice(bytes)?;
        if v != VERSION {
            return Err(Unreadable::OtherVersion { id });
        }
        Ok(serde_json::from_slice(bytes)?)
    }
}

/// Waits until a message begins, however long that takes. The rest of it must follow soon.
pub async fn read(from: &mut (impl AsyncRead + Unpin), longest: usize) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    from.read_exact(&mut length[..1]).await?;
    let rest = async {
        from.read_exact(&mut length[1..]).await?;
        let length = u32::from_le_bytes(length) as usize;
        if length > longest {
            let reason = format!("a message of {length} bytes is too long");
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        }
        let mut bytes = vec![0; length];
        from.read_exact(&mut bytes).await?;
        Ok(bytes)
    };
    timeout(PATIENCE, rest).await?
}

pub async fn write<T: Serialize>(
    to: &mut (impl AsyncWrite + Unpin),
    message: &Message<T>,
) -> io::Result<()> {
    let mut bytes = vec![0; 4];
    serde_json::to_writer(&mut bytes, message)?;
    let length = u32::try_from(bytes.len() - 4).map_err(io::Error::other)?;
    bytes[..4].copy_from_slice(&length.to_le_bytes());
    timeout(PATIENCE, to.write_all(&bytes)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn messages_look_like_section_8_says() {
        let search = Question::Search {
            query: "budget".into(),
            limit: 200,
        };
        let mut sent = Vec::new();
        write(&mut sent, &Message::new(7, search.clone()))
            .await
            .unwrap();
        let text = r#"{"v":1,"id":7,"type":"search","query":"budget","limit":200}"#;
        assert_eq!(sent[..4], (text.len() as u32).to_le_bytes());
        assert_eq!(str::from_utf8(&sent[4..]).unwrap(), text);

        let bytes = read(&mut &*sent, LONGEST_QUESTION).await.unwrap();
        assert_eq!(Message::decode(&bytes).unwrap(), Message::new(7, search));

        let row = Row {
            path: "C:\\Køkken".into(),
            is_folder: true,
            size: 0,
            modified: 5,
        };
        let results = Results {
            total: 1512,
            in_system_folders: 1474,
            state: State::UpToDate,
            rows: vec![Some(row), None],
        };
        let answer = Message::new(7, Answer::Results(results));
        let text = serde_json::to_string(&answer).unwrap();
        assert_eq!(
            text,
            concat!(
                r#"{"v":1,"id":7,"type":"results","total":1512,"in_system_folders":1474,"#,
                r#""state":"up_to_date","rows":[{"path":"C:\\Køkken","is_folder":true,"size":0,"#,
                r#""modified":5},null]}"#
            )
        );
        assert_eq!(Message::decode(text.as_bytes()).unwrap(), answer);
    }

    #[test]
    fn another_version_is_noticed_whatever_else_it_says() {
        let other = br#"{"v":2,"id":9,"type":"something new","data":[1]}"#;
        let refused = Message::<Question>::decode(other);
        assert!(matches!(refused, Err(Unreadable::OtherVersion { id: 9 })));
        for broken in [
            &b""[..],
            b"{}",
            br#"{"v":1,"id":9,"type":"delete"}"#,
            b"\xff",
        ] {
            let refused = Message::<Question>::decode(broken);
            assert!(matches!(refused, Err(Unreadable::Broken(_))));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn long_and_slow_messages_are_refused() {
        let longest = [
            &(LONGEST_QUESTION as u32).to_le_bytes()[..],
            &[b' '; LONGEST_QUESTION],
        ];
        let read_all = read(&mut &*longest.concat(), LONGEST_QUESTION).await;
        assert_eq!(read_all.unwrap().len(), LONGEST_QUESTION);
        let longer = (LONGEST_QUESTION as u32 + 1).to_le_bytes();
        let refused = read(&mut &longer[..], LONGEST_QUESTION).await.unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData);

        // Nothing at all may take an hour, but a message that has begun may not
        let (mut ours, mut theirs) = tokio::io::duplex(64);
        let hour = Duration::from_secs(3600);
        let waited = timeout(hour, read(&mut ours, LONGEST_QUESTION)).await;
        assert!(waited.is_err());
        theirs.write_all(&[9]).await.unwrap();
        let refused = timeout(hour, read(&mut ours, LONGEST_QUESTION)).await;
        assert_eq!(
            refused.unwrap().unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
    }
}
