use std::{collections::BTreeSet, path::Path};

use serde::{Deserialize, Deserializer, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::{DesktopTile, TileKind};

pub(crate) const ALL: i32 = 0;
pub(crate) const PDF: i32 = 1;
pub(crate) const PICTURES: i32 = 2;
pub(crate) const FIRST_CUSTOM: i32 = 3;
const PICTURE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff", "heic", "avif", "svg",
];
const SCRIPT_EXTENSIONS: &[&str] = &[
    "bat", "cmd", "ps1", "vbs", "js", "jse", "hta", "scr", "com", "pif", "wsf", "wsh", "cpl",
    "reg", "jar", "msix",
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

fn deserialize_members<'de, D>(deserializer: D) -> Result<BTreeSet<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Vec::<String>::deserialize(deserializer)?;
    Ok(raw.into_iter().map(|key| identity_key(&key)).collect())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Category {
    pub(crate) id: i32,
    pub(crate) name: String,
    pub(crate) color: usize,
    pub(crate) glyph: usize,
    rule: Option<ExtensionRule>,
    #[serde(default, deserialize_with = "deserialize_members")]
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

    #[cfg(test)]
    pub(crate) fn normalize_members(&mut self) {
        self.members = self.members.iter().map(|key| identity_key(key)).collect();
    }

    pub(crate) fn change_rule(&mut self, rule: Option<ExtensionRule>, current_entries: &[Entry]) {
        if let Some(previous) = self.rule.as_ref().filter(|_| rule.is_none()) {
            self.members.extend(
                current_entries
                    .iter()
                    .map(|entry| &entry.file)
                    .filter(|file| previous.matches(&file.extension))
                    .filter_map(|file| file.identity.as_deref().map(identity_key)),
            );
        }
        self.rule = rule;
    }

    pub(crate) fn contains(&self, file: &FileMeta) -> bool {
        if let Some(rule) = &self.rule {
            rule.matches(&file.extension)
        } else {
            file.identity
                .as_deref()
                .is_some_and(|key| self.members.contains(&identity_key(key)))
        }
    }

    pub(crate) fn add(&mut self, key: &str) -> bool {
        self.is_manual() && self.members.insert(identity_key(key))
    }

    pub(crate) fn remove(&mut self, key: &str) -> bool {
        if !self.is_manual() {
            return false;
        }
        let normalized_key = identity_key(key);
        self.members.remove(&normalized_key) || self.members.remove(key)
    }
}

pub(crate) fn identity_key(identity: &str) -> String {
    identity.to_lowercase()
}

fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{061C}'
    )
}

