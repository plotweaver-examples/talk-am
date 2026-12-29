//! Talking to the rest of the computer: which app is in front, the selected text, and
//! typing the result where the cursor is.

use arboard::{Clipboard, ImageData};
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::sleep;
use std::time::Duration;
use talkam_core::{is_blocked, place};
use tauri::AppHandle;
use unicode_segmentation::UnicodeSegmentation;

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
    /// Used to tell which site a browser shows. It is never saved.
    title: String,
}

impl FrontWindow {
    /// The app's name, or the site's when it is a browser. None for Talk Am itself.
    pub fn app(&self) -> Option<String> {
        (!self.app.is_empty() && !self.is_ours()).then(|| place(&self.app, &self.title))
    }

    fn is_ours(&self) -> bool {
        self.app == "Talk Am" || self.app == "talk-am"
    }

    /// Whether the person turned Talk Am off in this app or on this site.
    pub fn is_blocked(&self, blocked: &[String]) -> bool {
        !self.is_ours() && is_blocked(&self.app, &self.title, blocked)
    }
}

pub fn front_window() -> Option<FrontWindow> {
    active_win_pos_rs::get_active_window()
        .ok()
        .map(|w| FrontWindow { id: w.window_id, process: w.process_id, app: w.app_name, title: w.title })
}

/// The window in front, with its title. macOS gives titles only to apps that may read the
/// screen, so there the title is asked for through the Accessibility permission Talk Am has.
pub fn front_window_with_title() -> Option<FrontWindow> {
    let mut window = front_window()?;
    if window.title.is_empty() {
        window.title = window_title(window.process).unwrap_or_default();
    }
    Some(window)
}

#[cfg(target_os = "macos")]
fn window_title(process: u64) -> Option<String> {
    use core_foundation::base::{CFRelease, CFType, CFTypeRef, TCFType};
    use core_foundation::string::{CFString, CFStringRef};

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateApplication(process: i32) -> CFTypeRef;
        fn AXUIElementCopyAttributeValue(element: CFTypeRef, attribute: CFStringRef, value: *mut CFTypeRef) -> i32;
        fn AXUIElementSetMessagingTimeout(element: CFTypeRef, seconds: f32) -> i32;
    }

    /// An app that is stuck must not hold up the recording.
    const WAIT_SECONDS: f32 = 0.15;

    // SAFETY: every reference comes from a Create or Copy call and is released exactly once,
    // by CFRelease or by the CFType that takes it over.
    unsafe {
        let copy = |element: CFTypeRef, name: &'static str| {
            let mut value: CFTypeRef = std::ptr::null();
            let found = AXUIElementCopyAttributeValue(element, CFString::from_static_string(name).as_concrete_TypeRef(), &mut value);
            (found == 0 && !value.is_null()).then_some(value)
        };
        let app = AXUIElementCreateApplication(i32::try_from(process).ok()?);
        if app.is_null() {
            return None;
        }
        AXUIElementSetMessagingTimeout(app, WAIT_SECONDS);
        let window = copy(app, "AXFocusedWindow");
        CFRelease(app);
        let window = window?;
        AXUIElementSetMessagingTimeout(window, WAIT_SECONDS);
        let title = copy(window, "AXTitle");
        CFRelease(window);
        CFType::wrap_under_create_rule(title?).downcast::<CFString>().map(|title| title.to_string())
    }
}

#[cfg(not(target_os = "macos"))]
fn window_title(_process: u64) -> Option<String> {
    None
}

/// Gives the front back to the app the person is talking in. Only a Mac needs it: Windows
/// never lets the pill take the front.
#[cfg(target_os = "macos")]
pub fn bring_to_front(window: &FrontWindow) {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
    let Ok(process) = i32::try_from(window.process) else { return };
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(process) {
        app.activateWithOptions(NSApplicationActivationOptions::empty());
    }
}

#[cfg(not(target_os = "macos"))]
pub fn bring_to_front(_window: &FrontWindow) {}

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
fn lend(clipboard: &mut Clipboard, text: &str, html: Option<&str>) -> Result<(), String> {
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
    match html {
        Some(html) => set.html(html, Some(text)),
        None => set.text(text),
    }
    .map_err(|_| "Could not use the clipboard.".to_string())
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

/// How long to wait for the person to let go of the shortcut's keys.
const KEYS_UP_WITHIN: Duration = Duration::from_millis(1500);

/// Waits until no Shift, Option, Command, Control or Fn is held down. The system adds keys that
/// are held to the ones Talk Am presses, so "copy" would become another shortcut and a step
/// back would become a whole word. Returns false when they are still down.
fn keys_are_up() -> bool {
    const LOOK_EVERY: Duration = Duration::from_millis(15);
    let started = std::time::Instant::now();
    while modifier_held() {
        if started.elapsed() > KEYS_UP_WITHIN {
            return false;
        }
        sleep(LOOK_EVERY);
    }
    true
}

#[cfg(target_os = "macos")]
fn modifier_held() -> bool {
    use core_graphics::event::CGEventFlags;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn CGEventSourceFlagsState(state: i32) -> u64;
    }
    /// The real keyboard, without the keys that apps press.
    const HARDWARE: i32 = 1;
    let held = CGEventFlags::CGEventFlagShift
        | CGEventFlags::CGEventFlagAlternate
        | CGEventFlags::CGEventFlagCommand
        | CGEventFlags::CGEventFlagControl
        | CGEventFlags::CGEventFlagSecondaryFn;
    // SAFETY: takes a plain number and returns one.
    unsafe { CGEventSourceFlagsState(HARDWARE) & held.bits() != 0 }
}

