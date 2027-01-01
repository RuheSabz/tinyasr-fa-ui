//! رشته پس‌زمینه پردازش صوت با TinyASR:
//! - استریم زنده (Partial: open + tail)
//! - بررسی گذر دوم (بازکدگذاری با کانتکست کامل در Event::Commit و پایان جلسه)
//! - ارسال هم‌زمان خروجی خام (گذر اول) و نهایی (گذر دوم) به رابط کاربری Tauri
//! - تایم‌اوت سکوت 15 ثانیه‌ای برای توقف خودکار ضبط
//! - ارسال متن به کادر درون‌برنامه‌ای یا تایپ مستقیم جهانی در ویندوز

use crate::audio::MicCapture;
use crate::config::DirectTypingMethod;
use crate::input_sim;
use crate::models::ModelPaths;
use crossbeam_channel::{bounded, Receiver, Sender};
use serde::Serialize;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum TypingMode {
    /// نمایش در کادر متن درون‌برنامه‌ای
    InAppTextBox,
    /// تایپ مستقیم در پنجره فعال ویندوز
    DirectGlobal,
}

#[derive(Debug, Clone)]
pub struct SessionParams {
    pub mode: TypingMode,
    pub language: String,
    pub silence_timeout_secs: u64,
    pub energy_threshold: f32,
    pub direct_typing_method: DirectTypingMethod,
    pub direct_live_replace: bool,
    pub second_pass_enabled: bool,
    pub microphone_name: String,
    pub threads: usize,
}

#[derive(Debug, Clone)]
pub enum AsrEvent {
    Status(String),
    SessionStarted { mode: TypingMode },
    /// پیش‌نمایش زنده حین صحبت (open = بازکدگذاری‌شده با کانتکست کامل، tail = جریان سریع)
    PartialText { open: String, tail: String, raw: String },
    /// متن نهایی یک جمله پس از گذر دوم و تشخیص پایان جمله (VAD/EOU)
    CommitText { final_text: String, raw_text: String },
    /// جایگزینی کل متن نهایی در پایان جلسه (در صورت ارسال Event::Replace توسط TinyASR)
    ReplaceAll(String),
    /// سطح لحظه‌ای صدای میکروفون (0.0 تا 1.0 و دسی‌بل)
    AudioLevel { level: f32, db: i32 },
    /// زمان سپری‌شده و تایمر سکوت
    Timer { elapsed_secs: u64, silence_elapsed_secs: f32, timeout_secs: u64 },
    /// پایان جلسه (توسط کاربر یا پس از 15 ثانیه سکوت)
    SessionEnded { reason: String },
    Error(String),
}

