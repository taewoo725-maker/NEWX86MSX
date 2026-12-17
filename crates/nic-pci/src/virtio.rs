// made in Kim.T.W. 수정일 : 2026-11-28
//! virtio-net 드라이버 (virtio 1.x PCI 모던 전송, 폴링) — QEMU·KVM 의 가상 랜카드. 3차 W3b.
//!
//! 근거(사실만): OASIS virtio 1.2 §2(가상큐·split ring), §4.1(PCI 전송: 기능 목록의 공통 설정·알림·장치 설정 영역), §5.1(네트워크 장치).
//! 구조: 장치 초기화 상태기계(RESET → ACKNOWLEDGE → DRIVER → 기능 협상 → FEATURES_OK → 가상큐 설정 → DRIVER_OK), 가상큐 둘(0 = 수신, 1 = 송신),
//! 서술자 표 + avail 링 + used 링. 수신 버퍼는 처음에 전부 장치에 주고, 받은 만큼 되돌려 준다. 송신은 비어 있는 서술자에 프레임을 쓰고 avail 에 올린다.
//! 칩 레지스터(`Hw`)·DMA 메모리(`Mem`)는 트레이트로 가려 가짜 장치로 호스트 시험을 한다(`tests_virtio.rs`).
//!
//! 맞춘 기능: VERSION_1(필수)·MAC·STATUS(링크)·(장치가 내놓으면) ACCESS_PLATFORM. 체크섬 오프로드·분할 오프로드·병합 수신·제어 큐·다중 큐는 맞추지 않는다 —
//! 그러면 virtio_net_hdr 은 12 바이트(`num_buffers` 포함)이고 모두 0 으로 보내며, 받는 프레임은 한 서술자(헤더+프레임)에 들어온다.
//! 레거시(I/O 포트 BAR) 전송은 구동하지 않는다 — QEMU 의 `virtio-net-pci` 기본(과도기 장치 1AF4:1000)은 모던 기능도 함께 가지므로 모던으로 쓴다.

use crate::chips::LinkInfo;
use crate::rtl::{Failed, InitError};
use crate::{Hw, Mem, Snapshot};

// ---------------------------------------------------------------- 상수
/// 가상큐 크기(서술자 수)의 상한 — 장치가 이보다 작은 최대치를 내놓으면 그 이하의 2 의 거듭제곱으로 줄인다
pub const QMAX: usize = 64;
/// 버퍼 하나(헤더 12 바이트 + 프레임)의 크기
pub const BUF: usize = 2048;
/// virtio_net_hdr 크기(VERSION_1, 병합 수신 없음: flags·gso_type·hdr_len·gso_size·csum_start·csum_offset·num_buffers)
pub const HDR: usize = 12;
/// 보낼 수 있는 최대 프레임(이더넷 머리 포함, FCS 제외)
pub const MAX_TX: usize = 1600;
/// 이더넷 최소 프레임(FCS 제외) — 짧으면 0 으로 채움
pub const MIN_FRAME: usize = 60;

/// DMA 메모리 안 배치: 가상큐 영역 둘(각 4 KiB), 수신 버퍼, 송신 버퍼
pub const RXQ_OFF: usize = 0;
pub const TXQ_OFF: usize = 4096;
pub const RX_BUF_OFF: usize = 8192;
pub const TX_BUF_OFF: usize = RX_BUF_OFF + QMAX * BUF;
pub const MEM_BYTES: usize = TX_BUF_OFF + QMAX * BUF;
pub const MEM_PAGES: usize = MEM_BYTES / 4096;

/// 가상큐 영역 안 배치(크기 `n` 일 때): 서술자 표(16 바이트 × n) → avail 링 → used 링(4 바이트 정렬)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub desc: usize,
    pub avail: usize,
    pub used: usize,
    /// 영역 전체 길이
    pub end: usize,
}

pub const fn layout(n: usize) -> Layout {
    let avail = n * 16;
    let used = (avail + 4 + 2 * n + 2 + 3) & !3;
    Layout { desc: 0, avail, used, end: used + 4 + 8 * n + 2 }
}

