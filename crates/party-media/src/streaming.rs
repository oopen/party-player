//! Growing-file support for progressive playback while an audio download is still running.
//!
//! A writer downloads into a temporary cache file while a decoder reads the same bytes through
//! [`GrowingFileReader`]. Reads past the current end block on a condition variable until the
//! writer publishes more data, finishes, or fails. The reader implements [`Read`] and [`Seek`],
//! so it can be handed directly to Symphonia/rodio decoders.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Status {
    Active,
    Completed,
    Failed(String),
}

#[derive(Debug)]
struct State {
    available: u64,
    total: Option<u64>,
    status: Status,
}

#[derive(Debug)]
struct Shared {
    state: Mutex<State>,
    condvar: Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Result of waiting for a growing file to reach a byte threshold or finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaitOutcome {
    /// Enough bytes are available (or the download finished successfully).
    Ready,
    /// The download failed before reaching the threshold.
    Failed(String),
    /// The timeout elapsed while the download was still active.
    TimedOut,
}

/// Handle to a file that is written while readers consume it progressively.
#[derive(Clone, Debug)]
pub struct GrowingFile {
    path: PathBuf,
    read_file: Arc<Mutex<File>>,
    shared: Arc<Shared>,
}

impl GrowingFile {
    /// Creates (or truncates) `path` and returns a handle with no bytes published yet.
    pub fn create(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let read_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                available: 0,
                total: None,
                status: Status::Active,
            }),
            condvar: Condvar::new(),
        });
        Ok(Self {
            path: path.to_path_buf(),
            read_file: Arc::new(Mutex::new(read_file)),
            shared,
        })
    }

    /// Path of the growing temporary file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Opens a writing handle positioned at the start of the file (truncating it).
    pub fn writer(&self) -> io::Result<GrowingFileWriter> {
        let file = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&self.path)?;
        {
            let mut state = self.shared.lock();
            state.available = 0;
            state.status = Status::Active;
        }
        self.shared.condvar.notify_all();
        Ok(GrowingFileWriter {
            file,
            shared: Arc::clone(&self.shared),
            written: 0,
            finalized: false,
        })
    }

    /// Creates a new independent reader positioned at byte 0.
    ///
    /// The reader uses the original open file descriptor, so it keeps working even after the
    /// completed temporary file has been renamed into its final cache location.
    #[must_use]
    pub fn reader(&self) -> GrowingFileReader {
        GrowingFileReader {
            file: Arc::clone(&self.read_file),
            shared: Arc::clone(&self.shared),
            pos: 0,
        }
    }

    /// Optional total size hint (for example an HTTP Content-Length or full HLS size once known).
    pub fn set_total(&self, total: u64) {
        let mut state = self.shared.lock();
        state.total = Some(total);
        drop(state);
        self.shared.condvar.notify_all();
    }

    /// Bytes published by the writer so far.
    #[must_use]
    pub fn bytes_available(&self) -> u64 {
        self.shared.lock().available
    }

    /// Optional total byte length known from metadata or completion.
    #[must_use]
    pub fn total_bytes(&self) -> Option<u64> {
        self.shared.lock().total
    }

    /// True once the writer finished the download successfully.
    #[must_use]
    pub fn is_completed(&self) -> bool {
        self.shared.lock().status == Status::Completed
    }

    /// Failure message when the download aborted, if any.
    #[must_use]
    pub fn failure(&self) -> Option<String> {
        match &self.shared.lock().status {
            Status::Failed(message) => Some(message.clone()),
            _ => None,
        }
    }

    /// Waits until at least `min_bytes` are available, the download completes, fails, or the
    /// timeout elapses.
    pub fn wait_for_bytes(&self, min_bytes: u64, timeout: Duration) -> WaitOutcome {
        let deadline = Instant::now() + timeout;
        let mut state = self.shared.lock();
        loop {
            if state.available >= min_bytes || state.status == Status::Completed {
                return WaitOutcome::Ready;
            }
            if let Status::Failed(message) = &state.status {
                return WaitOutcome::Failed(message.clone());
            }
            let now = Instant::now();
            if now >= deadline {
                return WaitOutcome::TimedOut;
            }
            let (next, result) = self
                .shared
                .condvar
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
            if result.timed_out() && state.available < min_bytes && state.status == Status::Active {
                return WaitOutcome::TimedOut;
            }
        }
    }
}

