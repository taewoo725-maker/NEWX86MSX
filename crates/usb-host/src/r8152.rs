// made in Kim.T.W. 수정일 : 2026-12-12
//! Realtek RTL8152/8153/8153B USB 유선 랜 드라이버 (제조사 전용 인터페이스, OCP 레지스터 방식) — 9.0.23 `uefi/usbnic_r8152.c` 의 Rust 이식.
//!
//! 칩에 가는 **모든 USB 제어 전송과 기록의 순서가 C 와 한 건도 다르지 않다**는 것을 9.0.23 의 기준값(`tests/data/r8152_ref_expected.txt`,
//! 9개 칩 판 × USB 2.0/3.0 × 4가지 초기 상태 = 72건의 해시)과 같은 가짜 칩으로 맞춰 확인한다(아래 시험).
//! 하드웨어를 만지지 않는다: 제어·벌크 전송과 시간·기록은 [`Env`] 로 받는다. `unsafe` 없음.
//!
//! 레지스터 이름·번호·비트 값은 Realtek 칩의 사실이다(리눅스·U-Boot·FreeBSD 드라이버 모두 같은 값). PHY 보정 펌웨어 패치는 싣지 않는다.
//! 받기는 C 의 "읽기 모드(poll)" 경로만 옮겼다(우리 xHCI 스택에서는 벌크 IN 요청을 걸어 두고 완료를 돌려받으므로 `Env::bulk_in` 이 곧 그것).

/// 기록 글 한 줄 (`Env::log`). 시험판(`diag`)과 시험에서만 낸다 — 제품판 EFI 에 기록 글자가 남지 않게
macro_rules! ll {
    ($e:expr, $s:expr $(,)?) => {
        if false {
            $e.log($s);
        }
    };
}

/// 기록 줄 (`Env::log_hex`). 시험판(`diag`)과 시험에서만 낸다 — 제품판 EFI 에 기록 글자가 남지 않게 (마스터님 2026-12-28).
/// 값은 늘 계산한다 (값을 읽는 일이 칩 동작의 일부일 수 있어 순서를 바꾸지 않는다)
macro_rules! lh {
    ($e:expr, $k:expr, $v:expr $(,)?) => {{
        let v = $v;
        if false {
            $e.log_hex($k, v);
        }
    }};
}

/// 이 드라이버가 맡는 USB 장치 ID (9.0.23 `nicdb.c` 의 `DRV_R8152` 줄 — Realtek RTL8152/8153 과 그 칩을 쓴 TP-Link·Lenovo·Samsung 어댑터)
pub fn is_r8152(vid: u16, pid: u16) -> bool {
    matches!(
        (vid, pid),
        (0x0BDA, 0x8050 | 0x8152 | 0x8153)
            | (0x2357, 0x0601 | 0x0602)
            | (0x17EF, 0x3069 | 0x3062 | 0x720C | 0x7205 | 0xA359 | 0xA387 | 0x304F)
            | (0x04E8, 0xA101)
    )
}

