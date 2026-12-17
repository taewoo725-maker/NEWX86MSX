// made in Kim.T.W. 수정일 : 2026-11-28
//! Realtek 드라이버: RTL8168/8111 계열(백·기가 PCIe)과 RTL8125(2.5GbE). 폴링 링, 오류 복구(재초기화) 포함. 순수 논리 — 칩은 [`Hw`], 메모리는 [`Mem`].
//!
//! 근거와 범위(자세한 표: `docs\PCI유선랜_RTL8168_20261128.md`):
//! - 8168 계열: Redox `rtl8168d`(MIT)의 최소 초기화 + OpenBSD `re(4)`(BSD)의 판별 변종(C+ 명령·RxDV 문·early-off·STOPREQ). 칩이 펌웨어(BIOS)에서 받은
//!   PHY 설정을 그대로 쓰고, 꺼져 있거나 링크가 오래 안 올라올 때만 PHY 를 깨운다/자동협상을 다시 시작한다.
//! - 8125: OpenBSD `rge(4)`(ISC)의 초기화에서 **MCU·PHY 펌웨어 표를 뺀** 나머지(OOB 나오기·MAC OCP 설정·자동협상 2.5G 광고). 실기 미확인.
//!
//! 복구: 시스템 오류·송신 멈춤(워치독)·칩이 사라진 읽기(전부 1)에서 칩을 처음부터 다시 켠다(링은 새로 만들고 MAC 은 유지, 최소 1초 간격).
//! 이 파일은 펌웨어를 부르지 않으므로 IO 코어에서 돌아간다. PCI 설정 공간 일(ASPM·MSI)은 시작 때 [`crate::uefi`] 가 미리 한다.

use crate::chips::{Chip8125, Chip8168, Family, Flags, Gen8125, LinkInfo, chip_8125, chip_8168, decode_phystatus, mac_valid};
use crate::desc::{self, RxVerdict};
use crate::{Hw, Mem, Snapshot};

// ---- 공통 레지스터
const IDR0: usize = 0x00;
const MAR0: usize = 0x08;
const TNPDS: usize = 0x20;
const THPDS: usize = 0x28;
const CMD: usize = 0x37;
const TXCFG: usize = 0x40;
const RXCFG: usize = 0x44;
const CFG9346: usize = 0x50;
const PHYSTATUS: usize = 0x6C;
const PMCH: usize = 0x6F;
const RMS: usize = 0xDA;
const CPLUS: usize = 0xE0;
const RDSAR: usize = 0xE4;
const MTPS: usize = 0xEC;
// ---- 8168 전용
const TXPOLL: usize = 0x38;
const IMR: usize = 0x3C;
const ISR: usize = 0x3E;
const PHYAR: usize = 0x60;
const MISC: usize = 0xF0;
// ---- 8125 전용
const IMR_8125: usize = 0x38;
const ISR_8125: usize = 0x3C;
const CSIDR: usize = 0x64;
const CSIAR: usize = 0x68;
const TXSTART_8125: usize = 0x90;
const MACOCP: usize = 0xB0;
const PHYOCP: usize = 0xB8;
const ADDR0_8125: usize = 0x19E0;
const ADDR1_8125: usize = 0x19E4;

// ---- 명령 레지스터 비트
const CMD_RESET: u8 = 0x10;
const CMD_RX: u8 = 0x08;
const CMD_TX: u8 = 0x04;
const CMD_STOPREQ: u8 = 0x80;
// ---- 인터럽트 상태 비트(우리는 인터럽트를 안 쓰고 상태만 본다)
const I_RX_ERR: u32 = 0x02;
const I_RX_OVERRUN: u32 = 0x10;
const I_RX_FIFO_OVER: u32 = 0x40;
const I_SYS_ERR: u32 = 0x8000;
/// 수신 설정: 서 있는 주소·방송·멀티캐스트 받기
const RX_ACCEPT: u32 = 0x0E;
/// 8168: FIFO 문턱 없음(0xE000) + DMA 무제한(0x700)
const RXCFG_BASE_8168: u32 = 0xE700;
/// 송신 설정: 프레임 간격 + DMA 2048
const TXCFG_VAL: u32 = 0x0300_0700;
/// TxConfig 의 "송신 큐 비었음"
const TXCFG_QUEUE_EMPTY: u32 = 0x800;

/// 복구 이유 — 통계에 숫자로 남는다
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Why {
    None = 0,
    /// 인터럽트 상태의 시스템 오류 비트
    SysErr = 1,
    /// 송신 서술자가 오래 칩에 묶여 있음
    TxStall = 2,
    /// 레지스터가 전부 1(칩이 사라짐/링크 아래로 내려감)
    Gone = 3,
}

/// 초기화 실패 이유
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitError {
    /// 계열을 구동하지 않음(RTL8126·8127 등)
    Unsupported,
    /// 레지스터가 전부 1 — 장치가 응답하지 않음
    NoResponse,
    /// 소프트 리셋이 끝나지 않음
    ResetTimeout,
    /// 8125 의 알 수 없는 판(TxConfig 값을 담는다)
    UnknownChip8125(u32),
    /// MAC 주소가 쓸 수 없는 값(전부 0·전부 1·멀티캐스트)
    BadMac,
    /// DMA 메모리가 모자람
    MemTooSmall,
    /// 서술자 주소가 4 GiB 아래·256 정렬이 아님
    BadMem,
    /// PHY 레지스터 읽기·쓰기가 끝나지 않음
    PhyTimeout,
    /// virtio: 모던(1.x) 기능 목록이 없거나 영역이 모자람(레거시 I/O 전용 장치)
    NoCaps,
    /// virtio: VERSION_1 이 없거나 장치가 우리가 고른 기능을 거절함(FEATURES_OK 가 안 남)
    Features,
    /// virtio: 가상큐를 쓸 수 없음(크기 0·켜지지 않음)
    Queue,
}

