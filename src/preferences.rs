use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{catalog::Category, hotkey::Hotkey, theme::Theme};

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
            version: 1,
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
            categories: Vec::new(),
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
            .filter(|settings| settings.version == 1)
            .unwrap_or_default()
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
        assert_eq!(restored.categories[0].name, "งาน");
        assert_eq!(restored.theme, Theme::Graphite);
    }
}