/// 드라이버가 바깥(전송·시간·기록)에 요구하는 것.
pub trait Env {
    /// 제조사 요청 0x05 제어 전송. `write` 면 `buf` 를 보내고(요청 형식 0x40), 아니면 `buf` 에 받는다(0xC0). 실패하면 `Err(상태 하위 16비트)`.
    fn ctl(&mut self, write: bool, value: u16, index: u16, buf: &mut [u8]) -> Result<(), u32>;
    /// CLEAR_FEATURE(ENDPOINT_HALT). 돌려주는 값 = 결과 코드 하위 16비트(0 = 성공).
    fn clear_halt(&mut self, ep: u8) -> u32;
    /// USB 포트 리셋. 지원하지 않으면 `None`, 하면 결과 코드.
    fn port_reset(&mut self) -> Option<u32>;
    fn bulk_out(&mut self, ep: u8, data: &[u8], timeout_ms: u32) -> Result<(), BulkErr>;
    /// `buf` 로 받는다. 시간 초과는 `Err(BulkErr::Timeout)`.
    fn bulk_in(&mut self, ep: u8, buf: &mut [u8], timeout_ms: u32) -> Result<usize, BulkErr>;
    /// 기다림(마이크로초)
    fn stall_us(&mut self, us: u32);
    /// 지금 시각(ms, 줄어들지 않는 32비트 — 넘침은 뺄셈으로 처리)
    fn now_ms(&mut self) -> u32;
    fn log(&mut self, s: &str);
    fn log_hex(&mut self, key: &str, v: u32);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulkErr {
    Timeout,
    /// (결과 코드 하위 16비트, 전송 상태)
    Other(u32, u32),
}

const MCU_PLA: u16 = 0x0100;
const MCU_USB: u16 = 0x0000;
const PLA_IDR: u16 = 0xc000;
const PLA_RCR: u16 = 0xc010;
const PLA_RMS: u16 = 0xc016;
const PLA_RXFIFO_CTRL0: u16 = 0xc0a0;
const PLA_RXFIFO_CTRL1: u16 = 0xc0a4;
const PLA_RXFIFO_CTRL2: u16 = 0xc0a8;
const PLA_DMY_REG0: u16 = 0xc0b0;
const PLA_FMC: u16 = 0xc0b4;
const PLA_MAR: u16 = 0xcd00;
const PLA_EFUSE_DATA: u16 = 0xdd00;
const PLA_EFUSE_CMD: u16 = 0xdd02;
const PLA_LED_FEATURE: u16 = 0xdd92;
const PLA_BOOT_CTRL: u16 = 0xe004;
const PLA_GPHY_INTR_IMR: u16 = 0xe022;
const PLA_EEEP_CR: u16 = 0xe080;
const PLA_MAC_PWR_CTRL: u16 = 0xe0c0;
const PLA_MAC_PWR_CTRL2: u16 = 0xe0ca;
const PLA_MAC_PWR_CTRL3: u16 = 0xe0cc;
const PLA_TCR0: u16 = 0xe610;
const PLA_TCR1: u16 = 0xe612;
const PLA_MTPS: u16 = 0xe615;
const PLA_TXFIFO_CTRL: u16 = 0xe618;
const PLA_RSTTALLY: u16 = 0xe800;
const BIST_CTRL: u16 = 0xe810;
const PLA_CR: u16 = 0xe813;
const PLA_CRWECR: u16 = 0xe81c;
const PLA_PHY_PWR: u16 = 0xe84c;
const PLA_OOB_CTRL: u16 = 0xe84f;
const PLA_CPCR: u16 = 0xe854;
const PLA_MISC_1: u16 = 0xe85a;
const PLA_OCP_GPHY_BASE: u16 = 0xe86c;
const PLA_SFF_STS_7: u16 = 0xe8de;
const PLA_PHYSTATUS: u16 = 0xe908;
const USB_USB2PHY: u16 = 0xb41e;
const USB_SSPHYLINK2: u16 = 0xb428;
const USB_U2P3_CTRL: u16 = 0xb460;
const USB_CSR_DUMMY1: u16 = 0xb464;
const USB_CSR_DUMMY2: u16 = 0xb466;
const USB_CONNECT_TIMER: u16 = 0xcbf8;
const USB_MSC_TIMER: u16 = 0xcbfc;
const USB_BURST_SIZE: u16 = 0xcfc0;
const USB_LPM_CONFIG: u16 = 0xcfd8;
const USB_USB_CTRL: u16 = 0xd406;
const USB_TX_AGG: u16 = 0xd40a;
const USB_RX_BUF_TH: u16 = 0xd40c;
const USB_USB_TIMER: u16 = 0xd428;
const USB_RX_EARLY_TIMEOUT: u16 = 0xd42c;
const USB_RX_EARLY_SIZE: u16 = 0xd42e;
const USB_PM_CTRL_STATUS: u16 = 0xd432;
const USB_RX_EXTRA_AGGR_TMR: u16 = 0xd432;
const USB_TX_DMA: u16 = 0xd434;
const USB_UPT_RXDMA_OWN: u16 = 0xd437;
const USB_TOLERANCE: u16 = 0xd490;
const USB_LPM_CTRL: u16 = 0xd41a;
const USB_BMU_RESET: u16 = 0xd4b0;
const USB_U1U2_TIMER: u16 = 0xd4da;
const USB_UPS_CTRL: u16 = 0xd800;
const USB_POWER_CUT: u16 = 0xd80a;
const USB_MISC_0: u16 = 0xd81a;
const USB_AFE_CTRL2: u16 = 0xd824;
const USB_UPS_CFG: u16 = 0xd842;
const USB_WDT11_CTRL: u16 = 0xe43c;
const OCP_ALDPS_CONFIG: u16 = 0x2010;
const OCP_BASE_MII: u16 = 0xa400;
const OCP_PHY_STATUS: u16 = 0xa420;
const OCP_NCTL_CFG: u16 = 0xa42c;
const OCP_POWER_CFG: u16 = 0xa430;
const OCP_SRAM_ADDR: u16 = 0xa436;
const OCP_SRAM_DATA: u16 = 0xa438;
const OCP_ADC_IOFFSET: u16 = 0xbcfc;
const SRAM_GREEN_CFG: u16 = 0x8011;
const RCR_APM: u32 = 0x2;
const RCR_AM: u32 = 0x4;
const RCR_AB: u32 = 0x8;
const RCR_ALL: u32 = 0xf;
const TCR0_TX_EMPTY: u32 = 0x0800;
const TCR0_AUTO_FIFO: u32 = 0x0080;
const VERSION_MASK: u16 = 0x7cf0;
const MTPS_JUMBO: u32 = 12 * 1024 / 64;
const PLA_CR_RE: u32 = 0x08;
const PLA_CR_TE: u32 = 0x04;
const BIST_SW_RESET: u32 = 0x10 << 24;
const CRWECR_NORMAL: u32 = 0x00;
const NOW_IS_OOB: u32 = 0x80;
const PHY_PWR_LLR: u32 = 0x02 << 24;
const PHY_PWR_TXEMP: u32 = 0x20 << 24;
const TEST_IO_OFF: u32 = 0x10;
const RXDY_GATED_EN: u32 = 0x0008;
const RE_INIT_LL: u32 = 0x8000;
const MCU_BORW_EN: u32 = 0x4000;
const CPCR_RX_VLAN: u32 = 0x0040;
const EFUSE_READ_CMD: u32 = 0x8000;
const EFUSE_DATA_BIT16: u32 = 0x80;
const LED_MODE_MASK: u32 = 0x0700;
const TX_10M_IDLE_EN: u32 = 0x0080;
const PFM_PWM_SWITCH: u32 = 0x0040;
const D3_CLK_GATED_EN: u32 = 0x0000_4000;
const MCU_CLK_RATIO: u32 = 0x0701_0f07;
const MCU_CLK_RATIO_MASK: u32 = 0x0f0f_0f0f;
const MAC_CLK_SPDWN_EN: u32 = 0x8000;
const PLA_MCU_SPDWN_EN: u32 = 0x4000;
const GPHY_INTR: u32 = 0x000f;
const AUTOLOAD_DONE: u32 = 0x0002;
const USB2PHY_SUSPEND: u32 = 1;
const USB2PHY_L1: u32 = 2;
const DYNAMIC_BURST: u8 = 1;
const EP4_FULL_FC: u32 = 1;
const LPM_U1U2_EN: u32 = 1;
const RXFIFO_THR1_NORMAL: u32 = 0x0008_0002;
const RXFIFO_THR2_NORMAL: u32 = 0x00a0;
const RXFIFO_THR2_HIGH: u32 = 0x38;
const RXFIFO_THR3_HIGH: u32 = 0x48;
const RXFIFO_THR3_NORMAL: u32 = 0x0110;
const TXFIFO_THR_NORMAL: u32 = 0x0040_0008;
const TXFIFO_THR_NORMAL2: u32 = 0x0100_0008;
const TX_AGG_MAX_THRESHOLD: u32 = 3;
const RX_THR_HIGH: u32 = 0x7a12_0180;
const TEST_MODE_DISABLE: u32 = 1;
const TX_SIZE_ADJUST1: u32 = 0x100;
const BMU_RESET_EP_IN: u32 = 1;
const BMU_RESET_EP_OUT: u32 = 2;
const OWN_UPDATE: u32 = 1;
const OWN_CLEAR: u32 = 2;
const POWER_CUT: u32 = 0x0100;
const RESUME_INDICATE: u32 = 1;
const RX_AGG_DISABLE: u32 = 0x10;
const RX_ZERO_EN: u32 = 0x80;
const U2P3_ENABLE: u32 = 1;
const PWR_EN: u32 = 1;
const PHASE2_EN: u32 = 8;
const PCUT_STATUS: u32 = 1;
const TIMER11_EN: u32 = 1;
const FIFO_EMPTY_1FB: u32 = 0x30;
const LPM_TIMER_500MS: u32 = 0x04;
const LPM_TIMER_500US: u32 = 0x0c;
const ROK_EXIT_LPM: u32 = 0x02;
const SEN_VAL_MASK: u32 = 0xf800;
const SEN_VAL_NORMAL: u32 = 0xa000;
const SEL_RXIDLE: u32 = 0x0100;
const SAW_CNT_1MS_MASK: u32 = 0x0fff;
const ENPWRSAVE: u32 = 0x8000;
const ENPDNPS: u32 = 0x0200;
const LINKENA: u32 = 0x0100;
const DIS_SDSAVE: u32 = 0x0010;
const PHY_STAT_MASK: u16 = 7;
const PHY_STAT_LAN_ON: u16 = 3;
const PHY_STAT_PWRDN: u16 = 5;
const PGA_RETURN_EN: u16 = 2;
const EN_ALDPS: u32 = 0x0004;
const R_TUNE_EN: u16 = 0x0800;
const TALLY_RESET: u32 = 1;
const LINK_STATUS: u32 = 0x02;
/// 1518 + 4
const RMS: u32 = 1522;
pub const RX_BUF: usize = 2048;
const TX_DESC: usize = 8;
const RX_DESC: usize = 24;
const MII_BMCR: u16 = 0;
const MII_ADVERTISE: u16 = 4;
const MII_CTRL1000: u16 = 9;
const BMCR_PDOWN: u16 = 0x0800;
const BMCR_ANENABLE: u16 = 0x1000;
const BMCR_ANRESTART: u16 = 0x0200;
const BMCR_RESET: u16 = 0x8000;
const ADV_ALL10_100: u16 = 0x01e0;
const ADV_PAUSE: u32 = 0x0c00;
const ADV_1000: u16 = 0x0300;

const V1: u8 = 1;
const V2: u8 = 2;
const V3: u8 = 3;
const V4: u8 = 4;
const V5: u8 = 5;
const V6: u8 = 6;
const V7: u8 = 7;
const V8: u8 = 8;
const V9: u8 = 9;
/// (TCR 판 값, 판 번호, 기가비트 여부)
const VT: [(u16, u8, bool); 9] = [(0x4c00, V1, false), (0x4c10, V2, false), (0x5c00, V3, true), (0x5c10, V4, true), (0x5c20, V5, true), (0x5c30, V6, true), (0x4800, V7, false), (0x6000, V8, true), (0x6010, V9, true)];

#[derive(Clone, Copy, PartialEq, Eq)]
enum K {
    Set,
    Clr,
    Mod,
    Wr,
    Pulse,
    Wait1,
    Wait0,
    Dly,
    OcpW,
    OcpS,
    OcpC,
    Fill8,
    Run,
    Fn,
}

const ANY: u8 = 0;
const HI: u8 = 1;
const SS: u8 = 2;

#[derive(Clone, Copy)]
struct Op {
    vm: u16,
    sp: u8,
    k: K,
    w: u8,
    m: u16,
    reg: u16,
    a: u32,
    b: u32,
}

const fn bit(v: u8) -> u16 {
    1 << v
}
const M8152: u16 = bit(V1) | bit(V2) | bit(V7);
const M8153: u16 = bit(V3) | bit(V4) | bit(V5) | bit(V6);
const M8153B: u16 = bit(V8) | bit(V9);
const ALLV: u16 = M8152 | M8153 | M8153B;
const PLA: u16 = MCU_PLA;
const USB: u16 = MCU_USB;

#[allow(clippy::too_many_arguments)]
const fn op(vm: u16, sp: u8, k: K, w: u8, m: u16, reg: u16, a: u32, b: u32) -> Op {
    Op { vm, sp, k, w, m, reg, a, b }
}
const fn set(vm: u16, w: u8, m: u16, reg: u16, bits: u32) -> Op {
    op(vm, ANY, K::Set, w, m, reg, bits, 0)
}
const fn clr(vm: u16, w: u8, m: u16, reg: u16, bits: u32) -> Op {
    op(vm, ANY, K::Clr, w, m, reg, bits, 0)
}
const fn mdf(vm: u16, w: u8, m: u16, reg: u16, c: u32, s: u32) -> Op {
    op(vm, ANY, K::Mod, w, m, reg, c, s)
}
const fn wr(vm: u16, w: u8, m: u16, reg: u16, val: u32) -> Op {
    op(vm, ANY, K::Wr, w, m, reg, val, 0)
}
const fn wrsp(vm: u16, sp: u8, w: u8, m: u16, reg: u16, val: u32) -> Op {
    op(vm, sp, K::Wr, w, m, reg, val, 0)
}
const fn pulse(vm: u16, w: u8, m: u16, reg: u16, bits: u32) -> Op {
    op(vm, ANY, K::Pulse, w, m, reg, bits, 0)
}
const fn wait1(vm: u16, m: u16, reg: u16, mask: u32) -> Op {
    op(vm, ANY, K::Wait1, 4, m, reg, mask, 0)
}
const fn wait0(vm: u16, m: u16, reg: u16, mask: u32) -> Op {
    op(vm, ANY, K::Wait0, 4, m, reg, mask, 0)
}
const fn dly(vm: u16, ms: u32) -> Op {
    op(vm, ANY, K::Dly, 0, 0, 0, ms, 0)
}
const fn ocpw(vm: u16, reg: u16, val: u32) -> Op {
    op(vm, ANY, K::OcpW, 2, 0, reg, val, 0)
}
const fn ocps(vm: u16, reg: u16, bits: u32) -> Op {
    op(vm, ANY, K::OcpS, 2, 0, reg, bits, 0)
}
const fn ocpc(vm: u16, reg: u16, bits: u32) -> Op {
    op(vm, ANY, K::OcpC, 2, 0, reg, bits, 0)
}
const fn fill8(vm: u16, m: u16, reg: u16, fill: u32, en: u32) -> Op {
    op(vm, ANY, K::Fill8, 0, m, reg, fill, en)
}
const fn run_frag(vm: u16, frag: u32) -> Op {
    op(vm, ANY, K::Run, 0, 0, 0, frag, 0)
}
const fn func(vm: u16, f: u32) -> Op {
    op(vm, ANY, K::Fn, 0, 0, 0, f, 0)
}

const F_NICRESET: u32 = 0;
const F_REINIT: u32 = 1;
const F_FIFOEMPTY: u32 = 2;
const F_DISABLE: u32 = 3;
const FN_UNPDOWN: u32 = 0;
const FN_PHYWAIT: u32 = 1;
const FN_BURST: u32 = 2;
const FN_USBTIMER8152: u32 = 3;
const FN_TESTIO: u32 = 4;
const FN_RXEARLY: u32 = 5;
const FN_PHYCFG8153B: u32 = 6;

static FRAG_NICRESET: [Op; 2] = [set(ALLV, 4, PLA, BIST_CTRL, BIST_SW_RESET), wait0(ALLV, PLA, BIST_CTRL, BIST_SW_RESET)];
static FRAG_REINIT: [Op; 3] = [wait1(ALLV, PLA, PLA_PHY_PWR, PHY_PWR_LLR), set(ALLV, 2, PLA, PLA_SFF_STS_7, RE_INIT_LL), wait1(ALLV, PLA, PLA_PHY_PWR, PHY_PWR_LLR)];
static FRAG_FIFOEMPTY: [Op; 2] = [wait1(ALLV, PLA, PLA_PHY_PWR, PHY_PWR_TXEMP), wait1(ALLV, PLA, PLA_TCR0, TCR0_TX_EMPTY)];
static FRAG_DISABLE: [Op; 4] = [clr(ALLV, 4, PLA, PLA_RCR, RCR_ALL), set(ALLV, 2, PLA, PLA_MISC_1, RXDY_GATED_EN), run_frag(ALLV, F_FIFOEMPTY), run_frag(ALLV, F_NICRESET)];
static FRAGS: [&[Op]; 4] = [&FRAG_NICRESET, &FRAG_REINIT, &FRAG_FIFOEMPTY, &FRAG_DISABLE];

/// 1단계: 전원·클럭·링크 보조 설정 (판 계열마다 다름)
static SEQ_INIT: &[Op] = &[
    // RTL8152 계열 (V1, V2, V7)
    ocpw(M8152, OCP_ALDPS_CONFIG, ENPDNPS | LINKENA | DIS_SDSAVE),
    dly(M8152, 20),
    clr(bit(V1), 2, PLA, PLA_LED_FEATURE, LED_MODE_MASK),
    clr(M8152, 2, USB, USB_UPS_CTRL, POWER_CUT),
    clr(M8152, 2, USB, USB_PM_CTRL_STATUS, RESUME_INDICATE),
    set(M8152, 2, PLA, PLA_PHY_PWR, TX_10M_IDLE_EN | PFM_PWM_SWITCH),
    mdf(M8152, 4, PLA, PLA_MAC_PWR_CTRL, MCU_CLK_RATIO_MASK, MCU_CLK_RATIO | D3_CLK_GATED_EN),
    wr(M8152, 2, PLA, PLA_GPHY_INTR_IMR, GPHY_INTR),
    func(M8152, FN_USBTIMER8152),
    ocps(M8152, OCP_BASE_MII + MII_ADVERTISE * 2, ADV_PAUSE),
    set(M8152, 2, PLA, PLA_RSTTALLY, TALLY_RESET),
    clr(M8152, 2, USB, USB_USB_CTRL, RX_AGG_DISABLE | RX_ZERO_EN),
    // RTL8153 계열 (V3~V6)
    ocpc(M8153, OCP_POWER_CFG, EN_ALDPS),
    dly(M8153, 20),
    fill8(M8153, USB, USB_TOLERANCE, 0x00, 0x3f),
    wait1(M8153, PLA, PLA_BOOT_CTRL, AUTOLOAD_DONE),
    func(M8153, FN_PHYWAIT),
    clr(M8153, 2, USB, USB_U2P3_CTRL, U2P3_ENABLE),
    mdf(bit(V4), 2, USB, USB_SSPHYLINK2, 0x3ffe, 96 << 1),
    set(bit(V4), 1, USB, USB_USB2PHY, USB2PHY_L1 | USB2PHY_SUSPEND),
    clr(bit(V5), 1, PLA, PLA_DMY_REG0, 2),
    func(bit(V5) | bit(V6), FN_BURST),
    set(M8153, 1, USB, USB_CSR_DUMMY2, EP4_FULL_FC),
    clr(M8153, 2, USB, USB_WDT11_CTRL, TIMER11_EN),
    clr(M8153, 2, PLA, PLA_LED_FEATURE, LED_MODE_MASK),
    wrsp(bit(V4), HI, 1, USB, USB_LPM_CTRL, FIFO_EMPTY_1FB | ROK_EXIT_LPM | LPM_TIMER_500MS),
    wrsp(bit(V4), SS, 1, USB, USB_LPM_CTRL, FIFO_EMPTY_1FB | ROK_EXIT_LPM | LPM_TIMER_500US),
    wr(bit(V3) | bit(V5) | bit(V6), 1, USB, USB_LPM_CTRL, FIFO_EMPTY_1FB | ROK_EXIT_LPM | LPM_TIMER_500US),
    mdf(M8153, 2, USB, USB_AFE_CTRL2, SEN_VAL_MASK, SEN_VAL_NORMAL | SEL_RXIDLE),
    wr(M8153, 2, USB, USB_CONNECT_TIMER, 1),
    clr(M8153, 2, USB, USB_POWER_CUT, PWR_EN | PHASE2_EN),
    clr(M8153, 2, USB, USB_MISC_0, PCUT_STATUS),
    ocps(M8153, OCP_BASE_MII + MII_ADVERTISE * 2, ADV_PAUSE),
    set(M8153, 2, PLA, PLA_RSTTALLY, TALLY_RESET),
    // RTL8153B 계열 (V8, V9)
    ocpc(M8153B, OCP_POWER_CFG, EN_ALDPS),
    dly(M8153B, 20),
    clr(M8153B, 2, USB, USB_LPM_CONFIG, LPM_U1U2_EN),
    wait1(M8153B, PLA, PLA_BOOT_CTRL, AUTOLOAD_DONE),
    func(M8153B, FN_PHYWAIT),
    clr(M8153B, 2, USB, USB_U2P3_CTRL, U2P3_ENABLE),
    wr(M8153B, 2, USB, USB_MSC_TIMER, 0x0fff),
    clr(M8153B, 2, USB, USB_POWER_CUT, PWR_EN | PHASE2_EN),
    clr(M8153B, 2, USB, USB_MISC_0, PCUT_STATUS),
    set(M8153B, 2, PLA, PLA_MAC_PWR_CTRL2, MAC_CLK_SPDWN_EN),
    clr(M8153B, 2, PLA, PLA_MAC_PWR_CTRL3, PLA_MCU_SPDWN_EN),
    func(bit(V9), FN_TESTIO),
    clr(M8153B, 2, USB, USB_USB_CTRL, RX_AGG_DISABLE | RX_ZERO_EN),
    set(M8153B, 2, PLA, PLA_RSTTALLY, TALLY_RESET),
    func(M8153B, FN_PHYCFG8153B),
    set(M8153B, 2, PLA, PLA_PHY_PWR, PFM_PWM_SWITCH),
    ocps(M8153B, OCP_BASE_MII + MII_ADVERTISE * 2, ADV_PAUSE),
];

const M53: u16 = M8153 | M8153B;

/// 2단계: OOB(관리 모드)에서 나와 일반 동작으로
static SEQ_UP: &[Op] = &[
    ocpw(M8152, OCP_ALDPS_CONFIG, ENPDNPS | LINKENA | DIS_SDSAVE),
    dly(M8152, 20),
    clr(M8152, 4, PLA, PLA_RCR, RCR_ALL),
    set(M8152, 2, PLA, PLA_MISC_1, RXDY_GATED_EN),
    func(M8152, FN_UNPDOWN),
    wr(M8152, 1, PLA, PLA_CRWECR, CRWECR_NORMAL),
    wr(M8152, 1, PLA, PLA_CR, 0),
    clr(M8152, 1, PLA, PLA_OOB_CTRL, NOW_IS_OOB),
    clr(M8152, 2, PLA, PLA_SFF_STS_7, MCU_BORW_EN),
    run_frag(M8152, F_REINIT),
    run_frag(M8152, F_NICRESET),
    wr(M8152, 4, PLA, PLA_RXFIFO_CTRL0, RXFIFO_THR1_NORMAL),
    wr(M8152, 4, PLA, PLA_RXFIFO_CTRL1, RXFIFO_THR2_HIGH),
    wr(M8152, 4, PLA, PLA_RXFIFO_CTRL2, RXFIFO_THR3_HIGH),
    wr(M8152, 4, PLA, PLA_TXFIFO_CTRL, TXFIFO_THR_NORMAL),
    wr(M8152, 1, USB, USB_TX_AGG, TX_AGG_MAX_THRESHOLD),
    wr(M8152, 4, USB, USB_RX_BUF_TH, RX_THR_HIGH),
    wr(M8152, 4, USB, USB_TX_DMA, TEST_MODE_DISABLE | TX_SIZE_ADJUST1),
    wr(M8152, 2, PLA, PLA_RMS, RMS),
    set(M8152, 2, PLA, PLA_TCR0, TCR0_AUTO_FIFO),
    ocpw(M8152, OCP_ALDPS_CONFIG, ENPWRSAVE | ENPDNPS | LINKENA | DIS_SDSAVE),
    // RTL8153 계열: 먼저 USB 저전력 허용 한계를 끄고 ALDPS 를 끈다
    fill8(M8153, USB, USB_TOLERANCE, 0x00, 0x3f),
    ocpc(M8153, OCP_POWER_CFG, EN_ALDPS),
    dly(M8153, 20),
    // 8153·8153B 공통
    set(M53, 2, PLA, PLA_MISC_1, RXDY_GATED_EN),
    clr(M53, 4, PLA, PLA_RCR, RCR_ALL),
    func(M53 & !M8153B, FN_UNPDOWN),
    run_frag(M53, F_NICRESET),
    pulse(M53, 1, USB, USB_BMU_RESET, BMU_RESET_EP_IN | BMU_RESET_EP_OUT),
    clr(M53, 1, PLA, PLA_OOB_CTRL, NOW_IS_OOB),
    clr(M53, 2, PLA, PLA_SFF_STS_7, MCU_BORW_EN),
    run_frag(M53, F_REINIT),
    clr(M53, 2, PLA, PLA_CPCR, CPCR_RX_VLAN),
    wr(M53, 2, PLA, PLA_RMS, RMS),
    wr(M53, 1, PLA, PLA_MTPS, MTPS_JUMBO),
    set(M53, 2, PLA, PLA_TCR0, TCR0_AUTO_FIFO),
    run_frag(M53, F_NICRESET),
    wr(M53, 4, PLA, PLA_RXFIFO_CTRL0, RXFIFO_THR1_NORMAL),
    wr(M53, 2, PLA, PLA_RXFIFO_CTRL1, RXFIFO_THR2_NORMAL),
    wr(M53, 2, PLA, PLA_RXFIFO_CTRL2, RXFIFO_THR3_NORMAL),
    wr(M53, 4, PLA, PLA_TXFIFO_CTRL, TXFIFO_THR_NORMAL2),
    clr(M53, 2, USB, USB_USB_CTRL, RX_AGG_DISABLE | RX_ZERO_EN),
    clr(M8153, 2, USB, USB_U2P3_CTRL, U2P3_ENABLE),
];

/// 3단계: 받기·보내기 켜기
static SEQ_ENABLE: &[Op] = &[
    clr(ALLV, 2, PLA, PLA_EEEP_CR, 2),
    func(M53, FN_RXEARLY),
    pulse(ALLV, 2, PLA, PLA_FMC, 1),
    set(ALLV, 1, PLA, PLA_CR, PLA_CR_RE | PLA_CR_TE),
    wr(M8153B, 1, USB, USB_UPT_RXDMA_OWN, OWN_UPDATE | OWN_CLEAR),
    clr(ALLV, 2, PLA, PLA_MISC_1, RXDY_GATED_EN),
    fill8(ALLV, PLA, PLA_MAR, 0xff, 0xff),
    set(ALLV, 4, PLA, PLA_RCR, RCR_APM | RCR_AM | RCR_AB),
];

/// 끄기. (판 7 은 옛 코드에서 이 자리만 8153 쪽 길로 갔다 — 칩에 가는 순서를 바꾸지 않으려 그대로 둔다)
const STOP8153: u16 = M8153 | bit(V7);
const STOP8152: u16 = bit(V1) | bit(V2);
static SEQ_STOP: &[Op] = &[
    ocpc(STOP8153, OCP_POWER_CFG, EN_ALDPS),
    dly(STOP8153, 20),
    ocpw(STOP8152, OCP_ALDPS_CONFIG, ENPDNPS | LINKENA | DIS_SDSAVE),
    dly(STOP8152, 20),
    run_frag(ALLV, F_DISABLE),
    pulse(STOP8153, 1, USB, USB_BMU_RESET, BMU_RESET_EP_IN | BMU_RESET_EP_OUT),
    ocpw(STOP8152, OCP_ALDPS_CONFIG, ENPWRSAVE | ENPDNPS | LINKENA | DIS_SDSAVE),
];

/// 찾은 장치의 정보(서술자에서 부르는 쪽이 채움).
#[derive(Debug, Clone, Copy)]
pub struct Attach {
    pub vid: u16,
    pub pid: u16,
    pub bcd_usb: u16,
    pub ep_in: u8,
    pub ep_out: u8,
    /// 벌크 OUT 끝점의 최대 패킷 크기(0 이면 512)
    pub mps_out: u16,
}

/// 드라이버 상태.
pub struct R8152 {
    ep_in: u8,
    ep_out: u8,
    mps_out: u16,
    ver: u8,
    gmii: bool,
    super_speed: bool,
    phase: u8,
    nerr: u32,
    /// `stop` 중 (실패가 이어지면 끄기 순서를 그만둠)
    stopping: bool,
    link_up: bool,
    tx_n: u32,
    tx_bad: u32,
    rx_n: u32,
    rx_bad: u32,
    ocp_base: u16,
    macaddr: [u8; 6],
    link_next: u32,
    txb: [u8; 2048],
    rxb: [u8; RX_BUF],
    rx_len: usize,
    rx_pos: usize,
    force_next: u32,
    link_since: u32,
    was_started: bool,
    active: bool,
}

impl Default for R8152 {
    fn default() -> Self {
        Self::new()
    }
}

impl R8152 {
    pub const fn new() -> Self {
        Self {
            ep_in: 0,
            ep_out: 0,
            mps_out: 512,
            ver: 0,
            gmii: false,
            super_speed: false,
            phase: 0,
            nerr: 0,
            stopping: false,
            link_up: false,
            tx_n: 0,
            tx_bad: 0,
            rx_n: 0,
            rx_bad: 0,
            ocp_base: 0xFFFF,
            macaddr: [0; 6],
            link_next: 0,
            txb: [0; 2048],
            rxb: [0; RX_BUF],
            rx_len: 0,
            rx_pos: 0,
            force_next: 0,
            link_since: 0,
            was_started: false,
            active: false,
        }
    }

