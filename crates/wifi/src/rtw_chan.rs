// made in Kim.T.W. 수정일 : 2026-12-17
//! RTL8822CE 채널·안테나·송신 전력·공존 설정 (9.0.23 `uefi/rtwchan.inc`(리눅스 rtw88 의 `rtw8822c_set_channel` 계열, 20 MHz 만)·`rtwdet.c` 의 `rtw_trxmode`·`rtw_txpwr2g`·`rtw_coexfix`).
//! 원본 리눅스 rtw88: Copyright(c) 2018-2019 Realtek Corporation, BSD-3-Clause 로 사용(THIRD-PARTY-NOTICES 참조).
//! 레지스터 이름·값·순서는 C 와 같다. 모든 함수는 [`RegIo`] 만 쓰므로 호스트에서 가짜 칩으로 시험한다.

use crate::dnote;
use crate::rtw_io::{RFREG_MASK, RegIo};

const REG_AFE_CTRL1: u32 = 0x0024;
const REG_ANAPAR_A: u32 = 0x1830;
const REG_ANAPAR_B: u32 = 0x4130;
const REG_BGCTRL: u32 = 0x1a14;
const REG_CCAMSK: u32 = 0x1c80;
const REG_CCKSB: u32 = 0x1a00;
const REG_CCKTXONLY: u32 = 0x1a80;
const REG_CCK_CHECK: u32 = 0x0454;
const REG_CCK_SOURCE: u32 = 0x1abc;
const REG_DATA_SC: u32 = 0x0483;
const REG_DFIRBW: u32 = 0x810;
const REG_PT_CHSMO: u32 = 0xcbc;
const REG_RSTB: u32 = 0x1c90;
const REG_RXAGCCTL: u32 = 0x41ac;
const REG_RXAGCCTL0: u32 = 0x18ac;
const REG_RXIGI: u32 = 0x1d70;
const REG_SBD: u32 = 0x88c;
const REG_SCOTRK: u32 = 0xc30;
const REG_TXBWCTL: u32 = 0x9b0;
const REG_TXCLK: u32 = 0x9b4;
const REG_TXDFIR0: u32 = 0x808;
const REG_TXF0: u32 = 0x1a20;
const REG_TXF1: u32 = 0x1a24;
const REG_TXF2: u32 = 0x1a28;
const REG_TXF3: u32 = 0x1a98;
const REG_TXF4: u32 = 0x1a9c;
const REG_TXF5: u32 = 0x1aa0;
const REG_TXF6: u32 = 0x1aac;
const REG_TXF7: u32 = 0x1ab0;
const REG_USTIME_EDCA: u32 = 0x0638;
const REG_USTIME_TSF: u32 = 0x055C;
const REG_WMAC_TRXPTCL_CTL: u32 = 0x0668;
const BITS_RXAGC_CCK: u32 = 0xF000; // GENMASK(15, 12)
const BITS_RXAGC_OFDM: u32 = 0x01F0; // GENMASK(8, 4)
const BITS_RX_IQ_WEIGHT: u32 = (1 << 8) | (1 << 9);
const BITS_SUBTUNE: u32 = 0xF000;
const BIT_ANAPAR_UPDATE: u32 = 1 << 29;
const BIT_BB_CCK_CHECK_EN: u32 = 1 << 18;
const BIT_CHECK_CCK_EN: u32 = 1 << 7;
const BIT_MAC_CLK_SEL: u32 = (1 << 20) | (1 << 21);
const BIT_NBI_EN: u32 = 1 << 30;
const BIT_PT_OPT: u32 = 1 << 21;
const BIT_RFMOD: u32 = (1 << 7) | (1 << 8);
const BIT_RSTB_3WIRE: u32 = 1 << 8;
const MAC_CLK_SPEED: u8 = 80;
const RF_CFGCH: u32 = 0x18;
const RF_LUTWA: u32 = 0x33;
const RF_LUTWD0: u32 = 0x3f;
const RF_LUTWE2: u32 = 0xee;

const MASKHWORD: u32 = 0xffff_0000;
const MASKLWORD: u32 = 0x0000_ffff;
const MASKDWORD: u32 = 0xffff_ffff;