/// 초기화 실패 때 칩·메모리를 돌려준다(부른 쪽이 메모리를 펌웨어에 돌려줘야 하므로)
pub struct Failed<H, M> {
    pub err: InitError,
    pub hw: H,
    pub mem: M,
}

/// 드라이버 내부 통계(공개 칸 [`Snapshot`] 과 같은 내용)
type Stats = Snapshot;

/// Realtek 랜 드라이버 하나.
pub struct Rtl<H: Hw, M: Mem> {
    hw: H,
    mem: M,
    family: Family,
    name: &'static str,
    flags: Flags,
    gen8125: Option<Gen8125>,
    xid: u32,
    mac: [u8; 6],
    rx_i: usize,
    tx_prod: usize,
    tx_cons: usize,
    /// 송신이 처음 밀린 시각(µs), 0 = 밀린 것 없음
    tx_stall_since: u64,
    link: LinkInfo,
    link_poll_us: u64,
    /// 링크가 끊긴 채로 시작한 시각(µs), 0 = 올라와 있음
    link_down_since: u64,
    /// 링크 복구를 위해 자동협상을 다시 시작한 횟수(최대 3)
    kicks: u8,
    last_kick_us: u64,
    service_us: u64,
    last_recover_us: u64,
    dead: bool,
    stats: Stats,
}

impl<H: Hw, M: Mem> Rtl<H, M> {
    // ------------------------------------------------------------ 시작
    /// 칩을 처음부터 켠다. `family` 는 PCI 장치 번호로 정한 계열. 단계 기록은 시험판에서만 나간다.
    /// 실패하면 `hw`·`mem` 을 돌려준다.
    pub fn init(hw: H, mem: M, family: Family) -> Result<Self, Failed<H, M>> {
        let fail = |err, hw, mem| Err(Failed { err, hw, mem });
        if !matches!(family, Family::Rtl8168 | Family::Rtl8125) {
            return fail(InitError::Unsupported, hw, mem);
        }
        if mem.size() < desc::MEM_BYTES {
            return fail(InitError::MemTooSmall, hw, mem);
        }
        if !mem.dev_base().is_multiple_of(256) {
            return fail(InitError::BadMem, hw, mem);
        }
        crate::publish_reset();
        let mut s = Self {
            hw,
            mem,
            family,
            name: "",
            flags: Flags::NONE,
            gen8125: None,
            xid: 0,
            mac: [0; 6],
            rx_i: 0,
            tx_prod: 0,
            tx_cons: 0,
            tx_stall_since: 0,
            link: LinkInfo::default(),
            link_poll_us: 0,
            link_down_since: 0,
            kicks: 0,
            last_kick_us: 0,
            service_us: 0,
            last_recover_us: 0,
            dead: false,
            stats: Stats::default(),
        };
        match s.identify().and_then(|()| s.bring_up(true)) {
            Ok(()) => {
                s.link_down_since = if s.link.up { 0 } else { s.hw.now_us().max(1) };
                Ok(s)
            }
            Err(err) => Err(Failed { err, hw: s.hw, mem: s.mem }),
        }
    }

    /// 칩 판을 읽고 이름·깃발을 정하고 MAC 을 읽는다.
    fn identify(&mut self) -> Result<(), InitError> {
        let txcfg = self.hw.r32(TXCFG);
        dstage!("nic.id");
        dnote!("nic txcfg={txcfg:08X} cmd={:02X} phy={:02X}", self.hw.r8(CMD), self.hw.r8(PHYSTATUS));
        if txcfg == 0xFFFF_FFFF {
            return Err(InitError::NoResponse);
        }
        self.xid = txcfg;
        match self.family {
            Family::Rtl8168 => {
                let c: Option<&Chip8168> = chip_8168(txcfg);
                match c {
                    Some(c) => {
                        self.name = c.name;
                        self.flags = c.flags;
                    }
                    None => {
                        // 표에 없는 판: 새 판(0x4C 이상)은 새 계열 깃발로, 옛 판은 깃발 없이 일반 처리
                        self.name = "RTL8168 family (unknown rev)";
                        self.flags = if txcfg & crate::chips::XID_MASK_8168 >= 0x4C00_0000 { Flags::PHYWAKE.or(Flags::MACSTAT).or(Flags::CMDSTOP).or(Flags::WAITTXQ).or(Flags::EARLYOFFV2).or(Flags::RXDVGATE) } else { Flags::NONE };
                    }
                }
                dnote!("nic chip={} flags={:02X}", self.name, self.flags.0);
                let mut m = [0u8; 6];
                for (i, b) in m.iter_mut().enumerate() {
                    *b = self.hw.r8(IDR0 + i);
                }
                self.mac = m;
            }
            Family::Rtl8125 => {
                let c: Option<&Chip8125> = chip_8125(txcfg);
                let Some(c) = c else {
                    return Err(InitError::UnknownChip8125(txcfg));
                };
                self.name = c.name;
                self.gen8125 = Some(c.gen_);
                dnote!("nic chip={} gen={:?}", self.name, c.gen_);
                let mut m = [0u8; 6];
                for (i, b) in m.iter_mut().enumerate() {
                    *b = self.hw.r8(IDR0 + i);
                }
                // 영구 주소 칸(IDR 은 바뀔 수 있음)
                let (lo, hi) = (self.hw.r32(ADDR0_8125), self.hw.r16(ADDR1_8125));
                let alt = [lo as u8, (lo >> 8) as u8, (lo >> 16) as u8, (lo >> 24) as u8, hi as u8, (hi >> 8) as u8];
                if mac_valid(&alt) {
                    m = alt;
                }
                self.mac = m;
            }
            Family::Virtio | Family::E1000 | Family::E1000e | Family::Unsupported => return Err(InitError::Unsupported),
        }
        dnote!("nic mac={:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", self.mac[0], self.mac[1], self.mac[2], self.mac[3], self.mac[4], self.mac[5]);
        if !mac_valid(&self.mac) {
            return Err(InitError::BadMac);
        }
        Ok(())
    }

