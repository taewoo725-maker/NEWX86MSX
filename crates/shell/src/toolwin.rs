// made in Kim.T.W. 수정일 : 2026-12-22
//! 도구 창 공통 바탕 (UI-2, 2차 UI): 파일 관리자·이미지 만들기·USB 안전 제거·프린터 창·기종 편집기·시스템 보기가 함께 쓰는 것.
//!
//! - [`ToolHost`]: 창이 USB 를 읽고 쓰는 길(폴더 목록·크기·읽기·통째 쓰기·폴더 만들기·지우기·볼륨). 셸(`main.rs`)이 `usbmenu::Vol`·`io_boot::Storage` 위에 얹어 주고,
//!   호스트 시험에서는 메모리 구현(`MemHost`)을 쓴다. **쓰기가 못 되면 [`HostRes`] 로 이유를 돌려주고 창이 화면에 알린다**(조용히 넘기지 않음).
//! - [`ToolWin`]: 창 하나 = 그리기 + 키 하나 처리. 키는 PS/2 세트 1 눌림 코드(확장 키는 + 0x80)로 받는다(`MenuKeys::poll_raw`).
//! - [`TextIn`]: 한 줄 글 입력(이름 바꾸기·폴더 이름·이미지 이름). 글자는 US 배열 기준 영문·숫자·기호, Shift 를 한 번 치면 대·소문자가 바뀐다.
//! - 그리기 도우미: 창 틀·줄 바꿔 쓰기.

use crate::font::Font;
use crate::menu::Listing;
use crate::overlay::{Canvas, fit};
use crate::ui::Ui;

// ---- 키 (PS/2 세트 1 눌림 코드, 확장 키는 0x80 더함)
pub const K_ESC: u8 = 0x01;
pub const K_BACK: u8 = 0x0E;
pub const K_TAB: u8 = 0x0F;
pub const K_ENTER: u8 = 0x1C;
pub const K_LSHIFT: u8 = 0x2A;
pub const K_RSHIFT: u8 = 0x36;
pub const K_SPACE: u8 = 0x39;
pub const K_F2: u8 = 0x3C;
/// 오른쪽 Alt (한글 자판의 한/영 키도 같은 번호)
pub const K_RALT: u8 = 0xB8;
pub const K_F3: u8 = 0x3D;
pub const K_F4: u8 = 0x3E;
pub const K_F5: u8 = 0x3F;
pub const K_UP: u8 = 0xC8;
pub const K_DOWN: u8 = 0xD0;
pub const K_LEFT: u8 = 0xCB;
pub const K_RIGHT: u8 = 0xCD;
pub const K_PGUP: u8 = 0xC9;
pub const K_PGDN: u8 = 0xD1;
pub const K_HOME: u8 = 0xC7;
pub const K_END: u8 = 0xCF;
pub const K_INS: u8 = 0xD2;
pub const K_DEL: u8 = 0xD3;

/// 키패드 화살표(확장 접두 없는 48·50·4B·4D)도 화살표로 본다
pub fn nav(code: u8) -> u8 {
    match code {
        0x48 => K_UP,
        0x50 => K_DOWN,
        0x4B => K_LEFT,
        0x4D => K_RIGHT,
        0x49 => K_PGUP,
        0x51 => K_PGDN,
        0x47 => K_HOME,
        0x4F => K_END,
        0x52 => K_INS,
        0x53 => K_DEL,
        c => c,
    }
}

/// 창이 알리는 일
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// 계속
    Stay,
    /// 닫기
    Close,
}

/// USB 쓰기·지우기 결과 — 실패는 이유별로 화면에 알린다
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostRes {
    Ok,
    /// 이 길(또는 이 볼륨)은 쓸 수 없음(쓰기 보호·구현 없음)
    ReadOnly,
    NoSpace,
    NoFolder,
    Fail,
}

