#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop;
mod native;
mod panel_model;
mod theme;
mod wallpaper;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Duration;

use slint::{
    CloseRequestResponse, ComponentHandle, Image, Model, ModelRc, PhysicalPosition, PhysicalSize,
    Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel,
};

use panel_model::{Move, Visibility, matches_query, move_selection};
use theme::Theme;

slint::include_modules!();

thread_local! {
    static APPLICATION: RefCell<Weak<Application>> = const { RefCell::new(Weak::new()) };
}

#[derive(Default)]
struct Session {
    visibility: Visibility,
    entries: Vec<DesktopTile>,
    visible_indices: Vec<usize>,
    generation: u64,
    request_serial: u64,
    open_request: Option<u64>,
}

impl Session {
    fn begin_refresh(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.open_request = None;
        self.entries.clear();
        self.generation
    }
}

struct Application {
    panel: Panel,
    session: RefCell<Session>,
    tiles: Rc<VecModel<DesktopTile>>,
    shell: Sender<desktop::Command>,
    wallpaper: Sender<wallpaper::Request>,
    wallpaper_timer: Timer,
    theme: RefCell<ThemeState>,
    theme_path: Option<PathBuf>,
}

#[derive(Default)]
struct ThemeState {
    mode: Theme,
    wallpaper: Arc<wallpaper::Appearance>,
    wallpaper_generation: u64,
    screen_point: Option<(i32, i32)>,
}

impl Application {
    fn setup(
        panel: Panel,
        shell: Sender<desktop::Command>,
        wallpaper: Sender<wallpaper::Request>,
    ) -> Rc<Self> {
        let tiles = Rc::new(VecModel::default());
        panel.set_tiles(ModelRc::from(tiles.clone()));
        let theme_path = theme::settings_path();
        let mode = Theme::load(theme_path.as_deref());
        panel.set_colors(mode.colors(theme::Sample::default()));
        panel.set_theme_index(mode.index());
        panel.set_surface_grain(theme::surface_grain());
        let application = Rc::new(Self {
            panel,
            session: RefCell::default(),
            tiles,
            shell,
            wallpaper,
            wallpaper_timer: Timer::default(),
            theme: RefCell::new(ThemeState {
                mode,
                ..Default::default()
            }),
            theme_path,
        });
        APPLICATION.with_borrow_mut(|current| *current = Rc::downgrade(&application));

        application
            .panel
            .on_dismiss(|| with_application(Self::hide));
        application
            .panel
            .on_retry(|| with_application(Self::refresh));
        application
            .panel
            .on_search_changed(|| with_application(Self::filter_tiles));
        application
            .panel
            .on_activate(|index| with_application(|app| app.activate(index)));
        application
            .panel
            .on_navigate(|direction| with_application(|app| app.navigate(direction)));
        application
            .panel
            .on_theme_changed(|index| with_application(|app| app.choose_theme(index)));
        application.panel.window().on_close_requested(|| {
            with_application(Self::hide);
            CloseRequestResponse::KeepWindowShown
        });
        application
    }

    fn choose_theme(&self, index: i32) {
        let Some(&mode) = usize::try_from(index)
            .ok()
            .and_then(|index| Theme::ALL.get(index))
        else {
            return;
        };
        let mut state = self.theme.borrow_mut();
        if state.mode == mode {
            return;
        }
        state.mode = mode;
        self.panel.set_colors(mode.colors(state.wallpaper.sample));
        drop(state);
        if let Some(path) = &self.theme_path
            && let Err(error) = mode.save(path)
        {
            eprintln!("Saving Desktop Panel theme: {error}");
            self.panel.set_message("บันทึกธีมไว้ใช้ครั้งหน้าไม่สำเร็จ".into());
        }
    }

    fn refresh_wallpaper(&self) {
        let mut theme = self.theme.borrow_mut();
        theme.wallpaper_generation = theme.wallpaper_generation.wrapping_add(1);
        let _ = self.wallpaper.send(wallpaper::Request {
            generation: theme.wallpaper_generation,
            screen_point: theme.screen_point,
        });
    }

