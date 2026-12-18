// made in Kim.T.W. 수정일 : 2026-12-19
//! 기종 특수 처리 블록(BOARD, 종류 번호 5)의 관리자 쪽 처리. 이 종류를 맡은 일꾼만 이 파일을 고친다 (2026-12-18 나눔).
//!
//! - [`BoardIo`]·[`HostSlot`] — 블록에게 주는 호스트 표(`HostApi`): `ms`·`delay_us`·`log` 와 포트·MMIO 칸(`reserved[0..8]`). 포트는 `BoardIo` 로 가려서 시험이 기록할 수 있다.
//! - [`BoardBlock`] — 올린 블록의 함수 표를 안전하게 부르는 감싸개. 블록이 준 값은 모두 확인하고, 이상하면 `None`/`NotMine`(= 내장 처리로 간다).
//! - [`smbios_facts`] — SMBIOS 구조 표에서 제조사·제품·버전·보드 글을 모아 [`BoardFacts`] 에 넣는다.
//! - [`ids_score`] — `BLOCK.INI` 의 `Ids=` 가 이 PC 와 맞는 정도 (`SMBIOS:<제조사>:<제품>[:<버전>]`, `SUB:<회사>:<장치|*>`, 글자는 `*`·`?` 가능, 대소문자 무시).
//! - [`check_fns`] — 공통 적재기(`load::check_table`)가 BOARD 표의 함수 칸을 확인할 때 쓴다.
//!
//! 블록을 부르는 때: 부팅(고르기·`probe`·무선 켜기)·끝내기·1 초 열 확인 — 프레임 고리와 소리 길에서는 부르지 않는다.

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, Ordering};

use drvabi::board::{BoardApi, BoardFacts, BoardPlan, OffInfo, ThermIn, BOARD_FNS, OFF_DONE, SLOTS};
use drvabi::{ABI_V1, DrvApi, DrvFiles, HOST_MAGIC, HostApi, V1_FN_OFF};

use crate::load::LoadErr;

// ---------------------------------------------------------------- 호스트 표
/// 호스트가 블록에게 허락하는 일 (실기는 x86 포트·펌웨어, 시험은 기록하는 가짜). 모든 함수는 곧 돌아와야 한다.
pub trait BoardIo {
    fn inb(&self, port: u16) -> u8;
    fn inw(&self, port: u16) -> u16;
    fn inl(&self, port: u16) -> u32;
    fn outb(&self, port: u16, v: u8);
    fn outw(&self, port: u16, v: u16);
    fn outl(&self, port: u16, v: u32);
    /// 물리 주소 MMIO (호스트가 허락한 곳만, 아니면 0·버림). 지금 블록은 쓰지 않는다
    fn mmio_r32(&self, addr: u64) -> u32;
    fn mmio_w32(&self, addr: u64, v: u32);
    fn ms(&self) -> u32;
    fn delay_us(&self, us: u32);
    /// 기록 한 줄 (UTF-8)
    fn log(&self, line: &[u8]);
}

/// 블록에게 주는 호스트 표와 그 주인. 한 번 만들고 `init` 한 뒤 프로그램 끝까지 둔다 (블록이 `ctx` 를 기억한다).
pub struct HostSlot {
    host: HostApi,
    io: &'static dyn BoardIo,
    /// 블록이 패닉을 알렸다 (그 뒤로는 부르지 않는다)
    dead: AtomicBool,
}

