use crate::prompts::prompts;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    Casual,
    Polished,
    Technical,
    #[default]
    Plain,
    /// For the Write space: a journal entry, kept in the speaker's own words.
    Journal,
    /// For the Write space: a draft of a book, story, poem or article.
    Draft,
    /// For the Write space: lesson, sermon or meeting notes, with headings and points.
    Notes,
    /// For the Write space: a letter to someone.
    Letter,
}

impl Style {
    pub(crate) fn instruction(self) -> Option<&'static str> {
        let styles = &prompts().styles;
        match self {
            Style::Casual => Some(&styles.casual),
            Style::Polished => Some(&styles.polished),
            Style::Technical => Some(&styles.technical),
            Style::Plain => None,
            Style::Journal => Some(&styles.journal),
            Style::Draft => Some(&styles.draft),
            Style::Notes => Some(&styles.notes),
            Style::Letter => Some(&styles.letter),
        }
    }
}

/// A style the person set for one app, matched by name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppStyle {
    pub app: String,
    pub style: Style,
}

const CHAT: &[&str] = &[
    "whatsapp", "telegram", "slack", "discord", "messages", "signal", "teams", "messenger", "instagram", "facebook",
];
const WRITING: &[&str] = &["mail", "outlook", "spark", "superhuman", "notion", "word", "pages", "docs", "obsidian", "bear", "linear", "linkedin"];
const CODE: &[&str] = &["code", "cursor", "xcode", "terminal", "iterm", "warp", "zed", "intellij", "webstorm", "pycharm", "android studio", "windsurf", "ghostty"];

const BROWSERS: &[&str] = &["chrome", "safari", "firefox", "edge", "brave", "opera", "arc", "vivaldi", "chromium", "duckduckgo"];
/// Sites by the name their pages end with, as in "Inbox (3) - Gmail".
const SITES: &[(&str, &str)] = &[
    ("whatsapp", "WhatsApp"), ("whatsapp web", "WhatsApp"), ("whatsapp business", "WhatsApp"),
    ("telegram", "Telegram"), ("telegram web", "Telegram"), ("slack", "Slack"), ("discord", "Discord"),
    ("messenger", "Messenger"), ("facebook", "Facebook"), ("instagram", "Instagram"), ("microsoft teams", "Teams"),
    ("x", "X"), ("gmail", "Gmail"), ("outlook", "Outlook"), ("yahoo mail", "Yahoo Mail"), ("proton mail", "Proton Mail"),
    ("google docs", "Google Docs"), ("notion", "Notion"), ("linkedin", "LinkedIn"),
];

fn is_browser(app: &str) -> bool {
    let app = app.to_lowercase();
    BROWSERS.iter().any(|known| app.split(|c: char| !c.is_alphanumeric()).any(|word| word == *known))
}

/// The site a browser window is showing, from its title. Only a page that carries the site's
/// own name counts: an article about WhatsApp is not WhatsApp.
fn site(title: &str) -> Option<&'static str> {
    // Edge puts an invisible character in its name.
    let title: String = title.chars().filter(|c| !matches!(c, '\u{200b}'..='\u{200f}')).collect();
    let mut parts: Vec<&str> = vec![&title];
    for mark in [" - ", " – ", " — ", " | ", " / ", " • "] {
        parts = parts.into_iter().flat_map(|part| part.split(mark)).collect();
    }
    let named = |part: &str| {
        // "(3) WhatsApp" has three unread messages.
        let part = part.trim().trim_start_matches(|c: char| c == '(' || c == ')' || c == '•' || c == '+' || c.is_ascii_digit() || c.is_whitespace());
        SITES.iter().find(|(name, _)| part.eq_ignore_ascii_case(name)).map(|(_, site)| *site)
    };
    // Browsers add their own name at the end, some with a profile name before or after it.
    let own = parts.iter().rposition(|part| is_browser(part)).filter(|at| *at > 0);
    let edge = own.is_some_and(|at| parts[at].to_lowercase().contains("edge"));
    let page = &parts[..own.unwrap_or(parts.len())];
    let last = page.last().copied()?;
    named(last)
        .or_else(|| (edge && page.len() > 1).then(|| named(page[page.len() - 2])).flatten())
        // These two put their name first.
        .or_else(|| page.first().and_then(|first| named(first)).filter(|site| page.len() > 1 && matches!(*site, "Discord" | "Instagram") && !title.contains(" - ")))
        // Company mail on Gmail ends with "ada@shop.ng - Shop Mail".
        .or_else(|| (last.ends_with(" Mail") && page.len() > 1 && page[page.len() - 2].contains('@')).then_some("Gmail"))
}

