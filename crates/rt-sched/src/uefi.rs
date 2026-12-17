// made in Kim.T.W. 수정일 : 2026-12-07
//! UEFI 구현: MP Services 로 깨운 코어를 일꾼으로 쓴다. 쉴 때는 MWAIT 계열로 재운다(발열·전력).
//! 일꾼 코어에서는 펌웨어를 부르지 않는다 — `worker_main`·코어 조사는 계산·CPUID·원자 연산만 한다.
//!
//! **코어 고르기** (2026-11-24, 코어가 많은 요즘 CPU 대응 — 기획안 §2-1 ①):
//! 1. **조사**: 켜진 코어마다 짧은 조사 코드를 돌려 그 코어의 CPUID(APIC ID, P/E 종류, L3 묶음)를 읽는다.
//!    물리 코어·스레드 번호는 펌웨어 `GetProcessorInfo`에서 받는다.
//! 2. **역할**: 메인(BSP) / 예약(`reserve`개 — 첫 자리는 메인과 다른 물리 코어(`Mp::spare_cpu`), 그 밖은 앞 번호) / 일꾼.
//! 3. **등급**([`crate::tier`]): 0 다른 물리 코어(P) · 1 E 코어 · 2 다른 코어의 둘째 스레드 · 3 메인의 짝 스레드.
//!    같은 등급 안에서는 메인과 같은 L3 묶음 → 같은 패키지 → 번호 순.
//! 4. **상한**: `max_workers`개까지 좋은 순서로 고르고, 나머지 코어는 띄우지 않는다(펌웨어 대기 = 전력·발열 0).
//! 5. **단계 띄우기**: 등급마다 차례로 띄워 일꾼 번호가 등급 순서가 되게 한다(일꾼 수를 줄이면 낮은 등급부터 빠짐).
//!
//! 2026-11-24 실기 1(IdeaPad, i5-7200U): MP Services·MWAIT 동작 확인(`docs\stage0_실기\RT1_실기결과.md`).

use crate::{MAX_WORKERS, Pool, TIERS, Waiter, tier};
use core::cell::UnsafeCell;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use hal::BspToken;
use hal::cpu::{self, CoreType, Topology, WaitKind};

static WAIT_KIND: AtomicU8 = AtomicU8::new(0);

struct UefiWaiter;

impl Waiter for UefiWaiter {
    fn wait(&self, word: &AtomicU64, old: u64) {
        let k = match WAIT_KIND.load(Ordering::Relaxed) {
            1 => WaitKind::MonitorMwait,
            2 => WaitKind::MonitorxMwaitx,
            _ => WaitKind::Pause,
        };
        cpu::wait_change(k, word, old);
    }
}

static WAITER: UefiWaiter = UefiWaiter;

extern "efiapi" fn ap_entry(arg: *mut c_void) {
    // SAFETY: arg 는 start 가 넘긴 &'static Pool.
    let pool: &'static Pool = unsafe { &*(arg as *const Pool) };
    pool.worker_main(&WAITER);
}

/// 조사할 수 있는 처리기 수 (이보다 많으면 앞 번호부터 이만큼만 본다).
pub const MAX_CPUS: usize = 256;
/// 예약 코어로 기록할 수 있는 최대 수.
pub const MAX_RESERVED: usize = 4;

/// 조사 결과 한 칸. 조사 코드(그 코어)가 쓰고, 메인은 블록 호출이 끝난 뒤에 읽는다.
struct ScanSlot {
    done: AtomicBool,
    topo: UnsafeCell<Topology>,
}
// SAFETY: topo 는 조사 코드가 done 을 Release 로 세우기 전에만 쓰고, 메인은 done 을 Acquire 로 본 뒤에만 읽는다.
unsafe impl Sync for ScanSlot {}

static SCAN: ScanSlot = ScanSlot {
    done: AtomicBool::new(false),
    topo: UnsafeCell::new(Topology { apic: 0, core_type: CoreType::Uniform, l3_id: 0 }),
};

