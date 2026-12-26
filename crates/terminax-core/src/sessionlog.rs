//! Session logs (M6-06, ADR 0018): what a Session showed, saved to a file the user asked for.
//! Plain logs read as the screen did (escape codes out, a carriage return rewrites the line);
//! raw logs keep the bytes, for replay. Never for a Burner Session: the caller does not make one.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Plain,
    Raw,
}

/// Longest line kept before it is written out as is.
const MAX_LINE: usize = 64 * 1024;

/// Turns terminal output into the text it put on screen, a line at a time.
#[derive(Default)]
pub struct Plain {
    state: Parse,
    /// The line being written, and where the cursor is in it.
    line: Vec<char>,
    col: usize,
    /// Bytes of a UTF-8 character cut between two chunks.
    partial: Vec<u8>,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Parse {
    #[default]
    Text,
    /// After ESC.
    AfterEsc,
    /// In a CSI sequence (ESC [ ... final byte).
    Csi,
    /// In an OSC, DCS, APC, PM or SOS string, until BEL or ESC \.
    Str,
    /// ESC inside such a string: `\` ends it.
    AfterStrEsc,
}

impl Plain {
    /// Feeds output; returns the lines it finished (without their newline).
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        let mut data = std::mem::take(&mut self.partial);
        data.extend_from_slice(bytes);
        let (text, rest) = match std::str::from_utf8(&data) {
            Ok(s) => (s.to_owned(), Vec::new()),
            Err(e) if e.error_len().is_none() => {
                let (ok, rest) = data.split_at(e.valid_up_to());
                (String::from_utf8_lossy(ok).into_owned(), rest.to_vec())
            }
            Err(_) => (String::from_utf8_lossy(&data).into_owned(), Vec::new()),
        };
        self.partial = rest;
        for c in text.chars() {
            self.state = match (self.state, c) {
                // As in xterm: CAN and SUB abort a sequence; ESC aborts it and starts another.
                (
                    Parse::AfterEsc | Parse::Csi | Parse::Str | Parse::AfterStrEsc,
                    '\x18' | '\x1a',
                ) => Parse::Text,
                (Parse::AfterEsc | Parse::Csi, '\x1b') => Parse::AfterEsc,
                (Parse::Text, '\x1b') => Parse::AfterEsc,
                (Parse::Text, '\n') => {
                    out.push(
                        self.line
                            .drain(..)
                            .collect::<String>()
                            .trim_end()
                            .to_owned(),
                    );
                    self.col = 0;
                    Parse::Text
                }
                (Parse::Text, '\r') => {
                    self.col = 0;
                    Parse::Text
                }
                (Parse::Text, '\x08') => {
                    self.col = self.col.saturating_sub(1);
                    Parse::Text
                }
                (Parse::Text, '\t') => {
                    let to = (self.col / 8 + 1) * 8;
                    while self.col < to {
                        self.put(' ');
                    }
                    Parse::Text
                }
                // Other controls (bell, the 8-bit CSI and friends) show nothing.
                (Parse::Text, c) if c.is_control() => Parse::Text,
                (Parse::Text, c) => {
                    self.put(c);
                    Parse::Text
                }
                (Parse::AfterEsc, '[') => Parse::Csi,
                (Parse::AfterEsc, ']' | 'P' | '_' | '^' | 'X') => Parse::Str,
                (Parse::AfterEsc, _) => Parse::Text,
                (Parse::Csi, c) if ('\x40'..='\x7e').contains(&c) => Parse::Text,
                (Parse::Csi, _) => Parse::Csi,
                (Parse::Str, '\x07') => Parse::Text,
                (Parse::Str, '\x1b') => Parse::AfterStrEsc,
                (Parse::Str, _) => Parse::Str,
                (Parse::AfterStrEsc, '\\') => Parse::Text,
                (Parse::AfterStrEsc, '\x1b') => Parse::AfterEsc,
                (Parse::AfterStrEsc, '[') => Parse::Csi,
                (Parse::AfterStrEsc, ']' | 'P' | '_' | '^' | 'X') => Parse::Str,
                (Parse::AfterStrEsc, _) => Parse::Text,
            };
            // Output that never ends a line still reaches the log, in bounded pieces.
            if self.col >= MAX_LINE || self.line.len() >= MAX_LINE {
                out.push(
                    self.line
                        .drain(..)
                        .collect::<String>()
                        .trim_end()
                        .to_owned(),
                );
                self.col = 0;
            }
        }
        out
    }

    fn put(&mut self, c: char) {
        if self.col < self.line.len() {
            self.line[self.col] = c;
        } else {
            self.line.resize(self.col, ' ');
            self.line.push(c);
        }
        self.col += 1;
    }

    /// The unfinished line, for when the log closes.
    pub fn rest(&mut self) -> Option<String> {
        let s: String = self.line.drain(..).collect();
        self.col = 0;
        let s = s.trim_end().to_owned();
        (!s.is_empty()).then_some(s)
    }
}

/// An open session log.
pub struct Log {
    out: BufWriter<File>,
    mode: Mode,
    stamps: bool,
    plain: Plain,
    path: PathBuf,
}

/// `name` made safe as part of a file name.
fn safe(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_.@".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let s = s.trim_matches('.').to_owned();
    if s.is_empty() { "session".into() } else { s }
}