    fn wallpaper_event(&self, generation: u64, appearance: Arc<wallpaper::Appearance>) {
        let mut theme = self.theme.borrow_mut();
        if theme.wallpaper_generation != generation || Arc::ptr_eq(&theme.wallpaper, &appearance) {
            return;
        }
        if let Some(frosted) = &appearance.frosted {
            let buffer = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                frosted.as_raw(),
                frosted.width(),
                frosted.height(),
            );
            self.panel.set_frosted_wallpaper(Image::from_rgb8(buffer));
        } else {
            self.panel.set_frosted_wallpaper(Image::default());
        }
        self.panel.set_has_wallpaper(appearance.frosted.is_some());
        self.panel.set_colors(theme.mode.colors(appearance.sample));
        theme.wallpaper = appearance;
    }

    fn show(&self) {
        let (was_expanded, was_shown) = {
            let mut state = self.session.borrow_mut();
            let previous = (state.visibility.expanded, state.visibility.window_shown);
            state.visibility.open();
            previous
        };
        let bounds = native::pointer_panel_rect();
        self.theme.borrow_mut().screen_point =
            bounds.map(|bounds| (bounds.x + bounds.width / 2, bounds.y + bounds.height / 2));
        self.refresh_wallpaper();
        if was_expanded {
            native::present(self.panel.window(), bounds);
            self.panel.invoke_focus_search();
            return;
        }

        let window = self.panel.window();
        if !was_shown {
            if let Some(bounds) = bounds {
                window.set_size(PhysicalSize::new(bounds.width as u32, bounds.height as u32));
                window.set_position(PhysicalPosition::new(bounds.x, bounds.y));
            }
            if let Err(error) = self.panel.show() {
                let mut session = self.session.borrow_mut();
                if let Some(token) = session.visibility.close() {
                    session.visibility.finish_hide(token);
                }
                drop(session);
                native::startup_error(&format!("เปิดแผง Desktop ไม่สำเร็จ\n{error}"));
                return;
            }
        }
        native::present(window, bounds);
        self.panel.set_query("".into());
        self.panel.invoke_focus_search();
        self.refresh();
        self.wallpaper_timer
            .start(TimerMode::Repeated, Duration::from_secs(5), || {
                with_application(Self::refresh_wallpaper);
            });

        // Let winit present a transparent frame before the first spring transition.
        if was_shown || !native::animations_enabled() {
            self.panel.set_expanded(true);
        } else {
            Timer::single_shot(Duration::from_millis(16), move || {
                with_application(|app| {
                    if app.session.borrow().visibility.expanded {
                        app.panel.set_expanded(true);
                        native::present(app.panel.window(), None);
                    }
                });
            });
        }
    }

    fn hide(&self) {
        let sequence = {
            let mut session = self.session.borrow_mut();
            let sequence = session.visibility.close();
            if sequence.is_some() {
                session.open_request = None;
            }
            sequence
        };
        let Some(sequence) = sequence else {
            return;
        };
        self.wallpaper_timer.stop();
        self.panel.set_launching(false);
        self.panel.set_expanded(false);
        if native::animations_enabled() {
            Timer::single_shot(Duration::from_millis(240), move || {
                with_application(|app| app.finish_hide(sequence));
            });
        } else {
            self.finish_hide(sequence);
        }
    }

    fn finish_hide(&self, sequence: u64) {
        let should_hide = self.session.borrow_mut().visibility.finish_hide(sequence);
        if should_hide {
            let _ = self.panel.hide();
        }
    }

    fn toggle(&self) {
        let expanded = self.session.borrow().visibility.expanded;
        if expanded {
            self.hide();
        } else {
            self.show();
        }
    }

    fn refresh(&self) {
        let generation = self.session.borrow_mut().begin_refresh();
        self.panel.set_message("".into());
        self.panel.set_launching(false);
        self.panel.set_load_failed(false);
        self.panel.set_loading(true);
        self.panel.set_total(0);
        self.filter_tiles();
        if self
            .shell
            .send(desktop::Command::Refresh(generation))
            .is_err()
        {
            self.desktop_error("ติดต่อ Windows Shell ไม่สำเร็จ");
        }
    }

    fn desktop_error(&self, detail: &str) {
        eprintln!("Desktop view: {detail}");
        self.panel.set_loading(false);
        self.panel.set_load_failed(true);
    }

    fn filter_tiles(&self) {
        let query = self.panel.get_query();
        let mut session = self.session.borrow_mut();
        session.visible_indices = session
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| {
                matches_query(entry.name.as_str(), query.as_str()).then_some(i)
            })
            .collect();
        let rows: Vec<_> = session
            .visible_indices
            .iter()
            .map(|&i| session.entries[i].clone())
            .collect();
        drop(session);
        self.panel.set_selected(-1);
        self.panel.invoke_reset_scroll();
        self.tiles.set_vec(rows);
    }

    fn navigate(&self, direction: i32) {
        let movement = match direction {
            0 => Move::Left,
            1 => Move::Right,
            2 => Move::Up,
            3 => Move::Down,
            _ => return,
        };
        let selected = usize::try_from(self.panel.get_selected()).ok();
        let columns = self.panel.get_columns().max(1) as usize;
        self.panel.set_selected(
            move_selection(selected, movement, self.tiles.row_count(), columns)
                .map_or(-1, |index| index as i32),
        );
    }

    fn activate(&self, visible_index: i32) {
        let Ok(visible_index) = usize::try_from(visible_index) else {
            return;
        };
        let mut session = self.session.borrow_mut();
        if session.open_request.is_some() || !session.visibility.expanded {
            return;
        }
        let Some(&index) = session.visible_indices.get(visible_index) else {
            return;
        };
        session.request_serial = session.request_serial.wrapping_add(1);
        let (request, generation) = (session.request_serial, session.generation);
        if self
            .shell
            .send(desktop::Command::Open {
                generation,
                index,
                request,
            })
            .is_err()
        {
            self.panel.set_message("ติดต่อ Windows Shell ไม่สำเร็จ".into());
            return;
        }
        session.open_request = Some(request);
        self.panel.set_message("".into());
        self.panel.set_launching(true);
    }

    fn desktop_event(&self, event: desktop::Event) {
        match event {
            desktop::Event::Snapshot { generation, result } => {
                let mut session = self.session.borrow_mut();
                if session.generation != generation {
                    return;
                }
                match result {
                    Ok(names) => {
                        session.entries = names
                            .into_iter()
                            .map(|name| DesktopTile {
                                name: name.into(),
                                ..Default::default()
                            })
                            .collect();
                        self.panel.set_total(session.entries.len() as i32);
                        drop(session);
                        self.panel.set_loading(false);
                        self.filter_tiles();
                    }
                    Err(error) => self.desktop_error(&error),
                }
            }
            desktop::Event::Icon {
                generation,
                index,
                icon,
            } => {
                let mut session = self.session.borrow_mut();
                if session.generation != generation {
                    return;
                }
                let Some(tile) = session.entries.get_mut(index) else {
                    return;
                };
                let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &icon.rgba,
                    icon.width,
                    icon.height,
                );
                tile.icon = Image::from_rgba8_premultiplied(pixels);
                tile.has_icon = true;
                let tile = tile.clone();
                if let Ok(row) = session.visible_indices.binary_search(&index) {
                    self.tiles.set_row_data(row, tile);
                }
            }
            desktop::Event::Opened { request, result } => {
                {
                    let mut session = self.session.borrow_mut();
                    if session.open_request != Some(request) {
                        return;
                    }
                    session.open_request = None;
                }
                self.panel.set_launching(false);
                match result {
                    Ok(()) => self.hide(),
                    Err(error) => {
                        eprintln!("Opening Desktop item: {error}");
                        self.panel
                            .set_message("เปิดรายการไม่สำเร็จ ลองเปิดแผงใหม่แล้วเลือกอีกครั้ง".into());
                    }
                }
            }
        }
    }
}