extern "efiapi" fn h_r8(_: *mut c_void, _: u32) -> u8 {
    0
}
extern "efiapi" fn h_r16(_: *mut c_void, _: u32) -> u16 {
    0
}
extern "efiapi" fn h_r32(_: *mut c_void, _: u32) -> u32 {
    0
}
extern "efiapi" fn h_w8(_: *mut c_void, _: u32, _: u8) {}
extern "efiapi" fn h_w16(_: *mut c_void, _: u32, _: u16) {}
extern "efiapi" fn h_w32(_: *mut c_void, _: u32, _: u32) {}
extern "efiapi" fn h_dma_rd(_: *mut c_void, _: usize, out: *mut u8, len: usize) {
    if !out.is_null() && len <= 4096 {
        // SAFETY: 블록이 준 쓰기 칸 — 0 으로 채운다 (BOARD 는 DMA 가 없다)
        unsafe { core::ptr::write_bytes(out, 0, len) };
    }
}
extern "efiapi" fn h_dma_wr(_: *mut c_void, _: usize, _: *const u8, _: usize) {}
extern "efiapi" fn h_dma_addr(_: *mut c_void, _: usize) -> u64 {
    0
}
extern "efiapi" fn h_dma_size(_: *mut c_void) -> usize {
    0
}
extern "efiapi" fn h_fence(_: *mut c_void) {
    core::sync::atomic::fence(Ordering::SeqCst);
}
extern "efiapi" fn h_cfg_r(_: *mut c_void, _: u32) -> u32 {
    0
}
extern "efiapi" fn h_cfg_w(_: *mut c_void, _: u32, _: u32) {}

fn slot<'a>(ctx: *mut c_void) -> Option<&'a HostSlot> {
    // SAFETY: `HostSlot::init` 이 ctx 로 넣은 자기 자신 주소 (프로그램 끝까지 산다). 널이면 None
    unsafe { (ctx as *const HostSlot).as_ref() }
}

extern "efiapi" fn h_ms(ctx: *mut c_void) -> u32 {
    slot(ctx).map_or(0, |s| s.io.ms())
}
extern "efiapi" fn h_delay(ctx: *mut c_void, us: u32) {
    // 블록이 한 번에 오래 붙잡지 못하게 한도를 둔다 (끝내기 기다림 1 초 단위 × 몇 번은 허락)
    if let Some(s) = slot(ctx) {
        s.io.delay_us(us.min(2_000_000));
    }
}
extern "efiapi" fn h_log(ctx: *mut c_void, p: *const u8, len: usize) {
    if let Some(s) = slot(ctx)
        && !p.is_null()
        && len <= 512
    {
        // SAFETY: 블록이 준 글 (길이 한도 안)
        s.io.log(unsafe { core::slice::from_raw_parts(p, len) });
    }
}
extern "efiapi" fn h_fatal(ctx: *mut c_void, p: *const u8, len: usize) {
    if let Some(s) = slot(ctx) {
        s.dead.store(true, Ordering::Release);
        h_log(ctx, p, len);
    }
}
extern "efiapi" fn p_in8(ctx: *mut c_void, port: u16) -> u8 {
    slot(ctx).map_or(0, |s| s.io.inb(port))
}
extern "efiapi" fn p_in16(ctx: *mut c_void, port: u16) -> u16 {
    slot(ctx).map_or(0, |s| s.io.inw(port))
}
extern "efiapi" fn p_in32(ctx: *mut c_void, port: u16) -> u32 {
    slot(ctx).map_or(0, |s| s.io.inl(port))
}
extern "efiapi" fn p_out8(ctx: *mut c_void, port: u16, v: u8) {
    if let Some(s) = slot(ctx) {
        s.io.outb(port, v)
    }
}
extern "efiapi" fn p_out16(ctx: *mut c_void, port: u16, v: u16) {
    if let Some(s) = slot(ctx) {
        s.io.outw(port, v)
    }
}
extern "efiapi" fn p_out32(ctx: *mut c_void, port: u16, v: u32) {
    if let Some(s) = slot(ctx) {
        s.io.outl(port, v)
    }
}
extern "efiapi" fn p_mmio_r(ctx: *mut c_void, addr: u64) -> u32 {
    slot(ctx).map_or(0, |s| s.io.mmio_r32(addr))
}
extern "efiapi" fn p_mmio_w(ctx: *mut c_void, addr: u64, v: u32) {
    if let Some(s) = slot(ctx) {
        s.io.mmio_w32(addr, v)
    }
}