const _: () = assert!(layout(QMAX).end <= 4096);
const _: () = assert!(MEM_BYTES.is_multiple_of(4096));

// 장치 상태 비트
const ST_ACK: u8 = 1;
const ST_DRIVER: u8 = 2;
const ST_DRIVER_OK: u8 = 4;
const ST_FEATURES_OK: u8 = 8;
const ST_NEEDS_RESET: u8 = 0x40;
const ST_FAILED: u8 = 0x80;

// 공통 설정 영역 레지스터(§4.1.4.3)
const C_DEV_FEAT_SEL: usize = 0;
const C_DEV_FEAT: usize = 4;
const C_DRV_FEAT_SEL: usize = 8;
const C_DRV_FEAT: usize = 12;
const C_NUM_QUEUES: usize = 18;
const C_STATUS: usize = 20;
const C_Q_SELECT: usize = 22;
const C_Q_SIZE: usize = 24;
const C_Q_MSIX: usize = 26;
const C_Q_ENABLE: usize = 28;
const C_Q_NOTIFY_OFF: usize = 30;
const C_Q_DESC: usize = 32;
const C_Q_DRIVER: usize = 40;
const C_Q_DEVICE: usize = 48;
/// 공통 설정 영역의 최소 길이(queue_device 의 끝)
pub const COMMON_MIN_LEN: u32 = 56;
/// "벡터 없음"(인터럽트 안 씀)
const NO_VECTOR: u16 = 0xFFFF;

// 기능 비트(하위 32: select 0, 상위: select 1 에서 bit - 32)
const F_MAC: u32 = 1 << 5;
const F_STATUS: u32 = 1 << 16;
const F_VERSION_1_HI: u32 = 1; // bit 32
const F_ACCESS_PLATFORM_HI: u32 = 1 << 1; // bit 33

// 장치 설정 영역(네트워크): MAC 6 바이트, status 16비트(F_STATUS 일 때)
const D_MAC: usize = 0;
const D_STATUS: usize = 6;
const NET_S_LINK_UP: u16 = 1;

// 서술자 플래그
const DESC_WRITE: u32 = 2;

// ---------------------------------------------------------------- PCI 기능 목록 해석 (순수)
/// 장치 영역 한 곳(어느 BAR 의 어디부터 몇 바이트)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Region {
    pub bar: u8,
    pub off: u32,
    pub len: u32,
}

/// 모던 virtio 가 PCI 기능 목록으로 알려 주는 영역들(§4.1.4)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    pub common: Option<Region>,
    /// 알림 영역과 `notify_off_multiplier`
    pub notify: Option<(Region, u32)>,
    pub isr: Option<Region>,
    pub device: Option<Region>,
}

impl Caps {
    /// 우리가 구동하는 데 필요한 것(공통·알림·장치 설정)이 길이까지 충분한가
    pub fn usable(&self) -> bool {
        let ok = |r: &Option<Region>, min: u32| r.is_some_and(|r| r.len >= min && r.bar < 6);
        ok(&self.common, COMMON_MIN_LEN) && self.notify.is_some_and(|(r, m)| r.len >= 2 && r.bar < 6 && m <= 0x1_0000) && ok(&self.device, 8)
    }
}

