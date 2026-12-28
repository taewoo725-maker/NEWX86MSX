// made in Kim.T.W. 수정일 : 2026-12-22
//! 설정 파일: USB 루트의 `x86msx.ini` (9.0.23 과 같은 파일) — 시험용 표식 파일(`MACHINE.TXT`·`USBIO.TXT`·`DISKWRITE.TXT`·`MOUSE.TXT`)을 대신한다.
//!
//! 꼴은 9.0.23 `x86msx.ini` 와 같다(`fe.c ini_parse_lines`): `키=값` 한 줄에 하나, `;` 로 시작하면 주석, `[구역]` 줄은 무시,
//! 끝의 CR(메모장 CRLF)·앞의 BOM 허용, 모르는 키는 무시하되 저장할 때 그 줄과 주석은 남긴다([`keep_lines`]). 키 이름도 9.0.23 과 같게(`Machine`·`MousePort`) 두고,
//! 9.0.23 에 없는 R 의 것만 새 이름(`UsbIo` — 시험판 전용). 값이 없거나 틀리면 그 설정은 "없음"(= 예전 표식 파일·기본값을 씀).
//! S2c: 믹서(`Volume`·`Mute` = 마스터, `Mix<채널>`·`Mute<채널>` — 9.0.23 `settings_flush`·`ini_parse_lines` 와 같은 키, 옛 이름 `SFG` = `OPP`)와
//! PC 키보드 배열(`KeyLayout`, 0 한국 · 1 미국 · 2 일본 · 3 독일 · 4 프랑스 · 5 영국). 숫자 읽기는 9.0.23 처럼 숫자가 없으면 0.
//! 쓰기: 3차 A 부터 9.0.23 처럼 바뀐 설정을 자동으로 쓴다(바뀐 뒤 2 초, 소리가 나는 동안은 미룸, 끝낼 때 — `main.rs` 의 자동 저장, 쓰는 쪽은 `usbmenu.rs`).
//! 창의 "설정 저장"은 그 자리에서 바로 쓴다. 파일은 9.0.23 처럼 늘 64 KiB([`pad_file`]), 통째 저장. 읽는 우선순위와 예전 `X86MSX-R\X86MSX.INI` 옮기기는 [`choose`].
//! 9.0.23 이 이 파일을 다시 쓰면 R 이 모르는 키는 사라진다(9.0.23 은 모르는 키를 남기지 않음).
//! 9.0.23 설정 표(`fe_opts[]`)의 키는 9.0.23 `opt_tab_parse` 와 같은 값이 되게 읽는다(숫자가 없으면 0, `OPT_RANGE` 밖은 정한 값) —
//! `tools/ini_ref` 가 C 를 컴파일해 만든 기대값과 비교한다(`opt_table_matches_9023`).

use msx_core::msx::Ch;
use msx_core::msx::linemix::{CFG_ROWS, KINDS, LineCfg};

/// 이름 칸 최대(바이트) — SoundFont 파일 이름·공유기 이름·암호 칸
pub const NAME_MAX: usize = 64;
/// `KeyViewDef` 칸 (9.0.23 `km_defset` 크기)
const KV_MAX: usize = 512;
/// 기종 폴더 이름 최대(바이트) — 9.0.23 `machine_name[128]`·`want_machine[128]` (`copy_str` 가 끝 0 을 두므로 127 바이트까지)
pub const MACHINE_MAX: usize = 127;
/// 가상 하드 폴더 이름 최대(바이트) — 9.0.23 `vhd_dir[VHD_N][VHD_NAME]`, `VHD_NAME` = 96 (끝 0 을 빼면 95 바이트까지)
pub const VHD_DIR_MAX: usize = 95;
/// 설정 파일 (USB 루트, 9.0.23 `fe.c ini_path` = `0:\x86msx.ini`) — 넘겨받은 뒤 서비스 경로 꼴. FAT 이름은 대소문자를 가리지 않음
pub const PATH: &str = "x86msx.ini";
/// 펌웨어로 읽을 때 경로
pub const FW_PATH: &str = "\\x86msx.ini";
/// 예전 R 판의 설정 파일 — 루트로 한 번 옮겨 오고 [`OLD_R_MARK`] 를 붙임 (지우지 않음)
pub const OLD_R_PATH: &str = "X86MSX-R/X86MSX.INI";
/// 펌웨어로 읽을 때 경로
pub const OLD_R_FW_PATH: &str = "\\X86MSX-R\\X86MSX.INI";
/// 9.0.23 이 `x86msx.ini` 가 없을 때 대신 읽는 옛 이름 (`fe_restore`: `0:\msxemulator.ini`, 2.1~2.2.0 USB 호환) — 읽기만 함
pub const C_OLD_FW_PATH: &str = "\\msxemulator.ini";
/// 파일 크기 (9.0.23 `INI_SIZE`): 늘 이 크기로 쓰고(뒤는 공백, 끝 바이트는 줄바꿈 — [`pad_file`]) 이보다 큰 파일은 읽지도 덮어쓰지도 않음
pub const FILE_SIZE: usize = 65536;
pub const READ_MAX: usize = FILE_SIZE;
pub const WRITE_MAX: usize = FILE_SIZE;
/// 예전 R 설정 파일을 루트로 옮겼다는 표식(그 파일의 첫 줄). 예전 R 판이 그 파일을 다시 쓰면 표식이 없어져 한 번 더 합쳐짐
/// 루트 설정 파일에 남기는 "예전 R 파일을 이미 합쳤음" 줄의 키 (R 이 모르는 줄로 보관되어 저장 때마다 따라감)
pub const ROOT_MERGED_KEY: &str = "OldRMerged";
pub const OLD_R_MARK: &[u8] = b"; X86MSX: merged into \\x86msx.ini\r\n";
/// R 이 쓴 파일의 머리글
const R_HEADER: &str = "; X86MSX R settings";
/// 9.0.23 이 쓴 파일의 머리글
const C_HEADER: &str = "; X86MSX settings and last state";
/// 없앤 R 전용 키 — 옛 파일에 남아 있으면 저장할 때 뺀다 (9.0.23 에 없는 키)
fn removed_key(k: &str, diag: bool) -> bool {
    matches!(k, "UsbMenu" | "DiskWrite" | "V9968") || (matches!(k, "UsbIo" | "HdBlock") && !diag)
}
/// [`choose`] 의 작업 칸 크기
pub const MERGE_MAX: usize = 2 * FILE_SIZE;

fn lines(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    let t = text.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(text);
    t.split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
}

fn key_value(raw: &[u8]) -> Option<(&str, &str)> {
    let l = core::str::from_utf8(raw).ok()?;
    if l.starts_with(';') {
        return None;
    }
    let (k, v) = l.split_once('=')?;
    Some((k.trim(), v))
}

/// 파일이 R 이 쓴 것인가 (첫 줄들의 머리글 — 표식 줄은 건너뜀)
pub fn written_by_r(text: &[u8]) -> bool {
    lines(text)
        .take(2)
        .any(|l| l.starts_with(R_HEADER.as_bytes()))
}

fn put(out: &mut [u8], n: &mut usize, part: &[u8]) -> Option<()> {
    let e = n.checked_add(part.len())?;
    out.get_mut(*n..e)?.copy_from_slice(part);
    *n = e;
    Some(())
}

/// R 이 모르는 줄(9.0.23 전용 키·주석·모르는 구역 이름)을 `out` 에 모은다 — 저장할 때 R 의 줄 뒤에 붙여 사라지지 않게. 자리가 모자라면 `None`
pub fn keep_lines(text: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut n = 0;
    let mut probe = Settings::new();
    for raw in lines(text) {
        let t = raw.trim_ascii();
        if t.is_empty()
            || t == b"[State]"
            || raw.starts_with(R_HEADER.as_bytes())
            || raw.starts_with(C_HEADER.as_bytes())
            || OLD_R_MARK.starts_with(raw)
        {
            continue;
        }
        if let Some((k, v)) = key_value(raw)
            && (removed_key(k, false)
                || crate::envrec::is_record_key(k)
                || crate::browse::is_pos_key(k)
                || probe.apply_line(k, v, &mut false))
        {
            continue;
        }
        put(out, &mut n, raw)?;
        put(out, &mut n, b"\r\n")?;
    }
    Some(n)
}

/// 합칠 때 같은 것으로 보는 이름: 최근 파일은 종류별, 기종별 기록은 (묶음, 기종), 그 밖은 키 그대로
fn merge_id<'a>(k: &'a str, v: &'a str) -> (&'a str, &'a str) {
    if crate::envrec::is_record_key(k) {
        (
            k.trim_end_matches(|c: char| c.is_ascii_digit()),
            v.split('|').next().unwrap_or(""),
        )
    } else if k.starts_with("Recent") {
        (k.trim_end_matches(|c: char| c.is_ascii_digit()), "")
    } else {
        (k, "")
    }
}

/// 루트 파일에 예전 R 파일을 한 번 합친다: R 파일의 줄 전부 + 루트 파일에서 R 파일에 없는 줄.
/// 루트가 9.0.23 이 쓴 것이면 그쪽의 `VideoOut`·`AudioOut` 은 버림(9.0.23 도 켤 때 쓰지 않음)
fn merge_old_r(root: &[u8], old: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut n = 0;
    for raw in lines(old).filter(|l| !l.trim_ascii().is_empty()) {
        put(out, &mut n, raw)?;
        put(out, &mut n, b"\r\n")?;
    }
    let foreign = !written_by_r(root);
    for raw in lines(root).filter(|l| !l.trim_ascii().is_empty()) {
        if let Some((k, v)) = key_value(raw) {
            if foreign && (k == "VideoOut" || k == "AudioOut") {
                continue;
            }
            let id = merge_id(k, v);
            if lines(old)
                .filter_map(key_value)
                .any(|(a, b)| merge_id(a, b) == id)
            {
                continue;
            }
        } else if lines(old).any(|l| l == raw) {
            continue;
        }
        put(out, &mut n, raw)?;
        put(out, &mut n, b"\r\n")?;
    }
    Some(n)
}

/// 어느 글을 설정으로 쓸지
#[derive(Debug, PartialEq, Eq)]
pub struct Choice {
    /// `work` 앞의 글 길이
    pub len: usize,
    /// 9.0.23 이 쓴 파일 — 저장된 화면·소리 출력 장치는 쓰지 않음
    pub foreign: bool,
    /// 루트에 저장한 뒤 예전 R 파일에 [`OLD_R_MARK`] 를 붙여야 함
    pub mark_old: bool,
    /// 루트가 아닌 곳에서 왔거나 합쳤음 — 곧 루트에 저장
    pub save_soon: bool,
}

/// 우선순위: 루트 `x86msx.ini`(예전 R 파일이 아직 안 옮겨졌으면 한 번 합침) → 예전 R 파일 → `msxemulator.ini` → 없음.
/// 빈 파일은 없는 것. `work` 는 [`MERGE_MAX`]. 합친 글이 칸보다 크면 `None`
pub fn choose(
    root: Option<&[u8]>,
    old_r: Option<&[u8]>,
    c_old: Option<&[u8]>,
    work: &mut [u8],
) -> Option<Choice> {
    let some = |t: Option<&'_ [u8]>| t.is_some_and(|t| !t.is_empty());
    let (root, old_r, c_old) = (
        root.filter(|_| some(root)),
        old_r.filter(|_| some(old_r)),
        c_old.filter(|_| some(c_old)),
    );
    let unmerged = old_r.is_some_and(|t| !t.starts_with(OLD_R_MARK.trim_ascii_end()));
    // 루트 파일에 "이미 합쳤음" 줄이 있으면 다시 합치지 않는다 (2026-12-28: 예전 파일에 표식을 못 쓰면 부팅마다 예전 줄이 새 줄을 덮었음)
    let root_merged = root.is_some_and(|r| lines(r).filter_map(key_value).any(|(k, _)| k == ROOT_MERGED_KEY));
    let mut n = 0;
    let (foreign, mark_old, save_soon) = match (root, old_r, c_old) {
        (Some(r), Some(o), _) if unmerged && !root_merged => {
            n = merge_old_r(r, o, work)?;
            put(work, &mut n, ROOT_MERGED_KEY.as_bytes())?;
            put(work, &mut n, b"=1\r\n")?;
            (false, true, true)
        }
        (Some(r), ..) => {
            put(work, &mut n, r)?;
            (!written_by_r(r), false, false)
        }
        (None, Some(o), _) => {
            put(work, &mut n, o)?;
            (false, unmerged, true)
        }
        (None, None, Some(c)) => {
            put(work, &mut n, c)?;
            (true, false, true)
        }
        (None, None, None) => (false, false, false),
    };
    Some(Choice {
        len: n,
        foreign,
        mark_old,
        save_soon,
    })
}

/// `buf[..n]` 의 글을 9.0.23 처럼 [`FILE_SIZE`] 로 채운다 (나머지 공백, 끝 바이트 줄바꿈). 안 들어가면 `false`
pub fn pad_file(buf: &mut [u8], n: usize) -> bool {
    if n >= FILE_SIZE || buf.len() < FILE_SIZE {
        return false;
    }
    buf[n..FILE_SIZE - 1].fill(b' ');
    buf[FILE_SIZE - 1] = b'\n';
    true
}

/// `NetSv3P` → (3, 암호 줄)
fn saved_key(k: &str) -> Option<(usize, bool)> {
    match k.strip_prefix("NetSv")?.as_bytes() {
        &[d @ b'0'..=b'7', f @ (b'S' | b'P')] => Some((usize::from(d - b'0'), f == b'P')),
        _ => None,
    }
}

