//! The Write space: journal entries, drafts, notes and letters, kept on this computer.

use crate::history::now_ms;
use serde::{Deserialize, Serialize};
use talkam_core::{DocumentChange, Style, WriteIn};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocKind {
    Journal,
    Draft,
    Notes,
    Letter,
}

impl DocKind {
    pub fn style(self) -> Style {
        match self {
            DocKind::Journal => Style::Journal,
            DocKind::Draft => Style::Draft,
            DocKind::Notes => Style::Notes,
            DocKind::Letter => Style::Letter,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub id: u64,
    pub kind: DocKind,
    pub title: String,
    pub body: String,
    /// The language this document is written in. `Spoken` keeps the mix as said.
    pub write_in: WriteIn,
    pub created: u64,
    pub updated: u64,
}

/// What the Write space has open, so speech while it is in front goes into the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteTarget {
    pub id: u64,
    pub kind: DocKind,
    pub write_in: WriteIn,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Documents {
    items: Vec<Document>,
    next_id: u64,
}

impl Documents {
    /// Newest change first.
    pub fn list(&self) -> Vec<Document> {
        let mut items = self.items.clone();
        items.sort_by_key(|d| std::cmp::Reverse(d.updated));
        items
    }

    pub fn create(&mut self, kind: DocKind, write_in: WriteIn) -> Document {
        self.next_id += 1;
        let now = now_ms();
        let document = Document { id: self.next_id, kind, title: String::new(), body: String::new(), write_in, created: now, updated: now };
        self.items.push(document.clone());
        document
    }

    /// Replaces a document's content. Returns None when it no longer exists.
    pub fn update(&mut self, changed: Document) -> Option<Document> {
        let existing = self.items.iter_mut().find(|d| d.id == changed.id)?;
        existing.kind = changed.kind;
        existing.title = changed.title;
        existing.body = changed.body;
        existing.write_in = changed.write_in;
        existing.updated = now_ms();
        Some(existing.clone())
    }

    pub fn get(&self, id: u64) -> Option<&Document> {
        self.items.iter().find(|d| d.id == id)
    }

    /// Applies a dictation to a document that isn't open: changes in place, new words at the end.
    pub fn apply(&mut self, id: u64, change: &DocumentChange) -> bool {
        let Some(document) = self.items.iter_mut().find(|d| d.id == id) else { return false };
        for edit in &change.replace {
            if let Some(at) = document.body.rfind(&edit.find) {
                document.body.replace_range(at..at + edit.find.len(), &edit.with);
            }
        }
        if !change.insert.is_empty() {
            if !document.body.trim().is_empty() {
                document.body = format!("{}\n\n", document.body.trim_end());
            }
            document.body.push_str(&change.insert);
        }
        if let Some(title) = &change.title {
            document.title.clone_from(title);
        }
        document.updated = now_ms();
        true
    }

    pub fn delete(&mut self, id: u64) {
        self.items.retain(|d| d.id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_updates_and_deletes() {
        let mut docs = Documents::default();
        let first = docs.create(DocKind::Journal, WriteIn::Spoken);
        let second = docs.create(DocKind::Letter, WriteIn::Yo);
        assert_ne!(first.id, second.id);

        let mut changed = first.clone();
        changed.body = "Ọpẹ́ ni fún Ọlọ́run.".into();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let saved = docs.update(changed).unwrap();
        assert_eq!(saved.body, "Ọpẹ́ ni fún Ọlọ́run.");
        assert_eq!(docs.list()[0].id, first.id);

        docs.delete(first.id);
        assert_eq!(docs.list().len(), 1);
        assert!(docs.update(first).is_none());
    }

    #[test]
    fn a_late_dictation_goes_to_the_end() {
        let mut docs = Documents::default();
        let mut doc = docs.create(DocKind::Draft, WriteIn::Spoken);
        doc.body = "Bisi walked home. It rained.\n".into();
        docs.update(doc.clone());
        let change = DocumentChange {
            title: Some("Rain".into()),
            insert: "She slept.".into(),
            replace: vec![talkam_core::Replacement { find: " It rained.".into(), with: String::new() }],
            heard: String::new(),
            languages: vec![],
        };
        assert!(docs.apply(doc.id, &change));
        let saved = docs.get(doc.id).unwrap();
        assert_eq!(saved.body, "Bisi walked home.\n\nShe slept.");
        assert_eq!(saved.title, "Rain");
        assert!(!docs.apply(99, &change));
    }
}
