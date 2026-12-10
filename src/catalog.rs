use std::{collections::BTreeSet, path::Path};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::{DesktopTile, TileKind};

pub(crate) const ALL: i32 = 0;
pub(crate) const PDF: i32 = 1;
pub(crate) const PICTURES: i32 = 2;
pub(crate) const FIRST_CUSTOM: i32 = 3;
const PICTURE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff", "heic", "avif", "svg",
];

pub(crate) const PALETTE: [[u8; 3]; 8] = [
    [176, 153, 245],
    [144, 214, 184],
    [255, 179, 142],
    [157, 199, 255],
    [240, 170, 207],
    [249, 211, 128],
    [190, 200, 217],
    [182, 213, 141],
];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub(crate) enum ExtensionRule {
    Single(String),
    Multiple(Vec<String>),
}

impl ExtensionRule {
    pub(crate) fn parse(input: &str) -> Option<Self> {
        let mut extensions = Vec::new();
        for token in input
            .split(|ch: char| ch == ',' || ch.is_whitespace())
            .filter(|token| !token.is_empty())
        {
            let extension = rule_extension(token)?;
            if !extensions.contains(&extension) {
                extensions.push(extension);
            }
        }
        match extensions.len() {
            0 => None,
            1 => extensions.pop().map(Self::Single),
            _ => Some(Self::Multiple(extensions)),
        }
    }

    fn matches(&self, extension: &str) -> bool {
        match self {
            Self::Single(rule) => rule == extension,
            Self::Multiple(rules) => rules.iter().any(|rule| rule == extension),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Single(rule) => rule.clone(),
            Self::Multiple(rules) => rules.join(", "),
        }
    }
}

pub(crate) fn default_categories() -> Vec<Category> {
    vec![
        Category::new(
            PDF,
            "PDF".into(),
            2,
            3,
            Some(ExtensionRule::Single("pdf".into())),
        ),
        Category::new(
            PICTURES,
            String::new(),
            3,
            10,
            Some(ExtensionRule::Multiple(
                PICTURE_EXTENSIONS
                    .iter()
                    .map(|extension| (*extension).into())
                    .collect(),
            )),
        ),
    ]
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Category {
    pub(crate) id: i32,
    pub(crate) name: String,
    pub(crate) color: usize,
    pub(crate) glyph: usize,
    rule: Option<ExtensionRule>,
    members: BTreeSet<String>,
}

impl Category {
    pub(crate) fn new(
        id: i32,
        name: String,
        color: usize,
        glyph: usize,
        rule: Option<ExtensionRule>,
    ) -> Self {
        Self {
            id,
            name,
            color,
            glyph,
            rule,
            members: BTreeSet::new(),
        }
    }

    pub(crate) fn is_manual(&self) -> bool {
        self.rule.is_none()
    }

    pub(crate) fn name(&self, english: bool) -> &str {
        if self.id == PICTURES && self.name.is_empty() {
            if english {
                "Pictures"
            } else {
                "รูปภาพ"
            }
        } else {
            &self.name
        }
    }

    pub(crate) fn extensions(&self) -> String {
        self.rule
            .as_ref()
            .map_or_else(String::new, ExtensionRule::label)
    }

    pub(crate) fn change_rule(&mut self, rule: Option<ExtensionRule>, current_entries: &[Entry]) {
        if let Some(previous) = self.rule.as_ref().filter(|_| rule.is_none()) {
            self.members.extend(
                current_entries
                    .iter()
                    .map(|entry| &entry.file)
                    .filter(|file| previous.matches(&file.extension))
                    .filter_map(|file| file.identity.clone()),
            );
        }
        self.rule = rule;
    }

    pub(crate) fn contains(&self, file: &FileMeta) -> bool {
        if let Some(rule) = &self.rule {
            rule.matches(&file.extension)
        } else {
            file.identity
                .as_ref()
                .is_some_and(|key| self.members.contains(key))
        }
    }

    pub(crate) fn add(&mut self, key: &str) -> bool {
        self.is_manual() && self.members.insert(key.to_owned())
    }

    pub(crate) fn remove(&mut self, key: &str) -> bool {
        self.is_manual() && self.members.remove(key)
    }
}

pub(crate) fn normalized(text: &str) -> String {
    text.to_lowercase().nfc().collect()
}

pub(crate) fn rule_extension(text: &str) -> Option<String> {
    let extension = text.trim().trim_start_matches('.');
    (1..=24)
        .contains(&extension.len())
        .then_some(extension)
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase)
}

pub(crate) struct FileMeta {
    pub(crate) name: String,
    pub(crate) identity: Option<String>,
    extension: String,
    searchable: String,
    has_path: bool,
    folder: bool,
}

impl FileMeta {
    pub(crate) fn new(
        name: String,
        identity: Option<String>,
        path: Option<&str>,
        folder: bool,
    ) -> Self {
        let extension = path
            .filter(|_| !folder)
            .and_then(|path| Path::new(path).extension())
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let searchable = normalized(&name);
        Self {
            name,
            identity,
            extension,
            searchable,
            has_path: path.is_some(),
            folder,
        }
    }