/// 읽은 설정. `None` = 파일에 없음.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    machine: [u8; MACHINE_MAX],
    machine_len: usize,
    /// MSX 마우스 포트(`Dev::mouse_port` 값: -1 끔 · 0 포트 1 · 1 포트 2). 파일에는 9.0.23 처럼 0 끔 · 1 · 2.
    pub mouse_port: Option<i8>,
    /// 입력 장치 설정(조이스틱 포트·키, 마우스 감도·뒤집기·장치별 사용 …) — `inputcfg.rs`
    pub input: crate::inputcfg::InputCfg,
    /// 화면 효과·모니터·화면 조절·화면비·`IconsAlways` (9.0.23 `Monitor`·`Scanlines`·`MonitorEmu2`·`Fx*`·`Aspect`·`Bright`… ) — `fx.rs`
    pub video: crate::fx::VideoCfg,
    /// USB 직접 다루기를 끔 (`UsbIo=0`) — 시험판 전용 키. 제품판은 늘 직접 다루고, 옛 파일의 이 줄은 저장 때 지운다
    pub usbio: Option<bool>,
    /// 부팅 기록을 USB 파일(`LOG\BOOT_X<판>.TXT`)로 남김 (9.0.23 `LogBoot` — 여기서는 없으면 켜짐). 시험판 전용 키 — 제품판은 읽지도 쓰지도 않는다
    pub log_boot: Option<bool>,
    /// 화면 출력 장치 번호 (9.0.23 `VideoOut` — 그래픽 출력 목록의 번호, 0 = 첫째·기본)
    pub video_out: Option<u8>,
    /// PC 키보드 배열 (`keymap::KL_*`)
    pub key_layout: Option<u8>,
    /// 사용자 키 배치 (9.0.23 `KeyRemap`: PC 키 2 자리 16진 + 값 2 자리 — FF 안 보냄, 그 밖 1 + 행 × 8 + 비트, S2e-2)
    pub key_remap: Option<[u8; 256]>,
    /// 단축키 표 (9.0.23 `Shortcuts2`: 칸마다 가상 키·수식 키 16진 4글자, `shortcuts::DEF` 순서)
    pub shortcuts: Option<crate::shortcuts::Shortcuts>,
    /// 단축키 표의 판 (9.0.23 `ShortcutsVer` = `sc_ver`, 없으면 0) — 켤 때 한 번씩 하는 옮기기([`crate::shortcuts::Shortcuts::apply_versions`])를 어디까지 했나
    pub sc_ver: Option<i32>,
    /// 화면 언어 (9.0.23 `Language` — `lang` 번호, 파일에는 ko·en·ja… 글자, S2e-3)
    pub language: Option<u8>,
    /// 화면 글꼴 파일 (9.0.23 `Font=` — `fonts\` 안 `.x8f`, `-` = 내장 Galmuri; U-20, D 묶음)
    pub font: crate::font::FontPref,
    /// 진단 글을 `LOG\DIAG.TXT` 에 씀 (9.0.23 `LogDiag`, S2e-1 — 쓰기 옵트인). 시험판 전용 키 — 제품판은 읽지도 쓰지도 않는다
    pub log_diag: Option<bool>,
    /// 소리 출력 장치 (9.0.23 `AudioOut`: 0 자동 · 1 스피커·라인 · 2 HDMI · 3 이어폰(=아날로그). 틀린 값은 0)
    pub audio_out: Option<u8>,
    /// Gfx9000 (V9990) 카트리지를 슬롯 B 에 (`Cart2Special=158`, V3 — 다른 값은 끔이고 그 값은 [`Settings::cart_special`] 의 둘째 칸에)
    pub gfx9000: Option<bool>,
    /// 카트리지 슬롯 확장 (`SlotExpand=`, 0~3: 비트 0 = 첫째 슬롯, 비트 1 = 둘째 슬롯을 기종 기본값과 반대로 — 켜면 서브슬롯 넷 = 카트리지 칸 최대 8). 부팅 때 `msx::expand_prof` 로 적용.
    /// 9.0.23 처럼 이 키는 읽기만 하고 쓰지 않는다: 부팅 때 기종별 기록(`Env<n>` 의 expand, [`Settings::apply_env`])이 덮어쓴다 (대조 점검 2·3번).
    /// 부팅 뒤에는 "지금 적용된 슬롯 확장"이 들어 있어 상태 저장 머리 등이 읽는다
    pub slot_expand: Option<u8>,
    /// 슬롯 확장기 기억 (`ExpKeep=`·`ExpCell<n>_<m>=`, [`crate::expkeep`])
    pub exp: crate::expkeep::ExpKeep,
    /// `Cart<n>Special=` (n = 1~8) 값 그대로 (특수 카트리지 표 `msx_core::spcat` 로 꽂는 일반 종류 — RAM·MegaRAM·FM-PAC·PAC·SCC·SCC-I·Ese·MFR·플래시·MSX-DOS2·IDE·FS-CA1 …. 위의 장치별 필드가 따로 다루는 번호도 같이 들어 있음).
    /// 9.0.23 처럼 읽기만 하고 쓰지 않는다: 부팅 때 0 으로 비우고 기종별 기록(`Env<n>` 의 special)에서만 다시 꽂는다 ([`Settings::apply_env`])
    pub cart_special: [Option<u8>; crate::envrec::SLOTS],
    /// VDP 종류 (`VdpKind=`, 0 자동 · 1 V9968 · 2 기종 VDP — 옵션>화면, x86msx.ini 전체 공통, 없으면 0). 자동 = 기종 VDP 가 TMS 계열이면 원래대로, 아니면 V9968.
    /// 옛 V9968 카트리지(종류 71, `Cart<n>Special=171`)는 없어졌고 그 값은 읽어도 무시한다
    pub vdp_kind: Option<u8>,
    /// V9968 고속 스위치 (`V9968Fast=`, 기본 켬 — 끄면 프로그램이 R#20 HS 를 켤 때만 고속, 실제 칩 기본 동작)
    pub v9968_fast: Option<bool>,
    /// 동영상 화질 보정 — 없으면 켬
    pub vid_sharp: Option<bool>,
    /// FM Towns 음원 (YM2612 + RF5C68, MSX 포트 18h~1Dh) — 9.0.23 설정 키 `SwFMTowns` (0 따름·1 끔·2 켬, 켬일 때만 장치가 붙음). 슬롯 안 씀
    pub fm_towns: Option<u8>,
    /// 소리 탭의 장치 스위치 (9.0.23 `snd_sw_ovr`: 0 따름·1 끔·2 켬) — 키 [`SW_KEYS`], 차례 = `msx::SndDev::ALL`
    pub snd_sw: [Option<u8>; 6],
    /// 기종별 스위치 기록 (`SndEnv1`~`8` = 숫자 7 개(장치 6 + FM Towns)`|`기종 이름, 앞이 최근) — 9.0.23 은 `States\Resume\<기종>.opt`
    pub snd_env: [SndEnv; SND_ENV_N],
    /// 카트리지 보조 PSG 끔 (9.0.23 믹서 키 `MutePSG2`, 소리 탭 "AY PSG2")
    pub mute_psg2: Option<bool>,
    /// 노트북 스피커 보정 0 끔 · 1 약 · 2 강 (믹서 창, 키 `SpeakerFix`)
    pub spk_fix: Option<u8>,
    /// FM 음원 엔진 고르기 (`OpllEngine`: [`crate::sndsw::OPLL_ENGINES`], `AudioEngine`: [`crate::sndsw::AUDIO_ENGINES`] 번호)
    pub opll_engine: Option<u8>,
    pub audio_engine: Option<u8>,
    /// Makoto (SuperSoniqs YM2608) 소리 카트리지 (`Cart1Special=176` — 종류 76, 포트 14h~17h — 슬롯은 쓰지 않음)
    pub makoto: Option<bool>,
    /// Dual MSX PSG (`Cart1Special=175` — 종류 75, 두 번째 PSG 10h~12h — Makoto 와 같은 키라 둘 중 하나만)
    pub dual_psg: Option<bool>,
    /// Sony HBI-55 (`Cart1Special=162` — 종류 62, 슬롯 A 에 꽂음, 포트 B0h~B3h + SRAM 4 KiB — 같은 키라 하나만)
    pub hbi55: Option<bool>,
    /// Philips NMS1210 RS-232C (`Cart1Special=165` — 종류 65, 설정 값 65 는 Disk (Philips), 슬롯 A 에 꽂음, 포트 80h~87h — 같은 키라 하나만)
    pub rs232: Option<bool>,
    /// Philips NMS-1205 Music Module (`Cart1Special=125` — 종류 25 MSX-AUDIO (Philips): Y8950 + 롬 + MIDI IN/OUT(MC6850), 슬롯 A — 같은 키라 하나만)
    pub music_module: Option<bool>,
    /// SCSI 카트리지 (`Cart1Special=145` Gouda · 150~153 MEGA-SCSI 128/256/512/1024 KiB · 154~157 WAVE-SCSI, 슬롯 A — 값은 종류 번호(45·50~57)로 둠, 같은 키라 하나만)
    /// `Some(0)` = 파일에 Cart1Special 이 있지만 SCSI 는 아님(끔)
    pub scsi: Option<u8>,
    /// 네트워크 카트리지 종류 (슬롯 A, 포트 28h~2Bh — 같은 키라 하나만): `Some(59)` = 유선 X86Ethernet(`Cart1Special=159`, 9.0.23 `NET_CODE_ETH`),
    /// `Some(68)` = 무선 x86wifi(`Cart1Special=168`, `NET_CODE_WIFI`), `Some(0)` = Cart1Special 이 있지만 네트워크는 아님. 켜는 길은 [`Settings::net_plan`]
    pub net: Option<u8>,
    /// 유선·무선 스위치 (9.0.23 `NetWiredOn`·`NetWifiOn` — 그 쪽 카트리지가 꽂혀 있고 켜져 있을 때만 네트워크가 돈다) · 무선을 마지막으로 켰나(`NetWifiMem`, 기본 1)
    pub net_wired_on: Option<bool>,
    pub net_wifi_on: Option<bool>,
    pub net_wifi_mem: Option<bool>,
    /// 하드 디스크 삽입 뒤 MSX 다시 시작 (9.0.23 `HdResetInsert`, 기본 켜짐 = 없으면 켬)
    pub hd_reset_insert: Option<bool>,
    /// 하드 디스크를 꺼낸 뒤 MSX 다시 시작 (9.0.23 `HdResetEject`, 기본 꺼짐 = 없으면 끔)
    pub hd_reset_eject: Option<bool>,
    /// 가상 하드 연결·연결 끊기 뒤 MSX 다시 시작 (9.0.23 `VhdResetInsert`, 기본 켜짐 = 없으면 켬)
    pub vhd_reset_insert: Option<bool>,
    /// X86 Multimedia 카트리지 (`Cart1Special=170` — 종류 70, 슬롯 A, 소리 2Ch~2Fh — 같은 키라 하나만. 영상·USB 직접 접근은 아직 없음, M3)
    pub mmedia: Option<bool>,
    /// X86MSX 가상 하드 카트리지 (`Cart1Special=149` Nextor 2.x · `173` Nextor 3.x — 종류 49·73, 슬롯 A, 포트 3Ah~3Fh — 같은 키라 하나만): `Some(2)`·`Some(3)`, `Some(0)` = Cart1Special 이 있지만 VHD 는 아님
    pub vhd: Option<u8>,
    /// 가상 하드 C~H 의 폴더 (9.0.23 `VhdDir1`~`6`: `Storage Device\VMFolder` 아래 이름, 다른 USB 는 `1:\HARD\A` 전체 경로 — 빈 글 = 연결 안 함)
    vhd_dir: [[u8; VHD_DIR_MAX]; 6],
    vhd_dir_len: [u8; 6],
    /// 가상 하드 용량(MB)·형식(0 자동 1 DOS1 2 FAT12 3 FAT16) — `VhdSize1`~`6` = `MB,형식` (기본 32,0)
    pub vhd_size: [(u16, u8); 6],
    /// Nextor 커널 손질 3종 선택 (`NextorPatch` 0~7: 비트 0 _RDABS, 1 INIT 양보, 2 부팅 글, 기본 0)
    pub nextor_patch: Option<u8>,
    /// VFAT 긴 이름 조각을 만듦 (`VfatLfn`, 기본 켬)
    pub vfat_lfn: Option<bool>,
    /// 수동 주소 (9.0.23 `NetManual`=1 + `NetIP`·`NetMask`·`NetGW`·`NetDNS`) — 아니면 DHCP
    pub net_manual: Option<bool>,
    pub net_ip: Option<[u8; 4]>,
    pub net_mask: Option<[u8; 4]>,
    pub net_gw: Option<[u8; 4]>,
    pub net_dns: Option<[u8; 4]>,
    /// 무선의 수동 주소 (`NetWifiManual`·`NetWifiIP`·`NetWifiMask`·`NetWifiGW`·`NetWifiDNS`) — 위의 것은 유선.
    /// 파일에 없으면 예전에 같이 쓰던 위의 값을 한 번 옮겨 받는다
    pub net_w_manual: Option<bool>,
    pub net_w_ip: Option<[u8; 4]>,
    pub net_w_mask: Option<[u8; 4]>,
    pub net_w_gw: Option<[u8; 4]>,
    pub net_w_dns: Option<[u8; 4]>,
    /// 지난번에 DHCP 로 받은 것 (`NetLease`·`NetWifiLease`) — 다음에 연결될 때 그 주소부터 요청
    pub net_lease: Option<Lease>,
    pub net_w_lease: Option<Lease>,
    /// 부팅 중 롬이 주소를 기다려 주는 최대 초 (9.0.23 `NetBootWait`, 0~60, 0 = 안 기다림)
    pub net_boot_wait: Option<u8>,
    /// 연결 방식(우선): 무선 (9.0.23 `NetWifi` = `net_wifi` — 이것만으로는 카트리지를 꽂거나 무선을 켜지 않음) · 접속할 공유기 이름(`NetSSID`)·암호(`NetPass`, WPA2 8~63 자) — 줄 끝까지(공백 포함)
    pub net_wifi: Option<bool>,
    net_ssid: [u8; NAME_MAX],
    net_ssid_len: usize,
    net_pass: [u8; NAME_MAX],
    net_pass_len: usize,
    /// 저장한 무선 네트워크 (9.0.23 `NetSv0S`·`NetSv0P` …) — 읽을 때는 [`Settings::saved_nets`]
    pub net_saved: crate::netsaved::SavedNets,
    /// 무선 카드가 둘 이상인 PC: 이름 없는 키(`NetSSID`·`NetPass`·`NetBootWait`·`NetWifi*`)의 주인 카드 (`NetCard=`, 없으면 그 PC 의 기본 카드 — [`crate::wificard`])
    pub net_card: Option<crate::wificard::CardId>,
    /// 다른 카드들의 설정 (`NetCd<n>`·`NetCd<n>S`·`NetCd<n>P`·`NetCd<n>L`)
    pub net_card_sets: [Option<crate::wificard::CardSet>; crate::wificard::MAX_SETS],
    /// PC 마다 고른 카드 (`NetCardPc<n>=<PC 지문>,<카드>` — 맨 뒤가 가장 새것)
    pub net_card_pc: [Option<([u8; 8], crate::wificard::CardId)>; crate::wificard::MAX_PCS],
    /// 주소를 받으면 인터넷 시간(NTP)으로 시계 맞추기 (9.0.23 `NtpOn`, 기본 켬) · 시간대(분, `NtpTz` −720~840, 기본 540 = 한국) · 시간 서버 번호(`NtpServer` 0~6)
    pub ntp_on: Option<bool>,
    pub ntp_tz: Option<i16>,
    pub ntp_server: Option<u8>,
    /// 프린터 출력 (9.0.23 `PrnMode`: 0 안 함, 1 텍스트 `.TXT`, 2 원본 `.PRN` — 끝낼 때 USB 에 저장)
    pub prn_mode: Option<u8>,
    /// 인쇄가 끝난 뒤 미리보기 팝업 (9.0.23 `PrnPreview`: 0 끔 · 1 쪽이 차거나 끝낼 때 · 2 5초 쉬면 — 기본 1, 밖이면 1)
    pub prn_preview: Option<u8>,
    /// 인쇄 용지 창의 설정 비트 (`PrnView`)
    pub prn_view: Option<u8>,
    /// 소프트웨어 MIDI 음원 방식 (9.0.23 `MidiSynth`, `gmsynth` 의 GM_* 값: 0 끔 · 1 FM · 2 SoundFont · 3 MT-32/CM-32L 롬 · 4 SC-55 롬 — 틀린 값은 1)
    pub midi_synth: Option<u8>,
    /// MIDI 단자에 꽂힌 기계들 (9.0.23 `MidiDev` 줄·`MidiOutMode` — [`crate::midicfg`])
    pub midi: crate::midicfg::MidiCfg,
    /// SoundFont 파일 이름 (9.0.23 `SoundFont=`, `MidiSound\SoundFont` 폴더 안)
    sf: [u8; NAME_MAX],
    sf_len: usize,
    /// GS 기계(SC-55)가 쓸 SoundFont 파일 이름 (9.0.23 `GsSoundFont=` — 비면 GM 쪽 SoundFont 를 같이 씀)
    gs_sf: [u8; NAME_MAX],
    gs_sf_len: usize,
    /// 키 편집기에서 기본 그림을 쓰기로 한 기종들 `|이름|이름|` (9.0.23 `KeyViewDef=`, 없는 기종 = 기종 그림)
    kv_def: [u8; KV_MAX],
    kv_len: usize,
    /// SC-55 롬 묶음 (9.0.23 `Sc55Set`: 0 자동(mkII 먼저) · 1 mkII · 2 원판 — 밖이면 0)
    pub sc55_set: Option<u8>,
    /// USB MIDI 장치 → MIDI IN 단자 받기 (9.0.23 `MidiIn`, 기본 끔)와 받을 단자 (`MidiInPort` 0 MSX-MIDI · 1 SFG · 2 Music Module — 없으면 있는 첫 단자)
    pub midi_in: Option<bool>,
    pub midi_in_port: Option<u8>,
    /// 공간 음향 (9.0.23 `MidiFxOn`·`MidiRev`·`MidiCho`·`MidiLen` — 세기 0~200 %) 과 MT-32 소리 (`Mt32Real` 실기 DAC · `Mt32Reverb` 0~4)
    pub midi_fx_on: Option<bool>,
    pub midi_rev: Option<u8>,
    pub midi_cho: Option<u8>,
    pub midi_len: Option<u8>,
    pub mt32_real: Option<bool>,
    pub mt32_reverb: Option<u8>,
    /// 첫 MT-32/CM-32L 기계가 쓸 롬 파일 이름 (9.0.23 `MtCtlRom`·`MtPcmRom` — 둘 다 비면 자동으로 찾음)
    mt_ctl: [u8; NAME_MAX],
    mt_ctl_len: usize,
    mt_pcm: [u8; NAME_MAX],
    mt_pcm_len: usize,
    /// IDE 하드디스크를 새 저장장치 구조(거울·쓰기 링·미리 읽기)로 — 시험판 전용 키 `HdBlock=1` (기본 꺼짐 = `HdCache` 경로)
    pub hd_block: Option<bool>,
    /// 무선랜 드라이버 블록 시험 스위치 `WifiDrvTest=1` — 블록 폴더의 가장 새 판(보호 안 된 시험 파일 포함)을 먼저 쓴다 (기본 꺼짐 = 보호 파일·이 PC 에서 된 파일 먼저)
    pub wifi_drv_test: Option<bool>,
    /// MP4 빠른 화면 처리(순서 디더·팔레트 8프레임마다) — 9.0.23 키 `Mp4Fast=1` (기본 꺼짐)
    pub mp4_fast: Option<bool>,
    /// 화면에 안 나올 비참조 프레임의 해독 생략(Main/High) — 9.0.23 키 `Mp4SkipNonRef=1` (기본 꺼짐)
    pub mp4_skip_nonref: Option<bool>,
    /// turbo R 내장 소프트웨어(MSX-View·메뉴) 펌웨어 롬 붙이기 (9.0.23 `FirmwareSwitch`)
    pub fw_switch: Option<bool>,
    /// 마스터 음량 0~100 (9.0.23 `Volume`, 출력 = 입력 × 음량 / 50)
    pub volume: Option<u8>,
    /// 마스터 끔 (9.0.23 `Mute`)
    pub mute: Option<bool>,
    /// 채널 음량 0~100 (`Mix<키>`, [`Ch::ALL`] 차례)
    pub mix: [Option<u8>; Ch::N],
    /// 채널 끔 (`Mute<키>`)
    pub mix_mute: [Option<bool>; Ch::N],
    /// 채널 좌우 팬 −100(왼쪽)~100(오른쪽) (9.0.23 `Balance<키>`, 팬이 되는 채널만)
    pub mix_pan: [Option<i8>; Ch::N],
    /// 세부 믹서의 줄마다 음량·끄기 (`LineMix.<칩>.<차례>=줄:음량[x],…` — x = 끔, 처음 값인 칩은 줄을 안 씀)
    pub linemix: LineCfg,
    // ---- 3차 A: 9.0.23 설정 표(`fe_opts[]`) 가운데 R 에 기능이 있는 것 — 키·뜻·범위 처리(`OPT_BOOL` = 숫자가 없으면 0)가 9.0.23 과 같다
    /// 롬 카트리지를 꽂은 뒤 리셋 (`ResetAfterInsert`, 기본 켬)
    pub reset_after_insert: Option<bool>,
    /// 디스크를 넣은 뒤 리셋 (`DiskResetAfterInsert`, 기본 끔)
    pub disk_reset_after_insert: Option<bool>,
    /// VDP 명령 시간 흉내 (`VdpCmdTiming`, 기본 켬 — 끄면 명령이 바로 끝남, 9.0.23 `msx_vdp_cmd_timing` → `vdp.progressive`)
    pub vdp_cmd_timing: Option<bool>,
    /// 화면 저장·녹화에 담을 것 (`ShotFull`, 기본 켬 = 보이는 화면 전체, 끔 = MSX 화면만 — 9.0.23 `shot_full`)
    pub shot_full: Option<bool>,
    /// 스프라이트 숨기기 (`SpriteHide`, 기본 끔 — 속성 창에는 "스프라이트 보이기"로 뒤집어 보임)
    pub sprite_hide: Option<bool>,
    /// 플로피 접근 중에는 속도 제한 없이 (`DiskAccel`, 기본 켬)
    pub disk_accel: Option<bool>,
    /// 켤 때·리셋 때 MSX CTRL 을 누름 (`BootCtrl`, 기본 끔)
    pub boot_ctrl: Option<bool>,
    /// CTRL 을 누르라는 화면에서 멈추면 CTRL 을 누르고 한 번 다시 시작 (`AutoCtrl`, 기본 켬)
    pub auto_ctrl: Option<bool>,
    /// 스프라이트 한 줄 제한 없음 (`SpriteNoLimit`, 기본 끔)
    pub sprite_nolimit: Option<bool>,
    /// 상태 아이콘 숨김 (`HideIcons` — F6 의 "숨기기", 기본 끔)
    pub hide_icons: Option<bool>,
    /// 스테레오 출력 (`Stereo`, 기본 켬 — 끄면 믹서 좌우 팬을 쓰지 않음, 9.0.23 `M->stereo`)
    pub stereo: Option<bool>,
    /// 메뉴·창에서 마우스 포인터 (`MouseMenu`, 기본 켬)
    pub mouse_menu: Option<bool>,
    /// 카메라 창 (`CamMirror`·`CamBright`·`CamContrast`, `camwin`)
    pub cam_mirror: Option<bool>,
    pub cam_bright: Option<i8>,
    pub cam_contrast: Option<i8>,
    /// 최근 파일 (`RecentR0~7`·`RecentD0~7`·`RecentT0~7`, 파일 맨 뒤 — 9.0.23 `recent_save`)
    pub recent: crate::recent::Recent,
    /// 9.0.23 이 쓴 `Machine2`·`Machine0` (기종 상태 저장 2 / 둘 다 끔 때의 기종 — 가져오기에서만 씀)
    machine_alt: [[u8; MACHINE_MAX]; 2],
    machine_alt_len: [u8; 2],
    /// 9.0.23 `Resume`·`Resume2` (기종 상태 저장 스위치 — 켤 때 저장 모드와 기종 이름 칸을 정하고, 속성 창에서 실행 중에 바꿈)
    resume: [Option<bool>; 2],
    /// 부팅 때 정해진 저장 모드 (9.0.23 `resume_boot` — 실행 중 스위치를 바꿔도 이 세션의 `Machine`·`Machine2`·`Machine0` 칸은 그대로). `None` = 스위치에서 구함
    resume_boot: Option<u8>,
}

