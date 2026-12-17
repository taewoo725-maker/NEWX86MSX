// made in Kim.T.W. 수정일 : 2026-12-17
//! USB 카트리지 메뉴의 순수한 부분(펌웨어·USB 를 모르는 것) — 목록 정리, 경로 만들기, 키 새 누름 찾기. 호스트에서 시험한다.
//! 화면·입력 고리·서비스 요청은 `usbmenu.rs`(UEFI 전용).

use io_svc::dirent::{self, Kind};

/// HID 사용 번호.
pub const K_B: u8 = 0x05;
pub const K_H: u8 = 0x0B;
pub const K_T: u8 = 0x17;
pub const K_ENTER: u8 = 0x28;
pub const K_ESC: u8 = 0x29;
pub const K_BACKSPACE: u8 = 0x2A;
/// Delete (가상 하드 폴더 고르기 창에서 그 드라이브 연결 끊기)
pub const K_DEL: u8 = 0x4C;
/// Tab·Space (HID) — MIDI 파일 고르기의 두 칸 (칸 바꾸기·표시)
pub const K_TAB: u8 = 0x2B;
pub const K_SPACE: u8 = 0x2C;
pub const K_INS: u8 = 0x49;
pub const K_RIGHT: u8 = 0x4F;
pub const K_LEFT: u8 = 0x50;
pub const K_DOWN: u8 = 0x51;
pub const K_UP: u8 = 0x52;

pub const MAX_ENTRIES: usize = 255;
pub const NAMES_BYTES: usize = 16384;
/// 파일 고르기 창이 따로 잡은 자리로 담는 항목 수 (9.0.23 `DIR_MAX`)와 이름 바이트
pub const BIG_ENTRIES: usize = 16384;
pub const BIG_NAMES: usize = BIG_ENTRIES * 48;

/// 큰 목록의 자리 (부르는 쪽이 한 번 잡아 넘김). 칸 수 = 네 조각 가운데 가장 짧은 것
pub struct BigList {
    pub off: &'static mut [u32],
    /// 아래 16 비트 = 이름 길이, 비트 16 = 폴더
    pub meta: &'static mut [u32],
    pub size: &'static mut [u64],
    pub names: &'static mut [u8],
}
/// 경로 최대 길이(바이트) — `io_svc::PATH_MAX` 와 맞춘다.
pub const PATH_MAX: usize = io_svc::PATH_MAX;

/// 키보드 보고(8 바이트: 수식 키·예약·키 6개) 사이에서 **새로 눌린** 키 하나(HID 사용 번호). 없으면 0.
/// 3 이하(오류 코드·없음)는 키가 아니다. 한 보고에 새 키가 둘이면 앞의 것만(나머지는 다음 보고에서 안 새롭다고 보지 않도록 호출 쪽이 `prev` 를 갱신).
pub fn new_press(prev: &[u8; 8], r: &[u8; 8]) -> u8 {
    r[2..]
        .iter()
        .copied()
        .find(|&u| u > 3 && !prev[2..].contains(&u))
        .unwrap_or(0)
}

/// PS/2 세트 1(번역된) 눌림 코드 → 메뉴가 쓰는 HID 사용 번호. 메뉴 키(↑↓←→·Enter·Esc·Backspace)와 이름 찾기에 쓰는 글자·숫자·빈칸·`-`·`.`, 나머지는 0.
/// 뗌 코드(비트 7)와 확장 접두(E0·E1)는 [`ps2_key`] 가 걸러 준다.
pub fn ps2_to_hid(code: u8) -> u8 {
    /// 글자 줄 셋(Q…P, A…L, Z…M)의 HID 번호
    const ROW_Q: [u8; 10] = [0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13];
    const ROW_A: [u8; 9] = [0x04, 0x16, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F];
    const ROW_Z: [u8; 7] = [0x1D, 0x1B, 0x06, 0x19, 0x05, 0x11, 0x10];
    match code {
        0x01 => K_ESC,
        0x0E => K_BACKSPACE,
        0x0F => K_TAB, // 2026-12-13 실기: 노트북 자판(PS/2)의 Tab 이 버려져 MIDI 고르기 칸을 못 바꿨음
        0x1C => K_ENTER,
        0x02..=0x0B => 0x1E + (code - 0x02), // 1 … 9, 0
        0x0C => 0x2D,                        // -
        0x10..=0x19 => ROW_Q[usize::from(code - 0x10)],
        0x1E..=0x26 => ROW_A[usize::from(code - 0x1E)],
        0x2C..=0x32 => ROW_Z[usize::from(code - 0x2C)],
        0x34 => 0x37, // .
        0x39 => 0x2C, // 빈칸
        0x48 => K_UP,
        0x50 => K_DOWN,
        0x4B => K_LEFT,
        0x4D => K_RIGHT,
        0x3B..=0x44 => 0x3A + (code - 0x3B), // F1 … F10 (창이 떠 있어도 단축키를 받으려고)
        0x57 => 0x44,                        // F11
        0x58 => 0x45,                        // F12
        _ => 0,
    }
}

