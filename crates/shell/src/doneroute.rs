// made in Kim.T.W. 수정일 : 2026-12-19
//! 서비스 완료 큐를 나눠 쓰는 여러 사용자의 **완료 통지 갈라 주기** (호스트에서 시험).
//!
//! 넘겨받은 USB 의 파일 서비스 완료 큐는 하나인데 쓰는 쪽이 여럿이다: 하드 이미지 캐시(읽기·쓰기, 마스터·슬레이브), 플로피 저장 동기화,
//! X86 Multimedia 의 USB 직접 접근(`usbdirect::UsbDirect`)·하드 이미지 안 파일 영상 읽기, 진단·부팅 기록 쓰기. 큐에서 하나를 꺼낸 쪽이 자기 것이 아니면
//! 버리지 않고 꼬리표로 [`classify`] 해 임자에게 [`route`] 로 넘겨야 서로 완료를 훔치지 않는다(캐시 칸이 영원히 "읽는 중"이 되거나 저장 끝을 못 알아챔).
//!
//! 꼬리표 갈래(비트 31·30·29):
//! - 비트 31·30 둘 다 1 + 상위 4비트 `D` = 직접 접근·영상 읽기의 요청([`DIRECT_BASE`]) — 기다리는 쪽이 자기 것을 알아본다. 시간 초과로 버려진 요청의 늦은 완료는 버린다
//! - `C000_0D1A`·`C000_0B07` = 진단 글·부팅 기록 쓰기 ([`DIAG_TAG`]·[`BOOTLOG_TAG`])
//! - `C000_0C0F` = 머신 편집기의 파일 복사 ([`COPY_TAG`])
//! - `C000_0Exx` = 소리 탭의 롬을 뒤에서 읽기 ([`ROM_TAG`], 아래 8비트 = 일련번호)
//! - `C000_0Fxx` = 파일 고르기 창·메뉴가 뒤에서 하는 목록·크기·읽기 ([`PICK_TAG`], 아래 8비트 = 일련번호)
//! - 상위 4비트 `B` = 파일 창·설정 저장처럼 답을 기다리는 요청 ([`SYNC_BASE`]·[`sync_tag`])
//! - 비트 30 만 1 = 플로피 저장 동기화 (비트 20 = 드라이브 칸)
//! - 비트 30 이 0 = 하드 이미지 캐시 (비트 31 = 쓰기, 비트 29 = 슬레이브) — `HdCache::unit_of`

use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use io_svc::hdcache::HdCache;
use io_svc::{Client, Done};

/// 직접 접근·영상 읽기 요청 꼬리표의 바탕 (상위 4비트 `D`, 아래 20비트 = 일련번호)
pub const DIRECT_BASE: u32 = 0xD000_0000;

/// 파일 창·설정 저장처럼 **답을 기다리는** 요청의 꼬리표 바탕 (상위 4비트 `B`).
/// 기다리는 쪽만 자기 번호를 가져가고, 다른 곳이 꺼내면 늦은 완료로 버린다 — 하드 캐시(1부터 세는 번호)와 겹치지 않게 따로 둔다
pub const SYNC_BASE: u32 = 0xB000_0000;

/// 기다리는 요청의 꼬리표 (`n` 의 아래 28비트만 씀)
pub const fn sync_tag(n: u32) -> u32 {
    SYNC_BASE | (n & 0x0FFF_FFFF)
}
/// 진단 글을 기다리지 않고 보낼 때의 꼬리표
pub const DIAG_TAG: u32 = 0xC000_0D1A;
/// 부팅 기록을 넘겨받은 USB 에 쓸 때의 꼬리표
pub const BOOTLOG_TAG: u32 = 0xC000_0B07;

/// 드라이버 관리자가 블록 폴더의 `PCMEM.INI`(PC 마다 기억)를 기다리지 않고 쓸 때의 꼬리표 — 완료는 아무도 안 가져가 [`Owner::Unknown`] 로 버려진다 (실패하면 다음 부팅에 다시 정하면 됨)
pub const DRVM_TAG: u32 = 0xC000_0D5E;