/// Where the person is, as they would say it: "WhatsApp" for WhatsApp in a browser, or else
/// the app's own name.
pub fn place(app: &str, title: &str) -> String {
    is_browser(app).then(|| site(title)).flatten().map_or_else(|| app.to_owned(), str::to_owned)
}

/// Whether the person turned Talk Am off here. A name counts in the app's name and in the
/// window's title, so "GTBank" covers the bank's app and its website.
pub fn is_blocked(app: &str, title: &str, blocked: &[String]) -> bool {
    let (app, title) = (app.to_lowercase(), title.to_lowercase());
    blocked.iter().map(|name| name.trim().to_lowercase()).any(|name| !name.is_empty() && (app.contains(&name) || title.contains(&name)))
}

/// Picks how to write for the app in front. The person's own choices come first.
pub fn style_for_app(app: Option<&str>, overrides: &[AppStyle]) -> Style {
    let Some(app) = app else { return Style::Plain };
    let name = app.to_lowercase();
    if let Some(chosen) = overrides.iter().find(|o| name == o.app.to_lowercase()) {
        return chosen.style;
    }
    let has = |list: &[&str]| list.iter().any(|known| name.contains(known));
    if has(CODE) {
        Style::Technical
    } else if has(CHAT) || name == "x" {
        Style::Casual
    } else if has(WRITING) {
        Style::Polished
    } else {
        Style::Plain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_style_by_app() {
        assert_eq!(style_for_app(Some("WhatsApp"), &[]), Style::Casual);
        assert_eq!(style_for_app(Some("Microsoft Outlook"), &[]), Style::Polished);
        assert_eq!(style_for_app(Some("Visual Studio Code"), &[]), Style::Technical);
        assert_eq!(style_for_app(Some("Google Chrome"), &[]), Style::Plain);
        assert_eq!(style_for_app(None, &[]), Style::Plain);
    }

    #[test]
    fn knows_the_site_in_a_browser() {
        let chrome = |title: &str| place("Google Chrome", title);
        assert_eq!(chrome("(3) WhatsApp - Google Chrome"), "WhatsApp");
        assert_eq!(chrome("WhatsApp - Google Chrome – Shola (Work)"), "WhatsApp");
        assert_eq!(chrome("Inbox (12) - ada@gmail.com - Gmail - Google Chrome"), "Gmail");
        assert_eq!(chrome("Inbox - ada@shop.ng - Shop Mail"), "Gmail");
        assert_eq!(chrome("(2) Home / X"), "X");
        assert_eq!(chrome("Discord | #general | Buildathon"), "Discord");
        assert_eq!(place("Microsoft Edge", "WhatsApp - Personal - Microsoft\u{200b} Edge"), "WhatsApp");
        assert_eq!(place("Mozilla Firefox", "Price list - Google Docs — Mozilla Firefox"), "Google Docs");
        assert_eq!(place("Safari", "WhatsApp"), "WhatsApp");
        assert_eq!(style_for_app(Some("X"), &[]), Style::Casual);
        assert_eq!(style_for_app(Some("Gmail"), &[]), Style::Polished);
    }

    #[test]
    fn a_page_about_a_site_is_not_the_site() {
        assert_eq!(place("Google Chrome", "WhatsApp - Wikipedia"), "Google Chrome");
        assert_eq!(place("Google Chrome", "Discord - Wikipedia"), "Google Chrome");
        assert_eq!(place("Google Chrome", "How to use Gmail like a pro - Blog"), "Google Chrome");
        assert_eq!(place("Notes", "Shopping - Gmail"), "Notes", "only browsers have sites");
        assert_eq!(place("Google Chrome", ""), "Google Chrome");
        assert_eq!(place("Research Tool", "WhatsApp"), "Research Tool");
    }

    #[test]
    fn stays_out_of_blocked_apps_and_sites() {
        let blocked = vec!["GTBank".to_string(), " ".into()];
        assert!(is_blocked("GTBank", "", &blocked));
        assert!(is_blocked("Google Chrome", "GTBank | Internet Banking", &blocked));
        assert!(!is_blocked("Slack", "general", &blocked));
    }

    #[test]
    fn your_choice_wins() {
        let overrides = vec![AppStyle { app: "Slack".into(), style: Style::Polished }];
        assert_eq!(style_for_app(Some("slack"), &overrides), Style::Polished);
    }
}