extern "efiapi" fn scan_entry(arg: *mut c_void) {
    // SAFETY: arg 는 &'static ScanSlot. 메인은 이 코어가 끝날 때까지 막혀 있다(블록 호출).
    let s: &ScanSlot = unsafe { &*(arg as *const ScanSlot) };
    // SAFETY: 위 Sync 설명.
    unsafe { *s.topo.get() = cpu::topology() };
    s.done.store(true, Ordering::Release);
}

/// 메인의 짝 스레드를 일꾼으로 쓸지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiblingUse {
    /// 마지막 등급으로 쓴다(기본): 좋은 등급이 모두 바쁠 때만 Task 를 잡는다.
    Last,
    /// 쓰지 않는다.
    Never,
}

/// 시작 설정.
#[derive(Debug, Clone, Copy)]
pub struct StartConfig {
    /// 쉴 때 MWAIT 계열을 쓸지(false 면 PAUSE).
    pub use_mwait: bool,
    /// 일꾼으로 쓰지 않고 비워 둘 코어 수(무선랜 등). 메인이 아닌 켜진·건강한 코어 중 **번호가 앞선 것부터**
    /// (9.0.23 C와 같은 자리 — Intel 하이퍼스레딩 CPU에서는 보통 메인의 짝 스레드가 된다).
    pub reserve: usize,
    /// 일꾼 최대 수. 좋은 등급부터 이만큼 고르고 나머지 코어는 띄우지 않는다.
    pub max_workers: usize,
    /// 등급 나누기. false 면 모든 일꾼을 같은 등급으로(조사 결과와 상관없이 번호 순 — 비교 측정용).
    pub tiering: bool,
    pub sibling: SiblingUse,
}

impl Default for StartConfig {
    fn default() -> Self {
        Self { use_mwait: true, reserve: 0, max_workers: MAX_WORKERS, tiering: true, sibling: SiblingUse::Last }
    }
}

/// 고른 일꾼 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chosen {
    /// 처리기 번호
    pub cpu: usize,
    pub apic: u32,
    pub tier: u8,
}

/// 시작 결과.
#[derive(Debug, Clone, Copy)]
pub struct StartInfo {
    pub mp_services: bool,
    pub cpus_total: usize,
    pub cpus_enabled: usize,
    /// 메인 코어의 처리기 번호
    pub bsp: usize,
    /// 메인 코어의 위치 정보
    pub bsp_topo: Topology,
    /// 하이브리드(P/E) CPU로 보이는지
    pub hybrid: bool,
    /// 서로 다른 L3 묶음 수(조사한 코어 기준, 최대 16까지 셈)
    pub l3_groups: usize,
    /// 예약한 코어: (처리기 번호, APIC ID)
    pub reserved: [(usize, u64); MAX_RESERVED],
    pub reserved_n: usize,
    /// 고른 일꾼(띄운 순서 = 일꾼 번호 순서)
    pub chosen: [Chosen; MAX_WORKERS],
    pub chosen_n: usize,
    /// 등급별 띄운 수
    pub per_tier: [usize; TIERS],
    /// 띄우기를 펌웨어가 받아들인 일꾼 수
    pub launched: usize,
    /// 실제로 `worker_main`에 들어온 일꾼 수
    pub workers: usize,
    /// 꺼졌거나 불량이거나 조사·띄우기가 안 된 코어 수
    pub skipped: usize,
    /// 상한(`max_workers`)이나 `SiblingUse::Never` 때문에 쓰지 않은 코어 수
    pub unused: usize,
    /// 등급 순서대로 들어왔는지(어느 등급이 1초 안에 다 안 들어오면 false — 그 뒤 등급 번호가 섞일 수 있음)
    pub tier_order_ok: bool,
    pub wait: WaitKind,
}

