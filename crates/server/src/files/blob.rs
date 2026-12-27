//! Store and serve attachment bytes in bounded chunks.
use super::*;
use hyper::body::{Body, Frame};
use rusqlite::{MAIN_DB, OpenFlags, blob::Blob};
use std::{
    fs::File,
    io::{self, Write},
    os::unix::fs::FileExt,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::sync::mpsc;

const CHUNK: usize = 96 * 1024;
const TABLE: &str = "attachments";

pub struct Staged {
    pub file: File,
    pub size: usize,
}

impl Staged {
    pub fn store(self, db: &Connection, agent: &str, file: &str, name: &str) -> Result<Value> {
        let mut prefix = [0; 4096];
        let prefix = &mut prefix[..self.size.min(4096)];
        self.file
            .read_exact_at(prefix, 0)
            .map_err(|_| Error::Internal)?;
        let meta = metadata(agent, file, name, mime(name, prefix), self.size);
        let row: i64 = db.query_row(
            "INSERT INTO attachments(agent_id,project_id,id,metadata,bytes)
             VALUES(?1,'',?2,?3,zeroblob(?4)) RETURNING rowid",
            params![agent, file, meta, self.size as i64],
            |r| r.get(0),
        )?;
        let mut blob = open(db, row, false)?;
        let mut buffer = vec![0; self.size.min(CHUNK)];
        for offset in (0..self.size).step_by(CHUNK) {
            let chunk = &mut buffer[..(self.size - offset).min(CHUNK)];
            self.file
                .read_exact_at(chunk, offset as u64)
                .map_err(|_| Error::Internal)?;
            blob.write_all_at(chunk, offset)?;
        }
        Ok(meta)
    }
}

// Keep the read snapshot off the application's writer connection. The
// authorization query and the blob read use the same snapshot.
pub fn snapshot(app: &App) -> Result<Connection> {
    let path = app.store()?.db.path().ok_or(Error::Internal)?.to_owned();
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("BEGIN")?;
    Ok(db)
}

pub struct Entry {
    pub rowid: i64,
    pub name: String,
    pub size: usize,
}

pub fn locate(db: &Connection, agent: &str, file: &str) -> Result<Option<Entry>> {
    Ok(db
        .query_row(
            "SELECT f.rowid,f.metadata->>'name',length(f.bytes) FROM attachments f
         JOIN active_conversations a ON a.id=f.agent_id
         WHERE f.agent_id=?1 AND f.id=?2 AND f.project_id=a.parent_id AND f.metadata->>'id'=f.id
         AND f.metadata->>'agentId'=a.id AND coalesce(f.metadata->>'projectId','')=a.parent_id",
            [agent, file],
            |r| {
                Ok(Entry {
                    rowid: r.get(0)?,
                    name: r.get(1)?,
                    size: r.get::<_, u32>(2)? as usize,
                })
            },
        )
        .optional()?)
}

fn open(db: &Connection, row: i64, readonly: bool) -> rusqlite::Result<Blob<'_>> {
    db.blob_open(MAIN_DB, TABLE, "bytes", row, readonly)
}

pub fn image_type(db: &Connection, entry: &Entry) -> Result<&'static str> {
    let mut prefix = [0; 12];
    let prefix = &mut prefix[..entry.size.min(12)];
    open(db, entry.rowid, true)?.read_at_exact(prefix, 0)?;
    Ok(mime(&entry.name, prefix))
}

pub fn copy(db: &Connection, entry: &Entry, out: &mut dyn Write) -> io::Result<()> {
    let mut blob = open(db, entry.rowid, true).map_err(io::Error::other)?;
    io::copy(&mut blob, out)?;
    Ok(())
}

pub fn base64(db: &Connection, entry: &Entry, out: &mut dyn Write) -> io::Result<()> {
    let blob = open(db, entry.rowid, true).map_err(io::Error::other)?;
    let mut buffer = vec![0; entry.size.min(CHUNK)];
    // CHUNK is a multiple of three. Only the last block can have padding.
    for offset in (0..entry.size).step_by(CHUNK) {
        let chunk = &mut buffer[..(entry.size - offset).min(CHUNK)];
        blob.read_at_exact(chunk, offset)
            .map_err(io::Error::other)?;
        out.write_all(Base64::encode_string(chunk).as_bytes())?;
    }
    Ok(())
}

pub fn stream(
    work: impl FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
) -> axum::body::Body {
    let (send, receive) = mpsc::channel(2);
    tokio::task::spawn_blocking(move || {
        let mut writer = io::BufWriter::with_capacity(CHUNK, StreamWriter(send.clone()));
        if let Err(error) = work(&mut writer).and_then(|()| writer.flush()) {
            let _ = writer.into_parts();
            let _ = send.blocking_send(Err(error));
        }
    });
    axum::body::Body::new(Stream(receive))
}

type Chunk = io::Result<Bytes>;

struct StreamWriter(mpsc::Sender<Chunk>);

impl Write for StreamWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0
            .blocking_send(Ok(Bytes::copy_from_slice(data)))
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Stream(mpsc::Receiver<Chunk>);

impl Body for Stream {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        self.0
            .poll_recv(cx)
            .map(|data| data.map(|chunk| chunk.map(Frame::data)))
    }
}
