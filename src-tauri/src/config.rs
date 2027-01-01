use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// تنظیمات ذخیره‌شونده برنامه در فایل config.json
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// کلید میانبر سراسری برای شروع/توقف حالت تایپ مستقیم (پیش‌فرض: F9)
    pub hotkey: String,
    /// زبان فعال مدل en-fa ("fa" برای فارسی یا "en" برای انگلیسی)
    pub language: String,
    /// مدت سکوت (به ثانیه) پیش از پایان خودکار جلسه ضبط (پیش‌فرض: 15 ثانیه)
    pub silence_timeout_secs: u64,
    /// آستانه انرژی صدا (RMS) برای تشخیص ادامه صحبت
    pub energy_threshold: f32,
    /// روش تایپ مستقیم در برنامه‌های دیگر
    pub direct_typing_method: DirectTypingMethod,
    /// فعال‌سازی جایگزینی متن موقت در حالت تایپ مستقیم با کلید Backspace
    pub direct_live_replace: bool,
    /// فعال‌سازی اصلاحات گذر دوم (بازکدگذاری کامل کانتکست)
    pub second_pass_enabled: bool,
    /// کپی خودکار پس از پایان ضبط
    pub auto_copy_enabled: bool,
    /// میکروفون انتخاب‌شده (خالی = میکروفون پیش‌فرض سیستم)
    pub microphone_name: String,
    /// حالت مدل ("fast" | "balanced" | "accurate")
    pub model_preset: String,
    /// تعداد رشته‌های پردازشی CPU برای موتور TinyASR
    pub threads: usize,
    /// مسیر دلخواه پوشه مدل‌ها (اگر خالی باشد کنار فایل اجرایی بررسی می‌شود)
    pub models_dir: String,
    /// تم رابط کاربری ("light" | "dark")
    pub theme: String,
    /// نمایش پنجره برنامه همیشه روی سایر پنجره‌ها
    pub always_on_top: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DirectTypingMethod {
    /// استفاده از SendInput و KEYEVENTF_UNICODE
    UnicodeSendInput,
    /// استفاده از کلیپ‌بورد (Ctrl+V) برای حفظ کامل اتصال حروف و جهت متن فارسی/انگلیسی
    ClipboardPaste,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            hotkey: "F9".to_string(),
            language: "fa".to_string(),
            silence_timeout_secs: 15,
            energy_threshold: 0.012,
            direct_typing_method: DirectTypingMethod::ClipboardPaste,
            direct_live_replace: false,
            second_pass_enabled: true,
            auto_copy_enabled: false,
            microphone_name: String::new(),
            model_preset: "balanced".to_string(),
            threads: 4,
            models_dir: String::new(),
            theme: "light".to_string(),
            always_on_top: false,
        }
    }
}

impl AppConfig {
    /// مسیر فایل پیکربندی در کنار فایل اجرایی
    pub fn config_path() -> PathBuf {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        exe_dir.join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&content) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("خطا در تبدیل تنظیمات به JSON: {e}"))?;
        std::fs::write(&path, json)
            .map_err(|e| format!("خطا در ذخیره فایل تنظیمات ({}): {e}", path.display()))
    }

    /// تعیین پوشه مدل‌ها (کنار exe یا پوشه models/)
    pub fn resolved_models_dir(&self) -> PathBuf {
        if !self.models_dir.trim().is_empty() {
            return PathBuf::from(self.models_dir.trim());
        }
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        exe_dir.join("models")
    }

    /// تعیین تعداد رشته‌های پردازشی بر اساس حالت انتخابی کاربر
    pub fn effective_threads(&self) -> usize {
        match self.model_preset.as_str() {
            "fast" => 2,
            "accurate" => self.threads.max(4),
            _ => self.threads.max(1),
        }
    }
}
