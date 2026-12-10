#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod catalog;
mod desktop;
mod hotkey;
mod icon_treatment;
mod native;
mod panel_model;
mod preferences;
mod theme;
mod wallpaper;

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, VecDeque},
    ops::Range,
    path::PathBuf,
    rc::{Rc, Weak},
    sync::{Arc, mpsc::Sender},
    time::Duration,
};

use slint::{
    CloseRequestResponse, Color, ComponentHandle, Image, Model, ModelRc, PhysicalPosition,
    PhysicalSize, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel,
};

use catalog::{ALL, Category, Entry, ExtensionRule, FIRST_CUSTOM, PALETTE};
use desktop::{Command, Event, ShellSender};
use hotkey::Hotkey;
use panel_model::{Move, Visibility, move_selection};
use preferences::{LocalWallpaper, Preferences, WindowSize};
use theme::Theme;
use wallpaper::FIRST_IMPORTED_ARTWORK;

slint::include_modules!();

const GLYPHS: [&str; 36] = [
    "▦", "◆", "✦", "▤", "◎", "+", "♧", "○", "△", "▧", "◈", "★", "✎", "♪", "⚙", "⌘", "⚑", "☀", "☁",
    "☾", "♬", "☕", "⚡", "⚓", "✈", "⌂", "♢", "♡", "♙", "♜", "∞", "✓", "◉", "◇", "▣", "◌",
];
const MAX_ICON_CACHE: usize = 12 * 1024 * 1024;
const MAX_ICON_COUNT: usize = 256;

thread_local! {
    static APPLICATION: RefCell<Weak<Application>> = const { RefCell::new(Weak::new()) };
}

#[derive(Default)]
struct Session {
    visibility: Visibility,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    rendered: Range<usize>,
    category: i32,
    selection: BTreeSet<usize>,
    select_mode: bool,
    import_target: Option<i32>,
    generation: u64,
    request_serial: u64,
    opening: Option<u64>,
    cache: VecDeque<(usize, usize)>,
    cache_bytes: usize,
}

#[derive(Default)]
struct WallpaperState {
    appearance: Arc<wallpaper::Appearance>,
    generation: u64,
    point: Option<(i32, i32)>,
}

struct Application {
    panel: Panel,
    preferences: RefCell<Preferences>,
    preferences_path: Option<PathBuf>,
    session: RefCell<Session>,
    rendered_tiles: Rc<VecModel<DesktopTile>>,
    shell: ShellSender,
    wallpaper: Sender<wallpaper::Request>,
    wallpaper_state: RefCell<WallpaperState>,
    wallpaper_timer: Timer,
    viewport_pending: Cell<bool>,
    previewed_theme: Cell<i32>,
    inspected_icon: RefCell<Option<String>>,
}

impl Application {
    fn new(panel: Panel, shell: ShellSender, wallpaper: Sender<wallpaper::Request>) -> Rc<Self> {
        let preferences_path = Preferences::path();
        let preferences = Preferences::load(preferences_path.as_deref());
        let rendered_tiles = Rc::new(VecModel::default());
        panel.set_tiles(ModelRc::from(rendered_tiles.clone()));
        panel.set_category_glyphs(ModelRc::new(VecModel::from(
            GLYPHS
                .into_iter()
                .map(slint::SharedString::from)
                .collect::<Vec<_>>(),
        )));
        let app = Rc::new(Self {
            panel,
            preferences: RefCell::new(preferences),
            preferences_path,
            shell,
            wallpaper,
            session: RefCell::default(),
            rendered_tiles,
            wallpaper_state: RefCell::default(),
            wallpaper_timer: Timer::default(),
            viewport_pending: Cell::new(false),
            previewed_theme: Cell::new(0),
            inspected_icon: RefCell::default(),
        });
        APPLICATION.with_borrow_mut(|current| *current = Rc::downgrade(&app));
        app.apply_preferences();
        app.sync_categories();
        app.sync_imported_wallpapers();
        app.bind();
        app
    }

    fn bind(&self) {
        self.panel.on_dismiss(|| with_app(Self::hide));
        self.panel.on_retry(|| with_app(Self::refresh));
        self.panel
            .on_search_changed(|| with_app(|app| app.filter(true)));
        self.panel
            .on_navigate(|direction| with_app(|app| app.navigate(direction)));
        self.panel
            .on_activate(|index| with_app(|app| app.activate(index)));
        self.panel
            .on_inspect_icon(|index| with_app(|app| app.inspect_icon(index)));
        self.panel
            .on_save_icon(|reduce| with_app(|app| app.save_icon(reduce)));
        self.panel
            .on_apply_windows_wallpaper(|index| with_app(|app| app.apply_windows_wallpaper(index)));
        self.panel
            .on_import_wallpaper(|| with_app(Self::import_wallpaper));
        self.panel.on_preview_imported_wallpaper(|index| {
            with_app(|app| app.preview_imported_wallpaper(index))
        });
        self.panel
            .on_category_changed(|id| with_app(|app| app.select_category(id)));
        self.panel
            .on_visible_icons(|| with_app(Self::schedule_viewport));
        self.panel
            .on_clear_dialog_error(|| with_app(|app| app.panel.set_dialog_error("".into())));
        self.panel
            .on_selection_toggled(|| with_app(Self::toggle_selection));
        self.panel
            .on_select_visible(|| with_app(Self::select_visible));
        self.panel.on_start_import(|| with_app(Self::start_import));
        self.panel
            .on_finish_import(|| with_app(Self::finish_import));
        self.panel.on_sidebar_changed(|compact| {
            with_app(|app| {
                app.preferences.borrow_mut().compact_sidebar = compact;
                app.panel.set_compact_sidebar(compact);
                app.save_preferences();
            })
        });
        self.panel
            .on_preview_theme(|index| with_app(|app| app.preview_theme(Theme::from_index(index))));
        self.panel
            .on_save_preferences(|draft| with_app(|app| app.change_preferences(draft)));
        self.panel
            .on_edit_category(|id| with_app(|app| app.edit_category(id)));
        self.panel
            .on_save_category(|draft| with_app(|app| app.save_category(draft)));
        self.panel
            .on_delete_category(|id| with_app(|app| app.delete_category(id)));
        self.panel.on_assign_category(|id, move_items| {
            with_app(|app| app.assign_category(id, move_items))
        });
        self.panel.window().on_close_requested(|| {
            with_app(Self::hide);
            CloseRequestResponse::KeepWindowShown
        });
    }

