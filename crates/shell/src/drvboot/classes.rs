// made in Kim.T.W. 수정일 : 2026-12-19
//! 소리(SOUND)·터치패드(TOUCH)·기종(BOARD) 블록을 부팅 때 고르고 올려 `hal` 의 갈고리에 거는 곳 (메인 코어, `BootVol` — USB 를 넘겨받기 전).
//!
//! 모든 길이 같은 약속을 지킨다: 블록 폴더가 없거나 안 맞거나 켜기에 실패하면 **같은 부팅에서 붙박이 코드**가 그대로 맡는다.
//! 블록 파일은 부팅 때 한 번만 읽는다 (소리·터치패드·기종 블록은 자료 파일이 없어 작다). 소리 길·MSX 프레임 고리는 블록을 읽지도 부르지도 않는다.

#![allow(unsafe_code)] // 남는 unsafe: 남의 기계어(.DRV)를 부르는 일·부팅 때 한 번 놓은 자리를 다시 빌리는 일 — 지문 잠금·종류·표 확인을 거친 파일만 여기에 온다

use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

use drvabi::board::{BoardFacts, OffInfo, PLAN_THERMAL, PLAN_WIFI_SWITCH, ThermIn};
use drvabi::{CLASS_BOARD, CLASS_LAN, CLASS_SOUND, CLASS_TOUCH, CLASS_WIFI};
use drvmgr::board::{self as dboard, BoardBlock, BoardIo, HostSlot, PowerOff, Probe};
use drvmgr::ini::{BlockIni, Name};
use drvmgr::sound::{SET_MAX, SoundBlock, SoundSet, TryGuard};
use drvmgr::usbsound::{UsbMatch, UsbSoundBlock, UsbSoundSet};
use drvmgr::touch::{Cand, TouchBlocks, TouchSlot};
use hal::BspToken;
use hal::board_hook::{self, BoardHooks, HookOff};

use super::blocks::{self, Guard, TSC_HZ};
use crate::bootlog;
use crate::bootvol::BootVol;