/// 기다리지 않고 보낸 상태 저장(모음 버퍼 → 파일)의 꼬리표
pub const BG_SAVE_TAG: u32 = 0xC000_0B65;

/// 뒤에서 쓰는 상태 저장의 자리: 0 = 없음, [`BG_BUSY`] = 걸려 있음, [`BG_DONE`] | 상태 = 끝남(아직 안 가져감).
/// 완료를 누가 꺼내든(메인 고리의 `pump`·다른 요청을 기다리던 쪽) 여기에 적어 둔다.
static BG: AtomicU16 = AtomicU16::new(0);
const BG_BUSY: u16 = 0x100;
const BG_DONE: u16 = 0x200;

/// 기다리지 않고 보낸 설정 자동 저장의 꼬리표
pub const SET_TAG: u32 = 0xC000_0B5E;
/// 그 저장의 자리 ([`BG`] 와 같은 꼴)
static SET: AtomicU16 = AtomicU16::new(0);

/// 설정 저장을 걸었다
pub fn set_begin() {
    SET.store(BG_BUSY, Ordering::Relaxed);
}

/// 설정을 아직 IO 코어가 쓰는 중인가
pub fn set_busy() -> bool {
    SET.load(Ordering::Relaxed) == BG_BUSY
}

/// 완료가 왔다
pub fn set_done(status: u8) {
    SET.store(BG_DONE | u16::from(status), Ordering::Relaxed);
}

/// 끝났으면 그 상태를 한 번 가져간다
pub fn set_take() -> Option<u8> {
    let v = SET.load(Ordering::Relaxed);
    if v & BG_DONE == 0 {
        return None;
    }
    SET.store(0, Ordering::Relaxed);
    Some(v as u8)
}

/// 기다리지 않고 보낸 SRAM 저장(모음 버퍼 → 파일)의 꼬리표
pub const SRAM_TAG: u32 = 0xC000_0B5A;
/// 그 저장의 자리 ([`BG`] 와 같은 꼴, 한 번에 하나)
static SRAM: AtomicU16 = AtomicU16::new(0);

/// SRAM 저장을 걸었다
pub fn sram_begin() {
    SRAM.store(BG_BUSY, Ordering::Relaxed);
}

/// SRAM 을 아직 IO 코어가 쓰는 중인가
pub fn sram_busy() -> bool {
    SRAM.load(Ordering::Relaxed) == BG_BUSY
}

/// 완료가 왔다
pub fn sram_done(status: u8) {
    SRAM.store(BG_DONE | u16::from(status), Ordering::Relaxed);
}

/// 끝났으면 그 상태를 한 번 가져간다
pub fn sram_take() -> Option<u8> {
    let v = SRAM.load(Ordering::Relaxed);
    if v & BG_DONE == 0 {
        return None;
    }
    SRAM.store(0, Ordering::Relaxed);
    Some(v as u8)
}

/// 뒤에서 롬을 읽는 요청의 꼬리표 바탕 (`crate::romload`)
pub const ROM_TAG: u32 = 0xC000_0E00;

/// 파일 고르기 창·메뉴가 기다리지 않고 거는 목록·크기·읽기의 꼬리표 바탕 (`crate::pickio`)
pub const PICK_TAG: u32 = 0xC000_0F00;

/// 뒤에서 기본 폴더를 만드는 요청의 꼬리표 (`crate::defdirs`)
pub const DIRS_TAG: u32 = 0xC000_0D17;
/// 그 요청이 걸려 있는가 (한 번에 하나)
static DIRS: AtomicBool = AtomicBool::new(false);

/// 뒤에서 파일을 복사하는 요청의 꼬리표 (머신 편집기 "다른 이름으로")
pub const COPY_TAG: u32 = 0xC000_0C0F;
/// 그 완료: 값(아래 48비트)과 상태(48~55), [`COPY_NONE`] = 아직
static COPY: AtomicU64 = AtomicU64::new(COPY_NONE);
const COPY_NONE: u64 = u64::MAX;