/// 창이 쓰는 USB 길
pub trait ToolHost {
    /// 폴더 `path`(빈 글 = 루트, `/` 구분)의 목록을 `l` 에 채운다. 실패하면 `false`
    fn list(&mut self, path: &str, l: &mut Listing) -> bool;
    /// 폴더 `path` 안의 하위 폴더 이름을 하나씩 `f` 에 건넨다 (수를 제한하지 않음 — `Listing` 은 255 칸·16 KB 까지라 `Machines` 처럼 많은 폴더는 이 길로). 실패하면 `false`
    fn list_dirs(&mut self, path: &str, f: &mut dyn FnMut(&str)) -> bool {
        let mut l = Listing::new();
        l.all = true;
        if !self.list(path, &mut l) {
            return false;
        }
        for i in 0..l.len() {
            if l.item(i).dir {
                f(l.name(i));
            }
        }
        true
    }
    /// 파일 크기 (없으면 `None`)
    fn size(&mut self, path: &str) -> Option<u64>;
    /// 파일을 통째로 `dst` 앞에 읽는다 (`size` 바이트). 실패하면 `false`
    fn read_all(&mut self, path: &str, size: usize, dst: &mut [u8]) -> bool;
    /// 파일을 통째로 쓴다(없으면 만들고 있으면 바꿈)
    fn write_all(&mut self, path: &str, data: &[u8]) -> HostRes;
    /// 폴더 만들기
    fn mkdir(&mut self, path: &str) -> HostRes;
    /// 파일(또는 빈 폴더) 지우기
    fn remove(&mut self, path: &str) -> HostRes;
    /// 이 길로 쓸 수 있는가(쓰기 보호·구현 없음이면 `false`)
    fn can_write(&self) -> bool;
    /// 이 길로 지울 수 있는가
    fn can_remove(&self) -> bool;
    /// 볼륨(USB 드라이브) 수·이름·지금 것·고르기
    fn vol_count(&self) -> usize {
        1
    }
    fn vol_name(&self, _i: usize) -> &str {
        ""
    }
    fn vol_cur(&self) -> usize {
        0
    }
    fn vol_select(&mut self, _i: usize) {}
    /// 경로 길이 한도
    fn path_max(&self) -> usize {
        crate::menu::PATH_MAX
    }
    /// 볼륨 `i` 가 부팅 USB 인가 (설정·시스템이 있는 USB — 늘 쓰고 있어 뽑을 수 없음)
    fn vol_is_boot(&self, i: usize) -> bool {
        i == 0
    }
    /// 볼륨 `i` 를 쓰고 있는 것(하드·디스크·카세트·가상 하드)이 있으면 이유를 `why` 에 쓰고 `true`
    fn vol_in_use(&self, _i: usize, _why: &mut Txt<80>) -> bool {
        false
    }
    /// 볼륨 `i` 를 뽑기 전 정리(쓴 것을 확정하고 더 이 USB 에 접근하지 않게 함). 못 하면 이유
    fn eject(&mut self, _i: usize) -> HostRes {
        HostRes::ReadOnly
    }
    /// 볼륨 `i` 가 뽑아도 되는 상태로 놓였는가
    fn vol_ejected(&self, _i: usize) -> bool {
        false
    }
}

/// 창 위 PC 포인터 한 번 (9.0.23 `mouse_frame` 의 창 쪽): 움직임·눌림·휠
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ptr {
    /// 포인터 자리 (화면 화소)
    pub x: i32,
    pub y: i32,
    /// 이번에 움직였는가
    pub moved: bool,
    /// 이번에 새로 눌린 단추 비트 (1 왼쪽, 2 오른쪽)
    pub press: u8,
    /// 왼쪽 단추를 누르고 있는가
    pub held: bool,
    /// 휠 줄 수 (양수 = 위, 한 번에 15 까지)
    pub wheel: i32,
}