/// 한 번에 점수 매길 BOARD 폴더 수
const MAX_BOARD: usize = 8;
/// (점수, 폴더 번호, BLOCK.INI 글·해석)
type Scored = (u32, usize, Option<(&'static [u8], BlockIni)>);

macro_rules! note {
    ($($a:tt)*) => { bootlog::diag_note(format_args!($($a)*)) };
}

/// 부팅 때 한 번: 소리·터치패드·기종 블록 (기종을 바꿔 다시 켜도 처음 고른 것을 그대로 쓴다)
pub fn boot_blocks(t: &BspToken, v: &BootVol, tsc_hz: u64) {
    if blocks::DONE.swap(true, Ordering::AcqRel) {
        return;
    }
    TSC_HZ.store(tsc_hz, Ordering::Relaxed);
    bootlog::diag_stage("drv.board");
    board_block(t, v);
    bootlog::diag_stage("drv.sound");
    sound_block(t, v);
    usb_sound_blocks(t, v);
    bootlog::diag_stage("drv.touch");
    touch_blocks(t, v);
    bootlog::diag_stage("drv.lan");
    lan_block(t, v);
    bootlog::diag_stage("drv.done");
}

// ---------------------------------------------------------------- SOUND
/// 블록을 올리거나 켜는 동안 펌웨어 감시 타이머 (돌아오지 못하면 PC 가 다시 시작 → 다음 부팅이 "시도 중" 표시를 보고 그 파일을 건너뜀)
const SOUND_WATCHDOG_S: usize = 30;

/// 소리 블록 하나의 "시도 중" 표시 + 감시 타이머 (`drvmgr::sound::TryGuard`). 부팅 중 메인 코어에서만 쓴다.
/// 걸 때: 표시 먼저 → 감시 타이머. 풀 때: 감시 타이머 먼저 → 표시 (타이머가 블록을 떠난 뒤에 터지지 않게).
struct SoundGuard {
    g: Guard,
    t: AtomicPtr<BspToken>,
}

impl SoundGuard {
    const fn new() -> Self {
        Self { g: Guard::new(), t: AtomicPtr::new(core::ptr::null_mut()) }
    }
    fn arm(&self, t: &BspToken, chip: (u16, u16), sha: &[u8; 32]) {
        self.g.arm(t, CLASS_SOUND, chip, sha);
        self.t.store(core::ptr::from_ref(t).cast_mut(), Ordering::Release);
    }
    fn begin(&self) {
        self.g.begin();
        // SAFETY: `arm` 이 건 부팅 토큰 (메인 루프가 도는 동안 산다). 메인 코어만 부른다.
        if let Some(t) = unsafe { self.t.load(Ordering::Acquire).as_ref() } {
            hal::uefi::watchdog_arm(t, SOUND_WATCHDOG_S);
        }
    }
    fn end(&self) {
        // SAFETY: 위 `begin` 과 같다.
        if let Some(t) = unsafe { self.t.load(Ordering::Acquire).as_ref() } {
            hal::uefi::watchdog_off(t);
        }
        self.g.end();
    }
}

impl TryGuard for SoundGuard {
    fn enter(&self) {
        self.begin();
    }
    fn leave(&self) {
        self.end();
    }
}

/// 블록마다 하나 (`SoundSet` 칸 번호와 같다)
static SOUND_GUARDS: [SoundGuard; SET_MAX] = [const { SoundGuard::new() }; SET_MAX];
/// 걸어 둔 묶음 (코덱 결과를 읽을 때)
static SOUND_SET: AtomicPtr<SoundSet> = AtomicPtr::new(core::ptr::null_mut());
/// PC 기억(`PCMEM.INI`)에 결과를 적는 블록의 칸 번호 (없으면 `usize::MAX`) — 기억 자리는 종류당 하나라 처음 올린 블록만
static SOUND_REG: AtomicUsize = AtomicUsize::new(usize::MAX);

/// `DRV\SOUND\` 의 블록들을 **미리 모두** 읽고 올려 `SoundSet` 으로 묶어 `hal::hda::set_sound_hook` 에 건다 (소리가 나기 전, 디스크는 여기서만 만진다).
/// 코덱 번호는 HDA 를 훑은 뒤에야 알므로 여기서는 거르지 않는다 — 코덱이 나오면 `SoundSet` 이 `Ids=` 가 맞는 블록에게만 묻고,
/// 블록의 `probe` 가 SSID 까지 보고 아니면 `NotMine`(붙박이 표 그대로). 올리기·열기·첫 `init` 은 "시도 중" 표시 + 감시 타이머 안에서,
/// 켜기 실패는 같은 부팅에서 붙박이 표로.
fn sound_block(t: &BspToken, v: &BootVol) {
    let (names, n) = blocks::dirs(t, v, CLASS_SOUND);
    if n == 0 {
        note!("DRVM.sound find blocks=0 (no DRV\\SOUND folder - built-in table only)");
        return;
    }
    note!("DRVM.sound find blocks={}", n);
    let mut set = SoundSet::new();
    'blocks: for d in &names[..n] {
        if set.len() >= SET_MAX {
            note!("DRVM.sound find block={} res=skip why=too_many (max {})", d, SET_MAX);
            break;
        }
        let Some((itext, b)) = blocks::read_ini(t, v, CLASS_SOUND, *d) else { continue };
        if UsbMatch::parse(itext).is_usb() {
            continue; // USB 오디오 블록(표가 다름)은 `usb_sound_blocks` 가 올린다
        }
        let chip = b.ids.first().copied().filter(|_| b.n_ids > 0).unwrap_or((0, 0));
        let Some(bi) = blocks::leak(t, b) else { break };
        let bi: &'static BlockIni = bi;
        note!("DRVM.sound find block={} codec={:04x}:{:04x} drvs={}", d, chip.0, chip.1, bi.drvs().len());
        let Some(p) = blocks::prepare(t, v, CLASS_SOUND, *d, bi, chip, (0, 0)) else { continue };
        let idx = set.len();
        let guard: &'static SoundGuard = &SOUND_GUARDS[idx];
        for pk in p.picked.iter().flatten() {
            let Some(code) = blocks::code_mem(t, pk.bytes, pk.cand.file) else { continue };
            guard.arm(t, chip, &pk.sha);
            // 올리기(진입점 호출)도 시도 중 표시·감시 타이머 안에서 — 블록이 거기서 멈춰도 다음 부팅이 이 파일을 건너뛴다
            guard.begin();
            // SAFETY: `code` 는 방금 잡은 실행 메모리(풀지 않음). `pk.bytes` 는 `boot::pick` 이 지문을 확인한 파일
            let r = unsafe { drvmgr::sound::load_sound(pk.bytes, code) };
            guard.end();
            let l = match r {
                Ok(l) => l,
                Err(e) => {
                    note!("DRVM.load file={} res=fail why={} sha={}", pk.cand.file, e.word(), drvmgr::sha256::Short(pk.sha));
                    continue;
                }
            };
            note!("DRVM.load file={} res=ok abi={} class=sound name=\"{}\" image={}B at={:#x} why={}", pk.cand.file, l.abi, l.name, l.image_size, l.base, pk.cand.why.word());
            let (Some(sb), Some(files)) = (blocks::leak(t, SoundBlock::new(l.api, Some(guard))), blocks::leak(t, p.files)) else { break 'blocks };
            let files: &'static drvabi::DrvFiles = files;
            // SAFETY: `leak` 가 둔 움직이지 않는 자리 — `open` 은 자리가 'static 이기를 바란다 (블록이 호스트 표 주소를 기억함)
            let sb: &'static mut SoundBlock = sb;
            guard.begin(); // `open` 도 블록 코드
            let o = sb.open(files);
            guard.end();
            match o {
                Ok(open) => {
                    if set.push(bi, open).is_some() && SOUND_REG.load(Ordering::Relaxed) == usize::MAX {
                        // 기억 자리는 종류당 하나 — 처음 올린 블록의 결과만 `PCMEM.INI` 에 적는다
                        blocks::register(t, v, CLASS_SOUND, &p, pk.cand.file, pk.sha);
                        SOUND_REG.store(idx, Ordering::Relaxed);
                    }
                    note!("DRVM.sound pick block={} file={} slot={} why={}", d, pk.cand.file, idx, pk.cand.why.word());
                    continue 'blocks;
                }
                Err(e) => note!("DRVM.sound open res=fail code={} file={}", e, pk.cand.file),
            }
        }
    }
    if set.is_empty() {
        note!("DRVM.sound pick res=none (no usable block) -> built-in table");
        return;
    }
    let Some(set) = blocks::leak(t, set) else { return };
    let set: &'static SoundSet = set;
    SOUND_SET.store(core::ptr::from_ref(set).cast_mut(), Ordering::Release);
    // SAFETY: 메인 코어(BSP)에서, `Hda::init` 이 불리기 전에, 일꾼 코어가 소리를 만지기 전에 (부팅 순서가 보장)
    unsafe { hal::hda::set_sound_hook(Some(set)) };
    note!("DRVM.sound hook=set blocks={} (codec decides: Ids -> probe -> block or built-in table)", set.len());
}

/// 소리 열기가 끝난 뒤(메인 코어, 한 번): 코덱을 블록이 켰으면 "됨", 블록이 하다 실패해 붙박이 표로 돌아갔으면 "안 됨" 을 PC 기억에.
/// 아무 블록도 불리지 않았으면(코덱이 안 맞음·HDA 안 씀) 기억하지 않는다. 스피커에서 소리가 나는지는 알 길이 없어 "됨" 은 잠정이다 (귀 확인 뒤 `Protected=1`).
pub fn sound_result(info: &str) {
    // SAFETY: `sound_block` 이 'static 으로 둔 묶음 (풀지 않음)
    let Some(set) = (unsafe { SOUND_SET.load(Ordering::Acquire).as_ref() }) else { return };
    let reg = SOUND_REG.load(Ordering::Relaxed);
    let word = |o: Option<bool>| match o {
        Some(true) => "good",
        Some(false) => "fail",
        None => "none",
    };
    let first = set.outcome(reg);
    note!(
        "DRVM.sound start res={} why={} slot={} hda_info_blk={} blkfail={} others={}/{}/{}",
        word(first),
        match first {
            Some(true) => "block_ran_codec_setup",
            Some(false) => "block_failed_same_boot_built_in",
            None if reg == usize::MAX => "no_block_loaded",
            None => "block_not_asked (codec not served)",
        },
        reg as isize,
        u8::from(info.contains(" blk")),
        u8::from(info.contains(" blkfail")),
        word(set.outcome(1)),
        word(set.outcome(2)),
        word(set.outcome(3))
    );
    match first {
        Some(true) => blocks::mark(CLASS_SOUND, true, ""),
        Some(false) => blocks::mark(CLASS_SOUND, false, "init"),
        None => {}
    }
}

// ---------------------------------------------------------------- TOUCH
static TOUCH_SLOT: TouchSlot = TouchSlot::new();
static TOUCH_BLOCKS: TouchBlocks = TouchBlocks::new(&TOUCH_SLOT);
static TOUCH_GUARD: Guard = Guard::new();
static TOUCH_USED: AtomicBool = AtomicBool::new(false);
static TOUCH_SEEN: AtomicBool = AtomicBool::new(false);
/// 붙여 보기(= 블록 `probe`)에 걸어 두는 감시 시간 (초) — 찾기는 2 초 안에 끝나야 하므로 넉넉한 쪽 (무선랜 블록 켜기와 같은 값)
const TOUCH_WATCHDOG_S: usize = 30;

/// 후보 하나가 쓰는 표시·기억 (후보 번호 = `TOUCH_BLOCKS.add` 순서)
struct TouchMeta {
    file: Name,
    sha: [u8; 32],
    /// `blocks::memo_new` 가 만든 `PCMEM.INI` 기억 자리 (그 후보가 붙을 때 `blocks::select`)
    memo: *mut (),
}

static TOUCH_META: [AtomicPtr<TouchMeta>; drvmgr::touch::MAX_CANDS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; drvmgr::touch::MAX_CANDS];

/// `DRV\TOUCH\` 의 블록들을 올려 후보로 모아 `hal::uefi::i2ctp::set_block_source` 에 건다 (컨트롤러 ACPI 이름은 `init` 이 훑은 뒤에야 알아 이름으로 고름).
/// 어느 후보를 붙일지는 `init_i2c` 안에서 정해지므로, "시도 중" 표시·감시 타이머·결과 기억 자리는 그때 [`touch_notify`] 가 그 후보에 맞게 건다.
fn touch_blocks(t: &BspToken, v: &BootVol) {
    let (names, n) = blocks::dirs(t, v, CLASS_TOUCH);
    if n == 0 {
        note!("DRVM.find class=TOUCH blocks=0 (no DRV\\TOUCH folder - built-in driver only)");
        return;
    }
    for d in &names[..n] {
        let Some((_, b)) = blocks::read_ini(t, v, CLASS_TOUCH, *d) else { continue };
        let Some(bi) = blocks::leak(t, b) else { return };
        let bi: &'static BlockIni = bi;
        note!("DRVM.find class=TOUCH block={} acpi={} drvs={}", d, bi.other.iter().flatten().filter_map(|o| o.acpi_hid()).next().unwrap_or("-"), bi.drvs().len());
        let Some(p) = blocks::prepare(t, v, CLASS_TOUCH, *d, bi, (0, 0), (0, 0)) else { continue };
        for pk in p.picked.iter().flatten() {
            let Some(code) = blocks::code_mem(t, pk.bytes, pk.cand.file) else { continue };
            // 올리기 때 표시 (진입점이 돌아오지 않는 블록)
            TOUCH_GUARD.arm(t, CLASS_TOUCH, (0, 0), &pk.sha);
            TOUCH_GUARD.begin();
            // SAFETY: `code` 는 방금 잡은 실행 메모리(풀지 않음). `pk.bytes` 는 `boot::pick` 이 지문을 확인한 파일
            let r = unsafe { drvmgr::touch::load_touch(pk.bytes, code) };
            TOUCH_GUARD.end();
            match r {
                Ok(l) => {
                    note!("DRVM.load file={} res=ok abi={} class=touch name=\"{}\" image={}B at={:#x} why={}", pk.cand.file, l.abi, l.name, l.image_size, l.base, pk.cand.why.word());
                    let idx = TOUCH_BLOCKS.len();
                    if idx >= drvmgr::touch::MAX_CANDS {
                        continue;
                    }
                    let memo = blocks::memo_new(t, v, CLASS_TOUCH, &p, pk.cand.file, pk.sha).unwrap_or(core::ptr::null_mut());
                    let Some(meta) = blocks::leak(t, TouchMeta { file: pk.cand.file, sha: pk.sha, memo }) else { continue };
                    if TOUCH_BLOCKS.add(Cand { loaded: l, files: p.files, ini: bi }) {
                        TOUCH_META[idx].store(meta, Ordering::Release);
                    }
                }
                Err(e) => note!("DRVM.load file={} res=fail why={} sha={}", pk.cand.file, e.word(), drvmgr::sha256::Short(pk.sha)),
            }
        }
    }
    // 올리기 때 쓴 표시는 `end` 로 이미 지웠다. 찾기 때 표시·감시는 후보가 정해지는 순간 `touch_notify` 가 건다
    if TOUCH_BLOCKS.is_empty() {
        TOUCH_GUARD.disarm();
        note!("DRVM.touch candidates=0 -> built-in driver only");
        return;
    }
    TOUCH_BLOCKS.set_notify(touch_notify);
    hal::uefi::i2ctp::set_block_source(t, &TOUCH_BLOCKS);
    note!("DRVM.touch candidates={} (the block is picked by the controller's ACPI name)", TOUCH_BLOCKS.len());
}

/// 컨트롤러 이름이 맞는 후보 `i` 를 붙여 보기 직전 (메인 코어, `init_i2c` 안): 그 파일의 "시도 중" 표시와 감시 타이머를 건다.
/// 블록 `probe` 가 돌아오지 않으면 펌웨어가 PC 를 다시 시작하고, 다음 부팅은 표시가 남은 이 파일을 건너뛰어 붙박이 길로 간다.
fn touch_notify(i: usize) {
    let Some(m) = (unsafe { TOUCH_META.get(i).and_then(|a| a.load(Ordering::Acquire).as_ref()) }) else { return };
    TOUCH_GUARD.retarget(CLASS_TOUCH, (0, 0), &m.sha);
    TOUCH_GUARD.begin();
    TOUCH_GUARD.watchdog_on(TOUCH_WATCHDOG_S);
    blocks::select(CLASS_TOUCH, m.memo);
    note!("DRVM.touch try file={} watchdog={}s", m.file, TOUCH_WATCHDOG_S);
}

/// `init_i2c` 앞뒤 (메인 코어, 부팅). 끝날 때: 감시 타이머를 풀고 "시도 중" 표시를 지운다 (붙여 보지 않았으면 아무 일도 없음).
pub fn touch_try(begin: bool) {
    if begin || TOUCH_BLOCKS.tried().is_none() {
        return; // 표시·감시는 후보가 정해질 때 `touch_notify` 가 건다
    }
    TOUCH_GUARD.watchdog_off();
    TOUCH_GUARD.end();
}

/// `init_i2c` 가 끝난 뒤: 블록이 읽고 있나 (`p.blk == 1`) — 그러면 보고가 하나라도 오면 "됨" 으로 기억한다.
/// 이름이 맞아 붙여 봤는데 못 켰으면(`blk` < 0, 맞는 블록 없음 -100 은 제외) 그 파일을 이 PC 에서 안 되는 것으로 기억한다 (같은 부팅은 붙박이가 이어받음).
pub fn touch_used(blk: i32) {
    TOUCH_USED.store(blk == 1, Ordering::Release);
    if blk < 0 && blk != drvmgr::touch::NO_BLOCK && TOUCH_BLOCKS.tried().is_some() {
        blocks::mark(CLASS_TOUCH, false, "probe");
    }
}

/// 메인 고리: 터치패드 블록이 보고를 하나라도 받았으면 "됨", 보고 없이 블록이 죽었으면 "안 됨" 으로 기억 (한 번, 원자값만 읽음)
pub fn touch_tick() {
    if !TOUCH_USED.load(Ordering::Acquire) || TOUCH_SEEN.load(Ordering::Relaxed) {
        return;
    }
    let s = hal::uefi::i2ctp::stat();
    if s.reports >= 1 {
        TOUCH_SEEN.store(true, Ordering::Relaxed);
        blocks::mark(CLASS_TOUCH, true, "");
    } else if s.errors >= 1000 {
        // 블록이 죽었거나 지킴이가 멈춘 표시 (`hal::uefi::i2ctp` 가 오류 수에 1000 을 더함) — 이 부팅은 터치패드 없음
        TOUCH_SEEN.store(true, Ordering::Relaxed);
        blocks::mark(CLASS_TOUCH, false, "dead");
    }
}

// ---------------------------------------------------------------- BOARD
/// 실제 포트·시계 (허락하지 않는 포트는 `hal` 이 거른다)
struct RealIo;

impl BoardIo for RealIo {
    fn inb(&self, port: u16) -> u8 {
        hal::uefi::board_inb(port)
    }
    fn inw(&self, port: u16) -> u16 {
        hal::uefi::board_inw(port)
    }
    fn inl(&self, port: u16) -> u32 {
        hal::uefi::board_inl(port)
    }
    fn outb(&self, port: u16, v: u8) {
        hal::uefi::board_outb(port, v)
    }
    fn outw(&self, port: u16, v: u16) {
        hal::uefi::board_outw(port, v)
    }
    fn outl(&self, port: u16, v: u32) {
        hal::uefi::board_outl(port, v)
    }
    // 지금 블록은 MMIO 를 쓰지 않는다 — 허락하지 않는다
    fn mmio_r32(&self, _: u64) -> u32 {
        0
    }
    fn mmio_w32(&self, _: u64, _: u32) {}
    fn ms(&self) -> u32 {
        let hz = TSC_HZ.load(Ordering::Relaxed).max(1000);
        (hal::time::tsc() / (hz / 1000)) as u32
    }
    fn delay_us(&self, us: u32) {
        let hz = TSC_HZ.load(Ordering::Relaxed).max(1_000_000);
        let end = hal::time::tsc().wrapping_add(u64::from(us) * (hz / 1_000_000));
        while (hal::time::tsc().wrapping_sub(end) as i64) < 0 {
            core::hint::spin_loop();
        }
    }
    fn log(&self, line: &[u8]) {
        if let Ok(s) = core::str::from_utf8(line) {
            note!("BOARD.blk {}", s);
        }
    }
}

static REAL_IO: RealIo = RealIo;
static BOARD_GUARD: Guard = Guard::new();
static BOARD_BLK: AtomicPtr<BoardBlock> = AtomicPtr::new(core::ptr::null_mut());
/// 열 확인 한 걸음이 블록 값으로 끝난 적이 있다 (그러면 "됨" 으로 기억)
static BOARD_THERM_OK: AtomicBool = AtomicBool::new(false);
static BOARD_THERM_SEEN: AtomicBool = AtomicBool::new(false);
/// 고른 블록이 열 확인을 맡는다 (안 맡으면 부팅이 끝나 고리가 돌기 시작한 것만으로 "됨")
static BOARD_HAS_THERM: AtomicBool = AtomicBool::new(false);

#[allow(unsafe_code)]
fn blk() -> Option<&'static BoardBlock> {
    // SAFETY: `board_block` 가 한 번 넣어 둔 상자 (끝까지 산다) 또는 널
    unsafe { BOARD_BLK.load(Ordering::Acquire).as_ref() }
}

fn hook_power_off(a: &board_hook::OffInfo, wait_ms: u32) -> HookOff {
    let Some(b) = blk() else { return HookOff::NotMine };
    let i = OffInfo { smi: a.smi, enable: a.enable, evt_len: a.evt_len, evt: a.evt, cnt: a.cnt, gpe: a.gpe, gpe_len: a.gpe_len, slp: [a.slp.0, a.slp.1], wait_ms };
    if b.power_off(&i) == PowerOff::Done { HookOff::Done } else { HookOff::NotMine }
}

fn hook_thermal(temp: i32, now: u32, top: u32, floor: u32) -> Option<u32> {
    let r = blk()?.thermal(&ThermIn { temp_c: temp, now, top, floor }, 1000);
    if r.is_some() {
        BOARD_THERM_OK.store(true, Ordering::Release);
    }
    r
}

fn hook_wifi(op: u32) -> i32 {
    blk().and_then(|b| b.wifi_switch(op)).unwrap_or(-1)
}

/// 기종 블록이 열 확인을 한 번이라도 해냈으면 기억 (메인 고리가 부름)
pub fn board_tick() {
    if BOARD_BLK.load(Ordering::Acquire).is_null() {
        return;
    }
    if (BOARD_THERM_OK.load(Ordering::Acquire) || !BOARD_HAS_THERM.load(Ordering::Relaxed)) && !BOARD_THERM_SEEN.swap(true, Ordering::Relaxed) {
        blocks::mark(CLASS_BOARD, true, "");
    }
}

/// 이 PC 의 사실 (SMBIOS·호스트 브리지·소리·무선 장치의 하위 번호)
fn gather_facts(t: &BspToken) -> BoardFacts {
    let mut f = BoardFacts::EMPTY;
    if let Some(s) = hal::uefi::smbios_structs(t) {
        dboard::smbios_facts(s, &mut f);
    }
    let [host, audio] = hal::uefi::board_pci_subs();
    f.sub_host = host;
    f.sub_audio = audio;
    let mut pcis = [None; 256];
    let np = hal::uefi::bus::pci_devices(t, &mut pcis);
    if let Some(d) = io_boot::wifi_present(&pcis[..np]).dev {
        f.sub_wifi = d.cfg_read32(t, 0x2C).unwrap_or(0);
    }
    f
}

/// 블록이 오류를 냈다: 내장 처리가 맡는다 (같은 부팅). 이 PC 의 기억에 "안 됨" 으로 적는다 (기다리지 않는 쓰기)
fn board_failed(t: &BspToken, v: &BootVol, p: &blocks::Prep, file: Name, sha: [u8; 32], why: &str) {
    blocks::register(t, v, CLASS_BOARD, p, file, sha);
    blocks::mark(CLASS_BOARD, false, why);
}

/// `DRV\BOARD\` 의 블록들을 `Ids=`(SMBIOS·하위 회사) 점수 순으로 `probe` 해 보고, 처음 "내 일" 이라는 블록의 계획을 `hal::board_hook` 에 건다.
fn board_block(t: &BspToken, v: &BootVol) {
    let (names, n) = blocks::dirs(t, v, CLASS_BOARD);
    if n == 0 {
        note!("DRVM.find class=BOARD blocks=0 (no DRV\\BOARD folder - built-in board table only)");
        return;
    }
    let f = gather_facts(t);
    note!(
        "DRVM.board facts vendor=\"{}\" product=\"{}\" sub_host={:#010x} sub_audio={:#010x} sub_wifi={:#010x}",
        core::str::from_utf8(drvabi::board::cstr(&f.smbios_vendor)).unwrap_or("?"),
        core::str::from_utf8(drvabi::board::cstr(&f.smbios_product)).unwrap_or("?"),
        f.sub_host,
        f.sub_audio,
        f.sub_wifi
    );
    // 점수 순 (같으면 폴더 순서)
    let mut cands: [Scored; MAX_BOARD] = [(0, 0, None); MAX_BOARD];
    let mut k = 0;
    for (i, d) in names[..n].iter().enumerate() {
        let Some((text, b)) = blocks::read_ini(t, v, CLASS_BOARD, *d) else { continue };
        let score = core::str::from_utf8(text).map_or(0, |s| dboard::ids_score(s, &f));
        note!("DRVM.board block={} score={}", d, score);
        if score > 0 && k < cands.len() {
            cands[k] = (score, i, Some((text, b)));
            k += 1;
        }
    }
    cands[..k].sort_unstable_by_key(|a| core::cmp::Reverse(a.0));
    for (score, i, ib) in cands[..k].iter() {
        let d = names[*i];
        let Some((_, b)) = ib else { continue };
        let Some(bi) = blocks::leak(t, *b) else { return };
        let bi: &'static BlockIni = bi;
        let Some(p) = blocks::prepare(t, v, CLASS_BOARD, d, bi, (0, 0), (0, 0)) else { continue };
        for pk in p.picked.iter().flatten() {
            let Some(code) = blocks::code_mem(t, pk.bytes, pk.cand.file) else { continue };
            BOARD_GUARD.arm(t, CLASS_BOARD, (0, 0), &pk.sha);
            BOARD_GUARD.begin(); // 올리기·probe 가 돌아오지 않으면 다음 부팅이 이 파일을 건너뛴다
            BOARD_GUARD.watchdog_on(30); // 펌웨어 감시: 30 초 안에 못 돌아오면 다시 시작 (다음 부팅은 이 파일을 건너뜀)
            // SAFETY: `code` 는 방금 잡은 실행 메모리(풀지 않음). `pk.bytes` 는 `boot::pick` 이 지문을 확인한 파일
            let r = unsafe { drvmgr::load::load(pk.bytes, code, CLASS_BOARD) };
            let l = match r {
                Ok(l) => l,
                Err(e) => {
                    BOARD_GUARD.end();
                    BOARD_GUARD.watchdog_off();
                    note!("DRVM.load file={} res=fail why={} sha={}", pk.cand.file, e.word(), drvmgr::sha256::Short(pk.sha));
                    continue;
                }
            };
            note!("DRVM.load file={} res=ok abi={} class=board name=\"{}\" image={}B at={:#x} why={}", pk.cand.file, l.abi, l.name, l.image_size, l.base, pk.cand.why.word());
            let (Some(slot), Some(files)) = (blocks::leak(t, HostSlot::new(&REAL_IO)), blocks::leak(t, p.files)) else {
                BOARD_GUARD.end();
                BOARD_GUARD.watchdog_off();
                return;
            };
            let slot: &'static HostSlot = slot.init();
            let files: &'static drvabi::DrvFiles = files;
            // SAFETY: `l.api` 는 `load` 가 `check_fns` 로 확인한 BOARD 표. `files` 는 'static
            let blkr = unsafe { BoardBlock::open(l.api, slot, files) };
            let blk = match blkr {
                Ok(b) => b,
                Err(e) => {
                    BOARD_GUARD.end();
                    BOARD_GUARD.watchdog_off();
                    note!("DRVM.board open res=fail code={} file={}", e, pk.cand.file);
                    board_failed(t, v, &p, pk.cand.file, pk.sha, "open");
                    continue;
                }
            };
            let pr = blk.probe(&f);
            BOARD_GUARD.end();
            BOARD_GUARD.watchdog_off();
            match pr {
                Probe::Mine(plan) => {
                    let (Some(bb), Some(hk)) = (
                        blocks::leak(t, blk),
                        blocks::leak(
                            t,
                            BoardHooks {
                                off_mode: plan.off_mode,
                                off_wait_ms: plan.off_wait_ms,
                                power_off: Some(hook_power_off),
                                thermal: (plan.flags & PLAN_THERMAL != 0).then_some(hook_thermal as board_hook::ThermalFn),
                                wifi_switch: (plan.flags & PLAN_WIFI_SWITCH != 0).then_some(hook_wifi as fn(u32) -> i32),
                            },
                        ),
                    ) else {
                        return;
                    };
                    BOARD_HAS_THERM.store(plan.flags & PLAN_THERMAL != 0, Ordering::Relaxed);
                    BOARD_BLK.store(core::ptr::from_mut(bb), Ordering::Release);
                    let hk: &'static BoardHooks = hk;
                    board_hook::set_hooks(hk);
                    blocks::register(t, v, CLASS_BOARD, &p, pk.cand.file, pk.sha);
                    note!("DRVM.board pick file={} score={}", pk.cand.file, score);
                    note!("DRVM.board mine file={} off_mode={} off_wait={}ms thermal={} wifi_switch={}", pk.cand.file, plan.off_mode, plan.off_wait_ms, u8::from(plan.flags & PLAN_THERMAL != 0), u8::from(plan.flags & PLAN_WIFI_SWITCH != 0));
                    return;
                }
                Probe::NotMine => note!("DRVM.board file={} probe=not_mine", pk.cand.file),
                Probe::Failed(e) => {
                    note!("DRVM.board file={} probe=fail code={}", pk.cand.file, e);
                    board_failed(t, v, &p, pk.cand.file, pk.sha, "probe");
                }
            }
        }
    }
    note!("DRVM.board res=none (no block took this PC - built-in board table)");
}

// ---------------------------------------------------------------- LAN
/// `DRV\LAN\` 의 블록 하나를 올려 `io_boot::set_lan_block` 으로 건넨다 (이 PC 의 PCI 랜카드를 맡는 블록만 읽는다).
/// 카드를 켜는 일(펌웨어 떼기·DMA·블록 `start`)은 IO 쪽 `start_mode` 가 하고, 블록이 안 되면 같은 부팅에서 내장 드라이버로 간다.
fn lan_block(t: &BspToken, v: &BootVol) {
    let (names, n) = blocks::dirs(t, v, CLASS_LAN);
    if n == 0 {
        note!("DRVM.find class=LAN blocks=0 (no DRV\\LAN folder - built-in driver only)");
        return;
    }
    let mut pcis = [None; 256];
    let np = hal::uefi::bus::pci_devices(t, &mut pcis);
    let Some(dev) = io_boot::lan_present(&pcis[..np]) else {
        note!("DRVM.find class=LAN blocks={} (no PCI wired card the built-in driver can run - skip)", n);
        return;
    };
    let chip = (dev.vendor, dev.device);
    for d in &names[..n] {
        let Some((_, b)) = blocks::read_ini(t, v, CLASS_LAN, *d) else { continue };
        if !b.serves(chip.0, chip.1) {
            continue;
        }
        let Some(bi) = blocks::leak(t, b) else { return };
        let bi: &'static BlockIni = bi;
        let (sv, sd) = dev.subsystem(t);
        note!("DRVM.find class=LAN chip={:04x}:{:04x} block={} drvs={}", chip.0, chip.1, d, bi.drvs().len());
        let Some(p) = blocks::prepare(t, v, CLASS_LAN, *d, bi, chip, (sv, sd)) else { return };
        for pk in p.picked.iter().flatten() {
            let Some(code) = blocks::code_mem(t, pk.bytes, pk.cand.file) else { continue };
            LAN_GUARD.arm(t, CLASS_LAN, chip, &pk.sha);
            LAN_GUARD.begin();
            // SAFETY: `code` 는 방금 잡은 실행 메모리(풀지 않음). `pk.bytes` 는 `boot::pick` 이 지문을 확인한 파일
            let r = unsafe { drvmgr::lan::load_lan(pk.bytes, code) };
            LAN_GUARD.end();
            let l = match r {
                Ok(l) => l,
                Err(e) => {
                    note!("DRVM.load file={} res=fail why={} sha={}", pk.cand.file, e.word(), drvmgr::sha256::Short(pk.sha));
                    continue;
                }
            };
            if !drvmgr::lan::pci_match(l.ids, chip.0, chip.1) {
                note!("DRVM.load file={} res=fail why=ids (the table inside the file does not serve {:04x}:{:04x})", pk.cand.file, chip.0, chip.1);
                continue;
            }
            note!("DRVM.load file={} res=ok abi={} class=lan name=\"{}\" image={}B at={:#x} why={}", pk.cand.file, l.abi, l.name, l.image_size, l.base, pk.cand.why.word());
            let (Some(files), Some(fname), Some(bname)) = (blocks::leak(t, p.files), leak_str(t, pk.cand.file.as_str()), leak_str(t, d.as_str())) else { return };
            let files: &'static drvabi::DrvFiles = files;
            let Some(plan) = blocks::leak(t, io_boot::LanPlan { chip, sha: pk.sha, init: io_boot::LanBlockInit { api: l.api, files, name: bname, file: fname, guard: Some(io_boot::lan_try_guard) } }) else { return };
            let plan: &'static io_boot::LanPlan = plan;
            io_boot::set_lan_block(plan);
            blocks::register(t, v, CLASS_LAN, &p, pk.cand.file, pk.sha);
            LAN_PLANNED.store(true, Ordering::Release);
            note!("DRVM.lan pick file={} why={} chip={:04x}:{:04x} sha={}", pk.cand.file, pk.cand.why.word(), chip.0, chip.1, drvmgr::sha256::Short(pk.sha));
            note!("DRVM.lan plan=set file={} (IO core starts the card with it; built-in driver takes over in the same boot if it fails)", pk.cand.file);
            return;
        }
    }
}

static LAN_GUARD: Guard = Guard::new();
static LAN_PLANNED: AtomicBool = AtomicBool::new(false);

/// 글을 움직이지 않는 메모리에 복사해 `'static` 으로
fn leak_str(t: &BspToken, s: &str) -> Option<&'static str> {
    let m = hal::uefi::alloc_pages(t, s.len().max(1), false)?;
    m[..s.len()].copy_from_slice(s.as_bytes());
    core::str::from_utf8(&m[..s.len()]).ok()
}

