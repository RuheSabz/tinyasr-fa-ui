//! ضبط صدای میکروفون با cpal و تبدیل خودکار به مونو 16kHz float32 در بازه [-1, 1]

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use crossbeam_channel::Sender;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const TARGET_SAMPLE_RATE: u32 = tinyasr::SAMPLE_RATE;

/// دریافت فهرست میکروفون‌های موجود روی سیستم
pub fn list_microphones() -> Vec<String> {
    let host = cpal::default_host();
    let mut names = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                if !name.trim().is_empty() && !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

/// مدیریت جریان ضبط میکروفون
pub struct MicCapture {
    _stream: Stream,
    running: Arc<AtomicBool>,
}

impl MicCapture {
    pub fn start(audio_tx: Sender<Vec<f32>>, preferred_name: Option<&str>) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = if let Some(target) = preferred_name.filter(|s| !s.trim().is_empty()) {
            host.input_devices()
                .ok()
                .and_then(|mut devs| devs.find(|d| d.name().ok().as_deref() == Some(target)))
                .or_else(|| host.default_input_device())
        } else {
            host.default_input_device()
        }
        .ok_or_else(|| "هیچ میکروفون پیش‌فرضی روی سیستم یافت نشد.".to_string())?;

        let supported = device
            .default_input_config()
            .map_err(|e| format!("خطا در دریافت تنظیمات میکروفون: {e}"))?;

        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let in_rate = config.sample_rate.0;
        let channels = config.channels as usize;

        let running = Arc::new(AtomicBool::new(true));
        let running_cb = running.clone();

        let err_fn = |err| {
            eprintln!("خطای جریان میکروفون: {err}");
        };

        let mut resampler = LinearResampler::new(in_rate, TARGET_SAMPLE_RATE);

        let stream = match sample_format {
            SampleFormat::F32 => device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    if !running_cb.load(Ordering::Relaxed) {
                        return;
                    }
                    let mono = downmix_to_mono_f32(data, channels);
                    let resampled = resampler.process(&mono);
                    if !resampled.is_empty() {
                        let _ = audio_tx.try_send(resampled);
                    }
                },
                err_fn,
                None,
            ),
            SampleFormat::I16 => device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    if !running_cb.load(Ordering::Relaxed) {
                        return;
                    }
                    let mono = downmix_to_mono_i16(data, channels);
                    let resampled = resampler.process(&mono);
                    if !resampled.is_empty() {
                        let _ = audio_tx.try_send(resampled);
                    }
                },
                err_fn,
                None,
            ),
            SampleFormat::U16 => device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    if !running_cb.load(Ordering::Relaxed) {
                        return;
                    }
                    let mono = downmix_to_mono_u16(data, channels);
                    let resampled = resampler.process(&mono);
                    if !resampled.is_empty() {
                        let _ = audio_tx.try_send(resampled);
                    }
                },
                err_fn,
                None,
            ),
            other => {
                return Err(format!("فرمت نمونه صوتی پشتیبانی نمی‌شود: {other:?}"));
            }
        }
        .map_err(|e| format!("خطا در باز کردن جریان میکروفون: {e}"))?;

        stream
            .play()
            .map_err(|e| format!("خطا در شروع ضبط میکروفون: {e}"))?;

        Ok(Self {
            _stream: stream,
            running,
        })
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

impl Drop for MicCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn downmix_to_mono_f32(samples: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return samples.iter().map(|s| s.clamp(-1.0, 1.0)).collect();
    }
    let mut out = Vec::with_capacity(samples.len() / channels);
    for frame in samples.chunks_exact(channels) {
        let sum: f32 = frame.iter().copied().sum();
        out.push((sum / channels as f32).clamp(-1.0, 1.0));
    }
    out
}

fn downmix_to_mono_i16(samples: &[i16], channels: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let mut out = Vec::with_capacity(samples.len() / ch);
    for frame in samples.chunks_exact(ch) {
        let sum: f32 = frame.iter().map(|&s| s as f32 / 32768.0).sum();
        out.push((sum / ch as f32).clamp(-1.0, 1.0));
    }
    out
}

fn downmix_to_mono_u16(samples: &[u16], channels: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let mut out = Vec::with_capacity(samples.len() / ch);
    for frame in samples.chunks_exact(ch) {
        let sum: f32 = frame
            .iter()
            .map(|&s| (s as f32 - 32768.0) / 32768.0)
            .sum();
        out.push((sum / ch as f32).clamp(-1.0, 1.0));
    }
    out
}

/// تبدیل نرخ نمونه‌برداری خطی سبک و پیوسته برای میکروفون‌های 44.1kHz و 48kHz
pub struct LinearResampler {
    ratio: f64,
    pos: f64,
    last_sample: f32,
}

impl LinearResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        Self {
            ratio: in_rate as f64 / out_rate as f64,
            pos: 0.0,
            last_sample: 0.0,
        }
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if input.is_empty() {
            return Vec::new();
        }
        if (self.ratio - 1.0).abs() < 1e-6 {
            self.last_sample = *input.last().unwrap();
            return input.to_vec();
        }
        let est = ((input.len() as f64) / self.ratio) as usize + 2;
        let mut out = Vec::with_capacity(est);

        while self.pos < input.len() as f64 {
            let idx = self.pos.floor() as isize;
            let frac = (self.pos - idx as f64) as f32;
            let a = if idx <= 0 {
                self.last_sample
            } else {
                input[(idx - 1) as usize]
            };
            let b = input[idx.clamp(0, input.len() as isize - 1) as usize];
            out.push((a + (b - a) * frac).clamp(-1.0, 1.0));
            self.pos += self.ratio;
        }
        self.pos -= input.len() as f64;
        self.last_sample = *input.last().unwrap();
        out
    }
}