/// Writing half of a [`GrowingFile`]; publishing bytes unblocks waiting readers.
#[derive(Debug)]
pub struct GrowingFileWriter {
    file: File,
    shared: Arc<Shared>,
    written: u64,
    finalized: bool,
}

impl GrowingFileWriter {
    /// Bytes written so far.
    #[must_use]
    pub fn written(&self) -> u64 {
        self.written
    }

    /// Marks the download as successfully completed and wakes all readers.
    pub fn finish(&mut self) -> io::Result<()> {
        self.file.flush()?;
        {
            let mut state = self.shared.lock();
            state.available = self.written;
            state.total.get_or_insert(self.written);
            state.status = Status::Completed;
        }
        self.shared.condvar.notify_all();
        self.finalized = true;
        Ok(())
    }

    /// Marks the download as failed and wakes all readers with an error.
    pub fn fail(&mut self, message: impl Into<String>) {
        let message = message.into();
        {
            let mut state = self.shared.lock();
            state.status = Status::Failed(message);
        }
        self.shared.condvar.notify_all();
        self.finalized = true;
    }
}

impl Write for GrowingFileWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.file.write(buf)?;
        self.written = self.written.saturating_add(written as u64);
        {
            let mut state = self.shared.lock();
            state.available = self.written;
        }
        self.shared.condvar.notify_all();
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()?;
        self.shared.condvar.notify_all();
        Ok(())
    }
}

impl Drop for GrowingFileWriter {
    fn drop(&mut self) {
        if !self.finalized {
            self.fail("audio download was interrupted before completion");
        }
    }
}

/// Blocking reader over a [`GrowingFile`] implementing [`Read`] and [`Seek`].
#[derive(Debug)]
pub struct GrowingFileReader {
    file: Arc<Mutex<File>>,
    shared: Arc<Shared>,
    pos: u64,
}

impl Read for GrowingFileReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut state = self.shared.lock();
        loop {
            if let Status::Failed(message) = &state.status {
                return Err(io::Error::other(message.clone()));
            }
            if self.pos < state.available {
                let to_read = ((state.available - self.pos) as usize).min(buf.len());
                drop(state);
                let mut file = self
                    .file
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                file.seek(SeekFrom::Start(self.pos))?;
                let read = file.read(&mut buf[..to_read])?;
                if read > 0 {
                    self.pos += read as u64;
                    return Ok(read);
                }
                // The writer published bytes but the read returned nothing (for example a
                // transient truncation). Wait briefly and re-check instead of spinning.
                drop(file);
                state = self.shared.lock();
                if state.status == Status::Active {
                    let (next, _) = self
                        .shared
                        .condvar
                        .wait_timeout(state, Duration::from_millis(50))
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    state = next;
                } else if matches!(state.status, Status::Completed) && self.pos >= state.available {
                    return Ok(0);
                }
                continue;
            }
            match state.status {
                Status::Completed => return Ok(0),
                Status::Failed(_) => continue,
                Status::Active => {
                    let (next, _) = self
                        .shared
                        .condvar
                        .wait_timeout(state, Duration::from_millis(250))
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    state = next;
                }
            }
        }
    }
}