const fn is_2g(ch: u8) -> bool {
    ch <= 14
}
const fn band1(ch: u8) -> bool {
    ch >= 36 && ch <= 48
}
const fn band2(ch: u8) -> bool {
    ch >= 52 && ch <= 64
}
const fn band3(ch: u8) -> bool {
    ch >= 100 && ch <= 144
}
const fn band4(ch: u8) -> bool {
    ch >= 149 && ch <= 177
}
const fn is_5g(ch: u8) -> bool {
    band1(ch) || band2(ch) || band3(ch) || band4(ch)
}

fn rstb_3wire<B: RegIo>(b: &mut B, enable: bool) {
    if enable {
        b.mask32(REG_RSTB, BIT_RSTB_3WIRE, 1);
        b.mask32(REG_ANAPAR_A, BIT_ANAPAR_UPDATE, 1);
        b.mask32(REG_ANAPAR_B, BIT_ANAPAR_UPDATE, 1);
    } else {
        b.mask32(REG_RSTB, BIT_RSTB_3WIRE, 0);
    }
}

/// `rtw8822c_toggle_igi`: 수신 이득(IGI)을 2 낮췄다 되돌려 AGC 를 다시 잡게 한다
pub fn toggle_igi<B: RegIo>(b: &mut B) {
    let igi = b.get32(REG_RXIGI, 0x7f);
    b.mask32(REG_RXIGI, 0x7f, igi.wrapping_sub(2));
    b.mask32(REG_RXIGI, 0x7f00, igi.wrapping_sub(2));
    b.mask32(REG_RXIGI, 0x7f, igi);
    b.mask32(REG_RXIGI, 0x7f00, igi);
}

/// `rtw8822c_set_channel_rf` (20 MHz)
fn set_channel_rf<B: RegIo>(b: &mut B, ch: u8) {
    let mut rf18 = b.rf_read(0, 0x18, RFREG_MASK);
    rf18 &= !((1 << 16) | (1 << 9) | (1 << 8) | 0xFF | (1 << 18) | (1 << 17) | (1 << 13) | (1 << 12));
    rf18 |= if is_2g(ch) { 0 } else { (1 << 16) | (1 << 8) };
    rf18 |= u32::from(ch);
    if band4(ch) {
        rf18 |= 1 << 18;
    } else if band3(ch) {
        rf18 |= 1 << 17;
    }
    rf18 |= (1 << 13) | (1 << 12); // RF18_BW_20M
    let rxbb = 0x18;
    rstb_3wire(b, false);
    for p in 0..2u8 {
        b.rf_write(p, RF_LUTWE2, 0x04, 0x01);
        b.rf_write(p, RF_LUTWA, 0x1f, 0x12);
        b.rf_write(p, RF_LUTWD0, 0xfffff, rxbb);
        b.rf_write(p, RF_LUTWE2, 0x04, 0x00);
    }
    b.rf_write(0, RF_CFGCH, RFREG_MASK, rf18);
    b.rf_write(1, RF_CFGCH, RFREG_MASK, rf18);
    rstb_3wire(b, true);
}

