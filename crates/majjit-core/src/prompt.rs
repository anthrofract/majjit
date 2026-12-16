use anyhow::{Result, anyhow, bail};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PromptId(pub(crate) u64);

pub struct Prompt {
    pub id: PromptId,
    pub title: &'static str,
    pub kind: PromptKind,
}

pub enum PromptKind {
    Text {
        initial: String,
    },
    Select {
        candidates: Arc<[Candidate]>,
        allow_custom: bool,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Candidate {
    pub display: String,
    pub(crate) target: Option<Arc<str>>,
}

impl Candidate {
    pub(crate) fn from_display(display: String) -> Self {
        Self {
            display,
            target: None,
        }
    }
}

pub enum Answer {
    Text(String),
    Choice(usize),
}

impl Prompt {
    pub(crate) fn resolve(self, answer: Answer) -> Result<Option<String>> {
        match (self.kind, answer) {
            (
                PromptKind::Text { .. }
                | PromptKind::Select {
                    allow_custom: true, ..
                },
                Answer::Text(text),
            ) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    Ok(None)
                } else if trimmed.len() == text.len() {
                    Ok(Some(text))
                } else {
                    Ok(Some(trimmed.to_owned()))
                }
            }
            (PromptKind::Select { candidates, .. }, Answer::Choice(index)) => {
                let choice = candidates
                    .get(index)
                    .ok_or_else(|| anyhow!("Invalid choice for {}", self.title))?;
                Ok(Some(
                    choice
                        .target
                        .as_deref()
                        .unwrap_or(&choice.display)
                        .to_owned(),
                ))
            }
            _ => bail!("Invalid answer for {}", self.title),
        }
    }
}
