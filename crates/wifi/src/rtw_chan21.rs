// made in Kim.T.W. 수정일 : 2026-12-17
//! RTL8821CE 채널·송신 전력·공존 설정 (9.0.23 `uefi/rtwchan21.inc`(리눅스 rtw88 의 `rtw8821c_set_channel` 계열, 20 MHz 만)·`rtwdet.c` 의 `rtw_txpwr21`·`rtw_coex21`).
//! 원본 리눅스 rtw88: Copyright(c) 2018-2019 Realtek Corporation, BSD-3-Clause 로 사용(THIRD-PARTY-NOTICES 참조).
//! 레지스터 이름·값·순서는 C 와 같다. 8822C 와 다른 점: RF 는 경로 A 하나, 읽기는 직접(0x2800 + 주소*4), 쓰기는 모든 주소를 SIPI(0xC90)로.

use crate::dnote;
use crate::rtw_chan::{coex_rd, coex_wr, set_channel_mac, txpwr_group};
use crate::rtw_io::{RFREG_MASK, RegIo, ffs};

const REG_ACBB0: u32 = 0x948;
const REG_ACBBRXFIR: u32 = 0x94c;
const REG_ADC160: u32 = 0x08C4;
const REG_ADCCLK: u32 = 0x08AC;
const REG_CCK_CHECK: u32 = 0x0454;
const REG_CHFIR: u32 = 0x8f0;
const REG_CLKTRK: u32 = 0x0860;
const REG_DMEM_CTRL: u32 = 0x1080;
const REG_ENRXCCA: u32 = 0xa84;
const REG_ENTXCCK: u32 = 0xa80;
const REG_RFECTL: u32 = 0xcb8;
const REG_RXCCAMSK: u32 = 0x814;
const REG_RXPSEL: u32 = 0x0808;
const REG_SYS_CTRL: u32 = 0x000;
const REG_TXDFIR: u32 = 0xc20;
const REG_TXFILTER: u32 = 0xaac;
const REG_TXSCALE_A: u32 = 0x0c1c;
const REG_TXSF2: u32 = 0xa24;
const REG_TXSF6: u32 = 0xa28;
const BIT_FEN_EN: u32 = 1 << 26;
const BIT_WL_RST: u32 = 1 << 16;
const B_BTG_SWITCH: u32 = 1 << 16;
const B_CTRL_SWITCH: u32 = 1 << 18;
const B_WLA_SWITCH: u32 = 1 << 23;
const B_WLG_SWITCH: u32 = 1 << 21;
const B_WL_SWITCH: u32 = (1 << 20) | (1 << 22);
const BTG_CCA: u32 = 0x0e;
const BTG_LNA: u32 = 0xfc84;
const WLG_CCA: u32 = 0x12;
const WLG_LNA: u32 = 0x7532;
const RF18_BAND_MASK: u32 = (1 << 16) | (1 << 9) | (1 << 8);
const RF18_BAND_5G: u32 = (1 << 16) | (1 << 8);
const RF18_CHANNEL_MASK: u32 = 0xff;
const RF18_RFSI_MASK: u32 = (1 << 18) | (1 << 17);
const RF18_RFSI_GE: u32 = 1 << 17;
const RF18_RFSI_GT: u32 = 1 << 18;
const RF18_BW_MASK_21: u32 = (1 << 11) | (1 << 10);
const RF18_BW_20M_21: u32 = (1 << 11) | (1 << 10);
const RF_LUTDBG: u32 = 0xdf;
const RF_XTALX2: u32 = 0xb8;
const MASKBYTE2: u32 = 0x00ff_0000;
const MASKLWORD: u32 = 0x0000_ffff;
const MASKDWORD: u32 = 0xffff_ffff;

/// 채널 설정에 필요한 칩 값 (C `rtw_dev_prepare21`)
#[derive(Clone, Copy, Debug, Default)]
pub struct Params {
    /// 안테나가 블루투스와 같이 쓰는 배치(RFE 2·4·7·A·C·F)
    pub rfe_btg: bool,
    /// efuse 0xC6·0xC7 의 BB 스윙 설정
    pub swing_2g: u8,
    pub swing_5g: u8,
    /// PHY 표 뒤 읽은 CCK 송신 필터 기본값 (0xA24·0xA28·0xAAC)
    pub ch_param: [u32; 3],
}