/// `rtw8822c_set_channel_bb` (20 MHz)
fn set_channel_bb<B: RegIo>(b: &mut B, ch: u8) {
    if is_2g(ch) {
        b.clr32(REG_BGCTRL, BITS_RX_IQ_WEIGHT);
        b.set32(REG_TXF4, 1 << 20);
        b.clr32(REG_CCK_CHECK, BIT_CHECK_CCK_EN);
        b.clr32(REG_CCKTXONLY, BIT_BB_CCK_CHECK_EN);
        b.mask32(REG_CCAMSK, 0x3F00_0000, 0xF);
        b.mask32(REG_RXAGCCTL0, BITS_RXAGC_CCK, 0x5);
        b.mask32(REG_RXAGCCTL, BITS_RXAGC_CCK, 0x5);
        b.mask32(REG_RXAGCCTL0, BITS_RXAGC_OFDM, 0x6);
        b.mask32(REG_RXAGCCTL, BITS_RXAGC_OFDM, 0x6);
        if ch == 13 || ch == 14 {
            b.mask32(REG_SCOTRK, 0xfff, 0x969);
        } else if ch == 11 || ch == 12 {
            b.mask32(REG_SCOTRK, 0xfff, 0x96a);
        } else {
            b.mask32(REG_SCOTRK, 0xfff, 0x9aa);
        }
        if ch == 14 {
            b.mask32(REG_TXF0, MASKHWORD, 0x3da0);
            b.mask32(REG_TXF1, MASKDWORD, 0x4962_c931);
            b.mask32(REG_TXF2, MASKLWORD, 0x6aa3);
            b.mask32(REG_TXF3, MASKHWORD, 0xaa7b);
            b.mask32(REG_TXF4, MASKLWORD, 0xf3d7);
            b.mask32(REG_TXF5, MASKDWORD, 0x0);
            b.mask32(REG_TXF6, MASKDWORD, 0xff01_2455);
            b.mask32(REG_TXF7, MASKDWORD, 0xffff);
        } else {
            b.mask32(REG_TXF0, MASKHWORD, 0x5284);
            b.mask32(REG_TXF1, MASKDWORD, 0x3e18_fec8);
            b.mask32(REG_TXF2, MASKLWORD, 0x0a88);
            b.mask32(REG_TXF3, MASKHWORD, 0xacc4);
            b.mask32(REG_TXF4, MASKLWORD, 0xc8b2);
            b.mask32(REG_TXF5, MASKDWORD, 0x00fa_f0de);
            b.mask32(REG_TXF6, MASKDWORD, 0x0012_2344);
            b.mask32(REG_TXF7, MASKDWORD, 0x0fff_ffff);
        }
        b.mask32(REG_TXDFIR0, 0x70, if ch == 13 { 0x3 } else { 0x1 });
    } else if is_5g(ch) {
        b.set32(REG_CCKTXONLY, BIT_BB_CCK_CHECK_EN);
        b.set32(REG_CCK_CHECK, BIT_CHECK_CCK_EN);
        b.set32(REG_BGCTRL, BITS_RX_IQ_WEIGHT);
        b.clr32(REG_TXF4, 1 << 20);
        b.mask32(REG_CCAMSK, 0x3F00_0000, 0x22);
        b.mask32(REG_TXDFIR0, 0x70, 0x3);
        let agc = if band1(ch) || band2(ch) {
            Some(0x1)
        } else if band3(ch) {
            Some(0x2)
        } else if band4(ch) {
            Some(0x3)
        } else {
            None
        };
        if let Some(v) = agc {
            b.mask32(REG_RXAGCCTL0, BITS_RXAGC_OFDM, v);
            b.mask32(REG_RXAGCCTL, BITS_RXAGC_OFDM, v);
        }
        let sco = match ch {
            36..=51 => Some(0x494),
            52..=55 => Some(0x493),
            56..=111 => Some(0x453),
            112..=119 => Some(0x452),
            120..=172 => Some(0x412),
            173..=177 => Some(0x411),
            _ => None,
        };
        if let Some(v) = sco {
            b.mask32(REG_SCOTRK, 0xfff, v);
        }
    }
    // RTW_CHANNEL_WIDTH_20
    b.mask32(REG_DFIRBW, 0x3FF0, 0x19B);
    b.mask32(REG_TXBWCTL, 0xf, 0x0);
    b.mask32(REG_TXBWCTL, 0xffc0, 0x0);
    b.mask32(REG_TXCLK, 0x700, 0x7);
    b.mask32(REG_TXCLK, 0x70_0000, 0x6);
    b.mask32(REG_CCK_SOURCE, BIT_NBI_EN, 0x0);
    b.mask32(REG_SBD, BITS_SUBTUNE, 0x1);
    b.mask32(REG_PT_CHSMO, BIT_PT_OPT, 0x0);
    let _ = REG_CCKSB;
}