    /// 칩 이름
    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn mac(&self) -> [u8; 6] {
        self.mac
    }

    /// 계열
    pub fn family(&self) -> Family {
        self.family
    }

    /// 칩 판(TxConfig 원본 값)
    pub fn xid(&self) -> u32 {
        self.xid
    }

    /// 내부 통계
    pub fn stats(&self) -> Snapshot {
        self.stats
    }

    /// 칩이 응답하지 않아 포기한 상태인가
    pub fn is_dead(&self) -> bool {
        self.dead
    }

    /// 돌려주기 전에: 송수신을 멈추고(DMA 끝) 칩을 리셋한다. 그 뒤 메모리를 풀어도 된다.
    pub fn stop(&mut self) {
        if self.family == Family::Rtl8125 {
            self.stop_8125();
        } else {
            self.stop_8168();
            self.hw.w8(CMD, CMD_RESET);
            self.wait(100_000, |s| s.hw.r8(CMD) & CMD_RESET == 0);
        }
        self.imask_off();
        crate::publish(&self.stats);
    }

    // ------------------------------------------------------------ 보조
    /// 조건이 참이 될 때까지 최대 `timeout_us` 기다린다(10 µs 간격). 참이 되면 `true`.
    fn wait(&self, timeout_us: u64, mut f: impl FnMut(&Self) -> bool) -> bool {
        let end = self.hw.now_us() + timeout_us;
        loop {
            if f(self) {
                return true;
            }
            if self.hw.now_us() >= end {
                return false;
            }
            self.hw.delay_us(10);
        }
    }

    fn imask_off(&self) {
        match self.family {
            Family::Rtl8125 => {
                self.hw.w32(IMR_8125, 0);
                self.hw.w32(ISR_8125, self.hw.r32(ISR_8125));
            }
            _ => {
                self.hw.w16(IMR, 0);
                self.hw.w16(ISR, 0xFFFF);
            }
        }
    }

    /// 송수신 서술자 링과 칩 주소 레지스터에 줄 값을 만든다(서술자 초기값 쓰기). 칩은 아직 안 켠 상태여야 한다.
    fn setup_rings(&mut self) {
        let base = self.mem.dev_base();
        for i in 0..desc::RX_N {
            let o = desc::rx_desc(i);
            let a = base + desc::rx_buf(i) as u64;
            self.mem.w32(o + desc::OFF_OPTS2, 0);
            self.mem.w32(o + desc::OFF_ADDR_LO, a as u32);
            self.mem.w32(o + desc::OFF_ADDR_HI, (a >> 32) as u32);
            self.mem.w32(o + desc::OFF_OPTS1, desc::rx_opts1(i + 1 == desc::RX_N));
        }
        for i in 0..desc::TX_N {
            let o = desc::tx_desc(i);
            let a = base + desc::tx_buf(i) as u64;
            self.mem.w32(o + desc::OFF_OPTS2, 0);
            self.mem.w32(o + desc::OFF_ADDR_LO, a as u32);
            self.mem.w32(o + desc::OFF_ADDR_HI, (a >> 32) as u32);
            self.mem.w32(o + desc::OFF_OPTS1, if i + 1 == desc::TX_N { desc::EOR } else { 0 });
        }
        self.rx_i = 0;
        self.tx_prod = 0;
        self.tx_cons = 0;
        self.tx_stall_since = 0;
    }

    /// 칩에 링 주소를 쓴다(위 → 아래 순서)
    fn load_ring_addrs(&self) {
        let base = self.mem.dev_base();
        let tx = base + desc::TX_RING_OFF as u64;
        let rx = base + desc::RX_RING_OFF as u64;
        self.hw.w32(TNPDS + 4, (tx >> 32) as u32);
        self.hw.w32(TNPDS, tx as u32);
        self.hw.w32(RDSAR + 4, (rx >> 32) as u32);
        self.hw.w32(RDSAR, rx as u32);
    }

    fn mac_filter_all_multicast(&self) {
        self.hw.w32(MAR0, 0xFFFF_FFFF);
        self.hw.w32(MAR0 + 4, 0xFFFF_FFFF);
    }

    /// 칩을 (다시) 켠다. `first` = 처음 시작(PHY 깨우기·자동협상 시작 포함), 아니면 복구.
    fn bring_up(&mut self, first: bool) -> Result<(), InitError> {
        let r = match self.family {
            Family::Rtl8125 => self.up_8125(first),
            _ => self.up_8168(first),
        };
        if r.is_ok() {
            self.poll_link_now();
        }
        r
    }

