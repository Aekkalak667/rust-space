#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod catalog;
mod desktop;
mod hotkey;
mod icon_treatment;
mod native;
mod panel_model;
mod preferences;
mod theme;
mod updater;
mod wallpaper;

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, VecDeque},
    ffi::OsStr,
    ops::Range,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{Arc, mpsc::Sender},
    time::{Duration, Instant},
};

use slint::{
    CloseRequestResponse, Color, ComponentHandle, Image, Model, ModelRc, PhysicalPosition,
    PhysicalSize, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel,
};

use catalog::{ALL, Category, Entry, ExtensionRule, FIRST_CUSTOM, FileMeta, PALETTE};
use desktop::{Command, Event, IconRequest, ShellSender};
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
const ICON_DEBOUNCE_MS: u64 = 60;
const HIBERNATE_DELAY: Duration = Duration::from_secs(90);
const HIBERNATE_RETRY_DELAY: Duration = Duration::from_secs(30);
const BLUR_TOGGLE_DEBOUNCE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InitialAction {
    Show,
    Settings,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LaunchMode {
    Host {
        initial_show: bool,
    },
    Panel {
        host_hwnd: isize,
        initial_action: InitialAction,
    },
}

fn parse_launch_mode<I, S>(args: I) -> LaunchMode
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut is_panel = false;
    let mut background = false;
    let mut host_hwnd = None;
    let mut initial_action = InitialAction::Show;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let Some(text) = arg.as_ref().to_str() else {
            continue;
        };
        match text {
            "--panel" => is_panel = true,
            "--background" => background = true,
            "--host-hwnd" => {
                if let Some(value) = iter.next()
                    && let Some(raw) = value.as_ref().to_str()
                    && let Ok(parsed) = raw.parse::<isize>()
                    && parsed != 0
                {
                    host_hwnd = Some(parsed);
                }
            }
            "--initial-action" => {
                if let Some(value) = iter.next()
                    && let Some(raw) = value.as_ref().to_str()
                {
                    initial_action = match raw {
                        "settings" => InitialAction::Settings,
                        _ => InitialAction::Show,
                    };
                }
            }
            _ => {}
        }
    }
    if is_panel && let Some(host_hwnd) = host_hwnd {
        LaunchMode::Panel {
            host_hwnd,
            initial_action,
        }
    } else {
        LaunchMode::Host {
            initial_show: !background,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct HibernateCheck {
    expanded: bool,
    dialog_open: bool,
    picker_open: bool,
    native_menu_open: bool,
    drag_active: bool,
    update_checking: bool,
    update_downloading: bool,
    wallpaper_busy: bool,
    opening: bool,
    mutating: bool,
}

impl HibernateCheck {
    fn can_hibernate(self) -> bool {
        !(self.expanded
            || self.dialog_open
            || self.picker_open
            || self.native_menu_open
            || self.drag_active
            || self.update_checking
            || self.update_downloading
            || self.wallpaper_busy
            || self.opening
            || self.mutating)
    }
}

fn should_ignore_toggle_after_blur(
    last_blur_hide: Option<Instant>,
    now: Instant,
    expanded: bool,
) -> bool {
    !expanded
        && last_blur_hide
            .is_some_and(|at| now.saturating_duration_since(at) <= BLUR_TOGGLE_DEBOUNCE)
}

thread_local! {
    static APPLICATION: RefCell<Weak<Application>> = const { RefCell::new(Weak::new()) };
}

type IconCacheKey = (String, i32, bool);

struct CachedIcon {
    original: Image,
    reduced: Option<Image>,
    border_removed: bool,
    base_bytes: usize,
    bytes: usize,
}

#[derive(Default)]
struct IconCache {
    entries: HashMap<IconCacheKey, CachedIcon>,
    order: VecDeque<IconCacheKey>,
    bytes: usize,
}

impl IconCache {
    fn peek(&self, key: &IconCacheKey) -> Option<&CachedIcon> {
        self.entries.get(key)
    }

    fn touch(&mut self, key: &IconCacheKey) {
        if let Some(pos) = self.order.iter().position(|existing| existing == key)
            && let Some(item) = self.order.remove(pos)
        {
            self.order.push_back(item);
        }
    }

    fn get_and_touch(&mut self, key: &IconCacheKey) -> Option<&CachedIcon> {
        if self.entries.contains_key(key) {
            self.touch(key);
            self.entries.get(key)
        } else {
            None
        }
    }

    fn insert(&mut self, key: IconCacheKey, value: CachedIcon) -> Vec<IconCacheKey> {
        if let Some(old) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.bytes);
            if let Some(pos) = self.order.iter().position(|existing| existing == &key) {
                self.order.remove(pos);
            }
        }
        self.bytes = self.bytes.saturating_add(value.bytes);
        self.entries.insert(key.clone(), value);
        self.order.push_back(key);
        self.evict_over_budget(MAX_ICON_COUNT, MAX_ICON_CACHE)
    }

    fn set_reduced(&mut self, key: &IconCacheKey, reduced: Option<Image>) -> Vec<IconCacheKey> {
        if let Some(entry) = self.entries.get_mut(key) {
            let next_bytes = if reduced.is_some() {
                entry.base_bytes.saturating_mul(2)
            } else {
                entry.base_bytes
            };
            self.bytes = self
                .bytes
                .saturating_sub(entry.bytes)
                .saturating_add(next_bytes);
            entry.bytes = next_bytes;
            entry.reduced = reduced;
            self.touch(key);
            self.evict_over_budget(MAX_ICON_COUNT, MAX_ICON_CACHE)
        } else {
            Vec::new()
        }
    }

    fn evict_over_budget(&mut self, max_count: usize, max_bytes: usize) -> Vec<IconCacheKey> {
        let mut evicted = Vec::new();
        while self.entries.len() > max_count || self.bytes > max_bytes {
            let Some(old_key) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.entries.remove(&old_key) {
                self.bytes = self.bytes.saturating_sub(old.bytes);
                evicted.push(old_key);
            }
        }
        evicted
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MutationKind {
    Delete { permanent: bool },
    Rename,
    Paste { cut: bool },
    Create { is_folder: bool },
    EmptyRecycleBin,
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
    mutating: Option<(u64, MutationKind)>,
    native_menu: Option<u64>,
    dragging: Option<u64>,
    pending_drop_category: Option<(i32, Vec<String>)>,
    cut_identities: BTreeSet<String>,
    pending_rename_index: Option<usize>,
    pending_permanent_delete: Vec<usize>,
    icon_cache: IconCache,
    icon_edge: i32,
    thumbnail_edge: i32,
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
    categories_model: Rc<VecModel<CategoryTile>>,
    targets_model: Rc<VecModel<CategoryTile>>,
    shell: ShellSender,
    watcher: RefCell<Option<native::DesktopWatcher>>,
    wallpaper: Sender<wallpaper::Request>,
    wallpaper_state: RefCell<WallpaperState>,
    host_hwnd: isize,
    ipc: native::PanelIpc,
    hibernate_timer: Timer,
    native_sync_timer: Timer,
    icon_debounce_timer: Timer,
    message_timer: Timer,
    last_blur_hide: Cell<Option<Instant>>,
    pending_present_bounds: Cell<Option<panel_model::Rect>>,
    viewport_pending: Cell<bool>,
    picker_open: Cell<bool>,
    native_menu_open: Cell<bool>,
    drag_active: Cell<bool>,
    previewed_theme: Cell<i32>,
    previewed_imported: Cell<i32>,
    preview_generation: Cell<u64>,
    inspected_icon: RefCell<Option<String>>,
    available_update: RefCell<Option<updater::ReleaseInfo>>,
    update_checked_session: Cell<bool>,
    update_checking: Cell<bool>,
    update_downloading: Cell<bool>,
}

fn sync_vec_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    let existing = model.row_count();
    let next_len = rows.len();
    let common = existing.min(next_len);
    let mut iter = rows.into_iter();
    for (row, item) in iter.by_ref().take(common).enumerate() {
        if model.row_data(row).as_ref() != Some(&item) {
            model.set_row_data(row, item);
        }
    }
    for item in iter {
        model.push(item);
    }
    while model.row_count() > next_len {
        model.remove(model.row_count() - 1);
    }
}

fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.0} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}

fn is_executable_file(file: &FileMeta) -> bool {
    !file.folder
        && (file.is_script
            || matches!(
                file.extension.as_str(),
                "exe" | "lnk" | "msi" | "msc" | "appref-ms"
            ))
}

fn format_tile_detail(file: &FileMeta) -> String {
    let clean_path = file.path.as_deref().map(catalog::sanitize_display_name);
    if file.folder {
        match clean_path {
            Some(path) if !path.is_empty() => format!("{} — {}", file.name, path),
            _ => file.name.clone(),
        }
    } else {
        let mut meta = String::new();
        if !file.extension.is_empty() {
            meta.push_str(&file.extension.to_ascii_uppercase());
        }
        if file.size_bytes > 0 {
            if !meta.is_empty() {
                meta.push_str(" · ");
            }
            meta.push_str(&format_size(file.size_bytes));
        }
        match (meta.is_empty(), clean_path) {
            (false, Some(path)) if !path.is_empty() => {
                format!("{} ({}) — {}", file.name, meta, path)
            }
            (false, _) => format!("{} ({})", file.name, meta),
            (true, Some(path)) if !path.is_empty() => format!("{} — {}", file.name, path),
            (true, _) => file.name.clone(),
        }
    }
}

fn build_tile(file: &FileMeta) -> DesktopTile {
    let mut tile = file.tile();
    tile.detail = format_tile_detail(file).into();
    tile.has_path = file.path.is_some();
    tile.is_folder = file.folder;
    tile.is_exec = is_executable_file(file);
    tile.is_recycle_bin = file.is_recycle_bin;
    tile
}

fn rendered_tile_for(session: &Session, entry_index: usize) -> DesktopTile {
    let entry = &session.entries[entry_index];
    let mut tile = entry.tile.clone();
    tile.marked = session.selection.contains(&entry_index);
    tile.cut = entry
        .file
        .identity
        .as_deref()
        .is_some_and(|id| session.cut_identities.contains(&catalog::identity_key(id)));
    tile
}

fn is_icon_reduced(reduced_icons: &BTreeSet<String>, identity: &str) -> bool {
    let key = catalog::identity_key(identity);
    reduced_icons.contains(&key) || reduced_icons.contains(identity)
}

fn entry_uses_thumbnail(kind: TileKind, prefer_shell: bool) -> bool {
    !prefer_shell && kind == TileKind::Picture
}

fn entry_needs_icon(kind: TileKind, prefer_shell: bool) -> bool {
    prefer_shell || matches!(kind, TileKind::Shell | TileKind::Picture)
}

fn clear_evicted_entries(
    entries: &mut [Entry],
    evicted: &[IconCacheKey],
    icon_edge: i32,
    thumbnail_edge: i32,
    prefer_shell: bool,
    keep_index: Option<usize>,
) -> Vec<usize> {
    if evicted.is_empty() {
        return Vec::new();
    }
    let mut cleared = Vec::new();
    for (entry_index, entry) in entries.iter_mut().enumerate() {
        if keep_index == Some(entry_index) || !entry.tile.has_icon {
            continue;
        }
        let Some(identity) = entry.file.identity.as_deref() else {
            continue;
        };
        let key = catalog::identity_key(identity);
        let is_thumbnail = entry_uses_thumbnail(entry.tile.kind, prefer_shell);
        let expected_edge = if is_thumbnail {
            thumbnail_edge
        } else {
            icon_edge
        };
        if evicted
            .iter()
            .any(|(evicted_key, evicted_edge, evicted_thumbnail)| {
                *evicted_thumbnail == is_thumbnail
                    && *evicted_edge == expected_edge
                    && *evicted_key == key
            })
        {
            entry.tile.icon = Image::default();
            entry.original_icon = Image::default();
            entry.icon_border_removed = false;
            entry.tile.has_icon = false;
            entry.icon_requested = false;
            cleared.push(entry_index);
        }
    }
    cleared
}