/// `rtw_set_channel_mac` (20 MHz, 보조 채널 없음)
pub(crate) fn set_channel_mac<B: RegIo>(b: &mut B, ch: u8) {
    b.w8(REG_DATA_SC, 0);
    let mut v32 = b.r32(REG_WMAC_TRXPTCL_CTL);
    v32 &= !BIT_RFMOD;
    b.w32(REG_WMAC_TRXPTCL_CTL, v32);
    // 8822C 는 3081 CPU 라 rtw_chip_wcpu_8051 이 아니다
    let mut v32 = b.r32(REG_AFE_CTRL1) & !BIT_MAC_CLK_SEL;
    v32 |= 0; // MAC_CLK_HW_DEF_80M << 20
    b.w32(REG_AFE_CTRL1, v32);
    b.w8(REG_USTIME_TSF, MAC_CLK_SPEED);
    b.w8(REG_USTIME_EDCA, MAC_CLK_SPEED);
    let mut v8 = b.r8(REG_CCK_CHECK);
    v8 &= !(BIT_CHECK_CCK_EN as u8);
    if is_5g(ch) {
        v8 |= BIT_CHECK_CCK_EN as u8;
    }
    b.w8(REG_CCK_CHECK, v8);
}

/// `rtw8822c_set_channel` (20 MHz): BB → MAC → RF → IGI 토글
pub fn set_channel<B: RegIo>(b: &mut B, ch: u8) {
    set_channel_bb(b, ch);
    set_channel_mac(b, ch);
    set_channel_rf(b, ch);
    toggle_igi(b);
}

fn bbrst<B: RegIo>(b: &mut B) {
    b.set16(0x02, 1);
    b.clr16(0x02, 1);
    b.set16(0x02, 1);
}

/// `rtw_trxmode` (`rtw8822c_config_trx_mode`, 2T2R 이면 경로 A+B). 돌려주는 값: (경로 3=AB·1=A, 켠 뒤 IGI)
pub fn trx_mode<B: RegIo>(b: &mut B) -> (u32, u32) {
    let ab = (b.r32(0xF0) >> 27) & 1;
    let path = if ab != 0 { 3 } else { 1 };
    b.mask32(0x1800, 0xFFFFF, 0x33312); // ORITXCODE (경로 A)
    b.mask32(0x4100, 0xFFFFF, if ab != 0 { 0x33312 } else { 0x11111 }); // ORITXCODE2 (경로 B)
    // CCK 수신 경로
    if path == 3 {
        b.mask32(0x1A2C, 0x0060_0000, 1);
        b.mask32(0x1A2C, 0x0006_0000, 1);
        b.mask32(0x1A04, 0x0F00_0000, 1);
    } else {
        b.mask32(0x1A2C, 0x0006_0000, 0);
        b.mask32(0x1A2C, 0x0060_0000, 0);
        b.mask32(0x1A04, 0x0F00_0000, 0);
    }
    // OFDM 수신 경로
    let one = u32::from(path == 3);
    b.mask32(0x1D30, 0x300, one);
    b.mask32(0x1D30, 0x60_0000, one);
    b.mask32(0xC44, 1 << 17, one);
    b.mask32(0xC54, 1 << 20, one);
    b.mask32(0xC38, 1 << 24, one);
    b.mask32(0x824, 0x0F00_0000, path);
    b.mask32(0x824, 0x000F_0000, path);
    // 송신 경로 (CCK 는 A 만, OFDM 1SS 는 A 만)
    b.mask32(0x1A04, 0xF000_0000, 0x8);
    bbrst(b);
    if path == 3 {
        b.mask32(0x820, 0xFF, 0x31);
        b.mask32(0x1E2C, 0xFFFF, 0x0400);
    } else {
        b.mask32(0x820, 0xFF, 0x11);
        b.mask32(0x1E2C, 0xFF, 0x0);
    }
    bbrst(b);
    bbrst(b);
    // toggle_igi
    let igi = b.r32(0x1D70) & 0x7F;
    b.mask32(0x1D70, 0x7F, igi.wrapping_sub(2));
    b.mask32(0x1D70, 0x7F00, igi.wrapping_sub(2));
    b.mask32(0x1D70, 0x7F, igi);
    b.mask32(0x1D70, 0x7F00, igi);
    let ub = (((b.r32(0x1A98) >> 14) & 3) << 4) | ((b.r32(0x1AA8) >> 16) & 0xF);
    let lb = (((b.r32(0x1A98) >> 6) & 3) << 4) | ((b.r32(0x1A70) >> 24) & 0xF);
    dnote!(*b, "RTW.trxm res=ok path={} igi={:02x} cckub={:02x} ccklb={:02x}", path, igi, ub, lb);
    (path, igi)
}