    // ------------------------------------------------------------ 8168 계열
    fn stop_8168(&mut self) {
        // 받기를 먼저 끊어 칩이 이미 풀어 준 버퍼에 DMA 하지 않게 한다
        self.hw.w32(RXCFG, self.hw.r32(RXCFG) & !0x0F);
        if self.flags.has(Flags::RXDVGATE) {
            self.hw.w32(MISC, self.hw.r32(MISC) | (1 << 19));
        }
        if self.flags.has(Flags::CMDSTOP) {
            self.hw.w8(CMD, CMD_STOPREQ | CMD_TX | CMD_RX);
            if self.flags.has(Flags::WAITTXQ) {
                self.wait(10_000, |s| s.hw.r32(TXCFG) & TXCFG_QUEUE_EMPTY != 0);
            }
        } else {
            self.hw.w8(CMD, 0);
        }
        self.hw.delay_us(1000);
        self.imask_off();
    }

    fn mdio_write(&self, reg: u8, val: u16) -> bool {
        self.hw.w32(PHYAR, 0x8000_0000 | (u32::from(reg) << 16) | u32::from(val));
        let ok = self.wait(2000, |s| s.hw.r32(PHYAR) & 0x8000_0000 == 0);
        self.hw.delay_us(20);
        ok
    }

    fn mdio_read(&self, reg: u8) -> Option<u16> {
        self.hw.w32(PHYAR, u32::from(reg) << 16);
        let ok = self.wait(2000, |s| s.hw.r32(PHYAR) & 0x8000_0000 != 0);
        self.hw.delay_us(20);
        ok.then(|| self.hw.r32(PHYAR) as u16)
    }

    /// PHY 가 꺼져 있으면 깨운다(BIOS 가 PHY 를 꺼 둔 PC 가 있음). 링크 협상은 건드리지 않는다.
    fn phy_wake_8168(&self) {
        if self.flags.has(Flags::PHYWAKE_PM) {
            self.hw.w8(PMCH, self.hw.r8(PMCH) | 0x80);
        }
        if self.flags.has(Flags::PHYWAKE) {
            self.mdio_write(0x1F, 0);
            self.mdio_write(0x0E, 0);
        }
        if let Some(bmcr) = self.mdio_read(0) {
            dnote!("nic bmcr={bmcr:04X}");
            if bmcr & 0x0800 != 0 {
                // 전원 내림(PDOWN) 해제 + 자동협상 시작
                self.mdio_write(0, (bmcr & !0x0800) | 0x1000 | 0x0200);
            }
        }
    }

    /// 자동협상을 다시 시작한다(광고: 10/100 전·반이중 + 1000 전이중·반이중)
    fn phy_restart_8168(&self) {
        self.mdio_write(4, 0x01E1);
        self.mdio_write(9, 0x0300);
        self.mdio_write(0, 0x1000 | 0x0200);
    }

    fn up_8168(&mut self, first: bool) -> Result<(), InitError> {
        dstage!("nic.reset");
        self.stop_8168();
        self.hw.w8(CMD, CMD_RESET);
        if !self.wait(100_000, |s| s.hw.r8(CMD) & CMD_RESET == 0) {
            dnote!("nic reset timeout cmd={:02X}", self.hw.r8(CMD));
            return Err(InitError::ResetTimeout);
        }
        if self.hw.r32(TXCFG) == 0xFFFF_FFFF {
            return Err(InitError::NoResponse);
        }
        dnote!("nic reset ok");
        if first {
            self.phy_wake_8168();
        }
        dstage!("nic.rings");
        self.setup_rings();
        // C+ 명령은 다른 설정보다 먼저
        let cplus = 0x0001 | 0x0008 | if self.flags.has(Flags::MACSTAT) { 0x0080 } else { 0x0002 };
        self.hw.w16(CPLUS, cplus);
        self.hw.w8(CFG9346, 0xC0); // 설정 잠금 풀기
        self.load_ring_addrs();
        self.hw.w32(THPDS + 4, 0);
        self.hw.w32(THPDS, 0);
        if self.flags.has(Flags::RXDVGATE) {
            self.hw.w32(MISC, self.hw.r32(MISC) & !(1 << 19));
        }
        self.hw.w32(TXCFG, TXCFG_VAL);
        self.hw.w8(MTPS, 0x3B);
        let mut rx = RXCFG_BASE_8168 | RX_ACCEPT;
        if self.flags.has(Flags::EARLYOFF) {
            rx |= 0x3800;
        } else if self.flags.has(Flags::EARLYOFFV2) {
            rx |= 0x0800;
        }
        self.hw.w32(RXCFG, rx);
        self.hw.w8(CMD, CMD_TX | CMD_RX);
        self.hw.w16(RMS, desc::RX_MAX);
        self.mac_filter_all_multicast();
        self.imask_off();
        self.hw.w8(CFG9346, 0);
        dnote!("nic rings up cmd={:02X} cplus={:04X} rxcfg={:08X} txcfg={:08X}", self.hw.r8(CMD), self.hw.r16(CPLUS), self.hw.r32(RXCFG), self.hw.r32(TXCFG));
        Ok(())
    }

    // ------------------------------------------------------------ 8125
    fn mac_ocp_r(&self, reg: u16) -> u16 {
        self.hw.w32(MACOCP, (u32::from(reg) >> 1) << 16);
        self.hw.r32(MACOCP) as u16
    }

    fn mac_ocp_w(&self, reg: u16, val: u16) {
        self.hw.w32(MACOCP, ((u32::from(reg) >> 1) << 16) | u32::from(val) | 0x8000_0000);
    }