// 장치마다 따로 다루는 특수 카트리지의 종류 — 특수 카트리지 표(`msx_core::spcat`)의 `kind`. 설정 값(`Cart<n>Special=`)은 늘
// `spcat::setting_of_kind`(9.0.23 `sp_code`: 0 → 64, 1 → 65, 그 밖 100 + kind)로 쓰고 `spcat::kind_from_setting`(9.0.23 `special_kind`)로 읽는다.
/// Sunrise GFX9000 (V9990) — 설정 값 158
pub const GFX9000_KIND: i32 = 58;
/// 없앤 V9968 롬팩(종류 71, 설정 값 171) — 이제 무시한다 ([`Settings::apply_special`] 이 칸 값을 저장하지 않음)
const OLD_V9968_SETTING: i64 = 171;
/// SuperSoniqs Makoto (YM2608) — 설정 값 176
pub const MAKOTO_KIND: i32 = 76;
/// Dual MSX PSG — 설정 값 175
pub const DUAL_PSG_KIND: i32 = 75;
/// Sony HBI-55 — 설정 값 162
pub const HBI55_KIND: i32 = 62;
/// Philips NMS1210 RS-232C — 설정 값 165
pub const RS232_KIND: i32 = 65;
/// Philips NMS-1205 Music Module (MSX-AUDIO (Philips)) — 설정 값 125
pub const MUSIC_MODULE_KIND: i32 = 25;
/// X86 Multimedia — 설정 값 170
pub const MMEDIA_KIND: i32 = 70;
/// X86MSX VHD (NEXTOR2.X) — 가상 하드 (Nextor 2.x 커널 + X86MSX 드라이버), 설정 값 149
pub const VHD2_KIND: i32 = 49;
/// X86MSX VHD (NEXTOR3.X) — 가상 하드 (Nextor 3.0 커널 + X86MSX v3 드라이버), 설정 값 173
pub const VHD3_KIND: i32 = 73;
/// 특수 카트리지 IDE (Sunrise) 의 종류 번호 (9.0.23 `cart_special == 100 + 11`)
pub const SUNRISE_KIND: i32 = 11;
/// X86Ethernet (유선 네트워크 카트리지, 예전 이름 X86Network) — 설정 값 159 (9.0.23 `NET_CODE_ETH`)
pub const NET_ETH_KIND: i32 = 59;
/// x86wifi (무선 네트워크 카트리지) — 설정 값 168 (9.0.23 `NET_CODE_WIFI`)
pub const NET_WIFI_KIND: i32 = 68;
/// MSX-AUDIO (FS-CA1) — 설정 값 146
pub const CA1_KIND: i32 = 46;

/// 예전 R 판(0.1.0) 설정 파일은 `Cart<n>Special=` 에 표의 종류 번호를 그대로 적었다 (2~99). 새 규칙(9.0.23 `sp_code`)으로 옮겨 읽는다:
/// 100 보다 작은 값 중 표에 있는 종류는 100 + 종류. 64·65 는 9.0.23 이 쓰는 값(64 → 종류 0, 65 → 종류 1)이라 그대로 두고(옛 R 의 종류 65 RS-232C 는
/// 같은 값이라 구별할 수 없음 — 9.0.23 쪽 우선), 0·1·표에 없는 값·100 이상은 그대로 (9.0.23 처럼 꽂지 않음)
fn migrate_old_r_special(v: i64) -> i64 {
    match i32::try_from(v) {
        Ok(k @ 2..=99) if k != 64 && k != 65 && msx_core::spcat::by_kind(k).is_some() => {
            i64::from(msx_core::spcat::setting_of_kind(k))
        }
        _ => v,
    }
}

/// 종류 → 설정 값 (9.0.23 `sp_code`, 표의 종류는 모두 255 이하)
pub const fn special_code(kind: i32) -> u8 {
    msx_core::spcat::setting_of_kind(kind) as u8
}

/// 시작 때 네트워크 카트리지를 어떻게 켤지 ([`Settings::net_plan`] — 9.0.23 `fe_net.inc` 의 유선/무선 카트리지·스위치 규칙)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetPlan {
    /// 합친 네트워크 카트리지("X86 네트워크")가 꽂힌 슬롯 — **한 슬롯뿐** (2026-12-20 마스터님 결정: 유선 159·무선 168 을 한 카트리지로 합침, 슬롯 어디든).
    /// 설정에 159·168 이 둘 다 있으면 먼저 나온 슬롯 하나만 쓰고 나머지는 비운다 ([`NetPlan::dropped`])
    pub slot: Option<usize>,
    /// 설정에서 읽은 값의 종류 ([`NET_ETH_KIND`] 또는 [`NET_WIFI_KIND`]) — 동작은 가르지 않고, 다시 쓸 때 읽은 값 그대로 쓰려고 기억함 (`slot` 이 없으면 뜻 없음)
    pub kind: i32,
    /// 유선·무선 스위치 (9.0.23 `net_wired_on`·`net_wifi_on`)
    pub wired_on: bool,
    pub wifi_on: bool,
    /// 설정에 네트워크 카트리지가 둘 이상이라 뒤의 것을 비웠음 (부팅 로그에 알림 한 줄)
    pub dropped: bool,
    /// 슬롯마다 설정에 적힌 네트워크 값의 종류(59·68, 없으면 −1) — 첫 슬롯이 이미 롬으로 막혔을 때 다음 슬롯으로 넘어가려고 ([`NetPlan::insert_slot`])
    pub cand: [i16; crate::envrec::SLOTS],
}

impl NetPlan {
    /// 네트워크 카트리지가 꽂히는가
    pub fn any(&self) -> bool {
        self.slot.is_some()
    }

    /// 실제로 꽂을 슬롯: 설정의 네트워크 슬롯 가운데 **꽂을 수 있는 첫 것** (슬롯 A 에 이미 롬을 골랐으면(`rom_in_a`) A 는 건너뛰고 다음 슬롯, 점검 2026-12-20).
    /// 돌려준 슬롯의 종류는 `cand[슬롯]`
    pub fn insert_slot(&self, rom_in_a: bool) -> Option<usize> {
        (0..self.cand.len()).find(|&n| self.cand[n] >= 0 && !(n == 0 && rom_in_a))
    }

    /// 네트워크를 돌리는가 (카트리지가 있고 어느 스위치든 켜져 있을 때). 실제로 켜지는지는 거기에 그 드라이버가 동작하는지까지 더해 정한다 (`cartctl::net_boot_mode`)
    pub fn active(&self) -> bool {
        self.slot.is_some() && (self.wired_on || self.wifi_on)
    }

    /// 시작 때 네트워크 호스트(드라이버)를 켤 것인가: **늘 켠다** (마스터님 결정 2026-11-29 — 스위치와 상관없이 IO 코어 시작 때 랜카드(유선·무선)가 있으면 미리 켜서,
    /// 스위치를 실행 중에 켜도 첫 시작부터 바로 되게 함). 랜카드가 없으면 IO 코어가 호스트를 만들지 않을 뿐이다. 네트워크 사용 상태(on/off)는 스위치 규칙 그대로(처음 둘 다 off)
    pub fn host_wanted(&self) -> bool {
        true
    }

    /// 무선랜을 켜 볼 것인가: **늘** (마스터님 2026-12-08 — 유선과 함께 돌므로, 실행 중에 무선 스위치를 켜도 바로 되게)
    pub fn wifi_wanted(&self) -> bool {
        true
    }
}

/// 설정 값 → 종류 (9.0.23 `special_kind`, 숫자가 아니면 `None`, 꽂지 않는 값은 `Some(-1)`)
fn special_kind_of(x: Option<i64>) -> Option<i32> {
    x.map(|x| i32::try_from(x).map_or(-1, msx_core::spcat::kind_from_setting))
}

impl Settings {
    /// 슬롯 `n` 의 특수 카트리지 설정 값을 읽어 넣는다 (`Cart<n+1>Special=` 한 줄과 같은 효과 — 장치별 필드가 슬롯 A(`n` = 0)·슬롯 B(1)의 값을 따라 바뀜)
    pub fn apply_special(&mut self, n: usize, v: Option<i64>) {
        // 없앤 V9968 롬팩(171, 옛 R 판 71)은 칸에 저장하지 않는다 — 한 번 읽고 다시 쓰면 그 줄이 사라진다
        let v = v.filter(|&x| x != OLD_V9968_SETTING && x != 71);
        if let Some(c) = self.cart_special.get_mut(n) {
            *c = v.and_then(|x| u8::try_from(x).ok());
        }
        let k = special_kind_of(v);
        match n {
            0 => {
                self.makoto = k.map(|k| k == MAKOTO_KIND);
                self.dual_psg = k.map(|k| k == DUAL_PSG_KIND);
                self.hbi55 = k.map(|k| k == HBI55_KIND);
                self.rs232 = k.map(|k| k == RS232_KIND);
                self.music_module = k.map(|k| k == MUSIC_MODULE_KIND);
                self.net = k.map(|k| {
                    if k == NET_ETH_KIND || k == NET_WIFI_KIND {
                        k as u8
                    } else {
                        0
                    }
                });
                self.mmedia = k.map(|k| k == MMEDIA_KIND);
                self.vhd = k.map(|k| match k {
                    VHD2_KIND => 2,
                    VHD3_KIND => 3,
                    _ => 0,
                });
                self.scsi = k.map(|k| {
                    u8::try_from(k)
                        .ok()
                        .filter(|&n| is_scsi_special(n))
                        .unwrap_or(0)
                });
            }
            1 => self.gfx9000 = k.map(|k| k == GFX9000_KIND),
            _ => {}
        }
        // 실행 중 꽂은 가상 하드 카트리지는 빈 슬롯 중 뒤쪽(보통 슬롯 8)에 꽂히므로 기종 기록에도 그 슬롯 값으로 남는다.
        // 다시 켤 때 가상 하드 카트리지(`vhd_cart`)는 그 슬롯에 꽂으니([`Settings::vhd_cart_slot`]), 다른 슬롯에 적힌 것도 "가상 하드 카트리지 있음" 으로 읽는다
        // (이게 없으면 폴더는 마운트돼 있는데 카트리지가 사라졌다)
        if n != 0 && self.vhd.is_none_or(|v| v == 0) {
            match k {
                Some(VHD2_KIND) => self.vhd = Some(2),
                Some(VHD3_KIND) => self.vhd = Some(3),
                _ => {}
            }
        }
    }

    /// 가상 하드 카트리지(X86MSX VHD)를 꽂아 두었던 슬롯 (기록에 가상 하드 종류로 적힌 첫 슬롯, 없으면 슬롯 A).
    /// 실행 중 꽂은 것은 빈 슬롯 중 뒤쪽에 꽂혔으니, 다시 켤 때도 그 슬롯에 꽂는다
    pub fn vhd_cart_slot(&self) -> usize {
        self.cart_special
            .iter()
            .position(|c| {
                matches!(
                    c.map(|x| msx_core::spcat::kind_from_setting(i32::from(x))),
                    Some(VHD2_KIND | VHD3_KIND)
                )
            })
            .unwrap_or(0)
    }