    pub fn mac(&self) -> [u8; 6] {
        self.macaddr
    }

    /// 칩 판 번호(1~9, 모르면 0)
    pub fn version(&self) -> u8 {
        self.ver
    }

    // ---- 칩 레지스터 접근 (제조사 제어 전송 0x05: wValue = 칩 안 주소, wIndex = 공간(PLA/USB) | 바이트 허용 비트) ----
    fn creg(&mut self, env: &mut dyn Env, wr: bool, value: u16, index: u16, buf: &mut [u8]) -> bool {
        match env.ctl(wr, value, index, buf) {
            Ok(()) => true,
            Err(s) => {
                if self.nerr < 6 {
                    lh!(env, "NET.usb ctl_err idx", u32::from(index));
                    lh!(env, "NET.usb ctl_err val", u32::from(value));
                    lh!(env, "NET.usb ctl_err st", s & 0xFFFF);
                }
                self.nerr += 1;
                false
            }
        }
    }

    /// `size` 바이트를 읽는다(한 번에 64바이트까지).
    fn hread_block(&mut self, env: &mut dyn Env, addr: u16, out: &mut [u8], space: u16) -> bool {
        let size = out.len();
        let mut at = 0usize;
        while at < size {
            let n = (size - at).min(64);
            let mut c = [0u8; 64];
            if !self.creg(env, false, addr.wrapping_add(at as u16), space, &mut c[..n]) {
                return false;
            }
            out[at..at + n].copy_from_slice(&c[..n]);
            at += n;
        }
        true
    }

