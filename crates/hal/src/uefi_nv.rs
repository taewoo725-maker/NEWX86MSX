// made in Kim.T.W. 수정일 : 2026-12-22
//! UEFI 변수 (끝에 드라이버 관리자의 `var_get`·`var_set`): "다음 부팅 한 번은 펌웨어 USB 로 켜서 USB 늘리기 창을 열기".
//!
//! USB 늘리기는 펌웨어 BlockIo 로 디스크 전체를 써야 하는데, 평소에는 에뮬레이터가 USB 를 넘겨받는다.
//! 창에서 확인하면 이 표시를 남기고 다시 시작하고, 부팅 때 읽는 즉시 지운다(한 번만 — 거기서 멈춰도 그 다음 부팅은 평소대로).
//! USB 에는 아무것도 쓰지 않는다.

use super::{Guid, SUCCESS, Status};
use crate::BspToken;
use core::ffi::c_void;

/// 이 프로그램 전용 변수 이름 공간
const GUID: Guid = Guid(0x7e1a_6d3b, 0x4c52, 0x4f0e, [0x9b, 0x12, 0x58, 0x36, 0x4d, 0x53, 0x58, 0x03]);
/// "X86MsxGrow" (UTF-16, 0 끝)
const NAME: [u16; 11] = [0x58, 0x38, 0x36, 0x4d, 0x73, 0x78, 0x47, 0x72, 0x6f, 0x77, 0];

#[repr(C)]
struct RuntimeServicesV {
    hdr: super::TableHeader,
    /// 6 = GetVariable, 7 = GetNextVariableName, 8 = SetVariable
    f: [*const c_void; 14],
}

#[allow(unsafe_code)]
fn set(t: &BspToken, data: &[u8]) -> bool {
    let rs = super::st(t).runtime_services as *const RuntimeServicesV;
    if rs.is_null() {
        return false;
    }
    // SAFETY: 런타임 서비스 표의 SetVariable(규격 위치 8).
    let f: extern "efiapi" fn(*const u16, *const Guid, u32, usize, *const c_void) -> Status = unsafe { core::mem::transmute((*rs).f[8]) };
    // 속성 3 = 비휘발 + 부팅 서비스 접근. 길이 0 · 속성 0 = 지우기
    let attr = if data.is_empty() { 0 } else { 3 };
    f(NAME.as_ptr(), &GUID, attr, data.len(), data.as_ptr().cast()) == SUCCESS
}

/// 다음 부팅에 늘리기 창을 열라는 표시를 남긴다. `now` = 묻지 않고 바로 늘리기 (이미 확인받음). 못 남기면 false
pub fn request_grow(t: &BspToken, now: bool) -> bool {
    set(t, &[if now { 2 } else { 1 }])
}

/// 표시가 있으면 지우고 그 값(1 창 열기 · 2 바로 늘리기), 없으면 0. 지우지 못하면 0 (되풀이해서 펌웨어 USB 로 켜지지 않게)
#[allow(unsafe_code)]
pub fn take_grow(t: &BspToken) -> u8 {
    let rs = super::st(t).runtime_services as *const RuntimeServicesV;
    if rs.is_null() {
        return 0;
    }
    // SAFETY: GetVariable(규격 위치 6).
    let f: extern "efiapi" fn(*const u16, *const Guid, *mut u32, *mut usize, *mut c_void) -> Status = unsafe { core::mem::transmute((*rs).f[6]) };
    let (mut attr, mut v) = (0u32, [0u8; 4]);
    let mut sz = v.len();
    let had = f(NAME.as_ptr(), &GUID, &mut attr, &mut sz, v.as_mut_ptr().cast()) == SUCCESS && sz > 0 && set(t, &[]);
    if had { v[0].max(1) } else { 0 }
}

// ---------------------------------------------------------------- 드라이버 관리자 칸 (같은 이름 공간, 다른 이름)
/// EFI_NOT_FOUND
const NOT_FOUND: Status = (1 << 63) | 14;

/// 이름(ASCII, 31 자까지)을 UTF-16 으로
fn wide(name: &str, out: &mut [u16; 32]) -> Option<()> {
    if name.len() >= out.len() || !name.is_ascii() {
        return None;
    }
    for (o, b) in out.iter_mut().zip(name.bytes()) {
        *o = u16::from(b);
    }
    out[name.len()] = 0;
    Some(())
}

/// 이 프로그램의 변수 하나를 쓴다 (비휘발). 빈 `data` = 지우기. 부팅 중(메인 코어)에만 — 플래시 쓰기는 수십 ms 걸릴 수 있다.
#[allow(unsafe_code)]
pub fn var_set(t: &BspToken, name: &str, data: &[u8]) -> bool {
    let mut w = [0u16; 32];
    if wide(name, &mut w).is_none() {
        return false;
    }
    let rs = super::st(t).runtime_services as *const RuntimeServicesV;
    if rs.is_null() {
        return false;
    }
    // SAFETY: 런타임 서비스 표의 SetVariable(규격 위치 8).
    let f: extern "efiapi" fn(*const u16, *const Guid, u32, usize, *const c_void) -> Status = unsafe { core::mem::transmute((*rs).f[8]) };
    let attr = if data.is_empty() { 0 } else { 3 };
    let s = f(w.as_ptr(), &GUID, attr, data.len(), data.as_ptr().cast());
    // 없는 변수 지우기(NOT_FOUND)도 됨으로 친다
    s == SUCCESS || (data.is_empty() && s == NOT_FOUND)
}

/// 이 프로그램의 변수 하나를 읽는다 → 길이. 없거나 `out` 보다 크면 `None`
#[allow(unsafe_code)]
pub fn var_get(t: &BspToken, name: &str, out: &mut [u8]) -> Option<usize> {
    let mut w = [0u16; 32];
    wide(name, &mut w)?;
    let rs = super::st(t).runtime_services as *const RuntimeServicesV;
    if rs.is_null() {
        return None;
    }
    // SAFETY: GetVariable(규격 위치 6).
    let f: extern "efiapi" fn(*const u16, *const Guid, *mut u32, *mut usize, *mut c_void) -> Status = unsafe { core::mem::transmute((*rs).f[6]) };
    let (mut attr, mut sz) = (0u32, out.len());
    (f(w.as_ptr(), &GUID, &mut attr, &mut sz, out.as_mut_ptr().cast()) == SUCCESS).then_some(sz)
}
