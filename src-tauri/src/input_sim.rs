//! ماژول شبیه‌سازی ورودی یونیکد در ویندوز (SendInput + KEYEVENTF_UNICODE) و جایگزین کلیپ‌بورد

use crate::config::DirectTypingMethod;
use std::thread;
use std::time::Duration;

/// درج متن نهایی یا موقت در پنجره فعال ویندوز
pub fn type_text(text: &str, method: DirectTypingMethod) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    match method {
        DirectTypingMethod::UnicodeSendInput => send_unicode_text(text),
        DirectTypingMethod::ClipboardPaste => paste_via_clipboard(text),
    }
}

/// حذف `count` کاراکتر از پنجره فعال (برای جایگزینی متن موقت با نتیجه نهایی گذر دوم)
pub fn send_backspaces(count: usize) -> Result<(), String> {
    if count == 0 {
        return Ok(());
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_BACK,
        };
        let mut inputs = Vec::with_capacity(count * 2);
        for _ in 0..count {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_BACK,
                        wScan: 0,
                        dwFlags: Default::default(),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_BACK,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            return Err("ارسال کلیدهای Backspace ناقص بود.".into());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = count;
        Err("شبیه‌سازی صفحه‌کلید فقط روی ویندوز فعال است.".into())
    }
}

/// تایپ مستقیم با SendInput و KEYEVENTF_UNICODE (پشتیبانی از جفت‌های UTF-16)
fn send_unicode_text(text: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            KEYEVENTF_UNICODE, VIRTUAL_KEY,
        };

        let utf16: Vec<u16> = text.encode_utf16().collect();
        let mut inputs = Vec::with_capacity(utf16.len() * 2);
        for code in utf16 {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: code,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: code,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            // جایگزین خودکار با کلیپ‌بورد در صورت مسدود شدن SendInput
            return paste_via_clipboard(text);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        Err("تایپ مستقیم Unicode فقط روی ویندوز فعال است.".into())
    }
}

/// جایگزین ایمن و فوق‌العاده مطمئن برای متن‌های دوجهته فارسی/انگلیسی از طریق Ctrl+V
fn paste_via_clipboard(text: &str) -> Result<(), String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("خطا در دسترسی به کلیپ‌بورد: {e}"))?;
    let previous = clipboard.get_text().ok();
    clipboard
        .set_text(text.to_string())
        .map_err(|e| format!("خطا در نوشتن متن در کلیپ‌بورد: {e}"))?;

    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL,
            VK_V,
        };
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_CONTROL,
                        wScan: 0,
                        dwFlags: Default::default(),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_V,
                        wScan: 0,
                        dwFlags: Default::default(),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_V,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_CONTROL,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        unsafe {
            SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }

    // صبر کوتاه برای خوانده‌شدن کلیپ‌بورد توسط برنامه مقصد و سپس بازیابی مقدار قبلی
    if let Some(prev) = previous {
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(180));
            if let Ok(mut cb) = arboard::Clipboard::new() {
                let _ = cb.set_text(prev);
            }
        });
    }
    Ok(())
}