    /// 4바이트 한 덩이 쓰기: `en` = 그 덩이에서 쓸 바이트(비트 0~3). 칩은 wIndex 아래 바이트에 같은 4비트를 두 번 요구한다.
    fn hput4(&mut self, env: &mut dyn Env, addr: u16, d4: [u8; 4], space: u16, en: u32) {
        let mut c = d4;
        let e = (en & 15) as u16;
        self.creg(env, true, addr, space | e | (e << 4), &mut c);
    }

    /// 폭 `w`(1/2/4)바이트 레지스터 읽기: 4바이트 정렬 덩이 하나를 읽고 필요한 바이트를 고른다.
    fn hrd(&mut self, env: &mut dyn Env, space: u16, reg: u16, w: u8) -> u32 {
        let mut b = [0u8; 4];
        self.hread_block(env, reg & !3, &mut b, space);
        let mut dw = u32::from_le_bytes(b);
        if w == 4 {
            return dw;
        }
        let sh = u32::from(reg & if w == 2 { 2 } else { 3 }) * 8;
        dw >>= sh;
        if w == 2 { dw & 0xffff } else { dw & 0xff }
    }

    fn hwr(&mut self, env: &mut dyn Env, space: u16, reg: u16, w: u8, v: u32) {
        let lane = if w == 4 { 0 } else { u32::from(reg & if w == 2 { 2 } else { 3 }) };
        let en = (if w == 4 { 15u32 } else if w == 2 { 3 } else { 1 }) << lane;
        let v = if w == 2 { v & 0xffff } else if w == 1 { v & 0xff } else { v };
        let v = v << (lane * 8);
        self.hput4(env, reg & !3, v.to_le_bytes(), space, en);
    }