impl Application {
    fn new(
        panel: Panel,
        shell: ShellSender,
        wallpaper: Sender<wallpaper::Request>,
        host_hwnd: isize,
        ipc: native::PanelIpc,
    ) -> Rc<Self> {
        let preferences_path = Preferences::path();
        let mut preferences = Preferences::load(preferences_path.as_deref());
        preferences.start_with_windows = native::start_with_windows_enabled();
        preferences.reduced_icons = preferences
            .reduced_icons
            .iter()
            .map(|key| catalog::identity_key(key))
            .collect();
        let rendered_tiles = Rc::new(VecModel::default());
        let categories_model = Rc::new(VecModel::default());
        let targets_model = Rc::new(VecModel::default());
        panel.set_tiles(ModelRc::from(rendered_tiles.clone()));
        panel.set_categories(ModelRc::from(categories_model.clone()));
        panel.set_targets(ModelRc::from(targets_model.clone()));
        panel.set_app_version(updater::CURRENT_VERSION.into());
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
            watcher: RefCell::new(None),
            wallpaper,
            session: RefCell::default(),
            rendered_tiles,
            categories_model,
            targets_model,
            wallpaper_state: RefCell::default(),
            host_hwnd,
            ipc,
            hibernate_timer: Timer::default(),
            native_sync_timer: Timer::default(),
            icon_debounce_timer: Timer::default(),
            message_timer: Timer::default(),
            last_blur_hide: Cell::new(None),
            pending_present_bounds: Cell::new(None),
            viewport_pending: Cell::new(false),
            picker_open: Cell::new(false),
            native_menu_open: Cell::new(false),
            drag_active: Cell::new(false),
            previewed_theme: Cell::new(0),
            previewed_imported: Cell::new(-1),
            preview_generation: Cell::new(0),
            inspected_icon: RefCell::default(),
            available_update: RefCell::default(),
            update_checked_session: Cell::new(false),
            update_checking: Cell::new(false),
            update_downloading: Cell::new(false),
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
        self.panel.on_refresh_desktop(|| with_app(Self::refresh));
        self.panel
            .on_search_changed(|| with_app(|app| app.filter(true, true)));
        self.panel
            .on_search_in_all(|| with_app(Self::search_in_all));
        self.panel
            .on_sort_changed(|order| with_app(|app| app.change_sort(order)));
        self.panel
            .on_navigate(|direction| with_app(|app| app.navigate(direction)));
        self.panel
            .on_activate(|index| with_app(|app| app.activate(index)));
        self.panel
            .on_tile_clicked(|index, ctrl| with_app(|app| app.tile_clicked(index, ctrl)));
        self.panel
            .on_tile_action(|index, action| with_app(|app| app.tile_action(index, &action)));
        self.panel
            .on_empty_action(|action| with_app(|app| app.empty_action(&action)));
        self.panel.on_submit_item_dialog(|mode, value| {
            with_app(|app| app.submit_item_dialog(mode, &value))
        });
        self.panel
            .on_confirm_permanent_delete(|| with_app(Self::confirm_permanent_delete));
        self.panel
            .on_copy_selected(|cut| with_app(|app| app.copy_selected(cut)));
        self.panel.on_paste_files(|| with_app(Self::paste_files));
        self.panel
            .on_delete_selected(|permanent| with_app(|app| app.delete_selected(permanent)));
        self.panel
            .on_open_rename_dialog(|index| with_app(|app| app.open_rename_dialog(index)));
        self.panel
            .on_check_clipboard(|| with_app(Self::check_clipboard));
        self.panel
            .on_start_drag(|index| with_app(|app| app.start_drag(index)));
        self.panel
            .on_check_updates(|| with_app(|app| app.check_updates(false)));
        self.panel
            .on_install_update(|| with_app(Self::install_update));
        self.panel
            .on_open_release_notes(|| with_app(Self::open_release_notes));
        self.panel
            .on_dismiss_update(|| with_app(Self::dismiss_update));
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
            .on_delete_imported_wallpaper(|id| with_app(|app| app.delete_imported_wallpaper(id)));
        self.panel
            .on_category_changed(|id| with_app(|app| app.select_category(id)));
        self.panel
            .on_visible_icons(|| with_app(Self::schedule_viewport));
        self.panel.on_clear_dialog_error(|| {
            with_app(|app| {
                app.panel.set_dialog_error("".into());
                app.panel.set_dialog_status("".into());
                let clear_selection = {
                    let mut session = app.session.borrow_mut();
                    if app.panel.get_dialog() == 0 {
                        session.pending_rename_index = None;
                        session.pending_permanent_delete.clear();
                    }
                    if app.panel.get_dialog() == 0
                        && !session.select_mode
                        && !session.selection.is_empty()
                    {
                        session.selection.clear();
                        true
                    } else {
                        false
                    }
                };
                if clear_selection {
                    app.sync_selection();
                    app.render_viewport(true, false);
                }
            })
        });
        self.panel
            .on_selection_toggled(|| with_app(Self::toggle_selection));
        self.panel
            .on_select_visible(|| with_app(Self::select_visible));
        self.panel
            .on_remove_from_category(|| with_app(Self::remove_selected_from_category));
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

    fn icon_edge(&self) -> i32 {
        (45.0 * self.panel.window().scale_factor())
            .ceil()
            .clamp(48.0, 128.0) as i32
    }

    fn thumbnail_edge(&self) -> i32 {
        (56.0 * self.panel.window().scale_factor())
            .ceil()
            .clamp(96.0, 144.0) as i32
    }

    fn update_rendered_entry(&self, entry_index: usize) {
        let session = self.session.borrow();
        let rendered_slice = &session.visible[session.rendered.clone()];
        let Some(slot) = rendered_slice.iter().position(|&vis| vis == entry_index) else {
            return;
        };
        let tile = rendered_tile_for(&session, entry_index);
        drop(session);
        self.rendered_tiles.set_row_data(slot, tile);
    }

    fn inspect_icon(&self, row: i32) {
        let prefer_shell = self.panel.get_icon_style() == 1;
        let session = self.session.borrow();
        let Some(entry) = usize::try_from(row)
            .ok()
            .and_then(|row| session.visible.get(row))
            .and_then(|index| session.entries.get(*index))
            .filter(|entry| {
                entry.tile.has_icon && (prefer_shell || entry.tile.kind == TileKind::Shell)
            })
        else {
            return;
        };
        let Some(identity) = &entry.file.identity else {
            return;
        };
        let key = catalog::identity_key(identity);
        let edge = if session.icon_edge > 0 {
            session.icon_edge
        } else {
            self.icon_edge()
        };
        let adjusted = session
            .icon_cache
            .peek(&(key.clone(), edge, false))
            .and_then(|cached| cached.reduced.clone())
            .or_else(|| icon_treatment::reduce_white_plate(&entry.original_icon));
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
            adjusted.is_some() && is_icon_reduced(&self.preferences.borrow().reduced_icons, &key),
        );
        *self.inspected_icon.borrow_mut() = Some(key);
        self.panel.set_dialog(4);
    }

