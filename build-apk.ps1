# Builds target\apk\FretSage.apk, signed with your debug key.
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
foreach ($name in 'ANDROID_HOME', 'ANDROID_NDK_HOME', 'JAVA_HOME') {
    if (-not [Environment]::GetEnvironmentVariable($name)) {
        $value = [Environment]::GetEnvironmentVariable($name, 'User')
        if (-not $value) { throw "$name is not set" }
        Set-Item "env:$name" $value
    }
}
if (-not (Get-Command cargo -ErrorAction Ignore)) { $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path" }
$out = "$root\target\apk"
$bt = "$env:ANDROID_HOME\build-tools\36.0.0"
$jar = "$env:ANDROID_HOME\platforms\android-36\android.jar"
$java = "$env:JAVA_HOME\bin"
$abis = 'arm64-v8a', 'x86_64'

function Assert-Ok($step) { if ($LASTEXITCODE -ne 0) { throw "$step failed (exit $LASTEXITCODE)" } }

if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory -Force "$out\classes", "$out\dex" | Out-Null

# Native tools write progress to stderr, which must not stop the script.
$ErrorActionPreference = 'Continue'
Push-Location "$root\app"
cargo ndk -t arm64-v8a -t x86_64 -P 26 -o "$out\lib" build --release --lib
$code = $LASTEXITCODE
Pop-Location
if ($code -ne 0) { throw "cargo ndk failed (exit $code)" }

& "$java\javac.exe" --release 11 -classpath $jar -d "$out\classes" "$root\android\java\com\fretsage\app\MainActivity.java"
Assert-Ok 'javac'
$classes = Get-ChildItem "$out\classes" -Recurse -Filter *.class | ForEach-Object { $_.FullName }
& "$java\java.exe" -cp "$bt\lib\d8.jar" com.android.tools.r8.D8 --min-api 26 --lib $jar --output "$out\dex" $classes
Assert-Ok 'd8'
& "$bt\aapt2.exe" link -I $jar --manifest "$root\android\AndroidManifest.xml" -o "$out\unsigned.apk"
Assert-Ok 'aapt2'

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open("$out\unsigned.apk", 'Update')
try {
    [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, "$out\dex\classes.dex", 'classes.dex')
    foreach ($abi in $abis) {
        [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, "$out\lib\$abi\libfretsage_app.so", "lib/$abi/libfretsage_app.so")
    }
} finally { $zip.Dispose() }
$ErrorActionPreference = 'Continue'

& "$bt\zipalign.exe" -f -P 16 4 "$out\unsigned.apk" "$out\FretSage.apk"
Assert-Ok 'zipalign'
# Android's standard debug key and its public password. Publishing needs a real, private key.
$key = "$env:USERPROFILE\.android\debug.keystore"
if (-not (Test-Path $key)) {
    New-Item -ItemType Directory -Force (Split-Path $key) | Out-Null
    & "$java\keytool.exe" -genkeypair -keystore $key -storepass android -keypass android -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 -dname 'CN=Android Debug,O=Android,C=US'
    Assert-Ok 'keytool'
}
& "$java\java.exe" --enable-native-access=ALL-UNNAMED -jar "$bt\lib\apksigner.jar" sign --ks $key --ks-pass pass:android "$out\FretSage.apk"
Assert-Ok 'apksigner sign'
& "$java\java.exe" --enable-native-access=ALL-UNNAMED -jar "$bt\lib\apksigner.jar" verify "$out\FretSage.apk"
Assert-Ok 'apksigner verify'
"Built $out\FretSage.apk"