    /// 기록에 가상 하드 폴더를 받을 카트리지(X86MSX VHD·IDE (Sunrise))가 적혀 있는가
    pub fn wants_hard_cart(&self) -> bool {
        matches!(self.vhd, Some(2 | 3))
            || self.cart_special.iter().flatten().any(|&x| {
                matches!(
                    msx_core::spcat::kind_from_setting(i32::from(x)),
                    VHD2_KIND | VHD3_KIND | SUNRISE_KIND
                )
            })
    }

    /// 특수 카트리지 값을 모두 비운다 (9.0.23 `env_apply` 가 `cart_special[n] = 0` 으로 비우는 것)
    pub fn clear_specials(&mut self) {
        self.cart_special = [None; crate::envrec::SLOTS];
        (
            self.makoto,
            self.dual_psg,
            self.hbi55,
            self.rs232,
            self.music_module,
        ) = (None, None, None, None, None);
        (self.net, self.mmedia, self.vhd, self.scsi, self.gfx9000) = (None, None, None, None, None);
    }

    /// 기종별 기록을 적용한다 (9.0.23 `env_apply`, 부팅·기종 바꾸기 때 — 대조 점검 3번): 슬롯 확장·마우스 포트·마우스 반전·수동 잠금·가상 하드 폴더를 기록 값으로,
    /// 특수 카트리지는 비운 뒤 기록에 있는 것만. (하드 이미지 둘은 [`crate::envrec::Plan::hd`] 를 부르는 쪽이, 배터리 백업은 기계를 만든 뒤 부르는 쪽이 적용)
    pub fn apply_env(&mut self, p: &crate::envrec::Plan<'_>) {
        // 9.0.23 `msx_set_expand` 가 못 받는 값이면 0 (`if (msx_set_expand(M, slot_expand)) { slot_expand = 0; … }`)
        self.slot_expand = Some(u8::try_from(p.expand).ok().filter(|&e| e <= 3).unwrap_or(0));
        if let Some(port) = p.mouse_port {
            // 9.0.23 `mouse_port` 0 없음 · 1 포트 1 · 2 포트 2 → 이 판의 −1 · 0 · 1
            self.mouse_port = Some(match port {
                1 => 0,
                2 => 1,
                _ => -1,
            });
        }
        if let Some((x, y, lock)) = p.mouse_flags {
            (
                self.input.mouse_inv_x,
                self.input.mouse_inv_y,
                self.input.mouse_lock,
            ) = (Some(x), Some(y), Some(lock));
        }
        match p.vhd {
            crate::envrec::VhdPlan::Keep => {}
            crate::envrec::VhdPlan::Clear => {
                for i in 0..6 {
                    self.set_vhd_dir(i, "");
                }
            }
            crate::envrec::VhdPlan::Set(e) => {
                for i in 0..6 {
                    self.set_vhd_dir(i, e.vhd[i].as_str());
                    let mb = u16::try_from(e.vmb[i])
                        .ok()
                        .filter(|m| (1..=4095).contains(m))
                        .unwrap_or(32);
                    self.vhd_size[i] = (
                        mb,
                        u8::try_from(e.vkind[i])
                            .ok()
                            .filter(|&k| k <= 3)
                            .unwrap_or(0),
                    );
                }
            }
        }
        self.clear_specials();
        for (n, &k) in p.special.iter().enumerate() {
            if k >= 0 {
                self.apply_special(n, Some(i64::from(msx_core::spcat::setting_of_kind(k))));
            }
        }
    }
}

/// DHCP 로 받은 것의 기록: `주소,마스크,게이트웨이,DNS,기한`. 기한은 PC 시계의 초([`clock_secs`])
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    pub ip: [u8; 4],
    pub mask: [u8; 4],
    pub gw: [u8; 4],
    pub dns: [u8; 4],
    pub until: u32,
}

impl Lease {
    fn parse(v: &str) -> Option<Self> {
        let mut it = v.trim().split(',');
        let l = Lease {
            ip: parse_ip(it.next()?)?,
            mask: parse_ip(it.next()?)?,
            gw: parse_ip(it.next()?)?,
            dns: parse_ip(it.next()?)?,
            until: it.next()?.trim().parse().ok()?,
        };
        it.next().is_none().then_some(l)
    }
}

/// PC 시계 `[연, 월, 일, 시, 분, 초]` 를 1970-01-01 부터의 초로 (시간대는 시계 그대로 — 기한 비교에만 씀)
pub fn clock_secs(t: [i32; 6]) -> u32 {
    let (y, m, d) = (i64::from(t[0]), i64::from(t[1]), i64::from(t[2]));
    let y = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let secs = days * 86_400 + i64::from(t[3]) * 3600 + i64::from(t[4]) * 60 + i64::from(t[5]);
    secs.clamp(0, i64::from(u32::MAX)) as u32
}

/// `a.b.c.d` 를 읽는다(앞뒤 공백 허용, 각 칸 0~255, 정확히 4 칸).
pub fn parse_ip(s: &str) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut it = s.trim().split('.');
    for o in out.iter_mut() {
        *o = it.next()?.trim().parse::<u8>().ok()?;
    }
    it.next().is_none().then_some(out)
}

/// SCSI 특수 카트리지 종류인가 (`kind` 45 Gouda, 50~53 MEGA-SCSI, 54~57 WAVE-SCSI — 설정 값은 145·150~157)
pub const fn is_scsi_special(n: u8) -> bool {
    matches!(n, 45 | 50..=57)
}

/// 번호 → 이름 (진단·로그용)
pub const fn scsi_name(n: u8) -> &'static str {
    match n {
        45 => "Gouda SCSI",
        50 => "MEGA-SCSI 128 KiB",
        51 => "MEGA-SCSI 256 KiB",
        52 => "MEGA-SCSI 512 KiB",
        53 => "MEGA-SCSI 1024 KiB",
        54 => "WAVE-SCSI 128 KiB",
        55 => "WAVE-SCSI 256 KiB",
        56 => "WAVE-SCSI 512 KiB",
        57 => "WAVE-SCSI 1024 KiB",
        _ => "SCSI",
    }
}

/// PC 키보드 배열 수 (9.0.23 `KL_COUNT`)
pub const KL_COUNT: u8 = 6;

/// 소리 탭 장치 스위치의 설정 키 (9.0.23 `fe_opts[]` — 차례 = `msx::SndDev::ALL`)
pub const SW_KEYS: [&str; 6] = [
    "SwMoonSound",
    "SwDualPsg",
    "SwJoyrex",
    "SwMakoto",
    "SwMsxMusic",
    "SwMsxAudio",
];
/// 기종별 스위치 기록 수
pub const SND_ENV_N: usize = 8;

/// 한 기종의 소리 스위치 기록
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SndEnv {
    pub name: crate::envrec::CStr<{ crate::envrec::MACHINE_N }>,
    /// 장치 6 개 + FM Towns
    pub v: [u8; 7],
}

impl core::fmt::Debug for SndEnv {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}={:?}", self.name.as_str(), self.v)
    }
}

impl SndEnv {
    pub const EMPTY: Self = Self {
        name: crate::envrec::CStr::new(),
        v: [0; 7],
    };

    fn parse(s: &str) -> Self {
        let mut e = Self::EMPTY;
        if let Some((d, n)) = s.split_once('|')
            && d.len() == 7
            && d.bytes().all(|b| (b'0'..=b'2').contains(&b))
        {
            for (o, b) in e.v.iter_mut().zip(d.bytes()) {
                *o = b - b'0';
            }
            e.name.set(n.as_bytes());
        }
        e
    }
}

impl Settings {
    /// 지금 스위치 값을 `machine` 의 기록으로 (맨 앞으로, 넘치면 오래된 것을 버림)
    pub fn snd_env_store(&mut self, machine: &str) {
        let mut e = SndEnv::EMPTY;
        e.name.set(machine.as_bytes());
        for (o, v) in
            e.v.iter_mut()
                .zip(self.snd_sw.iter().copied().chain([self.fm_towns]))
        {
            *o = v.unwrap_or(0);
        }
        let at = self
            .snd_env
            .iter()
            .position(|x| x.name == e.name)
            .unwrap_or(SND_ENV_N - 1);
        self.snd_env[..=at].rotate_right(1);
        self.snd_env[0] = e;
    }

    /// `machine` 의 기록이 있으면 스위치 값에 덮는다 (기종 상태 저장이 켜진 때 부팅에서)
    pub fn snd_env_apply(&mut self, machine: &str) {
        let mut name = crate::envrec::CStr::<{ crate::envrec::MACHINE_N }>::new();
        name.set(machine.as_bytes());
        if let Some(e) = self
            .snd_env
            .iter()
            .find(|x| !x.name.is_empty() && x.name == name)
            .copied()
        {
            for (o, v) in self.snd_sw.iter_mut().zip(e.v) {
                *o = Some(v);
            }
            self.fm_towns = Some(e.v[6]);
        }
    }
}

/// 지금 믹서 값(설정 파일에 없으면 9.0.23 프런트엔드 기본 `mix_defaults`: 칩 100, 키 클릭 60, 마스터 70)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mixer {
    pub vol: [u8; Ch::N],
    pub mute: [bool; Ch::N],
    /// 채널 좌우 팬 −100~100 (0 = 가운데, 기본)
    pub pan: [i8; Ch::N],
    pub master: u8,
    pub master_mute: bool,
    /// 스테레오 출력 (9.0.23 `Stereo` = `snd_stereo`, 기본 켬). 끄면 채널 팬을 기계에 넣지 않음(9.0.23 `msx.c`: `p = m->stereo ? m->pan[c] : 0`)
    pub stereo: bool,
    /// 카트리지 보조 PSG 만 끔 (소리 탭 "AY PSG2", 설정 키 `MutePSG2`)
    pub psg2_mute: bool,
    /// 노트북 스피커 보정 0 끔 · 1 약 · 2 강 ([`crate::spkfx`]) — 내장 스피커(HDA 아날로그)로 나갈 때만
    pub spk: u8,
}

impl Mixer {
    /// 9.0.23 `mix_defaults`
    pub const fn defaults() -> Self {
        let mut vol = [100; Ch::N];
        vol[Ch::Key as usize] = 60;
        vol[Ch::Io as usize] = 0; // 동작음은 처음 무음 (2026-12-29 마스터님)
        Self {
            vol,
            mute: [false; Ch::N],
            pan: [0; Ch::N],
            master: 70,
            master_mute: false,
            stereo: true,
            psg2_mute: false,
            spk: 0,
        }
    }

    /// 기계에 넣을 채널 팬 (스테레오를 끄면 0 = 가운데)
    pub fn ch_pan(&self, c: Ch) -> i8 {
        if self.stereo { self.pan[c as usize] } else { 0 }
    }

    /// 기본값 위에 설정 파일 값을 덮는다
    pub fn from_settings(s: &Settings) -> Self {
        let mut m = Self::defaults();
        for i in 0..Ch::N {
            if let Some(v) = s.mix[i] {
                m.vol[i] = v;
            }
            if let Some(x) = s.mix_mute[i] {
                m.mute[i] = x;
            }
            if let Some(p) = s.mix_pan[i] {
                m.pan[i] = p;
            }
        }
        m.master = s.volume.unwrap_or(m.master);
        m.master_mute = s.mute.unwrap_or(m.master_mute);
        m.stereo = s.stereo.unwrap_or(m.stereo);
        m.psg2_mute = s.mute_psg2.unwrap_or(false);
        m.spk = s.spk_fix.unwrap_or(0).min(2);
        m
    }

    /// 설정에 모두 적는다(저장할 때)
    pub fn store(&self, s: &mut Settings) {
        for i in 0..Ch::N {
            s.mix[i] = Some(self.vol[i]);
            s.mix_mute[i] = Some(self.mute[i]);
            s.mix_pan[i] = Ch::ALL[i].pan_ok().then_some(self.pan[i]);
        }
        s.volume = Some(self.master);
        s.mute = Some(self.master_mute);
        s.stereo = Some(self.stereo);
        if self.psg2_mute || s.mute_psg2.is_some() {
            s.mute_psg2 = Some(self.psg2_mute);
        }
        if self.spk != 0 || s.spk_fix.is_some() {
            s.spk_fix = Some(self.spk);
        }
    }

    /// 기계에 넣을 채널 음량 (9.0.23 `mix_apply`: 끔이면 0)
    pub fn ch_vol(&self, c: Ch) -> u8 {
        if self.mute[c as usize] {
            0
        } else {
            self.vol[c as usize]
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self::new()
    }
}

/// 9.0.23 `km_load`: 4 글자씩(PC 키 + 값, 16진). 길이·글자가 틀리면 모두 기본(빈 표). Shift 두 개는 건너뜀, 값은 FF 또는 1~88 만.
fn parse_remap(v: &str) -> [u8; 256] {
    let mut r = [0u8; 256];
    let b = v.as_bytes();
    let hx = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    if !b.len().is_multiple_of(4) || b.iter().any(|&c| hx(c).is_none()) {
        return r;
    }
    for q in b.as_chunks::<4>().0 {
        let key = hx(q[0]).unwrap_or(0) << 4 | hx(q[1]).unwrap_or(0);
        let c = hx(q[2]).unwrap_or(0) << 4 | hx(q[3]).unwrap_or(0);
        if key == 0x2A || key == 0x36 {
            continue;
        }
        if c == 0xFF || (1..=88).contains(&c) {
            r[usize::from(key)] = c;
        }
    }
    r
}

/// 0~100 으로 자르기 (9.0.23 `OPT_CLAMP`, 숫자가 없으면 0 — `ini_long`)
fn pct(v: &str) -> u8 {
    int(v).unwrap_or(0).clamp(0, 100) as u8
}

/// 9.0.23 `ini_long` 그대로(숫자가 없으면 0) — 설정 표(`fe_opts[]`·`opt_tab_parse`)의 키는 이것으로 읽어 9.0.23 과 같은 값이 된다.
/// R 은 앞의 공백·`+` 도 받는다(`fx.rs`·`inputcfg.rs` 의 `long` 과 같음 — 9.0.23 이 쓴 파일에는 없는 꼴이라 결과는 같음).
fn clong(v: &str) -> i64 {
    int(v).unwrap_or(0)
}

/// 이름 칸에 넣는다 (앞뒤 공백 뺌, 너무 길거나 경로 글자가 있으면 비움 — 9.0.23 은 칸 크기에서 자름)
fn put_name(dst: &mut [u8; NAME_MAX], len: &mut usize, v: &str) {
    let v = v.trim();
    let n = if v.len() <= NAME_MAX && !v.contains(['\\', '/']) {
        v.len()
    } else {
        0
    };
    dst[..n].copy_from_slice(&v.as_bytes()[..n]);
    *len = n;
}

/// 9.0.23 `OPT_RANGE`: 범위 밖이면 `bad`
fn crange(v: &str, lo: i64, hi: i64, bad: i64) -> i64 {
    let x = clong(v);
    if (lo..=hi).contains(&x) { x } else { bad }
}

/// 9.0.23 `ini_long`: 앞의 공백, 부호, 숫자만 (숫자가 없으면 `None`)
fn int(v: &str) -> Option<i64> {
    let v = v.trim_start();
    let (neg, d) = match v.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, v.strip_prefix('+').unwrap_or(v)),
    };
    let n = d.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    let x = d[..n.min(18)].parse::<i64>().ok()?;
    Some(if neg { -x } else { x })
}