    /// MAC OCP 레지스터: `clr` 비트를 끄고 `set` 비트를 켠다
    fn mac_ocp_mod(&self, reg: u16, clr: u16, set: u16) {
        let v = self.mac_ocp_r(reg);
        self.mac_ocp_w(reg, (v & !clr) | set);
    }

    fn phy_ocp_r(&self, reg: u16) -> u16 {
        self.hw.w32(PHYOCP, (u32::from(reg) >> 1) << 16);
        self.wait(20_000, |s| s.hw.r32(PHYOCP) & 0x8000_0000 != 0);
        self.hw.r32(PHYOCP) as u16
    }

    fn phy_ocp_w(&self, reg: u16, val: u16) {
        self.hw.w32(PHYOCP, ((u32::from(reg) >> 1) << 16) | 0x8000_0000 | u32::from(val));
        self.wait(20_000, |s| s.hw.r32(PHYOCP) & 0x8000_0000 == 0);
    }

    fn phy_ocp_mod(&self, reg: u16, clr: u16, set: u16) {
        let v = self.phy_ocp_r(reg);
        self.phy_ocp_w(reg, (v & !clr) | set);
    }

    fn csi_w(&self, reg: u32, val: u32) {
        self.hw.w32(CSIDR, val);
        self.hw.w32(CSIAR, (reg & 0xFFF) | (0xF << 12) | 0x8000_0000);
        self.wait(20_000, |s| s.hw.r32(CSIAR) & 0x8000_0000 == 0);
        self.hw.delay_us(20);
    }

    fn csi_r(&self, reg: u32) -> u32 {
        self.hw.w32(CSIAR, (reg & 0xFFF) | (0xF << 12));
        self.wait(20_000, |s| s.hw.r32(CSIAR) & 0x8000_0000 != 0);
        self.hw.delay_us(20);
        self.hw.r32(CSIDR)
    }

    /// ASPM·CLKREQ 켜기 끄기(칩 쪽 — 설정 잠금을 풀었다 되돌림)
    fn aspm_off_8125(&self) {
        let was_unlocked = self.hw.r8(CFG9346) & 0xC0 == 0xC0;
        if !was_unlocked {
            self.hw.w8(CFG9346, self.hw.r8(CFG9346) | 0xC0);
        }
        self.hw.w8(0x53, self.hw.r8(0x53) & !0x80); // CFG2 CLKREQ
        self.hw.w8(0x56, self.hw.r8(0x56) & !0x01); // CFG5 PME 상태
        if !was_unlocked {
            self.hw.w8(CFG9346, self.hw.r8(CFG9346) & !0xC0);
        }
    }

    fn stop_8125(&mut self) -> bool {
        self.hw.w32(RXCFG, self.hw.r32(RXCFG) & !0x3F);
        self.hw.w8(0xF2, self.hw.r8(0xF2) | 0x08); // RxDV 문 닫기
        self.hw.w8(CMD, self.hw.r8(CMD) | CMD_STOPREQ);
        self.hw.delay_us(200);
        let fifo_empty = self.wait(150_000, |s| s.hw.r8(0xD3) & 0x30 == 0x30);
        if self.gen8125 != Some(Gen8125::A) {
            self.wait(150_000, |s| s.hw.r16(0xE2) & 0x0103 == 0x0103);
        }
        self.hw.w8(CMD, self.hw.r8(CMD) & (CMD_TX | CMD_RX));
        self.hw.w8(CMD, CMD_RESET);
        let ok = self.wait(100_000, |s| s.hw.r8(CMD) & CMD_RESET == 0);
        dnote!("nic8125 stop fifo_empty={fifo_empty} reset={ok}");
        ok
    }

    /// 8125 의 "OOB(관리 펌웨어) 나오기": 칩의 관리 MCU 가 갖고 있던 제어를 호스트로 가져온다.
    fn exit_oob_8125(&mut self) -> bool {
        self.mac_ocp_w(0xC0BC, 0x00FF); // RealWoW 끄기
        if !self.stop_8125() {
            return false;
        }
        self.hw.w8(0xD3, self.hw.r8(0xD3) & !0x80); // MCUCMD IS_OOB 끄기
        self.mac_ocp_mod(0xE8DE, 0x4000, 0);
        self.wait(1000, |s| s.hw.r16(0xD2) & 0x0200 != 0);
        self.mac_ocp_w(0xC0AA, 0x07D0);
        self.mac_ocp_w(0xC0A6, 0x01B5);
        self.mac_ocp_w(0xC01E, 0x5555);
        self.wait(1000, |s| s.hw.r16(0xD2) & 0x0200 != 0);
        if self.mac_ocp_r(0xD42C) & 0x0100 != 0 {
            self.wait(100_000, |s| s.phy_ocp_r(0xA420) & 7 == 2);
            self.mac_ocp_mod(0xD42C, 0x0100, 0);
            if self.gen8125 != Some(Gen8125::A) {
                self.phy_ocp_mod(0xA466, 0x0001, 0);
            }
            self.phy_ocp_mod(0xA468, 0x000A, 0);
        }
        true
    }