impl Seek for GrowingFileReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let state = self.shared.lock();
        let target: i128 = match from {
            SeekFrom::Start(position) => i128::from(position),
            SeekFrom::Current(delta) => i128::from(self.pos) + i128::from(delta),
            SeekFrom::End(delta) => {
                let end = state
                    .total
                    .or_else(|| (state.status == Status::Completed).then_some(state.available))
                    .ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::Unsupported,
                            "growing file length is not known yet",
                        )
                    })?;
                i128::from(end) + i128::from(delta)
            }
        };
        if target < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before start of growing file",
            ));
        }
        // Seeking past the currently available bytes is allowed: subsequent reads block until the
        // writer publishes those bytes (or returns EOF once completed).
        self.pos = target as u64;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn reader_blocks_until_writer_publishes_and_sees_completion() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("track.bin");
        let growing = GrowingFile::create(&path).expect("create");
        let mut reader = growing.reader();
        let mut writer = growing.writer().expect("writer");
        let reader_thread = thread::spawn(move || {
            let mut output = [0_u8; 6];
            reader.read_exact(&mut output).expect("read exact");
            output
        });
        thread::sleep(Duration::from_millis(30));
        writer.write_all(b"abc").expect("write 1");
        thread::sleep(Duration::from_millis(30));
        writer.write_all(b"def").expect("write 2");
        writer.finish().expect("finish");
        assert_eq!(&reader_thread.join().expect("join"), b"abcdef");
    }

    #[test]
    fn failure_wakes_blocked_reader_with_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("track.bin");
        let growing = GrowingFile::create(&path).expect("create");
        let mut reader = growing.reader();
        let mut writer = growing.writer().expect("writer");
        writer.write_all(b"ab").expect("write");
        let reader_thread = thread::spawn(move || {
            let mut output = [0_u8; 4];
            reader.read_exact(&mut output)
        });
        thread::sleep(Duration::from_millis(30));
        writer.fail("network stalled");
        let error = reader_thread
            .join()
            .expect("join")
            .expect_err("read should fail");
        assert!(error.to_string().contains("network stalled"));
        assert_eq!(growing.failure().as_deref(), Some("network stalled"));
    }

    #[test]
    fn wait_for_bytes_reports_ready_failed_and_timeout() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("track.bin");
        let growing = GrowingFile::create(&path).expect("create");
        assert_eq!(
            growing.wait_for_bytes(4, Duration::from_millis(10)),
            WaitOutcome::TimedOut
        );
        let mut writer = growing.writer().expect("writer");
        writer.write_all(b"abcdef").expect("write");
        assert_eq!(
            growing.wait_for_bytes(4, Duration::from_millis(10)),
            WaitOutcome::Ready
        );
        writer.finish().expect("finish");
        assert_eq!(
            growing.wait_for_bytes(100, Duration::from_millis(10)),
            WaitOutcome::Ready
        );
        let failed = GrowingFile::create(&path).expect("create 2");
        let mut writer = failed.writer().expect("writer 2");
        writer.fail("boom");
        assert_eq!(
            failed.wait_for_bytes(1, Duration::from_millis(10)),
            WaitOutcome::Failed("boom".to_owned())
        );
    }

    #[test]
    fn reader_seek_blocks_across_pending_bytes_and_reads_after_rename() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("track.bin");
        let final_path = dir.path().join("final.bin");
        let growing = GrowingFile::create(&path).expect("create");
        let mut writer = growing.writer().expect("writer");
        writer.write_all(b"0123456789").expect("write");
        writer.finish().expect("finish");
        std::fs::rename(&path, &final_path).expect("rename");
        let mut reader = growing.reader();
        reader.seek(SeekFrom::Start(4)).expect("seek start");
        let mut tail = String::new();
        reader.read_to_string(&mut tail).expect("read tail");
        assert_eq!(tail, "456789");
        assert_eq!(reader.seek(SeekFrom::End(-2)).expect("seek end"), 8);
        let mut last = [0_u8; 2];
        reader.read_exact(&mut last).expect("read last");
        assert_eq!(&last, b"89");
    }

    #[test]
    fn dropping_an_unfinished_writer_fails_readers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("track.bin");
        let growing = GrowingFile::create(&path).expect("create");
        let writer = growing.writer().expect("writer");
        drop(writer);
        assert!(growing.failure().is_some());
    }
}