/// 설정 공간(`read(오프셋)` = 32비트 읽기)의 기능 목록에서 vendor 별 기능(id 0x09, `cfg_type` 1~4)을 모은다.
/// 같은 종류가 여럿이면 첫 번째. 고리·잘못된 값은 48 걸음에서 멈춘다.
pub fn parse_caps(mut read: impl FnMut(u32) -> Option<u32>) -> Caps {
    let mut c = Caps::default();
    let Some(st) = read(0x04) else { return c };
    if (st >> 16) & 0x10 == 0 {
        return c;
    }
    let Some(first) = read(0x34) else { return c };
    let mut p = first & 0xFC;
    for _ in 0..48 {
        if p < 0x40 {
            break;
        }
        let Some(v) = read(p) else { break };
        let next = (v >> 8) & 0xFC;
        if v & 0xFF == 0x09 {
            let cap_len = (v >> 16) & 0xFF;
            let ty = (v >> 24) & 0xFF;
            if cap_len >= 16
                && let (Some(w1), Some(off), Some(len)) = (read(p + 4), read(p + 8), read(p + 12))
            {
                let r = Region { bar: (w1 & 0xFF) as u8, off, len };
                match ty {
                    1 if c.common.is_none() => c.common = Some(r),
                    2 if c.notify.is_none() && cap_len >= 20 => {
                        if let Some(m) = read(p + 16) {
                            c.notify = Some((r, m));
                        }
                    }
                    3 if c.isr.is_none() => c.isr = Some(r),
                    4 if c.device.is_none() => c.device = Some(r),
                    _ => {}
                }
            }
        }
        p = next;
    }
    c
}

/// 큐 크기를 정한다: 장치가 내놓은 최대치(`max`)와 [`QMAX`] 중 작은 쪽 이하의 2 의 거듭제곱. 쓸 수 없으면 0.
pub fn pick_queue_size(max: u16) -> usize {
    let m = usize::from(max).min(QMAX);
    if m < 2 { 0 } else { 1 << (usize::BITS - 1 - m.leading_zeros()) }
}

/// 링크 상태(장치 `status` 16비트, 기능 STATUS 가 없으면 항상 올라와 있다고 봄)
pub fn link_from_status(has_status: bool, status: u16) -> LinkInfo {
    let up = !has_status || status & NET_S_LINK_UP != 0;
    LinkInfo { up, full_duplex: true, mbps: if up { 1000 } else { 0 } }
}

// ---------------------------------------------------------------- 가상큐
#[derive(Clone, Copy, Default)]
struct Vq {
    /// 영역 시작(DMA 메모리 안 오프셋)과 배치
    base: usize,
    lay: Layout,
    size: usize,
    /// 지금까지 avail 에 올린 수(16비트로 돈다)
    avail_idx: u16,
    /// 지금까지 거둔 used 수
    last_used: u16,
    notify_off: u16,
}

/// 가상큐 영역 안 위치
impl Vq {
    fn desc_off(&self, i: usize) -> usize {
        self.base + self.lay.desc + i * 16
    }
    fn avail_hdr(&self) -> usize {
        self.base + self.lay.avail
    }
    fn avail_ring(&self, slot: usize) -> usize {
        self.base + self.lay.avail + 4 + 2 * slot
    }
    fn used_hdr(&self) -> usize {
        self.base + self.lay.used
    }
    fn used_elem(&self, slot: usize) -> usize {
        self.base + self.lay.used + 4 + 8 * slot
    }
}

/// virtio-net 드라이버 하나. 영역 셋(`common`·`notify`·`dev`)은 같은 종류의 `Hw` 를 영역 시작 주소에 맞춰 만든 것이다.
pub struct VirtioNet<H: Hw, M: Mem> {
    common: H,
    notify: H,
    dev: H,
    notify_mult: u32,
    mem: M,
    mac: [u8; 6],
    has_status: bool,
    accept_platform: bool,
    rxq: Vq,
    txq: Vq,
    /// 쓸 수 있는 송신 버퍼(서술자) 번호 더미
    free: [u16; QMAX],
    nfree: usize,
    /// 송신이 처음 밀린 시각(µs), 0 = 밀린 것 없음
    tx_stall_since: u64,
    link: LinkInfo,
    link_poll_us: u64,
    service_us: u64,
    last_recover_us: u64,
    dead: bool,
    stats: Snapshot,
}

