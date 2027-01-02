//! The event-stream line splitter every provider shares. `Lines::push`: returns the `data:` payloads the next bytes
//! complete, with limits on line and body size.

use crate::llm::LlmError;

pub(crate) const MAX_LINE: usize = 1 << 20;
pub(crate) const MAX_BODY: usize = 16 << 20;

#[derive(Debug, Default)]
pub(crate) struct Lines {
    line: Vec<u8>,
    body: usize,
}

impl Lines {
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, LlmError> {
        self.body += chunk.len();
        if self.body > MAX_BODY {
            return Err(LlmError::BadAnswer);
        }
        let (mut found, mut rest) = (Vec::new(), chunk);
        while let Some(end) = rest.iter().position(|&b| b == b'\n') {
            self.extend(&rest[..end])?;
            let line = std::mem::take(&mut self.line);
            let text = std::str::from_utf8(&line).map_err(|_| LlmError::BadAnswer)?;
            if let Some(data) = text.strip_suffix('\r').unwrap_or(text).strip_prefix("data:") {
                found.push(data.strip_prefix(' ').unwrap_or(data).to_owned());
            }
            rest = &rest[end + 1..];
        }
        self.extend(rest)?;
        Ok(found)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.line.is_empty()
    }

    fn extend(&mut self, part: &[u8]) -> Result<(), LlmError> {
        if self.line.len() + part.len() > MAX_LINE {
            return Err(LlmError::BadAnswer);
        }
        self.line.extend_from_slice(part);
        Ok(())
    }
}
