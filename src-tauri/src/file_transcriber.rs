//! تبدیل فایل صوتی (MP3, WAV, M4A, OGG, FLAC) به متن با symphonia و TinyASR

use crate::asr_worker::join_words;
use crate::audio::{LinearResampler, TARGET_SAMPLE_RATE};
use crate::models::ModelPaths;
use serde::Serialize;
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[derive(Debug, Clone, Serialize)]
pub struct FileProgressPayload {
    pub stage: String,
    pub percent: u32,
    pub raw_text: String,
    pub final_text: String,
    pub done: bool,
    pub cancelled: bool,
}

/// رمزگشایی فایل صوتی به نمونه‌های مونو 16kHz float32 با symphonia
pub fn decode_audio_to_16k_mono(
    path: &Path,
    cancel: &AtomicBool,
) -> Result<Vec<f32>, String> {
    let file = File::open(path)
        .map_err(|e| format!("باز کردن فایل صوتی ناموفق بود ({}): {e}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("فرمت فایل صوتی قابل تشخیص نیست: {e}"))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "هیچ ترک صوتی در این فایل یافت نشد.".to_string())?;
    let track_id = track.id;
    let in_rate = track
        .codec_params
        .sample_rate
        .unwrap_or(TARGET_SAMPLE_RATE);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("کدک صوتی پشتیبانی نمی‌شود: {e}"))?;

    let mut resampler = LinearResampler::new(in_rate, TARGET_SAMPLE_RATE);
    let mut pcm_out: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("CANCELLED".to_string());
        }
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => break,
            Err(e) => return Err(format!("خطا در خواندن فایل صوتی: {e}")),
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(format!("خطا در رمزگشایی صدا: {e}")),
        };

        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let duration = decoded.capacity() as u64;
        if sample_buf.is_none() || sample_buf.as_ref().unwrap().capacity() < decoded.frames() * channels {
            sample_buf = Some(SampleBuffer::<f32>::new(duration, spec));
        }

        if let Some(buf) = sample_buf.as_mut() {
            buf.copy_interleaved_ref(decoded);
            let samples = buf.samples();
            let mut mono = Vec::with_capacity(samples.len() / channels);
            if channels == 1 {
                for &s in samples {
                    mono.push(s.clamp(-1.0, 1.0));
                }
            } else {
                for frame in samples.chunks_exact(channels) {
                    let sum: f32 = frame.iter().copied().sum();
                    mono.push((sum / channels as f32).clamp(-1.0, 1.0));
                }
            }
            let resampled = resampler.process(&mono);
            pcm_out.extend_from_slice(&resampled);
        }
    }

    if pcm_out.is_empty() {
        return Err("داده صوتی قابل پردازش در فایل یافت نشد.".to_string());
    }
    Ok(pcm_out)
}