    fn up_8125(&mut self, first: bool) -> Result<(), InitError> {
        let g = self.gen8125.unwrap_or(Gen8125::A);
        dstage!("nic.reset");
        if !self.exit_oob_8125() {
            dnote!("nic8125 oob/reset timeout");
            return Err(InitError::ResetTimeout);
        }
        if self.hw.r32(TXCFG) == 0xFFFF_FFFF {
            return Err(InitError::NoResponse);
        }
        // PHY 전원 켜기(PMCH 비트 7·6 + BMCR 자동협상, PHY 가 준비될 때까지)
        self.hw.w8(PMCH, self.hw.r8(PMCH) | 0xC0);
        self.phy_ocp_w(0xA400, 0x1000);
        self.wait(100_000, |s| s.phy_ocp_r(0xA420) & 7 == 3);
        // MAC MCU 펌웨어(패치) 표는 넣지 않는다 — 칩 기본·BIOS 가 올려 둔 상태 그대로 (실기 확인 항목)
        self.aspm_off_8125();
        self.hw.w8(0xF1, self.hw.r8(0xF1) & !0x80);
        self.mac_ocp_mod(0xD40A, 0x0010, 0); // UPS 끄기
        self.csi_w(0x108, self.csi_r(0x108) | 0x0010_0000);
        // ---- 아래는 rge_init 의 칩 설정 (8125A/B/D 공통 + 판별)
        dnote!("nic8125 oob ok");
        dstage!("nic.rings");
        self.setup_rings();
        self.hw.w8(CFG9346, self.hw.r8(CFG9346) | 0xC0);
        self.hw.w8(0xF1, self.hw.r8(0xF1) & !0x80);
        self.aspm_off_8125();
        self.hw.w16(0x6048, 1500 + 14 + 32); // EEE 송신 유휴 타이머(최대 프레임 + 32)
        self.load_ring_addrs();
        // 수신·송신 설정(ENBDESCV1(비트 24) 는 끈 16바이트 서술자 형식)
        let rxcfg: u32 = match g {
            Gen8125::A => 0x4000_0700,
            Gen8125::B => 0x4000_0C00,
            Gen8125::D => 0x4020_0C00,
        };
        self.hw.w32(RXCFG, rxcfg | RX_ACCEPT);
        self.hw.w32(TXCFG, TXCFG_VAL);
        if g != Gen8125::D {
            self.hw.w16(0x0382, 0x221B);
        }
        self.hw.w32(0x4500, 0); // RSS 끄기
        self.hw.w16(0x4800, self.hw.r16(0x4800) & !0x001C);
        self.hw.w8(0x52, self.hw.r8(0x52) & !0x10); // CFG1 속도 낮추기 끄기
        self.mac_ocp_w(0xC140, 0xFFFF);
        self.mac_ocp_w(0xC142, 0xFFFF);
        self.mac_ocp_mod(0xEB58, 0, 0x0001);
        let e614 = self.mac_ocp_r(0xE614) & !0x0700;
        self.mac_ocp_w(0xE614, e614 | if g == Gen8125::B { 0x0200 } else { 0x0300 });
        self.mac_ocp_mod(0xE63E, 0x0C00, 0);
        self.mac_ocp_mod(0xE63E, 0x0030, 0x0020);
        self.mac_ocp_mod(0xC0B4, 0x0001, 0);
        self.mac_ocp_mod(0xC0B4, 0, 0x0001);
        self.mac_ocp_mod(0xC0B4, 0, 0x000C);
        self.mac_ocp_mod(0xEB6A, 0x00FF, 0x0033);
        self.mac_ocp_mod(0xEB50, 0x03E0, 0x0040);
        self.mac_ocp_mod(0xE056, 0x00F0, 0);
        self.hw.w8(0x57, 0x10); // TDFNR
        self.mac_ocp_mod(0xE040, 0x1000, 0);
        self.mac_ocp_mod(0xEA1C, 0x0003, 0x0001);
        self.mac_ocp_w(0xE0C0, if g == Gen8125::D { 0x4403 } else { 0x4000 });
        self.mac_ocp_mod(0xE052, 0, 0x0060);
        self.mac_ocp_mod(0xE052, 0x0088, 0);
        self.mac_ocp_mod(0xD430, 0x0FFF, 0x045F);
        self.hw.w8(0xD0, self.hw.r8(0xD0) | 0xC0); // DLLPR
        self.hw.w8(0xF2, self.hw.r8(0xF2) | 0x40); // PPSW
        if g == Gen8125::A {
            self.hw.w8(0xD3, self.hw.r8(0xD3) | 0x01);
        }
        if g != Gen8125::D {
            self.mac_ocp_mod(0xE080, 0x0002, 0); // EEE plus 끄기
        }
        self.mac_ocp_mod(0xEA1C, 0x0004, 0);
        self.mac_ocp_mod(0xEB54, 0, 0x0001); // TCAM 지우기
        self.hw.delay_us(1);
        self.mac_ocp_mod(0xEB54, 0x0001, 0);
        self.hw.w16(0x1880, self.hw.r16(0x1880) & !0x0030);
        if g != Gen8125::A {
            self.hw.w8(0x34, self.hw.r8(0x34) & !0x01); // INT_CFG0 EN 끄기
        }
        for r in [0x58usize, 0x5C, 0x8C, 0xF4] {
            self.hw.w32(r, 0); // 타이머 인터럽트
        }
        let nmiti = if g == Gen8125::B { 32 } else { 64 };
        for i in 0..nmiti {
            self.hw.w32(0x0A00 + i * 4, 0); // 인터럽트 완화 타이머
        }
        self.mac_ocp_mod(0xC0AC, 0, 0x1F80);
        self.mac_ocp_w(0xE098, 0xC302);
        self.mac_ocp_mod(0xE032, 0x0003, 0);
        let c98 = self.csi_r(0x98) & !0x0000_FF00;
        self.csi_w(0x98, c98);
        self.hw.delay_us(20);
        if g == Gen8125::D {
            self.mac_ocp_mod(0xE092, 0x00FF, 0x0008);
        } else {
            self.mac_ocp_mod(0xE092, 0x00FF, 0);
        }
        self.hw.w16(CPLUS, self.hw.r16(CPLUS) | 0x0020);
        let _ = self.hw.r16(CPLUS);
        self.hw.w16(RMS, desc::RX_MAX | if g == Gen8125::D { 0x8000 } else { 0 });
        self.hw.w8(0xF2, self.hw.r8(0xF2) & !0x08); // RxDV 문 열기
        self.mac_filter_all_multicast();
        self.aspm_off_8125();
        self.hw.w8(CFG9346, self.hw.r8(CFG9346) & !0xC0); // 설정 잠금
        self.hw.delay_us(10);
        if first {
            // 자동협상: 10/100/1000 + 2.5G 광고, PHY 리셋 + 재협상
            self.phy_ocp_mod(0xA428, 0x0200, 0);
            self.phy_ocp_mod(0xA5EA, 0x0001, 0);
            self.phy_ocp_mod(0xA5D4, 0x0080, 0x0080);
            self.phy_ocp_w(0xA408, 0x01E1 | 0x0C00); // ANAR + 비대칭 일시정지
            self.phy_ocp_w(0xA412, 0x0300); // 1000BASE-T 광고
            self.phy_ocp_w(0xA400, 0x8000 | 0x1000 | 0x0200);
        }
        self.hw.w8(CMD, CMD_TX | CMD_RX);
        self.imask_off();
        dnote!("nic8125 up cmd={:02X} rxcfg={:08X} txcfg={:08X} phy={:04X}", self.hw.r8(CMD), self.hw.r32(RXCFG), self.hw.r32(TXCFG), self.hw.r16(PHYSTATUS));
        Ok(())
    }

