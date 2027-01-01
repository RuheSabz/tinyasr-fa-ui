#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod asr_worker;
mod audio;
mod config;
mod file_transcriber;
mod hotkey;
mod input_sim;
mod models;

use asr_worker::{AsrEvent, AsrWorker, SessionParams, TypingMode};
use config::AppConfig;
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use hotkey::HotkeyController;
use models::{ModelEvent, ModelPaths};
use serde::Serialize;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

// GlobalHotKeyManager روی ویندوز شامل هندل پنجره Win32 (*mut c_void) است و Send/Sync نیست؛
// همچنین برای دریافت WM_HOTKEY باید روی ترد اصلی (دارای حلقه پیام Win32/WebView2) ایجاد شود.
thread_local! {
    static MAIN_HOTKEY_CTRL: RefCell<Option<HotkeyController>> = const { RefCell::new(None) };
}

/// تمامی فیلدهای AppState باید Send + Sync + 'static باشند.
struct AppState {
    config: Mutex<AppConfig>,
    model_paths: Mutex<Option<ModelPaths>>,
    model_status: Mutex<String>,
    is_downloading: AtomicBool,
    typing_mode: Mutex<TypingMode>,
    worker: Mutex<Option<AsrWorker>>,
    file_cancel: Mutex<Option<Arc<AtomicBool>>>,
    hotkey_id: Mutex<Option<u32>>,
}

#[derive(Debug, Clone, Serialize)]
struct AppStateDto {
    config: AppConfig,
    models_ready: bool,
    model_status: String,
    is_recording: bool,
    typing_mode: String,
    microphones: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct PickedFileDto {
    path: String,
    name: String,
    size: u64,
    ext: String,
}

#[derive(Debug, Clone, Serialize)]
struct ModelProgressDto {
    file: String,
    percent: u32,
}

#[derive(Debug, Clone, Serialize)]
struct PartialDto {
    open: String,
    tail: String,
    raw: String,
}

#[derive(Debug, Clone, Serialize)]
struct CommitDto {
    final_text: String,
    raw_text: String,
}

#[derive(Debug, Clone, Serialize)]
struct LevelDto {
    level: f32,
    db: i32,
}

#[derive(Debug, Clone, Serialize)]
struct TimerDto {
    elapsed_secs: u64,
    silence_elapsed_secs: f32,
    timeout_secs: u64,
}

fn mode_to_str(mode: TypingMode) -> &'static str {
    match mode {
        TypingMode::InAppTextBox => "in-app",
        TypingMode::DirectGlobal => "global",
    }
}

fn str_to_mode(s: &str) -> TypingMode {
    if s == "global" {
        TypingMode::DirectGlobal
    } else {
        TypingMode::InAppTextBox
    }
}

/// ثبت یا تغییر کلید میانبر سراسری روی ترد اصلی (امن از نظر Send/Sync و حلقه پیام Win32)
fn register_hotkey_on_main_thread(app: &AppHandle, shortcut: String) -> Result<u32, String> {
    let (tx, rx) = crossbeam_channel::bounded::<Result<u32, String>>(1);
    app.run_on_main_thread(move || {
        let res = MAIN_HOTKEY_CTRL.with(|cell| {
            let mut guard = cell.borrow_mut();
            if let Some(ctrl) = guard.as_mut() {
                ctrl.register(&shortcut)
            } else {
                match HotkeyController::new(&shortcut) {
                    Ok((ctrl, id)) => {
                        *guard = Some(ctrl);
                        Ok(id)
                    }
                    Err(e) => Err(e),
                }
            }
        });
        let _ = tx.send(res);
    })
    .map_err(|e| format!("خطا در ارسال دستور کلید میانبر به ترد اصلی: {e}"))?;

    rx.recv_timeout(Duration::from_secs(3))
        .map_err(|_| "پاسخی از ترد اصلی برای ثبت کلید میانبر دریافت نشد.".to_string())?
}

