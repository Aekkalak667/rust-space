use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};

use crate::{
    catalog::{Category, FIRST_CUSTOM, default_categories},
    hotkey::Hotkey,
    theme::Theme,
};

const MAX_PREFERENCES_BYTES: u64 = 4 * 1024 * 1024;
static SAVE_NONCE: AtomicU64 = AtomicU64::new(0);

fn default_true() -> bool {
    true
}

struct TempFileGuard {
    path: PathBuf,
    active: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WindowSize {
    Compact,
    #[default]
    Standard,
    Wide,
}

impl WindowSize {
    pub(crate) fn from_index(index: i32) -> Self {
        match index {
            0 => Self::Compact,
            2 => Self::Wide,
            _ => Self::Standard,
        }
    }

    pub(crate) fn index(self) -> i32 {
        self as i32
    }

    pub(crate) fn panel_dimensions(self) -> (i32, i32) {
        match self {
            Self::Compact => (880, 560),
            Self::Standard => (1072, 680),
            Self::Wide => (1256, 760),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LocalWallpaper {
    pub(crate) id: i32,
    pub(crate) name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    version: u32,
    pub(crate) theme: Theme,
    pub(crate) english: bool,
    pub(crate) compact_sidebar: bool,
    pub(crate) size: WindowSize,
    pub(crate) motion: bool,
    #[serde(default = "default_true")]
    pub(crate) auto_hide_on_blur: bool,
    #[serde(default)]
    pub(crate) sort_order: i32,
    #[serde(default)]
    pub(crate) start_with_windows: bool,
    #[serde(default = "default_true")]
    pub(crate) double_click_open: bool,
    #[serde(default)]
    pub(crate) hide_desktop_icons: bool,
    #[serde(default = "default_true")]
    pub(crate) auto_check_updates: bool,
    #[serde(default)]
    pub(crate) last_update_check: u64,
    pub(crate) hotkey: String,
    pub(crate) font: i32,
    pub(crate) text_scale: i32,
    pub(crate) icon_style: i32,
    pub(crate) artwork: i32,
    pub(crate) imported_wallpapers: Vec<LocalWallpaper>,
    pub(crate) reduced_icons: BTreeSet<String>,
    pub(crate) categories: Vec<Category>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 2,
            theme: Theme::Graphite,
            english: false,
            compact_sidebar: false,
            size: WindowSize::Standard,
            motion: true,
            auto_hide_on_blur: true,
            sort_order: 0,
            start_with_windows: false,
            double_click_open: true,
            hide_desktop_icons: false,
            auto_check_updates: true,
            last_update_check: 0,
            hotkey: Hotkey::default().to_string(),
            font: 0,
            text_scale: 0,
            icon_style: 0,
            artwork: -1,
            imported_wallpapers: Vec::new(),
            reduced_icons: BTreeSet::new(),
            categories: default_categories(),
        }
    }
}

impl Preferences {
    pub(crate) fn path() -> Option<PathBuf> {
        crate::native::local_app_data_dir()
            .map(|base| base.join("RustSpace").join("preferences.json"))
    }

    pub(crate) fn load(path: Option<&Path>) -> Self {
        path.and_then(read_limited)
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .and_then(Self::migrate)
            .unwrap_or_default()
    }

    fn migrate(mut self) -> Option<Self> {
        match self.version {
            1 => {
                let mut categories = default_categories();
                categories.extend(
                    self.categories
                        .into_iter()
                        .filter(|category| category.id >= FIRST_CUSTOM),
                );
                self.categories = categories;
                self.version = 2;
                Some(self)
            }
            2 => Some(self),
            _ => None,
        }
    }

    pub(crate) fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let pid = std::process::id();
        let nonce = SAVE_NONCE.fetch_add(1, Ordering::Relaxed);
        let temporary = path.with_file_name(format!("preferences.{pid}.{nonce}.tmp"));
        let mut guard = TempFileGuard::new(temporary);
        let mut file = fs::File::create(&guard.path)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&guard.path, path)?;
        guard.disarm();
        Ok(())
    }
}

fn read_limited(path: &Path) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if metadata.len() > MAX_PREFERENCES_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_PREFERENCES_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_PREFERENCES_BYTES {
        return None;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_preferences_match_the_approved_appearance() {
        let settings = Preferences::load(None);
        assert_eq!(settings.theme, Theme::Graphite);
        assert_eq!(settings.size, WindowSize::Standard);
        assert!(!settings.compact_sidebar);
        assert!(settings.motion);
        assert!(settings.auto_hide_on_blur);
        assert_eq!(settings.sort_order, 0);
        assert!(!settings.start_with_windows);
        assert!(settings.double_click_open);
        assert!(!settings.hide_desktop_icons);
        assert!(settings.auto_check_updates);
        assert_eq!(settings.last_update_check, 0);
    }

    #[test]
    fn preferences_round_trip_preserves_custom_categories() {
        let mut settings = Preferences {
            auto_hide_on_blur: false,
            sort_order: 2,
            start_with_windows: true,
            double_click_open: false,
            hide_desktop_icons: true,
            auto_check_updates: false,
            last_update_check: 1_796_900_000,
            ..Default::default()
        };
        settings
            .categories
            .push(Category::new(3, "งาน".into(), 0, 0, None));
        let bytes = serde_json::to_vec(&settings).unwrap();
        let restored: Preferences = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.categories.last().unwrap().name, "งาน");
        assert_eq!(restored.theme, Theme::Graphite);
        assert!(!restored.auto_hide_on_blur);
        assert_eq!(restored.sort_order, 2);
        assert!(restored.start_with_windows);
        assert!(!restored.double_click_open);
        assert!(restored.hide_desktop_icons);
        assert!(!restored.auto_check_updates);
        assert_eq!(restored.last_update_check, 1_796_900_000);
    }

    #[test]
    fn existing_v2_preferences_fill_new_fields_with_defaults() {
        let legacy_v2 = r#"{"version":2,"theme":"ivory","english":true}"#;
        let restored = serde_json::from_str::<Preferences>(legacy_v2)
            .unwrap()
            .migrate()
            .unwrap();
        assert_eq!(restored.theme, Theme::Ivory);
        assert!(restored.english);
        assert!(restored.auto_hide_on_blur);
        assert_eq!(restored.sort_order, 0);
        assert!(!restored.start_with_windows);
        assert!(restored.double_click_open);
        assert!(!restored.hide_desktop_icons);
        assert!(restored.auto_check_updates);
        assert_eq!(restored.last_update_check, 0);
    }

    #[test]
    fn oversized_preferences_file_is_ignored() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("rust-space-oversized-prefs-{nonce}.json"));
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_PREFERENCES_BYTES + 1).unwrap();
        drop(file);
        assert!(read_limited(&path).is_none());
        let loaded = Preferences::load(Some(&path));
        assert_eq!(loaded.theme, Theme::Graphite);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn upgrades_legacy_categories_once_and_preserves_deletions() {
        let old = r#"{"version":1,"categories":[{"id":3,"name":"งาน","color":0,"glyph":0,"rule":"pdf","members":[]}]}"#;
        let mut current = serde_json::from_str::<Preferences>(old)
            .unwrap()
            .migrate()
            .unwrap();
        assert_eq!(current.categories.len(), 3);
        assert_eq!(current.categories[2].extensions(), "pdf");
        current.categories.remove(1);
        let restored: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&current).unwrap()).unwrap();
        assert_eq!(restored.migrate().unwrap().categories.len(), 2);
    }
}