impl StartInfo {
    fn none(wait: WaitKind) -> Self {
        Self {
            mp_services: false,
            cpus_total: 1,
            cpus_enabled: 1,
            bsp: 0,
            bsp_topo: cpu::topology(),
            hybrid: false,
            l3_groups: 1,
            reserved: [(usize::MAX, u64::MAX); MAX_RESERVED],
            reserved_n: 0,
            chosen: [Chosen { cpu: usize::MAX, apic: u32::MAX, tier: 0 }; MAX_WORKERS],
            chosen_n: 0,
            per_tier: [0; TIERS],
            launched: 0,
            workers: 0,
            skipped: 0,
            unused: 0,
            tier_order_ok: true,
            wait,
        }
    }

    /// 예약 코어 목록.
    pub fn reserved(&self) -> &[(usize, u64)] {
        &self.reserved[..self.reserved_n]
    }

    /// 고른 일꾼 목록(일꾼 번호 순).
    pub fn chosen(&self) -> &[Chosen] {
        &self.chosen[..self.chosen_n]
    }
}

/// 코어 수만 미리 본다: (전체, 켜진). MP Services 가 없으면 `None`.
pub fn cpu_count(t: &BspToken) -> Option<(usize, usize)> {
    hal::uefi::Mp::locate(t).map(|mp| mp.count(t))
}

/// 후보 하나 (조사 결과).
#[derive(Clone, Copy)]
struct Cand {
    cpu: usize,
    topo: Topology,
    tier: u8,
    /// 같은 등급 안의 순서: (L3 가 메인과 다름, 패키지가 메인과 다름, 처리기 번호)
    key: (bool, bool, usize),
}

