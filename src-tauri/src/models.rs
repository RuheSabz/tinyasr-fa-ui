use flate2::read::GzDecoder;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub const ASR_MODEL_URL: &str =
    "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-fa.tzf.gz";
pub const VAD_MODEL_URL: &str =
    "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/silero_vad.onnx.gz";

pub const ASR_GZ_NAME: &str = "en-fa.tzf.gz";
pub const ASR_RAW_NAME: &str = "en-fa.tzf";
pub const VAD_GZ_NAME: &str = "silero_vad.onnx.gz";
pub const VAD_RAW_NAME: &str = "silero_vad.onnx";

#[derive(Debug, Clone)]
pub struct ModelPaths {
    pub asr_path: PathBuf,
    pub vad_path: PathBuf,
}

#[derive(Debug, Clone)]
pub enum ModelEvent {
    Status(String),
    Progress { file: String, fraction: f32 },
    Ready(ModelPaths),
    Error(String),
}

/// جست‌وجوی فایل‌های مدل کنار exe و درون پوشه models/
/// در صورت وجود فایل فشرده .gz، آن را به‌صورت خودکار استخراج می‌کند.
pub fn locate_existing_models(models_dir: &Path) -> Option<ModelPaths> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));

    let search_dirs = [
        models_dir.to_path_buf(),
        exe_dir.join("models"),
        exe_dir,
        PathBuf::from("models"),
        PathBuf::from("."),
    ];

    let asr = find_model_in_dirs(&search_dirs, ASR_RAW_NAME, ASR_GZ_NAME)?;
    let vad = find_model_in_dirs(&search_dirs, VAD_RAW_NAME, VAD_GZ_NAME)?;

    Some(ModelPaths {
        asr_path: asr,
        vad_path: vad,
    })
}

fn find_model_in_dirs(dirs: &[PathBuf], raw_name: &str, gz_name: &str) -> Option<PathBuf> {
    // اولویت اول: فایل استخراج‌شده
    for dir in dirs {
        let p = dir.join(raw_name);
        if p.is_file() && p.metadata().map(|m| m.len() > 1024).unwrap_or(false) {
            return Some(p);
        }
    }
    // اولویت دوم: فایل فشرده .gz در کنار exe یا در models/
    for dir in dirs {
        let gz = dir.join(gz_name);
        if gz.is_file() && gz.metadata().map(|m| m.len() > 1024).unwrap_or(false) {
            return Some(gz);
        }
    }
    None
}

/// اطمینان از وجود و استخراج شدن هر دو مدل (با دانلود خودکار در صورت نبودن)
pub fn ensure_models(
    models_dir: &Path,
    auto_download: bool,
    on_event: impl Fn(ModelEvent),
) -> Result<ModelPaths, String> {
    fs::create_dir_all(models_dir)
        .map_err(|e| format!("ایجاد پوشه مدل‌ها ناموفق بود ({}): {e}", models_dir.display()))?;

    let target_asr = models_dir.join(ASR_RAW_NAME);
    let target_vad = models_dir.join(VAD_RAW_NAME);

    // بررسی فایل‌های موجود در پوشه‌های رایج
    let existing = locate_existing_models(models_dir);
    let mut asr_ready = existing
        .as_ref()
        .map(|p| p.asr_path.clone())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("tzf"));
    let mut vad_ready = existing
        .as_ref()
        .map(|p| p.vad_path.clone())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("onnx"));

    // اگر نسخه فشرده محلی وجود دارد، آن را استخراج کن
    if asr_ready.is_none() {
        let gz_candidate = find_gz_candidate(models_dir, ASR_GZ_NAME);
        if let Some(gz) = gz_candidate {
            on_event(ModelEvent::Status("در حال استخراج مدل فارسی/انگلیسی (en-fa.tzf.gz)...".into()));
            decompress_gz(&gz, &target_asr)?;
            asr_ready = Some(target_asr.clone());
        }
    }
    if vad_ready.is_none() {
        let gz_candidate = find_gz_candidate(models_dir, VAD_GZ_NAME);
        if let Some(gz) = gz_candidate {
            on_event(ModelEvent::Status("در حال استخراج مدل تشخیص گفتار (silero_vad.onnx.gz)...".into()));
            decompress_gz(&gz, &target_vad)?;
            vad_ready = Some(target_vad.clone());
        }
    }

    // اگر یکی از مدل‌ها موجود نیست و دانلود خودکار فعال است
    if asr_ready.is_none() {
        if !auto_download {
            return Err("فایل مدل en-fa.tzf یا en-fa.tzf.gz یافت نشد.".into());
        }
        let gz_dest = models_dir.join(ASR_GZ_NAME);
        on_event(ModelEvent::Status("در حال دانلود مدل en-fa.tzf.gz (30.1 مگابایت)...".into()));
        download_file(ASR_MODEL_URL, &gz_dest, ASR_GZ_NAME, &on_event)?;
        on_event(ModelEvent::Status("در حال استخراج مدل en-fa.tzf.gz...".into()));
        decompress_gz(&gz_dest, &target_asr)?;
        asr_ready = Some(target_asr.clone());
    }

    if vad_ready.is_none() {
        if !auto_download {
            return Err("فایل مدل silero_vad.onnx یا silero_vad.onnx.gz یافت نشد.".into());
        }
        let gz_dest = models_dir.join(VAD_GZ_NAME);
        on_event(ModelEvent::Status("در حال دانلود مدل silero_vad.onnx.gz (1.94 مگابایت)...".into()));
        download_file(VAD_MODEL_URL, &gz_dest, VAD_GZ_NAME, &on_event)?;
        on_event(ModelEvent::Status("در حال استخراج مدل silero_vad.onnx.gz...".into()));
        decompress_gz(&gz_dest, &target_vad)?;
        vad_ready = Some(target_vad.clone());
    }

    let paths = ModelPaths {
        asr_path: asr_ready.unwrap(),
        vad_path: vad_ready.unwrap(),
    };
    on_event(ModelEvent::Ready(paths.clone()));
    Ok(paths)
}

