# دستیار تایپ صوتی فارسی (Windows / Tauri v2 + Rust + Telegram TinyASR)

برنامه دسکتاپ بومی ویندوز نوشته‌شده با **Rust + Tauri v2** (مبتنی بر WebView2 و رابط HTML/CSS بومی) برای تبدیل گفتار فارسی و انگلیسی (Code-Switching) به متن با استفاده از موتور متن‌باز **TinyASR** تلگرام (`dkaraush/tinyasr`).

به دلیل استفاده از **Tauri v2** همراه با `ui/index.html` ساده:
- نمایش حروف متصل فارسی، نیم‌فاصله و جهت‌دهی دوجهته (RTL/BiDi) کاملاً استاندارد و بی‌نقص است.
- هیچ نیازی به نصب Node.js یا npm روی سیستم یا روی GitHub Actions وجود ندارد.

## امکانات کلیدی

- **کاملاً آفلاین و سبک**: مدل فشرده **`en-fa.tzf.gz`** (30.1 مگابایت، معماری Zipformer INT4) و **`silero_vad.onnx.gz`** (1.94 مگابایت).
- **دو حالت تایپ**:
  - **کادر متن درون‌برنامه‌ای**: همراه با دو تب **متن نهایی (گذر دوم)** و **متن خام (گذر اول)**، دکمه‌های کپی، ذخیره `.txt` و پاک کردن.
  - **تایپ مستقیم جهانی (`F9`)**: نوشتن مستقیم در هر برنامه فعال ویندوز (Word، تلگرام، مرورگر و ...) با `SendInput` یونیکد یا کلیپ‌بورد ایمن (`Ctrl+V`).
- **تبدیل فایل صوتی**: پشتیبانی واقعی از **MP3, WAV, M4A, OGG, FLAC** (از طریق کتابخانه Rust به نام `symphonia`) همراه با نوار پیشرفت و گزینه توقف و گذر دوم.
- **ویژوالایزر زنده و تایم‌اوت سکوت 15 ثانیه‌ای**: نمایش سطح میکروفون بر حسب dB، تایمر ضبط و توقف خودکار پس از 15 ثانیه سکوت.
- **تم روشن و تاریک** و **مودال تنظیمات کامل** (انتخاب میکروفون، حالت مدل، کلید میانبر جهانی، گذر دوم و کپی خودکار).

## ساخت فایل اجرایی با GitHub Actions (بدون نصب هیچ ابزار محلی)

1. در **GitHub Desktop** (یا رابط وب GitHub)، محتویات پوشه استخراج‌شده **`tinyasr-fa-tauri-windows`** را جایگزین فایل‌های قبلی مخزن خود کنید (مطمئن شوید پوشه‌های **`ui/`**، **`src-tauri/`** و **`.github/workflows/build-windows.yml`** آپلود می‌شوند).
2. اگر نسخه قدیمی فایل‌های `src/` و `Cargo.toml` در ریشه مخزن مانده‌اند، بهتر است آن‌ها را حذف کنید تا مخزن تمیز باشد.
3. وارد تب **Actions** مخزن شوید.
4. روی **Build Windows Executable (TinyASR FA - Tauri v2)** کلیک کرده و در صورت نیاز **Run workflow** را بزنید.
5. پس از نمایش تیک سبز، از بخش **Artifacts** فایل **`tinyasr-fa-windows-exe`** را دانلود و استخراج کنید و `tinyasr-fa.exe` را اجرا کنید.

## کامپایل دستی روی ویندوز

پیش‌نیازها: **Rust 1.85+** (`edition = "2024"`), **Visual Studio C++ Build Tools**, **Git** و **WebView2 Runtime** (به‌طور پیش‌فرض روی ویندوز 10/11 نصب است).

```powershell
cd src-tauri
cargo build --release
.\target\release\tinyasr-fa.exe
```

## ساختار پروژه

- `.github/workflows/build-windows.yml` — ساخت خودکار فایل اجرایی روی `windows-latest` (بدون Node/npm).
- `ui/index.html` — رابط کاربری فارسی (Tauri `frontendDist`).
- `src-tauri/Cargo.toml` — وابستگی‌های Rust شامل `tauri v2`، `tinyasr`، `symphonia` و `rfd`.
- `src-tauri/tauri.conf.json` — تنظیمات پنجره، آیکون‌ها و `withGlobalTauri: true`.
- `src-tauri/capabilities/default.json` — مجوزهای پیش‌فرض Tauri v2.
- `src-tauri/icons/` — آیکون‌های برنامه برای ویندوز (`icon.ico` و PNGها).
- `src-tauri/src/` — هسته Rust (`main.rs`، `asr_worker.rs`، `file_transcriber.rs`، `audio.rs`، `models.rs`، `input_sim.rs`، `hotkey.rs`، `config.rs`).
- `setup_models.ps1` — اسکریپت PowerShell برای دانلود و استخراج دستی مدل‌ها.