fn emit_model_check(app: AppHandle, auto_download: bool) {
    let state = app.state::<AppState>();
    if state.is_downloading.swap(true, Ordering::SeqCst) {
        return;
    }
    let models_dir = state.config.lock().unwrap().resolved_models_dir();
    *state.model_status.lock().unwrap() = "در حال بررسی یا دریافت مدل‌ها...".into();
    let _ = app.emit("asr-status", "در حال بررسی یا دریافت مدل‌ها...");

    thread::spawn(move || {
        let app_ev = app.clone();
        let res = models::ensure_models(&models_dir, auto_download, move |ev| match ev {
            ModelEvent::Status(msg) => {
                *app_ev.state::<AppState>().model_status.lock().unwrap() = msg.clone();
                let _ = app_ev.emit("asr-status", msg);
            }
            ModelEvent::Progress { file, fraction } => {
                let pct = (fraction * 100.0).round() as u32;
                let msg = format!("در حال دانلود {file}: {pct}%");
                *app_ev.state::<AppState>().model_status.lock().unwrap() = msg;
                let _ = app_ev.emit("model-progress", ModelProgressDto { file, percent: pct });
            }
            ModelEvent::Ready(paths) => {
                let st = app_ev.state::<AppState>();
                *st.model_paths.lock().unwrap() = Some(paths);
                *st.model_status.lock().unwrap() = "مدل‌ها آماده و بارگذاری‌پذیر هستند".into();
                st.is_downloading.store(false, Ordering::SeqCst);
                let _ = app_ev.emit("model-ready", true);
            }
            ModelEvent::Error(err) => {
                let st = app_ev.state::<AppState>();
                *st.model_status.lock().unwrap() = "مدل‌ها یافت نشدند".into();
                st.is_downloading.store(false, Ordering::SeqCst);
                let _ = app_ev.emit("asr-error", err);
            }
        });

        if let Err(err) = res {
            let st = app.state::<AppState>();
            *st.model_status.lock().unwrap() = "مدل‌ها یافت نشدند".into();
            st.is_downloading.store(false, Ordering::SeqCst);
            let _ = app.emit("asr-error", err);
        }
    });
}

fn start_recording_internal(app: &AppHandle, forced_mode: Option<TypingMode>) -> Result<(), String> {
    let state = app.state::<AppState>();

    if state.worker.lock().unwrap().is_some() {
        return Ok(());
    }

    let paths = state
        .model_paths
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| "مدل‌های en-fa.tzf و silero_vad.onnx هنوز آماده نیستند.".to_string())?;

    let mode = if let Some(m) = forced_mode {
        *state.typing_mode.lock().unwrap() = m;
        m
    } else {
        *state.typing_mode.lock().unwrap()
    };

    let cfg = state.config.lock().unwrap().clone();
    let params = SessionParams {
        mode,
        language: cfg.language.clone(),
        silence_timeout_secs: cfg.silence_timeout_secs,
        energy_threshold: cfg.energy_threshold,
        direct_typing_method: cfg.direct_typing_method,
        direct_live_replace: cfg.direct_live_replace,
        second_pass_enabled: cfg.second_pass_enabled,
        microphone_name: cfg.microphone_name.clone(),
        threads: cfg.effective_threads(),
    };

    let app_cb = app.clone();
    let worker = AsrWorker::start(paths, params, move |ev| match ev {
        AsrEvent::Status(msg) => {
            let _ = app_cb.emit("asr-status", msg);
        }
        AsrEvent::SessionStarted { mode } => {
            let _ = app_cb.emit("asr-started", mode_to_str(mode));
        }
        AsrEvent::PartialText { open, tail, raw } => {
            let _ = app_cb.emit("asr-partial", PartialDto { open, tail, raw });
        }
        AsrEvent::CommitText {
            final_text,
            raw_text,
        } => {
            let _ = app_cb.emit(
                "asr-commit",
                CommitDto {
                    final_text,
                    raw_text,
                },
            );
        }
        AsrEvent::ReplaceAll(text) => {
            let _ = app_cb.emit("asr-replace", text);
        }
        AsrEvent::AudioLevel { level, db } => {
            let _ = app_cb.emit("asr-level", LevelDto { level, db });
        }
        AsrEvent::Timer {
            elapsed_secs,
            silence_elapsed_secs,
            timeout_secs,
        } => {
            let _ = app_cb.emit(
                "asr-timer",
                TimerDto {
                    elapsed_secs,
                    silence_elapsed_secs,
                    timeout_secs,
                },
            );
        }
        AsrEvent::SessionEnded { reason } => {
            let _ = app_cb.state::<AppState>().worker.lock().unwrap().take();
            let _ = app_cb.emit("asr-ended", reason);
        }
        AsrEvent::Error(err) => {
            let _ = app_cb.state::<AppState>().worker.lock().unwrap().take();
            let _ = app_cb.emit("asr-error", err);
        }
    });

    *state.worker.lock().unwrap() = Some(worker);
    Ok(())
}