/// PS/2 세트 1 바이트 하나가 수식 키(Ctrl·Shift·Alt)의 누름·뗌이면 (USB 보고의 수식 비트, 눌림). `ext` = 바로 앞이 확장 접두(E0).
/// E0 2A·E0 36(확장 키 앞뒤의 가짜 Shift)은 수식 키가 아니다
pub fn ps2_mod(ext: bool, b: u8) -> Option<(u8, bool)> {
    let bit = match (ext, b & 0x7F) {
        (false, 0x1D) => 0x01,
        (false, 0x2A) => 0x02,
        (false, 0x38) => 0x04,
        (true, 0x1D) => 0x10,
        (false, 0x36) => 0x20,
        (true, 0x38) => 0x40,
        _ => return None,
    };
    Some((bit, b & 0x80 == 0))
}

/// PS/2 자판이 보낸 바이트 하나 → 새로 눌린 키의 HID 번호(없으면 0). `ext` = 바로 앞이 확장 접두(E0)였는가 — 부르는 쪽이 들고 있는다.
/// 확장 키는 화살표·Enter 만 받는다: 소리 크기 같은 확장 키의 둘째 바이트가 글자 키와 같아서(E0 30 = 소리 크게, 30 = B) 글자로 읽히면 안 된다.
pub fn ps2_key(ext: &mut bool, b: u8) -> u8 {
    if b == 0xE0 {
        *ext = true;
        return 0;
    }
    let was_ext = core::mem::take(ext);
    if b == 0xE1 || b & 0x80 != 0 {
        return 0;
    }
    match (was_ext, b) {
        (true, 0x48 | 0x50 | 0x4B | 0x4D | 0x1C) | (false, _) => ps2_to_hid(b),
        (true, 0x52) => K_INS, // E0 52 = Ins
        (true, 0x53) => K_DEL, // E0 53 = Del
        _ => 0,
    }
}

fn ext_in(name: &str, list: &[&str]) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| list.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// 롬 파일로 볼 확장자(대소문자 무시): 9.0.23 `rom mx1 mx2 ri` + 덧붙임 `bin`·`col`.
pub fn is_rom(name: &str) -> bool {
    ext_in(name, &["rom", "mx1", "mx2", "ri", "bin", "col"])
}

/// 묶음 파일(대소문자 무시): `.zip`·`.arj`·`.pma`·`.lzh`·`.lha`·`.lzs`·`.7z` (9.0.23 `fe.c` `is_zip`) — 안을 폴더처럼 보거나 안의 파일을 연다 (`msx_core::arcx`)
pub fn is_zip(name: &str) -> bool {
    ext_in(name, &["zip", "arj", "pma", "lzh", "lha", "lzs", "7z"])
}

/// 디스크 이미지로 볼 확장자(대소문자 무시): `.dsk`·`.di1`·`.di2`·`.360`·`.720` (9.0.23 `media.c` MK_DISK — 모두 날 이미지, 변환 없음).
pub fn is_disk(name: &str) -> bool {
    ext_in(name, &["dsk", "di1", "di2", "360", "720"])
}