    /// 8바이트 채우기(MAR, 저전력 허용 한계): 앞 4바이트·뒤 4바이트를 각각 허용 비트 `en` 의 아래·위 절반으로.
    fn hfill8(&mut self, env: &mut dyn Env, space: u16, reg: u16, fill: u8, en: u32) {
        let b = [fill; 4];
        self.hput4(env, reg, b, space, en & 15);
        self.hput4(env, reg.wrapping_add(4), b, space, (en >> 4) & 15);
    }

    // ---- PHY 쪽(OCP) 레지스터: 0x?000 단위로 창을 옮겨 0xb000 대에서 읽고 쓴다 ----
    fn ocp_r(&mut self, env: &mut dyn Env, a: u16) -> u16 {
        let win = a & 0xf000;
        if win != self.ocp_base {
            self.hwr(env, MCU_PLA, PLA_OCP_GPHY_BASE, 2, u32::from(win));
            self.ocp_base = win;
        }
        self.hrd(env, MCU_PLA, (a & 0x0fff) | 0xb000, 2) as u16
    }

    fn ocp_w(&mut self, env: &mut dyn Env, a: u16, d: u16) {
        let win = a & 0xf000;
        if win != self.ocp_base {
            self.hwr(env, MCU_PLA, PLA_OCP_GPHY_BASE, 2, u32::from(win));
            self.ocp_base = win;
        }
        self.hwr(env, MCU_PLA, (a & 0x0fff) | 0xb000, 2, u32::from(d));
    }

