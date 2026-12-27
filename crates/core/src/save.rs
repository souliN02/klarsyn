//! Writing the index to a file and reading it back, so a restart doesn't need a new scan.

use std::{
    hash::{DefaultHasher, Hasher},
    io::{self, Read, Write},
};

use crate::index::{Full, Index, Position};

/// The number goes up when the file changes, or when the rules for folding a name do.
const MARK: &[u8; 8] = b"KLARSYN1";
const BLOCK: usize = 1 << 16;

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("the saved index can't be read: {0}")]
    Io(#[from] io::Error),
    #[error("the saved index is damaged or from another version")]
    Damaged,
    #[error(transparent)]
    Full(#[from] Full),
}

impl Index {
    pub fn save(&self, to: impl Write) -> io::Result<()> {
        let mut to = Checked {
            inner: to,
            hash: DefaultHasher::new(),
        };
        to.write_all(MARK)?;
        to.write_all(&self.position.log.to_le_bytes())?;
        to.write_all(&self.position.at.to_le_bytes())?;
        for length in [self.id.len(), self.text.len(), self.originals.len()] {
            to.write_all(&(length as u64).to_le_bytes())?;
        }
        to.write_all(self.text.as_bytes())?;
        to.write_all(self.originals.as_bytes())?;
        for items in [
            &self.start,
            &self.original,
            &self.modified,
            &self.attributes,
        ] {
            write_items(&mut to, items, |item| item.to_le_bytes())?;
        }
        for items in [&self.id, &self.parent, &self.size] {
            write_items(&mut to, items, |item| item.to_le_bytes())?;
        }
        let hash = to.hash.finish();
        to.inner.write_all(&hash.to_le_bytes())
    }

    /// `length` is the size of the file. A damaged file is refused, never half used.
    pub fn load(from: impl Read, length: u64) -> Result<Self, LoadError> {
        let mut from = Checked {
            inner: from,
            hash: DefaultHasher::new(),
        };
        if &read_array(&mut from)? != MARK {
            return Err(LoadError::Damaged);
        }
        let position = Position {
            log: u64::from_le_bytes(read_array(&mut from)?),
            at: i64::from_le_bytes(read_array(&mut from)?),
        };
        let mut lengths = [0; 3];
        for length in &mut lengths {
            *length = u64::from_le_bytes(read_array(&mut from)?);
        }
        // Checked before making room, or a damaged number could ask for more memory than there is
        let [names, text, originals] = lengths;
        let expected = u128::from(names) * 40 + u128::from(text) + u128::from(originals) + 60;
        if expected != u128::from(length) {
            return Err(LoadError::Damaged);
        }
        let [names, text, originals] = [names as usize, text as usize, originals as usize];

        let mut index = Self {
            position,
            text: read_text(&mut from, text)?,
            originals: read_text(&mut from, originals)?,
            start: read_items(&mut from, names + 1, u32::from_le_bytes)?,
            original: read_items(&mut from, names, u32::from_le_bytes)?,
            modified: read_items(&mut from, names, u32::from_le_bytes)?,
            attributes: read_items(&mut from, names, u32::from_le_bytes)?,
            id: read_items(&mut from, names, u64::from_le_bytes)?,
            parent: read_items(&mut from, names, u64::from_le_bytes)?,
            size: read_items(&mut from, names, u64::from_le_bytes)?,
            ..Self::default()
        };
        let hash = from.hash.finish();
        if u64::from_le_bytes(read_array(&mut from)?) != hash {
            return Err(LoadError::Damaged);
        }
        index.link_all()?;
        Ok(index)
    }
}

/// Adds up everything that passes through. The sum can differ between Rust versions, and then the
/// drive is just scanned again.
struct Checked<T> {
    inner: T,
    hash: DefaultHasher,
}

impl<T: Write> Write for Checked<T> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(bytes)?;
        self.hash.write(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<T: Read> Read for Checked<T> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(bytes)?;
        self.hash.write(&bytes[..read]);
        Ok(read)
    }
}

fn write_items<T: Copy, const N: usize>(
    to: &mut impl Write,
    items: &[T],
    bytes: fn(T) -> [u8; N],
) -> io::Result<()> {
    let mut block = Vec::with_capacity(BLOCK);
    for items in items.chunks(BLOCK / N) {
        block.clear();
        items
            .iter()
            .for_each(|&item| block.extend_from_slice(&bytes(item)));
        to.write_all(&block)?;
    }
    Ok(())
}

fn read_items<T, const N: usize>(
    from: &mut impl Read,
    count: usize,
    item: fn([u8; N]) -> T,
) -> io::Result<Vec<T>> {
    let mut items = Vec::with_capacity(count);
    let mut block = vec![0; BLOCK / N * N];
    while items.len() < count {
        let bytes = (count - items.len()).min(BLOCK / N) * N;
        from.read_exact(&mut block[..bytes])?;
        items.extend(
            block[..bytes]
                .as_chunks()
                .0
                .iter()
                .map(|&bytes| item(bytes)),
        );
    }
    Ok(items)
}

fn read_text(from: &mut impl Read, length: usize) -> Result<String, LoadError> {
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(|_| LoadError::Damaged)
}

fn read_array<const N: usize>(from: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}