/// اجرای تبدیل فایل صوتی با گزارش پیشرفت مرحله‌ای
pub fn run_file_transcription(
    paths: ModelPaths,
    audio_path: &Path,
    language: String,
    threads: usize,
    second_pass: bool,
    cancel: Arc<AtomicBool>,
    on_progress: impl Fn(FileProgressPayload),
) -> Result<(), String> {
    on_progress(FileProgressPayload {
        stage: "در حال آماده‌سازی و نرمال‌سازی صدا...".into(),
        percent: 5,
        raw_text: String::new(),
        final_text: String::new(),
        done: false,
        cancelled: false,
    });

    let pcm = match decode_audio_to_16k_mono(audio_path, &cancel) {
        Ok(p) => p,
        Err(e) if e == "CANCELLED" => {
            on_progress(FileProgressPayload {
                stage: "عملیات توسط کاربر متوقف شد.".into(),
                percent: 0,
                raw_text: String::new(),
                final_text: String::new(),
                done: true,
                cancelled: true,
            });
            return Ok(());
        }
        Err(e) => return Err(e),
    };

    on_progress(FileProgressPayload {
        stage: "در حال بارگذاری مدل TinyASR...".into(),
        percent: 18,
        raw_text: String::new(),
        final_text: String::new(),
        done: false,
        cancelled: false,
    });

    let asr_bytes = std::fs::read(&paths.asr_path)
        .map_err(|e| format!("خطا در خواندن فایل مدل ASR: {e}"))?;
    let vad_bytes = std::fs::read(&paths.vad_path)
        .map_err(|e| format!("خطا در خواندن فایل Silero VAD: {e}"))?;

    let mut models = tinyasr::Models::load(tinyasr::Files {
        asr: &asr_bytes,
        vad: &vad_bytes,
    })
    .map_err(|e| format!("خطا در بارگذاری مدل‌ها: {e}"))?;

    if threads > 1 {
        models.set_threads(threads);
    }

    let available = models.langs();
    let chosen_lang = if available.iter().any(|&l| l == language) {
        language
    } else if available.iter().any(|&l| l == "fa") {
        "fa".to_string()
    } else {
        available.first().copied().unwrap_or("fa").to_string()
    };

    let mut session = tinyasr::Session::new(&models, &chosen_lang, tinyasr::Options::default())
        .map_err(|e| format!("خطا در ایجاد جلسه TinyASR: {e}"))?;

    let chunk_size = 3200usize; // 200ms
    let total_samples = pcm.len().max(1);
    let mut processed = 0usize;
    let mut raw_acc = String::new();
    let mut final_acc = String::new();
    let mut last_partial = String::new();

    for chunk in pcm.chunks(chunk_size) {
        if cancel.load(Ordering::Relaxed) {
            on_progress(FileProgressPayload {
                stage: "عملیات توسط کاربر متوقف شد.".into(),
                percent: ((processed as f64 / total_samples as f64) * 100.0) as u32,
                raw_text: raw_acc,
                final_text: final_acc,
                done: true,
                cancelled: true,
            });
            return Ok(());
        }

        let events = session.push(chunk);
        for ev in events {
            match ev {
                tinyasr::Event::Partial { open, tail } => {
                    let o = join_words(&open);
                    let t = join_words(&tail);
                    let comb = match (o.is_empty(), t.is_empty()) {
                        (false, false) => format!("{o} {t}"),
                        (false, true) => o,
                        (true, false) => t,
                        (true, true) => String::new(),
                    };
                    if !comb.is_empty() {
                        last_partial = comb;
                    }
                }
                tinyasr::Event::Commit(words) => {
                    let committed = join_words(&words);
                    if !committed.is_empty() {
                        let raw_seg = if last_partial.trim().is_empty() {
                            committed.clone()
                        } else {
                            std::mem::take(&mut last_partial)
                        };
                        if !raw_acc.is_empty() {
                            raw_acc.push(' ');
                        }
                        raw_acc.push_str(&raw_seg);

                        if !final_acc.is_empty() {
                            final_acc.push(' ');
                        }
                        final_acc.push_str(if second_pass { &committed } else { &raw_seg });
                    }
                }
                tinyasr::Event::Replace(words) => {
                    if second_pass {
                        let txt = join_words(&words);
                        if !txt.is_empty() {
                            final_acc = txt;
                        }
                    }
                }
                _ => {}
            }
        }

        processed += chunk.len();
        let pct = 20 + ((processed as f64 / total_samples as f64) * 70.0) as u32;
        let preview_raw = if last_partial.is_empty() {
            raw_acc.clone()
        } else if raw_acc.is_empty() {
            last_partial.clone()
        } else {
            format!("{raw_acc} {last_partial}")
        };
        let preview_final = if last_partial.is_empty() {
            final_acc.clone()
        } else if final_acc.is_empty() {
            last_partial.clone()
        } else {
            format!("{final_acc} {last_partial}")
        };

        on_progress(FileProgressPayload {
            stage: "در حال تشخیص گفتار فارسی (TinyASR)...".into(),
            percent: pct.min(92),
            raw_text: preview_raw,
            final_text: preview_final,
            done: false,
            cancelled: false,
        });
    }

    on_progress(FileProgressPayload {
        stage: if second_pass {
            "در حال ویرایش نگارشی و گذر دوم..."
        } else {
            "در حال نهایی‌سازی متن خروجی..."
        }
        .into(),
        percent: 95,
        raw_text: raw_acc.clone(),
        final_text: final_acc.clone(),
        done: false,
        cancelled: false,
    });

    for ev in session.finish() {
        match ev {
            tinyasr::Event::Commit(words) => {
                let committed = join_words(&words);
                if !committed.is_empty() {
                    let raw_seg = if last_partial.trim().is_empty() {
                        committed.clone()
                    } else {
                        std::mem::take(&mut last_partial)
                    };
                    if !raw_acc.is_empty() {
                        raw_acc.push(' ');
                    }
                    raw_acc.push_str(&raw_seg);
                    if !final_acc.is_empty() {
                        final_acc.push(' ');
                    }
                    final_acc.push_str(if second_pass { &committed } else { &raw_seg });
                }
            }
            tinyasr::Event::Replace(words) => {
                if second_pass {
                    let txt = join_words(&words);
                    if !txt.is_empty() {
                        final_acc = txt;
                    }
                }
            }
            _ => {}
        }
    }

    on_progress(FileProgressPayload {
        stage: "تبدیل با موفقیت انجام شد!".into(),
        percent: 100,
        raw_text: raw_acc,
        final_text: final_acc,
        done: true,
        cancelled: false,
    });

    Ok(())
}