    fn mdio_r(&mut self, env: &mut dyn Env, r: u16) -> u16 {
        self.ocp_r(env, OCP_BASE_MII + r * 2)
    }

    fn mdio_w(&mut self, env: &mut dyn Env, r: u16, v: u16) {
        self.ocp_w(env, OCP_BASE_MII + r * 2, v);
    }

    /// 정해진 횟수(2000 × 1ms)까지 기다림: `set` 이면 mask 가 모두 켜질 때까지, 아니면 모두 꺼질 때까지.
    /// 비트가 바라는 값이 될 때까지 1 ms 씩 (2 초까지) 기다린다. 읽기가 실패하면(빠진 랜 등) 더 기다리지 않는다 —
    /// 실패한 읽기는 한 번에 수십 ms 가 걸려 2,000 번이면 끝내기가 수십 초 멈췄다 (2026-12-12)
    fn wait_bits(&mut self, env: &mut dyn Env, space: u16, reg: u16, mask: u32, set: bool) {
        for _ in 0..2000 {
            let mut b = [0u8; 4];
            if !self.hread_block(env, reg & !3, &mut b, space) {
                return;
            }
            let mut v = u32::from_le_bytes(b);
            if !set {
                v = !v;
            }
            if v & mask == mask {
                return;
            }
            env.stall_us(1000);
        }
    }

    fn run(&mut self, env: &mut dyn Env, t: &[Op]) {
        let e0 = self.nerr;
        for o in t {
            // 끄는 중에 제어 전송이 셋 넘게 실패하면 장치가 없다고 보고 그만둔다 (빠진 랜에 끝까지 보내면 끝내기가 멈춤).
            // 켜는 순서는 예전처럼 끝까지 (판마다 몇 개 실패해도 되는 칩이 있음)
            if self.stopping && self.nerr.wrapping_sub(e0) > 3 {
                return;
            }
            if o.vm & bit(self.ver) == 0 {
                continue;
            }
            if o.sp == HI && self.super_speed {
                continue;
            }
            if o.sp == SS && !self.super_speed {
                continue;
            }
            match o.k {
                K::Set => {
                    let v = self.hrd(env, o.m, o.reg, o.w);
                    self.hwr(env, o.m, o.reg, o.w, v | o.a);
                }
                K::Clr => {
                    let v = self.hrd(env, o.m, o.reg, o.w);
                    self.hwr(env, o.m, o.reg, o.w, v & !o.a);
                }
                K::Mod => {
                    let v = self.hrd(env, o.m, o.reg, o.w);
                    self.hwr(env, o.m, o.reg, o.w, (v & !o.a) | o.b);
                }
                K::Wr => self.hwr(env, o.m, o.reg, o.w, o.a),
                K::Pulse => {
                    let v = self.hrd(env, o.m, o.reg, o.w) & !o.a;
                    self.hwr(env, o.m, o.reg, o.w, v);
                    self.hwr(env, o.m, o.reg, o.w, v | o.a);
                }
                K::Wait1 => self.wait_bits(env, o.m, o.reg, o.a, true),
                K::Wait0 => self.wait_bits(env, o.m, o.reg, o.a, false),
                K::Dly => env.stall_us(o.a * 1000),
                K::OcpW => self.ocp_w(env, o.reg, o.a as u16),
                K::OcpS => {
                    let v = self.ocp_r(env, o.reg) | o.a as u16;
                    self.ocp_w(env, o.reg, v);
                }
                K::OcpC => {
                    let v = self.ocp_r(env, o.reg) & !(o.a as u16);
                    self.ocp_w(env, o.reg, v);
                }
                K::Fill8 => self.hfill8(env, o.m, o.reg, o.a as u8, if o.b != 0 { o.b } else { 0xff }),
                K::Run => self.run(env, FRAGS[o.a as usize]),
                K::Fn => self.fn_run(env, o.a),
            }
        }
    }

    // ---- 표로 쓰기 어려운 몇 가지(값을 계산하거나 읽은 결과로 갈리는 것) ----
    fn phy_unpdown(&mut self, env: &mut dyn Env) {
        let d = self.mdio_r(env, MII_BMCR);
        if d & BMCR_PDOWN != 0 {
            self.mdio_w(env, MII_BMCR, d & !BMCR_PDOWN);
        }
    }

    fn efuse_read(&mut self, env: &mut dyn Env, a: u8) -> u32 {
        self.hwr(env, MCU_PLA, PLA_EFUSE_CMD, 2, EFUSE_READ_CMD | u32::from(a));
        let d = self.hrd(env, MCU_PLA, PLA_EFUSE_CMD, 2);
        let d = (d & EFUSE_DATA_BIT16) << 9;
        d | self.hrd(env, MCU_PLA, PLA_EFUSE_DATA, 2)
    }