impl Log {
    /// A new file in `folder` named after `name` and the start time; never overwrites one.
    pub fn create(folder: &Path, name: &str, mode: Mode, stamps: bool) -> io::Result<Log> {
        let start = chrono_like(std::time::SystemTime::now()).replace([':', ' '], "-");
        let ext = if mode == Mode::Raw { "raw" } else { "log" };
        let mut path = folder.join(format!("{}-{start}.{ext}", safe(name)));
        let mut n = 1;
        let file = loop {
            let mut o = OpenOptions::new();
            o.write(true).create_new(true);
            // Owner only: a log can hold whatever the Session showed.
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            match o.open(&path) {
                Ok(f) => break f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 100 => {
                    n += 1;
                    path = folder.join(format!("{}-{start}-{n}.{ext}", safe(name)));
                }
                Err(e) => return Err(e),
            }
        };
        Ok(Log {
            out: BufWriter::new(file),
            mode,
            stamps: stamps && mode == Mode::Plain,
            plain: Plain::default(),
            path,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.mode == Mode::Raw {
            return self.out.write_all(bytes);
        }
        for line in self.plain.feed(bytes) {
            self.line(&line)?;
        }
        Ok(())
    }

    fn line(&mut self, line: &str) -> io::Result<()> {
        if self.stamps {
            write!(self.out, "[{}] ", chrono_like(std::time::SystemTime::now()))?;
        }
        writeln!(self.out, "{line}")
    }

    /// Writes what is left and closes the file.
    pub fn close(mut self) -> io::Result<()> {
        if let Some(rest) = self.plain.rest() {
            self.line(&rest)?;
        }
        self.out.flush()
    }
}

/// `2026-12-24 12:03:04` in UTC: logs from several machines then line up.
fn chrono_like(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_reads_as_the_screen_did() {
        let mut p = Plain::default();
        let lines = p.feed(
            b"\x1b[1;32muser@host\x1b[0m:~$ ls\r\n\x1b]0;title\x07a  b\r\nDownloading 10%\r\
              Downloading 100%\r\nab\x08c\n\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\\r\n",
        );
        assert_eq!(
            lines,
            ["user@host:~$ ls", "a  b", "Downloading 100%", "ac", "link"]
        );
    }

    #[test]
    fn sequences_and_characters_cut_between_chunks() {
        let mut p = Plain::default();
        assert!(p.feed(b"caf\xc3").is_empty());
        assert!(p.feed(b"\xa9 \x1b[3").is_empty());
        assert_eq!(p.feed(b"1mred\x1b[0m\n"), ["café red"]);
        assert!(p.feed(b"no newline yet").is_empty());
        assert_eq!(p.rest().as_deref(), Some("no newline yet"));
    }

    #[test]
    fn timestamps_at_line_starts_only_and_raw_keeps_bytes() {
        let dir = std::env::temp_dir().join(format!("terminax-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut l = Log::create(&dir, "web/1: prod", Mode::Plain, true).unwrap();
        let plain = l.path().to_owned();
        assert!(
            plain
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("web_1__prod-")
        );
        l.write(b"one\r\ntw").unwrap();
        l.write(b"o\r\nthree").unwrap();
        l.close().unwrap();
        let text = std::fs::read_to_string(&plain).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        for (line, want) in lines.iter().zip(["one", "two", "three"]) {
            assert!(
                line.starts_with('[') && line.ends_with(&format!("] {want}")),
                "{line}"
            );
            assert_eq!(line.len(), "[2026-12-24 12:03:04] ".len() + want.len());
        }

        let mut r = Log::create(&dir, "web", Mode::Raw, true).unwrap();
        let raw = r.path().to_owned();
        r.write(b"\x1b[31mred\r\n").unwrap();
        r.close().unwrap();
        assert_eq!(
            std::fs::read(&raw).unwrap(),
            b"\x1b[31mred\r\n",
            "raw: bytes, no stamps"
        );

        let again = Log::create(&dir, "web", Mode::Raw, false).unwrap();
        assert_ne!(again.path(), raw, "never overwrites an earlier log");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn aborted_and_unterminated_sequences_hide_nothing_after_them() {
        let mut p = Plain::default();
        // An OSC cut by ESC [ starts a CSI; CAN ends a DCS; ESC inside a CSI starts over.
        let lines =
            p.feed(b"\x1b]0;x\x1b[31mone\n\x1bPq\x18two\n\x1b[3\x1b[0mthree\n\x1b]0;\x1b\\four\n");
        assert_eq!(lines, ["one", "two", "three", "four"]);
    }

    #[test]
    fn a_line_that_never_ends_is_written_in_pieces() {
        let mut p = Plain::default();
        let lines = p.feed(&vec![b'\t'; MAX_LINE]);
        assert!(!lines.is_empty() && p.line.len() < MAX_LINE);
        let lines = p.feed(&vec![b'a'; MAX_LINE * 2 + 5]);
        assert_eq!(lines.len(), 2);
        assert_eq!(p.rest().map(|r| r.len()), Some(5));
    }

    #[cfg(unix)]
    #[test]
    fn logs_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("terminax-logmode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let l = Log::create(&dir, "x", Mode::Plain, false).unwrap();
        let mode = std::fs::metadata(l.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dates() {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_798_200_000);
        assert_eq!(chrono_like(t), "2026-12-25 12:00:00");
    }
}