/// 일꾼 코어를 띄운다. MP Services 가 없거나 쓸 코어가 없으면 일꾼 0(메인 혼자 = 물러서기).
pub fn start(t: &BspToken, pool: &'static Pool, cfg: StartConfig) -> StartInfo {
    let kind = if cfg.use_mwait { cpu::detect_wait(true) } else { WaitKind::Pause };
    WAIT_KIND.store(
        match kind {
            WaitKind::Pause => 0,
            WaitKind::MonitorMwait => 1,
            WaitKind::MonitorxMwaitx => 2,
        },
        Ordering::Relaxed,
    );
    let mut info = StartInfo::none(kind);
    let Some(mp) = hal::uefi::Mp::locate(t) else {
        return info;
    };
    info.mp_services = true;
    (info.cpus_total, info.cpus_enabled) = mp.count(t);
    info.bsp = mp.who_am_i(t).unwrap_or(0);
    let bsp_pi = mp.processor_info(t, info.bsp);
    let bsp = info.bsp_topo;
    info.hybrid = bsp.core_type != CoreType::Uniform;

    // ---- 1. 조사 + 예약 + 등급
    let mut cands = [Cand { cpu: 0, topo: bsp, tier: 0, key: (false, false, 0) }; MAX_CPUS];
    let mut nc = 0usize;
    let mut l3_seen = [bsp.l3_id; 16];
    let mut l3_n = 1usize;
    // 예약 첫 자리는 파일 서비스가 쓰는 코어와 같게 (`Mp::spare_cpu`)
    let spare = if cfg.reserve > 0 { mp.spare_cpu(t) } else { None };
    if let Some(n) = spare {
        info.reserved[0] = (n, mp.processor_info(t, n).map_or(u64::MAX, |c| c.apic_id));
        info.reserved_n = 1;
    }
    for n in 0..info.cpus_total.min(MAX_CPUS) {
        if n == info.bsp || Some(n) == spare {
            continue;
        }
        let pi = mp.processor_info(t, n);
        if let Some(ci) = pi
            && (!ci.enabled || !ci.healthy || ci.is_bsp)
        {
            info.skipped += 1;
            continue;
        }
        if info.reserved_n < cfg.reserve.min(MAX_RESERVED) {
            info.reserved[info.reserved_n] = (n, pi.map_or(u64::MAX, |c| c.apic_id));
            info.reserved_n += 1;
            continue;
        }
        // 그 코어에서 CPUID 를 읽는다(최대 50 ms).
        SCAN.done.store(false, Ordering::Release);
        let tsc0 = hal::time::tsc();
        // SAFETY: scan_entry 는 펌웨어를 부르지 않고, SCAN 은 'static.
        let s = unsafe { mp.run_this_blocking(t, scan_entry, n, &SCAN as *const ScanSlot as *mut c_void, 50_000) };
        let tsc1 = hal::time::tsc();
        if s != hal::uefi::SUCCESS || !SCAN.done.load(Ordering::Acquire) {
            info.skipped += 1;
            continue;
        }
        // 코어 간 TSC 진단(읽기만, 시험판 전용): 호출 앞뒤 메인 TSC 와 그 코어가 읽은 TSC, TSC_ADJUST
        let _ = (tsc0, tsc1);
        // SAFETY: done 을 Acquire 로 봤다(ScanSlot 설명).
        let topo = unsafe { *SCAN.topo.get() };
        if topo.core_type != CoreType::Uniform {
            info.hybrid = true;
        }
        if !l3_seen[..l3_n].contains(&topo.l3_id) && l3_n < l3_seen.len() {
            l3_seen[l3_n] = topo.l3_id;
            l3_n += 1;
        }
        // 같은 물리 코어 판정은 펌웨어 정보(패키지·코어·스레드)로. 못 읽으면 모두 다른 코어로 본다.
        let same_core_as_main = matches!((pi, bsp_pi), (Some(a), Some(b)) if a.package == b.package && a.core == b.core);
        let second_thread = pi.is_some_and(|c| c.thread != 0);
        let tier = if !cfg.tiering {
            tier::CORE
        } else if same_core_as_main {
            tier::MAIN_SIBLING
        } else if second_thread {
            tier::SMT
        } else if topo.core_type == CoreType::Efficient {
            tier::EFFICIENT
        } else {
            tier::CORE
        };
        if tier == tier::MAIN_SIBLING && cfg.sibling == SiblingUse::Never {
            info.unused += 1;
            continue;
        }
        let far_pkg = matches!((pi, bsp_pi), (Some(a), Some(b)) if a.package != b.package);
        cands[nc] = Cand { cpu: n, topo, tier: tier as u8, key: (topo.l3_id != bsp.l3_id, far_pkg, n) };
        nc += 1;
    }
    info.l3_groups = l3_n;

    // ---- 2. 좋은 순서로 정렬 (삽입 정렬, 할당 없음 — 부팅 때 한 번)
    let order = |c: &Cand| (c.tier, c.key);
    for i in 1..nc {
        let mut j = i;
        while j > 0 && order(&cands[j]) < order(&cands[j - 1]) {
            cands.swap(j, j - 1);
            j -= 1;
        }
    }
    let take = nc.min(cfg.max_workers.min(MAX_WORKERS));
    info.unused += nc - take;

    // ---- 3. 등급마다 차례로 띄우기
    let mut launched = 0usize;
    let mut i = 0usize;
    while i < take {
        let k = cands[i].tier as usize;
        let tier_first = launched;
        pool.set_tier_start(k, tier_first);
        while i < take && cands[i].tier as usize == k {
            let c = cands[i];
            // SAFETY: ap_entry 는 펌웨어를 부르지 않고, pool 은 'static.
            let s = unsafe { mp.start_this_nonblocking(t, ap_entry, c.cpu, pool as *const Pool as *mut c_void) };
            if s == hal::uefi::SUCCESS {
                info.chosen[launched] = Chosen { cpu: c.cpu, apic: c.topo.apic, tier: c.tier };
                info.per_tier[k] += 1;
                launched += 1;
            } else {
                info.skipped += 1;
            }
            i += 1;
        }
        pool.set_launched(launched);
        // 이 등급이 모두 들어와야 다음 등급 번호가 뒤에 붙는다.
        let mut ok = false;
        for _ in 0..1000 {
            if pool.workers_started() >= launched {
                ok = true;
                break;
            }
            hal::uefi::stall(t, 1000);
        }
        info.tier_order_ok &= ok;
    }
    info.chosen_n = launched;
    info.launched = launched;
    info.workers = pool.workers_started();
    info
}
