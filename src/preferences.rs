use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    catalog::{Category, FIRST_CUSTOM, default_categories},
    hotkey::Hotkey,
    theme::Theme,
};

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
        std::env::var_os("LOCALAPPDATA").map(|base| {
            PathBuf::from(base)
                .join("RustSpace")
                .join("preferences.json")
        })
    }

    pub(crate) fn load(path: Option<&Path>) -> Self {
        path.and_then(|path| fs::read(path).ok())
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
        let temporary = path.with_extension("tmp");
        let mut file = fs::File::create(&temporary)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.sync_all()?;
        drop(file);
        fs::rename(temporary, path)
    }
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
    }

    #[test]
    fn preferences_round_trip_preserves_custom_categories() {
        let mut settings = Preferences::default();
        settings
            .categories
            .push(Category::new(3, "งาน".into(), 0, 0, None));
        let bytes = serde_json::to_vec(&settings).unwrap();
        let restored: Preferences = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.categories.last().unwrap().name, "งาน");
        assert_eq!(restored.theme, Theme::Graphite);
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