fn find_gz_candidate(models_dir: &Path, gz_name: &str) -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let dirs = [
        models_dir.to_path_buf(),
        exe_dir.join("models"),
        exe_dir,
        PathBuf::from("models"),
        PathBuf::from("."),
    ];
    for dir in dirs {
        let p = dir.join(gz_name);
        if p.is_file() && p.metadata().map(|m| m.len() > 1024).unwrap_or(false) {
            return Some(p);
        }
    }
    None
}

fn download_file(
    url: &str,
    dest: &Path,
    label: &str,
    on_event: &impl Fn(ModelEvent),
) -> Result<(), String> {
    let tmp_path = dest.with_extension("part");
    let resp = ureq::get(url)
        .call()
        .map_err(|e| format!("خطا در دانلود {label}: {e}"))?;

    let total: u64 = resp
        .header("Content-Length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    let mut reader = resp.into_reader();
    let mut out = File::create(&tmp_path)
        .map_err(|e| format!("خطا در ایجاد فایل موقت {}: {e}", tmp_path.display()))?;

    let mut buf = [0u8; 65536];
    let mut downloaded: u64 = 0;
    let mut last_pct: i32 = -1;

    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("خطا هنگام خواندن جریان دانلود {label}: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])
            .map_err(|e| format!("خطا در نوشتن فایل {label}: {e}"))?;
        downloaded += n as u64;
        if total > 0 {
            let frac = (downloaded as f64 / total as f64).clamp(0.0, 1.0) as f32;
            let pct = (frac * 100.0) as i32;
            if pct != last_pct {
                last_pct = pct;
                on_event(ModelEvent::Progress {
                    file: label.to_string(),
                    fraction: frac,
                });
            }
        }
    }
    out.flush()
        .map_err(|e| format!("خطا در نهایی‌سازی فایل {label}: {e}"))?;
    drop(out);

    fs::rename(&tmp_path, dest)
        .map_err(|e| format!("خطا در جابه‌جایی فایل دانلود شده {label}: {e}"))?;
    Ok(())
}

pub fn decompress_gz(gz_path: &Path, out_path: &Path) -> Result<(), String> {
    let gz_file = File::open(gz_path)
        .map_err(|e| format!("باز کردن فایل فشرده {} ناموفق بود: {e}", gz_path.display()))?;
    let mut decoder = GzDecoder::new(gz_file);
    let tmp = out_path.with_extension("tmp");
    let mut out = File::create(&tmp)
        .map_err(|e| format!("ایجاد فایل خروجی {} ناموفق بود: {e}", tmp.display()))?;
    io::copy(&mut decoder, &mut out)
        .map_err(|e| format!("استخراج {} ناموفق بود: {e}", gz_path.display()))?;
    out.flush()
        .map_err(|e| format!("ذخیره {} ناموفق بود: {e}", out_path.display()))?;
    drop(out);
    fs::rename(&tmp, out_path)
        .map_err(|e| format!("تغییر نام {} ناموفق بود: {e}", out_path.display()))?;
    Ok(())
}