impl<H: Hw, M: Mem> VirtioNet<H, M> {
    /// 장치를 처음부터 켠다. 실패하면 `common`(칩 손잡이)·`mem` 을 돌려준다(메모리를 펌웨어에 돌려줘야 하므로).
    pub fn init(common: H, notify: H, dev: H, notify_mult: u32, mem: M) -> Result<Self, Failed<H, M>> {
        if mem.size() < MEM_BYTES {
            return Err(Failed { err: InitError::MemTooSmall, hw: common, mem });
        }
        if !mem.dev_base().is_multiple_of(4096) {
            return Err(Failed { err: InitError::BadMem, hw: common, mem });
        }
        crate::publish_reset();
        let mut s = Self {
            common,
            notify,
            dev,
            notify_mult,
            mem,
            mac: [0; 6],
            has_status: false,
            accept_platform: false,
            rxq: Vq::default(),
            txq: Vq::default(),
            free: [0; QMAX],
            nfree: 0,
            tx_stall_since: 0,
            link: LinkInfo::default(),
            link_poll_us: 0,
            service_us: 0,
            last_recover_us: 0,
            dead: false,
            stats: Snapshot::default(),
        };
        match s.bring_up(true) {
            Ok(()) => Ok(s),
            Err(err) => {
                s.reset_device();
                Err(Failed { err, hw: s.common, mem: s.mem })
            }
        }
    }