/// 요청을 걸기 전에 앞 답을 지운다
pub fn copy_begin() {
    COPY.store(COPY_NONE, Ordering::Relaxed);
}

/// 완료가 왔다
pub fn copy_done(status: u8, value: u64) {
    COPY.store(
        (value & 0xFFFF_FFFF_FFFF) | u64::from(status) << 48,
        Ordering::Relaxed,
    );
}

/// 왔으면 `(상태, 값)`
pub fn copy_take() -> Option<(u8, u64)> {
    let v = COPY.swap(COPY_NONE, Ordering::Relaxed);
    (v != COPY_NONE).then_some(((v >> 48) as u8, v & 0xFFFF_FFFF_FFFF))
}

/// 폴더 요청을 걸었다
pub fn dirs_begin() {
    DIRS.store(true, Ordering::Relaxed);
}

/// 폴더 요청이 걸려 있는가
pub fn dirs_busy() -> bool {
    DIRS.load(Ordering::Relaxed)
}

/// 완료가 왔다 (결과는 안 봄: 못 만드는 볼륨이면 그냥 넘어감)
pub fn dirs_done() {
    DIRS.store(false, Ordering::Relaxed);
}

/// 걸었다
pub fn bg_begin() {
    BG.store(BG_BUSY, Ordering::Relaxed);
}

/// 아직 IO 코어가 쓰는 중인가
pub fn bg_busy() -> bool {
    BG.load(Ordering::Relaxed) == BG_BUSY
}

/// 완료가 왔다
pub fn bg_done(status: u8) {
    BG.store(BG_DONE | u16::from(status), Ordering::Relaxed);
}

/// 끝났으면 그 상태를 한 번 가져간다
pub fn bg_take() -> Option<u8> {
    let v = BG.load(Ordering::Relaxed);
    if v & BG_DONE == 0 {
        return None;
    }
    BG.store(0, Ordering::Relaxed);
    Some(v as u8)
}

/// 직접 접근 요청의 꼬리표 (`n` 의 아래 20비트만 씀)
pub fn direct_tag(n: u32) -> u32 {
    DIRECT_BASE | (n & 0xF_FFFF)
}

/// 완료 꼬리표의 임자
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// 직접 접근·영상 읽기 요청 (기다리는 쪽이 아니면 늦은 완료 — 버림)
    Direct,
    /// 진단 글 쓰기
    Diag,
    /// 부팅 기록 쓰기
    Bootlog,
    /// 뒤에서 쓰는 상태 저장
    BgSave,
    /// 뒤에서 쓰는 설정 자동 저장
    SetSave,
    /// 뒤에서 쓰는 SRAM 저장
    SramSave,
    /// 뒤에서 만드는 기본 폴더
    Dirs,
    /// 뒤에서 하는 파일 복사
    Copy,
    /// 뒤에서 읽는 롬
    Rom,
    /// 파일 고르기 창·메뉴의 목록·크기·읽기
    Pick,
    /// 플로피 저장 동기화, 드라이브 칸 0·1
    Floppy(u8),
    /// 하드 이미지 캐시, 0 = 마스터·1 = 슬레이브 (읽기·쓰기 모두)
    Hard(u8),
    /// 답을 기다리는 요청([`sync_tag`]) — [`Sinks::sync`] (우편함)로, 기다리는 쪽이 없으면 늦은 완료라 버림
    Sync,
    /// 아무도 안 보낸 꼬리표 — 버림
    Unknown,
}