impl Settings {
    pub const fn new() -> Self {
        Self {
            machine: [0; MACHINE_MAX],
            machine_len: 0,
            mouse_port: None,
            input: crate::inputcfg::InputCfg::new(),
            video: crate::fx::VideoCfg::new(),
            usbio: None,
            log_boot: None,
            video_out: None,
            key_layout: None,
            log_diag: None,
            audio_out: None,
            gfx9000: None,
            slot_expand: None,
            exp: crate::expkeep::ExpKeep::new(),
            cart_special: [None; crate::envrec::SLOTS],
            vdp_kind: None,
            v9968_fast: None,
            vid_sharp: None,
            fm_towns: None,
            snd_sw: [None; 6],
            snd_env: [SndEnv::EMPTY; SND_ENV_N],
            mute_psg2: None,
            spk_fix: None,
            opll_engine: None,
            audio_engine: None,
            makoto: None,
            dual_psg: None,
            hbi55: None,
            rs232: None,
            music_module: None,
            scsi: None,
            net: None,
            net_wired_on: None,
            net_wifi_on: None,
            net_wifi_mem: None,
            hd_reset_insert: None,
            hd_reset_eject: None,
            vhd_reset_insert: None,
            mmedia: None,
            vhd: None,
            vhd_dir: [[0; VHD_DIR_MAX]; 6],
            vhd_dir_len: [0; 6],
            vhd_size: [(32, 0); 6],
            nextor_patch: None,
            vfat_lfn: None,
            net_manual: None,
            net_ip: None,
            net_mask: None,
            net_gw: None,
            net_dns: None,
            net_w_manual: None,
            net_w_ip: None,
            net_lease: None,
            net_w_lease: None,
            net_w_mask: None,
            net_w_gw: None,
            net_w_dns: None,
            net_boot_wait: None,
            net_wifi: None,
            net_ssid: [0; NAME_MAX],
            net_ssid_len: 0,
            net_pass: [0; NAME_MAX],
            net_pass_len: 0,
            net_saved: crate::netsaved::SavedNets::new(),
            net_card: None,
            net_card_sets: [None; crate::wificard::MAX_SETS],
            net_card_pc: [None; crate::wificard::MAX_PCS],
            ntp_on: None,
            ntp_tz: None,
            ntp_server: None,
            prn_mode: None,
            prn_preview: None,
            prn_view: None,
            midi_synth: None,
            midi: crate::midicfg::MidiCfg::new(),
            sf: [0; NAME_MAX],
            sf_len: 0,
            gs_sf: [0; NAME_MAX],
            gs_sf_len: 0,
            kv_def: [0; KV_MAX],
            kv_len: 0,
            sc55_set: None,
            midi_in: None,
            midi_in_port: None,
            midi_fx_on: None,
            midi_rev: None,
            midi_cho: None,
            midi_len: None,
            mt32_real: None,
            mt32_reverb: None,
            mt_ctl: [0; NAME_MAX],
            mt_ctl_len: 0,
            mt_pcm: [0; NAME_MAX],
            mt_pcm_len: 0,
            hd_block: None,
            wifi_drv_test: None,
            mp4_fast: None,
            mp4_skip_nonref: None,
            fw_switch: None,
            key_remap: None,
            shortcuts: None,
            sc_ver: None,
            language: None,
            font: crate::font::FontPref::NONE,
            volume: None,
            mute: None,
            mix: [None; Ch::N],
            mix_mute: [None; Ch::N],
            mix_pan: [None; Ch::N],
            linemix: LineCfg::new(),
            reset_after_insert: None,
            disk_reset_after_insert: None,
            vdp_cmd_timing: None,
            shot_full: None,
            sprite_hide: None,
            disk_accel: None,
            boot_ctrl: None,
            auto_ctrl: None,
            sprite_nolimit: None,
            hide_icons: None,
            stereo: None,
            mouse_menu: None,
            cam_mirror: None,
            cam_bright: None,
            cam_contrast: None,
            recent: crate::recent::Recent::new(),
            machine_alt: [[0; MACHINE_MAX]; 2],
            machine_alt_len: [0; 2],
            resume: [Some(true), Some(false)],
            resume_boot: None,
        }
    }

    /// 기종 폴더 이름(`\Machines\` 아래)
    pub fn machine(&self) -> Option<&str> {
        self.machine_at(self.machine_slot())
    }

    /// 기종 이름을 넣는다 (저장 모드의 칸에 — 9.0.23 `Machine`·`Machine2`·`Machine0`). 비었거나 너무 길면 `false`(그대로 둠).
    pub fn set_machine(&mut self, s: &str) -> bool {
        self.set_machine_at(self.machine_slot(), s)
    }

    /// 기종 상태 저장 모드 (9.0.23 `resume_boot` 를 정하는 규칙: `Resume`(기본 켬)이면 1, 아니면 `Resume2`(기본 끔)면 2, 둘 다 끄면 0).
    pub fn resume_mode(&self) -> u8 {
        if let Some(b) = self.resume_boot {
            return b;
        }
        if self.resume[0].unwrap_or(true) {
            1
        } else if self.resume[1].unwrap_or(false) {
            2
        } else {
            0
        }
    }

    /// `Resume`·`Resume2` 스위치 (없으면 기본 켬·끔)
    pub fn resume_flags(&self) -> (bool, bool) {
        (
            self.resume[0].unwrap_or(true),
            self.resume[1].unwrap_or(false),
        )
    }

    /// 실행 중에 메뉴에서 `Resume`·`Resume2` 를 바꾼다 (9.0.23 `opt_prop_change`: 1 과 2 는 하나만 켜짐 — 부르는 쪽이 정해 넘김).
    /// 이 세션의 저장 모드(`resume_boot`)는 처음 바꿀 때 지금 스위치에서 굳혀 두어, 기종 이름이 가는 칸이 세션 내내 같게 한다.
    pub fn change_resume_flags(&mut self, on1: bool, on2: bool) {
        if self.resume_boot.is_none() {
            self.resume_boot = Some(self.resume_mode());
        }
        self.resume = [Some(on1), Some(on2)];
    }

    /// 지금 저장 모드가 쓰는 기종 이름 칸: 0 = `Machine`(상태 저장 1), 1 = `Machine2`, 2 = `Machine0`(둘 다 끔)
    fn machine_slot(&self) -> usize {
        match self.resume_mode() {
            1 => 0,
            2 => 1,
            _ => 2,
        }
    }

    fn machine_at(&self, i: usize) -> Option<&str> {
        match i {
            0 => (self.machine_len > 0)
                .then(|| core::str::from_utf8(&self.machine[..self.machine_len]).unwrap_or("")),
            _ => {
                let n = usize::from(self.machine_alt_len[i - 1]);
                (n > 0).then(|| core::str::from_utf8(&self.machine_alt[i - 1][..n]).unwrap_or(""))
            }
        }
    }

    fn set_machine_at(&mut self, i: usize, s: &str) -> bool {
        let s = s.trim();
        if s.is_empty() || s.len() > MACHINE_MAX {
            return false;
        }
        if i == 0 {
            self.machine[..s.len()].copy_from_slice(s.as_bytes());
            self.machine_len = s.len();
        } else {
            self.machine_alt[i - 1][..s.len()].copy_from_slice(s.as_bytes());
            self.machine_alt_len[i - 1] = s.len() as u8;
        }
        true
    }

    /// SoundFont 파일 이름 (`MidiSound\SoundFont` 안). 없으면 `None`.
    pub fn sound_font(&self) -> Option<&str> {
        (self.sf_len > 0).then(|| core::str::from_utf8(&self.sf[..self.sf_len]).unwrap_or(""))
    }

    /// GS 기계의 SoundFont 파일 이름 (`MidiSound\SoundFont` 안). 없으면 `None` = GM 쪽 SoundFont 와 같은 파일.
    pub fn gs_sound_font(&self) -> Option<&str> {
        (self.gs_sf_len > 0)
            .then(|| core::str::from_utf8(&self.gs_sf[..self.gs_sf_len]).unwrap_or(""))
    }

    /// 키 편집기 그림 기억 글 (`KeyViewDef`)
    fn key_view_list(&self) -> &str {
        core::str::from_utf8(&self.kv_def[..self.kv_len]).unwrap_or("")
    }

    /// 이 기종은 기본 그림을 쓰기로 했나 (9.0.23 `km_view_get`)
    pub fn key_view_def(&self, machine: &str) -> bool {
        self.key_view_list()
            .split('|')
            .any(|n| !n.is_empty() && n == machine)
    }

    /// 기종마다 따로 기억 (9.0.23 `km_view_set`): 먼저 이 기종을 빼고, 켜면 끝에 더함. 자리가 모자라면 더하지 않음
    pub fn set_key_view_def(&mut self, machine: &str, on: bool) {
        let mut out = [0u8; KV_MAX];
        let mut n = 0;
        let mut put = |name: &str| {
            let b = name.as_bytes();
            let need = b.len() + 1 + usize::from(n == 0);
            if !b.is_empty() && n + need <= KV_MAX {
                if n == 0 {
                    out[0] = b'|';
                    n = 1;
                }
                out[n..n + b.len()].copy_from_slice(b);
                out[n + b.len()] = b'|';
                n += b.len() + 1;
            }
        };
        for name in self.key_view_list().split('|').filter(|&x| x != machine) {
            put(name);
        }
        if on && !machine.contains('|') {
            put(machine);
        }
        (self.kv_def, self.kv_len) = (out, n);
    }

    /// GS SoundFont 파일 이름을 넣는다. 빈 글 = GM 쪽과 같은 파일(지움). 너무 길거나 경로 글자(`\` `/`)가 있으면 `false`(그대로 둠).
    pub fn set_gs_sound_font(&mut self, s: &str) -> bool {
        let s = s.trim();
        if s.len() > NAME_MAX || s.contains(['\\', '/']) {
            return false;
        }
        self.gs_sf[..s.len()].copy_from_slice(s.as_bytes());
        self.gs_sf_len = s.len();
        true
    }

    /// 가상 하드 `i`(0~5 = C~H)에 연결한 폴더 (`Storage Device\VMFolder` 아래 이름 또는 다른 USB 의 `1:\HARD\A` 전체 경로). 연결 안 함 = `None`
    pub fn vhd_dir(&self, i: usize) -> Option<&str> {
        let n = usize::from(*self.vhd_dir_len.get(i)?);
        (n > 0).then(|| core::str::from_utf8(&self.vhd_dir[i][..n]).unwrap_or(""))
    }

    /// 가상 하드 `i` 의 폴더를 정한다. 비었으면 끊음. 너무 길면 `false` (그대로 둠)
    pub fn set_vhd_dir(&mut self, i: usize, s: &str) -> bool {
        let s = s.trim();
        if i >= 6 || s.len() > VHD_DIR_MAX {
            return false;
        }
        self.vhd_dir[i][..s.len()].copy_from_slice(s.as_bytes());
        self.vhd_dir_len[i] = s.len() as u8;
        true
    }

    /// 공간 음향·MT-32 소리 설정 (9.0.23 `MidiFxOn`·`MidiRev`·`MidiCho`·`MidiLen`·`Mt32Real`·`Mt32Reverb`, 없으면 시작값)
    pub fn midi_fx(&self) -> msx_core::msx::MidiFx {
        let d = msx_core::msx::MidiFx::DEFAULT;
        msx_core::msx::MidiFx {
            on: self.midi_fx_on.unwrap_or(d.on),
            rev: self.midi_rev.map_or(d.rev, i32::from),
            cho: self.midi_cho.map_or(d.cho, i32::from),
            len: self.midi_len.map_or(d.len, i32::from),
            real: self.mt32_real.unwrap_or(d.real),
            mt_rev: self.mt32_reverb.unwrap_or(d.mt_rev),
        }
        .clamped()
    }

    /// [`Settings::midi_fx`] 를 넣는다 (바꾸면 자동 저장되도록 `Some` 으로)
    pub fn set_midi_fx(&mut self, fx: msx_core::msx::MidiFx) {
        let fx = fx.clamped();
        self.midi_fx_on = Some(fx.on);
        self.midi_rev = Some(fx.rev as u8);
        self.midi_cho = Some(fx.cho as u8);
        self.midi_len = Some(fx.len as u8);
        self.mt32_real = Some(fx.real);
        self.mt32_reverb = Some(fx.mt_rev);
    }

    /// 첫 MT-32/CM-32L 기계가 쓸 롬 파일 이름 `(제어 롬, 소리 롬)` (`MidiSound\MT32` 안). 둘 다 비면 자동으로 찾음.
    pub fn mt_rom(&self) -> (&str, &str) {
        fn f(b: &[u8; NAME_MAX], n: usize) -> &str {
            core::str::from_utf8(&b[..n]).unwrap_or("")
        }
        (
            f(&self.mt_ctl, self.mt_ctl_len),
            f(&self.mt_pcm, self.mt_pcm_len),
        )
    }

    /// MT-32/CM-32L 롬 파일 이름을 넣는다 (빈 글 = 자동). 너무 길거나 경로 글자(`\` `/`)가 있으면 `false`(그대로 둠).
    pub fn set_mt_rom(&mut self, ctl: &str, pcm: &str) -> bool {
        let ok = |s: &str| s.len() <= NAME_MAX && !s.contains(['\\', '/']);
        if !ok(ctl.trim()) || !ok(pcm.trim()) {
            return false;
        }
        put_name(&mut self.mt_ctl, &mut self.mt_ctl_len, ctl);
        put_name(&mut self.mt_pcm, &mut self.mt_pcm_len, pcm);
        true
    }

    /// SoundFont 파일 이름을 넣는다. 비었거나 너무 길거나 경로 글자(`\` `/`)가 있으면 `false`(그대로 둠).
    pub fn set_sound_font(&mut self, s: &str) -> bool {
        let s = s.trim();
        if s.is_empty() || s.len() > NAME_MAX || s.contains(['\\', '/']) {
            return false;
        }
        self.sf[..s.len()].copy_from_slice(s.as_bytes());
        self.sf_len = s.len();
        true
    }

    /// 시작 때 네트워크 카트리지·스위치: 카트리지는 `Cart1Special` 의 159(유선 X86Ethernet)·168(무선 x86wifi), 스위치는 `NetWiredOn`·`NetWifiOn`.
    /// **스위치 키가 없으면 꺼짐**(마스터님 결정 2026-11-29 — 처음 상태는 유선·무선 모두 off). 켜짐은 사용자가 켠 스위치 + 그 드라이버가 동작할 때뿐이다
    /// (예전의 "무선이 기본"·"무선 드라이버가 서면 자동 켜짐"·예전 R 판의 `NetWifi=1`·`DRV\ATH10K.INI` 전원 켬 규칙은 없앴다). 사용자가 켜고 끌 때마다 설정에 적히고 다음 시작에 그대로 복원된다.
    /// `NetWifi`(연결 방식)만으로는 카트리지를 꽂거나 무선을 켜지 않는다.
    pub fn net_plan(&self) -> NetPlan {
        // 슬롯 어디든(Env 기록의 8 칸) 유선 159·무선 168 중 먼저 나온 슬롯 하나가 합친 카트리지 (2026-12-20). 값은 동작을 가르지 않고 다시 쓸 때만 그대로 둔다
        let mut it = (0..self.cart_special.len()).filter_map(|n| {
            let k = self.cart_special[n].map(|v| msx_core::spcat::kind_from_setting(i32::from(v)))?;
            (k == NET_ETH_KIND || k == NET_WIFI_KIND).then_some((n, k))
        });
        let first = it.next();
        let mut cand = [-1i16; crate::envrec::SLOTS];
        for n in 0..self.cart_special.len().min(cand.len()) {
            let k = self.cart_special[n].map(|v| msx_core::spcat::kind_from_setting(i32::from(v)));
            if let Some(k) = k.filter(|&k| k == NET_ETH_KIND || k == NET_WIFI_KIND) {
                cand[n] = k as i16;
            }
        }
        NetPlan {
            cand,
            slot: first.map(|(n, _)| n),
            kind: first.map_or(NET_ETH_KIND, |(_, k)| k),
            wired_on: self.net_wired_on == Some(true),
            wifi_on: self.net_wifi_on == Some(true),
            dropped: it.next().is_some(),
        }
    }

    /// 접속할 공유기 이름 (`NetSSID`, 1~32 바이트)
    pub fn net_ssid(&self) -> Option<&str> {
        (self.net_ssid_len > 0)
            .then(|| core::str::from_utf8(&self.net_ssid[..self.net_ssid_len]).unwrap_or(""))
    }

    /// 접속할 공유기 암호 (`NetPass`, 1~63 바이트)
    pub fn net_pass(&self) -> Option<&str> {
        (self.net_pass_len > 0)
            .then(|| core::str::from_utf8(&self.net_pass[..self.net_pass_len]).unwrap_or(""))
    }

    /// 공유기 이름을 넣는다(줄 끝까지, 앞뒤 공백도 이름의 일부 — 9.0.23 `NetSSID`). 비었거나 32 바이트를 넘으면 `false`(그대로 둠)
    pub fn set_net_ssid(&mut self, s: &str) -> bool {
        let s = s.trim_end_matches(['\r', '\n']);
        if s.is_empty() || s.len() > 32 {
            return false;
        }
        self.net_ssid[..s.len()].copy_from_slice(s.as_bytes());
        self.net_ssid_len = s.len();
        true
    }