impl HostSlot {
    pub fn new(io: &'static dyn BoardIo) -> Self {
        let mut reserved = [0usize; 16];
        let f: [usize; SLOTS] = [
            p_in8 as *const () as usize,
            p_in16 as *const () as usize,
            p_in32 as *const () as usize,
            p_out8 as *const () as usize,
            p_out16 as *const () as usize,
            p_out32 as *const () as usize,
            p_mmio_r as *const () as usize,
            p_mmio_w as *const () as usize,
        ];
        reserved[..SLOTS].copy_from_slice(&f);
        Self {
            host: HostApi {
                magic: HOST_MAGIC,
                abi_version: ABI_V1,
                size: core::mem::size_of::<HostApi>() as u32,
                _pad: 0,
                ctx: core::ptr::null_mut(),
                r8: h_r8,
                r16: h_r16,
                r32: h_r32,
                w8: h_w8,
                w16: h_w16,
                w32: h_w32,
                dma_read: h_dma_rd,
                dma_write: h_dma_wr,
                dma_addr: h_dma_addr,
                dma_size: h_dma_size,
                ms: h_ms,
                delay_us: h_delay,
                fence: h_fence,
                log: h_log,
                cfg_read: h_cfg_r,
                cfg_write: h_cfg_w,
                fatal: h_fatal,
                reserved,
            },
            io,
            dead: AtomicBool::new(false),
        }
    }

    /// 자기 주소를 `ctx` 로 넣는다 (한 번, 자리가 정해진 뒤). 이 뒤로 옮기면 안 된다.
    pub fn init(&'static mut self) -> &'static HostSlot {
        self.host.ctx = core::ptr::from_mut(self).cast();
        self
    }

    pub fn dead(&self) -> bool {
        self.dead.load(Ordering::Acquire)
    }
}

// ---------------------------------------------------------------- 올린 블록 감싸개
/// 계획 확인 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    /// 이 PC 일이다. 확인을 마친 계획 (이상한 칸은 0 으로 고쳐 있다)
    Mine(BoardPlan),
    NotMine,
    /// 블록 오류 (음수·패닉) — 쓰지 않는다
    Failed(i32),
}

/// 끝내기에서 블록이 한 일
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerOff {
    /// 순서를 했다 (돌아왔다면 안 꺼진 것)
    Done,
    /// 아무것도 안 했다 → 내장 순서로
    NotMine,
}

/// 올린 BOARD 블록
pub struct BoardBlock {
    api: &'static BoardApi,
    slot: &'static HostSlot,
}

impl BoardBlock {
    /// 올린 표(`load::Loaded::api`)로 감싸고 `open` 을 부른다. 0 이 아니면 `Err(번호)`.
    ///
    /// # Safety
    /// `api` 는 `check_fns` 를 통과한 BOARD 표여야 한다 (`load` 가 확인한다). `files` 는 프로그램 끝까지 산다.
    pub unsafe fn open(api: &'static DrvApi, slot: &'static HostSlot, files: &'static DrvFiles) -> Result<Self, i32> {
        // SAFETY: `BoardApi` 는 `DrvApi` 와 같은 크기·머리 (drvabi 의 const 검사), 함수 칸 모양만 다르다
        let api = unsafe { &*(core::ptr::from_ref(api) as *const BoardApi) };
        let r = (api.open)(&slot.host, files);
        if r != 0 {
            return Err(if r < 0 { r } else { -1 });
        }
        Ok(Self { api, slot })
    }

    fn usable(&self) -> bool {
        !self.slot.dead()
    }

    /// 이 PC 가 내 일인가. 계획은 값마다 확인한다: 모르는 끄기 방식·너무 긴 기다림은 0(코어 기본)으로.
    pub fn probe(&self, f: &BoardFacts) -> Probe {
        if !self.usable() {
            return Probe::Failed(-100);
        }
        let mut p = BoardPlan::EMPTY;
        let r = (self.api.probe)(f, &mut p);
        if self.slot.dead() {
            return Probe::Failed(-100);
        }
        match r {
            1 => {
                if p.size < 16 {
                    return Probe::Failed(-101);
                }
                if p.off_mode > drvabi::board::OFF_DIRECT_ONLY {
                    p.off_mode = 0;
                }
                if p.off_wait_ms > 10_000 {
                    p.off_wait_ms = 0;
                }
                Probe::Mine(p)
            }
            0 => Probe::NotMine,
            n => Probe::Failed(n),
        }
    }