/// 메인 고리: 유선랜 블록 결과를 PC 기억에 (한 번씩 — 켜기 실패·지킴이가 멈춤 = 안 됨, IP 를 받음 = 됨)
pub fn lan_tick() {
    if !LAN_PLANNED.load(Ordering::Acquire) {
        return;
    }
    let r = io_boot::lan_block_result();
    if let Some(why) = r.start_fail {
        blocks::mark(CLASS_LAN, false, why);
    } else if r.slow {
        blocks::mark(CLASS_LAN, false, "slow");
    } else if r.ip {
        blocks::mark(CLASS_LAN, true, "");
    }
}

// ---------------------------------------------------------------- SOUND, USB 변형 (`DRV\SOUND\USBAUDIO\`)
/// "시도 중" 표시 + 감시 타이머 — 올리기·`open`·부팅 열거 중의 `plan` 둘레에서만 (IO 코어에서는 펌웨어를 부르지 않으므로 `UsbSoundSet` 이 부팅 열거 동안만 부른다)
static USBSND_GUARD: SoundGuard = SoundGuard::new();
static USBSND_SET: AtomicPtr<UsbSoundSet> = AtomicPtr::new(core::ptr::null_mut());
/// 이미 "됨/안 됨" 을 적었다 (한 부팅에 한 번)
static USBSND_DONE: AtomicBool = AtomicBool::new(false);
/// "됨" 으로 보기까지 보낸 TD 수 (전속 1 ms 에 하나 → 약 2 초)
const USBSND_GOOD_TDS: u32 = 2000;