/// 꼬리표로 임자를 가른다
pub fn classify(tag: u32) -> Owner {
    if tag >> 28 == SYNC_BASE >> 28 {
        Owner::Sync
    } else if tag == BG_SAVE_TAG {
        Owner::BgSave
    } else if tag == SET_TAG {
        Owner::SetSave
    } else if tag == SRAM_TAG {
        Owner::SramSave
    } else if tag == DIRS_TAG {
        Owner::Dirs
    } else if tag == COPY_TAG {
        Owner::Copy
    } else if tag & !0xFF == ROM_TAG {
        Owner::Rom
    } else if tag & !0xFF == PICK_TAG {
        Owner::Pick
    } else if tag >> 28 == DIRECT_BASE >> 28 {
        Owner::Direct
    } else if tag == DIAG_TAG {
        Owner::Diag
    } else if tag == BOOTLOG_TAG {
        Owner::Bootlog
    } else if tag & (1 << 31) != 0 && tag & (1 << 30) != 0 {
        Owner::Unknown
    } else if tag & (1 << 30) != 0 {
        Owner::Floppy(((tag >> 20) & 1) as u8)
    } else {
        Owner::Hard(HdCache::<1, 1>::unit_of(tag))
    }
}

/// 갈라 준 완료를 받는 쪽들
pub trait Sinks {
    /// 플로피 저장 동기화의 완료
    fn floppy(&mut self, drive: u8, d: &Done);
    /// 하드 이미지 캐시(`unit` 0 = 마스터, 1 = 슬레이브)의 완료. 읽기 자료는 `data` 앞에 와 있다
    fn hard(&mut self, unit: u8, d: &Done, data: &[u8]);
    /// 진단 글 쓰기의 완료
    fn diag(&mut self, d: &Done);
    /// 부팅 기록 쓰기의 완료
    fn bootlog(&mut self, d: &Done);
    /// 뒤에서 읽는 롬의 완료. 읽기 자료는 `data` 앞에 와 있다
    fn rom(&mut self, _d: &Done, _data: &[u8]) {}
    /// 파일 고르기 창·메뉴의 완료. 목록·읽기 자료는 `data` 앞에 와 있다
    fn pick(&mut self, _d: &Done, _data: &[u8]) {}
    /// 답을 기다리는 요청의 완료 ([`SyncBox`]). 읽기 자료는 `data` 앞에 와 있다
    fn sync(&mut self, _d: &Done, _data: &[u8]) {}
    /// 직접 접근의 완료 (기다리지 않는 읽기가 받음, 나머지는 버림). 읽기 자료는 `data` 앞에 와 있다
    fn direct(&mut self, _d: &Done, _data: &[u8]) {}
}

/// [`SyncBox`] 에 겹쳐 담는 기다림의 수
pub const SYNC_DEPTH: usize = 4;

/// 답을 기다리는 요청의 **우편함**: 완료 큐를 누가 꺼내든 여기에 넣고, 기다리는 쪽은 [`SyncBox::take`] 로 가져간다.
/// 기다리는 동안 돌린 일이 또 기다릴 수 있어 겹쳐 담는다 — 서비스는 건 차례로 답하므로 같은 꼬리표면 먼저 기다린 쪽의 것이다.
/// 자료를 담을 칸은 부르는 쪽이 [`SyncBox::offer`] 가 돌려준 자리 번호로 고른다
#[derive(Default)]
pub struct SyncBox {
    slot: [(u32, Option<Done>); SYNC_DEPTH],
    n: usize,
}

impl SyncBox {
    pub const fn new() -> Self {
        Self {
            slot: [(0, None); SYNC_DEPTH],
            n: 0,
        }
    }

    /// 꼬리표 `tag` 를 기다리기 시작한다. 자리 번호, 꽉 찼으면 `None`
    pub fn begin(&mut self, tag: u32) -> Option<usize> {
        let i = self.n;
        *self.slot.get_mut(i)? = (tag, None);
        self.n += 1;
        Some(i)
    }

    /// 완료 하나를 보여 준다: 기다리던 것이면 담고 그 자리 번호
    pub fn offer(&mut self, d: &Done) -> Option<usize> {
        let i = self.slot[..self.n]
            .iter()
            .position(|(t, got)| *t == d.tag && got.is_none())?;
        self.slot[i].1 = Some(*d);
        Some(i)
    }

    /// 가장 늦게 시작한 기다림에 온 완료
    pub fn take(&mut self) -> Option<Done> {
        self.slot[..self.n].last_mut()?.1.take()
    }

