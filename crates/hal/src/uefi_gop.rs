// made in Kim.T.W. 수정일 : 2026-12-23
//! 화면 경계 — `EFI_GRAPHICS_OUTPUT_PROTOCOL`(GOP)·`EFI_EDID_ACTIVE_PROTOCOL` (S1a).
//!
//! 9.0.23 `uefi/main.c` 의 GOP 부분과 같은 규칙: 모드 = 화소 형식이 RGB/BGR 8비트이고 800×600~1920×1200 (9.0.23 은 640×480~, 뺌) 인 것 중
//! 넓이가 가장 큰 것(같으면 앞 번호), 그리기는 뒷버퍼 → `Blt(BufferToVideo)`.

use super::{Guid, SUCCESS, Status};
use crate::BspToken;

const GOP_GUID: Guid = Guid(0x9042_a9de, 0x23dc, 0x4a38, [0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a]);
const EDID_ACTIVE_GUID: Guid = Guid(0xbd8c_1056, 0x9f36, 0x44ec, [0x92, 0xa8, 0xa6, 0x33, 0x7f, 0x81, 0x79, 0x86]);

#[repr(C)]
struct ModeInfo {
    version: u32,
    hres: u32,
    vres: u32,
    pixel_format: u32,
    pixel_mask: [u32; 4],
    pixels_per_scan_line: u32,
}

#[repr(C)]
struct Mode {
    max_mode: u32,
    mode: u32,
    info: *const ModeInfo,
    size_of_info: usize,
    frame_buffer_base: u64,
    frame_buffer_size: usize,
}

#[repr(C)]
struct GopProto {
    query_mode: extern "efiapi" fn(this: *mut GopProto, mode: u32, size: *mut usize, info: *mut *const ModeInfo) -> Status,
    set_mode: extern "efiapi" fn(this: *mut GopProto, mode: u32) -> Status,
    blt: extern "efiapi" fn(
        this: *mut GopProto,
        buf: *mut u32,
        op: u32,
        sx: usize,
        sy: usize,
        dx: usize,
        dy: usize,
        w: usize,
        h: usize,
        delta: usize,
    ) -> Status,
    mode: *const Mode,
}

#[repr(C)]
struct EdidProto {
    size: u32,
    edid: *const u8,
}

/// 지금 화면 모드.
#[derive(Debug, Clone, Copy)]
pub struct ModeNow {
    pub w: u32,
    pub h: u32,
    /// 줄당 화소 수 (직접 쓰기용)
    pub stride: u32,
    /// BGR 순서 (`PixelBlueGreenRedReserved8BitPerColor`) — 9.0.23 `d.bgr`
    pub bgr: bool,
    pub mode: u32,
    pub fb_base: u64,
    pub fb_size: usize,
}

/// GOP.
#[derive(Clone, Copy)]
pub struct Gop {
    p: *mut GopProto,
}

impl Gop {
    pub fn locate(t: &BspToken) -> Option<Self> {
        let p = super::locate_protocol(t, &GOP_GUID) as *mut GopProto;
        (!p.is_null()).then_some(Self { p })
    }

    /// GOP 를 가진 손잡이 **모두**를 `out` 에 채운다(펌웨어가 알려 주는 차례). 개수를 돌려준다.
    /// 9.0.23 `vo_scan` 처럼 그래픽 출력이 여럿(내장+외장·HDMI)일 때 고르기 위한 목록.
    pub fn locate_all(t: &BspToken, out: &mut [Option<Gop>]) -> usize {
        let mut hs = [core::ptr::null_mut(); 16];
        let n = super::bus::handles_with(t, &GOP_GUID, &mut hs);
        let mut k = 0;
        for &h in &hs[..n] {
            if k >= out.len() {
                break;
            }
            let p = super::bus::handle_protocol(t, h, &GOP_GUID) as *mut GopProto;
            if !p.is_null() {
                out[k] = Some(Self { p });
                k += 1;
            }
        }
        k
    }

    /// 두 GOP 가 같은 화면 메모리를 가리키는가(같은 출력이 두 손잡이로 보일 때 목록에서 빼는 데 씀 — 9.0.23 `vo_scan` 중복 제거)
    pub fn same_fb(&self, o: &Gop) -> bool {
        let (a, b) = (self.now(), o.now());
        a.fb_base != 0 && a.fb_base == b.fb_base
    }

    /// 뒷버퍼 `buf`(폭 `bw` 화소)의 사각형 `(sx, sy, w, h)` 를 화면의 `(dx, dy)` 로 — 작은 버퍼로 화면 일부만 그릴 때(진단 표시).
    pub fn blt_to(&self, buf: &mut [u32], bw: u32, src: (u32, u32), dst: (u32, u32), size: (u32, u32)) {
        let (sx, sy) = src;
        let (dx, dy) = dst;
        let (w, h) = size;
        if w == 0 || h == 0 || ((sy + h) as usize) * (bw as usize) > buf.len() || sx + w > bw {
            return;
        }
        count_upload();
        // SAFETY: Blt — buf 는 (bw × (sy+h)) 이상, 펌웨어는 읽기만.
        unsafe {
            ((*self.p).blt)(self.p, buf.as_mut_ptr(), 2, sx as usize, sy as usize, dx as usize, dy as usize, w as usize, h as usize, bw as usize * 4);
        }
    }