/// 채널 번호로 efuse 의 2.4G 송신 전력 그룹(0..5)을 고른다
pub fn txpwr_group(ch: u8) -> usize {
    match ch {
        0..=2 => 0,
        3..=5 => 1,
        6..=8 => 2,
        9..=11 => 3,
        12..=13 => 4,
        _ => 5,
    }
}

/// `rtw_txpwr2g`: efuse 그룹별 기준값에서 4 낮춘 값을 경로 A/B 의 CCK·OFDM 기준에 쓰고 속도별 보정은 0 (시험용 — 규정에 맞춘 정식 값이 아님, 2.4GHz 만).
/// `ef` = 논리 efuse. 돌려주는 값: 경로별 (cck, ofdm) 기준값
pub fn txpwr_2g<B: RegIo>(b: &mut B, ef: &[u8], ch: u8) -> [(u32, u32); 2] {
    let g = txpwr_group(ch);
    const REFC: [u32; 2] = [0x18A0, 0x41A0];
    const REFO: [u32; 2] = [0x18E8, 0x41E8];
    let mut out = [(0u32, 0u32); 2];
    for p in 0..2 {
        let mut c = u32::from(ef[0x10 + 42 * p + g]);
        let mut o = u32::from(ef[0x10 + 42 * p + 6 + g]);
        if c == 0xFF || c > 0x7F {
            c = 0x28;
        }
        if o == 0xFF || o > 0x7F {
            o = 0x28;
        }
        let pc = c.saturating_sub(4);
        let po = o.saturating_sub(4);
        b.mask32(0x1C90, 1 << 15, 0);
        b.mask32(REFC[p], 0x7F_0000, pc);
        b.mask32(0x1C90, 1 << 15, 0);
        b.mask32(REFO[p], 0x1_FC00, po);
        out[p] = (pc, po);
    }
    let mut r = 0u32;
    while r <= 0x3C {
        b.mask32(0x1C90, 1 << 15, 0);
        b.w32(0x3A00 + r, 0);
        r += 4;
    }
    out
}

/// 코엑스 간접 읽기: 0x1700 에 0x800F0000|주소 쓰고 0x1708 읽기
pub fn coex_rd<B: RegIo>(b: &mut B, a: u32) -> u32 {
    b.w32(0x1700, 0x800F_0000 | a);
    b.r32(0x1708)
}

/// 코엑스 간접 쓰기: 0x1704 에 값, 0x1700 에 0xC00F0000|주소
pub fn coex_wr<B: RegIo>(b: &mut B, a: u32, v: u32) {
    b.w32(0x1704, v);
    b.w32(0x1700, 0xC00F_0000 | a);
}

/// `rtw_coexfix`: 블루투스 공존 허가(GNT_WL)를 소프트웨어로 켜 무선 쪽을 늘 허용 + 송신 일시정지 해제 (블루투스는 안 씀)
pub fn coex_fix<B: RegIo>(b: &mut B) {
    b.set32(0x40, (1 << 5) | (1 << 9)); // PTA 핀 켜기
    let v = (b.r8(0x4C6) | 0x10) & !0x20;
    b.w8(0x4C6, v); // PTA_WL_TX_EN 켜고 EDCCA 끔
    b.set16(0x762, 1 << 12); // GNT_BT 극성
    b.clr8(0x4FC, 0x03); // BTCCA 제어 끔
    b.set32(0x70, 1 << 26); // GNT 소프트웨어 제어
    let g = (coex_rd(b, 0x38) & !0xFF00) | 0x7700;
    coex_wr(b, 0x38, g); // 바이트1 = 0x77 : 무선 허가 고정
    b.w16(0x522, 0); // 송신 일시정지 해제
    let after = coex_rd(b, 0x38);
    dnote!(*b, "RTW.coex res=ok g38_after={:08x} r70={:08x} txpause={:04x}", after, b.r32(0x70), b.r16(0x522));
}