/// 묶음 안에서 찾을 확장자 (9.0.23 `zin_exts`·`read_rom_file`·`insert_disk_file`·`hz_open`·`tape_load_file`, `|` 로 나눔)
pub const ARC_ROM: &str = "rom|mx1|mx2|ri";
pub const ARC_DISK: &str = "dsk|di1|di2|360|720";
pub const ARC_HARD: &str = "hdd|ide|hdi|dsk|img";
pub const ARC_TAPE: &str = "cas";
/// 묶음 파일 한도: 9.0.23 은 작업 메모리 앞 8 MiB 에 읽음 (`zip_read_member`·`read_rom_file`)
pub const ARC_FILE_MAX: usize = 8 << 20;
/// 묶음 안 디스크 한도 (9.0.23 `DISK_MAX` = 2HD 1.44 MB, 512 바이트 단위)
pub const ARC_DISK_MAX: usize = 1_474_560;
/// 보통 디스크 이미지 파일을 넣을 수 있는 크기인가 (9.0.23 `insert_disk_file`: `!size || size > DISK_MAX || size % 512` 면 거절 — 묶음 안 디스크와 같은 한도)
pub fn disk_file_fits(size: u64) -> bool {
    (1..=ARC_DISK_MAX as u64).contains(&size) && size.is_multiple_of(512)
}
/// 묶음 안 하드 한도 (9.0.23 `hz_open` 12 MiB, 512 바이트 단위·512 이상)
pub const ARC_HARD_MAX: usize = 12 << 20;
/// 묶음 안 카세트 한도 (9.0.23 `TAPE_MAX` 1 MiB)
pub const ARC_TAPE_MAX: usize = 1 << 20;

/// 묶음 안 파일 하나를 무엇으로 열지 (이름의 확장자로 — 디스크가 하드보다 먼저: 롬 창에서 `.dsk` 는 디스크)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Member {
    Rom,
    Disk,
    Hard,
    Tape,
    /// 그 밖 — 롬으로 넣어 봄 (9.0.23 롬 창의 `zip_extract(…, "")`)
    Other,
}

/// `name` = 묶음 안 이름 (바이트, 폴더 뺌)
pub fn member_kind(name: &[u8]) -> Member {
    let ext = |l: &str| {
        let Some(d) = name.iter().rposition(|&c| c == b'.') else {
            return false;
        };
        let e = &name[d + 1..];
        !e.is_empty() && l.split('|').any(|x| x.as_bytes().eq_ignore_ascii_case(e))
    };
    if ext(ARC_ROM) {
        Member::Rom
    } else if ext(ARC_DISK) {
        Member::Disk
    } else if ext("hdd|ide|hdi|img") {
        Member::Hard
    } else if ext(ARC_TAPE) {
        Member::Tape
    } else {
        Member::Other
    }
}

/// 묶음 안 크기가 그 종류로 열 수 있는가 (9.0.23 한도: 디스크 ≤ 1.44 MB·512 배수, 하드 512 이상·512 배수·≤ 12 MiB, 카세트 ≤ 1 MiB)
pub fn member_fits(k: Member, size: usize) -> bool {
    match k {
        Member::Disk => (1..=ARC_DISK_MAX).contains(&size) && size.is_multiple_of(512),
        Member::Hard => (512..=ARC_HARD_MAX).contains(&size) && size.is_multiple_of(512),
        Member::Tape => size > 0 && size <= ARC_TAPE_MAX,
        _ => size > 0,
    }
}

/// 묶음 안 이름(UTF-8 이 아닐 수 있음 — LZH 의 Shift-JIS 등)을 목록에 쓸 글로: 깨진 바이트는 `?`
pub fn member_label<'b>(name: &[u8], out: &'b mut [u8; 48]) -> &'b str {
    let n = name.len().min(48);
    for (o, &c) in out.iter_mut().zip(&name[..n]) {
        *o = c;
    }
    if core::str::from_utf8(&out[..n]).is_err() {
        for o in out.iter_mut().take(n) {
            if *o >= 0x80 {
                *o = b'?';
            }
        }
    }
    core::str::from_utf8(&out[..n]).unwrap_or("?")
}

/// 카세트 테이프 이미지로 볼 확장자(`.cas`, 대소문자 무시).
pub fn is_tape(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("cas"))
}