    pub fn name(&self) -> &'static str {
        "virtio-net 1.x"
    }

    pub fn mac(&self) -> [u8; 6] {
        self.mac
    }

    pub fn is_dead(&self) -> bool {
        self.dead
    }

    pub fn stats(&self) -> Snapshot {
        self.stats
    }

    // ------------------------------------------------------------ 초기화 상태기계
    fn status(&self) -> u8 {
        self.common.r8(C_STATUS)
    }

    /// 상태 0 을 써서 장치를 리셋하고 0 이 읽힐 때까지 기다린다(§2.1.2: 끝날 때까지 기다려야 함). 최대 0.5 초.
    fn reset_device(&mut self) -> bool {
        self.common.w8(C_STATUS, 0);
        let t0 = self.common.now_us();
        loop {
            if self.status() == 0 {
                return true;
            }
            if self.common.now_us().saturating_sub(t0) > 500_000 {
                return false;
            }
            self.common.delay_us(100);
        }
    }

    fn set_status_bit(&self, bit: u8) {
        let s = self.status();
        self.common.w8(C_STATUS, s | bit);
    }

    /// 상태기계 전체. `first` = 처음(MAC·기능 읽기), 아니면 복구(같은 MAC).
    fn bring_up(&mut self, first: bool) -> Result<(), InitError> {
        dstage!("nic.id");
        // 1) 리셋
        if !self.reset_device() {
            return Err(InitError::ResetTimeout);
        }
        // 2) 알아봤음·구동 가능
        self.set_status_bit(ST_ACK);
        self.set_status_bit(ST_DRIVER);
        // 3) 기능 협상: VERSION_1 은 필수
        self.common.w32(C_DEV_FEAT_SEL, 0);
        let lo = self.common.r32(C_DEV_FEAT);
        self.common.w32(C_DEV_FEAT_SEL, 1);
        let hi = self.common.r32(C_DEV_FEAT);
        dnote!("nic virtio features lo={lo:08X} hi={hi:08X} status={:02X}", self.status());
        if lo == 0xFFFF_FFFF && hi == 0xFFFF_FFFF {
            return Err(InitError::NoResponse);
        }
        if hi & F_VERSION_1_HI == 0 {
            return Err(InitError::Features);
        }
        let want_lo = lo & (F_MAC | F_STATUS);
        let want_hi = F_VERSION_1_HI | (hi & F_ACCESS_PLATFORM_HI);
        self.has_status = want_lo & F_STATUS != 0;
        self.accept_platform = want_hi & F_ACCESS_PLATFORM_HI != 0;
        self.common.w32(C_DRV_FEAT_SEL, 0);
        self.common.w32(C_DRV_FEAT, want_lo);
        self.common.w32(C_DRV_FEAT_SEL, 1);
        self.common.w32(C_DRV_FEAT, want_hi);
        self.set_status_bit(ST_FEATURES_OK);
        if self.status() & ST_FEATURES_OK == 0 {
            return Err(InitError::Features);
        }
        // 4) MAC
        if first {
            if want_lo & F_MAC == 0 {
                return Err(InitError::BadMac);
            }
            let mut m = [0u8; 6];
            for (i, b) in m.iter_mut().enumerate() {
                *b = self.dev.r8(D_MAC + i);
            }
            self.mac = m;
            dnote!("nic mac={:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", m[0], m[1], m[2], m[3], m[4], m[5]);
            if !crate::chips::mac_valid(&m) {
                return Err(InitError::BadMac);
            }
        }
        // 5) 가상큐 설정(수신 0·송신 1)
        dstage!("nic.rings");
        if self.common.r16(C_NUM_QUEUES) < 2 {
            return Err(InitError::Queue);
        }
        self.rxq = self.setup_queue(0, RXQ_OFF)?;
        self.txq = self.setup_queue(1, TXQ_OFF)?;
        self.fill_rx();
        self.nfree = self.txq.size;
        for i in 0..self.txq.size {
            self.free[i] = i as u16;
            self.set_desc(&self.txq, i, self.mem.dev_base() + (TX_BUF_OFF + i * BUF) as u64, 0, 0);
        }
        self.tx_stall_since = 0;
        // 6) 가동
        self.set_status_bit(ST_DRIVER_OK);
        let st = self.status();
        dnote!("nic virtio rxq={} txq={} status={st:02X}", self.rxq.size, self.txq.size);
        if st & (ST_FAILED | ST_NEEDS_RESET) != 0 {
            return Err(InitError::Queue);
        }
        self.kick(&self.rxq);
        self.poll_link_now();
        self.link_poll_us = self.common.now_us();
        self.service_us = self.link_poll_us;
        Ok(())
    }

    /// 가상큐 `q` 를 고르고 크기·세 영역 주소를 알린 뒤 켠다. 영역은 0 으로 채운다.
    fn setup_queue(&self, q: u16, area: usize) -> Result<Vq, InitError> {
        self.common.w16(C_Q_SELECT, q);
        let max = self.common.r16(C_Q_SIZE);
        let size = pick_queue_size(max);
        if size == 0 {
            return Err(InitError::Queue);
        }
        let lay = layout(size);
        let zero = [0u8; 256];
        let mut o = 0;
        while o < lay.end {
            self.mem.write(area + o, &zero);
            o += zero.len();
        }
        let base = self.mem.dev_base() + area as u64;
        self.common.w16(C_Q_SIZE, size as u16);
        self.common.w16(C_Q_MSIX, NO_VECTOR);
        self.w64(C_Q_DESC, base + lay.desc as u64);
        self.w64(C_Q_DRIVER, base + lay.avail as u64);
        self.w64(C_Q_DEVICE, base + lay.used as u64);
        let notify_off = self.common.r16(C_Q_NOTIFY_OFF);
        self.common.w16(C_Q_ENABLE, 1);
        if self.common.r16(C_Q_ENABLE) != 1 {
            return Err(InitError::Queue);
        }
        Ok(Vq { base: area, lay, size, avail_idx: 0, last_used: 0, notify_off })
    }

    fn w64(&self, off: usize, v: u64) {
        self.common.w32(off, v as u32);
        self.common.w32(off + 4, (v >> 32) as u32);
    }

    /// 서술자 `i` 를 채운다(`flags`: 장치 쓰기 = 2). 주소 하위·상위, 길이, 플래그·next(0).
    fn set_desc(&self, q: &Vq, i: usize, addr: u64, len: u32, flags: u32) {
        let o = q.desc_off(i);
        self.mem.w32(o, addr as u32);
        self.mem.w32(o + 4, (addr >> 32) as u32);
        self.mem.w32(o + 8, len);
        self.mem.w32(o + 12, flags);
    }

    /// 수신 버퍼를 전부 장치에 준다
    fn fill_rx(&mut self) {
        let n = self.rxq.size;
        let q = self.rxq;
        for i in 0..n {
            self.set_desc(&q, i, self.mem.dev_base() + (RX_BUF_OFF + i * BUF) as u64, BUF as u32, DESC_WRITE);
            self.mem.write(q.avail_ring(i), &(i as u16).to_le_bytes());
        }
        // avail 머리: flags = 1(인터럽트 필요 없음), idx = n — 32비트 하나로 써서 반쪽만 보이지 않게 한다
        self.mem.w32(q.avail_hdr(), 1 | (n as u32) << 16);
        self.rxq.avail_idx = n as u16;
    }

    /// 가상큐 알림(알림 영역의 `queue_notify_off × multiplier` 위치에 큐 번호를 쓴다)
    fn kick(&self, q: &Vq) {
        let qn = if q.base == RXQ_OFF { 0 } else { 1 };
        let off = (q.notify_off as usize) * (self.notify_mult as usize);
        self.notify.w16(off, qn);
    }

    // ------------------------------------------------------------ 링크
    fn poll_link_now(&mut self) {
        let st = if self.has_status { self.dev.r16(D_STATUS) } else { 0 };
        let l = link_from_status(self.has_status, st);
        if l.up != self.link.up {
            self.stats.link_changes += 1;
        }
        if l.up {
            self.stats.first |= 1;
        }
        self.link = l;
        self.stats.link_mbps = u32::from(l.mbps);
        self.stats.link_full = l.full_duplex;
        crate::publish(&self.stats);
    }

    /// 케이블(가상 링크)이 연결됐나. 장치에는 50 ms 마다만 묻는다.
    pub fn link(&mut self) -> bool {
        if self.dead {
            return false;
        }
        let now = self.common.now_us();
        if now.saturating_sub(self.link_poll_us) >= 50_000 {
            self.link_poll_us = now;
            self.poll_link_now();
        }
        self.link.up
    }

    pub fn link_info(&self) -> LinkInfo {
        self.link
    }

    // ------------------------------------------------------------ 송신
    /// 장치가 돌려준 송신 서술자를 거둔다
    fn reclaim_tx(&mut self) {
        let q = self.txq;
        let mut n = 0;
        loop {
            let idx = (self.mem.r32(q.used_hdr()) >> 16) as u16;
            if idx == self.txq.last_used {
                break;
            }
            let slot = usize::from(self.txq.last_used) % q.size;
            let id = self.mem.r32(q.used_elem(slot)) as usize;
            self.txq.last_used = self.txq.last_used.wrapping_add(1);
            if id < q.size && self.nfree < q.size {
                self.free[self.nfree] = id as u16;
                self.nfree += 1;
                self.stats.tx_ok += 1;
                self.stats.first |= 2;
                n += 1;
            }
        }
        if n > 0 {
            self.tx_stall_since = if self.nfree == self.txq.size { 0 } else { self.common.now_us().max(1) };
        }
    }

    /// 프레임 하나 보내기(이더넷 머리부터, FCS 제외). 가득 차면(또는 너무 크면, 죽었으면) `false`.
    pub fn tx(&mut self, frame: &[u8]) -> bool {
        if self.dead || frame.is_empty() || frame.len() > MAX_TX {
            return false;
        }
        self.reclaim_tx();
        if self.nfree == 0 {
            self.stats.tx_full += 1;
            return false;
        }
        self.nfree -= 1;
        let id = usize::from(self.free[self.nfree]);
        let q = self.txq;
        let b = TX_BUF_OFF + id * BUF;
        let len = frame.len().max(MIN_FRAME);
        self.mem.write(b, &[0u8; HDR]);
        self.mem.write(b + HDR, frame);
        if len > frame.len() {
            let pad = [0u8; MIN_FRAME];
            self.mem.write(b + HDR + frame.len(), &pad[..len - frame.len()]);
        }
        self.mem.w32(q.desc_off(id) + 8, (HDR + len) as u32);
        if self.nfree + 1 == self.txq.size {
            self.tx_stall_since = self.common.now_us().max(1);
        }
        let slot = usize::from(self.txq.avail_idx) % q.size;
        self.mem.write(q.avail_ring(slot), &(id as u16).to_le_bytes());
        self.txq.avail_idx = self.txq.avail_idx.wrapping_add(1);
        self.mem.w32(q.avail_hdr(), 1 | u32::from(self.txq.avail_idx) << 16);
        self.kick(&q);
        true
    }

    // ------------------------------------------------------------ 수신
    /// 받은 프레임이 있으면 `buf` 에 담고 길이를 돌려준다(헤더 제외). 0 = 없음. 기다리지 않는다. 호출될 때마다(최대 250 µs 에 한 번) 장치 상태를 살핀다.
    pub fn rx(&mut self, buf: &mut [u8]) -> usize {
        if self.dead {
            return 0;
        }
        self.service();
        if self.dead {
            return 0;
        }
        let q = self.rxq;
        for _ in 0..q.size {
            let idx = (self.mem.r32(q.used_hdr()) >> 16) as u16;
            if idx == self.rxq.last_used {
                return 0;
            }
            let slot = usize::from(self.rxq.last_used) % q.size;
            let id = self.mem.r32(q.used_elem(slot)) as usize;
            let len = self.mem.r32(q.used_elem(slot) + 4) as usize;
            self.rxq.last_used = self.rxq.last_used.wrapping_add(1);
            if id >= q.size {
                self.stats.rx_bad += 1;
                continue;
            }
            let n = len.saturating_sub(HDR);
            let ok = len > HDR + 14 && len <= BUF && n <= buf.len();
            if ok {
                self.mem.read(RX_BUF_OFF + id * BUF + HDR, &mut buf[..n]);
                self.stats.rx_ok += 1;
                self.stats.first |= 4;
            } else {
                self.stats.rx_bad += 1;
            }
            self.repost_rx(id);
            if ok {
                return n;
            }
        }
        0
    }

    /// 수신 버퍼 `id` 를 장치에 돌려준다
    fn repost_rx(&mut self, id: usize) {
        let q = self.rxq;
        let slot = usize::from(self.rxq.avail_idx) % q.size;
        self.mem.write(q.avail_ring(slot), &(id as u16).to_le_bytes());
        self.rxq.avail_idx = self.rxq.avail_idx.wrapping_add(1);
        self.mem.w32(q.avail_hdr(), 1 | u32::from(self.rxq.avail_idx) << 16);
        self.kick(&q);
    }

    // ------------------------------------------------------------ 감시·복구
    fn service(&mut self) {
        let now = self.common.now_us();
        if now.saturating_sub(self.service_us) < 250 {
            return;
        }
        self.service_us = now;
        let st = self.status();
        if st == 0xFF || st & (ST_NEEDS_RESET | ST_FAILED) != 0 || st & ST_DRIVER_OK == 0 {
            self.recover(now);
            return;
        }
        self.reclaim_tx();
        if self.tx_stall_since != 0 && now.saturating_sub(self.tx_stall_since) > 1_000_000 {
            self.recover(now);
            return;
        }
        crate::publish(&self.stats);
    }

    /// 장치를 처음부터 다시 켠다(MAC 유지). 1 초 안에 또 부르면 무시. 실패하면 죽은 것으로 표시한다.
    fn recover(&mut self, now: u64) {
        if self.last_recover_us != 0 && now.saturating_sub(self.last_recover_us) < 1_000_000 {
            return;
        }
        self.last_recover_us = now.max(1);
        self.stats.resets += 1;
        self.stats.last_reset_why = 1;
        if self.bring_up(false).is_err() {
            self.dead = true;
        }
        self.service_us = self.common.now_us();
        crate::publish(&self.stats);
    }

    /// 장치를 멈춘다(리셋 — DMA 중지, 펌웨어에 돌려주기 전에). 멈춘 뒤 `tx`·`rx` 는 아무것도 안 한다.
    pub fn stop(&mut self) {
        let _ = self.reset_device();
        self.dead = true;
    }

    /// 메모리를 돌려주려고 꺼낸다(장치는 [`VirtioNet::stop`] 으로 멈춘 뒤에만)
    pub fn into_parts(self) -> (H, M) {
        (self.common, self.mem)
    }
}