    /// 공유기 암호를 넣는다(WPA2: 8~63 바이트가 아니면 `false`, 그대로 둠)
    pub fn set_net_pass(&mut self, s: &str) -> bool {
        let s = s.trim_end_matches(['\r', '\n']);
        if s.len() < 8 || s.len() > 63 {
            return false;
        }
        self.net_pass[..s.len()].copy_from_slice(s.as_bytes());
        self.net_pass_len = s.len();
        true
    }

    /// 저장한 네트워크 목록. 지금 쓰는 것(`NetSSID`)이 목록에 없으면 맨 앞에 끼워 보인다 (9.0.23: 예전 설정 파일의 한 개를 목록으로)
    pub fn saved_nets(&self) -> crate::netsaved::SavedNets {
        let mut l = self.net_saved;
        if let (Some(s), Some(p)) = (self.net_ssid(), self.net_pass())
            && l.pass_of(s).is_none()
        {
            l.add(s, p);
        }
        l
    }

    /// 무선 카드가 둘 이상인 PC 의 부팅 때: `id` 카드의 설정이 이름 없는 키(`NetSSID`·`NetPass`·`NetBootWait`·`NetWifi*`)에 오게 한다.
    /// 그 키의 주인(`NetCard`, 없으면 `default` — 예전 설정 파일은 기본 카드의 것)이 다른 카드면 지금 값을 그 카드 칸에 넣어 두고 `id` 의 칸을 꺼내 온다.
    /// 칸이 없는 새 카드는 지금 값을 그대로 물려받되 DHCP 기록만 비운다. 바꿨으면 `true`
    pub fn use_wifi_card(&mut self, id: crate::wificard::CardId, default: crate::wificard::CardId) -> bool {
        let owner = self.net_card.unwrap_or(default);
        self.net_card = Some(id);
        if owner == id {
            return false;
        }
        let now = self.card_set_now(owner);
        let mine = self
            .net_card_sets
            .iter_mut()
            .find(|c| c.is_some_and(|c| c.id == id))
            .and_then(Option::take);
        self.put_card_set(now);
        match mine {
            Some(m) => self.apply_card_set(&m),
            None => self.net_w_lease = None,
        }
        true
    }

    /// 지금 이름 없는 키의 값을 카드 `id` 의 칸으로
    fn card_set_now(&self, id: crate::wificard::CardId) -> crate::wificard::CardSet {
        let mut c = crate::wificard::CardSet::new(id);
        c.set_ssid(self.net_ssid().unwrap_or(""));
        c.set_pass(self.net_pass().unwrap_or(""));
        (c.wait, c.manual, c.ip, c.mask, c.gw, c.dns, c.lease) =
            (self.net_boot_wait, self.net_w_manual, self.net_w_ip, self.net_w_mask, self.net_w_gw, self.net_w_dns, self.net_w_lease);
        c
    }

    /// 카드 칸을 이름 없는 키로
    fn apply_card_set(&mut self, c: &crate::wificard::CardSet) {
        (self.net_ssid_len, self.net_pass_len) = (0, 0);
        self.set_net_ssid(c.ssid());
        self.set_net_pass(c.pass());
        (self.net_boot_wait, self.net_w_manual, self.net_w_ip, self.net_w_mask, self.net_w_gw, self.net_w_dns, self.net_w_lease) =
            (c.wait, c.manual, c.ip, c.mask, c.gw, c.dns, c.lease);
    }

    /// 카드 칸을 둔다: 같은 카드 칸 → 빈 칸 → 가장 오래된 칸(맨 앞)을 버리고 맨 뒤
    fn put_card_set(&mut self, c: crate::wificard::CardSet) {
        let sets = &mut self.net_card_sets;
        if let Some(i) = sets.iter().position(|x| x.is_some_and(|x| x.id == c.id)).or_else(|| sets.iter().position(Option::is_none)) {
            sets[i] = Some(c);
        } else {
            sets.rotate_left(1);
            sets[crate::wificard::MAX_SETS - 1] = Some(c);
        }
    }

    /// 설정 파일의 `NetCd<n>…` 한 줄 (`t` = 꼬리 글자, 0 = 머리 줄 `카드,기다림,수동,IP,마스크,게이트웨이,DNS` — 빈 칸 `-`)
    fn card_set_field(&mut self, i: usize, t: u8, v: &str) {
        let c = self.net_card_sets[i].get_or_insert(crate::wificard::CardSet::new(crate::wificard::CardId::default()));
        match t {
            b'S' => c.set_ssid(v),
            b'P' => c.set_pass(v),
            b'L' => c.lease = Lease::parse(v),
            _ => {
                let mut it = v.trim().split(',').map(str::trim);
                let Some(id) = it.next().and_then(crate::wificard::CardId::parse) else {
                    self.net_card_sets[i] = None;
                    return;
                };
                c.id = id;
                c.wait = it.next().and_then(|x| x.parse::<u8>().ok()).map(|x| x.min(60));
                c.manual = match it.next() {
                    Some("1") => Some(true),
                    Some("0") => Some(false),
                    _ => None,
                };
                for f in [&mut c.ip, &mut c.mask, &mut c.gw, &mut c.dns] {
                    *f = it.next().and_then(parse_ip);
                }
            }
        }
    }

    /// 이 PC(지문)에 고른 카드
    pub fn wifi_card_of_pc(&self, pc: [u8; 8]) -> Option<crate::wificard::CardId> {
        self.net_card_pc.iter().rev().flatten().find(|x| x.0 == pc).map(|x| x.1)
    }

    /// 이 PC 에 고른 카드를 기억한다 (같은 PC 줄은 바꿈, 넘치면 가장 오래된 PC 를 버림)
    pub fn set_wifi_card_of_pc(&mut self, pc: [u8; 8], id: crate::wificard::CardId) {
        let l = &mut self.net_card_pc;
        if let Some(i) = l.iter().position(|x| x.is_some_and(|x| x.0 == pc)) {
            l[i] = None;
        }
        let mut k = 0;
        for i in 0..l.len() {
            if let Some(x) = l[i] {
                l[k] = Some(x);
                k += 1;
            }
        }
        if k == l.len() {
            l.rotate_left(1);
            k -= 1;
        }
        l[k] = Some((pc, id));
        for x in l[k + 1..].iter_mut() {
            *x = None;
        }
    }

    /// 무선 카드 키들을 쓴다 (`NetCard`·`NetCd<n>`·`NetCardPc<n>`)
    fn write_cards(&self, w: &mut Out<'_>) -> Option<()> {
        if let Some(id) = self.net_card {
            w.s("NetCard=")?.s(id.text().as_str())?.s("\r\n")?;
        }
        for (i, c) in self.net_card_sets.iter().enumerate() {
            // 머리 줄 없이 이름·암호 줄만 있던 칸(카드를 모름)은 버림
            let Some(c) = c.filter(|c| c.id != crate::wificard::CardId::default()) else { continue };
            let n = [b'0' + i as u8];
            let n = core::str::from_utf8(&n).unwrap_or("0");
            w.s("NetCd")?.s(n)?.s("=")?.s(c.id.text().as_str())?.s(",")?;
            match c.wait {
                Some(x) => w.num(x)?,
                None => w.s("-")?,
            };
            w.s(match c.manual {
                Some(true) => ",1",
                Some(false) => ",0",
                None => ",-",
            })?;
            for a in [c.ip, c.mask, c.gw, c.dns] {
                w.s(",")?;
                match a {
                    Some(a) => w.ip(a)?,
                    None => w.s("-")?,
                };
            }
            w.s("\r\n")?;
            if c.ssid_len > 0 {
                w.s("NetCd")?.s(n)?.s("S=")?.s(c.ssid())?.s("\r\n")?;
            }
            if c.pass_len > 0 {
                w.s("NetCd")?.s(n)?.s("P=")?.s(c.pass())?.s("\r\n")?;
            }
            if let Some(l) = c.lease {
                w.s("NetCd")?.s(n)?.s("L=")?.ip(l.ip)?.s(",")?.ip(l.mask)?.s(",")?.ip(l.gw)?;
                w.s(",")?.ip(l.dns)?.s(",")?.num32(l.until)?.s("\r\n")?;
            }
        }
        for (i, x) in self.net_card_pc.iter().enumerate() {
            let Some((pc, id)) = x else { continue };
            let n = [b'0' + i as u8];
            w.s("NetCardPc")?.s(core::str::from_utf8(&n).unwrap_or("0"))?.s("=")?;
            for b in pc {
                w.hex(*b)?;
            }
            w.s(",")?.s(id.text().as_str())?.s("\r\n")?;
        }
        Some(())
    }

    /// 접속한 공유기를 목록 맨 앞에 넣고 다음 부팅에 붙을 곳으로
    pub fn remember_net(&mut self, ssid: &str, pass: &str) {
        let mut l = self.saved_nets();
        if l.add(ssid, pass) {
            self.net_saved = l;
            self.set_net_ssid(ssid);
            self.set_net_pass(pass);
        }
    }

    /// 저장 목록을 바꾼다 (지우기). 지금 쓰던 것이 빠졌으면 맨 앞의 것으로(없으면 비움) — 그때 `true`
    pub fn set_saved_nets(&mut self, l: crate::netsaved::SavedNets) -> bool {
        self.net_saved = l;
        let gone = self.net_ssid().is_some_and(|s| l.pass_of(s).is_none());
        if gone {
            (self.net_ssid_len, self.net_pass_len) = (0, 0);
            if let Some(e) = l.get(0) {
                self.set_net_ssid(e.ssid());
                self.set_net_pass(e.pass());
            }
        }
        gone
    }

    /// 파일 내용을 읽는다(UTF-8 이 아닌 줄은 건너뜀).
    pub fn parse(text: &[u8]) -> Self {
        let mut s = Self::new();
        let mut sc_new_seen = false; // 9.0.23 `sc_new_seen`: 이 파일에서 `Shortcuts2` 를 읽었나
        let t = text.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(text);
        for raw in t.split(|&b| b == b'\n') {
            let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
            if let Some((k, v)) = key_value(raw) {
                s.apply_line(k, v, &mut sc_new_seen);
            }
        }
        s.unshare_wired_addr();
        s
    }

    /// 유선·무선이 주소를 같이 쓰던 때의 값이 남아 **두 랜카드의 수동 주소가 똑같으면** 유선은 자동(DHCP)으로 되돌린다.
    /// 같은 주소를 두 랜카드가 쓸 수는 없고, 남은 값은 무선에서 적은 것이다 (마스터님 2026-12-08)
    fn unshare_wired_addr(&mut self) {
        if self.net_manual == Some(true)
            && self.net_w_manual == Some(true)
            && self.net_ip.is_some()
            && self.net_ip == self.net_w_ip
        {
            self.net_manual = Some(false);
            (self.net_ip, self.net_gw, self.net_dns) = (None, None, None);
        }
    }