/// USB 늘리기 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrowEnd {
    /// 늘렸다 (MBR 을 바꿨다)
    Done,
    /// 이미 디스크 전체를 쓰고 있다
    Already,
    /// 못 했다 (MBR 은 그대로) — 이유(영어 짧은 글)
    Failed(&'static str),
    /// 파티션 표를 쓰다 실패해 바뀌었는지 모름 — 다시 시작만
    Unsure(&'static str),
}

/// 껍데기가 USB 늘리기 창에 알리는 일
#[derive(Clone, Copy, Debug)]
pub enum GrowEv<'a> {
    /// 늘릴 수 있는 USB: 원래 파티션·디스크 전체 크기(바이트). 못 하는 USB 면 `None`
    Sizes(Option<(u64, u64)>),
    /// 에뮬레이터가 USB 를 넘겨받은 중이라 다시 시작해야 늘릴 수 있다
    NeedsRestart,
    /// 넘겨받은 중이지만 부팅 때 읽어 둔 크기가 있다: 큰 화면을 바로 보이고 Enter 면 다시 켜서 곧장 늘린다
    RestartSizes(u64, u64),
    /// "곧장 늘리기"로 다시 켜진 부팅: 묻지 않고 시작 (다시 켜기 전에 이미 Enter 로 확인함)
    StartNow,
    /// 퍼센트와 단계 이름 ("scan" "list" "format" "FAT" "dirs" "copy" "verify" "mbr" "done")
    Progress(u8, &'a str),
    /// 지금 처리하는 파일: 몇 번째, 모두 몇 개, 경로
    Detail(u32, u32, &'a str),
    /// 끝
    End(GrowEnd),
}

/// 도구 창 하나
pub trait ToolWin {
    /// USB 늘리기 창: 껍데기가 지금 늘리기를 시작해 달라는가 (한 번 시작하면 `End` 까지 다시 안 물음)
    fn wants_grow(&self) -> bool {
        false
    }
    /// USB 늘리기 창에 알림
    fn grow_event(&mut self, _e: GrowEv<'_>) {}
    /// 닫힌 뒤 PC 를 다시 시작해 달라는가 (USB 늘리기가 끝난 뒤 Enter)
    fn wants_reboot(&self) -> bool {
        false
    }
    /// 닫힌 뒤 "다음 부팅 한 번은 펌웨어 USB 로, 늘리기 창을 열기" 표시를 남기고 다시 시작해 달라는가
    fn wants_grow_boot(&self) -> bool {
        false
    }
    /// 그 다시 시작 뒤에 묻지 않고 바로 늘리는가
    fn grow_boot_starts(&self) -> bool {
        false
    }
    /// 지금은 닫을 수 없는 창인가 (단축키도 무시)
    fn locked(&self) -> bool {
        false
    }
    /// 화면 가운데에 그린다. 그린 사각형 `(x, y, w, h)`
    fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        h: &dyn ToolHost,
    ) -> (u32, u32, u32, u32);
    /// 지금 눌려 있는 수식 키 (비트 0·1 = 왼쪽·오른쪽 Shift) — 글자를 쓰는 창이 [`ToolWin::key`] 앞에 받음
    fn mods(&mut self, _m: u8) {}
    /// 키 하나(PS/2 세트 1 눌림 코드)를 처리한다
    fn key(&mut self, code: u8, h: &mut dyn ToolHost) -> Flow;
    /// 마우스 조작이 있는 창인가 (있으면 PC 포인터를 그리고 [`ToolWin::mouse`] 를 부른다)
    fn has_mouse(&self) -> bool {
        false
    }
    /// 포인터 한 번 (마우스가 있는 창만). 키와 같은 길로 처리하므로 키 조작은 그대로
    fn mouse(&mut self, _p: &Ptr, _h: &mut dyn ToolHost) -> Flow {
        Flow::Stay
    }
    /// 창을 연 직후 한 번 (폴더를 읽는 창)
    fn start(&mut self, _h: &mut dyn ToolHost) -> Flow {
        Flow::Stay
    }
    /// 닫힌 뒤 껍데기가 돌려받을 설정 비트
    fn result_bits(&self) -> Option<u8> {
        None
    }
    /// 창이 열린 동안 인쇄 모음 전체를 알림. 다시 그려야 하면 참 (인쇄 용지 창)
    fn printer(&mut self, _all: &[u8]) -> bool {
        false
    }
    /// MSX 화면 그림(RGB)을 받을 자리 — 있으면 껍데기가 채우고 [`ToolWin::screen_ready`]
    fn screen_buf(&mut self) -> Option<&mut [u8]> {
        None
    }
    /// 그 자리에 `w` x `h` 그림이 담겼다. 바뀌어 다시 그려야 하면 참
    fn screen_ready(&mut self, _w: u32, _h: u32) -> bool {
        false
    }
    /// 창을 열 때 MSX 화면이 있던 자리 (거기서 창 안 모니터로 줄어드는 움직임)
    fn screen_from(&mut self, _x: u32, _y: u32, _w: u32, _h: u32) {}
    /// 키 없이도 이제 닫아 달라는가 (닫는 움직임이 끝남)
    /// 화면별 도움말 번호 (윈도우+H, [`crate::scrhelp`])
    fn help_topic(&self) -> u8 {
        crate::scrhelp::NONE
    }
    fn wants_close(&self) -> bool {
        false
    }
    /// 닫힌 뒤: 인쇄 모음을 비우는가, 이어 붙일 바이트 (인쇄 용지 창)
    fn feed_bytes(&self) -> Option<(bool, &[u8])> {
        None
    }
    /// 닫힌 뒤 이 이름의 머신(`Machines` 아래 폴더)으로 다시 시작해 달라는가 (머신 설정 편집기의 "실행")
    fn wants_run(&self) -> Option<&str> {
        None
    }
    /// 닫힌 뒤 USB 다시 찾기를 해 달라는가 (USB 안전 제거 창의 F5)
    fn wants_rescan(&self) -> bool {
        false
    }
    /// 키가 없어도 프레임마다 불린다(`now_ms` = 지금 시각 ms). 다시 그려야 하면 `true` (네트워크 창의 상태·핑)
    fn tick(&mut self, _now_ms: u32) -> bool {
        false
    }
    /// 껍데기가 **MSX 를 돌리면서** 해 줄 파일 복사 `(원본, 대상)`. 끝나면 [`ToolWin::copied`]
    fn pending_copy(&self) -> Option<(Txt<200>, Txt<200>)> {
        None
    }
    /// [`ToolWin::pending_copy`] 가 끝났다
    fn copied(&mut self, _ok: bool, _h: &mut dyn ToolHost) {}
}

/// 짧은 글 만들기용 고정 크기 글 상자
#[derive(Clone, Copy)]
pub struct Txt<const N: usize> {
    b: [u8; N],
    n: usize,
}

impl<const N: usize> Txt<N> {
    pub const fn new() -> Self {
        Self { b: [0; N], n: 0 }
    }
    pub fn from(s: &str) -> Self {
        let mut t = Self::new();
        t.push(s);
        t
    }
    /// 덧붙이기 (넘치면 글자 경계에서 자름)
    pub fn push(&mut self, s: &str) -> &mut Self {
        for ch in s.chars() {
            let mut tmp = [0u8; 4];
            let e = ch.encode_utf8(&mut tmp).as_bytes();
            if self.n + e.len() > N {
                break;
            }
            self.b[self.n..self.n + e.len()].copy_from_slice(e);
            self.n += e.len();
        }
        self
    }
    pub fn num(&mut self, v: u64) -> &mut Self {
        let mut d = [0u8; 20];
        let mut k = 0;
        let mut v = v;
        loop {
            d[k] = b'0' + (v % 10) as u8;
            k += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        while k > 0 {
            k -= 1;
            if self.n < N {
                self.b[self.n] = d[k];
                self.n += 1;
            }
        }
        self
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
    pub fn len(&self) -> usize {
        self.n
    }
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
    pub fn clear(&mut self) {
        self.n = 0;
    }
}

impl<const N: usize> core::fmt::Write for Txt<N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.push(s);
        Ok(())
    }
}

impl<const N: usize> Default for Txt<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// 용량 글: "1.4 MB"·"720 KB"·"512 B"
pub fn size_text(n: u64) -> Txt<16> {
    let mut t = Txt::new();
    if n >= 10 << 20 {
        t.num(n >> 20).push(" MB");
    } else if n >= 1 << 20 {
        let tenth = ((n * 10) >> 20) % 10;
        t.num(n >> 20).push(".").num(tenth).push(" MB");
    } else if n >= 1 << 10 {
        t.num(n.div_ceil(1 << 10)).push(" KB");
    } else {
        t.num(n).push(" B");
    }
    t
}

/// US 배열 세트 1 눌림 코드 → 글자 (`upper` = 대문자·윗 기호)
pub fn scan_char(code: u8, upper: bool) -> Option<u8> {
    if code == K_SPACE {
        return Some(b' ');
    }
    KEYTAB
        .iter()
        .find(|(k, _, _)| *k == code)
        .map(|&(_, lo, up)| if upper { up } else { lo })
}

/// (코드, 낮은 글자, 윗 글자)
const KEYTAB: [(u8, u8, u8); 47] = [
    (0x02, b'1', b'!'),
    (0x03, b'2', b'@'),
    (0x04, b'3', b'#'),
    (0x05, b'4', b'$'),
    (0x06, b'5', b'%'),
    (0x07, b'6', b'^'),
    (0x08, b'7', b'&'),
    (0x09, b'8', b'*'),
    (0x0A, b'9', b'('),
    (0x0B, b'0', b')'),
    (0x0C, b'-', b'_'),
    (0x0D, b'=', b'+'),
    (0x10, b'q', b'Q'),
    (0x11, b'w', b'W'),
    (0x12, b'e', b'E'),
    (0x13, b'r', b'R'),
    (0x14, b't', b'T'),
    (0x15, b'y', b'Y'),
    (0x16, b'u', b'U'),
    (0x17, b'i', b'I'),
    (0x18, b'o', b'O'),
    (0x19, b'p', b'P'),
    (0x1E, b'a', b'A'),
    (0x1F, b's', b'S'),
    (0x20, b'd', b'D'),
    (0x21, b'f', b'F'),
    (0x22, b'g', b'G'),
    (0x23, b'h', b'H'),
    (0x24, b'j', b'J'),
    (0x25, b'k', b'K'),
    (0x26, b'l', b'L'),
    (0x2C, b'z', b'Z'),
    (0x2D, b'x', b'X'),
    (0x2E, b'c', b'C'),
    (0x2F, b'v', b'V'),
    (0x30, b'b', b'B'),
    (0x31, b'n', b'N'),
    (0x32, b'm', b'M'),
    (0x33, b',', b'<'),
    (0x34, b'.', b'>'),
    (0x35, b'/', b'?'),
    (0x27, b';', b':'),
    (0x28, b'\'', b'"'),
    (0x1A, b'[', b'{'),
    (0x1B, b']', b'}'),
    (0x2B, b'\\', b'|'),
    (0x29, b'`', b'~'),
];

/// 파일 이름에 쓸 수 없는 글자
pub fn bad_name_char(c: u8) -> bool {
    matches!(
        c,
        b'\\' | b'/' | b':' | b'*' | b'?' | b'"' | b'<' | b'>' | b'|'
    ) || c < 0x20
}

/// 한 줄 글 입력 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEv {
    None,
    Enter,
    Esc,
}

/// 한 줄 글 입력(파일 이름용, 최대 `N` 바이트)
#[derive(Clone, Copy)]
pub struct TextIn<const N: usize> {
    t: Txt<N>,
    /// 소문자 모드 (Shift 를 한 번 치면 바뀜). 기본 = 대문자 — MSX 디스크 이름 꼴
    pub lower: bool,
}

impl<const N: usize> TextIn<N> {
    pub fn new(init: &str) -> Self {
        Self {
            t: Txt::from(init),
            lower: false,
        }
    }
    pub fn as_str(&self) -> &str {
        self.t.as_str()
    }
    /// 키 하나. 글자는 덧붙이고 Backspace 는 지우고, Enter·Esc 는 알림
    pub fn key(&mut self, code: u8) -> TextEv {
        match code {
            K_ENTER => return TextEv::Enter,
            K_ESC => return TextEv::Esc,
            K_BACK => {
                // UTF-8 한 글자 지우기
                while self.t.n > 0 {
                    self.t.n -= 1;
                    if self.t.b[self.t.n] & 0xC0 != 0x80 {
                        break;
                    }
                }
            }
            K_LSHIFT | K_RSHIFT => self.lower = !self.lower,
            _ => {
                if let Some(c) = scan_char(code, false) {
                    // 글자(영문)는 기본 대문자, 소문자 모드면 소문자. 그 밖은 아랫 글자 그대로
                    let c = if c.is_ascii_alphabetic() && !self.lower {
                        c.to_ascii_uppercase()
                    } else {
                        c
                    };
                    if !bad_name_char(c) && self.t.n < N {
                        self.t.b[self.t.n] = c;
                        self.t.n += 1;
                    }
                }
            }
        }
        TextEv::None
    }
}

/// 창 틀 (9.0.23 `ui_full_card`): 바탕·화면 가득한 카드(머리 띠에 제목)를 그리고 안쪽 시작 좌표 `(x, y, w, h)` 를 돌려준다.
/// 부르는 쪽이 `y + (글 높이 + 4 + 6) × 배율` 에서 줄을 시작하고 `y + h` 안에서 끝내는 옛 계산이 그대로 맞도록 돌려준다 (`want_w`·`want_h` 는 이제 안 씀).
pub fn frame(
    c: &mut Canvas<'_>,
    f: &Font,
    sc: u32,
    _want_w: u32,
    _want_h: u32,
    title: &str,
) -> (u32, u32, u32, u32) {
    let ui = Ui::new(f, sc);
    let o = ui.full_rect(c);
    ui.backdrop(c);
    let cb = ui.card(c, o.x, o.y, o.w, o.h, title, "", "");
    let y = cb.y.saturating_sub((f.height + 4) * sc);
    let h = (o.y + o.h).saturating_sub(ui.cmdbar_h() + y);
    (o.x, y, o.w, h)
}

/// 폭 `max`(점, 배율 1)에 맞춰 줄을 바꿔 쓴다. 쓴 줄 수. `y` 는 화소
#[allow(clippy::too_many_arguments)]
pub fn wrapped(
    c: &mut Canvas<'_>,
    f: &Font,
    sc: u32,
    x: u32,
    y: u32,
    max: u32,
    s: &str,
    fg: u32,
) -> u32 {
    let mut rest = s;
    let mut lines = 0;
    while !rest.is_empty() {
        let mut cut = fit(f, rest, max);
        if cut.len() < rest.len() {
            // 가능하면 마지막 빈칸에서 끊는다
            if let Some(p) = cut.rfind(' ')
                && p > 0
            {
                cut = &cut[..p];
            }
        }
        if cut.is_empty() {
            break;
        }
        c.text_s(f, x, y + lines * f.height * sc, cut, fg, None, sc);
        lines += 1;
        rest = rest[cut.len()..].trim_start_matches(' ');
        if lines > 8 {
            break;
        }
    }
    lines
}

/// 선택 막대가 있는 줄 하나 (고른 줄은 둥근 강조 막대)
#[allow(clippy::too_many_arguments)]
pub fn row(
    c: &mut Canvas<'_>,
    f: &Font,
    sc: u32,
    x: u32,
    y: u32,
    w: u32,
    on: bool,
    left: &str,
    right: &str,
    fg: u32,
) {
    if on {
        c.fill_rect(x, y, w, f.height * sc, crate::ui::rgb(crate::ui::ACC2));
    }
    let col = if on {
        crate::ui::rgb(crate::ui::WHITE)
    } else {
        fg
    };
    let rw = f.text_width(right) * sc;
    let name_w = (w / sc).saturating_sub(f.text_width(right) + 14);
    c.text_s(f, x + 4 * sc, y, fit(f, left, name_w), col, None, sc);
    if !right.is_empty() {
        c.text_s(f, x + w - rw - 4 * sc, y, right, col, None, sc);
    }
}

/// 오류 글 색
pub const ERR_COL: u32 = 0x00FF_9090;

