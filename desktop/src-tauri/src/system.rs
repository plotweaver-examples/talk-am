//! Talking to the rest of the computer: which app is in front, the selected text, and
//! typing the result where the cursor is.

use arboard::{Clipboard, ImageData};
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::sleep;
use std::time::Duration;
use tauri::AppHandle;

/// Long enough for a slow app to read the clipboard before it is put back.
const PASTE_SETTLE: Duration = Duration::from_millis(500);
const COPY_SETTLE: Duration = Duration::from_millis(180);
const NOTHING_SELECTED: &str = "\u{2063}talk-am-nothing-selected\u{2063}";

#[cfg(target_os = "macos")]
const MODIFIER: Key = Key::Meta;
#[cfg(not(target_os = "macos"))]
const MODIFIER: Key = Key::Control;

/// The window in front, to check that text goes back where the person was talking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontWindow {
    id: String,
    process: u64,
    app: String,
}

impl FrontWindow {
    /// The app's name, or None for Talk Am itself.
    pub fn app(&self) -> Option<String> {
        (!self.app.is_empty() && self.app != "Talk Am" && self.app != "talk-am").then(|| self.app.clone())
    }
}

pub fn front_window() -> Option<FrontWindow> {
    active_win_pos_rs::get_active_window().ok().map(|w| FrontWindow { id: w.window_id, process: w.process_id, app: w.app_name })
}

/// Whether the person is still where they started. When the computer can't say, it is taken as yes.
pub fn still_in_front(started_in: Option<&FrontWindow>) -> bool {
    match (started_in, front_window()) {
        (Some(before), Some(now)) => before.id == now.id && before.process == now.process,
        _ => true,
    }
}

/// What was on the clipboard, so it can go back after Talk Am borrows it.
enum Borrowed {
    Files(Vec<PathBuf>),
    Image(ImageData<'static>),
    Rich { html: String, text: String },
    Text(String),
    Nothing,
}

impl Borrowed {
    fn from(clipboard: &mut Clipboard) -> Self {
        // Copied files also offer their names as text, and copied web pages can offer a picture
        // as well as words, so the order matters.
        if let Ok(files) = clipboard.get().file_list() {
            if !files.is_empty() {
                return Borrowed::Files(files);
            }
        }
        if let Ok(text) = clipboard.get_text() {
            return match clipboard.get().html() {
                Ok(html) if !html.trim().is_empty() => Borrowed::Rich { html, text },
                _ => Borrowed::Text(text),
            };
        }
        clipboard.get_image().map_or(Borrowed::Nothing, Borrowed::Image)
    }

    fn put_back(self, clipboard: &mut Clipboard) {
        let _ = match self {
            Borrowed::Files(files) => clipboard.set().file_list(&files),
            Borrowed::Image(image) => clipboard.set_image(image),
            Borrowed::Rich { html, text } => clipboard.set_html(html, Some(text)),
            Borrowed::Text(text) => clipboard.set_text(text),
            Borrowed::Nothing => clipboard.clear(),
        };
    }
}

/// Puts text on the clipboard for a moment, and asks clipboard history apps not to keep it.
fn lend(clipboard: &mut Clipboard, text: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let set = {
        use arboard::SetExtApple;
        clipboard.set().exclude_from_history()
    };
    #[cfg(windows)]
    let set = {
        use arboard::SetExtWindows;
        clipboard.set().exclude_from_history().exclude_from_cloud()
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let set = clipboard.set();
    set.text(text).map_err(|_| "Could not use the clipboard.".to_string())
}

/// Presses Cmd or Ctrl with a letter. macOS only lets the main thread look up which key types
/// a letter, so the key presses run there and this thread waits for them.
fn shortcut(app: &AppHandle, letter: char) -> Result<(), String> {
    let (done, wait) = mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = done.send(press(letter));
    })
    .map_err(|_| "Could not type the text.".to_string())?;
    wait.recv_timeout(Duration::from_secs(3)).map_err(|_| "Could not type the text.".to_string())?
}

const NO_TYPING: &str = "Talk Am needs permission to type. Allow it in your system settings.";

fn press(letter: char) -> Result<(), String> {
    let mut enigo = Enigo::new(&Settings::default()).map_err(|_| NO_TYPING.to_string())?;
    let fail = |_| NO_TYPING.to_string();
    // The shortcut's own keys may still be down; lift them so the app sees a clean Cmd+letter.
    for key in [Key::Alt, Key::Shift, Key::Control, Key::Meta] {
        let _ = enigo.key(key, Direction::Release);
    }
    enigo.key(MODIFIER, Direction::Press).map_err(fail)?;
    enigo.key(Key::Unicode(letter), Direction::Click).map_err(fail)?;
    enigo.key(MODIFIER, Direction::Release).map_err(fail)?;
    Ok(())
}

/// Copies the selection with the normal copy shortcut and reads it, then puts the clipboard
/// back the way it was.
pub fn selected_text(app: &AppHandle) -> Result<Option<String>, String> {
    let mut clipboard = Clipboard::new().map_err(|_| "Could not open the clipboard.")?;
    let before = Borrowed::from(&mut clipboard);
    lend(&mut clipboard, NOTHING_SELECTED)?;
    let copied = shortcut(app, 'c').map(|()| {
        sleep(COPY_SETTLE);
        clipboard.get_text().ok().filter(|t| t != NOTHING_SELECTED && !t.trim().is_empty())
    });
    before.put_back(&mut clipboard);
    copied
}

/// Pastes the text where the cursor is, then puts back whatever was on the clipboard: text,
/// a picture or files.
pub fn paste(app: &AppHandle, text: &str) -> Result<(), String> {
    let mut clipboard = Clipboard::new().map_err(|_| "Could not open the clipboard.")?;
    let before = Borrowed::from(&mut clipboard);
    lend(&mut clipboard, text)?;
    // If the keys can't be pressed, the text stays on the clipboard for the person to paste.
    shortcut(app, 'v')?;
    sleep(PASTE_SETTLE);
    // Something copied in the meantime is newer, so it stays.
    if clipboard.get_text().is_ok_and(|now| now == text) {
        before.put_back(&mut clipboard);
    }
    Ok(())
}

pub fn copy(text: &str) -> Result<(), String> {
    Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .map_err(|_| "Could not use the clipboard.".to_string())
}

#[cfg(target_os = "macos")]
pub fn can_type() -> bool {
    macos_accessibility_client::accessibility::application_is_trusted()
}

#[cfg(not(target_os = "macos"))]
pub fn can_type() -> bool {
    true
}

#[cfg(target_os = "macos")]
pub fn ask_to_type() {
    macos_accessibility_client::accessibility::application_is_trusted_with_prompt();
}

#[cfg(not(target_os = "macos"))]
pub fn ask_to_type() {}

/// Whether pressing the Fn (globe) key also does something in macOS, such as opening the emoji
/// picker. Holding Fn to talk works best with it set to Do Nothing.
#[cfg(target_os = "macos")]
pub fn globe_key_busy() -> bool {
    std::process::Command::new("defaults")
        .args(["read", "com.apple.HIToolbox", "AppleFnUsageType"])
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim() != "0")
        .unwrap_or(true)
}

#[cfg(not(target_os = "macos"))]
pub fn globe_key_busy() -> bool {
    false
}