/// MIDI 파일로 볼 확장자 (`.mid`·`.midi`·`.rmi`·`.kar`, 대소문자 무시) — MIDI 전면창의 파일 연주
pub fn is_midi(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| ["mid", "midi", "rmi", "kar"].iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// 하드디스크 이미지로 볼 확장자(`.hdd`·`.hdi`·`.ide`, 대소문자 무시, 9.0.23 MK_HD) — IDE 로 쓴다. (`.img` 는 9.0.23 처럼 묶음 안에서만 — [`ARC_HARD`])
pub fn is_hard(name: &str) -> bool {
    ext_in(name, &["hdd", "hdi", "ide"])
}

/// 하드 이미지로 쓰는 `.dsk` (디스켓보다 큰 것만 — 플로피는 1.44 MB 까지). 하드 고르기 창에서만 보임
pub fn is_hard_dsk(name: &str, size: u64) -> bool {
    size > 1_500_000 && ext_in(name, &["dsk"])
}

/// 가상 하드 폴더의 설정 파일 `X86MSX.VHD`(대소문자 무시) — 고르면 그 폴더를 가상 하드(Nextor C~H)로 연결한다.
pub fn is_vhd_cfg(name: &str) -> bool {
    name.eq_ignore_ascii_case("X86MSX.VHD")
}

/// 고른 `…/X86MSX.VHD` 경로(구분 `/` 또는 `\`, 볼륨 `vol` 안 상대 경로) → 설정의 `VhdDir` 글 (9.0.23 `vb_rel`, fe_vhd.inc:1144):
/// 부팅 USB(`vol` 0)의 `Storage Device\VMFolder` 아래면 그 아래 상대 이름(`NEXTORA`·`SUB\A` — 9.0.23 `strncmp` 처럼 대소문자 구분),
/// 다른 USB(`vol` 1 이상)면 전체 경로(`1:\HARD\A`). 부팅 USB 의 VMFolder 밖·폴더가 루트·`out`(95 바이트)에 안 들어가면 `None`(연결 안 함).
pub fn vhd_dir_of(
    cfg_path: &str,
    vol: usize,
    out: &mut [u8; crate::settings::VHD_DIR_MAX],
) -> Option<usize> {
    let p = cfg_path.trim_matches(['/', '\\']);
    let (dir, _) = p.rsplit_once(['/', '\\'])?;
    let mut t = [0u8; io_svc::PATH_MAX];
    if dir.len() > t.len() {
        return None;
    }
    for (i, b) in dir.bytes().enumerate() {
        t[i] = if b == b'/' { b'\\' } else { b };
    }
    let t = &t[..dir.len()];
    const PRE: &[u8] = b"Storage Device\\VMFolder\\";
    let mut vh = *b"0:\\";
    let (head, rest): (&[u8], &[u8]) = if vol > 0 {
        vh[0] = b'0' + u8::try_from(vol).ok().filter(|&v| v <= 9)?;
        (&vh, t)
    } else if t.len() > PRE.len() && &t[..PRE.len()] == PRE {
        (b"", &t[PRE.len()..])
    } else {
        return None;
    };
    let n = head.len() + rest.len();
    if n > out.len() {
        return None;
    }
    out[..head.len()].copy_from_slice(head);
    out[head.len()..n].copy_from_slice(rest);
    Some(n)
}

/// 설정의 `VhdDir` 글 → (볼륨 번호, 그 볼륨 안 `/` 경로) — [`vhd_dir_of`] 의 거꾸로 (용량 부족 안내 창이 그 폴더의 설정 파일을 쓰거나 폴더 창을 열 때).
/// `NEXTORA` → (0, `Storage Device/VMFolder/NEXTORA`), `1:\HARD\A` → (1, `HARD/A`). 못 만들면 `None`
pub fn vol_path_of_dir(dir: &str, out: &mut [u8; io_svc::PATH_MAX]) -> Option<(usize, usize)> {
    let b = dir.as_bytes();
    let (vol, head, rest): (usize, &[u8], &[u8]) = if b.get(1) == Some(&b':') {
        let d = b[0];
        if !d.is_ascii_digit() || b.len() < 4 || b[2] != b'\\' {
            return None;
        }
        (usize::from(d - b'0'), b"", &b[3..])
    } else {
        (0, b"Storage Device/VMFolder/", b)
    };
    let n = head.len() + rest.len();
    if n > out.len() || rest.is_empty() {
        return None;
    }
    out[..head.len()].copy_from_slice(head);
    for (i, &c) in rest.iter().enumerate() {
        out[head.len() + i] = if c == b'\\' { b'/' } else { c };
    }
    Some((vol, n))
}

/// 바뀐 범위 `[cursor, end)` 에서 다음에 보낼 조각 `(오프셋, 길이)`(길이 ≤ `ch`). 다 보냈으면 `None`.
pub fn next_chunk(cursor: u32, end: u32, ch: usize) -> Option<(u32, usize)> {
    if cursor >= end {
        return None;
    }
    Some((cursor, ((end - cursor) as usize).min(ch)))
}

/// 위 폴더 경로(`a/b` → `a`, `a` → `""`).
pub fn parent_dir(dir: &str) -> &str {
    dir.rfind('/').map_or("", |p| &dir[..p])
}

/// `dir` + `/` + `name` 을 `out` 에 쓰고 길이를 돌려준다(`dir` 이 비면 `name` 만). 서비스 경로 한도를 넘으면 `None`.
pub fn join(dir: &str, name: &str, out: &mut [u8; io_svc::PATH_MAX]) -> Option<usize> {
    join_max(dir, name, out, PATH_MAX)
}

/// [`join`] 인데 경로 한도를 `max` 로 (펌웨어 길은 서비스 한도 64 보다 길어도 됨, 상자는 128)
pub fn join_max(
    dir: &str,
    name: &str,
    out: &mut [u8; io_svc::PATH_MAX],
    max: usize,
) -> Option<usize> {
    let n = if dir.is_empty() {
        name.len()
    } else {
        dir.len() + 1 + name.len()
    };
    if n > max.min(out.len()) {
        return None;
    }
    let mut at = 0;
    if !dir.is_empty() {
        out[..dir.len()].copy_from_slice(dir.as_bytes());
        out[dir.len()] = b'/';
        at = dir.len() + 1;
    }
    out[at..at + name.len()].copy_from_slice(name.as_bytes());
    Some(n)
}

/// 마우스 포트 설정 파일(`MOUSE.TXT`)의 내용 → `Dev::mouse_port` 값. 첫 글자(앞의 공백·BOM 은 건너뜀): `0` 끔(-1) · `1` 포트 1(0) · `2` 포트 2(1).
/// 그 밖의 내용·빈 파일은 `None`(= 설정 없음, 기본값을 쓴다).
pub fn parse_mouse_port(text: &[u8]) -> Option<i8> {
    let t = text.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(text);
    match t.iter().find(|b| !b.is_ascii_whitespace())? {
        b'0' => Some(-1),
        b'1' => Some(0),
        b'2' => Some(1),
        _ => None,
    }
}

/// 항목 하나(이름은 `Listing` 의 이름 모음 안).
#[derive(Clone, Copy)]
pub struct Item {
    off: u32,
    len: u16,
    pub dir: bool,
    pub size: u64,
}

/// 현재 폴더의 보일 항목들(폴더 + 롬 확장자 파일).
pub struct Listing {
    items: [Item; MAX_ENTRIES],
    n: usize,
    names: [u8; NAMES_BYTES],
    used: usize,
    /// 있으면 `items`·`names` 대신 이 자리를 씀 (파일 고르기 창)
    big: Option<BigList>,
    /// 모든 파일을 보일지 (파일 관리자 — 확장자 걸러내기 없음)
    pub all: bool,
}

impl Default for Listing {
    fn default() -> Self {
        Self::new()
    }
}

impl Listing {
    pub const fn new() -> Self {
        Self {
            items: [Item {
                off: 0,
                len: 0,
                dir: false,
                size: 0,
            }; MAX_ENTRIES],
            n: 0,
            names: [0; NAMES_BYTES],
            used: 0,
            big: None,
            all: false,
        }
    }

    pub fn len(&self) -> usize {
        self.n
    }

    /// 큰 자리를 붙인다 (이전 내용은 지움)
    pub fn set_big(&mut self, big: BigList) {
        (self.big, self.n, self.used) = (Some(big), 0, 0);
    }

    /// 붙였던 큰 자리를 돌려받는다
    pub fn take_big(&mut self) -> Option<BigList> {
        (self.n, self.used) = (0, 0);
        self.big.take()
    }

    /// 볼륨 이름들을 폴더 항목으로 직접 담는다(이전 내용은 지움)
    pub fn set_dirs<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        self.n = 0;
        self.used = 0;
        for nm in names {
            self.push(nm, true, 0);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// 비운다
    pub fn clear(&mut self) {
        self.n = 0;
        self.used = 0;
    }

    /// 파일 칸 하나를 그대로 담는다 (묶음 안 목록 — 확장자 걸러내기 없음)
    pub fn add_file(&mut self, name: &str, size: u64) {
        self.push(name, false, size);
    }

    pub fn item(&self, i: usize) -> Item {
        match &self.big {
            Some(b) => Item {
                off: b.off[i],
                len: b.meta[i] as u16,
                dir: b.meta[i] & 0x1_0000 != 0,
                size: b.size[i],
            },
            None => self.items[i],
        }
    }

    pub fn name(&self, i: usize) -> &str {
        let it = self.item(i);
        let names: &[u8] = match &self.big {
            Some(b) => b.names,
            None => &self.names,
        };
        names
            .get(it.off as usize..it.off as usize + usize::from(it.len))
            .and_then(|n| core::str::from_utf8(n).ok())
            .unwrap_or("?")
    }

    fn push(&mut self, name: &str, dir: bool, size: u64) {
        let b = name.as_bytes();
        let (max, room) = match &self.big {
            Some(g) => (
                g.off.len().min(g.meta.len()).min(g.size.len()),
                g.names.len(),
            ),
            None => (MAX_ENTRIES, NAMES_BYTES),
        };
        if self.n >= max || self.used + b.len() > room || b.len() > io_svc::NAME_BYTES {
            return;
        }
        match &mut self.big {
            Some(g) => {
                g.names[self.used..self.used + b.len()].copy_from_slice(b);
                (g.off[self.n], g.meta[self.n], g.size[self.n]) = (
                    self.used as u32,
                    b.len() as u32 | u32::from(dir) << 16,
                    size,
                );
            }
            None => {
                self.names[self.used..self.used + b.len()].copy_from_slice(b);
                self.items[self.n] = Item {
                    off: self.used as u32,
                    len: b.len() as u16,
                    dir,
                    size,
                };
            }
        }
        self.n += 1;
        self.used += b.len();
    }

    /// 목록 꾸러미(`io_svc::dirent`)에서 보일 것만 담는다(이전 내용은 지움). 폴더는 모두, 파일은 롬 확장자만.
    pub fn fill(&mut self, packed: &[u8]) {
        self.n = 0;
        self.used = 0;
        self.fill_more(packed);
    }

    /// [`Listing::fill`] 과 같되 이전 내용을 지우지 않고 이어 담는다
    pub fn fill_more(&mut self, packed: &[u8]) {
        for e in dirent::entries(packed) {
            match e.kind {
                Kind::Dir => self.push(e.name, true, 0),
                Kind::File
                    if self.all
                        || is_rom(e.name)
                        || is_zip(e.name)
                        || is_disk(e.name)
                        || is_hard(e.name)
                        || is_tape(e.name)
                        || is_midi(e.name)
                        || is_vhd_cfg(e.name) =>
                {
                    self.push(e.name, false, e.size)
                }
                Kind::File => {}
            }
        }
    }
}

/// 기종 고르기 목록에 넣을 폴더 이름인가 (9.0.23 `mach_scan`, fe.c:6180: 이름이 "MSX" 로 시작 — 대소문자 그대로)
pub fn machine_folder(name: &str) -> bool {
    // 꾸러미의 무료 BIOS 두 폴더는 이름이 "MSX" 로 시작하지 않아도 기종 (마스터님 2026-12-17)
    name.starts_with("MSX") || name.eq_ignore_ascii_case("C-BIOS") || name.eq_ignore_ascii_case("CBIOS2P")
}

/// 9.0.23 `mach_insert_sorted`(fe.c:6150): `idx` 의 이름을 `name_cmp`(대소문자 무시) 차례로 — 같은 이름은 먼저 온 것이 앞 (끼워 넣기 정렬과 같음)
pub fn sort_by_name<'n>(idx: &mut [u8], name: &dyn Fn(u8) -> &'n str) {
    for i in 1..idx.len() {
        let mut j = i;
        while j > 0 && crate::mediactl::name_cmp(name(idx[j - 1]), name(idx[j])) > 0 {
            idx.swap(j - 1, j);
            j -= 1;
        }
    }
}

/// 9.0.23 `machine_check`(machine.c:149-184) 결과 — 기종을 켤 수 있는지 미리 본다(기종은 바꾸지 않음)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MachCheck {
    /// 켤 수 있음
    Ok,
    /// 주 BIOS(슬롯 0-0, 0000h 부터) 파일이 없음 — 빠진 경로를 `miss` 에
    NoBios,
    /// 아직 지원하지 않는 VDP — 그 이름을 `miss` 에
    Vdp,
    /// config.ini 가 없거나 오류
    Cfg,
}

