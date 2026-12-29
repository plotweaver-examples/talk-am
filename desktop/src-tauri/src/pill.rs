//! The pill that shows while Talk Am listens and writes: where it sits, and which parts of its
//! see-through window take clicks.

use crate::state::AppState;
use crate::system;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};

/// Space between the pill and the edge of the screen.
const GAP: f64 = 24.0;
/// More at the bottom, to stay clear of the Dock and of chat boxes.
const BOTTOM_GAP: f64 = 72.0;
const LOOK_EVERY: Duration = Duration::from_millis(40);
const DRAG_EVERY: Duration = Duration::from_millis(12);

/// Where the pill lives. Dragging it picks the nearest of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    TopLeft,
    Top,
    TopRight,
    BottomLeft,
    #[default]
    Bottom,
    BottomRight,
}

impl Place {
    /// -1 for left or top, 0 for the middle, 1 for right or bottom.
    fn sides(self) -> (i8, i8) {
        match self {
            Place::TopLeft => (-1, -1),
            Place::Top => (0, -1),
            Place::TopRight => (1, -1),
            Place::BottomLeft => (-1, 1),
            Place::Bottom => (0, 1),
            Place::BottomRight => (1, 1),
        }
    }

    /// The place nearest to a point given as a share of the screen, 0 to 1 each way.
    fn nearest(x: f64, y: f64) -> Self {
        match (x < 1.0 / 3.0, x > 2.0 / 3.0, y < 0.5) {
            (true, _, true) => Place::TopLeft,
            (_, true, true) => Place::TopRight,
            (_, _, true) => Place::Top,
            (true, _, false) => Place::BottomLeft,
            (_, true, false) => Place::BottomRight,
            _ => Place::Bottom,
        }
    }

    /// The top left corner of a window of this size in a screen area.
    fn corner(self, area: (i32, i32, u32, u32), size: (u32, u32), scale: f64) -> (i32, i32) {
        let (x, y, width, height) = area;
        let (gap, bottom) = ((GAP * scale) as i32, (BOTTOM_GAP * scale) as i32);
        let (across, down) = self.sides();
        let (room_x, room_y) = (width as i32 - size.0 as i32, height as i32 - size.1 as i32);
        let left = match across {
            -1 => gap,
            0 => room_x / 2,
            _ => room_x - gap,
        };
        (x + left, y + if down < 0 { gap } else { room_y - bottom })
    }
}

/// The part of the window that is drawn, in the window's own points.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Area {
    fn holds(self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.width && y >= self.y && y <= self.y + self.height
    }
}

#[derive(Default)]
pub struct Pill {
    areas: Mutex<Vec<Area>>,
    watching: AtomicBool,
    dragging: AtomicBool,
}

impl Pill {
    /// The window says which parts of it can be clicked.
    pub fn set_areas(&self, areas: Vec<Area>) {
        *self.areas.lock().unwrap() = areas;
    }
}

fn overlay(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("overlay")
}

/// Puts the pill in its place on the screen the pointer is on.
fn position(app: &AppHandle) {
    let Some(window) = overlay(app) else { return };
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let (Some(monitor), Ok(size)) = (monitor, window.outer_size()) else { return };
    let area = monitor.work_area();
    let place = app.state::<AppState>().settings().pill;
    let (x, y) = place.corner(
        (area.position.x, area.position.y, area.size.width, area.size.height),
        (size.width, size.height),
        monitor.scale_factor(),
    );
    let _ = window.set_position(PhysicalPosition::new(x, y));
    let _ = app.emit_to("overlay", "place", place);
}

pub fn show(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !state.pill.dragging.load(Ordering::Relaxed) {
        position(app);
    }
    if let Some(window) = overlay(app) {
        // Some systems only know a window's real size once it has been shown.
        let before = window.outer_size().ok();
        let _ = window.show();
        if window.outer_size().ok() != before {
            position(app);
        }
    }
    watch(app);
}

pub fn hide(app: &AppHandle) {
    app.state::<AppState>().pill.dragging.store(false, Ordering::Relaxed);
    if let Some(window) = overlay(app) {
        let _ = window.hide();
    }
}

