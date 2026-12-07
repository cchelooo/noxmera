//! Bounded incremental reads of the complete stdout/stderr log kept on disk.
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
pub const MAX_LINES: usize = 2_000;
pub const MAX_BYTES: usize = 512 * 1024;
const MAX_LINE: usize = 16 * 1024;
const READ_BYTES: u64 = 64 * 1024;
const HISTORY_BYTES: u64 = 512 * 1024;
pub struct LogBuffer {
    lines: VecDeque<String>,
    bytes: usize,
    last_columns: usize,
    widest: Option<(usize, usize)>,
    pub omitted: u64,
    line_limit: usize,
    byte_limit: usize,
    stop_on_overflow: bool,
    pub stopped: bool,
}
impl Default for LogBuffer {
    fn default() -> Self {
        Self {
            lines: VecDeque::new(),
            bytes: 0,
            last_columns: 0,
            widest: None,
            omitted: 0,
            line_limit: MAX_LINES,
            byte_limit: MAX_BYTES,
            stop_on_overflow: false,
            stopped: false,
        }
    }
}
impl LogBuffer {
    pub fn clear(&mut self) {
        *self = Self {
            line_limit: self.line_limit,
            byte_limit: self.byte_limit,
            stop_on_overflow: self.stop_on_overflow,
            ..Default::default()
        };
    }
    /// Keep the viewer bounded even with very large histories or noisy games.
    /// Stopping affects this buffer; the complete game log remains on disk.
    pub fn set_policy(&mut self, lines: usize, stop: bool) {
        let lines = lines.clamp(1, 1_000_000);
        let bytes = (lines.saturating_mul(1024)).clamp(MAX_LINE, 32 * 1024 * 1024);
        if self.line_limit == lines && self.byte_limit == bytes && self.stop_on_overflow == stop {
            return;
        }
        self.line_limit = lines;
        self.byte_limit = bytes;
        self.stop_on_overflow = stop;
        self.stopped = false;
        while self.lines.len() > lines || self.bytes > bytes {
            self.bytes -= self.lines.pop_front().unwrap().len();
            self.omitted += 1;
        }
        self.recalculate_width();
    }
    fn recalculate_width(&mut self) {
        self.last_columns = self.lines.back().map_or(0, |line| line.chars().count());
        self.widest = self
            .lines
            .iter()
            .enumerate()
            .map(|(index, line)| (index, line.chars().count()))
            .max_by_key(|(_, columns)| *columns);
    }
    pub fn len(&self) -> usize {
        self.lines.len()
    }
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
    pub fn line(&self, index: usize) -> &str {
        self.lines.get(index).map_or("", String::as_str)
    }
    /// Width measurement only needs this line, not a scan of the whole history.
    pub fn widest_line(&self) -> Option<usize> {
        self.widest.map(|(index, _)| index)
    }
    pub fn push(&mut self, text: &str) {
        if text.is_empty() || self.stopped {
            return;
        }
        if self.lines.is_empty() {
            self.lines.push_back(String::new());
        }
        let mut width_invalidated = false;
        for c in text.chars() {
            if c == '\r' {
                continue;
            }
            if c == '\n'
                || self
                    .lines
                    .back()
                    .is_some_and(|line| line.len() + c.len_utf8() > MAX_LINE)
            {
                if self.stop_on_overflow && self.lines.len() >= self.line_limit {
                    self.stopped = true;
                    break;
                }
                self.lines.push_back(String::new());
                self.last_columns = 0;
            }
            if c != '\n' {
                if self.stop_on_overflow && self.bytes + c.len_utf8() > self.byte_limit {
                    self.stopped = true;
                    break;
                }
                self.lines.back_mut().unwrap().push(c);
                self.bytes += c.len_utf8();
                self.last_columns += 1;
            }
            if !width_invalidated
                && self
                    .widest
                    .is_none_or(|(_, columns)| self.last_columns >= columns)
            {
                self.widest = Some((self.lines.len() - 1, self.last_columns));
            }
            while self.lines.len() > self.line_limit || self.bytes > self.byte_limit {
                self.bytes -= self.lines.pop_front().unwrap().len();
                self.omitted += 1;
                if let Some((index, columns)) = self.widest {
                    if index == 0 {
                        self.widest = None;
                        width_invalidated = true;
                    } else {
                        self.widest = Some((index - 1, columns));
                    }
                }
            }
        }
        // Evicting the widest line is uncommon; recalculate once per input chunk.
        if width_invalidated {
            self.widest = self
                .lines
                .iter()
                .enumerate()
                .map(|(index, line)| (index, line.chars().count()))
                .max_by_key(|(_, columns)| *columns);
        }
    }
}
#[derive(Default)]
pub struct LogChunk {
    pub text: String,
    pub reset: bool,
    pub skipped: u64,
    pub more: bool,
}
pub struct LogTail {
    offset: u64,
    initialized: bool,
    history: bool,
    utf8: Vec<u8>,
}
impl LogTail {
    pub fn new(history: bool) -> Self {
        Self {
            offset: 0,
            initialized: false,
            history,
            utf8: vec![],
        }
    }
    pub fn read(&mut self, path: &Path) -> Result<LogChunk, String> {
        let metadata = match std::fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(LogChunk::default());
            }
            Err(error) => return Err(error.to_string()),
        };
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err("El registro debe ser un archivo local regular".into());
        }
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        let mut chunk = LogChunk::default();
        let reset = !self.initialized || size < self.offset;
        if reset {
            chunk.reset = true;
            self.utf8.clear();
            self.offset = if self.history {
                size.saturating_sub(HISTORY_BYTES)
            } else {
                0
            };
            chunk.skipped = self.offset;
            self.initialized = true;
        }
        // An exceptionally noisy game must not build an unbounded catch-up queue.
        if size.saturating_sub(self.offset) > HISTORY_BYTES {
            chunk.skipped += size - self.offset - HISTORY_BYTES;
            self.offset = size - HISTORY_BYTES;
            self.utf8.clear();
        }
        file.seek(SeekFrom::Start(self.offset))
            .map_err(|e| e.to_string())?;
        let previous = self.utf8.len();
        // Present the bounded recent history as one snapshot, rather than
        // replaying old output in 64 KiB steps at the live polling interval.
        let read_bytes = if reset && self.history {
            HISTORY_BYTES
        } else {
            READ_BYTES
        };
        file.take(read_bytes)
            .read_to_end(&mut self.utf8)
            .map_err(|e| e.to_string())?;
        self.offset += (self.utf8.len() - previous) as u64;
        chunk.more = self.offset < size;
        let mut consumed = 0;
        while consumed < self.utf8.len() {
            match std::str::from_utf8(&self.utf8[consumed..]) {
                Ok(text) => {
                    chunk.text.push_str(text);
                    consumed = self.utf8.len();
                }
                Err(error) => {
                    let end = consumed + error.valid_up_to();
                    chunk
                        .text
                        .push_str(std::str::from_utf8(&self.utf8[consumed..end]).unwrap());
                    consumed = end;
                    if let Some(len) = error.error_len() {
                        chunk.text.push('\u{fffd}');
                        consumed += len;
                    } else {
                        break;
                    }
                }
            }
        }
        self.utf8.drain(..consumed);
        Ok(chunk)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn configurable_history_stops_or_rolls_and_reset_keeps_policy() {
        let mut buffer = LogBuffer::default();
        buffer.set_policy(2, true);
        buffer.push("one\ntwo\nthree");
        assert!(buffer.stopped);
        assert_eq!(buffer.len(), 2);
        assert_eq!(buffer.line(0), "one");
        assert_eq!(buffer.line(1), "two");
        buffer.push("ignored");
        assert_eq!(buffer.line(1), "two");
        buffer.clear();
        assert!(!buffer.stopped);
        buffer.push("new\nrun\noverflow");
        assert!(buffer.stopped);
        assert_eq!(buffer.line(0), "new");
        buffer.set_policy(2, false);
        buffer.push("\nrecent");
        assert!(!buffer.stopped);
        assert_eq!(buffer.len(), 2);
        assert_eq!(buffer.line(0), "run");
        assert_eq!(buffer.line(1), "recent");
        buffer.set_policy(1, false);
        assert_eq!(buffer.len(), 1);
        assert_eq!(buffer.line(0), "recent");
        assert_eq!(buffer.widest_line(), Some(0));
    }
    #[test]
    fn appends_partial_utf8_and_resets_after_truncation() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("log");
        let mut tail = LogTail::new(false);
        assert!(tail.read(&path).unwrap().text.is_empty());
        std::fs::write(&path, b"first\n\xc3").unwrap();
        assert_eq!(tail.read(&path).unwrap().text, "first\n");
        File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"\xb1partial")
            .unwrap();
        assert_eq!(tail.read(&path).unwrap().text, "ñpartial");
        assert!(tail.read(&path).unwrap().text.is_empty());
        std::fs::write(&path, b"new\n").unwrap();
        let chunk = tail.read(&path).unwrap();
        assert!(chunk.reset);
        assert_eq!(chunk.text, "new\n");
    }
    #[test]
    fn initial_history_is_one_snapshot_and_live_reads_remain_incremental() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("log");
        let history = format!(
            "{}último mensaje del historial\n",
            "old output\n".repeat(25_000)
        );
        std::fs::write(&path, &history).unwrap();
        let mut tail = LogTail::new(true);
        let snapshot = tail.read(&path).unwrap();
        assert!(snapshot.reset);
        assert!(!snapshot.more);
        assert_eq!(snapshot.text, history);
        assert!(tail.read(&path).unwrap().text.is_empty());
        let live = "n".repeat(READ_BYTES as usize + 15);
        File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(live.as_bytes())
            .unwrap();
        let first = tail.read(&path).unwrap();
        assert!(!first.reset);
        assert!(first.more);
        assert_eq!(first.text.len(), READ_BYTES as usize);
        let second = tail.read(&path).unwrap();
        assert_eq!(second.text, "n".repeat(15));
        assert!(!second.more);
        std::fs::write(&path, &history).unwrap();
        let replacement = tail.read(&path).unwrap();
        assert!(replacement.reset);
        assert_eq!(replacement.text, history);
        assert!(!replacement.more);
    }
    #[test]
    fn history_backlog_and_line_storage_are_bounded() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("log");
        std::fs::write(&path, vec![b'x'; 2 * 1024 * 1024]).unwrap();
        let mut tail = LogTail::new(true);
        let chunk = tail.read(&path).unwrap();
        assert!(chunk.skipped > 0);
        assert_eq!(chunk.text.len(), HISTORY_BYTES as usize);
        assert!(!chunk.more);
        let mut buffer = LogBuffer::default();
        buffer.push(&"ñ".repeat(1024 * 1024));
        assert!(buffer.bytes <= MAX_BYTES);
        assert!(buffer.len() <= MAX_LINES);
        assert!(buffer.lines.iter().all(|line| line.len() <= MAX_LINE));
        buffer.clear();
        buffer.push(&"hello\r\n".repeat(10_000));
        assert_eq!(buffer.len(), MAX_LINES);
        assert!(buffer.omitted > 0);
        assert_eq!(buffer.line(0), "hello");
    }
    #[cfg(unix)]
    #[test]
    fn does_not_follow_a_log_symlink() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("log");
        std::os::unix::fs::symlink("/etc/hosts", &path).unwrap();
        assert!(LogTail::new(true).read(&path).is_err());
    }
    #[test]
    fn cached_width_tracks_partial_unicode_lines_and_eviction() {
        let mut buffer = LogBuffer::default();
        assert_eq!(buffer.widest_line(), None);
        for chunk in ["ñññ", "\r\nxx", "😀😀😀😀", "\n", "abcd\n"] {
            buffer.push(chunk);
            assert_eq!(
                buffer.widest_line(),
                (0..buffer.len()).max_by_key(|index| buffer.line(*index).chars().count())
            );
        }
        assert_eq!(buffer.line(buffer.widest_line().unwrap()), "xx😀😀😀😀");
        buffer.push(&"x\n".repeat(MAX_LINES));
        assert_eq!(buffer.line(buffer.widest_line().unwrap()), "x");
        buffer.clear();
        assert_eq!(buffer.widest_line(), None);
        buffer.push(&"z".repeat(MAX_BYTES * 2));
        assert!(buffer.bytes <= MAX_BYTES);
        assert_eq!(
            buffer.widest_line(),
            (0..buffer.len()).max_by_key(|index| buffer.line(*index).chars().count())
        );
    }
}