fn stop_recording_internal(app: &AppHandle) {
    let worker_opt = app.state::<AppState>().worker.lock().unwrap().take();
    if let Some(mut w) = worker_opt {
        thread::spawn(move || {
            w.stop();
        });
    }
}

#[tauri::command]
fn get_app_state(state: State<'_, AppState>) -> AppStateDto {
    AppStateDto {
        config: state.config.lock().unwrap().clone(),
        models_ready: state.model_paths.lock().unwrap().is_some(),
        model_status: state.model_status.lock().unwrap().clone(),
        is_recording: state.worker.lock().unwrap().is_some(),
        typing_mode: mode_to_str(*state.typing_mode.lock().unwrap()).to_string(),
        microphones: audio::list_microphones(),
    }
}

#[tauri::command]
fn list_microphones() -> Vec<String> {
    audio::list_microphones()
}

#[tauri::command]
fn ensure_models_cmd(app: AppHandle) {
    emit_model_check(app, true);
}

#[tauri::command]
fn set_typing_mode(mode: String, state: State<'_, AppState>) {
    *state.typing_mode.lock().unwrap() = str_to_mode(&mode);
}

#[tauri::command]
fn start_recording(app: AppHandle, mode: Option<String>) -> Result<(), String> {
    let forced = mode.as_deref().map(str_to_mode);
    start_recording_internal(&app, forced)
}

#[tauri::command]
fn stop_recording(app: AppHandle) {
    stop_recording_internal(&app);
}

#[tauri::command]
fn toggle_recording(app: AppHandle, mode: Option<String>) -> Result<bool, String> {
    let is_rec = app.state::<AppState>().worker.lock().unwrap().is_some();
    if is_rec {
        stop_recording_internal(&app);
        Ok(false)
    } else {
        let forced = mode.as_deref().map(str_to_mode);
        start_recording_internal(&app, forced)?;
        Ok(true)
    }
}

#[tauri::command]
fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    microphone_name: String,
    model_preset: String,
    hotkey: String,
    second_pass_enabled: bool,
    auto_copy_enabled: bool,
    silence_timeout_secs: Option<u64>,
    theme: Option<String>,
) -> Result<AppConfig, String> {
    let normalized_hotkey = hotkey.replace(" + ", "+").trim().to_string();

    if !normalized_hotkey.is_empty() {
        let new_id = register_hotkey_on_main_thread(&app, normalized_hotkey.clone())?;
        *state.hotkey_id.lock().unwrap() = Some(new_id);
    }

    let mut cfg = state.config.lock().unwrap();
    cfg.microphone_name = microphone_name;
    cfg.model_preset = model_preset;
    if !normalized_hotkey.is_empty() {
        cfg.hotkey = normalized_hotkey;
    }
    cfg.second_pass_enabled = second_pass_enabled;
    cfg.auto_copy_enabled = auto_copy_enabled;
    if let Some(secs) = silence_timeout_secs {
        cfg.silence_timeout_secs = secs.clamp(5, 60);
    }
    if let Some(t) = theme {
        cfg.theme = t;
    }
    cfg.save()?;
    let out = cfg.clone();
    drop(cfg);
    let _ = app.emit("settings-updated", out.clone());
    Ok(out)
}

#[tauri::command]
fn pick_audio_file() -> Option<PickedFileDto> {
    let path = rfd::FileDialog::new()
        .set_title("انتخاب فایل صوتی")
        .add_filter(
            "Audio Files",
            &["mp3", "wav", "m4a", "ogg", "flac", "aac", "wma"],
        )
        .pick_file()?;

    let meta = std::fs::metadata(&path).ok();
    let size = meta.map(|m| m.len()).unwrap_or(0);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("audio")
        .to_string();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("AUDIO")
        .to_uppercase();

    Some(PickedFileDto {
        path: path.to_string_lossy().to_string(),
        name,
        size,
        ext,
    })
}

