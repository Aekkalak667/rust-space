use std::fmt;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_DOWN, VK_END, VK_F1, VK_F24,
    VK_HOME, VK_INSERT, VK_LEFT, VK_NEXT, VK_OEM_3, VK_OEM_MINUS, VK_OEM_PLUS, VK_PRIOR, VK_RIGHT,
    VK_SPACE, VK_TAB, VK_UP,
};

const NAMED_KEYS: [(&str, u16); 14] = [
    ("Space", VK_SPACE.0),
    ("Tab", VK_TAB.0),
    ("Backquote", VK_OEM_3.0),
    ("Minus", VK_OEM_MINUS.0),
    ("Equal", VK_OEM_PLUS.0),
    ("Insert", VK_INSERT.0),
    ("Home", VK_HOME.0),
    ("End", VK_END.0),
    ("PageUp", VK_PRIOR.0),
    ("PageDown", VK_NEXT.0),
    ("Left", VK_LEFT.0),
    ("Right", VK_RIGHT.0),
    ("Up", VK_UP.0),
    ("Down", VK_DOWN.0),
];

const MODIFIERS: [(&str, HOT_KEY_MODIFIERS); 4] = [
    ("Ctrl", MOD_CONTROL),
    ("Alt", MOD_ALT),
    ("Shift", MOD_SHIFT),
    ("Win", MOD_WIN),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Hotkey {
    pub(crate) modifiers: HOT_KEY_MODIFIERS,
    pub(crate) key: u16,
}

impl Default for Hotkey {
    fn default() -> Self {
        Self {
            modifiers: MOD_CONTROL | MOD_ALT,
            key: VK_SPACE.0,
        }
    }
}

impl Hotkey {
    pub(crate) fn parse(specification: &str) -> Option<Self> {
        let mut parts = specification.split('+').map(str::trim);
        let key = parts.next_back()?;
        let mut modifiers = HOT_KEY_MODIFIERS(0);
        for part in parts {
            let (_, modifier) = MODIFIERS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(part))?;
            if modifiers.contains(*modifier) {
                return None;
            }
            modifiers |= *modifier;
        }
        if modifiers.0 == 0 || modifiers == MOD_SHIFT {
            return None;
        }
        let upper = key.to_ascii_uppercase();
        let key = match upper.as_bytes() {
            [byte] if byte.is_ascii_alphanumeric() => u16::from(*byte),
            _ => match NAMED_KEYS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
            {
                Some((_, code)) => *code,
                None => {
                    let number = upper.strip_prefix('F')?.parse::<u16>().ok()?;
                    if !(1..=24).contains(&number) {
                        return None;
                    }
                    VK_F1.0 + number - 1
                }
            },
        };
        Some(Self { modifiers, key })
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, modifier) in MODIFIERS {
            if self.modifiers.contains(modifier) {
                write!(formatter, "{name}+")?;
            }
        }
        if let Some((name, _)) = NAMED_KEYS.iter().find(|(_, code)| *code == self.key) {
            return formatter.write_str(name);
        }
        if (VK_F1.0..=VK_F24.0).contains(&self.key) {
            return write!(formatter, "F{}", self.key - VK_F1.0 + 1);
        }
        write!(
            formatter,
            "{}",
            char::from_u32(u32::from(self.key)).unwrap_or('?')
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_preserves_valid_modifiers_and_rejects_unmodified_or_ambiguous_keys() {
        assert_eq!(Hotkey::parse("alt + CTRL + space"), Some(Hotkey::default()));
        assert_eq!(
            Hotkey::parse("Win+Shift+f11").unwrap().to_string(),
            "Shift+Win+F11"
        );
        for text in [
            "A",
            "Shift+A",
            "Ctrl+Ctrl+P",
            "Ctrl++P",
            "Ctrl+F25",
            "Ctrl+P+K",
        ] {
            assert!(Hotkey::parse(text).is_none(), "{text}");
        }
    }

    #[test]
    fn shortcut_supports_additional_named_keys() {
        for (input, expected, vk) in [
            ("Ctrl+Alt+tab", "Ctrl+Alt+Tab", VK_TAB.0),
            ("Alt+Backquote", "Alt+Backquote", VK_OEM_3.0),
            ("Ctrl+Minus", "Ctrl+Minus", VK_OEM_MINUS.0),
            ("Win+Equal", "Win+Equal", VK_OEM_PLUS.0),
        ] {
            let parsed = Hotkey::parse(input).unwrap();
            assert_eq!(parsed.key, vk);
            assert_eq!(parsed.to_string(), expected);
        }
    }
}
