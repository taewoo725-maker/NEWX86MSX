// made in Kim.T.W. 수정일 : 2026-12-07
//! UEFI 변수 하나: "다음 부팅 한 번은 펌웨어 USB 로 켜서 USB 늘리기 창을 열기".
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

/// 다음 부팅에 늘리기 창을 열라는 표시를 남긴다. 못 남기면 false
pub fn request_grow(t: &BspToken) -> bool {
    set(t, &[1])
}

/// 표시가 있으면 지우고 true. 지우지 못하면 false (되풀이해서 펌웨어 USB 로 켜지지 않게)
#[allow(unsafe_code)]
pub fn take_grow(t: &BspToken) -> bool {
    let rs = super::st(t).runtime_services as *const RuntimeServicesV;
    if rs.is_null() {
        return false;
    }
    // SAFETY: GetVariable(규격 위치 6).
    let f: extern "efiapi" fn(*const u16, *const Guid, *mut u32, *mut usize, *mut c_void) -> Status = unsafe { core::mem::transmute((*rs).f[6]) };
    let (mut attr, mut v) = (0u32, [0u8; 4]);
    let mut sz = v.len();
    f(NAME.as_ptr(), &GUID, &mut attr, &mut sz, v.as_mut_ptr().cast()) == SUCCESS && sz > 0 && set(t, &[])
}