pub struct AsrWorker {
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AsrWorker {
    pub fn start(
        model_paths: ModelPaths,
        params: SessionParams,
        on_event: impl Fn(AsrEvent) + Send + 'static,
    ) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = stop_flag.clone();

        let handle = thread::spawn(move || {
            run_session(model_paths, params, stop_thread, on_event);
        });

        Self {
            stop_flag,
            handle: Some(handle),
        }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for AsrWorker {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

/// چسباندن کلمات TinyASR با رعایت پرچم `join`
pub fn join_words(words: &[tinyasr::Word]) -> String {
    let mut out = String::new();
    for w in words {
        let t = w.text.trim();
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(t);
    }
    out
}

fn calc_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

fn rms_to_db(rms: f32) -> i32 {
    if rms <= 1e-4 {
        -60
    } else {
        let db = 20.0 * rms.log10();
        db.clamp(-60.0, 0.0).round() as i32
    }
}

fn run_session(
    paths: ModelPaths,
    params: SessionParams,
    stop_flag: Arc<AtomicBool>,
    on_event: impl Fn(AsrEvent),
) {
    on_event(AsrEvent::Status("در حال بارگذاری مدل TinyASR...".into()));

    let asr_bytes = match fs::read(&paths.asr_path) {
        Ok(b) => b,
        Err(e) => {
            on_event(AsrEvent::Error(format!(
                "خطا در خواندن فایل مدل ASR ({}): {e}",
                paths.asr_path.display()
            )));
            return;
        }
    };
    let vad_bytes = match fs::read(&paths.vad_path) {
        Ok(b) => b,
        Err(e) => {
            on_event(AsrEvent::Error(format!(
                "خطا در خواندن فایل Silero VAD ({}): {e}",
                paths.vad_path.display()
            )));
            return;
        }
    };

    let mut models = match tinyasr::Models::load(tinyasr::Files {
        asr: &asr_bytes,
        vad: &vad_bytes,
    }) {
        Ok(m) => m,
        Err(e) => {
            on_event(AsrEvent::Error(format!(
                "خطا در بارگذاری مدل‌ها در موتور TinyASR: {e}"
            )));
            return;
        }
    };

    if params.threads > 1 {
        models.set_threads(params.threads);
    }

    let available = models.langs();
    let chosen_lang = if available.iter().any(|&l| l == params.language) {
        params.language.clone()
    } else if available.iter().any(|&l| l == "fa") {
        "fa".to_string()
    } else {
        available.first().copied().unwrap_or("fa").to_string()
    };

    let mut session = match tinyasr::Session::new(&models, &chosen_lang, tinyasr::Options::default())
    {
        Ok(s) => s,
        Err(e) => {
            on_event(AsrEvent::Error(format!(
                "خطا در ایجاد جلسه تشخیص گفتار برای زبان «{chosen_lang}»: {e}"
            )));
            return;
        }
    };

    let (audio_tx, audio_rx): (Sender<Vec<f32>>, Receiver<Vec<f32>>) = bounded(64);
    let preferred_mic = if params.microphone_name.trim().is_empty() {
        None
    } else {
        Some(params.microphone_name.as_str())
    };
    let mic = match MicCapture::start(audio_tx, preferred_mic) {
        Ok(m) => m,
        Err(e) => {
            on_event(AsrEvent::Error(e));
            return;
        }
    };

    on_event(AsrEvent::SessionStarted { mode: params.mode });

    let session_start = Instant::now();
    let timeout = Duration::from_secs(params.silence_timeout_secs.max(3));
    let mut last_speech = Instant::now();
    let mut last_timer_emit = Instant::now();
    let mut end_reason = "ضبط با موفقیت پایان یافت و متن نهایی شد.".to_string();

    let mut direct_partial_chars: usize = 0;
    let mut last_raw_partial = String::new();

    let mut pending_pcm: Vec<f32> = Vec::with_capacity(4096);
    let chunk_target = 2560usize;

    while !stop_flag.load(Ordering::Relaxed) {
        match audio_rx.recv_timeout(Duration::from_millis(80)) {
            Ok(samples) => {
                let rms = calc_rms(&samples);
                on_event(AsrEvent::AudioLevel {
                    level: (rms * 8.0).clamp(0.0, 1.0),
                    db: rms_to_db(rms),
                });

                if rms >= params.energy_threshold {
                    last_speech = Instant::now();
                }
                pending_pcm.extend_from_slice(&samples);
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                end_reason = "ارتباط با میکروفون قطع شد.".to_string();
                break;
            }
        }

        if pending_pcm.len() >= chunk_target {
            let chunk: Vec<f32> = pending_pcm.drain(..).collect();
            let events = session.push(&chunk);
            let mut saw_text = false;
            handle_tinyasr_events(
                events,
                &params,
                &on_event,
                &mut direct_partial_chars,
                &mut last_raw_partial,
                &mut saw_text,
            );
            if saw_text {
                last_speech = Instant::now();
            }
        }

        let elapsed = last_speech.elapsed();
        if last_timer_emit.elapsed() >= Duration::from_millis(250) {
            last_timer_emit = Instant::now();
            on_event(AsrEvent::Timer {
                elapsed_secs: session_start.elapsed().as_secs(),
                silence_elapsed_secs: elapsed.as_secs_f32(),
                timeout_secs: params.silence_timeout_secs,
            });
        }

        if elapsed >= timeout {
            end_reason = format!(
                "پس از {} ثانیه سکوت، ضبط به‌طور خودکار پایان یافت.",
                params.silence_timeout_secs
            );
            break;
        }
    }

    mic.stop();

    if !pending_pcm.is_empty() {
        let events = session.push(&pending_pcm);
        let mut saw_text = false;
        handle_tinyasr_events(
            events,
            &params,
            &on_event,
            &mut direct_partial_chars,
            &mut last_raw_partial,
            &mut saw_text,
        );
    }

    on_event(AsrEvent::Status("در حال اعمال اصلاحات نگارشی (گذر دوم)...".into()));
    let finish_events = session.finish();
    let mut saw_text = false;
    handle_tinyasr_events(
        finish_events,
        &params,
        &on_event,
        &mut direct_partial_chars,
        &mut last_raw_partial,
        &mut saw_text,
    );

    on_event(AsrEvent::SessionEnded { reason: end_reason });
}

fn handle_tinyasr_events(
    events: Vec<tinyasr::Event>,
    params: &SessionParams,
    on_event: &impl Fn(AsrEvent),
    direct_partial_chars: &mut usize,
    last_raw_partial: &mut String,
    saw_text: &mut bool,
) {
    for ev in events {
        match ev {
            tinyasr::Event::Partial { open, tail } => {
                let open_str = join_words(&open);
                let tail_str = join_words(&tail);
                let combined = match (open_str.is_empty(), tail_str.is_empty()) {
                    (false, false) => format!("{open_str} {tail_str}"),
                    (false, true) => open_str.clone(),
                    (true, false) => tail_str.clone(),
                    (true, true) => String::new(),
                };
                if !combined.is_empty() {
                    *saw_text = true;
                    *last_raw_partial = combined.clone();
                }
                on_event(AsrEvent::PartialText {
                    open: open_str,
                    tail: tail_str,
                    raw: combined.clone(),
                });

                if params.mode == TypingMode::DirectGlobal && params.direct_live_replace {
                    if *direct_partial_chars > 0 {
                        let _ = input_sim::send_backspaces(*direct_partial_chars);
                    }
                    if !combined.is_empty() {
                        let _ = input_sim::type_text(&combined, params.direct_typing_method);
                        *direct_partial_chars = combined.chars().count();
                    } else {
                        *direct_partial_chars = 0;
                    }
                }
            }
            tinyasr::Event::Commit(words) => {
                let final_text = join_words(&words);
                if final_text.is_empty() {
                    continue;
                }
                let raw_text = if last_raw_partial.trim().is_empty() {
                    final_text.clone()
                } else {
                    std::mem::take(last_raw_partial)
                };
                let chosen_final = if params.second_pass_enabled {
                    final_text
                } else {
                    raw_text.clone()
                };
                *saw_text = true;
                on_event(AsrEvent::CommitText {
                    final_text: chosen_final.clone(),
                    raw_text,
                });

                if params.mode == TypingMode::DirectGlobal {
                    if *direct_partial_chars > 0 {
                        let _ = input_sim::send_backspaces(*direct_partial_chars);
                        *direct_partial_chars = 0;
                    }
                    let with_space = format!("{chosen_final} ");
                    if let Err(e) = input_sim::type_text(&with_space, params.direct_typing_method) {
                        on_event(AsrEvent::Error(e));
                    }
                }
            }
            tinyasr::Event::Replace(words) => {
                if params.second_pass_enabled {
                    let text = join_words(&words);
                    if !text.is_empty() {
                        *saw_text = true;
                        on_event(AsrEvent::ReplaceAll(text));
                    }
                }
            }
            _ => {}
        }
    }
}
