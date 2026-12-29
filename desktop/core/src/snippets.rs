use serde::{Deserialize, Serialize};

/// Saying the trigger on its own types the text, with no model involved.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Snippet {
    pub trigger: String,
    pub text: String,
    /// The text has bold, links or lists, written with a few marks: `**bold**`,
    /// `[words](https://…)` and lines that start with `- `. Without this, every character is
    /// typed exactly as it was saved, which is what an account number needs.
    #[serde(default)]
    pub rich: bool,
}

impl Snippet {
    /// What is typed where there is no formatting.
    pub fn plain(&self) -> String {
        if !self.rich {
            return self.text.clone();
        }
        parse(&self.text)
            .iter()
            .map(|line| {
                let text: String = line
                    .spans
                    .iter()
                    .map(|span| match span {
                        Span::Text(t) | Span::Bold(t) => t.clone(),
                        Span::Link { text, url } if text == url => url.clone(),
                        Span::Link { text, url } => format!("{text} ({url})"),
                    })
                    .collect();
                if line.item { format!("- {text}") } else { text }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The same text for apps that keep formatting, such as Gmail and Word.
    pub fn html(&self) -> Option<String> {
        if !self.rich {
            return None;
        }
        let mut out = String::new();
        let mut in_list = false;
        for line in parse(&self.text) {
            if line.item != in_list {
                out.push_str(if line.item { "<ul>" } else { "</ul>" });
                in_list = line.item;
            }
            let text: String = line
                .spans
                .iter()
                .map(|span| match span {
                    Span::Text(t) => escape(t),
                    Span::Bold(t) => format!("<strong>{}</strong>", escape(t)),
                    Span::Link { text, url } => format!("<a href=\"{}\">{}</a>", escape(url), escape(text)),
                })
                .collect();
            match (line.item, text.is_empty()) {
                (true, _) => out.push_str(&format!("<li>{text}</li>")),
                (false, true) => out.push_str("<div><br></div>"),
                (false, false) => out.push_str(&format!("<div>{text}</div>")),
            }
        }
        if in_list {
            out.push_str("</ul>");
        }
        Some(out)
    }
}

enum Span {
    Text(String),
    Bold(String),
    Link { text: String, url: String },
}

struct Line {
    item: bool,
    spans: Vec<Span>,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn safe_link(url: &str) -> bool {
    ["https://", "http://", "mailto:", "tel:"].iter().any(|start| url.starts_with(start)) && !url.contains(char::is_whitespace)
}

fn parse(text: &str) -> Vec<Line> {
    text.lines()
        .map(|line| {
            let (item, rest) = line.strip_prefix("- ").map_or((false, line), |rest| (true, rest));
            Line { item, spans: spans(rest) }
        })
        .collect()
}

/// Marks that don't close, or links that aren't links, stay as they were typed.
fn spans(line: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut plain = String::new();
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let found = if let Some(after) = rest.strip_prefix("**") {
            after.find("**").filter(|end| *end > 0).map(|end| (Span::Bold(after[..end].to_owned()), end + 4))
        } else if c == '[' {
            rest.find("](").and_then(|middle| {
                let url = &rest[middle + 2..];
                let end = url.find(')')?;
                (middle > 1 && safe_link(&url[..end]))
                    .then(|| (Span::Link { text: rest[1..middle].to_owned(), url: url[..end].to_owned() }, middle + 2 + end + 1))
            })
        } else {
            None
        };
        match found {
            Some((span, length)) => {
                if !plain.is_empty() {
                    out.push(Span::Text(std::mem::take(&mut plain)));
                }
                out.push(span);
                rest = &rest[length..];
            }
            None => {
                plain.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    if !plain.is_empty() {
        out.push(Span::Text(plain));
    }
    out
}

fn normalize(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_alphanumeric() { c.to_lowercase().next().unwrap_or(c) } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn match_snippet<'a>(spoken: &str, snippets: &'a [Snippet]) -> Option<&'a Snippet> {
    let said = normalize(spoken);
    if said.is_empty() {
        return None;
    }
    snippets.iter().find(|s| {
        let trigger = normalize(&s.trigger);
        !trigger.is_empty() && (said == trigger || said == format!("insert {trigger}"))
    })
}

/// A command the person named once, to run with a shortcut or by saying its name.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedCommand {
    pub name: String,
    pub instruction: String,
    /// A global shortcut such as "Alt+Shift+F", or empty for voice only.
    #[serde(default)]
    pub shortcut: String,
}

/// The saved command whose name was said on its own.
pub fn match_command<'a>(spoken: &str, saved: &'a [SavedCommand]) -> Option<&'a SavedCommand> {
    let said = normalize(spoken);
    saved.iter().find(|c| !said.is_empty() && normalize(&c.name) == said)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rich(text: &str) -> Snippet {
        Snippet { trigger: "x".into(), text: text.into(), rich: true }
    }

    #[test]
    fn matches_ignoring_case_and_punctuation() {
        let snippets = vec![Snippet { trigger: "My account details".into(), text: "GTBank 0123".into(), rich: false }];
        assert_eq!(match_snippet("my account details.", &snippets).map(|s| s.text.as_str()), Some("GTBank 0123"));
        assert!(match_snippet("Insert my account details", &snippets).is_some());
        assert!(match_snippet("send my account details to Ada", &snippets).is_none());
    }

    #[test]
    fn a_plain_snippet_is_typed_exactly() {
        let text = "0123456789 * GTBank **\n- 12, [Allen] Avenue  ";
        let snippet = Snippet { trigger: "x".into(), text: text.into(), rich: false };
        assert_eq!(snippet.plain(), text);
        assert_eq!(snippet.html(), None);
    }

    #[test]
    fn a_rich_snippet_has_bold_links_and_lists() {
        let snippet = rich("Pay **GTBank** at [our page](https://a.ng/?x=1&y=2)\n\n- One\n- **Two**\nThanks");
        assert_eq!(
            snippet.html().unwrap(),
            "<div>Pay <strong>GTBank</strong> at <a href=\"https://a.ng/?x=1&amp;y=2\">our page</a></div><div><br></div>\
             <ul><li>One</li><li><strong>Two</strong></li></ul><div>Thanks</div>"
        );
        assert_eq!(snippet.plain(), "Pay GTBank at our page (https://a.ng/?x=1&y=2)\n\n- One\n- Two\nThanks");
    }

    #[test]
    fn loose_marks_and_unsafe_links_stay_as_text() {
        let snippet = rich("2 ** 3 <b> [x](javascript:alert) [ọ");
        assert_eq!(snippet.plain(), "2 ** 3 <b> [x](javascript:alert) [ọ");
        assert_eq!(snippet.html().unwrap(), "<div>2 ** 3 &lt;b&gt; [x](javascript:alert) [ọ</div>");
    }

    #[test]
    fn a_saved_command_runs_by_name() {
        let saved = vec![SavedCommand { name: "Make it formal".into(), instruction: "Rewrite this formally.".into(), shortcut: String::new() }];
        assert!(match_command("make it formal.", &saved).is_some());
        assert!(match_command("make it formal and short", &saved).is_none());
        assert!(match_command("", &saved).is_none());
    }

    #[test]
    fn reads_snippets_from_older_versions() {
        let snippet: Snippet = serde_json::from_str(r#"{"trigger":"a","text":"b"}"#).unwrap();
        assert!(!snippet.rich);
    }
}