    pub(crate) fn tile(&self) -> DesktopTile {
        let (kind, swatch, label) = match (self.has_path, self.folder, self.extension.as_str()) {
            (false, _, _) | (_, false, "lnk" | "url" | "exe" | "msi" | "appref-ms") => {
                (TileKind::Shell, 0, "")
            }
            (_, true, _) => {
                let swatch = self.searchable.bytes().fold(0u32, |hash, byte| {
                    hash.wrapping_mul(31).wrapping_add(u32::from(byte))
                }) % 6;
                (TileKind::Folder, swatch as i32, "")
            }
            (_, false, extension @ ("zip" | "zipx" | "cab")) => (TileKind::Archive, 4, extension),
            (_, false, "rar") => (TileKind::Archive, 5, "RAR"),
            (_, false, "7z") => (TileKind::Archive, 1, "7Z"),
            (_, false, extension @ ("tar" | "tgz" | "tbz" | "tbz2" | "txz" | "tzst")) => {
                (TileKind::Archive, 2, extension)
            }
            (_, false, extension @ ("gz" | "bz2" | "xz" | "zst" | "lz4")) => {
                (TileKind::Archive, 0, extension)
            }
            (_, false, extension) => {
                let (swatch, label) = match extension {
                    "pdf" => (5, "PDF"),
                    "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" => (1, extension),
                    "xlsx" | "xls" | "csv" => (
                        2,
                        if extension == "xlsx" {
                            "XLS"
                        } else {
                            extension
                        },
                    ),
                    _ => (0, extension),
                };
                (TileKind::Paper, swatch, label)
            }
        };
        let badge = label
            .chars()
            .take(4)
            .collect::<String>()
            .to_ascii_uppercase();
        DesktopTile {
            name: self.name.as_str().into(),
            kind,
            swatch,
            badge: badge.into(),
            ..Default::default()
        }
    }

    pub(crate) fn matches_terms(&self, terms: &[&str]) -> bool {
        terms.iter().all(|term| self.searchable.contains(term))
    }
}

pub(crate) struct Entry {
    pub(crate) file: FileMeta,
    pub(crate) tile: DesktopTile,
    pub(crate) icon_requested: bool,
    pub(crate) original_icon: slint::Image,
    pub(crate) icon_border_removed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_extensions_and_folder_names_are_classified_by_shell_metadata() {
        let pdf = FileMeta::new(
            "เอกสาร".into(),
            None,
            Some("C:\\Desktop\\เอกสาร.PDF"),
            false,
        );
        let folder = FileMeta::new(
            "archive.pdf".into(),
            None,
            Some("C:\\Desktop\\archive.pdf"),
            true,
        );
        let defaults = default_categories();
        assert!(defaults[0].contains(&pdf));
        assert!(!defaults[0].contains(&folder));
        assert!(pdf.matches_terms(&["เอกสาร"]));
        assert_eq!(pdf.tile().badge, "PDF");
        assert_eq!(folder.tile().kind, TileKind::Folder);
        let shortcut = FileMeta::new("Studio".into(), None, Some("Studio.lnk"), false);
        assert_eq!(shortcut.tile().kind, TileKind::Shell);
    }

    #[test]
    fn archive_files_get_zipped_artwork_even_when_explorer_hides_the_extension() {
        for (path, badge) in [
            ("Backup.ZIP", "ZIP"),
            ("Backup.RAR", "RAR"),
            ("Backup.7z", "7Z"),
            ("Backup.TGZ", "TGZ"),
            ("Backup.tar.gz", "GZ"),
            ("Backup.CAB", "CAB"),
        ] {
            let tile = FileMeta::new("Backup".into(), None, Some(path), false).tile();
            assert_eq!(tile.kind, TileKind::Archive);
            assert_eq!(tile.badge, badge);
        }
        let folder = FileMeta::new("Backup.zip".into(), None, Some("Backup.zip"), true);
        assert_eq!(folder.tile().kind, TileKind::Folder);
    }

    #[test]
    fn duplicate_display_names_do_not_share_membership() {
        let first = FileMeta::new("Report".into(), Some("personal".into()), None, false);
        let second = FileMeta::new("Report".into(), Some("public".into()), None, false);
        let mut work = Category::new(3, "Work".into(), 0, 0, None);
        assert!(work.add("personal"));
        assert!(work.contains(&first));
        assert!(!work.contains(&second));
    }

    #[test]
    fn search_uses_prepared_unicode_names_and_every_term() {
        let file = FileMeta::new("เอกสาร Cafe\u{301}.PDF".into(), None, None, false);
        let query = normalized("  CAFÉ เอกสาร ");
        assert!(file.matches_terms(&query.split_whitespace().collect::<Vec<_>>()));
        assert!(!file.matches_terms(&["café", "other"]));
    }
    #[test]
    fn rules_accept_dot_and_uppercase_and_reject_non_extensions() {
        assert_eq!(rule_extension(" .PDF "), Some("pdf".into()));
        assert_eq!(rule_extension("*.pdf"), None);
        assert_eq!(
            ExtensionRule::parse("jpg, .PNG jpg").unwrap().label(),
            "jpg, png"
        );
        assert!(ExtensionRule::parse("jpg, *.png").is_none());
    }

    #[test]
    fn changing_a_rule_preserves_saved_and_current_members() {
        let mut category = Category::new(3, "Work".into(), 0, 0, None);
        let previous = FileMeta::new(
            "note.txt".into(),
            Some("previous".into()),
            Some("note.txt"),
            false,
        );
        category.add("previous");
        let matched = FileMeta::new(
            "report.pdf".into(),
            Some("matched".into()),
            Some("report.pdf"),
            false,
        );
        let entries = [Entry {
            tile: matched.tile(),
            file: matched,
            icon_requested: false,
            original_icon: slint::Image::default(),
            icon_border_removed: false,
        }];
        category.change_rule(ExtensionRule::parse("pdf"), &entries);
        assert!(!category.contains(&previous));
        assert!(category.contains(&entries[0].file));
        category.change_rule(None, &entries);
        assert!(category.is_manual());
        assert!(category.contains(&previous));
        assert!(category.contains(&entries[0].file));
    }
}
