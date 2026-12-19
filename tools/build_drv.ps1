# made in Kim.T.W. 수정일 : 2026-12-19
# 드라이버 블록 만들기: 드라이버 크레이트를 .DRV 로 빌드하고, 지문(sha256)을 재고, 블록 폴더(BLOCK.INI + .DRV + 자료 파일)를 만든다.
#
# 쓰는 법 (rust 폴더에서):
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\build_drv.ps1                 # RTL8822CE_v1 (기본)
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\build_drv.ps1 -Check          # 빌드만 해서 지문이 보호 지문과 같은지 확인(폴더는 안 건드림)
#
# 나오는 곳: H:\msx\NEWmsx\무선랜에 관한 모든것\블록\<종류>\<블록>\   (git 에 넣지 않는 폴더 — .bin·.DRV 는 저장소에 넣지 않는다)
# USB 에는 이 폴더를 통째로 DRV\<종류>\<블록>\ 에 복사한다 (블록 더하기 = 폴더 복사, 빼기 = 폴더 지우기).
#
# 같은 바이트 만들기(보호 지문이 안 바뀌게): rust-toolchain.toml 의 도구판(1.100.0, x86_64-unknown-uefi) + 이 스크립트의 RUSTFLAGS(/Brepro: 링커 시각 대신 내용 해시)
# + 전용 대상 폴더 target_drv + 워크스페이스 release 설정(lto·codegen-units=1·panic=abort). 소스 경로는 워크스페이스 기준 상대라 폴더 위치와 상관없다.
# 이미 있는 .DRV 는 덮어쓰지 않는다 (바이트가 다르면 멈춘다 — 고칠 일은 _v2 로).
param(
    [string]$Block = 'RTL8822CE',
    [int]$Version = 1,
    [switch]$Check
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot           # ...\rust

# 블록 표: 이름 → 크레이트·종류·장치·자료 파일·보호 여부·소스 설명
$blocks = @{
    'RTL8822CE' = @{
        Crate = 'drv-rtl8822ce-v1'; Bin = 'RTL8822CE_v1'; Class = 'WIFI'; Ids = '10EC:C822'
        Data = @('rtw8822c_fw.bin', 'rtw8822c_phy.bin'); Protected = 1
        Source = 'frozen rtw driver from commit c7f71f17 (laptop #1 Lenovo V14-ARE, working since 2026-12-08)'
    }
}
# 칩마다 따로 둔 블록 정의: drivers\<크레이트 폴더>\block.psd1 (위 표와 같은 칸 + Name). 일꾼 여럿이 이 파일을 같이 고치지 않게 나눔 (2026-12-18)
Get-ChildItem -Path (Join-Path $root 'drivers') -Filter 'block.psd1' -Recurse -Depth 1 -ErrorAction SilentlyContinue | ForEach-Object {
    # BOM 없는 UTF-8 한글 주석도 읽도록 직접 UTF-8 로 읽어 해시표로 계산 (Import-PowerShellDataFile 은 PowerShell 5.1 에서 ANSI 로 읽어 깨짐)
    $d = & ([scriptblock]::Create([System.IO.File]::ReadAllText($_.FullName, (New-Object System.Text.UTF8Encoding($false)))))
    if ($blocks.ContainsKey($d.Name)) { throw "block $($d.Name) defined twice" }
    $blocks[$d.Name] = $d
}
$b = $blocks[$Block]
if (-not $b) { throw "unknown block $Block" }
if ($b.Bin -ne "${Block}_v$Version") { throw "block table has $($b.Bin), asked ${Block}_v$Version" }

$fwDir = 'H:\msx\NEWmsx\무선랜에 관한 모든것\펌웨어'
$outRoot = 'H:\msx\NEWmsx\무선랜에 관한 모든것\블록'
$out = Join-Path (Join-Path $outRoot $b.Class) $Block

Push-Location $root
try {
    $env:RUSTFLAGS = '-C link-arg=/Brepro'
    & cargo build --locked --release -p $b.Crate --features diag --target x86_64-unknown-uefi --target-dir target_drv --bin $b.Bin
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
} finally {
    Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
    Pop-Location
}
$built = Join-Path $root "target_drv\x86_64-unknown-uefi\release\$($b.Bin).efi"
$sha = (Get-FileHash -Algorithm SHA256 $built).Hash.ToLower()
$tc = (& rustc -V)
Write-Output "built $($b.Bin).DRV  $((Get-Item $built).Length) bytes  sha256 $sha  ($tc)"
if ($Check) { return }

New-Item -ItemType Directory -Force $out | Out-Null
$drv = Join-Path $out "$($b.Bin).DRV"
if (Test-Path $drv) {
    $old = (Get-FileHash -Algorithm SHA256 $drv).Hash.ToLower()
    if ($old -ne $sha) { throw "$drv already exists with different bytes ($old) - never overwrite; make a new _v version" }
} else {
    Copy-Item $built $drv
}
foreach ($d in $b.Data) {
    $src = Join-Path $fwDir $d
    $dst = Join-Path $out $d
    if (-not (Test-Path $dst)) {
        if (-not (Test-Path $src)) { $src = Join-Path $fwDir (Split-Path -Leaf $d) } # 펌웨어 폴더 맨 위에 있는 경우도 받음
        New-Item -ItemType Directory -Force (Split-Path -Parent $dst) | Out-Null     # 하위 폴더 자료 (예: ATH10K\firmware-6.bin)
        Copy-Item $src $dst
    }
}

# BLOCK.INI: 폴더에 있는 모든 <블록>_v<N>.DRV 를 적는다 (옛 판의 보호 표시는 옛 INI 에서 그대로)
$iniPath = Join-Path $out 'BLOCK.INI'
$oldProt = @{}
if (Test-Path $iniPath) {
    $cur = ''
    foreach ($l in Get-Content $iniPath) {
        if ($l -match '^\[(.+)\]$') { $cur = $Matches[1] }
        elseif ($l -match '^Protected=(\d)') { $oldProt[$cur] = $Matches[1] }
    }
}
$lines = New-Object System.Collections.Generic.List[string]
$lines.Add('; X86MSX driver block - made by rust\tools\build_drv.ps1. Do not edit: a protected driver whose bytes differ from Sha256 is refused.')
$lines.Add('[Block]')
$lines.Add("Name=$Block")
$lines.Add("Class=$($b.Class)")
$lines.Add("Ids=$($b.Ids)")
$lines.Add("Data=$($b.Data -join ',')")
if ($b.Use) { $lines.Add("Use=$($b.Use -join ';')") }   # 칩마다 쓰는 자료 파일 (없으면 X86MSX 가 Data= 를 모두 읽음)
$lines.Add('')
$drvs = Get-ChildItem $out -Filter "${Block}_v*.DRV" | Sort-Object { [int]($_.BaseName -replace '.*_v', '') }
foreach ($f in $drvs) {
    $v = [int]($f.BaseName -replace '.*_v', '')
    $h = (Get-FileHash -Algorithm SHA256 $f.FullName).Hash.ToLower()
    $p = if ($f.Name -eq "$($b.Bin).DRV") { $b.Protected } elseif ($oldProt.ContainsKey($f.Name)) { $oldProt[$f.Name] } else { 0 }
    $lines.Add("[$($f.Name)]")
    $lines.Add("Version=$v")
    $lines.Add('Abi=1')
    $lines.Add("Sha256=$h")
    $lines.Add("Protected=$p")
    if ($f.Name -eq "$($b.Bin).DRV") {
        $lines.Add("Source=$($b.Source)")
        $lines.Add("Toolchain=$tc")
    }
    $lines.Add('')
}
foreach ($d in $b.Data) {
    $h = (Get-FileHash -Algorithm SHA256 (Join-Path $out $d)).Hash.ToLower()
    $lines.Add("[$d]")
    $lines.Add("Sha256=$h")
    $lines.Add('')
}
[System.IO.File]::WriteAllText($iniPath, (($lines -join "`r`n") + "`r`n"), (New-Object System.Text.UTF8Encoding($false)))
Get-ChildItem $out -File -Recurse | ForEach-Object { '{0,-24} {1,8} bytes  {2}' -f $_.Name, $_.Length, (Get-FileHash -Algorithm SHA256 $_.FullName).Hash.ToLower() }