pub(crate) fn sanitize_display_name(name: &str) -> String {
    name.chars().filter(|&ch| !is_bidi_control(ch)).collect()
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

fn has_word_boundary_match(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    for (offset, _) in haystack.match_indices(needle) {
        if offset == 0 {
            return true;
        }
        if let Some(previous) = haystack[..offset].chars().next_back()
            && !previous.is_alphanumeric()
        {
            return true;
        }
    }
    false
}

pub(crate) struct FileMeta {
    pub(crate) name: String,
    pub(crate) identity: Option<String>,
    pub(crate) path: Option<String>,
    pub(crate) extension: String,
    searchable: String,
    pub(crate) modified: u64,
    pub(crate) size_bytes: u64,
    pub(crate) folder: bool,
    pub(crate) is_script: bool,
    pub(crate) is_recycle_bin: bool,
}

const RECYCLE_BIN_CLSID: &str = "{645FF040-5081-101B-9F08-00AA002F954E}";

impl FileMeta {
    pub(crate) fn new(
        name: String,
        identity: Option<String>,
        path: Option<&str>,
        folder: bool,
        modified: u64,
        size_bytes: u64,
    ) -> Self {
        let name = sanitize_display_name(&name);
        let extension = path
            .filter(|_| !folder)
            .and_then(|path| Path::new(path).extension())
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let is_script = !folder && SCRIPT_EXTENSIONS.contains(&extension.as_str());
        let is_recycle_bin = identity
            .as_deref()
            .is_some_and(|id| id.to_ascii_uppercase().contains(RECYCLE_BIN_CLSID));
        let searchable = normalized(&name);
        Self {
            name,
            identity,
            path: path.map(str::to_owned),
            extension,
            searchable,
            modified,
            size_bytes,
            folder,
            is_script,
            is_recycle_bin,
        }
    }

    pub(crate) fn tile(&self) -> DesktopTile {
        let (kind, swatch, label) =
            match (self.path.is_some(), self.folder, self.extension.as_str()) {
                (false, _, _) | (_, false, "lnk" | "url" | "exe" | "msi" | "appref-ms") => {
                    (TileKind::Shell, 0, "")
                }
                (_, true, _) => {
                    let swatch = self.searchable.bytes().fold(0u32, |hash, byte| {
                        hash.wrapping_mul(31).wrapping_add(u32::from(byte))
                    }) % 6;
                    (TileKind::Folder, swatch as i32, "")
                }
                (_, false, extension) if PICTURE_EXTENSIONS.contains(&extension) => {
                    let label = match extension {
                        "jpeg" => "JPG",
                        "tiff" => "TIF",
                        _ => extension,
                    };
                    (TileKind::Picture, 1, label)
                }
                (_, false, extension @ ("zip" | "zipx" | "cab")) => {
                    (TileKind::Archive, 4, extension)
                }
                (_, false, "rar") => (TileKind::Archive, 5, "RAR"),
                (_, false, "7z") => (TileKind::Archive, 1, "7Z"),
                (_, false, extension @ ("tar" | "tgz" | "tbz" | "tbz2" | "txz" | "tzst")) => {
                    (TileKind::Archive, 2, extension)
                }
                (_, false, extension @ ("gz" | "bz2" | "xz" | "zst" | "lz4")) => {
                    (TileKind::Archive, 0, extension)
                }
                (_, false, extension) if self.is_script => (TileKind::Paper, 5, extension),
                (_, false, extension) => {
                    let (swatch, label) = match extension {
                        "pdf" => (5, "PDF"),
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
            is_recycle_bin: self.is_recycle_bin,
            ..Default::default()
        }
    }

    /// Higher score indicates a stronger match:
    /// exact (100) > prefix (75) > word-boundary (50) > substring (25) > extension (15/10).
    /// Returns `Some(0)` when `terms` is empty.
    pub(crate) fn search_score(&self, terms: &[&str]) -> Option<u32> {
        if terms.is_empty() {
            return Some(0);
        }
        let mut total = 0u32;
        for &term in terms {
            if term.is_empty() {
                continue;
            }
            let score = if self.searchable == term {
                100
            } else if self.searchable.starts_with(term) {
                75
            } else if has_word_boundary_match(&self.searchable, term) {
                50
            } else if self.searchable.contains(term) {
                25
            } else {
                let ext_term = term.trim_start_matches('.');
                if !ext_term.is_empty() && !self.extension.is_empty() {
                    if self.extension == ext_term {
                        15
                    } else if self.extension.contains(ext_term) {
                        10
                    } else {
                        return None;
                    }
                } else {
                    return None;
                }
            };
            total = total.saturating_add(score);
        }
        Some(total)
    }

    #[cfg(test)]
    pub(crate) fn matches_terms(&self, terms: &[&str]) -> bool {
        self.search_score(terms).is_some()
    }
}

pub(crate) struct Entry {
    pub(crate) file: FileMeta,
    pub(crate) tile: DesktopTile,
    pub(crate) icon_requested: bool,
    pub(crate) original_icon: slint::Image,
    pub(crate) icon_border_removed: bool,
}

/// Sorts entry indices according to `sort_order`:
/// `0` = Explorer (original index order),
/// `1` = Name A-Z (`searchable`),
/// `2` = Folders first then Name,
/// `3` = Date modified newest first (tie-break by Name).
pub(crate) fn sort_indices(entries: &[Entry], indices: &mut [usize], sort_order: i32) {
    match sort_order {
        1 => indices.sort_by(|&a, &b| {
            entries[a]
                .file
                .searchable
                .cmp(&entries[b].file.searchable)
                .then_with(|| a.cmp(&b))
        }),
        2 => indices.sort_by(|&a, &b| {
            entries[b]
                .file
                .folder
                .cmp(&entries[a].file.folder)
                .then_with(|| entries[a].file.searchable.cmp(&entries[b].file.searchable))
                .then_with(|| a.cmp(&b))
        }),
        3 => indices.sort_by(|&a, &b| {
            entries[b]
                .file
                .modified
                .cmp(&entries[a].file.modified)
                .then_with(|| entries[a].file.searchable.cmp(&entries[b].file.searchable))
                .then_with(|| a.cmp(&b))
        }),
        _ => indices.sort_unstable(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_entry(
        name: &str,
        path: Option<&str>,
        folder: bool,
        modified: u64,
        size_bytes: u64,
    ) -> Entry {
        let file = FileMeta::new(
            name.into(),
            path.map(str::to_owned),
            path,
            folder,
            modified,
            size_bytes,
        );
        Entry {
            tile: file.tile(),
            file,
            icon_requested: false,
            original_icon: slint::Image::default(),
            icon_border_removed: false,
        }
    }

    #[test]
    fn hidden_extensions_and_folder_names_are_classified_by_shell_metadata() {
        let pdf = FileMeta::new(
            "เอกสาร".into(),
            None,
            Some("C:\\Desktop\\เอกสาร.PDF"),
            false,
            100,
            2048,
        );
        let folder = FileMeta::new(
            "archive.pdf".into(),
            None,
            Some("C:\\Desktop\\archive.pdf"),
            true,
            200,
            0,
        );
        let defaults = default_categories();
        assert!(defaults[0].contains(&pdf));
        assert!(!defaults[0].contains(&folder));
        assert!(pdf.matches_terms(&["เอกสาร"]));
        assert_eq!(pdf.tile().badge, "PDF");
        assert_eq!(folder.tile().kind, TileKind::Folder);
        let shortcut = FileMeta::new("Studio".into(), None, Some("Studio.lnk"), false, 0, 0);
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
            let tile = FileMeta::new("Backup".into(), None, Some(path), false, 0, 0).tile();
            assert_eq!(tile.kind, TileKind::Archive);
            assert_eq!(tile.badge, badge);
        }
        let folder = FileMeta::new("Backup.zip".into(), None, Some("Backup.zip"), true, 0, 0);
        assert_eq!(folder.tile().kind, TileKind::Folder);
    }

    #[test]
    fn picture_extensions_get_picture_tiles_and_normalized_badges() {
        for (path, badge) in [
            ("IMG_2476.webp", "WEBP"),
            ("photo.jpg", "JPG"),
            ("pic.JPEG", "JPG"),
            ("icon.png", "PNG"),
            ("shot.heic", "HEIC"),
            ("anim.gif", "GIF"),
            ("raw.bmp", "BMP"),
            ("scan.tif", "TIF"),
            ("scan.TIFF", "TIF"),
            ("hero.avif", "AVIF"),
            ("vector.svg", "SVG"),
        ] {
            let tile = FileMeta::new("Picture".into(), None, Some(path), false, 0, 0).tile();
            assert_eq!(tile.kind, TileKind::Picture, "expected Picture for {path}");
            assert_eq!(tile.swatch, 1);
            assert_eq!(tile.badge, badge);
        }

        let folder = FileMeta::new(
            "photos.jpg".into(),
            None,
            Some("C:\\Desktop\\photos.jpg"),
            true,
            0,
            0,
        );
        assert_eq!(folder.tile().kind, TileKind::Folder);
    }

    #[test]
    fn duplicate_display_names_do_not_share_membership() {
        let first = FileMeta::new("Report".into(), Some("personal".into()), None, false, 0, 0);
        let second = FileMeta::new("Report".into(), Some("public".into()), None, false, 0, 0);
        let mut work = Category::new(3, "Work".into(), 0, 0, None);
        assert!(work.add("personal"));
        assert!(work.contains(&first));
        assert!(!work.contains(&second));
    }

    #[test]
    fn search_uses_prepared_unicode_names_and_every_term() {
        let file = FileMeta::new("เอกสาร Cafe\u{301}.PDF".into(), None, None, false, 0, 0);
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
            0,
            0,
        );
        category.add("previous");
        let matched = FileMeta::new(
            "report.pdf".into(),
            Some("matched".into()),
            Some("report.pdf"),
            false,
            0,
            0,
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

    #[test]
    fn sanitize_display_name_strips_bidi_control_characters() {
        let spoofed = "invoice_\u{202E}fdp.exe\u{202C}\u{2066}x\u{2069}\u{200E}\u{200F}\u{061C}";
        assert_eq!(sanitize_display_name(spoofed), "invoice_fdp.exex");

        let meta = FileMeta::new(
            "report\u{202E}txt.bat".into(),
            None,
            Some("C:\\Desktop\\report.bat"),
            false,
            0,
            0,
        );
        assert_eq!(meta.name, "reporttxt.bat");
        assert_eq!(meta.tile().name, "reporttxt.bat");
    }

    #[test]
    fn search_matches_hidden_extensions_and_ranks_by_relevance() {
        let exact = FileMeta::new("report".into(), None, Some("C:\\report.txt"), false, 0, 0);
        let prefix = FileMeta::new(
            "report_2026".into(),
            None,
            Some("C:\\report_2026.txt"),
            false,
            0,
            0,
        );
        let word = FileMeta::new(
            "annual-report".into(),
            None,
            Some("C:\\annual-report.txt"),
            false,
            0,
            0,
        );
        let substring = FileMeta::new(
            "autoreport".into(),
            None,
            Some("C:\\autoreport.txt"),
            false,
            0,
            0,
        );
        let ext_only = FileMeta::new("เอกสาร".into(), None, Some("C:\\เอกสาร.PDF"), false, 0, 0);
        let xlsx_hidden =
            FileMeta::new("Budget".into(), None, Some("C:\\Budget.xlsx"), false, 0, 0);

        assert_eq!(exact.search_score(&[]), Some(0));
        let exact_score = exact.search_score(&["report"]).unwrap();
        let prefix_score = prefix.search_score(&["report"]).unwrap();
        let word_score = word.search_score(&["report"]).unwrap();
        let sub_score = substring.search_score(&["report"]).unwrap();
        assert!(exact_score > prefix_score);
        assert!(prefix_score > word_score);
        assert!(word_score > sub_score);

        // Hidden extensions match both "pdf" and ".pdf" and rank below name substring matches.
        let ext_score = ext_only.search_score(&["pdf"]).unwrap();
        assert!(sub_score > ext_score);
        assert!(ext_only.matches_terms(&["pdf"]));
        assert!(ext_only.matches_terms(&[".pdf"]));
        assert!(xlsx_hidden.matches_terms(&["budget", "xlsx"]));
        assert!(!xlsx_hidden.matches_terms(&["."]));
    }

    #[test]
    fn category_membership_is_case_insensitive_including_legacy_json() {
        let mut category = Category::new(3, "Work".into(), 0, 0, None);
        assert!(category.add("C:\\Users\\Alice\\Desktop\\Report.PDF"));
        assert!(!category.add("c:\\users\\alice\\desktop\\report.pdf"));

        let file = FileMeta::new(
            "Report".into(),
            Some("c:\\USERS\\alice\\Desktop\\REPORT.pdf".into()),
            Some("c:\\USERS\\alice\\Desktop\\REPORT.pdf"),
            false,
            0,
            0,
        );
        assert!(category.contains(&file));
        assert!(category.remove("C:\\USERS\\ALICE\\DESKTOP\\REPORT.PDF"));
        assert!(!category.contains(&file));

        // Legacy preferences.json with mixed-case member keys deserializes normalized.
        let legacy_json = r#"{"id":4,"name":"Legacy","color":0,"glyph":0,"rule":null,"members":["C:\\Users\\Alice\\Desktop\\Legacy.DOCX"]}"#;
        let mut legacy: Category = serde_json::from_str(legacy_json).unwrap();
        let legacy_file = FileMeta::new(
            "Legacy".into(),
            Some("c:\\users\\alice\\desktop\\legacy.docx".into()),
            Some("c:\\users\\alice\\desktop\\legacy.docx"),
            false,
            0,
            0,
        );
        assert!(legacy.contains(&legacy_file));
        legacy.normalize_members();
        assert!(legacy.contains(&legacy_file));
    }

    #[test]
    fn scripts_get_warning_swatch_and_shell_executables_stay_shell_tiles() {
        for ext in SCRIPT_EXTENSIONS {
            let path = format!("C:\\Desktop\\run.{ext}");
            let meta = FileMeta::new("run".into(), None, Some(&path), false, 0, 0);
            assert!(meta.is_script, "expected is_script for .{ext}");
            let tile = meta.tile();
            assert_eq!(tile.kind, TileKind::Paper);
            assert_eq!(tile.swatch, 5);
            assert_eq!(tile.badge, ext.to_ascii_uppercase());
        }

        for ext in ["lnk", "url", "exe", "msi", "appref-ms"] {
            let path = format!("C:\\Desktop\\app.{ext}");
            let meta = FileMeta::new("app".into(), None, Some(&path), false, 0, 0);
            assert!(!meta.is_script, "expected non-script for .{ext}");
            assert_eq!(meta.tile().kind, TileKind::Shell);
        }

        let folder = FileMeta::new(
            "run.ps1".into(),
            None,
            Some("C:\\Desktop\\run.ps1"),
            true,
            0,
            0,
        );
        assert!(!folder.is_script);
        assert_eq!(folder.tile().kind, TileKind::Folder);
    }

    #[test]
    fn sort_indices_supports_explorer_name_folders_first_and_modified_desc() {
        let entries = [
            test_entry("zeta.txt", Some("C:\\zeta.txt"), false, 300, 10),
            test_entry("Beta", Some("C:\\Beta"), true, 100, 0),
            test_entry("alpha.txt", Some("C:\\alpha.txt"), false, 500, 20),
            test_entry("AlphaDir", Some("C:\\AlphaDir"), true, 500, 0),
        ];

        // 1: Name A-Z
        let mut indices = vec![0, 1, 2, 3];
        sort_indices(&entries, &mut indices, 1);
        assert_eq!(indices, vec![2, 3, 1, 0]);

        // 0: Explorer (original index order)
        sort_indices(&entries, &mut indices, 0);
        assert_eq!(indices, vec![0, 1, 2, 3]);

        // 2: Folders first then Name
        sort_indices(&entries, &mut indices, 2);
        assert_eq!(indices, vec![3, 1, 2, 0]);

        // 3: Date modified newest first, tie-break by Name
        sort_indices(&entries, &mut indices, 3);
        assert_eq!(indices, vec![2, 3, 0, 1]);
    }

    #[test]
    fn detects_recycle_bin_clsid_case_insensitively() {
        let bin = FileMeta::new(
            "Recycle Bin".into(),
            Some("::{645ff040-5081-101b-9f08-00aa002f954e}".into()),
            None,
            false,
            0,
            0,
        );
        assert!(bin.is_recycle_bin);
        assert!(bin.tile().is_recycle_bin);

        let other = FileMeta::new(
            "This PC".into(),
            Some("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into()),
            None,
            false,
            0,
            0,
        );
        assert!(!other.is_recycle_bin);
        assert!(!other.tile().is_recycle_bin);
    }
}