    pub fn power_off(&self, info: &OffInfo) -> PowerOff {
        if !self.usable() {
            return PowerOff::NotMine;
        }
        if (self.api.power_off)(info) == OFF_DONE { PowerOff::Done } else { PowerOff::NotMine }
    }

    /// 새 클럭 상한. 블록이 값을 주지 않거나(0·음수) 범위 밖이면 `None` (확인은 부르는 쪽 `hal::board_hook::next_cap` 도 한다)
    pub fn thermal(&self, t: &ThermIn, budget_us: u32) -> Option<u32> {
        if !self.usable() {
            return None;
        }
        let mut out = 0u32;
        let r = (self.api.thermal_poll)(t, &mut out, budget_us);
        (r == 1 && !self.slot.dead() && (t.floor..=t.top).contains(&out)).then_some(out)
    }

    /// 무선 스위치: 읽기(0)·켜기(1) → 블록이 준 값 (음수 = 할 수 없음)
    pub fn wifi_switch(&self, op: u32) -> Option<i32> {
        if !self.usable() {
            return None;
        }
        let r = (self.api.wifi_switch)(op);
        (!self.slot.dead()).then_some(r)
    }
}

/// 공통 적재기의 BOARD 표 확인: 크기는 `DrvApi` 와 같고(v1), 쓰는 함수 5 칸은 이미지 안, 나머지 함수 칸 16 은 0.
/// `abi`·`size` 는 머리에서 읽은 값. 공통 머리(표지·판·종류·이름·장치 표)는 이미 `load::check_table` 이 확인했다.
pub fn check_fns(m: &[u8], base: u64, off: usize, abi: u32, size: usize) -> Result<(), LoadErr> {
    let v1 = core::mem::size_of::<BoardApi>();
    if (abi == ABI_V1 && size != v1) || size < v1 {
        return Err(LoadErr::Table("size"));
    }
    let rd64 = |o: usize| m.get(o..o + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])));
    let in_img = |a: u64| a >= base && a < base + m.len() as u64;
    for i in 0..BOARD_FNS {
        if !rd64(off + V1_FN_OFF + 8 * i).is_some_and(in_img) {
            return Err(LoadErr::Table("fn"));
        }
    }
    for i in BOARD_FNS..(BOARD_FNS + 16) {
        if rd64(off + V1_FN_OFF + 8 * i) != Some(0) {
            return Err(LoadErr::Table("fn-rsv"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- SMBIOS → 사실
fn nth_string(table: &[u8], start: usize, n: u8) -> Option<&[u8]> {
    if n == 0 {
        return None;
    }
    let mut p = start;
    let mut k = 1u8;
    loop {
        let end = p + table.get(p..)?.iter().position(|&c| c == 0)?;
        if end == p {
            return None; // 글 묶음 끝
        }
        if k == n {
            return table.get(p..end);
        }
        k += 1;
        p = end + 1;
    }
}

fn put(dst: &mut [u8], s: &[u8]) {
    dst.fill(0);
    let n = s.len().min(dst.len() - 1);
    dst[..n].copy_from_slice(&s[..n]);
}

/// SMBIOS 구조 표에서 형식 1(제조사·제품·버전·UUID)과 형식 2(보드 제품)를 `f` 에 넣는다. 못 찾은 칸은 비워 둔다.
pub fn smbios_facts(table: &[u8], f: &mut BoardFacts) {
    let mut o = 0usize;
    while o + 4 <= table.len() {
        let (ty, len) = (table[o], usize::from(table[o + 1]));
        if len < 4 || o + len > table.len() || ty == 127 {
            return;
        }
        let str_at = |i: usize| table.get(o + i).copied().and_then(|n| nth_string(table, o + len, n));
        if ty == 1 && len >= 8 {
            put(&mut f.smbios_vendor, str_at(4).unwrap_or(b""));
            put(&mut f.smbios_product, str_at(5).unwrap_or(b""));
            put(&mut f.smbios_version, str_at(6).unwrap_or(b""));
            if len >= 0x19 && let Ok(u) = <[u8; 16]>::try_from(&table[o + 8..o + 24]) {
                f.uuid = u;
            }
        } else if ty == 2 && len >= 8 {
            put(&mut f.smbios_board, str_at(5).unwrap_or(b""));
        }
        // 글 묶음 건너뛰기
        let mut s = o + len;
        loop {
            if s + 1 >= table.len() {
                return;
            }
            if table[s] == 0 && table[s + 1] == 0 {
                s += 2;
                break;
            }
            s += 1;
        }
        o = s;
    }
}

// ---------------------------------------------------------------- Ids 맞추기
/// `*`(여럿)·`?`(하나)가 있는 글 맞추기, 대소문자 무시, 앞뒤 빈칸 무시
pub fn glob(pat: &[u8], s: &[u8]) -> bool {
    let (pat, s) = (pat.trim_ascii(), s.trim_ascii());
    let (mut p, mut i, mut star, mut mark) = (0usize, 0usize, None, 0usize);
    while i < s.len() {
        if p < pat.len() && (pat[p] == b'?' || pat[p].eq_ignore_ascii_case(&s[i])) {
            p += 1;
            i += 1;
        } else if p < pat.len() && pat[p] == b'*' {
            star = Some(p);
            p += 1;
            mark = i;
        } else if let Some(sp) = star {
            p = sp + 1;
            mark += 1;
            i = mark;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == b'*' {
        p += 1;
    }
    p == pat.len()
}

fn hex16(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim(), 16).ok().filter(|&v| v <= 0xFFFF)
}

/// `Ids=` 한 칸이 이 PC 와 맞는 정도 (0 = 안 맞음, 클수록 좁게 맞음).
/// `SMBIOS:<제조사>[:<제품>[:<버전>]]` 는 1 + 쓴 칸 수(`*` 만이면 안 침), `SUB:<회사>:<장치|*>` 는 호스트 브리지·소리 장치 하위 번호 중 하나와 맞으면 1(회사만) 또는 2(장치까지).
pub fn id_score(id: &str, f: &BoardFacts) -> u32 {
    let id = id.trim();
    let Some((head, rest)) = id.split_once(':') else { return 0 };
    if head.eq_ignore_ascii_case("SMBIOS") {
        let mut parts = rest.splitn(3, ':');
        let fields: [(&[u8], Option<&str>); 3] = [
            (drvabi::board::cstr(&f.smbios_vendor), parts.next()),
            (drvabi::board::cstr(&f.smbios_product), parts.next()),
            (drvabi::board::cstr(&f.smbios_version), parts.next()),
        ];
        let mut score = 1;
        for (have, pat) in fields {
            match pat.map(str::trim) {
                None | Some("*") => {}
                Some(p) if glob(p.as_bytes(), have) => score += 1,
                Some(_) => return 0,
            }
        }
        // 제조사 칸이 비어 있었다면(글 없음) 맞았다고 보지 않는다
        return if f.smbios_vendor[0] == 0 { 0 } else { score };
    }
    if head.eq_ignore_ascii_case("SUB") {
        let Some((v, d)) = rest.split_once(':') else { return 0 };
        let Some(vid) = hex16(v) else { return 0 };
        let did = if d.trim() == "*" { None } else { hex16(d) };
        let best = [f.sub_host, f.sub_audio]
            .into_iter()
            .filter(|&s| s != 0 && s != 0xFFFF_FFFF && s & 0xFFFF == vid)
            .map(|s| if did.is_none() { 1 } else if did == Some(s >> 16) { 2 } else { 0 })
            .max()
            .unwrap_or(0);
        return best;
    }
    0
}

/// `BLOCK.INI` 글(`[Block]` 의 `Ids=` 줄들)이 이 PC 와 맞는 가장 높은 점수. 0 = 안 맞음. PCI 번호 칸(`8086:1234`)은 무시한다.
pub fn ids_score(ini: &str, f: &BoardFacts) -> u32 {
    let mut in_block = false;
    let mut best = 0;
    for l in ini.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            in_block = l.eq_ignore_ascii_case("[Block]");
            continue;
        }
        if !in_block {
            continue;
        }
        if let Some((k, v)) = l.split_once('=')
            && k.trim().eq_ignore_ascii_case("Ids")
        {
            for id in v.split(',') {
                best = best.max(id_score(id, f));
            }
        }
    }
    best
}