    fn local(&self, thai: &'static str, english: &'static str) -> &'static str {
        if self.preferences.borrow().english {
            english
        } else {
            thai
        }
    }

    fn inspect_icon(&self, row: i32) {
        let session = self.session.borrow();
        let Some(entry) = usize::try_from(row)
            .ok()
            .and_then(|row| session.visible.get(row))
            .and_then(|index| session.entries.get(*index))
            .filter(|entry| entry.tile.has_icon)
        else {
            return;
        };
        let Some(key) = &entry.file.identity else {
            return;
        };
        let adjusted = icon_treatment::reduce_white_plate(&entry.original_icon);
        self.panel.set_inspector_name(entry.tile.name.clone());
        self.panel.set_original_icon(entry.original_icon.clone());
        self.panel.set_adjusted_icon(
            adjusted
                .clone()
                .unwrap_or_else(|| entry.original_icon.clone()),
        );
        self.panel.set_can_reduce_icon(adjusted.is_some());
        self.panel
            .set_icon_border_removed(entry.icon_border_removed);
        self.panel.set_reduce_icon(
            adjusted.is_some() && self.preferences.borrow().reduced_icons.contains(key),
        );
        *self.inspected_icon.borrow_mut() = Some(key.clone());
        self.panel.set_dialog(4);
    }

    fn save_icon(&self, reduce: bool) {
        let Some(key) = self.inspected_icon.borrow_mut().take() else {
            return;
        };
        if reduce {
            self.preferences
                .borrow_mut()
                .reduced_icons
                .insert(key.clone());
        } else {
            self.preferences.borrow_mut().reduced_icons.remove(&key);
        }
        {
            let mut session = self.session.borrow_mut();
            if let Some(entry) = session
                .entries
                .iter_mut()
                .find(|entry| entry.file.identity.as_ref() == Some(&key))
                && entry.tile.has_icon
            {
                entry.tile.icon = if reduce {
                    self.panel.get_adjusted_icon()
                } else {
                    entry.original_icon.clone()
                };
            }
        }
        self.save_preferences();
        self.render_viewport(true);
        self.panel.invoke_close_dialog();
    }

    fn save_preferences(&self) {
        if let Some(path) = &self.preferences_path
            && let Err(error) = self.preferences.borrow().save(path)
        {
            eprintln!("Rust Space preferences: {error}");
            self.panel.set_message(
                self.local("ใช้การตั้งค่าสำหรับครั้งนี้", "Settings applied for this session")
                    .into(),
            );
        }
    }

    fn apply_preferences(&self) {
        let preferences = self.preferences.borrow();
        self.panel.set_english(preferences.english);
        self.panel.set_compact_sidebar(preferences.compact_sidebar);
        self.panel.set_theme_index(preferences.theme.index());
        self.panel.set_size_index(preferences.size.index());
        self.panel.set_motion_preference(preferences.motion);
        self.panel.set_shortcut(preferences.hotkey.as_str().into());
        self.panel.set_font_choice(preferences.font.clamp(0, 3));
        self.panel
            .set_text_scale(preferences.text_scale.clamp(0, 2));
        self.panel
            .set_icon_style(preferences.icon_style.clamp(0, 2));
        self.panel
            .set_artwork(self.validated_artwork(preferences.artwork));
        self.panel
            .set_animations(preferences.motion && native::animations_enabled());
        self.paint_theme(preferences.theme);
    }

    fn change_preferences(&self, draft: SettingsDraft) {
        let Some(hotkey) = Hotkey::parse(draft.shortcut.as_str()) else {
            self.panel.set_dialog_error(
                if draft.english {
                    "Use a shortcut such as Ctrl+Alt+K or Win+Shift+F9."
                } else {
                    "ใช้รูปแบบคีย์ลัด เช่น Ctrl+Alt+K หรือ Win+Shift+F9"
                }
                .into(),
            );
            return;
        };
        let shortcut = hotkey.to_string();
        let artwork = self.validated_artwork(draft.artwork);
        if shortcut != self.preferences.borrow().hotkey {
            if !native::replace_hotkey(hotkey) {
                self.panel.set_dialog_error(
                    if draft.english {
                        "Windows could not register this shortcut. Choose another combination."
                    } else {
                        "Windows ตั้งคีย์ลัดนี้ไม่ได้ ลองเลือกคีย์ชุดอื่น"
                    }
                    .into(),
                );
                return;
            }
            self.panel.set_hotkey_available(true);
        }
        let size = WindowSize::from_index(draft.size);
        let (resized, icon_style_changed) = {
            let mut preferences = self.preferences.borrow_mut();
            let resized = preferences.size != size;
            let icon_style = draft.icon_style.clamp(0, 2);
            let icon_style_changed = preferences.icon_style != icon_style;
            preferences.theme = Theme::from_index(draft.theme);
            preferences.size = size;
            preferences.english = draft.english;
            preferences.motion = draft.motion;
            preferences.hotkey = shortcut;
            preferences.font = draft.font.clamp(0, 3);
            preferences.text_scale = draft.text_scale.clamp(0, 2);
            preferences.icon_style = icon_style;
            preferences.artwork = artwork;
            (resized, icon_style_changed)
        };
        self.apply_preferences();
        self.sync_categories();
        self.save_preferences();
        self.panel.invoke_close_dialog();
        if resized {
            native::present(
                self.panel.window(),
                native::pointer_panel_rect(size.panel_dimensions()),
            );
        }
        if icon_style_changed {
            self.render_viewport(true);
        }
        self.update_wallpaper_timer();
    }

    fn paint_theme(&self, theme: Theme) {
        let state = self.wallpaper_state.borrow();
        let custom = self.preferences.borrow().artwork >= 0 && state.appearance.artwork;
        self.panel
            .set_palette(theme.palette(state.appearance.sample));
        self.panel.set_show_artwork(custom);
        self.panel.set_show_wallpaper(
            custom
                || (theme == Theme::Glass
                    && !state.appearance.artwork
                    && state.appearance.frosted.is_some()),
        );
    }

    fn apply_windows_wallpaper(&self, index: i32) {
        let Some(directory) = self.wallpaper_directory() else {
            return;
        };
        self.panel.set_wallpaper_busy(true);
        let result = wallpaper::apply_to_windows(
            index as usize,
            directory,
            self.imported_wallpaper_path(index),
            |applied| {
                let _ = slint::invoke_from_event_loop(move || {
                    with_app(|app| app.windows_wallpaper_finished(applied))
                });
            },
        );
        if result.is_err() {
            self.windows_wallpaper_finished(false);
        }
    }

    fn wallpaper_directory(&self) -> Option<PathBuf> {
        self.preferences_path
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(|path| path.join("Wallpapers"))
    }

    fn imported_wallpaper_path(&self, index: i32) -> Option<PathBuf> {
        if index < FIRST_IMPORTED_ARTWORK
            || !self
                .preferences
                .borrow()
                .imported_wallpapers
                .iter()
                .any(|item| item.id == index)
        {
            return None;
        }
        let file = wallpaper::imported_path(&self.wallpaper_directory()?, index, false);
        file.is_file().then_some(file)
    }

    fn validated_artwork(&self, index: i32) -> i32 {
        if (0..FIRST_IMPORTED_ARTWORK).contains(&index)
            || self.imported_wallpaper_path(index).is_some()
        {
            index
        } else {
            -1
        }
    }

    fn sync_imported_wallpapers(&self) {
        let entries = self
            .preferences
            .borrow()
            .imported_wallpapers
            .iter()
            .map(|item| ImportedWallpaper {
                id: item.id,
                label: item.name.as_str().into(),
            })
            .collect::<Vec<_>>();
        self.panel
            .set_imported_wallpapers(ModelRc::new(VecModel::from(entries)));
    }

    fn preview_imported_wallpaper(&self, index: i32) {
        let preview = self
            .wallpaper_directory()
            .filter(|_| index >= FIRST_IMPORTED_ARTWORK)
            .and_then(|directory| {
                Image::load_from_path(&wallpaper::imported_path(&directory, index, true)).ok()
            })
            .unwrap_or_default();
        self.panel.set_imported_preview(preview);
    }

    fn import_wallpaper(&self) {
        let Some(directory) = self.wallpaper_directory() else {
            return;
        };
        if self.panel.get_wallpaper_busy() {
            return;
        }
        let english = self.preferences.borrow().english;
        self.panel.set_wallpaper_busy(true);
        let source = match native::choose_wallpaper(self.panel.window(), english) {
            Ok(Some(path)) => path,
            Ok(None) => {
                self.panel.set_wallpaper_busy(false);
                return;
            }
            Err(_) => {
                self.wallpaper_import_finished(None);
                return;
            }
        };
        let id = self
            .preferences
            .borrow()
            .imported_wallpapers
            .iter()
            .map(|item| item.id)
            .max()
            .unwrap_or(FIRST_IMPORTED_ARTWORK - 1)
            .saturating_add(1);
        let name = source
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("Wallpaper")
            .to_owned();
        if wallpaper::import(source, directory, id, move |imported| {
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| {
                    app.wallpaper_import_finished(imported.then_some(LocalWallpaper { id, name }))
                })
            });
        })
        .is_err()
        {
            self.wallpaper_import_finished(None);
        }
    }

    fn wallpaper_import_finished(&self, item: Option<LocalWallpaper>) {
        self.panel.set_wallpaper_busy(false);
        if let Some(item) = item {
            let id = item.id;
            self.preferences.borrow_mut().imported_wallpapers.push(item);
            self.save_preferences();
            self.sync_imported_wallpapers();
            if self.panel.get_dialog() == 1 {
                self.preview_imported_wallpaper(id);
                self.panel.invoke_select_imported_wallpaper(id);
            }
        } else if self.panel.get_dialog() == 1 {
            self.panel.set_dialog_error(
                self.local(
                    "นำเข้าภาพไม่ได้ เลือกไฟล์ JPEG, PNG หรือ WebP ที่เปิดได้",
                    "Could not import this image. Choose a valid JPEG, PNG, or WebP file.",
                )
                .into(),
            );
        }
    }

    fn windows_wallpaper_finished(&self, applied: bool) {
        self.panel.set_wallpaper_busy(false);
        if self.panel.get_dialog() == 1 {
            let message = if applied {
                self.local("ตั้งวอลเปเปอร์ Windows แล้ว", "Windows wallpaper applied")
            } else {
                self.local(
                    "ตั้งวอลเปเปอร์ Windows ไม่สำเร็จ",
                    "Could not set the Windows wallpaper",
                )
            };
            self.panel.set_dialog_error(message.into());
        }
        if applied {
            self.update_wallpaper_timer();
        }
    }

    fn preview_theme(&self, theme: Theme) {
        self.previewed_theme.set(theme.index());
        self.paint_theme(theme);
        if theme == Theme::Glass && self.session.borrow().visibility.expanded {
            self.request_wallpaper();
        }
    }

    fn update_wallpaper_timer(&self) {
        self.wallpaper_timer.stop();
        if !self.session.borrow().visibility.expanded {
            return;
        }
        let preferences = self.preferences.borrow();
        if preferences.artwork >= 0 || preferences.theme == Theme::Glass {
            self.request_wallpaper();
        }
        if preferences.artwork < 0 && preferences.theme == Theme::Glass {
            self.wallpaper_timer
                .start(TimerMode::Repeated, Duration::from_secs(6), || {
                    with_app(Self::request_wallpaper);
                });
        }
    }

    fn request_wallpaper(&self) {
        let mut state = self.wallpaper_state.borrow_mut();
        state.generation = state.generation.wrapping_add(1);
        let artwork = self.preferences.borrow().artwork;
        let _ = self.wallpaper.send(wallpaper::Request {
            generation: state.generation,
            screen_point: state.point,
            artwork,
            imported: self.imported_wallpaper_path(artwork),
        });
    }

    fn wallpaper_event(&self, generation: u64, appearance: Arc<wallpaper::Appearance>) {
        let mut state = self.wallpaper_state.borrow_mut();
        if generation != state.generation || Arc::ptr_eq(&appearance, &state.appearance) {
            return;
        }
        if let Some(image) = &appearance.frosted {
            let pixels = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                image.as_raw(),
                image.width(),
                image.height(),
            );
            self.panel.set_wallpaper(Image::from_rgb8(pixels));
        } else {
            self.panel.set_wallpaper(Image::default());
        }
        state.appearance = appearance;
        drop(state);
        let theme = Theme::from_index(if self.panel.get_dialog() == 1 {
            self.previewed_theme.get()
        } else {
            self.preferences.borrow().theme.index()
        });
        self.paint_theme(theme);
    }

    fn show(&self) {
        let (was_open, was_shown) = {
            let mut session = self.session.borrow_mut();
            let previous = (session.visibility.expanded, session.visibility.window_shown);
            session.visibility.open();
            previous
        };
        let size = self.preferences.borrow().size;
        let bounds = native::pointer_panel_rect(size.panel_dimensions());
        self.wallpaper_state.borrow_mut().point =
            bounds.map(|r| (r.x + r.width / 2, r.y + r.height / 2));
        self.panel
            .set_animations(self.preferences.borrow().motion && native::animations_enabled());
        if !was_open {
            if let Some(r) = bounds {
                self.panel
                    .window()
                    .set_size(PhysicalSize::new(r.width as u32, r.height as u32));
                self.panel
                    .window()
                    .set_position(PhysicalPosition::new(r.x, r.y));
            }
            if let Err(error) = self.panel.show() {
                let mut session = self.session.borrow_mut();
                if let Some(token) = session.visibility.close() {
                    session.visibility.finish_hide(token);
                }
                native::startup_error(&error.to_string());
                return;
            }
            self.panel.set_query("".into());
            self.refresh();
            self.filter(true);
        }
        native::present(self.panel.window(), bounds);
        if was_shown || !self.panel.get_animations() {
            self.panel.set_expanded(true);
        } else {
            Timer::single_shot(Duration::from_millis(16), || {
                with_app(|app| {
                    if app.session.borrow().visibility.expanded {
                        app.panel.set_expanded(true);
                    }
                });
            });
        }
        if self.panel.get_dialog() == 0 {
            self.panel.invoke_focus_search();
        }
        self.update_wallpaper_timer();
    }

    fn hide(&self) {
        let pending = {
            let mut session = self.session.borrow_mut();
            session.opening = None;
            session.visibility.close()
        };
        let Some(token) = pending else { return };
        self.wallpaper_timer.stop();
        let _ = self.shell.send(Command::PauseIcons);
        if self.panel.get_dialog() != 0 {
            self.panel.invoke_close_dialog();
        }
        self.panel.set_expanded(false);
        self.panel.set_launching(false);
        if self.panel.get_animations() {
            Timer::single_shot(Duration::from_millis(235), move || {
                with_app(|app| app.finish_hide(token))
            });
        } else {
            self.finish_hide(token);
        }
    }

    fn finish_hide(&self, token: u64) {
        if self.session.borrow_mut().visibility.finish_hide(token) {
            let _ = self.panel.hide();
        }
    }

    fn toggle(&self) {
        let visible = self.session.borrow().visibility.expanded;
        if visible {
            self.hide();
        } else {
            self.show();
        }
    }

    fn refresh(&self) {
        let generation = {
            let mut session = self.session.borrow_mut();
            session.generation = session.generation.wrapping_add(1);
            session.opening = None;
            session.generation
        };
        self.panel.set_loading(true);
        self.panel.set_load_failed(false);
        self.panel.set_message("".into());
        if self.shell.send(Command::Refresh(generation)).is_err() {
            self.shell_failed("could not send refresh");
        }
    }

    fn shell_failed(&self, detail: &str) {
        eprintln!("Rust Space Desktop: {detail}");
        self.panel.set_loading(false);
        self.panel.set_load_failed(true);
    }

    fn sync_categories(&self) {
        let session = self.session.borrow();
        let preferences = self.preferences.borrow();
        let [red, green, blue] = PALETTE[0];
        let mut rows = vec![CategoryTile {
            id: ALL,
            name: if preferences.english {
                "All"
            } else {
                "ทั้งหมด"
            }
            .into(),
            glyph: GLYPHS[0].into(),
            indicator: Color::from_rgb_u8(red, green, blue),
            count: session.entries.len() as i32,
            manual: false,
        }];
        rows.extend(preferences.categories.iter().map(|category| {
            let [red, green, blue] = PALETTE.get(category.color).copied().unwrap_or(PALETTE[0]);
            CategoryTile {
                id: category.id,
                name: category.name(preferences.english).into(),
                glyph: GLYPHS
                    .get(category.glyph)
                    .copied()
                    .unwrap_or(GLYPHS[0])
                    .into(),
                indicator: Color::from_rgb_u8(red, green, blue),
                count: session
                    .entries
                    .iter()
                    .filter(|entry| category.contains(&entry.file))
                    .count() as i32,
                manual: category.is_manual(),
            }
        }));
        let active = rows
            .iter()
            .find(|row| row.id == session.category)
            .unwrap_or(&rows[0]);
        self.panel.set_active_category(active.id);
        self.panel.set_active_name(active.name.clone());
        self.panel.set_category_count(active.count);
        self.panel.set_can_move(active.manual);
        let targets: Vec<_> = rows
            .iter()
            .filter(|row| row.manual && row.id != active.id)
            .cloned()
            .collect();
        drop(preferences);
        drop(session);
        self.panel
            .set_categories(ModelRc::new(VecModel::from(rows)));
        self.panel
            .set_targets(ModelRc::new(VecModel::from(targets)));
    }

    fn select_category(&self, id: i32) {
        if id != ALL
            && !self
                .preferences
                .borrow()
                .categories
                .iter()
                .any(|category| category.id == id)
        {
            return;
        }
        let mut session = self.session.borrow_mut();
        if session.category == id {
            return;
        }
        session.category = id;
        session.selection.clear();
        session.select_mode = false;
        session.import_target = None;
        drop(session);
        self.panel.set_message("".into());
        self.sync_categories();
        self.sync_selection();
        self.filter(true);
    }

    fn filter(&self, reset_scroll: bool) {
        let query = catalog::normalized(self.panel.get_query().as_str());
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut session = self.session.borrow_mut();
        let preferences = self.preferences.borrow();
        let all = session.category == ALL;
        let category = preferences
            .categories
            .iter()
            .find(|category| category.id == session.category);
        session.visible = session
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                ((all || category.is_some_and(|category| category.contains(&entry.file)))
                    && entry.file.matches_terms(&terms))
                .then_some(index)
            })
            .collect();
        let count = session.visible.len() as i32;
        session.rendered = 0..0;
        drop(preferences);
        drop(session);
        self.panel.set_selected(-1);
        self.panel.set_tile_count(count);
        if reset_scroll {
            self.panel.invoke_reset_scroll();
        }
        self.render_viewport(true);
    }

    fn schedule_viewport(&self) {
        if self.viewport_pending.replace(true) {
            return;
        }
        Timer::single_shot(Duration::ZERO, || {
            with_app(|app| {
                app.viewport_pending.set(false);
                app.render_viewport(false);
            })
        });
    }

    fn render_viewport(&self, force: bool) {
        let mut session = self.session.borrow_mut();
        let len = session.visible.len();
        let columns = self.panel.get_columns().max(1) as usize;
        let first_visible = (self.panel.get_first_visible().max(0) as usize).min(len);
        let start = first_visible.saturating_sub(columns);
        let end =
            (first_visible + self.panel.get_visible_capacity().max(1) as usize + columns).min(len);
        let range = start..end;
        if !force && range == session.rendered {
            return;
        }
        let indices: Vec<_> = session.visible[range.clone()].to_vec();
        let rows: Vec<_> = indices
            .iter()
            .map(|&index| {
                let mut tile = session.entries[index].tile.clone();
                tile.marked = session.selection.contains(&index);
                tile
            })
            .collect();
        session.rendered = range;
        let active = session.visibility.expanded && !self.panel.get_loading();
        let prefer_shell = self.panel.get_icon_style() == 1;
        let edge = (45.0 * self.panel.window().scale_factor())
            .ceil()
            .clamp(96.0, 160.0) as i32;
        let mut requests = Vec::new();
        if active {
            for index in indices {
                let entry = &mut session.entries[index];
                if (prefer_shell || entry.tile.kind == TileKind::Shell) && !entry.icon_requested {
                    entry.icon_requested = true;
                    requests.push((index, edge));
                } else if entry.tile.has_icon
                    && let Some(position) = session.cache.iter().position(|item| item.0 == index)
                    && let Some(cached) = session.cache.remove(position)
                {
                    session.cache.push_back(cached);
                }
            }
        }
        let generation = session.generation;
        drop(session);
        self.panel.set_tile_start(start as i32);
        self.rendered_tiles.set_vec(rows);
        if !requests.is_empty() {
            let _ = self.shell.send(Command::LoadIcons {
                generation,
                items: requests,
            });
        }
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
        let count = self.session.borrow().visible.len();
        let columns = self.panel.get_columns().max(1) as usize;
        self.panel.set_selected(
            move_selection(selected, movement, count, columns).map_or(-1, |row| row as i32),
        );
    }

    fn sync_selection(&self) {
        let session = self.session.borrow();
        self.panel.set_selection_mode(session.select_mode);
        self.panel.set_import_mode(session.import_target.is_some());
        self.panel.set_chosen_count(session.selection.len() as i32);
    }

    fn toggle_selection(&self) {
        let target = self.session.borrow().import_target;
        if let Some(target) = target {
            self.select_category(target);
            return;
        }
        let mut session = self.session.borrow_mut();
        session.select_mode = !session.select_mode;
        session.selection.clear();
        drop(session);
        self.sync_selection();
        self.render_viewport(true);
        self.panel.invoke_focus_search();
    }

    fn start_import(&self) {
        let mut session = self.session.borrow_mut();
        let target = session.category;
        if !self
            .preferences
            .borrow()
            .categories
            .iter()
            .any(|category| category.id == target && category.is_manual())
        {
            return;
        }
        session.import_target = Some(target);
        session.category = ALL;
        session.selection.clear();
        session.select_mode = true;
        drop(session);
        self.panel.set_query("".into());
        self.sync_categories();
        self.sync_selection();
        self.filter(true);
        self.panel.invoke_focus_search();
    }

    fn finish_import(&self) {
        let target = self.session.borrow().import_target;
        if let Some(target) = target {
            self.assign_category(target, false);
        }
    }

    fn select_visible(&self) {
        let mut session = self.session.borrow_mut();
        let visible = session.visible.clone();
        let all_selected = visible
            .iter()
            .all(|index| session.selection.contains(index));
        for index in visible {
            if all_selected {
                session.selection.remove(&index);
            } else {
                session.selection.insert(index);
            }
        }
        drop(session);
        self.sync_selection();
        self.render_viewport(true);
    }

    fn activate(&self, visible: i32) {
        let Ok(visible) = usize::try_from(visible) else {
            return;
        };
        let mut session = self.session.borrow_mut();
        if !session.visibility.expanded || self.panel.get_loading() || self.panel.get_dialog() != 0
        {
            return;
        }
        let Some(&index) = session.visible.get(visible) else {
            return;
        };
        if session.select_mode {
            if !session.selection.insert(index) {
                session.selection.remove(&index);
            }
            drop(session);
            self.panel.set_selected(visible as i32);
            self.sync_selection();
            self.render_viewport(true);
            return;
        }
        if session.opening.is_some() {
            return;
        }
        session.request_serial = session.request_serial.wrapping_add(1);
        let (request, generation) = (session.request_serial, session.generation);
        if self
            .shell
            .send(Command::Open {
                generation,
                index,
                request,
            })
            .is_ok()
        {
            session.opening = Some(request);
            self.panel.set_launching(true);
        }
    }

    fn edit_category(&self, id: i32) {
        let preferences = self.preferences.borrow();
        let Some(category) = preferences
            .categories
            .iter()
            .find(|category| category.id == id)
        else {
            return;
        };
        self.panel.set_category_draft(CategoryDraft {
            id,
            name: category.name(preferences.english).into(),
            manual: category.is_manual(),
            extensions: category.extensions().into(),
            color_index: category.color.min(PALETTE.len() - 1) as i32,
            glyph_index: category.glyph.min(GLYPHS.len() - 1) as i32,
        });
        self.panel.set_dialog_error("".into());
        self.panel.set_dialog(2);
    }

    fn save_category(&self, draft: CategoryDraft) {
        let name = draft.name.trim();
        if name.is_empty() || name.chars().count() > 32 {
            self.panel.set_dialog_error(
                self.local("ใส่ชื่อหมวด 1–32 ตัวอักษร", "Enter a name with 1–32 characters")
                    .into(),
            );
            return;
        }
        let rule = if draft.manual {
            None
        } else {
            let Some(rule) = ExtensionRule::parse(draft.extensions.as_str()) else {
                self.panel.set_dialog_error(
                    self.local(
                        "ใส่นามสกุลไฟล์ เช่น pdf หรือ jpg, png",
                        "Enter file extensions such as pdf or jpg, png",
                    )
                    .into(),
                );
                return;
            };
            Some(rule)
        };
        let mut preferences = self.preferences.borrow().clone();
        let normalized_name = catalog::normalized(name);
        let identical = |other: &str| normalized_name == catalog::normalized(other);
        if preferences
            .categories
            .iter()
            .filter(|category| category.id != draft.id)
            .any(|category| identical(category.name(false)) || identical(category.name(true)))
            || ["ทั้งหมด", "All"].iter().any(|label| identical(label))
        {
            self.panel.set_dialog_error(
                if preferences.english {
                    "This category already exists"
                } else {
                    "มีหมวดชื่อนี้แล้ว"
                }
                .into(),
            );
            return;
        }
        let color = draft.color_index.clamp(0, PALETTE.len() as i32 - 1) as usize;
        let glyph = draft.glyph_index.clamp(0, GLYPHS.len() as i32 - 1) as usize;
        let adding = draft.id == ALL;
        let id = if adding {
            let Some(id) = preferences
                .categories
                .iter()
                .map(|category| category.id)
                .max()
                .unwrap_or(FIRST_CUSTOM - 1)
                .max(FIRST_CUSTOM - 1)
                .checked_add(1)
            else {
                return;
            };
            preferences
                .categories
                .push(Category::new(id, name.into(), color, glyph, rule));
            id
        } else {
            let Some(category) = preferences
                .categories
                .iter_mut()
                .find(|category| category.id == draft.id)
            else {
                return;
            };
            if category.name(preferences.english) != name {
                category.name = name.into();
            }
            category.color = color;
            category.glyph = glyph;
            category.change_rule(rule, &self.session.borrow().entries);
            draft.id
        };
        if !self.persist_category_changes(preferences) {
            return;
        }
        self.panel.invoke_close_dialog();
        if adding {
            self.select_category(id);
        } else {
            self.refresh_category_change(id, false);
        }
    }

    fn delete_category(&self, id: i32) {
        if id <= ALL {
            return;
        }
        let mut preferences = self.preferences.borrow().clone();
        let Some(position) = preferences
            .categories
            .iter()
            .position(|category| category.id == id)
        else {
            return;
        };
        preferences.categories.remove(position);
        if self.persist_category_changes(preferences) {
            self.panel.invoke_close_dialog();
            self.refresh_category_change(id, true);
        }
    }

    fn persist_category_changes(&self, preferences: Preferences) -> bool {
        if let Some(path) = &self.preferences_path
            && let Err(error) = preferences.save(path)
        {
            eprintln!("Rust Space categories: {error}");
            self.panel.set_dialog_error(
                self.local(
                    "บันทึกการเปลี่ยนหมวดไม่สำเร็จ",
                    "Could not save category changes.",
                )
                .into(),
            );
            return false;
        }
        self.preferences.replace(preferences);
        true
    }

    fn refresh_category_change(&self, id: i32, deleted: bool) {
        let affected = {
            let mut session = self.session.borrow_mut();
            let affected = session.category == id || session.import_target == Some(id);
            if affected {
                if deleted && session.category == id {
                    session.category = ALL;
                }
                session.selection.clear();
                session.select_mode = false;
                session.import_target = None;
            }
            affected
        };
        self.sync_categories();
        if affected {
            self.sync_selection();
            self.filter(true);
        }
    }

    fn assign_category(&self, destination: i32, move_items: bool) {
        let session = self.session.borrow();
        let source = session.category;
        let keys: Vec<_> = session
            .selection
            .iter()
            .filter_map(|&index| session.entries.get(index)?.file.identity.clone())
            .collect();
        drop(session);
        if keys.is_empty() || source == destination {
            if self.session.borrow().import_target.is_some() {
                self.panel.set_message(
                    self.local(
                        "รายการนี้จัดเข้าหมวดไม่ได้",
                        "These items cannot be added to a category",
                    )
                    .into(),
                );
                return;
            }
            self.panel.set_dialog_error(
                self.local(
                    "เลือกหมวดอื่นและรายการที่จัดเก็บได้",
                    "Choose another category and items with a stable identity",
                )
                .into(),
            );
            return;
        }
        let mut preferences = self.preferences.borrow_mut();
        let Some(target) = preferences
            .categories
            .iter_mut()
            .find(|category| category.id == destination && category.is_manual())
        else {
            return;
        };
        for key in &keys {
            target.add(key);
        }
        if move_items
            && let Some(origin) = preferences
                .categories
                .iter_mut()
                .find(|category| category.id == source && category.is_manual())
        {
            for key in &keys {
                origin.remove(key);
            }
        }
        drop(preferences);
        self.save_preferences();
        self.panel.invoke_close_dialog();
        self.select_category(destination);
    }

    fn desktop_event(&self, event: Event) {
        match event {
            Event::Snapshot { generation, result } => {
                let mut session = self.session.borrow_mut();
                if generation != session.generation {
                    return;
                }
                match result {
                    Ok(files) => {
                        session.entries = files
                            .into_iter()
                            .map(|file| {
                                let tile = file.tile();
                                Entry {
                                    file,
                                    tile,
                                    icon_requested: false,
                                    original_icon: Image::default(),
                                    icon_border_removed: false,
                                }
                            })
                            .collect();
                        session.cache.clear();
                        session.cache_bytes = 0;
                        session.selection.clear();
                        drop(session);
                        self.panel.set_loading(false);
                        self.sync_categories();
                        self.sync_selection();
                        self.filter(true);
                    }
                    Err(error) => {
                        session.entries.clear();
                        session.selection.clear();
                        session.cache.clear();
                        session.cache_bytes = 0;
                        drop(session);
                        self.shell_failed(&error);
                        self.sync_categories();
                        self.sync_selection();
                        self.filter(true);
                    }
                }
            }
            Event::Icon {
                generation,
                index,
                icon,
            } => {
                let mut session = self.session.borrow_mut();
                if generation != session.generation {
                    return;
                }
                let Some(entry) = session.entries.get_mut(index) else {
                    return;
                };
                let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &icon.rgba,
                    icon.width,
                    icon.height,
                );
                entry.original_icon = Image::from_rgba8_premultiplied(pixels);
                entry.icon_border_removed = icon.border_removed;
                entry.tile.icon = entry
                    .file
                    .identity
                    .as_ref()
                    .filter(|key| self.preferences.borrow().reduced_icons.contains(*key))
                    .and_then(|_| icon_treatment::reduce_white_plate(&entry.original_icon))
                    .unwrap_or_else(|| entry.original_icon.clone());
                entry.tile.has_icon = true;
                let size = 2 * icon.rgba.len();
                session.cache.push_back((index, size));
                session.cache_bytes += size;
                let mut evicted = Vec::new();
                while session.cache.len() > MAX_ICON_COUNT || session.cache_bytes > MAX_ICON_CACHE {
                    let Some((old_index, size)) = session.cache.pop_front() else {
                        break;
                    };
                    session.cache_bytes -= size;
                    let entry = &mut session.entries[old_index];
                    entry.tile.icon = Image::default();
                    entry.original_icon = Image::default();
                    entry.icon_border_removed = false;
                    entry.tile.has_icon = false;
                    entry.icon_requested = false;
                    evicted.push(old_index);
                }
                let updates: Vec<_> = std::iter::once(index)
                    .chain(evicted)
                    .filter_map(|entry_index| {
                        let row = session.visible.binary_search(&entry_index).ok()?;
                        if !session.rendered.contains(&row) {
                            return None;
                        }
                        let mut tile = session.entries[entry_index].tile.clone();
                        tile.marked = session.selection.contains(&entry_index);
                        Some((row - session.rendered.start, tile))
                    })
                    .collect();
                drop(session);
                for (row, tile) in updates {
                    self.rendered_tiles.set_row_data(row, tile);
                }
            }
            Event::Opened { request, result } => {
                let mut session = self.session.borrow_mut();
                if session.opening != Some(request) {
                    return;
                }
                session.opening = None;
                drop(session);
                self.panel.set_launching(false);
                match result {
                    Ok(()) => self.hide(),
                    Err(error) => {
                        eprintln!("Rust Space opening Desktop item: {error}");
                        self.panel.set_message(
                            self.local("เปิดรายการไม่สำเร็จ", "Could not open this item")
                                .into(),
                        );
                    }
                }
            }
        }
    }
}