/// Clicks around the pill belong to the app underneath, so the window only takes them while
/// the pointer is on something that is drawn. Runs for as long as the pill shows.
fn watch(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.pill.watching.swap(true, Ordering::Relaxed) {
        return;
    }
    let app = app.clone();
    let run = move || {
        let state = app.state::<AppState>();
        let mut clickable = false;
        while let Some(window) = overlay(&app).filter(|w| w.is_visible().unwrap_or(false)) {
            if !state.pill.dragging.load(Ordering::Relaxed) {
                let over = pointer_in(&app, &window).is_some_and(|(x, y)| state.pill.areas.lock().unwrap().iter().any(|a| a.holds(x, y)));
                if over != clickable {
                    clickable = over;
                    let _ = window.set_ignore_cursor_events(!over);
                }
            }
            std::thread::sleep(LOOK_EVERY);
        }
        if let Some(window) = overlay(&app).filter(|_| clickable) {
            let _ = window.set_ignore_cursor_events(true);
        }
        state.pill.watching.store(false, Ordering::Relaxed);
        // Shown again just as this was ending.
        if overlay(&app).is_some_and(|w| w.is_visible().unwrap_or(false)) {
            watch(&app);
        }
    };
    std::thread::Builder::new().name("talk-am-pill".into()).spawn(run).ok();
}

/// Where the pointer is inside the window, in the window's own points.
fn pointer_in(app: &AppHandle, window: &WebviewWindow) -> Option<(f64, f64)> {
    let pointer = app.cursor_position().ok()?;
    let corner = window.outer_position().ok()?;
    let scale = window.scale_factor().ok()?;
    Some(((pointer.x - corner.x as f64) / scale, (pointer.y - corner.y as f64) / scale))
}

/// Moves the pill with the pointer until `drop_here`.
pub fn drag(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.pill.dragging.swap(true, Ordering::Relaxed) {
        return;
    }
    let app = app.clone();
    let run = move || {
        let state = app.state::<AppState>();
        let Some(window) = overlay(&app) else { return };
        let (Ok(start), Ok(corner)) = (app.cursor_position(), window.outer_position()) else {
            return state.pill.dragging.store(false, Ordering::Relaxed);
        };
        while state.pill.dragging.load(Ordering::Relaxed) {
            if let Ok(now) = app.cursor_position() {
                let _ = window.set_position(PhysicalPosition::new(corner.x + (now.x - start.x) as i32, corner.y + (now.y - start.y) as i32));
            }
            std::thread::sleep(DRAG_EVERY);
        }
    };
    std::thread::Builder::new().name("talk-am-drag".into()).spawn(run).ok();
}

/// The person let go: the pill goes to the nearest place and stays there from now on.
pub fn drop_here(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !state.pill.dragging.swap(false, Ordering::Relaxed) {
        return;
    }
    let pointer = app.cursor_position().ok();
    let monitor = pointer.and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten());
    if let (Some(pointer), Some(monitor)) = (pointer, monitor) {
        let area = monitor.work_area();
        let share = |at: f64, from: i32, length: u32| (at - from as f64) / length.max(1) as f64;
        let mut settings = state.settings();
        settings.pill = Place::nearest(share(pointer.x, area.position.x, area.size.width), share(pointer.y, area.position.y, area.size.height));
        if state.save_settings(settings.clone()).is_ok() {
            let _ = app.emit("settings", settings);
        }
    }
    // Lets the drag's last move finish before the pill jumps to its place.
    std::thread::sleep(DRAG_EVERY * 3);
    position(app);
    give_back(app);
}

/// Clicking the pill can bring Talk Am to the front on a Mac. The app the person was talking
/// in gets its place back, or the text would have nowhere to go.
pub fn give_back(app: &AppHandle) {
    if let Some(window) = app.state::<AppState>().talking_in() {
        system::bring_to_front(&window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_goes_to_the_nearest_place() {
        assert_eq!(Place::nearest(0.05, 0.1), Place::TopLeft);
        assert_eq!(Place::nearest(0.5, 0.1), Place::Top);
        assert_eq!(Place::nearest(0.95, 0.9), Place::BottomRight);
        assert_eq!(Place::nearest(0.45, 0.8), Place::Bottom);
        assert_eq!(Place::nearest(-0.2, 1.4), Place::BottomLeft);
    }

    #[test]
    fn every_place_is_inside_the_screen() {
        let area = (100, 30, 1440, 870);
        let size = (560, 220);
        for place in [Place::TopLeft, Place::Top, Place::TopRight, Place::BottomLeft, Place::Bottom, Place::BottomRight] {
            let (x, y) = place.corner(area, size, 1.0);
            assert!(x >= 100 && x + 560 <= 1540, "{place:?} {x}");
            assert!(y >= 30 && y + 220 <= 900, "{place:?} {y}");
        }
    }

    #[test]
    fn only_what_is_drawn_takes_clicks() {
        let pill = Area { x: 100.0, y: 150.0, width: 200.0, height: 52.0 };
        assert!(pill.holds(100.0, 150.0) && pill.holds(299.0, 201.0));
        assert!(!pill.holds(99.0, 160.0) && !pill.holds(150.0, 203.0));
    }
}