    /// 모드 수
    pub fn max_mode(&self) -> u32 {
        // SAFETY: 펌웨어가 준 GOP 의 Mode 표.
        unsafe { (*(*self.p).mode).max_mode }
    }

    /// 모드 `i` 의 (가로, 세로, 화소 형식). 실패하면 `None`.
    pub fn query(&self, i: u32) -> Option<(u32, u32, u32)> {
        let mut sz = 0usize;
        let mut info: *const ModeInfo = core::ptr::null();
        // SAFETY: QueryMode — 펌웨어가 info 를 채움(펌웨어 소유, 읽기만).
        let s = unsafe { ((*self.p).query_mode)(self.p, i, &mut sz, &mut info) };
        if s != SUCCESS || info.is_null() {
            return None;
        }
        // SAFETY: 방금 받은 모드 정보.
        unsafe { Some(((*info).hres, (*info).vres, (*info).pixel_format)) }
    }

    /// 고른 모드 번호 (RGB/BGR 8비트, 800×600~1920×1200, 가장 넓은 것; 없으면 지금 모드). 9.0.23 은 640×480 부터였으나 쓸 일이 없어 뺌 (사용자 2026-12-07).
    pub fn pick_mode(&self) -> u32 {
        let mut best = self.now().mode;
        let mut best_area = 0u32;
        for i in 0..self.max_mode() {
            let Some((w, h, pf)) = self.query(i) else { continue };
            if pf > 1 || !(800..=1920).contains(&w) || !(600..=1200).contains(&h) {
                continue;
            }
            if w * h > best_area {
                best_area = w * h;
                best = i;
            }
        }
        best
    }

    pub fn set_mode(&self, _t: &BspToken, i: u32) -> bool {
        // SAFETY: SetMode — 펌웨어 GOP.
        unsafe { ((*self.p).set_mode)(self.p, i) == SUCCESS }
    }

    pub fn now(&self) -> ModeNow {
        // SAFETY: 펌웨어가 준 Mode 표·모드 정보.
        unsafe {
            let m = &*(*self.p).mode;
            let i = &*m.info;
            ModeNow {
                w: i.hres,
                h: i.vres,
                stride: i.pixels_per_scan_line,
                bgr: i.pixel_format == 1,
                mode: m.mode,
                fb_base: m.frame_buffer_base,
                fb_size: m.frame_buffer_size,
            }
        }
    }

    /// 뒷버퍼의 사각형을 화면으로 (`Blt(EfiBltBufferToVideo)`, 9.0.23 `present_rect`).
    /// `buf` = 화면 폭 `w` 짜리 32비트 화소 배열 전체, `r` = (x0, y0, x1, y1).
    pub fn blt(&self, _t: &BspToken, buf: &mut [u32], w: u32, r: (u32, u32, u32, u32)) {
        let (x0, y0, x1, y1) = crate::clip_rect(r, w, (buf.len() / w.max(1) as usize) as u32);
        if x1 <= x0 || y1 <= y0 || (y1 as usize) * (w as usize) > buf.len() {
            return;
        }
        count_upload();
        // SAFETY: Blt — buf 는 (w × y1) 이상, 펌웨어는 읽기만.
        unsafe {
            ((*self.p).blt)(
                self.p,
                buf.as_mut_ptr(),
                2,
                x0 as usize,
                y0 as usize,
                x0 as usize,
                y0 as usize,
                (x1 - x0) as usize,
                (y1 - y0) as usize,
                w as usize * 4,
            );
        }
    }
}

/// 화면 메모리의 화소 하나를 직접 쓴다 (작은 표시등용 — 뒤 버퍼·Blt 를 거치지 않음). 화면 밖이면 아무것도 하지 않는다.
pub fn direct_put(mode: &ModeNow, x: u32, y: u32, v: u32) {
    let at = (y as usize * mode.stride as usize + x as usize) * 4;
    if mode.fb_base == 0 || x >= mode.w || y >= mode.h || mode.stride < mode.w || at + 4 > mode.fb_size {
        return;
    }
    // SAFETY: GOP 가 준 화면 메모리 안(위에서 크기 확인).
    unsafe { ((mode.fb_base as usize + at) as *mut u32).write_volatile(v) };
}