#[tauri::command]
fn transcribe_audio_file(
    app: AppHandle,
    file_path: String,
    second_pass: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    if state.worker.lock().unwrap().is_some() {
        return Err("لطفاً ابتدا ضبط زنده را متوقف کنید.".into());
    }

    let paths = state
        .model_paths
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| "مدل‌های TinyASR هنوز آماده نیستند.".to_string())?;

    let cfg = state.config.lock().unwrap().clone();
    let cancel = Arc::new(AtomicBool::new(false));
    *state.file_cancel.lock().unwrap() = Some(cancel.clone());

    let path_buf = PathBuf::from(file_path);
    thread::spawn(move || {
        let app_ev = app.clone();
        let res = file_transcriber::run_file_transcription(
            paths,
            &path_buf,
            cfg.language.clone(),
            cfg.effective_threads(),
            second_pass,
            cancel,
            move |payload| {
                let _ = app_ev.emit("file-progress", payload);
            },
        );
        if let Err(err) = res {
            let _ = app.emit("asr-error", err);
            let _ = app.emit(
                "file-progress",
                file_transcriber::FileProgressPayload {
                    stage: "خطا در تبدیل فایل صوتی".into(),
                    percent: 0,
                    raw_text: String::new(),
                    final_text: String::new(),
                    done: true,
                    cancelled: true,
                },
            );
        }
        *app.state::<AppState>().file_cancel.lock().unwrap() = None;
    });

    Ok(())
}

#[tauri::command]
fn cancel_file_transcription(state: State<'_, AppState>) {
    if let Some(flag) = state.file_cancel.lock().unwrap().as_ref() {
        flag.store(true, Ordering::SeqCst);
    }
}

#[tauri::command]
fn save_text_file(content: String) -> Result<bool, String> {
    if content.trim().is_empty() {
        return Err("متنی برای ذخیره وجود ندارد.".into());
    }
    let Some(path) = rfd::FileDialog::new()
        .set_title("ذخیره فایل متنی")
        .set_file_name("tinyasr-fa-output.txt")
        .add_filter("Text File", &["txt"])
        .save_file()
    else {
        return Ok(false);
    };
    std::fs::write(&path, content).map_err(|e| format!("خطا در ذخیره فایل: {e}"))?;
    Ok(true)
}

#[tauri::command]
fn copy_to_clipboard(text: String) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("متنی برای کپی وجود ندارد.".into());
    }
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("خطا در دسترسی به کلیپ‌بورد: {e}"))?;
    cb.set_text(text)
        .map_err(|e| format!("خطا در کپی متن: {e}"))
}

fn main() {
    let config = AppConfig::load();
    let initial_hotkey = config.hotkey.clone();

    let app_state = AppState {
        config: Mutex::new(config),
        model_paths: Mutex::new(None),
        model_status: Mutex::new("در حال بررسی فایل‌های مدل...".into()),
        is_downloading: AtomicBool::new(false),
        typing_mode: Mutex::new(TypingMode::InAppTextBox),
        worker: Mutex::new(None),
        file_cancel: Mutex::new(None),
        hotkey_id: Mutex::new(None),
    };

    tauri::Builder::default()
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            get_app_state,
            list_microphones,
            ensure_models_cmd,
            set_typing_mode,
            start_recording,
            stop_recording,
            toggle_recording,
            save_settings,
            pick_audio_file,
            transcribe_audio_file,
            cancel_file_transcription,
            save_text_file,
            copy_to_clipboard,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            // مقداردهی GlobalHotKeyManager روی ترد اصلی (دارای حلقه پیام Win32)
            match HotkeyController::new(&initial_hotkey) {
                Ok((ctrl, id)) => {
                    MAIN_HOTKEY_CTRL.with(|cell| {
                        *cell.borrow_mut() = Some(ctrl);
                    });
                    *handle.state::<AppState>().hotkey_id.lock().unwrap() = Some(id);
                }
                Err(e) => {
                    eprintln!("Hotkey init warning: {e}");
                }
            }

            emit_model_check(handle.clone(), true);

            // رشته گوش دادن به رویدادهای کلید میانبر سراسری (پیش‌فرض F9)
            thread::spawn(move || loop {
                while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
                    if ev.state == HotKeyState::Pressed {
                        let expected_id = *handle.state::<AppState>().hotkey_id.lock().unwrap();
                        if Some(ev.id) == expected_id {
                            let is_rec =
                                handle.state::<AppState>().worker.lock().unwrap().is_some();
                            if is_rec {
                                stop_recording_internal(&handle);
                            } else {
                                let _ = start_recording_internal(
                                    &handle,
                                    Some(TypingMode::DirectGlobal),
                                );
                            }
                        }
                    }
                }
                thread::sleep(Duration::from_millis(35));
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("خطا در اجرای برنامه TinyASR FA");
}