    // ------------------------------------------------------------ 링크
    fn read_phystatus(&self) -> LinkInfo {
        let v = match self.family {
            Family::Rtl8125 => self.hw.r16(PHYSTATUS),
            _ => u16::from(self.hw.r8(PHYSTATUS)),
        };
        decode_phystatus(v)
    }

    fn poll_link_now(&mut self) {
        let now = self.hw.now_us();
        self.link_poll_us = now;
        let l = self.read_phystatus();
        if l.up != self.link.up {
            self.stats.link_changes += 1;
            if l.up {
                self.stats.first |= 1;
                self.link_down_since = 0;
                self.kicks = 0;
            } else {
                self.link_down_since = now.max(1);
            }
        }
        self.link = l;
        self.stats.link_mbps = if l.up { u32::from(l.mbps) } else { 0 };
        self.stats.link_full = l.full_duplex;
        crate::publish(&self.stats);
    }

    /// 케이블이 연결됐나. 칩에는 50 ms 마다만 묻는다. 한동안 안 올라오면 자동협상을 다시 시작한다(최대 3번, 5 초 간격 — 케이블이 없으면 소용없지만 해가 없음).
    pub fn link(&mut self) -> bool {
        if self.dead {
            return false;
        }
        let now = self.hw.now_us();
        if now.saturating_sub(self.link_poll_us) >= 50_000 {
            self.poll_link_now();
            if !self.link.up && self.link_down_since != 0 && self.kicks < 3 && now.saturating_sub(self.link_down_since) >= 5_000_000 && now.saturating_sub(self.last_kick_us) >= 5_000_000 {
                self.kicks += 1;
                self.last_kick_us = now;
                match self.family {
                    Family::Rtl8125 => self.phy_ocp_w(0xA400, 0x8000 | 0x1000 | 0x0200),
                    _ => self.phy_restart_8168(),
                }
            }
        }
        self.link.up
    }

    /// 마지막으로 읽은 링크 상태(칩에 묻지 않음)
    pub fn link_info(&self) -> LinkInfo {
        self.link
    }

    // ------------------------------------------------------------ 송신
    /// 송신 끝난 서술자를 거둔다(소유 비트가 0 이 된 것)
    fn reclaim_tx(&mut self) {
        let mut n = 0;
        while self.tx_cons != self.tx_prod {
            let o = desc::tx_desc(self.tx_cons);
            if self.mem.r32(o + desc::OFF_OPTS1) & desc::OWN != 0 {
                break;
            }
            self.tx_cons = desc::next(self.tx_cons, desc::TX_N);
            self.stats.tx_ok += 1;
            self.stats.first |= 2;
            n += 1;
        }
        if n > 0 {
            self.tx_stall_since = if self.tx_cons == self.tx_prod { 0 } else { self.hw.now_us().max(1) };
        }
    }