    /// 가장 늦게 시작한 기다림을 끝낸다
    pub fn end(&mut self) {
        self.n = self.n.saturating_sub(1);
    }

    /// 기다리는 것이 있는가
    pub fn waiting(&self) -> bool {
        self.n != 0
    }
}

/// 완료 하나를 임자에게 넘긴다. 모르는 꼬리표는 버림
pub fn route(d: &Done, data: &[u8], s: &mut impl Sinks) {
    match classify(d.tag) {
        Owner::Floppy(n) => s.floppy(n, d),
        Owner::Hard(u) => s.hard(u, d, data),
        Owner::Diag => s.diag(d),
        Owner::Bootlog => s.bootlog(d),
        Owner::BgSave => bg_done(d.status),
        Owner::SetSave => set_done(d.status),
        Owner::SramSave => sram_done(d.status),
        Owner::Dirs => dirs_done(),
        Owner::Copy => copy_done(d.status, d.value),
        Owner::Rom => s.rom(d, data),
        Owner::Pick => s.pick(d, data),
        Owner::Sync => s.sync(d, data),
        Owner::Direct => s.direct(d, data),
        Owner::Unknown => {}
    }
}

/// 요청 `tag` 의 완료를 `expired()` 가 참이 될 때까지 기다린다. 남의 완료는 버리지 않고 [`route`] 로 임자에게 넘긴다.
/// `scratch` 는 읽기 자료를 받는 칸(`CH` 바이트 이상) — 자기 완료면 자료가 그 앞에 담겨 돌려진다. 시간 초과면 `None`
pub fn wait_done<const CH: usize, const Q: usize>(
    c: &mut Client<'_, CH, Q>,
    scratch: &mut [u8],
    tag: u32,
    s: &mut impl Sinks,
    mut expired: impl FnMut() -> bool,
) -> Option<Done> {
    loop {
        if let Some(d) = c.poll(scratch) {
            if d.tag == tag {
                return Some(d);
            }
            route(&d, scratch, s);
            continue;
        }
        if expired() {
            return None;
        }
        core::hint::spin_loop();
    }
}

/// 하드 이미지 캐시에서 `off` 부터 `out.len()` 바이트를 **기다려서** 읽는다(하드 이미지 안 파일 영상 읽기 — 기계가 한 프레임 도는 중에 부름).
/// 캐시에 없으면 요청을 걸고 완료를 기다리는데, 그 사이 나온 남의 완료는 [`route`] 로 넘긴다(이 캐시 자신의 것(`unit`)은 직접 받음).
/// `scratch` 는 `CH` 바이트 이상. 시간 초과면 `None`, 아니면 캐시의 읽기 결과(`Ok(읽은 바이트)`·`Err(상태)`)
#[allow(clippy::too_many_arguments)] // 캐시·꼬리표 자리·저장소 손잡이·받는 쪽·시간 제한이 서로 다른 것들이라 묶을 만한 틀이 없다
pub fn hd_read_blocking<const CH: usize, const N: usize, const Q: usize>(
    cache: &mut HdCache<CH, N>,
    unit: u8,
    c: &mut Client<'_, CH, Q>,
    scratch: &mut [u8],
    off: u64,
    out: &mut [u8],
    s: &mut impl Sinks,
    mut expired: impl FnMut() -> bool,
) -> Option<Result<usize, u8>> {
    loop {
        if let core::task::Poll::Ready(r) = cache.read(c, off, out) {
            return Some(r);
        }
        // 걸어 둔 읽기가 끝나길 기다림: 완료를 꺼내 이 캐시 것이면 직접, 아니면 임자에게
        let mut got = false;
        while let Some(d) = c.poll(scratch) {
            got = true;
            match classify(d.tag) {
                Owner::Hard(u) if u == unit => cache.handle_data(&d, scratch),
                _ => route(&d, scratch, s),
            }
        }
        if !got {
            if expired() {
                return None;
            }
            core::hint::spin_loop();
        }
    }
}