fn with_app(operation: impl FnOnce(&Application)) {
    APPLICATION.with_borrow(|weak| {
        if let Some(app) = weak.upgrade() {
            operation(&app);
        }
    });
}

fn native_event(event: native::Event) {
    let _ = slint::invoke_from_event_loop(move || {
        with_app(|app| match event {
            native::Event::Toggle => app.toggle(),
            native::Event::Show => app.show(),
            native::Event::TaskbarCreated => {
                if app.session.borrow().visibility.expanded {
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
        let _ = slint::invoke_from_event_loop(move || with_app(|app| app.desktop_event(event)));
    })?;
    let wallpaper = wallpaper::start(|generation, appearance| {
        let _ = slint::invoke_from_event_loop(move || {
            with_app(|app| app.wallpaper_event(generation, appearance))
        });
    })?;
    let app = Application::new(panel, shell, wallpaper);
    let shortcut = Hotkey::parse(&app.preferences.borrow().hotkey).unwrap_or_default();
    app.preferences.borrow_mut().hotkey = shortcut.to_string();
    app.panel.set_shortcut(shortcut.to_string().into());
    let host = native::Host::create(native_event, shortcut)?;
    app.panel.set_hotkey_available(host.hotkey_available);
    if !std::env::args_os().skip(1).any(|arg| arg == "--background") {
        Timer::single_shot(Duration::ZERO, || with_app(Application::show));
    }
    slint::run_event_loop_until_quit()?;
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        native::startup_error(&format!("เริ่ม Rust Space ไม่สำเร็จ\n{error}"));
    }
}