    /// 프레임 하나 보내기(이더넷 머리부터, FCS 제외). 링이 차면(또는 너무 크면, 죽었으면) `false`.
    pub fn tx(&mut self, frame: &[u8]) -> bool {
        if self.dead {
            return false;
        }
        let Some(len) = desc::tx_len(frame.len()) else { return false };
        self.reclaim_tx();
        let next = desc::next(self.tx_prod, desc::TX_N);
        if next == self.tx_cons {
            self.stats.tx_full += 1;
            return false;
        }
        let i = self.tx_prod;
        let b = desc::tx_buf(i);
        self.mem.write(b, frame);
        if len > frame.len() {
            // 짧은 프레임은 0 으로 채움
            let pad = [0u8; desc::MIN_FRAME];
            self.mem.write(b + frame.len(), &pad[..len - frame.len()]);
        }
        let o = desc::tx_desc(i);
        self.mem.w32(o + desc::OFF_OPTS2, 0);
        self.mem.w32(o + desc::OFF_OPTS1, desc::tx_opts1(len, next == 0));
        if self.tx_cons == self.tx_prod {
            self.tx_stall_since = self.hw.now_us().max(1);
        }
        self.tx_prod = next;
        match self.family {
            Family::Rtl8125 => self.hw.w16(TXSTART_8125, 0x0001),
            _ => self.hw.w8(TXPOLL, 0x40),
        }
        true
    }

    // ------------------------------------------------------------ 수신
    /// 받은 프레임이 있으면 `buf` 에 담고 길이를 돌려준다(FCS 제외). 0 = 없음. 기다리지 않는다. 오류 프레임은 조용히 버린다.
    /// 호출될 때마다(최대 250 µs 에 한 번) 칩 상태를 살피고 필요하면 복구한다.
    pub fn rx(&mut self, buf: &mut [u8]) -> usize {
        if self.dead {
            return 0;
        }
        self.service();
        if self.dead {
            return 0;
        }
        let (mask, err) = match self.family {
            Family::Rtl8125 => (desc::RX_LEN_MASK_8125, desc::RX_ERR_8125),
            _ => (desc::RX_LEN_MASK_8168, desc::RX_ERR_8168),
        };
        for _ in 0..desc::RX_N {
            let o = desc::rx_desc(self.rx_i);
            let opts1 = self.mem.r32(o + desc::OFF_OPTS1);
            match desc::classify_rx(opts1, mask, err) {
                RxVerdict::Pending => return 0,
                RxVerdict::Bad => {
                    self.stats.rx_bad += 1;
                    self.recycle_rx();
                }
                RxVerdict::Frame(n) => {
                    if n > buf.len() {
                        // 받는 칸보다 큰 프레임: 잘린 채 넘기지 않고 버린다
                        self.stats.rx_bad += 1;
                        self.recycle_rx();
                        continue;
                    }
                    self.mem.read(desc::rx_buf(self.rx_i), &mut buf[..n]);
                    self.recycle_rx();
                    self.stats.rx_ok += 1;
                    self.stats.first |= 4;
                    return n;
                }
            }
        }
        0
    }

    /// 지금 서술자를 칩에 돌려주고 다음으로(주소는 그대로, 소유 비트를 마지막에)
    fn recycle_rx(&mut self) {
        let o = desc::rx_desc(self.rx_i);
        self.mem.w32(o + desc::OFF_OPTS2, 0);
        self.mem.w32(o + desc::OFF_OPTS1, desc::rx_opts1(self.rx_i + 1 == desc::RX_N));
        self.rx_i = desc::next(self.rx_i, desc::RX_N);
    }

    // ------------------------------------------------------------ 감시·복구
    fn service(&mut self) {
        let now = self.hw.now_us();
        if now.saturating_sub(self.service_us) < 250 {
            return;
        }
        self.service_us = now;
        let isr = match self.family {
            Family::Rtl8125 => self.hw.r32(ISR_8125),
            _ => u32::from(self.hw.r16(ISR)),
        };
        let gone = match self.family {
            Family::Rtl8125 => isr == 0xFFFF_FFFF,
            _ => isr == 0xFFFF,
        };
        if gone {
            self.recover(Why::Gone, now);
            return;
        }
        if isr != 0 {
            // 쓰면-지우기: 본 만큼 지운다
            match self.family {
                Family::Rtl8125 => self.hw.w32(ISR_8125, isr),
                _ => self.hw.w16(ISR, isr as u16),
            }
            self.stats.last_isr = isr;
            if isr & I_SYS_ERR != 0 {
                self.recover(Why::SysErr, now);
                return;
            }
            if isr & (I_RX_OVERRUN | I_RX_FIFO_OVER | I_RX_ERR) != 0 {
                // 수신 넘침: 서술자를 우리가 비워 주므로 칩이 이어서 받도록 수신을 다시 켜 주기만 한다
                self.hw.w8(CMD, CMD_TX | CMD_RX);
            }
            // 송신 오류(TxErr)는 서술자가 돌아오면 거두므로 따로 하지 않는다
        }
        self.reclaim_tx();
        if self.tx_stall_since != 0 && now.saturating_sub(self.tx_stall_since) > 1_000_000 {
            self.recover(Why::TxStall, now);
            return;
        }
        crate::publish(&self.stats);
    }

    /// 칩을 처음부터 다시 켠다(링은 새로, MAC 유지). 1 초 안에 또 부르면 무시. 실패하면 죽은 것으로 표시한다.
    fn recover(&mut self, why: Why, now: u64) {
        if self.last_recover_us != 0 && now.saturating_sub(self.last_recover_us) < 1_000_000 {
            return;
        }
        self.last_recover_us = now.max(1);
        self.stats.resets += 1;
        self.stats.last_reset_why = why as u32;
        if self.bring_up(false).is_err() {
            self.dead = true;
        }
        self.service_us = self.hw.now_us();
        crate::publish(&self.stats);
    }

    /// 메모리를 돌려주려고 칩과 메모리를 꺼낸다(칩은 [`Rtl::stop`] 으로 멈춘 뒤에만)
    pub fn into_parts(self) -> (H, M) {
        (self.hw, self.mem)
    }
}