    fn fn_run(&mut self, env: &mut dyn Env, f: u32) {
        match f {
            FN_UNPDOWN => self.phy_unpdown(env),
            FN_PHYWAIT => {
                // PHY 상태가 안정(LAN_ON 또는 PWRDN)될 때까지
                for _ in 0..2000 {
                    let s = self.ocp_r(env, OCP_PHY_STATUS) & PHY_STAT_MASK;
                    if s == PHY_STAT_LAN_ON || s == PHY_STAT_PWRDN {
                        break;
                    }
                    env.stall_us(1000);
                }
            }
            FN_BURST => {
                // 버스트 크기가 0 이면 동적 버스트 끔
                let mut d = self.hrd(env, MCU_USB, USB_CSR_DUMMY1, 1) as u8;
                if self.hrd(env, MCU_USB, USB_BURST_SIZE, 2) == 0 {
                    d &= !DYNAMIC_BURST;
                } else {
                    d |= DYNAMIC_BURST;
                }
                self.hwr(env, MCU_USB, USB_CSR_DUMMY1, 1, u32::from(d));
            }
            FN_USBTIMER8152 => {
                // USB 타이머를 잠깐 켜고 MSC 타이머를 쓴 뒤 끔
                let mut d = self.hrd(env, MCU_USB, USB_USB_TIMER, 2);
                d |= 0x8000;
                self.hwr(env, MCU_USB, USB_USB_TIMER, 2, d);
                self.hwr(env, MCU_USB, USB_MSC_TIMER, 2, 0x03e8);
                d &= !0x8000u32;
                self.hwr(env, MCU_USB, USB_USB_TIMER, 2, d);
            }
            FN_TESTIO => {
                // V9: 0xdc00 비트 5 가 켜져 있으면 TEST_IO_OFF
                if self.hrd(env, MCU_PLA, 0xdc00, 1) & 0x20 != 0 {
                    let v = self.hrd(env, MCU_PLA, PLA_PHY_PWR, 2) | TEST_IO_OFF;
                    self.hwr(env, MCU_PLA, PLA_PHY_PWR, 2, v);
                }
            }
            FN_RXEARLY => {
                // 받기 일찍 넘김 시간·크기(속도·판에 따라 값이 다름)
                let coal = (if self.super_speed { 85000u32 } else { 250000 }) / 8;
                let sz = (RX_BUF as u32) - RMS - (RX_DESC as u32);
                if (V3..=V6).contains(&self.ver) {
                    self.hwr(env, MCU_USB, USB_RX_EARLY_TIMEOUT, 2, coal);
                    self.hwr(env, MCU_USB, USB_RX_EARLY_SIZE, 2, sz / 4);
                } else if self.ver == V8 || self.ver == V9 {
                    self.hwr(env, MCU_USB, USB_RX_EARLY_TIMEOUT, 2, 1264 / 8);
                    self.hwr(env, MCU_USB, USB_RX_EXTRA_AGGR_TMR, 2, coal);
                    self.hwr(env, MCU_USB, USB_RX_EARLY_SIZE, 2, sz / 8);
                }
            }
            FN_PHYCFG8153B => {
                // 8153B PHY 보정(펌웨어 패치 제외)
                self.phy_unpdown(env);
                self.hwr(env, MCU_USB, USB_U1U2_TIMER, 2, 500);
                self.ocp_w(env, OCP_SRAM_ADDR, SRAM_GREEN_CFG);
                let d = self.ocp_r(env, OCP_SRAM_DATA);
                self.ocp_w(env, OCP_SRAM_ADDR, SRAM_GREEN_CFG);
                self.ocp_w(env, OCP_SRAM_DATA, d | R_TUNE_EN);
                let v = self.ocp_r(env, OCP_NCTL_CFG) | PGA_RETURN_EN;
                self.ocp_w(env, OCP_NCTL_CFG, v);
                let e = self.efuse_read(env, 0x7d);
                let e = ((e & 0x1fff0) >> 1) | (e & 0x7);
                if e != 0xffff {
                    self.ocp_w(env, OCP_ADC_IOFFSET, e as u16);
                }
                let c = u32::from(self.ocp_r(env, 0xc426)) & 0x3fff;
                if let Some(q) = 16_000_000u32.checked_div(c) {
                    let sw = q & SAW_CNT_1MS_MASK;
                    let d = self.hrd(env, MCU_USB, USB_UPS_CFG, 2);
                    let d = (d & !SAW_CNT_1MS_MASK) | sw;
                    self.hwr(env, MCU_USB, USB_UPS_CFG, 2, d);
                }
            }
            _ => {}
        }
    }

    fn set_speed_auto(&mut self, env: &mut dyn Env) {
        let mut anar = self.mdio_r(env, MII_ADVERTISE);
        anar |= ADV_ALL10_100;
        if self.gmii {
            let v = self.mdio_r(env, MII_CTRL1000) | ADV_1000;
            self.mdio_w(env, MII_CTRL1000, v);
        }
        self.mdio_w(env, MII_ADVERTISE, anar);
        self.mdio_w(env, MII_BMCR, BMCR_ANENABLE | BMCR_ANRESTART | BMCR_RESET);
    }

    fn do_clear_halt(&mut self, env: &mut dyn Env, ep: u8) {
        let r = env.clear_halt(ep);
        lh!(env, "NET.usb r8152 clear_halt ep", u32::from(ep));
        lh!(env, "NET.usb r8152 clear_halt res", r);
    }

    /// 장치를 찾았다고 알리고(벌크 끝점 번호는 부르는 쪽이 서술자에서 찾아 넘긴다) 시작 준비를 한다. 성공하면 `true` — 이어서 [`R8152::step`] 을 0 이 아닐 때까지 부른다.
    /// `mps_out` 은 벌크 OUT 끝점의 최대 패킷 크기(0 이면 512).
    pub fn probe(&mut self, env: &mut dyn Env, a: Attach) -> bool {
        let Attach { vid, pid, bcd_usb, ep_in, ep_out, mps_out } = a;
        lh!(env, "NET.usb r8152 vid", u32::from(vid));
        lh!(env, "NET.usb r8152 pid", u32::from(pid));
        lh!(env, "NET.usb r8152 ep_in", u32::from(ep_in));
        lh!(env, "NET.usb r8152 ep_out", u32::from(ep_out));
        lh!(env, "NET.usb r8152 bcdUSB", u32::from(bcd_usb));
        if ep_in == 0 || ep_out == 0 {
            ll!(env, "NET.usb r8152 skip why=no_bulk_endpoints");
            ll!(env, "NET.usb r8152 res=none");
            return false;
        }
        self.ep_in = ep_in;
        self.ep_out = ep_out;
        self.mps_out = if mps_out != 0 { mps_out } else { 512 };
        self.super_speed = bcd_usb >= 0x0300;
        self.active = true;
        self.phase = 0;
        self.nerr = 0;
        self.ocp_base = 0xFFFF;
        self.link_up = false;
        self.link_next = 0;
        self.rx_len = 0;
        self.rx_pos = 0;
        self.tx_n = 0;
        self.tx_bad = 0;
        self.rx_n = 0;
        self.rx_bad = 0;
        if self.was_started
            && let Some(r) = env.port_reset()
        {
            // 두 번째 시작부터는 USB 포트를 통째로 초기화(껐다 켜면 칩이 이전 상태로 남아 송신 bulk 가 시간 초과)
            lh!(env, "NET.usb r8152 port_reset res", r);
            env.stall_us(300_000);
        }
        self.was_started = true;
        self.do_clear_halt(env, self.ep_in);
        self.do_clear_halt(env, self.ep_out);
        ll!(env, "NET.usb r8152 res=found");
        true
    }

    /// 초기화를 나눠 한다. 0 = 아직(다시 부름), 1 = 끝, -1 = 실패.
    pub fn step(&mut self, env: &mut dyn Env) -> i32 {
        match self.phase {
            0 => {
                let tcr = (self.hrd(env, MCU_PLA, PLA_TCR1, 2) as u16) & VERSION_MASK;
                self.ver = 0;
                for (t, v, g) in VT {
                    if t == tcr {
                        self.ver = v;
                        self.gmii = g;
                    }
                }
                lh!(env, "NET.usb r8152 tcr", u32::from(tcr));
                lh!(env, "NET.usb r8152 ver", u32::from(self.ver));
                if self.ver == 0 {
                    ll!(env, "NET.usb r8152 res=fail why=unknown_version");
                    return -1;
                }
                let mut m = [0u8; 8];
                if !self.hread_block(env, PLA_IDR, &mut m, MCU_PLA) {
                    ll!(env, "NET.usb r8152 res=fail why=mac_read");
                    return -1;
                }
                self.macaddr.copy_from_slice(&m[..6]);
                let a = self.macaddr;
                lh!(env, "NET.usb r8152 mac_hi", u32::from(a[0]) << 16 | u32::from(a[1]) << 8 | u32::from(a[2]));
                lh!(env, "NET.usb r8152 mac_lo", u32::from(a[3]) << 16 | u32::from(a[4]) << 8 | u32::from(a[5]));
                self.phase = 1;
                0
            }
            1 => {
                self.run(env, SEQ_INIT);
                ll!(env, "NET.usb r8152 step=init_done");
                lh!(env, "NET.usb r8152 ctl_errors", self.nerr);
                self.phase = 2;
                0
            }
            2 => {
                self.run(env, SEQ_UP);
                self.do_clear_halt(env, self.ep_in);
                self.do_clear_halt(env, self.ep_out);
                ll!(env, "NET.usb r8152 step=up_done");
                lh!(env, "NET.usb r8152 ctl_errors", self.nerr);
                self.phase = 3;
                0
            }
            3 => {
                self.set_speed_auto(env);
                self.run(env, SEQ_ENABLE);
                let st = self.hrd(env, MCU_PLA, PLA_PHYSTATUS, 1);
                lh!(env, "NET.usb r8152 physt", st);
                ll!(env, "NET.usb r8152 rx_mode=poll(no async api)");
                ll!(env, "NET.usb r8152 step=enabled");
                lh!(env, "NET.usb r8152 ctl_errors", self.nerr);
                self.phase = 4;
                if self.nerr > 20 { -1 } else { 1 }
            }
            _ => 1,
        }
    }