    /// 키 하나를 넣는다. R 이 아는 키면 `true` (모르는 키의 줄은 저장할 때 그대로 남김 — [`keep_lines`])
    fn apply_line(&mut self, k: &str, v: &str, sc_new_seen: &mut bool) -> bool {
        let s = self;
        if s.input.parse_key(k, v) || s.video.parse_key(k, v) || s.midi.parse_key(k, v) {
            return true;
        }
        match k {
            "Machine" => {
                s.set_machine_at(0, v);
            }
            "Machine2" | "Machine0" => {
                // 9.0.23 기종 상태 저장 2(`Machine2`)·둘 다 끔(`Machine0`) 때의 기종 — 어느 것을 쓸지는 `Resume`·`Resume2` 가 정함([`Settings::machine`])
                s.set_machine_at(if k == "Machine2" { 1 } else { 2 }, v);
            }
            "Resume" => s.resume[0] = Some(clong(v) != 0),
            "Resume2" => s.resume[1] = Some(clong(v) != 0),
            // 9.0.23 OPT_RANGE 0~2 (밖이면 0 = 끔)
            "MousePort" => {
                s.mouse_port = Some(match crange(v, 0, 2, 0) {
                    1 => 0,
                    2 => 1,
                    _ => -1,
                })
            }
            // 진단 키 (시험판 전용 — 제품판은 읽지 않는다)
            "ResetAfterInsert" => s.reset_after_insert = Some(clong(v) != 0),
            "DiskResetAfterInsert" => s.disk_reset_after_insert = Some(clong(v) != 0),
            "VdpCmdTiming" => s.vdp_cmd_timing = Some(clong(v) != 0),
            "ShotFull" => s.shot_full = Some(clong(v) != 0),
            "V9968Fast" => s.v9968_fast = Some(clong(v) != 0),
            "VidOverlay" => {} // 없앤 설정(2026-12-22, 겹침은 OPEN P4 = 16 만): 옛 ini 줄은 조용히 버림
            "VidSharp" => s.vid_sharp = Some(clong(v) != 0),
            "SpriteHide" => s.sprite_hide = Some(clong(v) != 0),
            "DiskAccel" => s.disk_accel = Some(clong(v) != 0),
            "BootCtrl" => s.boot_ctrl = Some(clong(v) != 0),
            "AutoCtrl" => s.auto_ctrl = Some(clong(v) != 0),
            "SpriteNoLimit" => s.sprite_nolimit = Some(clong(v) != 0),
            "HideIcons" => s.hide_icons = Some(clong(v) != 0),
            "Stereo" => s.stereo = Some(clong(v) != 0),
            "MouseMenu" => s.mouse_menu = Some(clong(v) != 0),
            "CamMirror" => s.cam_mirror = Some(clong(v) != 0),
            "CamBright" => s.cam_bright = Some(clong(v).clamp(-5, 5) as i8),
            "CamContrast" => s.cam_contrast = Some(clong(v).clamp(-5, 5) as i8),
            k if k.starts_with("Recent") => {
                s.recent.load_key(&k[6..], v);
            }
            "VideoOut" => s.video_out = int(v).filter(|x| (0..16).contains(x)).map(|x| x as u8),
            // 9.0.23: 틀린 배열 번호는 0(한국)
            "KeyLayout" => {
                s.key_layout = Some(
                    int(v)
                        .filter(|x| (0..i64::from(KL_COUNT)).contains(x))
                        .unwrap_or(0) as u8,
                )
            }
            "VdpKind" => s.vdp_kind = int(v).map(|x| if (0..=2).contains(&x) { x as u8 } else { 0 }),
            "AudioOut" => {
                s.audio_out = int(v).map(|x| if (0..=4).contains(&x) { x as u8 } else { 0 }) // 4 = USB 소리 장치 (R)
            }
            "FirmwareSwitch" => s.fw_switch = Some(clong(v) != 0),
            "WifiDrvTest" => s.wifi_drv_test = Some(clong(v) != 0),
            "Mp4Fast" => s.mp4_fast = Some(clong(v) != 0),
            "Mp4SkipNonRef" => s.mp4_skip_nonref = Some(clong(v) != 0),
            // 9.0.23 fe.c 10202: `ini_old_syn` = 0~3 그대로(밖이면 FM), 방식 `midi_synth` = 3 → MT-32, 2 → SoundFont, 그 밖(0·1·4·밖) → FM.
            // `MidiOutMode` 가 없을 때 기계를 둘지는 `ini_old_syn` 이 0 인가로 정함(`MidiCfg::old_synth`)
            "MidiSynth" => {
                let x = clong(v);
                s.midi_synth = Some(match x {
                    3 => 3,
                    2 => 2,
                    _ => 1,
                });
                s.midi.old_synth = Some(if (0..=3).contains(&x) { x as u8 } else { 1 });
            }
            "SoundFont" => {
                s.set_sound_font(v);
            }
            "KeyViewDef" => {
                // 칸보다 길거나 UTF-8 이 아니면 버림
                let v = v.trim();
                s.kv_len = if v.len() <= KV_MAX { v.len() } else { 0 };
                s.kv_def[..s.kv_len].copy_from_slice(&v.as_bytes()[..s.kv_len]);
            }
            "GsSoundFont" => {
                s.set_gs_sound_font(v);
            }
            // 9.0.23 fe.c 10208: `Sc55Set` 0~2 (밖이면 0). 3 = SC-88 · 4 = SC-88Pro · 5 = SC-8850 · 6 = SC-8820 · 7 = SC-880 · 8 = SK-88Pro · 9 = XPGS · 10 = SC-155 · 11 = SC-55ST · 12 = SC-B55 · 13 = SCC-1A · 14 = JV-1080 · 15 = XV-3080 · 16 = MV-30 (이 프로그램에서 더함)
            "Sc55Set" => {
                s.sc55_set = Some(if (0..=16).contains(&clong(v)) {
                    clong(v) as u8
                } else {
                    0
                })
            }
            // 9.0.23 설정 표: `MidiIn`·`MidiFxOn`·`Mt32Real` 은 OPT_BOOL, `MidiInPort` 0~2·`MidiRev`·`MidiCho`·`MidiLen` 0~200·`Mt32Reverb` 0~4 는 OPT_CLAMP
            "MidiIn" => s.midi_in = Some(clong(v) != 0),
            "MidiInPort" => s.midi_in_port = Some(clong(v).clamp(0, 2) as u8),
            "MidiFxOn" => s.midi_fx_on = Some(clong(v) != 0),
            "MidiRev" => s.midi_rev = Some(clong(v).clamp(0, 200) as u8),
            "MidiCho" => s.midi_cho = Some(clong(v).clamp(0, 200) as u8),
            "MidiLen" => s.midi_len = Some(clong(v).clamp(0, 200) as u8),
            "Mt32Real" => s.mt32_real = Some(clong(v) != 0),
            "Mt32Reverb" => s.mt32_reverb = Some(clong(v).clamp(0, 4) as u8),
            "MtCtlRom" => {
                put_name(&mut s.mt_ctl, &mut s.mt_ctl_len, v);
            }
            "MtPcmRom" => {
                put_name(&mut s.mt_pcm, &mut s.mt_pcm_len, v);
            }
            "PrnMode" => s.prn_mode = Some(crange(v, 0, 2, 0) as u8), // 9.0.23 OPT_RANGE 0~2, 밖이면 0
            "PrnView" => s.prn_view = Some(crange(v, 0, 63, 0) as u8),
            "PrnPreview" => s.prn_preview = Some(crange(v, 0, 2, 1) as u8), // 9.0.23 OPT_RANGE 0~2 (기본 1), 밖이면 1
            "NetManual" => s.net_manual = int(v).map(|x| x != 0),
            "NetIP" => s.net_ip = parse_ip(v),
            "NetMask" => s.net_mask = parse_ip(v),
            "NetGW" => s.net_gw = parse_ip(v),
            "NetDNS" => s.net_dns = parse_ip(v),
            "NetWifiManual" => s.net_w_manual = int(v).map(|x| x != 0),
            "NetWifiIP" => s.net_w_ip = parse_ip(v),
            "NetLease" => s.net_lease = Lease::parse(v),
            "NetWifiLease" => s.net_w_lease = Lease::parse(v),
            "NetWifiMask" => s.net_w_mask = parse_ip(v),
            "NetWifiGW" => s.net_w_gw = parse_ip(v),
            "NetWifiDNS" => s.net_w_dns = parse_ip(v),
            "NetBootWait" => s.net_boot_wait = Some(clong(v).clamp(0, 60) as u8),
            "NetWifi" => s.net_wifi = int(v).map(|x| x != 0),
            "NetWiredOn" => s.net_wired_on = Some(clong(v) != 0),
            "NetWifiOn" => s.net_wifi_on = Some(clong(v) != 0),
            "NetWifiMem" => s.net_wifi_mem = Some(clong(v) != 0),
            "HdResetInsert" => s.hd_reset_insert = Some(clong(v) != 0),
            "HdResetEject" => s.hd_reset_eject = Some(clong(v) != 0),
            "VhdResetInsert" => s.vhd_reset_insert = Some(clong(v) != 0),
            "NetSSID" => {
                s.set_net_ssid(v);
            }
            "NetPass" => {
                s.set_net_pass(v);
            }
            "NetCard" => s.net_card = crate::wificard::CardId::parse(v),
            k if crate::wificard::set_key(k).is_some() => {
                if let Some((i, t)) = crate::wificard::set_key(k) {
                    s.card_set_field(i, t, v);
                }
            }
            k if crate::wificard::pc_key(k).is_some() => {
                if let Some(i) = crate::wificard::pc_key(k) {
                    s.net_card_pc[i] = crate::wificard::parse_pc(v);
                }
            }
            k if saved_key(k).is_some() => {
                if let Some((i, pass)) = saved_key(k) {
                    s.net_saved.set_field(i, pass, v);
                }
            }
            "NtpOn" => s.ntp_on = Some(clong(v) != 0),
            "NtpTz" => s.ntp_tz = Some(clong(v).clamp(-720, 840) as i16),
            "NtpServer" => s.ntp_server = Some(clong(v).clamp(0, 6) as u8),
            "SwFMTowns" => s.fm_towns = Some(crange(v, 0, 2, 0) as u8),
            k if SW_KEYS.contains(&k) => {
                if let Some(i) = SW_KEYS.iter().position(|&q| q == k) {
                    s.snd_sw[i] = Some(crange(v, 0, 2, 0) as u8);
                }
            }
            k if k.len() == 7
                && k.starts_with("SndEnv")
                && (b'1'..=b'8').contains(&k.as_bytes()[6]) =>
            {
                s.snd_env[usize::from(k.as_bytes()[6] - b'1')] = SndEnv::parse(v.trim_end());
            }
            "MutePSG2" => s.mute_psg2 = Some(clong(v) != 0),
            "SpeakerFix" => s.spk_fix = Some(clong(v).clamp(0, 2) as u8),
            "OpllEngine" => s.opll_engine = Some(crange(v, 0, 1, 0) as u8),
            "AudioEngine" => s.audio_engine = Some(crange(v, 0, 0, 0) as u8),
            // 9.0.23 은 `Cart<n>Special`·`SlotExpand` 를 읽기만 한다(부팅 때 기종별 기록 `Env<n>` 이 덮어씀 — [`Settings::apply_env`]) — 쓰지도 않음
            k if k.len() == 12
                && k.starts_with("Cart")
                && k.ends_with("Special")
                && (b'1'..=b'8').contains(&k.as_bytes()[4]) =>
            {
                s.apply_special(
                    usize::from(k.as_bytes()[4] - b'1'),
                    int(v).map(migrate_old_r_special),
                );
            }
            k if s.exp.parse_line(k, v) => {}
            "SlotExpand" => s.slot_expand = Some(crange(v, 0, 3, 0) as u8),
            "NextorPatch" => s.nextor_patch = Some(crange(v, 0, 7, 0) as u8),
            "VfatLfn" => s.vfat_lfn = Some(clong(v) != 0),
            k if k.len() == 7
                && k.starts_with("VhdDir")
                && (b'1'..=b'6').contains(&k.as_bytes()[6]) =>
            {
                s.set_vhd_dir(usize::from(k.as_bytes()[6] - b'1'), v.trim_end());
            }
            k if k.len() == 8
                && k.starts_with("VhdSize")
                && (b'1'..=b'6').contains(&k.as_bytes()[7]) =>
            {
                // 9.0.23 vhd_load_key: `MB[,형식]` — 용량 1~4095 밖은 32, 형식 0~3 밖은 0 (자동)
                let (mb, kd) = match v.split_once(',') {
                    Some((a, b)) => (int(a), int(b)),
                    None => (int(v), None),
                };
                let mb = mb.filter(|x| (1..=4095).contains(x)).unwrap_or(32) as u16;
                let kd = kd.filter(|x| (0..=3).contains(x)).unwrap_or(0) as u8;
                s.vhd_size[usize::from(k.as_bytes()[7] - b'1')] = (mb, kd);
            }
            "KeyRemap" => s.key_remap = Some(parse_remap(v.trim())),
            "Shortcuts2" => {
                // 9.0.23 `sc_load`: 기본 표에서 다시 시작해 읽고(`sc_load_n` → `sc_migrate`), 틀린 글이면 기본 표
                *sc_new_seen = true;
                let mut sc = crate::shortcuts::Shortcuts::new();
                s.shortcuts = sc.load_hex(v.trim()).then_some(sc);
            }
            // 3.2.8 까지의 옛 키 (9.0.23 `sc_load_old`): 앞에서 `Shortcuts2` 를 읽었으면 무시
            "Shortcuts" if !*sc_new_seen => {
                let mut sc = s.shortcuts.unwrap_or_default();
                if sc.load_old(v.trim()) {
                    s.shortcuts = Some(sc);
                }
            }
            "ShortcutsVer" => s.sc_ver = Some(clong(v) as i32),
            "Language" => s.language = Some(crate::lang::from_code(v)),
            "Font" => s.font = crate::font::FontPref::parse(v),
            "Volume" => s.volume = Some(pct(v)),
            "Mute" => s.mute = Some(int(v).unwrap_or(0) != 0),
            // 아는 키지만 할 일 없음 (`Shortcuts2` 뒤의 옛 키)
            "Shortcuts" => {}
            k if k.starts_with("LineMix.") => {
                let Some((name, ord)) = k[8..].split_once('.') else { return false };
                let (Some(kind), Ok(ord)) = (KINDS.iter().position(|&n| n == name), ord.parse::<u8>()) else { return false };
                for item in v.split(',') {
                    let Some((row, val)) = item.trim().split_once(':') else { continue };
                    let (val, off) = val.strip_suffix('x').map_or((val, false), |x| (x, true));
                    let (Ok(row), Ok(vol)) = (row.parse::<usize>(), val.parse::<u8>()) else { continue };
                    s.linemix.set_row(kind as u8, ord, row, vol.min(100), off);
                }
            }
            k if k.starts_with("Balance") => {
                // 채널 좌우 팬 (9.0.23 `Balance<키>`): −100~100 으로 자름, 팬이 안 되는 채널·모르는 키는 무시.
                // 3.6.x 이름 `BalanceSFG` 도 OPP 로 (9.0.23 `mix_key_is` 를 Mix·Mute 와 같이 씀)
                let rest = if &k[7..] == "SFG" { "OPP" } else { &k[7..] };
                if let Some(i) = Ch::ALL
                    .iter()
                    .position(|c| c.key() == rest)
                    .filter(|&i| Ch::ALL[i].pan_ok())
                {
                    s.mix_pan[i] = Some(int(v).unwrap_or(0).clamp(-100, 100) as i8);
                }
            }
            k => {
                let (mute, rest) = match (k.strip_prefix("Mix"), k.strip_prefix("Mute")) {
                    (Some(r), _) => (false, r),
                    (_, Some(r)) => (true, r),
                    _ => return false,
                };
                let rest = if rest == "SFG" { "OPP" } else { rest }; // 3.6.x 이름
                if let Some(i) = Ch::ALL.iter().position(|c| c.key() == rest) {
                    if mute {
                        s.mix_mute[i] = Some(int(v).unwrap_or(0) != 0);
                    } else {
                        s.mix[i] = Some(pct(v));
                    }
                } else {
                    return false;
                }
            }
        }
        true
    }

    /// 9.0.23 `settings_flush` 의 기종 이름 줄: 지금 저장 모드의 칸은 지금 기종, 나머지는 파일에 있던 값 그대로
    fn machine_lines(&self, w: &mut Out<'_>) -> Option<()> {
        for (i, key) in ["Machine=", "Machine2=", "Machine0="]
            .into_iter()
            .enumerate()
        {
            if let Some(m) = self.machine_at(i) {
                w.s(key)?.s(m)?.s("\r\n")?;
            }
        }
        Some(())
    }

    /// 켤 때 설정 파일을 읽은 뒤의 단축키 손질 (9.0.23 `fe_restore`: 설정 파일이 있을 때만 — 없으면 이것도 안 함):
    /// 단축키 글 파일 `Keyboard Config\X86MSX.shortcuts` 가 있으면 그것을 따르고(`sc_file_load`), `ShortcutsVer` 에 따라 한 번씩 옮긴다
    /// (`sc_force_vol` … `sc_apply_5282`). 표가 기본과 다르거나 원래 있었으면 `shortcuts` 에, 판은 `sc_ver` 에 넣는다.
    /// 돌려줌 = 바뀐 것이 있음(9.0.23 `settings_changed` — 부르는 쪽이 저장하게)
    pub fn shortcuts_boot(&mut self, file: Option<&[u8]>) -> bool {
        let mut sc = self.shortcuts.unwrap_or_default();
        let before = (self.shortcuts, self.sc_ver);
        if let Some(f) = file.filter(|f| !f.is_empty()) {
            sc.load_file(f);
        }
        let ver = sc.apply_versions(self.sc_ver.unwrap_or(0));
        if self.shortcuts.is_some() || sc != crate::shortcuts::Shortcuts::new() {
            self.shortcuts = Some(sc);
        }
        self.sc_ver = Some(ver);
        (self.shortcuts, self.sc_ver) != before
    }

    /// 파일 내용을 `out` 에 쓰고 길이를 돌려준다(CRLF — 메모장으로 고쳐도 되게). 자리가 모자라면 `None`.
    /// 없는 설정(`None`)은 줄을 안 쓴다.
    pub fn write(&self, out: &mut [u8]) -> Option<usize> {
        self.write_with(None, out)
    }

