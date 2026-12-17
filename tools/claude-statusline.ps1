# islet test: Claude Code status line -> %APPDATA%\islet\limits.json
# Keeps only the plan-limit numbers (no paths, no conversation content).
$ErrorActionPreference = 'SilentlyContinue'
$raw = [Console]::In.ReadToEnd()
$j = $raw | ConvertFrom-Json
$rl = $j.rate_limits

$out = [ordered]@{
    written_at = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    version    = $j.version
    has_rate_limits = [bool]$rl
}
$parts = @()
foreach ($w in 'five_hour', 'seven_day') {
    $x = $rl.$w
    if ($x) {
        $out[$w] = [ordered]@{ used_percentage = $x.used_percentage; resets_at = $x.resets_at }
        $label = if ($w -eq 'five_hour') { '5h' } else { '7d' }
        $parts += ('{0} {1}%' -f $label, [math]::Round([double]$x.used_percentage))
    }
}

$dir = Join-Path $env:APPDATA 'islet'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$tmp = Join-Path $dir 'limits.json.tmp'
$dst = Join-Path $dir 'limits.json'
[IO.File]::WriteAllText($tmp, ($out | ConvertTo-Json -Depth 4), (New-Object Text.UTF8Encoding $false))
Move-Item -Force $tmp $dst

if ($parts.Count) { $parts -join ' | ' } else { 'limits: n/a' }