/// RF 읽기 (경로 A, 직접 접근 0x2800 + 주소*4)
pub fn rf_read<B: RegIo>(b: &mut B, addr: u32, mask: u32) -> u32 {
    b.get32(0x2800 + ((addr & 0xff) << 2), mask & RFREG_MASK)
}

/// RF 쓰기 (경로 A, 리눅스 `rtw_phy_write_rf_reg_sipi`: 일부 비트면 현재 값을 읽어 합친 뒤 0xC90 으로)
pub fn rf_write<B: RegIo>(b: &mut B, addr: u32, mask: u32, data: u32) {
    let addr = addr & 0xff;
    let mask = mask & RFREG_MASK;
    let mut data = data;
    if mask != RFREG_MASK {
        let o = rf_read(b, addr, RFREG_MASK);
        data = (o & !mask) | (data << ffs(mask));
    }
    b.w32(0xC90, ((addr << 20) | (data & 0xfffff)) & 0x0fff_ffff);
    b.delay_us(13);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RfSet {
    Btg,
    Wlg,
    Wla,
}

/// `rtw8821c_switch_rf_set`: 안테나 스위치를 블루투스 공용·2.4G 무선·5G 무선 쪽으로
fn switch_rf_set<B: RegIo>(b: &mut B, set: RfSet) {
    b.set32(REG_DMEM_CTRL, BIT_WL_RST);
    b.set32(REG_SYS_CTRL, BIT_FEN_EN);
    let mut reg = b.r32(REG_RFECTL);
    match set {
        RfSet::Btg => {
            reg |= B_BTG_SWITCH;
            reg &= !(B_CTRL_SWITCH | B_WL_SWITCH | B_WLG_SWITCH | B_WLA_SWITCH);
            b.mask32(REG_ENRXCCA, MASKBYTE2, BTG_CCA);
            b.mask32(REG_ENTXCCK, MASKLWORD, BTG_LNA);
        }
        RfSet::Wlg => {
            reg |= B_WL_SWITCH | B_WLG_SWITCH;
            reg &= !(B_BTG_SWITCH | B_CTRL_SWITCH | B_WLA_SWITCH);
            b.mask32(REG_ENRXCCA, MASKBYTE2, WLG_CCA);
            b.mask32(REG_ENTXCCK, MASKLWORD, WLG_LNA);
        }
        RfSet::Wla => {
            reg |= B_WL_SWITCH | B_WLA_SWITCH;
            reg &= !(B_BTG_SWITCH | B_CTRL_SWITCH | B_WLG_SWITCH);
        }
    }
    b.w32(REG_RFECTL, reg);
}

/// `rtw8821c_set_channel_rf` (20 MHz)
fn set_channel_rf<B: RegIo>(b: &mut B, ch: u8, p: &Params) {
    let mut rf18 = rf_read(b, 0x18, RFREG_MASK);
    rf18 &= !(RF18_BAND_MASK | RF18_CHANNEL_MASK | RF18_RFSI_MASK | RF18_BW_MASK_21);
    rf18 |= if ch <= 14 { 0 } else { RF18_BAND_5G };
    rf18 |= u32::from(ch) & RF18_CHANNEL_MASK;
    if (100..=140).contains(&ch) {
        rf18 |= RF18_RFSI_GE;
    } else if ch > 140 {
        rf18 |= RF18_RFSI_GT;
    }
    rf18 |= RF18_BW_20M_21;
    if ch <= 14 {
        switch_rf_set(b, if p.rfe_btg { RfSet::Btg } else { RfSet::Wlg });
        rf_write(b, RF_LUTDBG, 1 << 6, 0x1);
        rf_write(b, 0x64, 0xf, 0xf);
    } else {
        switch_rf_set(b, RfSet::Wla);
        rf_write(b, RF_LUTDBG, 1 << 6, 0x0);
    }
    rf_write(b, 0x18, RFREG_MASK, rf18);
    rf_write(b, RF_XTALX2, 1 << 19, 0);
    rf_write(b, RF_XTALX2, 1 << 19, 1);
}

/// `rtw8821c_set_channel_rxdfir` (20 MHz)
fn set_channel_rxdfir<B: RegIo>(b: &mut B) {
    b.mask32(REG_ACBB0, (1 << 29) | (1 << 28), 0x2);
    b.mask32(REG_ACBBRXFIR, (1 << 29) | (1 << 28), 0x2);
    b.mask32(REG_TXDFIR, 1 << 31, 0x1);
    b.mask32(REG_CHFIR, 1 << 31, 0x0);
}

/// `rtw8821c_set_channel_bb` (20 MHz, 규제 도메인 SRRC 아님)
fn set_channel_bb<B: RegIo>(b: &mut B, ch: u8, p: &Params) {
    if ch <= 14 {
        b.mask32(REG_RXPSEL, 1 << 28, 0x1);
        b.mask32(REG_CCK_CHECK, 1 << 7, 0x0);
        b.mask32(REG_ENTXCCK, 1 << 18, 0x0);
        b.mask32(REG_RXCCAMSK, 0x0000_FC00, 15);
        b.mask32(REG_TXSCALE_A, 0xf00, 0x0);
        b.mask32(REG_CLKTRK, 0x1ffe_0000, 0x96a);
        // CCK 송신 필터 (기본)
        if ch == 14 {
            b.mask32(REG_TXSF2, MASKDWORD, 0x0000_b81c);
            b.mask32(REG_TXSF6, MASKLWORD, 0x0000);
            b.mask32(REG_TXFILTER, MASKDWORD, 0x0000_3667);
        } else {
            b.mask32(REG_TXSF2, MASKDWORD, p.ch_param[0]);
            b.mask32(REG_TXSF6, MASKLWORD, p.ch_param[1] & MASKLWORD);
            b.mask32(REG_TXFILTER, MASKDWORD, p.ch_param[2]);
        }
    } else if ch > 35 {
        b.mask32(REG_ENTXCCK, 1 << 18, 0x1);
        b.mask32(REG_CCK_CHECK, 1 << 7, 0x1);
        b.mask32(REG_RXPSEL, 1 << 28, 0x0);
        b.mask32(REG_RXCCAMSK, 0x0000_FC00, 15);
        if (36..=64).contains(&ch) {
            b.mask32(REG_TXSCALE_A, 0xf00, 0x1);
        } else if (100..=144).contains(&ch) {
            b.mask32(REG_TXSCALE_A, 0xf00, 0x2);
        } else if ch >= 149 {
            b.mask32(REG_TXSCALE_A, 0xf00, 0x3);
        }
        if (36..=48).contains(&ch) {
            b.mask32(REG_CLKTRK, 0x1ffe_0000, 0x494);
        } else if (52..=64).contains(&ch) {
            b.mask32(REG_CLKTRK, 0x1ffe_0000, 0x453);
        } else if (100..=116).contains(&ch) {
            b.mask32(REG_CLKTRK, 0x1ffe_0000, 0x452);
        } else if (118..=177).contains(&ch) {
            b.mask32(REG_CLKTRK, 0x1ffe_0000, 0x412);
        }
    }
    // 20 MHz
    let mut v = b.get32(REG_ADCCLK, MASKDWORD);
    v &= 0xffcf_fc00;
    v |= 0x1001_0000;
    b.mask32(REG_ADCCLK, MASKDWORD, v);
    b.mask32(REG_ADC160, 1 << 30, 0x1);
}

/// `rtw8821c_get_bb_swing`
fn bb_swing(ch: u8, p: &Params) -> u32 {
    const SW: [u32; 4] = [0x200, 0x16a, 0x101, 0x0b6];
    let mut s = if ch <= 14 { p.swing_2g } else { p.swing_5g };
    if s > 9 {
        s = 0;
    }
    SW[usize::from(s / 3)]
}

/// `rtw8821c_set_channel` (20 MHz): BB → BB 스윙 → MAC → RF → RX DFIR
pub fn set_channel<B: RegIo>(b: &mut B, ch: u8, p: &Params) {
    set_channel_bb(b, ch, p);
    b.mask32(REG_TXSCALE_A, 0xFFE0_0000, bb_swing(ch, p)); // 송신 전력 추적(pwrtrack)은 C 와 같이 아직 없음
    set_channel_mac(b, ch);
    set_channel_rf(b, ch, p);
    set_channel_rxdfir(b);
}

/// `rtw_txpwr21`: efuse 그룹 기준값에서 4(=1dB) 낮춘 한 값을 모든 속도에 쓴다 (시험용 — 2.4GHz 만 의미 있음, 5GHz 는 기본값). 돌려줌: (cck, ofdm)
pub fn txpwr<B: RegIo>(b: &mut B, ef: &[u8], ch: u8) -> (u32, u32) {
    let g = txpwr_group(ch);
    let mut c = u32::from(ef[0x10 + g]);
    let mut o = u32::from(ef[0x10 + 6 + g.min(4)]);
    if ch > 14 || c == 0xFF || c > 0x3F {
        c = 0x24; // 8821C 최대 전력 지수 0x3F
    }
    if ch > 14 || o == 0xFF || o > 0x3F {
        o = 0x24;
    }
    let (c, o) = (c.saturating_sub(4), o.saturating_sub(4));
    b.w32(0x1D00, c * 0x0101_0101);
    let mut off = 4;
    while off <= 0x34 {
        b.w32(0x1D00 + off, o * 0x0101_0101);
        off += 4;
    }
    (c, o)
}

/// `rtw_coex21`: 리눅스 `rtw8821c_coex_cfg_init` + 무선만 쓰는 안테나 연결 + 무선 전용 공존 표 + 송신 일시정지 해제. `rfe` = efuse 0xCA 아래 5비트
pub fn coex<B: RegIo>(b: &mut B, rfe: u8) {
    // rtw8821c_coex_cfg_init
    b.set8(0x0550, 1 << 3); // BCN_CTRL: TBTT 인터럽트
    b.mask8(0x0790, 0x3F, 0x5); // BT 보고 주기
    b.w8(0x0778, 1); // BT 통계
    b.set32(0x0040, 1 << 5); // PTA (BT 쪽 3선)
    b.set32(0x0040, 1 << 9);
    b.set8(0x04C6, 1 << 4); // PTA_WL_TX_EN
    b.clr8(0x04C6, 1 << 5); // EDCCA 끔
    b.set16(0x0762, 1 << 12); // GNT_BT 극성
    b.mask8(0x06CC + 3, 1 << 3, 1); // 신호등 큐 늘 높은 순위
    // 안테나 스위치(DPDT) — 무선 쪽
    let inverse = matches!(rfe, 3 | 4 | 11 | 12);
    b.clr32(0x004C, 1 << 23); // LED_CFG: DPDT_SEL_EN 끔
    b.set32(0x004C, 1 << 24); // DPDT_WL_SEL
    b.mask8(0x0cb4, 0xFF, 0x77); // RFE_CTRL8: DPDT 제어 핀
    b.mask32(0x0cb4, 0xF000_0000, if inverse { 1 } else { 2 });
    b.set8(0x67, 1 << 5); // CTRL_TYPE1·2
    b.set8(0x67, 1 << 4);
    // 무선 전용 (COEX_SET_ANT_WONLY + 공존 표 1)
    b.set32(0x70, 1 << 26); // 경로 제어권 = 무선
    let g = (coex_rd(b, 0x38) & !0xFF00) | 0x7700;
    coex_wr(b, 0x38, g); // GNT_BT 낮춤 고정, GNT_WL 높임 고정
    b.w32(0x6C0, 0x5555_5555);
    b.w32(0x6C4, 0x5555_5555);
    b.w32(0x6C8, 0xf0ff_ffff);
    b.w16(0x522, 0); // 송신 일시정지 해제
    let after = coex_rd(b, 0x38);
    dnote!(*b, "RTW.coex res=ok chip=8821C rfe={:02x} g38={:08x} led={:08x} rfe8={:08x} r70={:08x} txpause={:04x}", rfe, after, b.r32(0x4C), b.r32(0xCB4), b.r32(0x70), b.r16(0x522));
}