fn with_application(f: impl FnOnce(&Application)) {
    if let Some(app) = APPLICATION.with_borrow(Weak::upgrade) {
        f(&app);
    }
}

fn native_event(event: native::Event) {
    let _ = slint::invoke_from_event_loop(move || {
        with_application(|app| match event {
            native::Event::Toggle => app.toggle(),
            native::Event::Show => app.show(),
            native::Event::TaskbarCreated => {
                let expanded = app.session.borrow().visibility.expanded;
                if expanded {
                    app.refresh();
                }
            }
            native::Event::Quit => {
                let _ = slint::quit_event_loop();
            }
        });
    });
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    native::setup_dpi();
    let Some(_instance) = native::Instance::acquire()? else {
        return Ok(());
    };
    let panel = Panel::new()?;
    let shell = desktop::start(|event| {
        let _ =
            slint::invoke_from_event_loop(move || with_application(|app| app.desktop_event(event)));
    })?;
    let wallpaper = wallpaper::start(|generation, appearance| {
        let _ = slint::invoke_from_event_loop(move || {
            with_application(|app| app.wallpaper_event(generation, appearance));
        });
    })?;
    let application = Application::setup(panel, shell, wallpaper);
    let host = native::Host::create(native_event)?;
    application
        .panel
        .set_hotkey_available(host.hotkey_available);
    Timer::single_shot(Duration::ZERO, || with_application(Application::show));
    slint::run_event_loop_until_quit()?;
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        native::startup_error(&format!("เริ่ม Desktop Panel ไม่สำเร็จ\n{error}"));
    }
}

#[cfg(test)]
mod tests {
    use super::Session;

    #[test]
    fn start_of_refresh_invalidates_an_old_launch() {
        let mut session = Session {
            generation: 7,
            open_request: Some(12),
            ..Default::default()
        };
        assert_eq!(session.begin_refresh(), 8);
        assert_eq!(session.open_request, None);
    }
}