    /// 케이블 연결 여부(0.5초마다 칩에 물어봄).
    pub fn link(&mut self, env: &mut dyn Env) -> bool {
        let now = env.now_ms();
        if self.phase >= 4 && (now.wrapping_sub(self.link_next) as i32) >= 0 {
            self.link_next = now.wrapping_add(500);
            let l = self.hrd(env, MCU_PLA, PLA_PHYSTATUS, 1) & LINK_STATUS != 0;
            if l != self.link_up {
                self.link_up = l;
                if l {
                    self.link_since = now;
                }
                let st = self.hrd(env, MCU_PLA, PLA_PHYSTATUS, 1);
                lh!(env, "NET.usb r8152 physt", st);
            }
        }
        self.link_up
    }

    /// 프레임 하나 보내기. 0 = 보냄, -1 = 실패.
    pub fn tx(&mut self, env: &mut dyn Env, f: &[u8]) -> i32 {
        let n = f.len();
        if n == 0 || n > 1700 {
            return -1;
        }
        let mut len = n;
        if (len + TX_DESC).is_multiple_of(usize::from(self.mps_out)) {
            len += 1; // 딱 맞으면 짧은 패킷이 없어 전송이 끝나지 않을 수 있음 → 1바이트 덧붙임(이더넷 패딩)
        }
        let o1 = (len as u32) | (1 << 31) | (1 << 30);
        self.txb[..4].copy_from_slice(&o1.to_le_bytes());
        self.txb[4..8].fill(0);
        self.txb[TX_DESC..TX_DESC + n].copy_from_slice(f);
        if len > n {
            self.txb[TX_DESC + n] = 0;
        }
        let total = len + TX_DESC;
        let ep = self.ep_out;
        let r = env.bulk_out(ep, &self.txb[..total], 100);
        if let Err(e) = r {
            if self.tx_bad < 4 {
                let (s, st) = match e {
                    BulkErr::Timeout => (18, 0),
                    BulkErr::Other(s, st) => (s, st),
                };
                lh!(env, "NET.usb r8152 tx_err", s);
                lh!(env, "NET.usb r8152 tx_err st", st);
            }
            self.tx_bad += 1;
            return -1;
        }
        self.tx_n += 1;
        0
    }

    /// 다음 묶음을 `rxb` 에 채운다. `true` = 채움.
    fn rx_fill(&mut self, env: &mut dyn Env) -> bool {
        let now = env.now_ms();
        let due = (now.wrapping_sub(self.force_next) as i32) >= 0; // 1초마다는 FIFO 비트와 상관없이 한 번 읽어 봄
        if !due && self.hrd(env, MCU_PLA, PLA_OOB_CTRL, 1) & 0x10 != 0 {
            return false; // RX FIFO 가 비어 있으면 읽지 않는다
        }
        if due {
            self.force_next = now.wrapping_add(1000);
        }
        let ep = self.ep_in;
        match env.bulk_in(ep, &mut self.rxb, if due { 1 } else { 20 }) {
            Ok(l) if l >= RX_DESC => {
                self.rx_len = l;
                self.rx_pos = 0;
                true
            }
            Ok(_) => false,
            Err(e) => {
                if let BulkErr::Other(s, st) = e
                    && self.rx_bad < 4
                {
                    lh!(env, "NET.usb r8152 rx_err", s);
                    lh!(env, "NET.usb r8152 rx_err st", st);
                    self.rx_bad += 1;
                }
                false
            }
        }
    }

    /// 받은 프레임 하나를 `out` 에 담고 길이를 돌려준다. 0 = 없음.
    pub fn rx(&mut self, env: &mut dyn Env, out: &mut [u8]) -> usize {
        if self.rx_pos >= self.rx_len {
            self.rx_pos = 0;
            self.rx_len = 0;
            if !self.rx_fill(env) {
                return 0;
            }
        }
        if self.rx_pos + RX_DESC > self.rx_len {
            self.rx_pos = 0;
            self.rx_len = 0;
            return 0;
        }
        let p = self.rx_pos;
        let o1 = u32::from_le_bytes([self.rxb[p], self.rxb[p + 1], self.rxb[p + 2], self.rxb[p + 3]]);
        let len = (o1 & 0x7fff) as usize;
        // 마지막 조각의 CRC 는 없을 수 있음
        if len < 4 + 14 || p + RX_DESC + len > self.rx_len + 4 {
            self.rx_pos = 0;
            self.rx_len = 0;
            self.rx_bad += 1;
            return 0;
        }
        let pk = len - 4;
        if p + RX_DESC + pk > self.rx_len {
            self.rx_pos = 0;
            self.rx_len = 0;
            self.rx_bad += 1;
            return 0;
        }
        let r = pk.min(out.len());
        out[..r].copy_from_slice(&self.rxb[p + RX_DESC..p + RX_DESC + r]);
        self.rx_pos = (p + RX_DESC + len + 7) & !7;
        self.rx_n += 1;
        r
    }

    /// 상태를 기록으로 남긴다.
    pub fn diag(&mut self, env: &mut dyn Env) {
        lh!(env, "NET.usb r8152 tx_ok", self.tx_n);
        lh!(env, "NET.usb r8152 tx_bad", self.tx_bad);
        lh!(env, "NET.usb r8152 rx_ok", self.rx_n);
        lh!(env, "NET.usb r8152 rx_bad", self.rx_bad);
        lh!(env, "NET.usb r8152 ctl_errors", self.nerr);
        lh!(env, "NET.usb r8152 async_on", 0);
        lh!(env, "NET.usb r8152 async_cnt", 0);
        lh!(env, "NET.usb r8152 async_drop", 0);
        lh!(env, "NET.usb r8152 async_err", 0);
        let v = self.hrd(env, MCU_PLA, PLA_PHYSTATUS, 1);
        lh!(env, "NET.usb r8152 physt", v);
        let v = u32::from(self.mdio_r(env, MII_BMCR));
        lh!(env, "NET.usb r8152 bmcr", v);
        let v = u32::from(self.mdio_r(env, 1));
        lh!(env, "NET.usb r8152 bmsr", v);
        let v = u32::from(self.mdio_r(env, MII_ADVERTISE));
        lh!(env, "NET.usb r8152 anar", v);
        let v = u32::from(self.mdio_r(env, 5));
        lh!(env, "NET.usb r8152 lpa", v);
        let v = u32::from(self.mdio_r(env, MII_CTRL1000));
        lh!(env, "NET.usb r8152 gbcr", v);
        let v = u32::from(self.mdio_r(env, 10));
        lh!(env, "NET.usb r8152 gbsr", v);
        let v = u32::from(self.ocp_r(env, OCP_PHY_STATUS));
        lh!(env, "NET.usb r8152 phy_stat", v);
        let v = self.hrd(env, MCU_PLA, PLA_RCR, 4);
        lh!(env, "NET.usb r8152 rcr", v);
        let v = self.hrd(env, MCU_PLA, PLA_CR, 1);
        lh!(env, "NET.usb r8152 cr", v);
    }

    /// 끄기 전에 DMA 를 멈춘다.
    pub fn stop(&mut self, env: &mut dyn Env) {
        if !self.active || self.phase < 4 {
            return;
        }
        self.stopping = true;
        self.run(env, SEQ_STOP);
        self.stopping = false;
        self.active = false;
        self.phase = 0;
    }
}