/// 뒤 버퍼(주소 `back`, 화소 `len` 개)의 `i` 번째 화소를 읽는다 — 버퍼를 빌릴 수 없는 자리(표시등)에서 그 자리 그림을 되돌릴 때.
/// `back` 은 프로그램이 끝날 때까지 살아 있는 뒤 버퍼여야 하고, 그 버퍼에 쓰는 코어(메인)에서만 부른다. 범위 밖이면 0.
pub fn peek_back(back: usize, len: usize, i: usize) -> u32 {
    if back == 0 || i >= len {
        return 0;
    }
    // SAFETY: 살아 있는 뒤 버퍼의 범위 안 화소 하나를 읽는다. 같은 코어라 쓰는 쪽과 겹치지 않는다.
    unsafe { (back as *const u32).add(i).read() }
}

static UPLOADS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// 지금까지 화면에 올린 횟수 (Blt·직접 복사). "화면이 내가 마지막으로 올린 그대로인가" 를 아는 데 쓴다
pub fn uploads() -> u32 {
    UPLOADS.load(core::sync::atomic::Ordering::Relaxed)
}

fn count_upload() {
    UPLOADS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
}

/// 화면 메모리에 직접 복사 (9.0.23 `present_rect` 의 `g_direct` 길: `rep movsq` + `sfence`).
/// 화면 메모리를 WC 로 바꾼 뒤에만 빠르다. `buf` = 화면 폭 `w` 짜리 뒷버퍼, `r` = (x0, y0, x1, y1).
pub fn direct_copy(mode: &ModeNow, buf: &[u32], w: u32, r: (u32, u32, u32, u32)) {
    let (x0, y0, x1, y1) = crate::clip_rect(r, w.min(mode.w), mode.h);
    if x1 <= x0 || y1 <= y0 || (y1 as usize) * (w as usize) > buf.len() || mode.fb_base == 0 {
        return;
    }
    let pitch = mode.stride as usize * 4;
    if (y1 as usize - 1) * pitch + x1 as usize * 4 > mode.fb_size {
        return;
    }
    count_upload();
    let bytes = (x1 - x0) as usize * 4;
    for y in y0..y1 {
        let d = mode.fb_base as usize + y as usize * pitch + x0 as usize * 4;
        let s = buf[(y * w + x0) as usize..].as_ptr();
        // SAFETY: d 는 펌웨어가 알려 준 화면 메모리 안(위에서 크기 확인), s 는 뒷버퍼 안. 겹치지 않음.
        unsafe {
            let (mut dp, mut sp, mut n) = (d, s as usize, bytes / 8);
            core::arch::asm!("rep movsq", inout("rdi") dp, inout("rsi") sp, inout("rcx") n, options(nostack, preserves_flags));
            if bytes & 4 != 0 {
                core::ptr::write_volatile(dp as *mut u32, core::ptr::read(sp as *const u32));
            }
            let _ = (dp, sp, n);
        }
    }
    // SAFETY: 쓰기 결합 버퍼를 내보냄.
    unsafe { core::arch::asm!("sfence", options(nostack, preserves_flags)) };
}

/// 화면 메모리의 화소 하나를 읽는다 (점검용 — 느리므로 몇 개만). 범위 밖이면 `None`
pub fn read_px(mode: &ModeNow, x: u32, y: u32) -> Option<u32> {
    let at = y as usize * mode.stride as usize * 4 + x as usize * 4;
    if x >= mode.w || y >= mode.h || at + 4 > mode.fb_size || mode.fb_base == 0 {
        return None;
    }
    // SAFETY: 펌웨어가 알려 준 화면 메모리 안 (위에서 크기 확인)
    Some(unsafe { core::ptr::read_volatile((mode.fb_base as usize + at) as *const u32) } & 0x00FF_FFFF)
}

/// EDID 의 화면 실제 크기 (가로 mm, 세로 mm) — 9.0.23 과 같은 읽기: 상세 타이밍 블록, 없으면 기본 블록 cm.
/// 모르면 0.
pub fn edid_mm(t: &BspToken) -> (u32, u32) {
    let p = super::locate_protocol(t, &EDID_ACTIVE_GUID) as *const EdidProto;
    if p.is_null() {
        return (0, 0);
    }
    // SAFETY: 펌웨어가 준 EDID (size 바이트).
    unsafe {
        if (*p).edid.is_null() || (*p).size < 128 {
            return (0, 0);
        }
        let e = core::slice::from_raw_parts((*p).edid, 128);
        let mut mm_h = u32::from(e[0x36 + 13]) | (u32::from(e[0x36 + 14] & 0x0F) << 8);
        if mm_h == 0 || mm_h > 2000 {
            mm_h = u32::from(e[0x16]) * 10;
        }
        let mm_h = if (80..=2000).contains(&mm_h) { mm_h } else { 0 };
        let mut mm_w = u32::from(e[0x36 + 12]) | (u32::from(e[0x36 + 14] & 0xF0) << 4);
        if mm_w == 0 || mm_w > 3000 {
            mm_w = u32::from(e[0x15]) * 10;
        }
        let mm_w = if (80..=3000).contains(&mm_w) { mm_w } else { 0 };
        (mm_w, mm_h)
    }
}