    fn save_icon(&self, reduce: bool) {
        let Some(key) = self.inspected_icon.borrow_mut().take() else {
            return;
        };
        {
            let mut preferences = self.preferences.borrow_mut();
            if reduce {
                preferences.reduced_icons.insert(key.clone());
            } else {
                preferences.reduced_icons.remove(&key);
            }
        }
        let prefer_shell = self.panel.get_icon_style() == 1;
        let adjusted_icon = self.panel.get_adjusted_icon();
        let updates = {
            let mut session = self.session.borrow_mut();
            let edge = if session.icon_edge > 0 {
                session.icon_edge
            } else {
                self.icon_edge()
            };
            let thumb_edge = if session.thumbnail_edge > 0 {
                session.thumbnail_edge
            } else {
                self.thumbnail_edge()
            };
            let evicted = session.icon_cache.set_reduced(
                &(key.clone(), edge, false),
                reduce.then(|| adjusted_icon.clone()),
            );
            let mut updated_index = None;
            if let Some((entry_index, entry)) =
                session.entries.iter_mut().enumerate().find(|(_, entry)| {
                    entry
                        .file
                        .identity
                        .as_deref()
                        .is_some_and(|id| catalog::identity_key(id) == key)
                })
                && entry.tile.has_icon
                && !entry_uses_thumbnail(entry.tile.kind, prefer_shell)
            {
                entry.tile.icon = if reduce {
                    adjusted_icon
                } else {
                    entry.original_icon.clone()
                };
                updated_index = Some(entry_index);
            }
            let evicted_indices = clear_evicted_entries(
                &mut session.entries,
                &evicted,
                edge,
                thumb_edge,
                prefer_shell,
                updated_index,
            );
            let rendered_slice = &session.visible[session.rendered.clone()];
            updated_index
                .into_iter()
                .chain(evicted_indices)
                .filter_map(|entry_index| {
                    let slot = rendered_slice.iter().position(|&vis| vis == entry_index)?;
                    let tile = rendered_tile_for(&session, entry_index);
                    Some((slot, tile))
                })
                .collect::<Vec<_>>()
        };
        self.save_preferences();
        for (slot, tile) in updates {
            self.rendered_tiles.set_row_data(slot, tile);
        }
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
        self.panel
            .set_auto_hide_on_blur(preferences.auto_hide_on_blur);
        self.panel
            .set_start_with_windows(preferences.start_with_windows);
        self.panel
            .set_double_click_open(preferences.double_click_open);
        self.panel
            .set_hide_desktop_icons(preferences.hide_desktop_icons);
        self.panel
            .set_auto_check_updates(preferences.auto_check_updates);
        self.panel
            .set_sort_order(preferences.sort_order.clamp(0, 3));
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
            self.panel.set_dialog_status("".into());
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
        let (previous_hotkey, previous_start_with_windows) = {
            let preferences = self.preferences.borrow();
            (preferences.hotkey.clone(), preferences.start_with_windows)
        };
        let hotkey_changed = shortcut != previous_hotkey;
        if hotkey_changed {
            if !self.ipc.request_hotkey_change(self.host_hwnd, hotkey) {
                self.panel.set_dialog_status("".into());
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
        if draft.start_with_windows != previous_start_with_windows
            && let Err(error) = native::set_start_with_windows(draft.start_with_windows)
        {
            eprintln!("Rust Space startup: {error}");
            if hotkey_changed && let Some(previous) = Hotkey::parse(&previous_hotkey) {
                let _ = self.ipc.request_hotkey_change(self.host_hwnd, previous);
            }
            self.panel.set_dialog_status("".into());
            self.panel.set_dialog_error(
                if draft.english {
                    "Could not update the Windows startup setting."
                } else {
                    "ไม่สามารถเปลี่ยนการตั้งค่าเริ่มพร้อม Windows ได้"
                }
                .into(),
            );
            return;
        }
        let size = WindowSize::from_index(draft.size);
        let (resized, icon_style_changed, prefer_shell_changed) = {
            let mut preferences = self.preferences.borrow_mut();
            let resized = preferences.size != size;
            let icon_style = draft.icon_style.clamp(0, 2);
            let icon_style_changed = preferences.icon_style != icon_style;
            let prefer_shell_changed = (preferences.icon_style == 1) != (icon_style == 1);
            preferences.theme = Theme::from_index(draft.theme);
            preferences.size = size;
            preferences.english = draft.english;
            preferences.motion = draft.motion;
            preferences.auto_hide_on_blur = draft.auto_hide_on_blur;
            preferences.start_with_windows = draft.start_with_windows;
            preferences.double_click_open = draft.double_click_open;
            preferences.hide_desktop_icons = draft.hide_desktop_icons;
            preferences.auto_check_updates = draft.auto_check_updates;
            preferences.hotkey = shortcut;
            preferences.font = draft.font.clamp(0, 3);
            preferences.text_scale = draft.text_scale.clamp(0, 2);
            preferences.icon_style = icon_style;
            preferences.artwork = artwork;
            (resized, icon_style_changed, prefer_shell_changed)
        };
        self.apply_preferences();
        self.sync_categories();
        self.save_preferences();
        self.ipc.notify_prefs_updated(self.host_hwnd);
        self.panel.invoke_close_dialog();
        if resized {
            self.sync_native_window(native::pointer_panel_rect(size.panel_dimensions()));
        }
        if prefer_shell_changed {
            let _ = self.shell.send(Command::PauseIcons);
            let mut session = self.session.borrow_mut();
            for entry in &mut session.entries {
                if entry.tile.kind == TileKind::Picture {
                    entry.tile.icon = Image::default();
                    entry.original_icon = Image::default();
                    entry.icon_border_removed = false;
                    entry.tile.has_icon = false;
                    entry.icon_requested = false;
                }
            }
        }
        if icon_style_changed {
            self.render_viewport(true, false);
        }
        self.sync_wallpaper();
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

    fn clear_wallpaper_resources(&self) {
        {
            let mut state = self.wallpaper_state.borrow_mut();
            state.generation = state.generation.wrapping_add(1);
            state.appearance = Arc::default();
        }
        self.panel.set_wallpaper(Image::default());
        self.panel.set_show_artwork(false);
        self.panel.set_show_wallpaper(false);
    }

    fn apply_windows_wallpaper(&self, index: i32) {
        if index < 0 || self.panel.get_wallpaper_busy() || self.picker_open.get() {
            return;
        }
        let Some(directory) = self.wallpaper_directory() else {
            return;
        };
        self.panel.set_dialog_error("".into());
        self.panel.set_dialog_status("".into());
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
        let generation = self.preview_generation.get().wrapping_add(1);
        self.preview_generation.set(generation);
        self.previewed_imported.set(index);
        if index < FIRST_IMPORTED_ARTWORK {
            self.panel.set_imported_preview(Image::default());
            return;
        }
        let Some(directory) = self.wallpaper_directory() else {
            self.panel.set_imported_preview(Image::default());
            return;
        };
        if wallpaper::load_imported_thumbnail(directory, index, move |_id, loaded| {
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| {
                    if app.preview_generation.get() != generation {
                        return;
                    }
                    let preview = loaded
                        .map(|(width, height, rgb)| {
                            let pixels = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                                &rgb, width, height,
                            );
                            Image::from_rgb8(pixels)
                        })
                        .unwrap_or_default();
                    app.panel.set_imported_preview(preview);
                });
            });
        })
        .is_err()
        {
            self.panel.set_imported_preview(Image::default());
        }
    }

    fn delete_imported_wallpaper(&self, id: i32) {
        if id < FIRST_IMPORTED_ARTWORK || self.panel.get_wallpaper_busy() || self.picker_open.get()
        {
            return;
        }
        let (removed, was_active) = {
            let mut preferences = self.preferences.borrow_mut();
            let before = preferences.imported_wallpapers.len();
            preferences.imported_wallpapers.retain(|item| item.id != id);
            let removed = preferences.imported_wallpapers.len() != before;
            let was_active = removed && preferences.artwork == id;
            if was_active {
                preferences.artwork = -1;
            }
            (removed, was_active)
        };
        if !removed {
            return;
        }
        if let Some(directory) = self.wallpaper_directory() {
            wallpaper::delete_imported(&directory, id);
        }
        self.save_preferences();
        self.sync_imported_wallpapers();
        if self.previewed_imported.get() == id {
            self.preview_imported_wallpaper(-1);
        }
        if self.panel.get_dialog() == 1 {
            self.panel.invoke_clear_deleted_wallpaper(id);
        }
        if was_active {
            self.panel.set_artwork(-1);
            self.sync_wallpaper();
        }
    }

    fn import_wallpaper(&self) {
        let Some(directory) = self.wallpaper_directory() else {
            return;
        };
        if self.panel.get_wallpaper_busy() || self.picker_open.get() {
            return;
        }
        let english = self.preferences.borrow().english;
        self.picker_open.set(true);
        self.panel.set_dialog_error("".into());
        self.panel.set_dialog_status("".into());
        self.panel.set_wallpaper_busy(true);
        if native::choose_wallpaper_async(self.panel.window(), english, move |picked| {
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| app.wallpaper_picked(directory, picked));
            });
        })
        .is_err()
        {
            self.picker_open.set(false);
            self.wallpaper_import_finished(None);
        }
    }

    fn wallpaper_picked(&self, directory: PathBuf, picked: std::io::Result<Option<PathBuf>>) {
        self.picker_open.set(false);
        let source = match picked {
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
        let Some(id) = self
            .preferences
            .borrow()
            .imported_wallpapers
            .iter()
            .map(|item| item.id)
            .max()
            .unwrap_or(FIRST_IMPORTED_ARTWORK - 1)
            .checked_add(1)
        else {
            self.wallpaper_import_finished(None);
            return;
        };
        let name = catalog::sanitize_display_name(
            source
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("Wallpaper"),
        );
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
            self.panel.set_dialog_status("".into());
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
            if applied {
                self.panel.set_dialog_error("".into());
                self.panel.set_dialog_status(
                    self.local("ตั้งวอลเปเปอร์ Windows แล้ว", "Windows wallpaper applied")
                        .into(),
                );
            } else {
                self.panel.set_dialog_status("".into());
                self.panel.set_dialog_error(
                    self.local(
                        "ตั้งวอลเปเปอร์ Windows ไม่สำเร็จ",
                        "Could not set the Windows wallpaper",
                    )
                    .into(),
                );
            }
        }
        if applied {
            self.wallpaper_changed();
        }
    }

    fn preview_theme(&self, theme: Theme) {
        self.previewed_theme.set(theme.index());
        self.paint_theme(theme);
        if theme == Theme::Glass && self.session.borrow().visibility.expanded {
            self.request_wallpaper();
        }
    }

    fn sync_wallpaper(&self) {
        if !self.session.borrow().visibility.expanded {
            return;
        }
        let (artwork, theme) = {
            let preferences = self.preferences.borrow();
            (preferences.artwork, preferences.theme)
        };
        if artwork >= 0 || theme == Theme::Glass {
            self.request_wallpaper();
        } else {
            self.clear_wallpaper_resources();
            self.paint_theme(theme);
        }
    }

    fn wallpaper_changed(&self) {
        if !self.session.borrow().visibility.expanded {
            return;
        }
        let (artwork, theme) = {
            let preferences = self.preferences.borrow();
            (preferences.artwork, preferences.theme)
        };
        let previewing_glass = self.panel.get_dialog() == 1
            && Theme::from_index(self.previewed_theme.get()) == Theme::Glass;
        if artwork < 0 && (theme == Theme::Glass || previewing_glass) {
            self.request_wallpaper();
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

    fn sync_native_window(&self, bounds: Option<panel_model::Rect>) -> bool {
        if !self.session.borrow().visibility.expanded {
            self.native_sync_timer.stop();
            self.pending_present_bounds.set(None);
            return false;
        }
        if native::attach_panel_hooks(self.panel.window(), panel_event) {
            self.native_sync_timer.stop();
            self.pending_present_bounds.set(None);
            let _ = native::present(self.panel.window(), bounds);
            if self.panel.get_dialog() == 0 {
                self.panel.invoke_focus_search();
            }
            return true;
        }
        self.pending_present_bounds.set(bounds);
        if !self.native_sync_timer.running() {
            let _ = slint::invoke_from_event_loop(|| {
                with_app(Self::retry_native_window_sync);
            });
            self.native_sync_timer
                .start(TimerMode::Repeated, Duration::from_millis(16), || {
                    with_app(Self::retry_native_window_sync);
                });
        }
        false
    }

    fn retry_native_window_sync(&self) {
        if !self.session.borrow().visibility.expanded {
            self.native_sync_timer.stop();
            self.pending_present_bounds.set(None);
            return;
        }
        let bounds = self.pending_present_bounds.get();
        if native::attach_panel_hooks(self.panel.window(), panel_event) {
            self.native_sync_timer.stop();
            self.pending_present_bounds.set(None);
            let _ = native::present(self.panel.window(), bounds);
            if self.panel.get_dialog() == 0 {
                self.panel.invoke_focus_search();
            }
        }
    }

    fn show(&self) {
        self.hibernate_timer.stop();
        self.last_blur_hide.set(None);
        let was_open = {
            let mut session = self.session.borrow_mut();
            let previous = session.visibility.expanded;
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
            self.filter(true, false);
        }
        self.panel.set_expanded(true);
        if !self.sync_native_window(bounds) && self.panel.get_dialog() == 0 {
            self.panel.invoke_focus_search();
        }
        if self.watcher.borrow().is_none() {
            *self.watcher.borrow_mut() = native::DesktopWatcher::start(|| {
                let _ = slint::invoke_from_event_loop(|| {
                    with_app(|app| {
                        if app.session.borrow().visibility.expanded {
                            app.refresh();
                        }
                    });
                });
            });
        }
        self.sync_wallpaper();
        self.maybe_auto_check_updates();
    }

    fn updates_directory(&self) -> Option<PathBuf> {
        self.preferences_path
            .as_deref()
            .and_then(Path::parent)
            .map(|path| path.join("Updates"))
            .or_else(|| {
                native::local_app_data_dir().map(|base| base.join("RustSpace").join("Updates"))
            })
    }

    fn maybe_auto_check_updates(&self) {
        if self.update_checked_session.get()
            || self.update_checking.get()
            || self.update_downloading.get()
        {
            return;
        }
        let (enabled, last_check) = {
            let prefs = self.preferences.borrow();
            (prefs.auto_check_updates, prefs.last_update_check)
        };
        if !enabled {
            return;
        }
        let now = unix_now();
        if now.saturating_sub(last_check) < updater::CHECK_INTERVAL_SECS {
            self.update_checked_session.set(true);
            return;
        }
        self.update_checked_session.set(true);
        self.preferences.borrow_mut().last_update_check = now;
        self.save_preferences();
        self.check_updates(true);
    }

    fn check_updates(&self, silent: bool) {
        if self.update_checking.get() || self.update_downloading.get() {
            return;
        }
        self.update_checking.set(true);
        if !silent {
            self.panel.set_update_busy(true);
            self.panel
                .set_update_status(self.local("กำลังตรวจสอบ…", "Checking…").into());
            self.update_checked_session.set(true);
            self.preferences.borrow_mut().last_update_check = unix_now();
            self.save_preferences();
        }
        let result = updater::check_latest(move |outcome| {
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| app.update_check_finished(silent, outcome));
            });
        });
        if let Err(error) = result {
            self.update_check_finished(silent, updater::CheckResult::Failed(error.to_string()));
        }
    }

    fn update_check_finished(&self, silent: bool, result: updater::CheckResult) {
        self.update_checking.set(false);
        self.panel.set_update_busy(self.update_downloading.get());
        match result {
            updater::CheckResult::UpToDate => {
                *self.available_update.borrow_mut() = None;
                self.panel.set_update_version("".into());
                if !silent {
                    self.panel.set_update_status(
                        self.local("เป็นเวอร์ชันล่าสุดแล้ว", "You're up to date").into(),
                    );
                }
            }
            updater::CheckResult::Available(info) => {
                let version = info.version.clone();
                *self.available_update.borrow_mut() = Some(info);
                self.panel.set_update_version(version.as_str().into());
                let status = if self.preferences.borrow().english {
                    format!("Update available: v{version}")
                } else {
                    format!("พบเวอร์ชันใหม่ v{version}")
                };
                self.panel.set_update_status(status.into());
            }
            updater::CheckResult::Failed(error) => {
                eprintln!("Rust Space update check: {error}");
                if !silent {
                    self.panel.set_update_status(
                        self.local(
                            "ตรวจสอบอัปเดตไม่สำเร็จ โปรดลองอีกครั้ง",
                            "Could not check for updates. Please try again.",
                        )
                        .into(),
                    );
                }
            }
        }
    }

    fn install_update(&self) {
        if self.update_downloading.get() || self.update_checking.get() {
            return;
        }
        let Some(release) = self.available_update.borrow().clone() else {
            return;
        };
        let Some(updates_dir) = self.updates_directory() else {
            let message = self.local(
                "ไม่พบโฟลเดอร์สำหรับดาวน์โหลดอัปเดต",
                "Could not locate the updates directory.",
            );
            self.panel.set_update_status(message.into());
            self.panel.set_message(message.into());
            return;
        };
        let version = release.version.clone();
        self.update_downloading.set(true);
        self.panel.set_update_busy(true);
        self.panel.set_message("".into());
        let status = if self.preferences.borrow().english {
            format!("Downloading & verifying v{version}…")
        } else {
            format!("กำลังดาวน์โหลดและตรวจ SHA-256 v{version}…")
        };
        self.panel.set_update_status(status.into());
        let result = updater::download_and_verify(release, updates_dir, move |outcome| {
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| app.update_download_finished(outcome));
            });
        });
        if let Err(error) = result {
            self.update_download_finished(Err(error.to_string()));
        }
    }

    fn update_download_finished(&self, result: Result<PathBuf, String>) {
        self.update_downloading.set(false);
        self.panel.set_update_busy(false);
        match result {
            Ok(msi_path) => {
                let _ = self.ipc.prepare_upgrade(self.host_hwnd);
                native::restore_windows_desktop_icons_if_hidden_by_app();
                match updater::launch_msi_upgrade(&msi_path) {
                    Ok(()) => {
                        let _ = slint::quit_event_loop();
                    }
                    Err(error) => {
                        eprintln!("Rust Space launch MSI upgrade: {error}");
                        let message = self.local(
                            "เปิดโปรแกรมติดตั้งอัปเดตไม่สำเร็จ",
                            "Could not launch the update installer.",
                        );
                        self.panel.set_update_status(message.into());
                        self.panel.set_message(message.into());
                    }
                }
            }
            Err(error) => {
                eprintln!("Rust Space update download: {error}");
                let message = if error.contains("SHA-256") {
                    self.local(
                        "ตรวจสอบความถูกต้อง SHA-256 ไม่ผ่าน ยกเลิกการอัปเดตแล้ว",
                        "SHA-256 verification failed. Update aborted.",
                    )
                } else {
                    self.local(
                        "ดาวน์โหลดอัปเดตไม่สำเร็จ โปรดลองอีกครั้ง",
                        "Could not download the update. Please try again.",
                    )
                };
                self.panel.set_update_status(message.into());
                self.panel.set_message(message.into());
            }
        }
    }

    fn open_release_notes(&self) {
        if let Some(info) = self.available_update.borrow().as_ref() {
            native::open_url(&info.html_url);
        }
    }

    fn dismiss_update(&self) {
        if self.update_downloading.get() {
            return;
        }
        self.panel.set_update_version("".into());
    }

    fn hide(&self) {
        if self.picker_open.get() || self.native_menu_open.get() {
            return;
        }
        let pending = {
            let mut session = self.session.borrow_mut();
            session.opening = None;
            session.visibility.close()
        };
        let Some(token) = pending else { return };
        self.native_sync_timer.stop();
        self.pending_present_bounds.set(None);
        self.icon_debounce_timer.stop();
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
            *self.watcher.borrow_mut() = None;
            let _ = self.panel.hide();
            self.clear_wallpaper_resources();
            self.panel.set_imported_preview(Image::default());
            {
                let mut session = self.session.borrow_mut();
                session.rendered = 0..0;
            }
            self.panel.set_tile_start(0);
            self.rendered_tiles.set_vec(Vec::new());
            native::trim_working_set();
            self.schedule_hibernation(HIBERNATE_DELAY);
        }
    }

    fn schedule_hibernation(&self, delay: Duration) {
        self.hibernate_timer
            .start(TimerMode::SingleShot, delay, || {
                with_app(Self::maybe_hibernate);
            });
    }

    fn maybe_hibernate(&self) {
        if !native::PanelIpc::is_host_alive(self.host_hwnd) {
            let _ = slint::quit_event_loop();
            return;
        }
        let session = self.session.borrow();
        let expanded = session.visibility.expanded;
        let check = HibernateCheck {
            expanded,
            dialog_open: self.panel.get_dialog() != 0,
            picker_open: self.picker_open.get(),
            native_menu_open: self.native_menu_open.get(),
            drag_active: self.drag_active.get(),
            update_checking: self.update_checking.get(),
            update_downloading: self.update_downloading.get(),
            wallpaper_busy: self.panel.get_wallpaper_busy(),
            opening: session.opening.is_some(),
            mutating: session.mutating.is_some(),
        };
        drop(session);
        if check.can_hibernate() {
            let _ = slint::quit_event_loop();
        } else if !expanded {
            self.schedule_hibernation(HIBERNATE_RETRY_DELAY);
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
        let (generation, show_loading) = {
            let mut session = self.session.borrow_mut();
            session.generation = session.generation.wrapping_add(1);
            session.opening = None;
            (session.generation, session.entries.is_empty())
        };
        if show_loading {
            self.panel.set_loading(true);
        }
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
        let rows = {
            let session = self.session.borrow();
            let preferences = self.preferences.borrow();
            let [red, green, blue] = PALETTE[0];
            let mut rows = Vec::with_capacity(preferences.categories.len() + 1);
            rows.push(CategoryTile {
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
            });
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
            rows
        };
        sync_vec_model(&self.categories_model, rows);
        self.sync_active_category();
    }

    fn sync_active_category(&self) {
        let active_id = self.session.borrow().category;
        let row_count = self.categories_model.row_count();
        if row_count == 0 {
            return;
        }
        let mut active = self.categories_model.row_data(0).unwrap_or_default();
        for row in 0..row_count {
            if let Some(tile) = self.categories_model.row_data(row)
                && tile.id == active_id
            {
                active = tile;
                break;
            }
        }
        self.panel.set_active_category(active.id);
        self.panel.set_active_name(active.name.clone());
        self.panel.set_category_count(active.count);
        self.panel.set_can_move(active.manual);
        let mut targets = Vec::new();
        for row in 0..row_count {
            if let Some(tile) = self.categories_model.row_data(row)
                && tile.manual
                && tile.id != active.id
            {
                targets.push(tile);
            }
        }
        sync_vec_model(&self.targets_model, targets);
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
        if session.category == id && session.import_target.is_none() {
            return;
        }
        session.category = id;
        session.selection.clear();
        session.select_mode = false;
        session.import_target = None;
        drop(session);
        self.panel.set_message("".into());
        self.sync_active_category();
        self.sync_selection();
        self.filter(true, false);
        if self.panel.get_dialog() == 0 {
            self.panel.invoke_focus_search();
        }
    }

    fn search_in_all(&self) {
        {
            let mut session = self.session.borrow_mut();
            session.category = ALL;
            session.selection.clear();
            session.select_mode = false;
            session.import_target = None;
        }
        self.panel.set_message("".into());
        self.sync_active_category();
        self.sync_selection();
        self.filter(true, false);
        if self.panel.get_dialog() == 0 {
            self.panel.invoke_focus_search();
        }
    }

    fn change_sort(&self, order: i32) {
        let clamped = order.clamp(0, 3);
        {
            let mut preferences = self.preferences.borrow_mut();
            if preferences.sort_order == clamped {
                return;
            }
            preferences.sort_order = clamped;
        }
        self.panel.set_sort_order(clamped);
        self.save_preferences();
        self.filter(true, false);
    }

    fn filter(&self, reset_scroll: bool, debounce_icons: bool) {
        let query = catalog::normalized(self.panel.get_query().as_str());
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut session = self.session.borrow_mut();
        let preferences = self.preferences.borrow();
        let all = session.category == ALL;
        let sort_order = preferences.sort_order.clamp(0, 3);
        let category = preferences
            .categories
            .iter()
            .find(|category| category.id == session.category);
        let mut scores = if terms.is_empty() {
            Vec::new()
        } else {
            vec![0u32; session.entries.len()]
        };
        let mut visible = Vec::new();
        for (index, entry) in session.entries.iter().enumerate() {
            if !(all || category.is_some_and(|category| category.contains(&entry.file))) {
                continue;
            }
            if let Some(score) = entry.file.search_score(&terms) {
                if !scores.is_empty() {
                    scores[index] = score;
                }
                visible.push(index);
            }
        }
        catalog::sort_indices(&session.entries, &mut visible, sort_order);
        if !terms.is_empty() {
            visible.sort_by(|&a, &b| scores[b].cmp(&scores[a]));
        }
        session.visible = visible;
        let count = session.visible.len() as i32;
        session.rendered = 0..0;
        drop(preferences);
        drop(session);
        self.panel.set_selected(-1);
        self.panel.set_tile_count(count);
        if reset_scroll {
            self.panel.invoke_reset_scroll();
        }
        self.render_viewport(true, debounce_icons);
    }

    fn schedule_viewport(&self) {
        if self.viewport_pending.replace(true) {
            return;
        }
        Timer::single_shot(Duration::ZERO, || {
            with_app(|app| {
                app.viewport_pending.set(false);
                app.render_viewport(false, false);
            })
        });
    }

    fn render_viewport(&self, force: bool, debounce_icons: bool) {
        let mut session = self.session.borrow_mut();
        let len = session.visible.len();
        let columns = self.panel.get_columns().max(1) as usize;
        let overscan = 2 * columns;
        let first_visible = (self.panel.get_first_visible().max(0) as usize).min(len);
        let start = first_visible.saturating_sub(overscan);
        let end =
            (first_visible + self.panel.get_visible_capacity().max(1) as usize + overscan).min(len);
        let range = start..end;
        if !force && range == session.rendered {
            return;
        }
        let rows: Vec<_> = session.visible[range.clone()]
            .iter()
            .map(|&index| rendered_tile_for(&session, index))
            .collect();
        session.rendered = range;
        drop(session);
        self.panel.set_tile_start(start as i32);
        sync_vec_model(&self.rendered_tiles, rows);
        if debounce_icons {
            self.icon_debounce_timer.start(
                TimerMode::SingleShot,
                Duration::from_millis(ICON_DEBOUNCE_MS),
                || with_app(Self::request_viewport_icons),
            );
        } else {
            self.icon_debounce_timer.stop();
            self.request_viewport_icons();
        }
    }

    fn request_viewport_icons(&self) {
        let edge = self.icon_edge();
        let thumb_edge = self.thumbnail_edge();
        let prefer_shell = self.panel.get_icon_style() == 1;
        let loading = self.panel.get_loading();
        let (generation, requests, rehydrated_updates) = {
            let mut session = self.session.borrow_mut();
            if !session.visibility.expanded || loading {
                return;
            }
            if session.icon_edge != edge {
                session.icon_edge = edge;
            }
            if session.thumbnail_edge != thumb_edge {
                session.thumbnail_edge = thumb_edge;
            }
            let preferences = self.preferences.borrow();
            let indices: Vec<usize> = session.visible[session.rendered.clone()].to_vec();
            let mut requests = Vec::new();
            let mut rehydrated = Vec::new();
            for (slot, index) in indices.into_iter().enumerate() {
                let kind = session.entries[index].tile.kind;
                if !entry_needs_icon(kind, prefer_shell) {
                    continue;
                }
                let is_thumbnail = entry_uses_thumbnail(kind, prefer_shell);
                let target_edge = if is_thumbnail { thumb_edge } else { edge };
                let has_icon = session.entries[index].tile.has_icon;
                let identity = session.entries[index].file.identity.clone();
                if has_icon {
                    if let Some(id) = identity.as_deref() {
                        session.icon_cache.touch(&(
                            catalog::identity_key(id),
                            target_edge,
                            is_thumbnail,
                        ));
                    }
                    continue;
                }
                if session.entries[index].icon_requested {
                    continue;
                }
                if let Some(id) = identity.as_deref() {
                    let key = catalog::identity_key(id);
                    let should_reduce =
                        !is_thumbnail && is_icon_reduced(&preferences.reduced_icons, id);
                    if let Some(cached) =
                        session
                            .icon_cache
                            .get_and_touch(&(key, target_edge, is_thumbnail))
                    {
                        let original = cached.original.clone();
                        let icon = if should_reduce {
                            cached.reduced.clone().unwrap_or_else(|| original.clone())
                        } else {
                            original.clone()
                        };
                        let border_removed = cached.border_removed;
                        let entry = &mut session.entries[index];
                        entry.original_icon = original;
                        entry.icon_border_removed = border_removed;
                        entry.tile.icon = icon;
                        entry.tile.has_icon = true;
                        entry.icon_requested = true;
                        let tile = rendered_tile_for(&session, index);
                        rehydrated.push((slot, tile));
                        continue;
                    }
                    session.entries[index].icon_requested = true;
                    requests.push(IconRequest {
                        index,
                        edge: target_edge,
                        reduce_plate: should_reduce,
                        thumbnail: is_thumbnail,
                    });
                } else {
                    session.entries[index].icon_requested = true;
                    requests.push(IconRequest {
                        index,
                        edge: target_edge,
                        reduce_plate: false,
                        thumbnail: is_thumbnail,
                    });
                }
            }
            (session.generation, requests, rehydrated)
        };
        for (slot, tile) in rehydrated_updates {
            self.rendered_tiles.set_row_data(slot, tile);
        }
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
        self.render_viewport(true, false);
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
        self.sync_active_category();
        self.sync_selection();
        self.filter(true, false);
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
        self.render_viewport(true, false);
    }

    fn remove_selected_from_category(&self) {
        let (category_id, keys) = {
            let session = self.session.borrow();
            let keys: Vec<String> = session
                .selection
                .iter()
                .filter_map(|&index| session.entries.get(index)?.file.identity.clone())
                .collect();
            (session.category, keys)
        };
        if keys.is_empty() {
            return;
        }
        let removed_any = {
            let mut preferences = self.preferences.borrow_mut();
            let Some(category) = preferences
                .categories
                .iter_mut()
                .find(|category| category.id == category_id && category.is_manual())
            else {
                return;
            };
            let mut changed = false;
            for key in &keys {
                if category.remove(key) {
                    changed = true;
                }
            }
            changed
        };
        if !removed_any {
            return;
        }
        {
            let mut session = self.session.borrow_mut();
            session.selection.clear();
            session.select_mode = false;
        }
        self.save_preferences();
        self.sync_categories();
        self.sync_selection();
        self.filter(false, false);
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
            self.update_rendered_entry(index);
            return;
        }
        if session.opening.is_some() {
            return;
        }
        session.request_serial = session.request_serial.wrapping_add(1);
        let (request, generation) = (session.request_serial, session.generation);
        native::lower_window(self.panel.window());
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

    fn tile_clicked(&self, visible: i32, ctrl: bool) {
        if visible < 0 {
            let had_selection = {
                let mut session = self.session.borrow_mut();
                let had = !session.selection.is_empty();
                session.selection.clear();
                had
            };
            self.panel.set_selected(-1);
            if had_selection {
                self.sync_selection();
                self.render_viewport(true, false);
            }
            return;
        }
        let Ok(visible_idx) = usize::try_from(visible) else {
            return;
        };
        let mut session = self.session.borrow_mut();
        if !session.visibility.expanded || self.panel.get_loading() || self.panel.get_dialog() != 0
        {
            return;
        }
        let Some(&index) = session.visible.get(visible_idx) else {
            return;
        };
        if ctrl {
            if session.selection.is_empty()
                && let Ok(previous) = usize::try_from(self.panel.get_selected())
                && previous != visible_idx
                && let Some(&prev_index) = session.visible.get(previous)
            {
                session.selection.insert(prev_index);
            }
            if !session.selection.insert(index) {
                session.selection.remove(&index);
            }
            drop(session);
            self.panel.set_selected(visible);
            self.sync_selection();
            self.render_viewport(true, false);
        } else {
            let had_selection = !session.selection.is_empty();
            session.selection.clear();
            drop(session);
            self.panel.set_selected(visible);
            if had_selection {
                self.sync_selection();
                self.render_viewport(true, false);
            }
        }
    }

    fn show_toast(&self, notice: &'static str) {
        self.panel.set_message(notice.into());
        self.message_timer
            .start(TimerMode::SingleShot, Duration::from_secs(2), move || {
                with_app(|app| {
                    if app.panel.get_message().as_str() == notice {
                        app.panel.set_message("".into());
                    }
                });
            });
    }

    fn selected_entry_indices(&self) -> Vec<usize> {
        let session = self.session.borrow();
        if !session.selection.is_empty() {
            return session.selection.iter().copied().collect();
        }
        usize::try_from(self.panel.get_selected())
            .ok()
            .and_then(|row| session.visible.get(row).copied())
            .into_iter()
            .collect()
    }

    fn target_entry_indices(&self, visible: i32) -> Vec<usize> {
        let session = self.session.borrow();
        let Some(&clicked) = usize::try_from(visible)
            .ok()
            .and_then(|row| session.visible.get(row))
        else {
            return Vec::new();
        };
        if session.selection.contains(&clicked) {
            session.selection.iter().copied().collect()
        } else {
            vec![clicked]
        }
    }

    fn tile_action(&self, visible: i32, action: &str) {
        match action {
            "open" => self.activate(visible),
            "runas" => self.open_with_verb(visible, "runas"),
            "properties" => self.open_with_verb(visible, "properties"),
            "reveal" => self.reveal_item(visible),
            "copy-path" => self.copy_item_path(visible),
            "copy" => self.copy_entries(&self.target_entry_indices(visible), false),
            "cut" => self.copy_entries(&self.target_entry_indices(visible), true),
            "assign" => self.assign_single_item(visible),
            "remove-from-category" => self.remove_single_from_category(visible),
            "inspect-icon" => self.inspect_icon(visible),
            "empty-recycle-bin" => self.empty_recycle_bin(),
            "recycle" => self.delete_entries(self.target_entry_indices(visible), false),
            "native-menu" => self.show_native_context_menu(visible, false),
            "native-menu-extended" => self.show_native_context_menu(visible, true),
            _ => {}
        }
    }

    fn show_native_context_menu(&self, visible: i32, extended: bool) {
        if self.native_menu_open.get() {
            return;
        }
        let Ok(visible) = usize::try_from(visible) else {
            return;
        };
        let mut session = self.session.borrow_mut();
        if !session.visibility.expanded
            || self.panel.get_loading()
            || self.panel.get_dialog() != 0
            || session.opening.is_some()
            || session.mutating.is_some()
            || session.native_menu.is_some()
        {
            return;
        }
        let Some(&index) = session.visible.get(visible) else {
            return;
        };
        session.request_serial = session.request_serial.wrapping_add(1);
        let (request, generation) = (session.request_serial, session.generation);
        self.native_menu_open.set(true);
        session.native_menu = Some(request);
        native::lower_window(self.panel.window());
        if self
            .shell
            .send(Command::ShowNativeContextMenu {
                generation,
                index,
                extended,
                request,
            })
            .is_err()
        {
            self.native_menu_open.set(false);
            session.native_menu = None;
        }
    }

    fn start_drag(&self, visible: i32) {
        if self.drag_active.get() || self.native_menu_open.get() || self.picker_open.get() {
            return;
        }
        let indices = self.target_entry_indices(visible);
        if indices.is_empty() {
            return;
        }
        let mut session = self.session.borrow_mut();
        if !session.visibility.expanded
            || self.panel.get_loading()
            || self.panel.get_dialog() != 0
            || session.opening.is_some()
            || session.mutating.is_some()
            || session.native_menu.is_some()
            || session.dragging.is_some()
        {
            return;
        }
        session.request_serial = session.request_serial.wrapping_add(1);
        let (request, generation) = (session.request_serial, session.generation);
        self.drag_active.set(true);
        session.dragging = Some(request);
        drop(session);
        native::release_capture();
        native::lower_window(self.panel.window());
        if self
            .shell
            .send(Command::StartDrag {
                generation,
                indices,
                request,
            })
            .is_err()
        {
            self.drag_active.set(false);
            self.session.borrow_mut().dragging = None;
        }
    }

    fn add_identities_to_manual_category(&self, category_id: i32, identities: &[String]) -> bool {
        if identities.is_empty() {
            return false;
        }
        let added_any = {
            let mut preferences = self.preferences.borrow_mut();
            let Some(category) = preferences
                .categories
                .iter_mut()
                .find(|category| category.id == category_id && category.is_manual())
            else {
                return false;
            };
            let mut changed = false;
            for identity in identities {
                if category.add(identity) {
                    changed = true;
                }
            }
            changed
        };
        if added_any {
            self.save_preferences();
            self.sync_categories();
        }
        added_any
    }

    fn files_dropped(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() || self.drag_active.get() {
            return;
        }
        let (expanded, active_category, busy) = {
            let session = self.session.borrow();
            (
                session.visibility.expanded,
                session.category,
                session.opening.is_some() || session.mutating.is_some(),
            )
        };
        if !expanded || self.panel.get_dialog() != 0 || busy {
            return;
        }
        let user_desktop = native::user_desktop_dir();
        let mut desktop_dirs = Vec::new();
        if let Some(dir) = &user_desktop {
            desktop_dirs.push(dir.clone());
        }
        if let Some(dir) = native::public_desktop_dir() {
            desktop_dirs.push(dir);
        }
        let (on_desktop, external) = partition_dropped_paths(paths, &desktop_dirs);
        let manual_category = self
            .preferences
            .borrow()
            .categories
            .iter()
            .any(|category| category.id == active_category && category.is_manual())
            .then_some(active_category);

        let mut added_local = false;
        if let Some(category_id) = manual_category
            && !on_desktop.is_empty()
        {
            let local_identities: Vec<String> = on_desktop
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            added_local = self.add_identities_to_manual_category(category_id, &local_identities);
        }

        if external.is_empty() {
            if added_local {
                self.filter(false, false);
                self.show_toast(self.local("เพิ่มลงในหมวดแล้ว", "Added to category"));
            }
            return;
        }

        let pending_category_identities = manual_category.and_then(|category_id| {
            let desktop_dir = user_desktop.as_ref()?;
            let expected: Vec<String> = external
                .iter()
                .filter_map(|path| path.file_name().map(|name| desktop_dir.join(name)))
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            (!expected.is_empty()).then_some((category_id, expected))
        });

        let mut session = self.session.borrow_mut();
        if session.mutating.is_some() {
            return;
        }
        session.request_serial = session.request_serial.wrapping_add(1);
        let request = session.request_serial;
        session.pending_drop_category = pending_category_identities;
        native::lower_window(self.panel.window());
        if self
            .shell
            .send(Command::PasteFiles {
                sources: external,
                cut: false,
                request,
            })
            .is_ok()
        {
            session.mutating = Some((request, MutationKind::Paste { cut: false }));
        } else {
            session.pending_drop_category = None;
        }
    }

    fn sync_desktop_icons(&self, hidden: bool) {
        self.preferences.borrow_mut().hide_desktop_icons = hidden;
        self.panel.set_hide_desktop_icons(hidden);
    }

    fn empty_action(&self, action: &str) {
        match action {
            "new-folder" => {
                self.panel.set_dialog_error("".into());
                self.panel.set_item_dialog_mode(2);
                self.panel.set_item_dialog_value("".into());
                self.panel.set_dialog(6);
            }
            "new-file" => {
                self.panel.set_dialog_error("".into());
                self.panel.set_item_dialog_mode(3);
                self.panel.set_item_dialog_value("".into());
                self.panel.set_dialog(6);
            }
            "paste" => self.paste_files(),
            "refresh" => self.refresh(),
            "open-desktop" => {
                if let Some(dir) = native::user_desktop_dir() {
                    native::lower_window(self.panel.window());
                    native::open_folder_in_explorer(&dir);
                    self.hide();
                }
            }
            _ => {}
        }
    }

    fn check_clipboard(&self) {
        self.panel.set_can_paste(native::clipboard_has_files());
    }

    fn copy_selected(&self, cut: bool) {
        let indices = self.selected_entry_indices();
        self.copy_entries(&indices, cut);
    }

    fn copy_entries(&self, indices: &[usize], cut: bool) {
        let (paths, keys) = {
            let session = self.session.borrow();
            let mut paths = Vec::new();
            let mut keys = BTreeSet::new();
            for &index in indices {
                if let Some(entry) = session.entries.get(index)
                    && let Some(path) = &entry.file.path
                {
                    paths.push(path.clone());
                    if let Some(identity) = &entry.file.identity {
                        keys.insert(catalog::identity_key(identity));
                    }
                }
            }
            (paths, keys)
        };
        if paths.is_empty() {
            return;
        }
        if native::copy_files_to_clipboard(&paths, cut) {
            {
                let mut session = self.session.borrow_mut();
                if cut {
                    session.cut_identities = keys;
                } else {
                    session.cut_identities.clear();
                }
            }
            self.render_viewport(true, false);
            let notice = if cut {
                self.local("ตัดรายการไปยังคลิปบอร์ดแล้ว", "Cut to clipboard")
            } else {
                self.local("คัดลอกรายการไปยังคลิปบอร์ดแล้ว", "Copied to clipboard")
            };
            self.show_toast(notice);
        } else {
            self.panel.set_message(
                self.local("คัดลอกไฟล์ไม่สำเร็จ", "Could not copy files to clipboard")
                    .into(),
            );
        }
    }

    fn paste_files(&self) {
        let Some((sources, cut)) = native::read_clipboard_files() else {
            self.show_toast(self.local("ไม่มีไฟล์ในคลิปบอร์ด", "No files in clipboard"));
            return;
        };
        let mut session = self.session.borrow_mut();
        if !session.visibility.expanded
            || self.panel.get_loading()
            || self.panel.get_dialog() != 0
            || session.opening.is_some()
            || session.mutating.is_some()
        {
            return;
        }
        session.request_serial = session.request_serial.wrapping_add(1);
        let request = session.request_serial;
        native::lower_window(self.panel.window());
        if self
            .shell
            .send(Command::PasteFiles {
                sources,
                cut,
                request,
            })
            .is_ok()
        {
            session.mutating = Some((request, MutationKind::Paste { cut }));
        }
    }

    fn open_rename_dialog(&self, visible: i32) {
        let Ok(visible_idx) = usize::try_from(visible) else {
            return;
        };
        let (index, initial_name) = {
            let session = self.session.borrow();
            let Some(&index) = session.visible.get(visible_idx) else {
                return;
            };
            let Some(entry) = session.entries.get(index) else {
                return;
            };
            let Some(path) = entry.file.path.as_deref() else {
                return;
            };
            let initial = std::path::Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .map_or_else(|| entry.file.name.clone(), str::to_owned);
            (index, initial)
        };
        self.session.borrow_mut().pending_rename_index = Some(index);
        self.panel.set_dialog_error("".into());
        self.panel.set_item_dialog_mode(1);
        self.panel.set_item_dialog_value(initial_name.into());
        self.panel.set_dialog(6);
    }

    fn localize_filename_error(&self, code: &str) -> &'static str {
        match code {
            "empty" => self.local("กรุณาใส่ชื่อ", "Please enter a name"),
            "invalid_chars" => self.local(
                "ชื่อต้องไม่มีอักขระ \\ / : * ? \" < > |",
                "Name cannot contain \\ / : * ? \" < > |",
            ),
            "trailing_dot" => self.local("ชื่อต้องไม่ลงท้ายด้วยจุด", "Name cannot end with a period"),
            "reserved" => self.local(
                "ชื่อนี้สงวนไว้โดยระบบ Windows",
                "This name is reserved by Windows",
            ),
            "too_long" => self.local("ชื่อยาวเกินไป", "Name is too long"),
            "exists" => self.local(
                "มีไฟล์หรือโฟลเดอร์ชื่อนี้อยู่แล้ว",
                "An item with that name already exists",
            ),
            _ => self.local("ชื่อไฟล์ไม่ถูกต้อง", "Invalid file name"),
        }
    }

    fn submit_item_dialog(&self, mode: i32, raw_name: &str) {
        let clean = match desktop::validate_filename(raw_name) {
            Ok(name) => name,
            Err(code) => {
                self.panel
                    .set_dialog_error(self.localize_filename_error(&code).into());
                return;
            }
        };
        let mut session = self.session.borrow_mut();
        if session.mutating.is_some() {
            return;
        }
        session.request_serial = session.request_serial.wrapping_add(1);
        let request = session.request_serial;
        let generation = session.generation;
        match mode {
            1 => {
                let Some(index) = session.pending_rename_index else {
                    drop(session);
                    self.panel.invoke_close_dialog();
                    return;
                };
                if self
                    .shell
                    .send(Command::RenameItem {
                        generation,
                        index,
                        new_name: clean,
                        request,
                    })
                    .is_ok()
                {
                    session.mutating = Some((request, MutationKind::Rename));
                }
            }
            2 | 3 => {
                let is_folder = mode == 2;
                if self
                    .shell
                    .send(Command::CreateItem {
                        name: clean,
                        is_folder,
                        request,
                    })
                    .is_ok()
                {
                    session.mutating = Some((request, MutationKind::Create { is_folder }));
                }
            }
            _ => {}
        }
    }

    fn delete_selected(&self, permanent: bool) {
        let indices = self.selected_entry_indices();
        self.delete_entries(indices, permanent);
    }

    fn delete_entries(&self, indices: Vec<usize>, permanent: bool) {
        let deletable: Vec<usize> = {
            let session = self.session.borrow();
            indices
                .into_iter()
                .filter(|&index| {
                    session
                        .entries
                        .get(index)
                        .is_some_and(|entry| entry.file.path.is_some())
                })
                .collect()
        };
        if deletable.is_empty() {
            return;
        }
        if permanent {
            let label = {
                let session = self.session.borrow();
                let english = self.preferences.borrow().english;
                if deletable.len() == 1 {
                    let name = session
                        .entries
                        .get(deletable[0])
                        .map_or("", |entry| entry.file.name.as_str());
                    if english {
                        format!(
                            "Permanently delete “{name}”? This cannot be undone and will not go to the Recycle Bin."
                        )
                    } else {
                        format!("ลบ “{name}” แบบถาวรโดยไม่ส่งลงถังขยะ? การกระทำนี้ไม่สามารถย้อนกลับได้")
                    }
                } else if english {
                    format!(
                        "Permanently delete {} items? This cannot be undone and will not go to the Recycle Bin.",
                        deletable.len()
                    )
                } else {
                    format!(
                        "ลบ {} รายการแบบถาวรโดยไม่ส่งลงถังขยะ? การกระทำนี้ไม่สามารถย้อนกลับได้",
                        deletable.len()
                    )
                }
            };
            self.session.borrow_mut().pending_permanent_delete = deletable;
            self.panel.set_dialog_error("".into());
            self.panel.set_permanent_delete_label(label.into());
            self.panel.set_dialog(7);
            return;
        }
        let mut session = self.session.borrow_mut();
        if !session.visibility.expanded
            || self.panel.get_loading()
            || self.panel.get_dialog() != 0
            || session.opening.is_some()
            || session.mutating.is_some()
        {
            return;
        }
        session.request_serial = session.request_serial.wrapping_add(1);
        let (request, generation) = (session.request_serial, session.generation);
        native::lower_window(self.panel.window());
        if self
            .shell
            .send(Command::DeleteItems {
                generation,
                indices: deletable,
                permanent: false,
                request,
            })
            .is_ok()
        {
            session.mutating = Some((request, MutationKind::Delete { permanent: false }));
        }
    }

    fn confirm_permanent_delete(&self) {
        let mut session = self.session.borrow_mut();
        if session.mutating.is_some() {
            return;
        }
        let indices = std::mem::take(&mut session.pending_permanent_delete);
        if indices.is_empty() {
            drop(session);
            self.panel.invoke_close_dialog();
            return;
        }
        session.request_serial = session.request_serial.wrapping_add(1);
        let (request, generation) = (session.request_serial, session.generation);
        if self
            .shell
            .send(Command::DeleteItems {
                generation,
                indices,
                permanent: true,
                request,
            })
            .is_ok()
        {
            session.mutating = Some((request, MutationKind::Delete { permanent: true }));
        }
    }

    fn empty_recycle_bin(&self) {
        let mut session = self.session.borrow_mut();
        if !session.visibility.expanded
            || self.panel.get_loading()
            || self.panel.get_dialog() != 0
            || session.opening.is_some()
            || session.mutating.is_some()
        {
            return;
        }
        session.request_serial = session.request_serial.wrapping_add(1);
        let request = session.request_serial;
        native::lower_window(self.panel.window());
        if self
            .shell
            .send(Command::EmptyRecycleBin { request })
            .is_ok()
        {
            session.mutating = Some((request, MutationKind::EmptyRecycleBin));
        }
    }

    fn open_with_verb(&self, visible: i32, verb: &str) {
        let Ok(visible) = usize::try_from(visible) else {
            return;
        };
        let mut session = self.session.borrow_mut();
        if !session.visibility.expanded
            || self.panel.get_loading()
            || self.panel.get_dialog() != 0
            || session.opening.is_some()
        {
            return;
        }
        let Some(&index) = session.visible.get(visible) else {
            return;
        };
        session.request_serial = session.request_serial.wrapping_add(1);
        let (request, generation) = (session.request_serial, session.generation);
        native::lower_window(self.panel.window());
        if self
            .shell
            .send(Command::OpenVerb {
                generation,
                index,
                verb: verb.to_owned(),
                request,
            })
            .is_ok()
        {
            session.opening = Some(request);
            self.panel.set_launching(true);
        }
    }

    fn reveal_item(&self, visible: i32) {
        let Ok(visible) = usize::try_from(visible) else {
            return;
        };
        let mut session = self.session.borrow_mut();
        if !session.visibility.expanded
            || self.panel.get_loading()
            || self.panel.get_dialog() != 0
            || session.opening.is_some()
        {
            return;
        }
        let Some(&index) = session.visible.get(visible) else {
            return;
        };
        session.request_serial = session.request_serial.wrapping_add(1);
        let (request, generation) = (session.request_serial, session.generation);
        native::lower_window(self.panel.window());
        if self
            .shell
            .send(Command::Reveal {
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

    fn copy_item_path(&self, visible: i32) {
        let text = {
            let session = self.session.borrow();
            usize::try_from(visible)
                .ok()
                .and_then(|row| session.visible.get(row))
                .and_then(|&index| session.entries.get(index))
                .and_then(|entry| {
                    entry
                        .file
                        .path
                        .clone()
                        .or_else(|| entry.file.identity.clone())
                })
        };
        let Some(text) = text else {
            return;
        };
        if native::copy_text_to_clipboard(&text) {
            self.show_toast(self.local("คัดลอกเส้นทางแล้ว", "Path copied"));
        } else {
            self.panel.set_message(
                self.local("คัดลอกเส้นทางไม่สำเร็จ", "Could not copy path")
                    .into(),
            );
        }
        self.panel.invoke_focus_search();
    }

    fn assign_single_item(&self, visible: i32) {
        let Ok(visible) = usize::try_from(visible) else {
            return;
        };
        {
            let mut session = self.session.borrow_mut();
            let Some(&index) = session.visible.get(visible) else {
                return;
            };
            session.selection.clear();
            session.selection.insert(index);
        }
        self.sync_selection();
        self.panel.set_dialog_error("".into());
        self.panel.set_dialog_status("".into());
        self.panel.set_dialog(3);
    }

    fn remove_single_from_category(&self, visible: i32) {
        let Ok(visible) = usize::try_from(visible) else {
            return;
        };
        let (category_id, key) = {
            let session = self.session.borrow();
            let key = session
                .visible
                .get(visible)
                .and_then(|&index| session.entries.get(index))
                .and_then(|entry| entry.file.identity.clone());
            (session.category, key)
        };
        let Some(key) = key else {
            return;
        };
        let removed = {
            let mut preferences = self.preferences.borrow_mut();
            preferences
                .categories
                .iter_mut()
                .find(|category| category.id == category_id && category.is_manual())
                .is_some_and(|category| category.remove(&key))
        };
        if !removed {
            return;
        }
        self.save_preferences();
        self.sync_categories();
        self.filter(false, false);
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
        self.panel.set_dialog_status("".into());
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
            self.sync_categories();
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
            self.filter(true, false);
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
        self.sync_categories();
        self.panel.invoke_close_dialog();
        self.select_category(destination);
    }

    fn desktop_event(&self, event: Event) {
        match event {
            Event::Snapshot { generation, result } => {
                let edge = self.icon_edge();
                let thumb_edge = self.thumbnail_edge();
                let prefer_shell = self.panel.get_icon_style() == 1;
                let mut session = self.session.borrow_mut();
                if generation != session.generation {
                    return;
                }
                let was_empty = session.entries.is_empty();
                session.icon_edge = edge;
                session.thumbnail_edge = thumb_edge;
                match result {
                    Ok(files) => {
                        let preferences = self.preferences.borrow();
                        let mut entries = Vec::with_capacity(files.len());
                        for file in files {
                            let mut tile = build_tile(&file);
                            let mut original_icon = Image::default();
                            let mut icon_border_removed = false;
                            let mut icon_requested = false;
                            if let Some(identity) = file.identity.as_deref()
                                && entry_needs_icon(tile.kind, prefer_shell)
                            {
                                let key = catalog::identity_key(identity);
                                let is_thumbnail = entry_uses_thumbnail(tile.kind, prefer_shell);
                                let cache_edge = if is_thumbnail { thumb_edge } else { edge };
                                if let Some(cached) = session.icon_cache.get_and_touch(&(
                                    key,
                                    cache_edge,
                                    is_thumbnail,
                                )) {
                                    let should_reduce = !is_thumbnail
                                        && is_icon_reduced(&preferences.reduced_icons, identity);
                                    original_icon = cached.original.clone();
                                    icon_border_removed = cached.border_removed;
                                    tile.icon = if should_reduce {
                                        cached
                                            .reduced
                                            .clone()
                                            .unwrap_or_else(|| original_icon.clone())
                                    } else {
                                        original_icon.clone()
                                    };
                                    tile.has_icon = true;
                                    icon_requested = true;
                                }
                            }
                            entries.push(Entry {
                                file,
                                tile,
                                icon_requested,
                                original_icon,
                                icon_border_removed,
                            });
                        }
                        drop(preferences);
                        session.entries = entries;
                        session.selection.clear();
                        drop(session);
                        self.panel.set_loading(false);
                        self.sync_categories();
                        self.sync_selection();
                        self.filter(was_empty, false);
                    }
                    Err(error) => {
                        session.entries.clear();
                        session.selection.clear();
                        drop(session);
                        self.shell_failed(&error);
                        self.sync_categories();
                        self.sync_selection();
                        self.filter(true, false);
                    }
                }
            }
            Event::Icon {
                generation,
                index,
                edge,
                thumbnail,
                icon,
            } => {
                let prefer_shell = self.panel.get_icon_style() == 1;
                let mut session = self.session.borrow_mut();
                if generation != session.generation || index >= session.entries.len() {
                    return;
                }
                let icon_edge = if session.icon_edge > 0 {
                    session.icon_edge
                } else {
                    self.icon_edge()
                };
                let thumb_edge = if session.thumbnail_edge > 0 {
                    session.thumbnail_edge
                } else {
                    self.thumbnail_edge()
                };
                let original_pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &icon.rgba,
                    icon.width,
                    icon.height,
                );
                let original_icon = Image::from_rgba8_premultiplied(original_pixels);
                let reduced_icon = icon.reduced_rgba.as_deref().map(|rgba| {
                    let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                        rgba,
                        icon.width,
                        icon.height,
                    );
                    Image::from_rgba8_premultiplied(pixels)
                });
                let base_bytes = icon.rgba.len();
                let bytes = if reduced_icon.is_some() {
                    base_bytes.saturating_mul(2)
                } else {
                    base_bytes
                };
                let identity = session.entries[index].file.identity.clone();
                let matches_current_mode =
                    entry_uses_thumbnail(session.entries[index].tile.kind, prefer_shell)
                        == thumbnail;
                if matches_current_mode {
                    let should_reduce = !thumbnail
                        && identity.as_deref().is_some_and(|id| {
                            is_icon_reduced(&self.preferences.borrow().reduced_icons, id)
                        });
                    let tile_icon = if should_reduce {
                        reduced_icon
                            .clone()
                            .unwrap_or_else(|| original_icon.clone())
                    } else {
                        original_icon.clone()
                    };
                    let entry = &mut session.entries[index];
                    entry.original_icon = original_icon.clone();
                    entry.icon_border_removed = icon.border_removed;
                    entry.tile.icon = tile_icon;
                    entry.tile.has_icon = true;
                }
                let evicted_keys = if let Some(id) = identity.as_deref() {
                    session.icon_cache.insert(
                        (catalog::identity_key(id), edge, thumbnail),
                        CachedIcon {
                            original: original_icon,
                            reduced: reduced_icon,
                            border_removed: icon.border_removed,
                            base_bytes,
                            bytes,
                        },
                    )
                } else {
                    Vec::new()
                };
                let evicted_indices = clear_evicted_entries(
                    &mut session.entries,
                    &evicted_keys,
                    icon_edge,
                    thumb_edge,
                    prefer_shell,
                    matches_current_mode.then_some(index),
                );
                let rendered_slice = &session.visible[session.rendered.clone()];
                let updates: Vec<_> = matches_current_mode
                    .then_some(index)
                    .into_iter()
                    .chain(evicted_indices)
                    .filter_map(|entry_index| {
                        let slot = rendered_slice.iter().position(|&vis| vis == entry_index)?;
                        let tile = rendered_tile_for(&session, entry_index);
                        Some((slot, tile))
                    })
                    .collect();
                drop(session);
                for (slot, tile) in updates {
                    self.rendered_tiles.set_row_data(slot, tile);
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
            Event::Mutated { request, result } => {
                let (kind, pending_drop) = {
                    let mut session = self.session.borrow_mut();
                    match session.mutating {
                        Some((pending, kind)) if pending == request => {
                            session.mutating = None;
                            (kind, session.pending_drop_category.take())
                        }
                        _ => return,
                    }
                };
                match result {
                    Ok(()) => {
                        if matches!(kind, MutationKind::Paste { cut: true }) {
                            self.session.borrow_mut().cut_identities.clear();
                        }
                        if let Some((category_id, identities)) = pending_drop {
                            let _ =
                                self.add_identities_to_manual_category(category_id, &identities);
                        }
                        if matches!(self.panel.get_dialog(), 6 | 7) {
                            self.panel.invoke_close_dialog();
                        }
                        self.refresh();
                    }
                    Err(error) if error == "cancelled" => {
                        if self.panel.get_dialog() == 7 {
                            self.panel.invoke_close_dialog();
                        }
                        self.refresh();
                    }
                    Err(error) => {
                        eprintln!("Rust Space Desktop operation ({kind:?}): {error}");
                        let localized = match error.as_str() {
                            "exists" | "empty" | "invalid" | "invalid_chars" | "trailing_dot"
                            | "reserved" | "too_long" => self.localize_filename_error(&error),
                            _ => match kind {
                                MutationKind::Delete { permanent: false } => self.local(
                                    "ย้ายไปถังรีไซเคิลไม่สำเร็จ",
                                    "Could not move items to the Recycle Bin",
                                ),
                                MutationKind::Delete { permanent: true } => self.local(
                                    "ลบรายการแบบถาวรไม่สำเร็จ",
                                    "Could not permanently delete items",
                                ),
                                MutationKind::Rename => {
                                    self.local("เปลี่ยนชื่อไม่สำเร็จ", "Could not rename item")
                                }
                                MutationKind::Paste { .. } => {
                                    self.local("วางไฟล์ไม่สำเร็จ", "Could not paste files")
                                }
                                MutationKind::Create { is_folder: true } => {
                                    self.local("สร้างโฟลเดอร์ไม่สำเร็จ", "Could not create folder")
                                }
                                MutationKind::Create { is_folder: false } => {
                                    self.local("สร้างไฟล์ไม่สำเร็จ", "Could not create file")
                                }
                                MutationKind::EmptyRecycleBin => {
                                    self.local("ล้างถังขยะไม่สำเร็จ", "Could not empty the Recycle Bin")
                                }
                            },
                        };
                        if matches!(self.panel.get_dialog(), 6 | 7) {
                            self.panel.set_dialog_error(localized.into());
                        } else {
                            self.panel.set_message(localized.into());
                        }
                    }
                }
            }
            Event::NativeMenuFinished {
                request,
                invoked,
                result,
            } => {
                let expanded = {
                    let mut session = self.session.borrow_mut();
                    if session.native_menu != Some(request) {
                        return;
                    }
                    session.native_menu = None;
                    session.visibility.expanded
                };
                self.native_menu_open.set(false);
                match result {
                    Ok(()) => {
                        if invoked {
                            self.refresh();
                        } else if expanded {
                            self.sync_native_window(None);
                        }
                    }
                    Err(error) => {
                        eprintln!("Rust Space native context menu: {error}");
                        self.panel.set_message(
                            self.local("เปิดเมนู Windows ไม่สำเร็จ", "Could not open the Windows menu")
                                .into(),
                        );
                        if expanded {
                            self.sync_native_window(None);
                        }
                    }
                }
            }
            Event::DragFinished { request, moved } => {
                let matched = {
                    let mut session = self.session.borrow_mut();
                    if session.dragging == Some(request) {
                        session.dragging = None;
                        true
                    } else {
                        false
                    }
                };
                if !matched {
                    return;
                }
                self.drag_active.set(false);
                if moved {
                    self.refresh();
                }
            }
        }
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn normalize_dir_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let stripped = text.strip_prefix(r"\\?\").unwrap_or(&text);
    stripped.trim_end_matches(['\\', '/']).to_ascii_lowercase()
}

fn partition_dropped_paths(
    paths: Vec<PathBuf>,
    desktop_dirs: &[PathBuf],
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let dir_keys: Vec<String> = desktop_dirs
        .iter()
        .map(|dir| normalize_dir_key(dir))
        .collect();
    let mut on_desktop = Vec::new();
    let mut external = Vec::new();
    for path in paths {
        if path.as_os_str().is_empty() {
            continue;
        }
        let self_key = normalize_dir_key(&path);
        if dir_keys.contains(&self_key) {
            continue;
        }
        let is_on_desktop = path
            .parent()
            .map(normalize_dir_key)
            .is_some_and(|parent| dir_keys.contains(&parent));
        if is_on_desktop {
            on_desktop.push(path);
        } else {
            external.push(path);
        }
    }
    (on_desktop, external)
}

impl Drop for Application {
    fn drop(&mut self) {
        self.watcher.borrow_mut().take();
    }
}

fn with_app(operation: impl FnOnce(&Application)) {
    APPLICATION.with_borrow(|weak| {
        if let Some(app) = weak.upgrade() {
            operation(&app);
        }
    });
}

fn panel_event(event: native::PanelEvent) {
    let _ = slint::invoke_from_event_loop(move || {
        with_app(|app| match event {
            native::PanelEvent::Toggle => {
                let expanded = app.session.borrow().visibility.expanded;
                if should_ignore_toggle_after_blur(
                    app.last_blur_hide.get(),
                    Instant::now(),
                    expanded,
                ) {
                    app.last_blur_hide.set(None);
                    return;
                }
                app.toggle();
            }
            native::PanelEvent::Show => app.show(),
            native::PanelEvent::Deactivated => {
                let session = app.session.borrow();
                let should_hide = app.preferences.borrow().auto_hide_on_blur
                    && app.panel.get_dialog() == 0
                    && !app.picker_open.get()
                    && !app.native_menu_open.get()
                    && !app.drag_active.get()
                    && session.visibility.expanded
                    && session.mutating.is_none()
                    && !native::is_window_foreground(app.panel.window());
                drop(session);
                if should_hide {
                    app.last_blur_hide.set(Some(Instant::now()));
                    app.hide();
                }
            }
            native::PanelEvent::OpenSettings => {
                app.show();
                app.panel.invoke_open_settings();
            }
            native::PanelEvent::Refresh => {
                if app.session.borrow().visibility.expanded {
                    app.refresh();
                }
            }
            native::PanelEvent::SyncDesktopIcons(hidden) => app.sync_desktop_icons(hidden),
            native::PanelEvent::WallpaperChanged => app.wallpaper_changed(),
            native::PanelEvent::FilesDropped(paths) => app.files_dropped(paths),
            native::PanelEvent::Quit => {
                let _ = slint::quit_event_loop();
            }
        });
    });
}

fn run_panel(
    host_hwnd: isize,
    initial_action: InitialAction,
) -> Result<(), Box<dyn std::error::Error>> {
    if !native::PanelIpc::is_host_alive(host_hwnd) {
        return Ok(());
    }
    let ipc = native::PanelIpc::create(panel_event)?;
    let panel = Panel::new()?;
    let shell = desktop::start(|event| {
        let _ = slint::invoke_from_event_loop(move || with_app(|app| app.desktop_event(event)));
    })?;
    let wallpaper = wallpaper::start(|generation, appearance| {
        let _ = slint::invoke_from_event_loop(move || {
            with_app(|app| app.wallpaper_event(generation, appearance))
        });
    })?;
    let app = Application::new(panel, shell, wallpaper, host_hwnd, ipc);
    let shortcut = Hotkey::parse(&app.preferences.borrow().hotkey).unwrap_or_default();
    app.preferences.borrow_mut().hotkey = shortcut.to_string();
    app.panel.set_shortcut(shortcut.to_string().into());
    let hotkey_available = app.ipc.notify_ready(host_hwnd);
    app.panel.set_hotkey_available(hotkey_available);
    Timer::single_shot(Duration::ZERO, move || {
        with_app(|app| match initial_action {
            InitialAction::Show => app.show(),
            InitialAction::Settings => {
                app.show();
                app.panel.invoke_open_settings();
            }
        });
    });
    slint::run_event_loop_until_quit()?;
    Ok(())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    native::harden_dll_search();
    native::setup_dpi();
    match parse_launch_mode(std::env::args_os().skip(1)) {
        LaunchMode::Host { initial_show } => {
            native::run_ghost_host(initial_show)?;
            Ok(())
        }
        LaunchMode::Panel {
            host_hwnd,
            initial_action,
        } => run_panel(host_hwnd, initial_action),
    }
}

fn main() {
    if let Err(error) = run() {
        native::startup_error(&format!("เริ่ม Rust Space ไม่สำเร็จ\n{error}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_cached(base_bytes: usize, has_reduced: bool) -> CachedIcon {
        CachedIcon {
            original: Image::default(),
            reduced: has_reduced.then(Image::default),
            border_removed: false,
            base_bytes,
            bytes: if has_reduced {
                base_bytes * 2
            } else {
                base_bytes
            },
        }
    }

    #[test]
    fn icon_cache_accounts_single_vs_double_bytes_and_lru_evicts() {
        let mut cache = IconCache::default();
        let k1 = ("a".to_owned(), 64, false);
        let k2 = ("b".to_owned(), 64, false);
        let k3 = ("c".to_owned(), 96, true);
        let k1_thumb = ("a".to_owned(), 64, true);

        assert!(
            cache
                .insert(k1.clone(), dummy_cached(100, false))
                .is_empty()
        );
        assert_eq!(cache.bytes, 100);

        assert!(cache.insert(k2.clone(), dummy_cached(100, true)).is_empty());
        assert_eq!(cache.bytes, 300);

        // Picture thumbnails and shell icons for the same identity/edge do not collide.
        assert!(cache.peek(&k1_thumb).is_none());

        // Touch k1 so k2 becomes the LRU candidate.
        assert!(cache.get_and_touch(&k1).is_some());

        assert!(
            cache
                .insert(k3.clone(), dummy_cached(100, false))
                .is_empty()
        );
        assert_eq!(cache.bytes, 400);

        // Evict down to 2 items: k2 must be evicted first.
        let evicted = cache.evict_over_budget(2, MAX_ICON_CACHE);
        assert_eq!(evicted, vec![k2]);
        assert_eq!(cache.bytes, 200);
        assert!(cache.peek(&k1).is_some());
        assert!(cache.peek(&k3).is_some());

        // Toggling reduced adjusts bytes cleanly.
        assert!(cache.set_reduced(&k1, Some(Image::default())).is_empty());
        assert_eq!(cache.bytes, 300);
        assert!(cache.set_reduced(&k1, None).is_empty());
        assert_eq!(cache.bytes, 200);
    }

    #[test]
    fn build_tile_populates_detail_path_folder_and_exec_flags() {
        let pdf = FileMeta::new(
            "Report".into(),
            Some("C:\\Desktop\\Report.pdf".into()),
            Some("C:\\Desktop\\Report.pdf"),
            false,
            100,
            2 * 1024 * 1024,
        );
        let pdf_tile = build_tile(&pdf);
        assert!(pdf_tile.has_path);
        assert!(!pdf_tile.is_folder);
        assert!(!pdf_tile.is_exec);
        assert!(pdf_tile.detail.as_str().contains("Report"));
        assert!(pdf_tile.detail.as_str().contains("PDF"));
        assert!(pdf_tile.detail.as_str().contains("2.0 MB"));

        let script = FileMeta::new(
            "deploy".into(),
            Some("C:\\Desktop\\deploy.ps1".into()),
            Some("C:\\Desktop\\deploy.ps1"),
            false,
            100,
            512,
        );
        let script_tile = build_tile(&script);
        assert!(script_tile.is_exec);
        assert!(script_tile.has_path);

        let folder = FileMeta::new(
            "Work".into(),
            Some("C:\\Desktop\\Work".into()),
            Some("C:\\Desktop\\Work"),
            true,
            100,
            0,
        );
        let folder_tile = build_tile(&folder);
        assert!(folder_tile.is_folder);
        assert!(!folder_tile.is_exec);
        assert!(folder_tile.has_path);
        assert!(!folder_tile.is_recycle_bin);
        assert!(!folder_tile.cut);

        let recycle = FileMeta::new(
            "Recycle Bin".into(),
            Some("::{645FF040-5081-101B-9F08-00AA002F954E}".into()),
            None,
            false,
            0,
            0,
        );
        let recycle_tile = build_tile(&recycle);
        assert!(recycle_tile.is_recycle_bin);
        assert!(!recycle_tile.has_path);
    }

    #[test]
    fn partition_dropped_paths_separates_desktop_from_external_case_insensitively() {
        let desktop_dirs = vec![
            PathBuf::from(r"C:\Users\Alice\Desktop"),
            PathBuf::from(r"C:\Users\Public\Desktop\"),
        ];
        let dropped = vec![
            PathBuf::from(r"c:\users\alice\desktop\Notes.txt"),
            PathBuf::from(r"\\?\C:\Users\Public\Desktop\App.lnk"),
            PathBuf::from(r"C:\Users\Alice\Downloads\report.pdf"),
            PathBuf::from(r"C:\Users\Alice\Desktop\SubFolder\nested.txt"),
            PathBuf::from(r"C:\Users\Alice\Desktop"),
        ];
        let (on_desktop, external) = partition_dropped_paths(dropped, &desktop_dirs);
        assert_eq!(
            on_desktop,
            vec![
                PathBuf::from(r"c:\users\alice\desktop\Notes.txt"),
                PathBuf::from(r"\\?\C:\Users\Public\Desktop\App.lnk"),
            ]
        );
        assert_eq!(
            external,
            vec![
                PathBuf::from(r"C:\Users\Alice\Downloads\report.pdf"),
                PathBuf::from(r"C:\Users\Alice\Desktop\SubFolder\nested.txt"),
            ]
        );
    }

    #[test]
    fn parse_launch_mode_handles_host_background_and_panel_flags() {
        assert_eq!(
            parse_launch_mode(Vec::<&str>::new()),
            LaunchMode::Host { initial_show: true }
        );
        assert_eq!(
            parse_launch_mode(["--background"]),
            LaunchMode::Host {
                initial_show: false
            }
        );
        assert_eq!(
            parse_launch_mode(["--panel", "--host-hwnd", "4242"]),
            LaunchMode::Panel {
                host_hwnd: 4242,
                initial_action: InitialAction::Show,
            }
        );
        assert_eq!(
            parse_launch_mode([
                "--panel",
                "--host-hwnd",
                "987654",
                "--initial-action",
                "settings",
            ]),
            LaunchMode::Panel {
                host_hwnd: 987654,
                initial_action: InitialAction::Settings,
            }
        );
        assert_eq!(
            parse_launch_mode(["--panel", "--host-hwnd", "0"]),
            LaunchMode::Host { initial_show: true }
        );
        assert_eq!(
            parse_launch_mode(["--panel", "--host-hwnd", "not-a-number"]),
            LaunchMode::Host { initial_show: true }
        );
        assert_eq!(
            parse_launch_mode(["--panel"]),
            LaunchMode::Host { initial_show: true }
        );
    }

    #[test]
    fn hibernate_check_blocks_on_every_active_condition() {
        let idle = HibernateCheck::default();
        assert!(idle.can_hibernate());
        assert!(
            !HibernateCheck {
                expanded: true,
                ..idle
            }
            .can_hibernate()
        );
        assert!(
            !HibernateCheck {
                dialog_open: true,
                ..idle
            }
            .can_hibernate()
        );
        assert!(
            !HibernateCheck {
                picker_open: true,
                ..idle
            }
            .can_hibernate()
        );
        assert!(
            !HibernateCheck {
                native_menu_open: true,
                ..idle
            }
            .can_hibernate()
        );
        assert!(
            !HibernateCheck {
                drag_active: true,
                ..idle
            }
            .can_hibernate()
        );
        assert!(
            !HibernateCheck {
                update_checking: true,
                ..idle
            }
            .can_hibernate()
        );
        assert!(
            !HibernateCheck {
                update_downloading: true,
                ..idle
            }
            .can_hibernate()
        );
        assert!(
            !HibernateCheck {
                wallpaper_busy: true,
                ..idle
            }
            .can_hibernate()
        );
        assert!(
            !HibernateCheck {
                opening: true,
                ..idle
            }
            .can_hibernate()
        );
        assert!(
            !HibernateCheck {
                mutating: true,
                ..idle
            }
            .can_hibernate()
        );
    }

    #[test]
    fn blur_toggle_debounce_suppresses_immediate_reshow_when_hidden() {
        let now = Instant::now();
        assert!(should_ignore_toggle_after_blur(Some(now), now, false));
        assert!(should_ignore_toggle_after_blur(
            Some(now),
            now + Duration::from_millis(250),
            false
        ));
        assert!(!should_ignore_toggle_after_blur(
            Some(now),
            now + Duration::from_millis(251),
            false
        ));
        assert!(!should_ignore_toggle_after_blur(Some(now), now, true));
        assert!(!should_ignore_toggle_after_blur(None, now, false));
    }
}