    /// [`Settings::write`] 에 기종별 기록(`Env<n>`·`EnvV<n>`·`Cmos<n>`·`Rs2…`)을 더해 쓴다 (9.0.23 `settings_flush` — 최근 파일 앞)
    pub fn write_with(
        &self,
        env: Option<&crate::envrec::EnvStore>,
        out: &mut [u8],
    ) -> Option<usize> {
        let mut w = Out { b: out, n: 0 };
        w.s("; X86MSX R settings (written automatically when a setting changes)\r\n[State]\r\n")?;
        // 기종 상태 저장 스위치와 마지막 기종 (9.0.23 `Resume`·`Resume2`·`Machine`·`Machine2`·`Machine0`)
        let (r1, r2) = self.resume_flags();
        w.s(if r1 { "Resume=1\r\n" } else { "Resume=0\r\n" })?
            .s(if r2 { "Resume2=1\r\n" } else { "Resume2=0\r\n" })?;
        self.machine_lines(&mut w)?;
        if let Some(p) = self.mouse_port {
            w.s(match p {
                -1 => "MousePort=0\r\n",
                0 => "MousePort=1\r\n",
                _ => "MousePort=2\r\n",
            })?;
        }
        self.input.lines(|k, v| {
            w.s(k)?.s("=")?.s(v)?.s("\r\n")?;
            Some(())
        })?;
        self.video.lines(|k, v| {
            w.s(k)?.s("=")?.s(v)?.s("\r\n")?;
            Some(())
        })?;
        self.midi.lines(|k, v| {
            w.s(k)?.s("=")?.s(v)?.s("\r\n")?;
            Some(())
        })?;
        if let Some(v) = self.video_out {
            w.s("VideoOut=")?.num(v)?.s("\r\n")?;
        }
        if let Some(k) = self.key_layout {
            w.s("KeyLayout=")?.num(k)?.s("\r\n")?;
        }
        if let Some(r) = &self.key_remap {
            w.s("KeyRemap=")?;
            for (k, &c) in r.iter().enumerate() {
                if c != 0 {
                    w.hex(k as u8)?.hex(c)?;
                }
            }
            w.s("\r\n")?;
        }
        if let Some(sc) = &self.shortcuts {
            let mut hx = [0u8; crate::shortcuts::HEX_LEN];
            let n = sc.to_hex(&mut hx);
            w.s("Shortcuts2=")?
                .s(core::str::from_utf8(&hx[..n]).unwrap_or(""))?
                .s("\r\n")?;
        }
        if let Some(v) = self.sc_ver {
            w.s("ShortcutsVer=")?
                .s(if v < 0 { "-" } else { "" })?
                .num32(v.unsigned_abs())?
                .s("\r\n")?;
        }
        if let Some(l) = self.language {
            w.s("Language=")?.s(crate::lang::code(l))?.s("\r\n")?;
        }
        if let Some(f) = self.font.ini_value() {
            w.s("Font=")?.s(f)?.s("\r\n")?;
        }
        if let Some(k) = self.vdp_kind {
            w.s("VdpKind=")?.num(k)?.s("\r\n")?;
        }
        if let Some(a) = self.audio_out {
            w.s("AudioOut=")?.num(a)?.s("\r\n")?;
        }
        if let Some(h) = self.fw_switch {
            w.s(if h {
                "FirmwareSwitch=1\r\n"
            } else {
                "FirmwareSwitch=0\r\n"
            })?;
        }
        if let Some(h) = self.wifi_drv_test {
            w.s(if h { "WifiDrvTest=1\r\n" } else { "WifiDrvTest=0\r\n" })?;
        }
        if let Some(h) = self.mp4_fast {
            w.s(if h { "Mp4Fast=1\r\n" } else { "Mp4Fast=0\r\n" })?;
        }
        if let Some(h) = self.mp4_skip_nonref {
            w.s(if h {
                "Mp4SkipNonRef=1\r\n"
            } else {
                "Mp4SkipNonRef=0\r\n"
            })?;
        }
        if let Some(p) = self.prn_mode {
            w.s("PrnMode=")?.num(p)?.s("\r\n")?;
        }
        if let Some(p) = self.prn_view {
            w.s("PrnView=")?.num(p)?.s("\r\n")?;
        }
        if let Some(p) = self.prn_preview {
            w.s("PrnPreview=")?.num(p)?.s("\r\n")?;
        }
        if let Some(p) = self.midi_synth {
            w.s("MidiSynth=")?.num(p)?.s("\r\n")?;
        }
        if let Some(f) = self.sound_font() {
            w.s("SoundFont=")?.s(f)?.s("\r\n")?;
        }
        if self.kv_len > 0 {
            w.s("KeyViewDef=")?.s(self.key_view_list())?.s("\r\n")?;
        }
        if let Some(f) = self.gs_sound_font() {
            w.s("GsSoundFont=")?.s(f)?.s("\r\n")?; // 비었으면 쓰지 않음 = GM 쪽과 같은 파일
        }
        // 9.0.23 `settings_flush`: `MtCtlRom`·`MtPcmRom`(첫 MT-32 기계의 롬 파일) 다음 `Sc55Set`
        let (mt_ctl, mt_pcm) = self.mt_rom();
        if !mt_ctl.is_empty() || !mt_pcm.is_empty() {
            w.s("MtCtlRom=")?.s(mt_ctl)?.s("\r\n")?;
            w.s("MtPcmRom=")?.s(mt_pcm)?.s("\r\n")?;
        }
        if let Some(n) = self.sc55_set {
            w.s("Sc55Set=")?.num(n)?.s("\r\n")?;
        }
        // 9.0.23 설정 표 차례: MidiIn … MidiRev·MidiCho·MidiLen·MidiFxOn·Mt32Real·Mt32Reverb … MidiInPort
        if let Some(h) = self.midi_in {
            w.s(if h { "MidiIn=1\r\n" } else { "MidiIn=0\r\n" })?;
        }
        if let Some(n) = self.midi_rev {
            w.s("MidiRev=")?.num(n)?.s("\r\n")?;
        }
        if let Some(n) = self.midi_cho {
            w.s("MidiCho=")?.num(n)?.s("\r\n")?;
        }
        if let Some(n) = self.midi_len {
            w.s("MidiLen=")?.num(n)?.s("\r\n")?;
        }
        if let Some(h) = self.midi_fx_on {
            w.s(if h {
                "MidiFxOn=1\r\n"
            } else {
                "MidiFxOn=0\r\n"
            })?;
        }
        if let Some(h) = self.mt32_real {
            w.s(if h {
                "Mt32Real=1\r\n"
            } else {
                "Mt32Real=0\r\n"
            })?;
        }
        if let Some(n) = self.mt32_reverb {
            w.s("Mt32Reverb=")?.num(n)?.s("\r\n")?;
        }
        if let Some(n) = self.midi_in_port {
            w.s("MidiInPort=")?.num(n)?.s("\r\n")?;
        }
        // `Cart<n>Special`·`SlotExpand` 는 쓰지 않는다 — 9.0.23 도 안 쓰고, 기종마다 `Env<n>` 에 적는다
        // 확장기 기억은 있는 것만 (쓰지 않던 설정 파일은 그대로)
        if self.exp.keep != 0 {
            w.s("ExpKeep=")?.num(self.exp.keep)?.s("\r\n")?;
        }
        for (k, cells) in self.exp.cells.iter().enumerate() {
            for (n, c) in cells.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
                w.s("ExpCell")?.num(k as u8 + 1)?.s("_")?.num(n as u8)?.s("=")?;
                if c.special != 0 {
                    w.s("*")?.num(c.special)?;
                } else {
                    w.s(c.path())?;
                    if c.mapper != 255 {
                        w.s("|")?.num(c.mapper)?;
                    }
                }
                w.s("\r\n")?;
            }
        }
        // 9.0.23 vhd_save(fe_vhd.inc:1046): 가상 하드 6 칸 모두 늘 `VhdDirN=`(연결 안 한 칸은 빈 값)·`VhdSizeN=용량,형식` 을, 이어서 `NextorPatch=` 를 쓴다 (대조 점검 74번, 마스터님 결정 2-11)
        for i in 0..6 {
            let (mb, kd) = self.vhd_size[i];
            w.s("VhdDir")?
                .num(i as u8 + 1)?
                .s("=")?
                .s(self.vhd_dir(i).unwrap_or(""))?
                .s("\r\n")?;
            w.s("VhdSize")?
                .num(i as u8 + 1)?
                .s("=")?
                .num16(mb)?
                .s(",")?
                .num(kd)?
                .s("\r\n")?;
        }
        w.s("NextorPatch=")?
            .num(self.nextor_patch.unwrap_or(0))?
            .s("\r\n")?;
        if let Some(l) = self.vfat_lfn {
            w.s(if l { "VfatLfn=1\r\n" } else { "VfatLfn=0\r\n" })?;
        }
        if let Some(m) = self.net_manual {
            w.s(if m {
                "NetManual=1\r\n"
            } else {
                "NetManual=0\r\n"
            })?;
        }
        for (k, v) in [
            ("NetIP=", self.net_ip),
            ("NetMask=", self.net_mask),
            ("NetGW=", self.net_gw),
            ("NetDNS=", self.net_dns),
        ] {
            if let Some(a) = v {
                w.s(k)?.ip(a)?.s("\r\n")?;
            }
        }
        if let Some(m) = self.net_w_manual {
            w.s(if m {
                "NetWifiManual=1\r\n"
            } else {
                "NetWifiManual=0\r\n"
            })?;
        }
        for (k, v) in [
            ("NetWifiIP=", self.net_w_ip),
            ("NetWifiMask=", self.net_w_mask),
            ("NetWifiGW=", self.net_w_gw),
            ("NetWifiDNS=", self.net_w_dns),
        ] {
            if let Some(a) = v {
                w.s(k)?.ip(a)?.s("\r\n")?;
            }
        }
        for (k, v) in [
            ("NetLease=", self.net_lease),
            ("NetWifiLease=", self.net_w_lease),
        ] {
            if let Some(l) = v {
                w.s(k)?.ip(l.ip)?.s(",")?.ip(l.mask)?.s(",")?.ip(l.gw)?;
                w.s(",")?.ip(l.dns)?.s(",")?.num32(l.until)?.s("\r\n")?;
            }
        }
        if let Some(b) = self.net_boot_wait {
            w.s("NetBootWait=")?.num(b)?.s("\r\n")?;
        }
        if let Some(o) = self.net_wifi {
            w.s(if o { "NetWifi=1\r\n" } else { "NetWifi=0\r\n" })?;
        }
        for (k, v) in [
            ("NetWiredOn=", self.net_wired_on),
            ("NetWifiOn=", self.net_wifi_on),
            ("NetWifiMem=", self.net_wifi_mem),
        ] {
            if let Some(o) = v {
                w.s(k)?.s(if o { "1\r\n" } else { "0\r\n" })?;
            }
        }
        if let Some(s) = self.net_ssid() {
            w.s("NetSSID=")?.s(s)?.s("\r\n")?;
        }
        if let Some(p) = self.net_pass() {
            w.s("NetPass=")?.s(p)?.s("\r\n")?;
        }
        for (i, e) in self.net_saved.iter().enumerate() {
            let n = [b'0' + i as u8];
            let n = core::str::from_utf8(&n).unwrap_or("0");
            w.s("NetSv")?.s(n)?.s("S=")?.s(e.ssid())?.s("\r\n")?;
            w.s("NetSv")?.s(n)?.s("P=")?.s(e.pass())?.s("\r\n")?;
        }
        self.write_cards(&mut w)?;
        if let Some(o) = self.ntp_on {
            w.s(if o { "NtpOn=1\r\n" } else { "NtpOn=0\r\n" })?;
        }
        for (k, v) in [
            ("HdResetEject=", self.hd_reset_eject),
            ("HdResetInsert=", self.hd_reset_insert),
            ("VhdResetInsert=", self.vhd_reset_insert),
        ] {
            if let Some(o) = v {
                w.s(k)?.s(if o { "1\r\n" } else { "0\r\n" })?;
            }
        }
        if let Some(z) = self.ntp_tz {
            let a = z.unsigned_abs();
            let d = [
                b'-',
                b'0' + (a / 100 % 10) as u8,
                b'0' + (a / 10 % 10) as u8,
                b'0' + (a % 10) as u8,
            ];
            let at = if a >= 100 {
                1
            } else if a >= 10 {
                2
            } else {
                3
            };
            w.s("NtpTz=")?
                .s(if z < 0 { "-" } else { "" })?
                .s(core::str::from_utf8(&d[at..]).ok()?)?
                .s("\r\n")?;
        }
        if let Some(n) = self.ntp_server {
            w.s("NtpServer=")?.num(n)?.s("\r\n")?;
        }
        if let Some(v) = self.fm_towns {
            w.s("SwFMTowns=")?.num(v)?.s("\r\n")?;
        }
        for (k, v) in SW_KEYS.iter().zip(self.snd_sw) {
            if let Some(v) = v {
                w.s(k)?.s("=")?.num(v)?.s("\r\n")?;
            }
        }
        for (i, e) in self.snd_env.iter().enumerate() {
            if !e.name.is_empty() {
                w.s("SndEnv")?.num((i + 1) as u8)?.s("=")?;
                for &d in &e.v {
                    w.num(d)?;
                }
                w.s("|")?.s(e.name.as_str())?.s("\r\n")?;
            }
        }
        if let Some(m) = self.mute_psg2 {
            w.s(if m {
                "MutePSG2=1\r\n"
            } else {
                "MutePSG2=0\r\n"
            })?;
        }
        if let Some(v) = self.spk_fix {
            w.s(match v {
                1 => "SpeakerFix=1\r\n",
                2 => "SpeakerFix=2\r\n",
                _ => "SpeakerFix=0\r\n",
            })?;
        }
        if let Some(v) = self.opll_engine {
            w.s("OpllEngine=")?.num(v)?.s("\r\n")?;
        }
        if let Some(v) = self.audio_engine {
            w.s("AudioEngine=")?.num(v)?.s("\r\n")?;
        }
        if let Some(v) = self.volume {
            w.s("Volume=")?.num(v)?.s("\r\n")?;
        }
        if let Some(m) = self.mute {
            w.s(if m { "Mute=1\r\n" } else { "Mute=0\r\n" })?;
        }
        for (i, c) in Ch::ALL.iter().enumerate() {
            if let Some(v) = self.mix[i] {
                w.s("Mix")?.s(c.key())?.s("=")?.num(v)?.s("\r\n")?;
            }
            if let Some(m) = self.mix_mute[i] {
                w.s("Mute")?
                    .s(c.key())?
                    .s(if m { "=1\r\n" } else { "=0\r\n" })?;
            }
            if let Some(p) = self.mix_pan[i].filter(|_| c.pan_ok()) {
                w.s("Balance")?.s(c.key())?.s("=")?;
                if p < 0 {
                    w.s("-")?;
                }
                w.num(p.unsigned_abs())?.s("\r\n")?;
            }
        }
        for e in self.linemix.entries() {
            w.s("LineMix.")?.s(KINDS[usize::from(e.kind)])?.s(".")?.num(e.ord)?.s("=")?;
            let mut sep = "";
            for row in 0..CFG_ROWS {
                let off = e.off >> row & 1 != 0;
                if e.vol[row] >= 100 && !off {
                    continue;
                }
                w.s(sep)?.num(row as u8)?.s(":")?.num(e.vol[row])?;
                if off {
                    w.s("x")?;
                }
                sep = ",";
            }
            w.s("\r\n")?;
        }
        for (k, v) in [
            ("ResetAfterInsert", self.reset_after_insert),
            ("DiskResetAfterInsert", self.disk_reset_after_insert),
            ("VdpCmdTiming", self.vdp_cmd_timing),
            ("ShotFull", self.shot_full),
            ("V9968Fast", self.v9968_fast),
            ("VidSharp", self.vid_sharp),
            ("SpriteHide", self.sprite_hide),
            ("DiskAccel", self.disk_accel),
            ("BootCtrl", self.boot_ctrl),
            ("AutoCtrl", self.auto_ctrl),
            ("SpriteNoLimit", self.sprite_nolimit),
            ("HideIcons", self.hide_icons),
            ("Stereo", self.stereo),
            ("MouseMenu", self.mouse_menu),
            ("CamMirror", self.cam_mirror),
        ] {
            if let Some(b) = v {
                w.s(k)?.s(if b { "=1\r\n" } else { "=0\r\n" })?;
            }
        }
        for (k, v) in [("CamBright", self.cam_bright), ("CamContrast", self.cam_contrast)] {
            if let Some(n) = v {
                // -5..=5
                let d = [b'0' + (n.unsigned_abs() % 10)];
                w.s(k)?.s(if n < 0 { "=-" } else { "=" })?.b8(&d)?.s("\r\n")?;
            }
        }
        // 기종별 기록 (9.0.23: 최근 파일 바로 앞)
        if let Some(e) = env {
            e.write_lines(&mut |k, v| {
                w.s(k)?.s("=")?;
                w.b8(v)?.s("\r\n")?;
                Some(())
            })?;
        }
        // 최근 파일은 맨 뒤 (9.0.23 `recent_save` — 넘쳐도 앞 설정은 남게)
        self.recent.lines(|k, v| {
            w.s(k)?.s("=")?.s(v)?.s("\r\n")?;
            Some(())
        })?;
        Some(w.n)
    }
}

struct Out<'a> {
    b: &'a mut [u8],
    n: usize,
}

impl Out<'_> {
    fn b8(&mut self, s: &[u8]) -> Option<&mut Self> {
        let e = self.n.checked_add(s.len())?;
        self.b.get_mut(self.n..e)?.copy_from_slice(s);
        self.n = e;
        Some(self)
    }
    fn s(&mut self, s: &str) -> Option<&mut Self> {
        let e = self.n.checked_add(s.len())?;
        self.b.get_mut(self.n..e)?.copy_from_slice(s.as_bytes());
        self.n = e;
        Some(self)
    }
    fn ip(&mut self, a: [u8; 4]) -> Option<&mut Self> {
        for (i, &b) in a.iter().enumerate() {
            if i > 0 {
                self.s(".")?;
            }
            // 앞의 0 을 뺀 십진수
            let d = [b'0' + b / 100, b'0' + b / 10 % 10, b'0' + b % 10];
            let skip = if b >= 100 {
                0
            } else if b >= 10 {
                1
            } else {
                2
            };
            self.s(core::str::from_utf8(&d[skip..]).ok()?)?;
        }
        Some(self)
    }
    fn hex(&mut self, v: u8) -> Option<&mut Self> {
        const H: &[u8; 16] = b"0123456789ABCDEF";
        let d = [H[usize::from(v >> 4)], H[usize::from(v & 15)]];
        self.s(core::str::from_utf8(&d).ok()?)
    }
    fn num32(&mut self, v: u32) -> Option<&mut Self> {
        let mut d = [0u8; 10];
        let mut n = 0;
        let mut x = v;
        loop {
            d[n] = b'0' + (x % 10) as u8;
            n += 1;
            x /= 10;
            if x == 0 {
                break;
            }
        }
        d[..n].reverse();
        self.s(core::str::from_utf8(&d[..n]).ok()?)
    }
    fn num16(&mut self, v: u16) -> Option<&mut Self> {
        self.num32(u32::from(v))
    }
    fn num(&mut self, v: u8) -> Option<&mut Self> {
        let d = [b'0' + v / 100, b'0' + v / 10 % 10, b'0' + v % 10];
        let at = if v >= 100 {
            0
        } else if v >= 10 {
            1
        } else {
            2
        };
        self.s(core::str::from_utf8(&d[at..]).ok()?)
    }
}

