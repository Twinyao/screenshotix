use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VIRTUAL_KEY, VK_ADD, VK_BACK,
    VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_F1, VK_F4, VK_F12, VK_F24, VK_HOME, VK_INSERT,
    VK_LEFT, VK_MULTIPLY, VK_NEXT, VK_OEM_3, VK_PAUSE, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SCROLL,
    VK_SNAPSHOT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP,
};

const NAMED_KEYS: [(&str, VIRTUAL_KEY); 22] = [
    ("Backspace", VK_BACK),
    ("Tab", VK_TAB),
    ("Enter", VK_RETURN),
    ("Pause", VK_PAUSE),
    ("Space", VK_SPACE),
    ("PageUp", VK_PRIOR),
    ("PageDown", VK_NEXT),
    ("End", VK_END),
    ("Home", VK_HOME),
    ("Left", VK_LEFT),
    ("Up", VK_UP),
    ("Right", VK_RIGHT),
    ("Down", VK_DOWN),
    ("PrtScr", VK_SNAPSHOT),
    ("Insert", VK_INSERT),
    ("Delete", VK_DELETE),
    ("Num*", VK_MULTIPLY),
    ("Num+", VK_ADD),
    ("Num-", VK_SUBTRACT),
    ("Num/", VK_DIVIDE),
    ("ScrollLock", VK_SCROLL),
    ("`", VK_OEM_3),
];
const NAMED_MODIFIERS: [(&str, HOT_KEY_MODIFIERS); 4] = [
    ("Ctrl", MOD_CONTROL),
    ("Alt", MOD_ALT),
    ("Shift", MOD_SHIFT),
    ("Win", MOD_WIN),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hotkey {
    pub modifiers: HOT_KEY_MODIFIERS,
    pub key: VIRTUAL_KEY,
}

impl Hotkey {
    pub const fn print_screen(modifiers: HOT_KEY_MODIFIERS) -> Self {
        Self {
            modifiers,
            key: VK_SNAPSHOT,
        }
    }

    pub const fn is_debugger_key(&self) -> bool {
        self.key == VK_F12 && self.modifiers & !MOD_SHIFT == 0
    }

    pub const fn is_allowed(&self) -> bool {
        let is_window_close = self.key == VK_F4 && self.modifiers & !MOD_SHIFT == MOD_ALT;
        let is_free_key = matches!(
            self.key,
            VK_SNAPSHOT | VK_PAUSE | VK_SCROLL | VK_F1..=VK_F24
        );
        !is_window_close && (is_free_key || self.modifiers.count_ones() >= 2)
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, modifier) in NAMED_MODIFIERS {
            if self.modifiers & modifier != 0 {
                write!(formatter, "{name}+")?;
            }
        }
        formatter.write_str(&key_name(self.key).unwrap_or_default())
    }
}

impl From<Hotkey> for String {
    fn from(hotkey: Hotkey) -> Self {
        hotkey.to_string()
    }
}

impl TryFrom<String> for Hotkey {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl FromStr for Hotkey {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut modifiers = 0;
        let mut rest = text;
        while let Some((name, tail)) = rest.split_once('+').filter(|(_, tail)| !tail.is_empty()) {
            let (_, modifier) = NAMED_MODIFIERS
                .iter()
                .find(|(known, _)| *known == name)
                .ok_or("unknown modifier")?;
            modifiers |= modifier;
            rest = tail;
        }
        let key = known_keys()
            .find(|key| key_name(*key).as_deref() == Some(rest))
            .ok_or("unknown key")?;
        let hotkey = Self { modifiers, key };
        if hotkey.is_allowed() {
            Ok(hotkey)
        } else {
            Err("hotkey is not allowed")
        }
    }
}

pub fn known_keys() -> impl Iterator<Item = VIRTUAL_KEY> {
    (0_u16..=0xFF).filter(|key| key_name(*key).is_some())
}

fn key_name(key: VIRTUAL_KEY) -> Option<String> {
    if let VK_F1..=VK_F24 = key {
        return Some(format!("F{}", key - VK_F1 + 1));
    }
    let character = u8::try_from(key).ok().map(char::from)?;
    if character.is_ascii_uppercase() || character.is_ascii_digit() {
        return Some(character.to_string());
    }
    NAMED_KEYS
        .iter()
        .find(|(_, code)| *code == key)
        .map(|(name, _)| (*name).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_f12_alone_or_with_shift_belongs_to_the_debugger() {
        let is_debugger_key = |text: &str| text.parse::<Hotkey>().unwrap().is_debugger_key();
        assert!(["F12", "Shift+F12"].into_iter().all(is_debugger_key));
        assert!(
            !["F11", "Ctrl+F12", "Alt+F12", "Ctrl+Shift+F12"]
                .into_iter()
                .any(is_debugger_key)
        );
    }

    #[test]
    fn text_form_survives_a_round_trip() {
        for key in known_keys() {
            let hotkey = Hotkey {
                modifiers: MOD_CONTROL | MOD_SHIFT,
                key,
            };
            assert_eq!(hotkey.to_string().parse(), Ok(hotkey));
        }
        assert_eq!("PrtScr".parse(), Ok(Hotkey::print_screen(0)));
        assert_eq!("Win+PrtScr".parse(), Ok(Hotkey::print_screen(MOD_WIN)));
        assert_eq!(
            "Ctrl+Alt+PrtScr".parse(),
            Ok(Hotkey::print_screen(MOD_CONTROL | MOD_ALT))
        );
        assert_eq!(
            Hotkey::print_screen(MOD_CONTROL | MOD_ALT).to_string(),
            "Ctrl+Alt+PrtScr"
        );
    }

    #[test]
    fn never_sees_mouse_buttons() {
        for button in 0x01..=0x06 {
            assert!(known_keys().all(|key| key != button), "{button}");
        }
    }

    #[test]
    fn refuses_keys_needed_for_normal_work() {
        for text in [
            "Alt+F4",
            "Alt+Shift+F4",
            "K",
            "Shift+K",
            "Enter",
            "Ctrl+C",
            "Ctrl+V",
            "Alt+Tab",
            "Win+E",
            "Hyper+K",
            "",
        ] {
            assert!(text.parse::<Hotkey>().is_err(), "{text}");
        }
        for text in [
            "F9",
            "Pause",
            "Shift+PrtScr",
            "Ctrl+Alt+Num+",
            "Ctrl+Shift+K",
        ] {
            assert!(text.parse::<Hotkey>().is_ok(), "{text}");
        }
    }
}
