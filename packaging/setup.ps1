# First run on Windows, through setup.cmd: writes the settings the bot can't start without into config.toml, then
# offers to install the tools with winget; run again, it asks only for what is missing or wrong. `Split-Config`: the
# top-level keys, above the first [table]; `Get-Line`: matches a key's line; `Write-*`: coloured messages.
$ErrorActionPreference = 'Stop'
$config = Join-Path $PSScriptRoot 'config.toml'
$settings = @(
    @{ Key = 'BOT_TOKEN'; Quote = $true; Match = '^\d+:[\w-]{30,}$'; Title = 'BOT_TOKEN: your bot''s token'
        Help = 'Telegram > @BotFather > /newbot (or /mybots > API Token)'; Like = '123456789:AAE...' }
    @{ Key = 'OWNER_ID'; Match = '^[1-9]\d*$'; Title = 'OWNER_ID: your own Telegram id, a number'
        Help = 'Telegram > @userinfobot > /start'; Like = '987654321' }
    @{ Key = 'TELEGRAM_API'; Match = '^[1-9]\d*$'; Title = 'TELEGRAM_API: your api_id, a number'
        Help = 'https://my.telegram.org > API development tools'; Like = '1234567' }
    @{ Key = 'TELEGRAM_HASH'; Quote = $true; Match = '^[0-9a-fA-F]{32}$'; Title = 'TELEGRAM_HASH: your api_hash'
        Help = 'The same page, just below api_id'; Like = '32 letters and digits' }
)
$tools = [ordered]@{ 'yt-dlp' = 'yt-dlp.yt-dlp'; 'FFmpeg' = 'Gyan.FFmpeg'; 'aria2' = 'aria2.aria2'
    'rclone' = 'Rclone.Rclone'; '7-Zip' = '7zip.7zip' }

function Write-Step($text) { Write-Host "`n  $text" -ForegroundColor Cyan; Write-Host "  $('-' * 60)" -ForegroundColor DarkGray }
function Write-Good($text) { Write-Host "  [OK] $text" -ForegroundColor Green }
function Write-Bad($text) { Write-Host "  [!]  $text" -ForegroundColor Yellow }

function Split-Config($text) {
    $table = [regex]::Match($text, '(?m)^[ \t]*\[')
    if ($table.Success) { $text.Substring(0, $table.Index), $text.Substring($table.Index) } else { $text, '' }
}
function Get-Line($key) { "(?m)^[ \t]*$key[ \t]*=[ \t]*(?<value>""[^""\r\n]*""|'[^'\r\n]*'|[^#\r\n]*)[^\r\n]*" }

Write-Host "`n  RMLX setup" -ForegroundColor Magenta
Write-Host '  Paste each answer and press Enter. Ctrl-C stops; nothing is written until every answer is in.' -ForegroundColor DarkGray

$text = if (Test-Path $config) { [IO.File]::ReadAllText($config) } else { "# Every setting is in config_sample.toml.`r`n" }
$top, $rest = Split-Config $text
$missing = @($settings | Where-Object {
    $found = [regex]::Match($top, (Get-Line $_.Key))
    -not $found.Success -or $found.Groups['value'].Value.Trim().Trim('"', "'") -notmatch $_.Match
})

Write-Step "Step 1 of 2: config.toml"
if (-not $missing) { Write-Good 'It already has every setting the bot needs.' }
$number = 0
foreach ($setting in $missing) {
    $number++
    Write-Host "`n  [$number/$($missing.Count)] " -ForegroundColor DarkGray -NoNewline
    Write-Host $setting.Key -ForegroundColor White -NoNewline
    Write-Host "  $($setting.Title)"
    Write-Host "        Get it:  $($setting.Help)" -ForegroundColor DarkGray
    Write-Host "        Example: $($setting.Like)" -ForegroundColor DarkGray
    for ($try = 1; ; $try++) {
        Write-Host "        $($setting.Key) = " -ForegroundColor Cyan -NoNewline
        $answer = "$([Console]::In.ReadLine())".Trim().Trim('"', "'")
        if ($answer -match $setting.Match) { break }
        if ($try -eq 5) { Write-Bad 'Nothing was written. Run setup.cmd again when you have it.'; exit 1 }
        Write-Bad "That doesn't look like $($setting.Key). Try again."
    }
    $value = if ($setting.Quote) { """$answer""" } else { $answer }
    $line = "$($setting.Key) = $value"
    $old = [regex]::Match($top, (Get-Line $setting.Key))
    if ($old.Success) { $top = $top.Remove($old.Index, $old.Length).Insert($old.Index, $line) }
    else { $top = $top.TrimEnd() + "`r`n$line`r`n" }
}
if ($missing) {
    if ($rest) { $top = $top.TrimEnd() + "`r`n`r`n" }
    [IO.File]::WriteAllText($config, $top + $rest, (New-Object Text.UTF8Encoding $false))
    Write-Host ''
    Write-Good 'Saved config.toml. Keep it private: it holds your bot token.'
}

Write-Step "Step 2 of 2: download tools"
if (-not (Get-Command winget -ErrorAction Ignore)) {
    Write-Bad 'winget is not on this PC. Put the tools in a "tools" folder here instead (see README.md).'
} else {
    Write-Host "  $($tools.Keys -join ', ')"
    Write-Host '  Without them the bot runs, but YouTube, aria2 and rclone stay off.' -ForegroundColor DarkGray
    Write-Host "`n        Install what is missing? [Y/n] " -ForegroundColor Cyan -NoNewline
    if ("$([Console]::In.ReadLine())".Trim() -notmatch '^n') {
        foreach ($tool in $tools.GetEnumerator()) {
            winget list --id $tool.Value --exact --accept-source-agreements *> $null
            if ($LASTEXITCODE -eq 0) { Write-Good "$($tool.Key) is already installed"; continue }
            Write-Host "`n  Installing $($tool.Key)..." -ForegroundColor White
            winget install --id $tool.Value --exact --source winget
            if ($LASTEXITCODE -eq 0) { Write-Good $tool.Key } else { Write-Bad "$($tool.Key) was not installed" }
        }
    }
}

Write-Host "`n  Done. " -ForegroundColor Green -NoNewline
Write-Host 'Double-click run.cmd to start the bot, then send it /start.'
