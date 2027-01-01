//! ماژول مدیریت کلید میانبر سراسری (پیش‌فرض F9) قابل تغییر از طریق تنظیمات

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::GlobalHotKeyManager;

pub struct HotkeyController {
    manager: GlobalHotKeyManager,
    current: Option<HotKey>,
}

impl HotkeyController {
    pub fn new(shortcut: &str) -> Result<(Self, u32), String> {
        let manager = GlobalHotKeyManager::new()
            .map_err(|e| format!("خطا در راه‌اندازی مدیر کلید میانبر: {e}"))?;
        let mut ctrl = Self {
            manager,
            current: None,
        };
        let id = ctrl.register(shortcut)?;
        Ok((ctrl, id))
    }

    pub fn register(&mut self, shortcut: &str) -> Result<u32, String> {
        if let Some(old) = self.current.take() {
            let _ = self.manager.unregister(old);
        }
        let hk = parse_hotkey(shortcut)?;
        self.manager
            .register(hk)
            .map_err(|e| format!("ثبت کلید میانبر «{shortcut}» ناموفق بود: {e}"))?;
        let id = hk.id();
        self.current = Some(hk);
        Ok(id)
    }
}

/// فهرست کلیدهای آماده برای انتخاب در رابط کاربری تنظیمات
pub const PRESET_HOTKEYS: &[&str] = &[
    "F9",
    "F8",
    "F10",
    "F7",
    "F11",
    "F12",
    "Ctrl+Shift+Space",
    "Ctrl+Alt+V",
    "Ctrl+Alt+S",
    "Alt+Q",
];

pub fn parse_hotkey(spec: &str) -> Result<HotKey, String> {
    let mut mods = Modifiers::empty();
    let mut key_code: Option<Code> = None;

    for raw in spec.split('+') {
        let part = raw.trim().to_ascii_uppercase();
        match part.as_str() {
            "CTRL" | "CONTROL" => mods |= Modifiers::CONTROL,
            "ALT" => mods |= Modifiers::ALT,
            "SHIFT" => mods |= Modifiers::SHIFT,
            "WIN" | "SUPER" | "META" => mods |= Modifiers::SUPER,
            "F1" => key_code = Some(Code::F1),
            "F2" => key_code = Some(Code::F2),
            "F3" => key_code = Some(Code::F3),
            "F4" => key_code = Some(Code::F4),
            "F5" => key_code = Some(Code::F5),
            "F6" => key_code = Some(Code::F6),
            "F7" => key_code = Some(Code::F7),
            "F8" => key_code = Some(Code::F8),
            "F9" => key_code = Some(Code::F9),
            "F10" => key_code = Some(Code::F10),
            "F11" => key_code = Some(Code::F11),
            "F12" => key_code = Some(Code::F12),
            "SPACE" => key_code = Some(Code::Space),
            "INSERT" => key_code = Some(Code::Insert),
            "PAUSE" => key_code = Some(Code::Pause),
            "A" => key_code = Some(Code::KeyA),
            "B" => key_code = Some(Code::KeyB),
            "C" => key_code = Some(Code::KeyC),
            "D" => key_code = Some(Code::KeyD),
            "E" => key_code = Some(Code::KeyE),
            "F" => key_code = Some(Code::KeyF),
            "G" => key_code = Some(Code::KeyG),
            "H" => key_code = Some(Code::KeyH),
            "I" => key_code = Some(Code::KeyI),
            "J" => key_code = Some(Code::KeyJ),
            "K" => key_code = Some(Code::KeyK),
            "L" => key_code = Some(Code::KeyL),
            "M" => key_code = Some(Code::KeyM),
            "N" => key_code = Some(Code::KeyN),
            "O" => key_code = Some(Code::KeyO),
            "P" => key_code = Some(Code::KeyP),
            "Q" => key_code = Some(Code::KeyQ),
            "R" => key_code = Some(Code::KeyR),
            "S" => key_code = Some(Code::KeyS),
            "T" => key_code = Some(Code::KeyT),
            "U" => key_code = Some(Code::KeyU),
            "V" => key_code = Some(Code::KeyV),
            "W" => key_code = Some(Code::KeyW),
            "X" => key_code = Some(Code::KeyX),
            "Y" => key_code = Some(Code::KeyY),
            "Z" => key_code = Some(Code::KeyZ),
            other => return Err(format!("کلید ناشناخته در میانبر: {other}")),
        }
    }

    let code = key_code.ok_or_else(|| format!("کلید اصلی در میانبر «{spec}» یافت نشد."))?;
    let mods_opt = if mods.is_empty() { None } else { Some(mods) };
    Ok(HotKey::new(mods_opt, code))
}
