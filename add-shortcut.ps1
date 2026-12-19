# Adds FretSage to the Start menu. To undo, delete the shortcut this prints.
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'target\release\fretsage.exe'
if (-not (Test-Path $exe)) { throw 'Build the app first: cargo build --release -p fretsage' }
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'FretSage.lnk'
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
$shortcut.TargetPath = $exe
$shortcut.WorkingDirectory = $PSScriptRoot
$shortcut.Description = 'Learn electric guitar'
$shortcut.Save()
"Added: $link"
"Opens: $((New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath)"