#[cfg(windows)]
fn modifier_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
    // SAFETY: takes a plain number and returns one. The top bit means the key is down.
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|key| unsafe { GetAsyncKeyState(i32::from(*key)) } < 0)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn modifier_held() -> bool {
    false
}

/// Copies the selection with the normal copy shortcut and reads it, then puts the clipboard
/// back the way it was.
pub fn selected_text(app: &AppHandle) -> Result<Option<String>, String> {
    keys_are_up();
    let mut clipboard = Clipboard::new().map_err(|_| "Could not open the clipboard.")?;
    let before = Borrowed::from(&mut clipboard);
    lend(&mut clipboard, NOTHING_SELECTED, None)?;
    let copied = shortcut(app, 'c').map(|()| {
        sleep(COPY_SETTLE);
        clipboard.get_text().ok().filter(|t| t != NOTHING_SELECTED && !t.trim().is_empty())
    });
    before.put_back(&mut clipboard);
    copied
}

/// Pastes the text where the cursor is, then puts back whatever was on the clipboard: text,
/// a picture or files. Apps that keep formatting take `html` when there is any.
pub fn paste(app: &AppHandle, text: &str, html: Option<&str>) -> Result<(), String> {
    keys_are_up();
    let mut clipboard = Clipboard::new().map_err(|_| "Could not open the clipboard.")?;
    let before = Borrowed::from(&mut clipboard);
    lend(&mut clipboard, text, html)?;
    // If the keys can't be pressed, the text stays on the clipboard for the person to paste.
    shortcut(app, 'v')?;
    sleep(PASTE_SETTLE);
    // Something copied in the meantime is newer, so it stays.
    if clipboard.get_text().is_ok_and(|now| now == text) {
        before.put_back(&mut clipboard);
    }
    Ok(())
}

/// Selecting back over more than this takes too long to watch.
const LONGEST_SWAP: usize = 1500;

/// Swaps text that was just typed for other text. It selects back over it and reads the
/// selection first, so nothing is replaced unless it is exactly what Talk Am typed. Returns
/// false, with everything left as it was, when it isn't.
pub fn replace_typed(app: &AppHandle, typed: &str, new: &str) -> Result<bool, String> {
    let typed = same_lines(typed);
    let steps = typed.graphemes(true).count();
    if steps == 0 || steps > LONGEST_SWAP {
        return Ok(false);
    }
    if !keys_are_up() {
        return Err("Press the keys and let go, and I'll swap it.".into());
    }
    select_back(steps)?;
    sleep(COPY_SETTLE);
    let selected = selected_text(app)?.map(|s| same_lines(&s));
    if selected.as_deref() != Some(typed.as_str()) {
        // Lengths only: the words themselves are never printed.
        #[cfg(debug_assertions)]
        eprintln!("swap: looked for {steps} characters, selected {}", selected.map_or(0, |s| s.graphemes(true).count()));
        let mut enigo = quick_keys()?;
        let _ = enigo.key(Key::RightArrow, Direction::Click);
        return Ok(false);
    }
    paste(app, new, None).map(|()| true)
}

/// Apps give line ends and hard spaces back in their own way.
fn same_lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace(['\r', '\u{2028}'], "\n").replace('\u{a0}', " ")
}

/// Keys pressed quickly one after another. Letters need the main thread on a Mac, but these don't.
fn quick_keys() -> Result<Enigo, String> {
    Enigo::new(&Settings { mac_delay: 2, linux_delay: 1, ..Settings::default() }).map_err(|_| NO_TYPING.to_string())
}

/// Each step says for itself that Shift is held, and nothing else, so it can't pick up another
/// key from the keyboard.
#[cfg(target_os = "macos")]
fn select_back(steps: usize) -> Result<(), String> {
    use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation, KeyCode};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    const BETWEEN: Duration = Duration::from_millis(2);

    let source = CGEventSource::new(CGEventSourceStateID::Private).map_err(|_| NO_TYPING.to_string())?;
    for _ in 0..steps {
        for down in [true, false] {
            let event = CGEvent::new_keyboard_event(source.clone(), KeyCode::LEFT_ARROW, down).map_err(|_| NO_TYPING.to_string())?;
            let others = CGEventFlags::CGEventFlagAlternate | CGEventFlags::CGEventFlagCommand | CGEventFlags::CGEventFlagControl;
            event.set_flags((event.get_flags() - others) | CGEventFlags::CGEventFlagShift);
            event.post(CGEventTapLocation::HID);
            sleep(BETWEEN);
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn select_back(steps: usize) -> Result<(), String> {
    let mut enigo = quick_keys()?;
    let fail = |_| NO_TYPING.to_string();
    for key in [Key::Alt, Key::Shift, Key::Control, Key::Meta] {
        let _ = enigo.key(key, Direction::Release);
    }
    enigo.key(Key::Shift, Direction::Press).map_err(fail)?;
    let pressed = (0..steps).try_for_each(|_| enigo.key(Key::LeftArrow, Direction::Click));
    // Shift must come up again whatever happened.
    enigo.key(Key::Shift, Direction::Release).map_err(fail)?;
    pressed.map_err(fail)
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
