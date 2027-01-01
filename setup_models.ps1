# اسکریپت دانلود و استخراج خودکار مدل‌های TinyASR (فارسی/انگلیسی + Silero VAD)
# اجرا در PowerShell:  powershell -ExecutionPolicy Bypass -File .\setup_models.ps1

$ErrorActionPreference = "Stop"

$ModelsDir = Join-Path $PSScriptRoot "models"
if (-not (Test-Path $ModelsDir)) {
    New-Item -ItemType Directory -Path $ModelsDir | Out-Null
}

$Files = @(
    @{
        Name = "en-fa.tzf.gz"
        Out  = "en-fa.tzf"
        Url  = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-fa.tzf.gz"
    },
    @{
        Name = "silero_vad.onnx.gz"
        Out  = "silero_vad.onnx"
        Url  = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/silero_vad.onnx.gz"
    }
)

function Expand-GZip {
    param(
        [string]$SourcePath,
        [string]$DestinationPath
    )
    $inStream = [System.IO.File]::OpenRead($SourcePath)
    try {
        $gzStream = New-Object System.IO.Compression.GZipStream(
            $inStream,
            [System.IO.Compression.CompressionMode]::Decompress
        )
        try {
            $outStream = [System.IO.File]::Create($DestinationPath)
            try {
                $gzStream.CopyTo($outStream)
            } finally {
                $outStream.Dispose()
            }
        } finally {
            $gzStream.Dispose()
        }
    } finally {
        $inStream.Dispose()
    }
}

foreach ($f in $Files) {
    $gzPath  = Join-Path $ModelsDir $f.Name
    $rawPath = Join-Path $ModelsDir $f.Out

    if (Test-Path $rawPath) {
        Write-Host "[OK] فایل $($f.Out) قبلاً موجود است." -ForegroundColor Green
        continue
    }

    if (-not (Test-Path $gzPath)) {
        Write-Host "در حال دانلود $($f.Name)..." -ForegroundColor Cyan
        Invoke-WebRequest -Uri $f.Url -OutFile $gzPath -UseBasicParsing
    }

    Write-Host "در حال استخراج $($f.Name) -> $($f.Out)..." -ForegroundColor Yellow
    Expand-GZip -SourcePath $gzPath -DestinationPath $rawPath
    Write-Host "[OK] آماده شد: $rawPath" -ForegroundColor Green
}

Write-Host "`nتمام مدل‌ها با موفقیت در پوشه models\ آماده شدند." -ForegroundColor Green
