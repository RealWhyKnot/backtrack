use serde::Serialize;
use serde::de::DeserializeOwned;

pub const MAX_LINE: usize = 1024 * 1024;

#[derive(Default)]
pub struct LineReader {
    pending: Vec<u8>,
    skipping: bool,
    rejected: u64,
}

impl LineReader {
    #[must_use]
    pub fn new() -> LineReader {
        LineReader::default()
    }

    #[must_use]
    pub fn rejected(&self) -> u64 {
        self.rejected
    }

    pub fn feed<Message: DeserializeOwned>(&mut self, bytes: &[u8]) -> Vec<Message> {
        let mut out = Vec::new();
        let mut rest = bytes;
        while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
            let (head, tail) = rest.split_at(end);
            rest = &tail[1..];
            if self.skipping {
                self.skipping = false;
                self.pending.clear();
                continue;
            }
            if self.pending.is_empty() {
                self.decode(head, &mut out);
            } else {
                self.pending.extend_from_slice(head);
                let line = std::mem::take(&mut self.pending);
                self.decode(&line, &mut out);
                self.pending = line;
                self.pending.clear();
            }
        }
        if !self.skipping {
            self.pending.extend_from_slice(rest);
            if self.pending.len() > MAX_LINE {
                tracing::warn!("ignored a pipe message longer than {MAX_LINE} bytes");
                self.rejected += 1;
                self.pending = Vec::new();
                self.skipping = true;
            }
        }
        out
    }

    fn decode<Message: DeserializeOwned>(&mut self, line: &[u8], out: &mut Vec<Message>) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        match serde_json::from_slice(line) {
            Ok(message) => out.push(message),
            Err(error) => {
                self.rejected += 1;
                let shown = String::from_utf8_lossy(&line[..line.len().min(200)]);
                tracing::warn!("ignored a pipe message that isn't valid ({error}): {shown}");
            }
        }
    }
}

pub fn encode<Message: Serialize>(message: &Message) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(message).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}