/// `DRV\SOUND\` 안에서 `Ids=` 에 USB 칸(`USBCLASS:`·`USB:`)이 있는 블록을 올려 `io_boot::set_usb_sound_hook` 에 건다 (USB 를 넘겨받기 전, 메인 코어).
/// 블록 파일이 없거나 안 맞거나 `open` 이 안 되면 아무것도 걸지 않는다 → 내장 USB 오디오 해석이 그대로 맡는다. 지금은 USB 블록을 하나만 올린다
/// ("시도 중" 표시 한 칸). 소리가 나는 길(등시성 일정)은 블록과 상관없다.
fn usb_sound_blocks(t: &BspToken, v: &BootVol) {
    let (names, n) = blocks::dirs(t, v, CLASS_SOUND);
    let guard: &'static SoundGuard = &USBSND_GUARD;
    let mut set = UsbSoundSet::new(Some(guard));
    for d in &names[..n] {
        let Some((text, b)) = blocks::read_ini(t, v, CLASS_SOUND, *d) else { continue };
        let ids = UsbMatch::parse(text);
        if !ids.is_usb() {
            continue;
        }
        if !set.is_empty() {
            note!("DRVM.usbsound find block={} res=skip why=only_one_usb_block", d);
            continue;
        }
        let Some(bi) = blocks::leak(t, b) else { break };
        let bi: &'static BlockIni = bi;
        note!("DRVM.usbsound find block={} usb_ids={}+{} drvs={}", d, ids.n_dev, ids.n_cls, bi.drvs().len());
        let Some(p) = blocks::prepare(t, v, CLASS_SOUND, *d, bi, (0, 0), (0, 0)) else { continue };
        for pk in p.picked.iter().flatten() {
            let Some(code) = blocks::code_mem(t, pk.bytes, pk.cand.file) else { continue };
            guard.arm(t, (0, 0), &pk.sha);
            guard.begin();
            // SAFETY: `code` 는 방금 잡은 실행 메모리(풀지 않음). `pk.bytes` 는 `boot::pick` 이 지문을 확인한 파일
            let r = unsafe { drvmgr::usbsound::load_usb_sound(pk.bytes, code) };
            guard.end();
            let l = match r {
                Ok(l) => l,
                Err(e) => {
                    note!("DRVM.load file={} res=fail why={} sha={}", pk.cand.file, e.word(), drvmgr::sha256::Short(pk.sha));
                    continue;
                }
            };
            note!("DRVM.load file={} res=ok abi={} class=usbsound name=\"{}\" image={}B at={:#x} why={}", pk.cand.file, l.abi, l.name, l.image_size, l.base, pk.cand.why.word());
            let (Some(ub), Some(files)) = (blocks::leak(t, UsbSoundBlock::new(l.api)), blocks::leak(t, p.files)) else { return };
            let files: &'static drvabi::DrvFiles = files;
            // SAFETY: `leak` 가 둔 움직이지 않는 자리 — `open` 은 자리가 'static 이기를 바란다 (블록이 호스트 표 주소를 기억함)
            let ub: &'static mut UsbSoundBlock = ub;
            guard.begin();
            let o = ub.open(files);
            guard.end();
            match o {
                Ok(open) => {
                    set.push(ids, open);
                    // 결과 기억 자리는 USB 전용 칸 (HDA 소리 블록과 따로). 장치는 아직 모르므로 칩 열쇠는 (0,0)
                    if let Some(m) = blocks::memo_new(t, v, CLASS_SOUND, &p, pk.cand.file, pk.sha) {
                        blocks::select(blocks::USB_SLOT, m);
                    }
                    note!("DRVM.usbsound pick block={} file={} why={}", d, pk.cand.file, pk.cand.why.word());
                    break;
                }
                Err(e) => note!("DRVM.usbsound open res=fail code={} file={}", e, pk.cand.file),
            }
        }
    }
    if set.is_empty() {
        return;
    }
    let Some(set) = blocks::leak(t, set) else { return };
    let set: &'static UsbSoundSet = set;
    USBSND_SET.store(core::ptr::from_ref(set).cast_mut(), Ordering::Release);
    // SAFETY: 메인 코어(BSP)에서, USB 열거(`Storage::start*`)가 시작되기 전에, IO 코어가 돌기 전에 (부팅 순서가 보장)
    unsafe { io_boot::set_usb_sound_hook(Some(set)) };
    note!("DRVM.usbsound hook=set blocks={} (USB audio: block plan first, built-in on any failure; isochronous schedule stays in the host)", set.len());
}

