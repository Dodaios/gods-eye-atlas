mod anthropic;
mod ollama;
mod openai;

pub use anthropic::AnthropicProvider;
pub use ollama::OllamaProvider;
pub use openai::OpenAiCompatible;

use crate::{AiError, OnDelta};
use serde_json::{Value, json};

/// The data of a server-sent event line, or `None` for comments, event names and the end marker.
fn sse_data(line: &str) -> Option<Result<Value, AiError>> {
    let data = line.strip_prefix("data:")?.trim();
    (data != "[DONE]").then(|| parse(data))
}

fn parse(text: &str) -> Result<Value, AiError> {
    serde_json::from_str(text).map_err(|e| AiError::Protocol(e.to_string()))
}

/// See [`crate::ToolCall::arguments`]: what cannot be parsed is kept as text for the error message.
fn parse_arguments(raw: &str) -> Value {
    if raw.trim().is_empty() { json!({}) } else { serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_owned())) }
}

fn cut_short() -> AiError {
    AiError::Protocol("the answer ended early".into())
}

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

/// Removes `<think>` sections from streamed text, also when a tag is split between two pieces.
#[derive(Default)]
struct VisibleText {
    text: String,
    pending: String,
    hidden: bool,
}

impl VisibleText {
    fn push(&mut self, piece: &str, on_delta: &mut OnDelta<'_>) {
        self.pending.push_str(piece);
        loop {
            let tag = if self.hidden { CLOSE } else { OPEN };
            let found = self.pending.find(tag);
            // Hold back an ending that may be the first half of a tag.
            let end = found.unwrap_or_else(|| {
                let partial = (1..tag.len()).rev().find(|n| self.pending.ends_with(&tag[..*n]));
                self.pending.len() - partial.unwrap_or(0)
            });
            if !self.hidden {
                self.emit(end, on_delta);
            }
            self.pending.drain(..end + found.map_or(0, |_| tag.len()));
            if found.is_none() {
                return;
            }
            self.hidden = !self.hidden;
        }
    }

    fn emit(&mut self, end: usize, on_delta: &mut OnDelta<'_>) {
        let mut piece = &self.pending[..end];
        if self.text.is_empty() {
            piece = piece.trim_start();
        }
        if !piece.is_empty() {
            self.text.push_str(piece);
            on_delta(piece);
        }
    }

    fn finish(mut self, on_delta: &mut OnDelta<'_>) -> String {
        if !self.hidden {
            self.emit(self.pending.len(), on_delta);
        }
        // Some chat templates open the section in the prompt, so only its end is in the output.
        let answer = self.text.rsplit(CLOSE).next().unwrap_or_default();
        answer.trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visible(pieces: &[&str]) -> (String, String) {
        let (mut v, mut streamed) = (VisibleText::default(), String::new());
        pieces.iter().for_each(|p| v.push(p, &mut |d| streamed.push_str(d)));
        (v.finish(&mut |d| streamed.push_str(d)), streamed)
    }

    #[test]
    fn reasoning_is_removed_even_when_tags_are_split() {
        for pieces in [&["<think>secret</think>\n\nAnswer"][..], &["<th", "ink>sec", "ret</", "think>", "\n\nAns", "wer"]] {
            assert_eq!(visible(pieces), ("Answer".into(), "Answer".into()));
        }
        assert_eq!(visible(&["<think>never closed"]).0, "");
        assert_eq!(visible(&["reasoning</think>Answer"]).0, "Answer");
    }

    #[test]
    fn text_that_only_resembles_a_tag_is_kept() {
        assert_eq!(visible(&["a <", "b and 3 <th"]), ("a <b and 3 <th".into(), "a <b and 3 <th".into()));
    }
}