/// 9.0.23 `machine_check`: `\Machines\<name>\config.ini` 를 `cfg` 에 읽어(`read`, 16 KiB 까지) 풀고, VDP 와 주 BIOS 영역 파일
/// (config 경로 = 볼륨 최상위 기준 → 기종 폴더 + 파일 이름, `exists`)을 본다. `fallback` = 내장 C-BIOS 기종(9.0.23 `emb_wrap`: config·C-BIOS 롬이 없으면 내장본).
/// (9.0.23 의 SHA-1 로 찾기 `machine_rom_find` 는 이 판에 없음). 돌려주는 값과 `miss` 에 쓴 바이트 수
pub fn machine_check(
    name: &str,
    fallback: bool,
    cfg: &mut [u8],
    read: &mut dyn FnMut(&str, &mut [u8]) -> Option<usize>,
    exists: &mut dyn FnMut(&str) -> bool,
    miss: &mut [u8],
) -> (MachCheck, usize) {
    fn put(b: &mut [u8], n: &mut usize, s: &str) {
        for &c in s.as_bytes() {
            if *n < b.len() {
                b[*n] = c;
                *n += 1;
            }
        }
    }
    let mut mn = 0usize;
    let mut path = [0u8; 300];
    let mut pn = 0usize;
    put(&mut path, &mut pn, "\\Machines\\");
    put(&mut path, &mut pn, name);
    put(&mut path, &mut pn, "\\config.ini");
    let n = core::str::from_utf8(&path[..pn])
        .ok()
        .and_then(|p| read(p, cfg))
        .filter(|&n| n > 0);
    let Some(n) = n else {
        if fallback {
            return (MachCheck::Ok, 0); // 9.0.23 emb_read: 내장 config.ini·C-BIOS 롬
        }
        put(miss, &mut mn, "config.ini");
        return (MachCheck::Cfg, mn);
    };
    let cl = cfg.len();
    let b = &mut cfg[..n.min(cl)];
    if core::str::from_utf8(b).is_err() {
        b.iter_mut().filter(|c| **c >= 0x80).for_each(|c| *c = b'?'); // 9.0.23 은 바이트로 읽음 (load_machine 과 같게)
    }
    let Ok(prof) = msx_core::profile::Profile::parse(core::str::from_utf8(b).unwrap_or("")) else {
        put(miss, &mut mn, "config.ini");
        return (MachCheck::Cfg, mn);
    };
    if !msx_core::vdp::vdp_supported(prof.vdp) {
        put(miss, &mut mn, prof.vdp);
        return (MachCheck::Vdp, mn);
    }
    use msx_core::profile::RegionType;
    for r in prof.regions() {
        if !(r.slot == 0 && r.sub == 0 && r.start == 0)
            || matches!(
                r.kind,
                RegionType::Ram | RegionType::RamMapper | RegionType::Kanji
            )
        {
            continue;
        }
        let base = r.file.rsplit(['/', '\\']).next().unwrap_or(r.file);
        let mut p1 = [0u8; 300];
        let mut n1 = 0usize;
        put(&mut p1, &mut n1, "\\");
        for c in r.file.chars() {
            let mut e = [0u8; 4];
            put(
                &mut p1,
                &mut n1,
                if c == '/' {
                    "\\"
                } else {
                    c.encode_utf8(&mut e)
                },
            );
        }
        let mut p2 = [0u8; 300];
        let mut n2 = 0usize;
        put(&mut p2, &mut n2, "\\Machines\\");
        put(&mut p2, &mut n2, name);
        put(&mut p2, &mut n2, "\\");
        put(&mut p2, &mut n2, base);
        let emb = fallback
            && (base.eq_ignore_ascii_case("cbios_main_msx1.rom")
                || base.eq_ignore_ascii_case("cbios_logo_msx1.rom"));
        let p1s = core::str::from_utf8(&p1[..n1]).unwrap_or("");
        if !emb && !exists(p1s) && !exists(core::str::from_utf8(&p2[..n2]).unwrap_or("")) {
            put(miss, &mut mn, &p1s[1..]);
            return (MachCheck::NoBios, mn);
        }
    }
    (MachCheck::Ok, 0)
}