/// USB 열거가 끝났다 (`try_usbio` 가 `Storage::start*` 를 부른 뒤, 메인 코어): 이 뒤의 `plan`(뒤에 꽂힌 장치, IO 코어)은 표시·감시 타이머를 쓰지 않는다.
pub fn usb_sound_boot_done() {
    // SAFETY: `usb_sound_blocks` 가 'static 으로 둔 묶음 (풀지 않음)
    if let Some(set) = unsafe { USBSND_SET.load(Ordering::Acquire).as_ref() } {
        set.boot_done();
    }
}

/// 메인 고리 (프레임마다, 원자값만 읽음): USB 소리 블록 결과를 한 번 PC 기억에.
/// "됨" = 블록 계획으로 장치를 켜고 TD 2000 개를 언더런·끝점 되살림 없이 보냄. "안 됨" = 계획 거부·시작 실패·그 구간의 언더런/되살림.
pub fn usb_sound_tick(st: &io_boot::Storage) {
    // SAFETY: 위와 같다
    let Some(set) = (unsafe { USBSND_SET.load(Ordering::Acquire).as_ref() }) else { return };
    if USBSND_DONE.load(Ordering::Relaxed) {
        return;
    }
    let (refused, plan_fail) = (set.tally.plan_refused.load(Ordering::Relaxed), set.tally.plan_fail.load(Ordering::Relaxed));
    if plan_fail > 0 {
        USBSND_DONE.store(true, Ordering::Relaxed);
        note!("DRVM.usbsound result res=fail why={}", if refused > 0 { "plan_refused" } else { "plan" });
        blocks::mark(blocks::USB_SLOT, false, if refused > 0 { "refused" } else { "plan" });
        return;
    }
    let Some(port) = st.audio_port() else { return };
    let (via, start_fail, tds, under, recov) = port.block_stats();
    if !via {
        return;
    }
    if start_fail > 0 {
        USBSND_DONE.store(true, Ordering::Relaxed);
        note!("DRVM.usbsound result res=fail why=start");
        blocks::mark(blocks::USB_SLOT, false, "start");
    } else if tds >= USBSND_GOOD_TDS {
        USBSND_DONE.store(true, Ordering::Relaxed);
        if under == 0 && recov == 0 {
            note!("DRVM.usbsound result res=good tds={}", tds);
            blocks::mark(blocks::USB_SLOT, true, "");
        } else {
            note!("DRVM.usbsound result res=fail why=underrun tds={} under={} recov={}", tds, under, recov);
            blocks::mark(blocks::USB_SLOT, false, "underrun");
        }
    }
}

// ---------------------------------------------------------------- WIFI, USB 동글 변형 (`DRV\WIFI\MT7610U\`)
/// 카드 목록에 올릴 USB 무선 동글 하나 (펌웨어가 본 USB 장치 중 `DRV\WIFI\` 의 USB 블록이 맡는 것)
#[derive(Clone, Copy, Debug)]
pub struct UsbDongle {
    pub vid: u16,
    pub pid: u16,
    /// 열거 위치 (루트 포트 1부터, 경로 문자열) — 카드 번호 `vvvv:pppp@usb:p<포트>.<경로>`
    pub port: u8,
    pub route: u32,
    /// 그 블록의 가장 높은 판
    pub ver: u32,
}

/// USB 블록이 맡는 칩 이름 (카드 목록에 'static 으로 보임)
fn leak_name(t: &BspToken, n: Name) -> &'static str {
    leak_str(t, n.as_str()).unwrap_or("USB Wi-Fi")
}

/// 펌웨어가 본 USB 장치 중 USB 무선 블록이 맡는 동글을 모은다 (부팅 때, 메인 코어, USB 를 넘겨받기 전 — 장치와 통신하지 않음). 모은 수
pub fn usb_wifi_dongles(t: &BspToken, v: &BootVol, out: &mut [Option<(UsbDongle, &'static str)>]) -> usize {
    let (names, n) = blocks::dirs(t, v, CLASS_WIFI);
    let mut inis: [Option<(Name, &'static [u8], u32)>; 4] = [None; 4];
    let mut ni = 0;
    for d in &names[..n] {
        let Some((text, b)) = blocks::read_ini(t, v, CLASS_WIFI, *d) else { continue };
        if b.class != CLASS_WIFI || drvmgr::usbwifi::ini_usb_ids(text) == 0 || ni == inis.len() {
            continue;
        }
        inis[ni] = Some((*d, text, b.drvs().iter().map(|e| e.version).max().unwrap_or(0)));
        ni += 1;
    }
    if ni == 0 {
        return 0;
    }
    let mut usbs: [Option<hal::uefi::bus::UsbIface>; 64] = [None; 64];
    let nu = hal::uefi::bus::usb_interfaces(t, &mut usbs);
    let mut k = 0;
    for u in usbs[..nu].iter().flatten() {
        let Some((blk, _, ver)) = inis[..ni].iter().flatten().find(|(_, text, _)| drvmgr::usbwifi::ini_serves_usb(text, u.vendor, u.product)) else { continue };
        let mut ports = [0u8; 8];
        let np = usb_host::devpath::usb_ports(hal::uefi::bus::device_path(t, u.handle), &mut ports);
        let Some((port, route)) = usb_host::devpath::root_route(&ports[..np]) else { continue };
        let dg = UsbDongle { vid: u.vendor, pid: u.product, port, route, ver: *ver };
        // 인터페이스가 여럿인 장치는 한 번만
        if out[..k].iter().flatten().any(|(o, _)| (o.port, o.route) == (port, route)) || k == out.len() {
            continue;
        }
        out[k] = Some((dg, leak_name(t, *blk)));
        k += 1;
    }
    note!("DRVM.usbwifi dongles usb_blocks={} fw_usb_ifaces={} found={}", ni, nu, k);
    k
}

static USBWIFI_PLANNED: AtomicBool = AtomicBool::new(false);
static USBWIFI_GUARD: Guard = Guard::new();

/// `DRV\WIFI\` 안에서 `Ids=` 에 `USB:` 칸이 있는 무선 블록을 올리고 `open` 까지 해서 `io_boot::set_usb_wifi_block` 에 건다 (부팅 때, 메인 코어, USB 를 넘겨받기 전).
/// `chosen` = 고른 무선 카드가 USB 동글이다 (그러면 IO 쪽이 PCIe 무선보다 먼저 켠다). 블록이 없거나 안 되면 아무것도 걸지 않는다 — 지금과 같다.
/// 켜기(1·2 단계)는 동글을 열거한 뒤 `io_boot` 가 "시도 중" 표시 + 30 초 감시 타이머 안에서 한다. 건넸으면 `true`
pub fn usb_wifi_block(t: &BspToken, v: &BootVol, chosen: bool) -> bool {
    let (names, n) = blocks::dirs(t, v, CLASS_WIFI);
    for d in &names[..n] {
        let Some((text, b)) = blocks::read_ini(t, v, CLASS_WIFI, *d) else { continue };
        let nids = drvmgr::usbwifi::ini_usb_ids(text);
        if b.class != CLASS_WIFI || nids == 0 {
            continue;
        }
        let Some(bi) = blocks::leak(t, b) else { return false };
        let bi: &'static BlockIni = bi;
        note!("DRVM.usbwifi find block={} usb_ids={} drvs={} chosen={}", d, nids, bi.drvs().len(), u8::from(chosen));
        let Some(p) = blocks::prepare(t, v, CLASS_WIFI, *d, bi, io_boot::USB_WIFI_KEY, (0, 0)) else { continue };
        let guard: &'static Guard = &USBWIFI_GUARD;
        for pk in p.picked.iter().flatten() {
            let Some(code) = blocks::code_mem(t, pk.bytes, pk.cand.file) else { continue };
            guard.arm(t, CLASS_WIFI, io_boot::USB_WIFI_KEY, &pk.sha);
            guard.begin();
            guard.watchdog_on(SOUND_WATCHDOG_S);
            // SAFETY: `code` 는 방금 잡은 실행 메모리(풀지 않음). `pk.bytes` 는 `boot::pick` 이 지문을 확인한 파일
            let r = unsafe { drvmgr::usbwifi::load_usb_wifi(pk.bytes, code) };
            let l = match r {
                Ok(l) => l,
                Err(e) => {
                    guard.watchdog_off();
                    guard.end();
                    note!("DRVM.load file={} res=fail why={} sha={}", pk.cand.file, e.word(), drvmgr::sha256::Short(pk.sha));
                    continue;
                }
            };
            note!("DRVM.load file={} res=ok abi={} class=usbwifi name=\"{}\" image={}B relocs={} at={:#x} ids={} why={}", pk.cand.file, l.abi, l.name, l.image_size, l.relocs, l.base, l.ids.len(), pk.cand.why.word());
            let (Some(ub), Some(files)) = (blocks::leak(t, drvmgr::usbwifi::UsbWifiBlock::new(l.api, Some(io_boot::usb_wifi_log))), blocks::leak(t, p.files)) else {
                guard.watchdog_off();
                guard.end();
                return false;
            };
            let files: &'static drvabi::DrvFiles = files;
            // `open` 은 자리가 'static 이기를 바란다 (블록이 호스트 표 주소를 기억함). 장치는 만지지 않는다 (자료 파일·표 확인만)
            let ub: &'static mut drvmgr::usbwifi::UsbWifiBlock = ub;
            let o = ub.open(files);
            guard.watchdog_off();
            guard.end();
            let open = match o {
                Ok(o) => o,
                Err(e) => {
                    note!("DRVM.usbwifi open res=fail code={} file={}", e, pk.cand.file);
                    continue;
                }
            };
            let fname = leak_str(t, pk.cand.file.as_str()).unwrap_or("block");
            let label = super::leak_label(t, l.name, pk.cand.file.as_str()).unwrap_or(l.name);
            let Some(plan) = blocks::leak(t, io_boot::UsbWifiPlan { blk: open, ids: l.ids, file: fname, label, sha: pk.sha, chosen }) else { return false };
            let plan: &'static io_boot::UsbWifiPlan = plan;
            io_boot::set_usb_wifi_block(plan);
            blocks::register(t, v, CLASS_WIFI, &p, pk.cand.file, pk.sha);
            USBWIFI_PLANNED.store(true, Ordering::Release);
            note!("DRVM.usbwifi plan=set block={} file={} why={} (IO side starts it after USB enumeration; PCIe Wi-Fi in the same boot if it fails)", d, pk.cand.file, pk.cand.why.word());
            return true;
        }
    }
    false
}

/// 메인 고리 (프레임마다, 원자값만 읽음): USB 무선 블록 결과를 한 번 PC 기억에 (켜기 실패 = 안 됨, 지킴이 결론 = 됨·안 됨)
pub fn usb_wifi_tick() {
    if !USBWIFI_PLANNED.load(Ordering::Acquire) {
        return;
    }
    let r = io_boot::usb_wifi_result();
    match (r.st, r.verdict) {
        (io_boot::UsbWifiSt::Failed, _) => blocks::mark(CLASS_WIFI, false, "start"),
        (io_boot::UsbWifiSt::Ready, 1) => blocks::mark(CLASS_WIFI, true, ""),
        (io_boot::UsbWifiSt::Ready, 2) => blocks::mark(CLASS_WIFI, false, "dev_failed"),
        (io_boot::UsbWifiSt::Ready, 3) => blocks::mark(CLASS_WIFI, false, "no_aps"),
        (io_boot::UsbWifiSt::Ready, 4) => blocks::mark(CLASS_WIFI, false, "no_ip"),
        _ => {}
    }
}
