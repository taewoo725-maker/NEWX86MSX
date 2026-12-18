// made in Kim.T.W. 수정일 : 2026-12-17
//! RTL8822BE 채널·안테나 경로·송신 전력·공존 설정 (리눅스 rtw88 `rtw8822b.c` 의 `rtw8822b_set_channel`·`config_trx_mode`·`phy_rfe_init`·`coex_cfg_init` 계열, 2.4/5 GHz 20 MHz 만).
//! 원본 리눅스 rtw88: Copyright(c) 2018-2019 Realtek Corporation, BSD-3-Clause 로 사용(THIRD-PARTY-NOTICES 참조).
//! 8821C 와 다른 점: RF 경로 둘(A·B), 읽기는 직접(0x2800·0x2C00 + 주소*4), 쓰기는 SIPI(0xC90·0xE90). 0xC00 줄과 0xE00 줄은 같은 배치라 둘 다 쓴다.
//! 실제 칩 시험 전 (시험 PC 에 8822BE 없음) — 값과 순서는 리눅스 그대로 옮겼다.

use crate::dnote;
use crate::rtw_chan::{coex_rd, coex_wr, set_channel_mac, txpwr_group};
use crate::rtw_io::{RFREG_MASK, RegIo, ffs};

const REG_RXPSEL: u32 = 0x0808;
const REG_TXPSEL: u32 = 0x080C;
const REG_HTSTFWT: u32 = 0x800;
const REG_RXCCAMSK: u32 = 0x814;
const REG_CCASEL: u32 = 0x082C;
const REG_PDMFTH: u32 = 0x0830;
const REG_CCA2ND: u32 = 0x0838;
const REG_L1WT: u32 = 0x83c;
const REG_MRC: u32 = 0x850;
const REG_CLKTRK: u32 = 0x0860;
const REG_ADCCLK: u32 = 0x08AC;
const REG_ADC160: u32 = 0x08C4;
const REG_CDDTXP: u32 = 0x93c;
const REG_TXPSEL1: u32 = 0x940;
const REG_ACBB0: u32 = 0x948;
const REG_ACBBRXFIR: u32 = 0x94c;
const REG_ACGG2TBL: u32 = 0x958;
const REG_ADCINI: u32 = 0xa04;
const REG_TXSF2: u32 = 0xa24;
const REG_TXSF6: u32 = 0xa28;
const REG_RXDESC: u32 = 0xa2c;
const REG_ENTXCCK: u32 = 0xa80;
const REG_CCK_CHECK: u32 = 0x0454;
const REG_AGCTR_A: u32 = 0xc08;
const REG_TXDFIR: u32 = 0xc20;
const REG_RXIGI_A: u32 = 0x0c50;
const REG_TRSW: u32 = 0xca0;
const REG_RFESEL0: u32 = 0xcb0;
const REG_RFESEL8: u32 = 0xcb4;
const REG_RFECTL: u32 = 0xcb8;
const REG_RFEINV: u32 = 0xcbc;
const REG_AGCTR_B: u32 = 0xe08;
const REG_RXIGI_B: u32 = 0x0e50;
const REG_ANTWT: u32 = 0x1904;
const RF_LUTWE: u32 = 0xef;
const RF_LUTWA: u32 = 0x33;
const RF_LUTWD1: u32 = 0x3e;
const RF_LUTWD0: u32 = 0x3f;
const RF_MALSEL: u32 = 0xbe;
const RF_LUTDBG: u32 = 0xdf;
const RF_XTALX2: u32 = 0xb8;
const MASKBYTE0: u32 = 0x0000_00ff;
const MASKBYTE1: u32 = 0x0000_ff00;
const MASKLWORD: u32 = 0x0000_ffff;
const MASKDWORD: u32 = 0xffff_ffff;
/// 안테나 경로 비트 (BB_PATH_A·B)
const PATH_A: u32 = 1;
const PATH_B: u32 = 2;

/// 채널 설정에 필요한 칩 값
#[derive(Clone, Copy, Debug, Default)]
pub struct Params {
    /// efuse 0xCA (RFE 배치: 2 = 2.4G 내장·5G 외장 FEM, 3·5 = 내장 FEM 확장)
    pub rfe: u8,
    /// 0xF0 비트 27 (2T2R)
    pub two_path: bool,
    /// 0xF0 비트 12~15 (컷 B = 1)
    pub cut: u8,
}

impl Params {
    /// 송수신 안테나 (2T2R 이면 A+B, 아니면 A)
    fn paths(&self) -> u32 {
        if self.two_path { PATH_A | PATH_B } else { PATH_A }
    }
    /// RFE 2 만 외장 FEM 쪽 설정 (`rtw8822b_rfe_info[2]` = efem), 그 밖은 내장 FEM 확장(3·5 와 같게)
    fn efem(&self) -> bool {
        self.rfe == 2
    }
}

/// RF 읽기 (직접 접근, 경로 0 = A · 1 = B)
pub fn rf_read<B: RegIo>(b: &mut B, path: u32, addr: u32, mask: u32) -> u32 {
    let base = if path == 0 { 0x2800 } else { 0x2C00 };
    b.get32(base + ((addr & 0xff) << 2), mask & RFREG_MASK)
}

/// RF 쓰기 (리눅스 `rtw_phy_write_rf_reg_sipi`: 일부 비트면 읽어 합친 뒤 0xC90·0xE90 으로)
pub fn rf_write<B: RegIo>(b: &mut B, path: u32, addr: u32, mask: u32, data: u32) {
    let addr = addr & 0xff;
    let mask = mask & RFREG_MASK;
    let mut data = data;
    if mask != RFREG_MASK {
        let o = rf_read(b, path, addr, RFREG_MASK);
        data = (o & !mask) | (data << ffs(mask));
    }
    b.w32(if path == 0 { 0xC90 } else { 0xE90 }, ((addr << 20) | (data & 0xfffff)) & 0x0fff_ffff);
    b.delay_us(13);
}

/// `rtw_write32s_mask`: 0xC00 줄과 0xE00 줄(경로 B) 둘 다
fn w32s<B: RegIo>(b: &mut B, addr: u32, mask: u32, data: u32) {
    b.mask32(addr, mask, data);
    b.mask32(addr + 0x200, mask, data);
}

/// `rtw8822b_phy_set_param` 앞부분: BB·RF 켜기, RX_PSEL_RST 해제
pub fn phy_pre<B: RegIo>(b: &mut B) {
    b.set8(0x02, 3); // SYS_FUNC_EN: BB_RSTB | BB_GLB_RST
    b.set8(0x1F, 7); // RF_CTRL: RF_EN | RF_RSTB | RF_SDM_RSTB
    b.set32(0xEC, 0x0700_0000); // WLRF1: BBRF_EN
    b.clr32(REG_RXPSEL, 3 << 28);
}

/// `rtw8822b_phy_set_param` 뒷부분: 수정 발진기 용량, RX_PSEL 복구, 안테나 경로, RFE 핀
pub fn phy_post<B: RegIo>(b: &mut B, xtal: u8, p: &Params) {
    let cap = u32::from(xtal & 0x3F);
    b.mask32(0x24, 0x7e00_0000, cap);
    b.mask32(0x28, 0x7e, cap);
    b.set32(REG_RXPSEL, 3 << 28);
    config_trx_mode(b, p);
    rfe_init(b);
}

/// `rtw8822b_phy_rfe_init`: 칩 위 핀 묶음·RFE 신호 방향
fn rfe_init<B: RegIo>(b: &mut B) {
    b.mask32(0x64, (1 << 29) | (1 << 28), 0x3);
    b.mask32(0x4c, (1 << 26) | (1 << 25), 0x0);
    b.mask32(0x40, 1 << 2, 0x1);
    b.mask32(0x1990, 0x3f, 0x30);
    b.mask32(0x1990, (1 << 11) | (1 << 10), 0x3);
    b.mask32(0x974, 0x3f, 0x3f);
    b.mask32(0x974, (1 << 11) | (1 << 10), 0x3);
}

/// `rtw8822b_config_trx_mode` (is_tx2_path = false): 송수신 경로 선택 + RF 모드 표 한 줄 + IGI 흔들기·CCA·RFE
pub fn config_trx_mode<B: RegIo>(b: &mut B, p: &Params) {
    let (tx, rx) = (p.paths(), p.paths());
    b.mask32(REG_AGCTR_A, MASKLWORD, if (tx | rx) & PATH_A != 0 { 0x3231 } else { 0x1111 });
    b.mask32(REG_AGCTR_B, MASKLWORD, if (tx | rx) & PATH_B != 0 { 0x3231 } else { 0x1111 });
    b.mask32(REG_CDDTXP, (1 << 19) | (1 << 18), 0x3);
    b.mask32(REG_TXPSEL, (1 << 29) | (1 << 28), 0x1);
    b.mask32(REG_TXPSEL, 1 << 30, 0x1);
    if tx & PATH_A != 0 {
        b.mask32(REG_CDDTXP, 0xfff0_0000, 0x001);
        b.mask32(REG_ADCINI, 0xf000_0000, 0x8);
    } else if tx & PATH_B != 0 {
        b.mask32(REG_CDDTXP, 0xfff0_0000, 0x002);
        b.mask32(REG_ADCINI, 0xf000_0000, 0x4);
    }
    let one_tx = tx == PATH_A || tx == PATH_B;
    b.mask32(REG_TXPSEL1, 0xfff0, if one_tx { 0x01 } else { 0x43 });
    b.mask32(REG_TXPSEL, MASKBYTE0, (tx << 4) | tx);
    b.mask32(REG_RXDESC, 1 << 22, 0x0);
    b.mask32(REG_RXDESC, 1 << 18, 0x0);
    if rx & PATH_A != 0 {
        b.mask32(REG_ADCINI, 0x0f00_0000, 0x0);
    } else if rx & PATH_B != 0 {
        b.mask32(REG_ADCINI, 0x0f00_0000, 0x5);
    }
    b.mask32(REG_RXPSEL, MASKBYTE0, (rx << 4) | rx);
    let v = if rx == PATH_A || rx == PATH_B { 0 } else { 1 };
    b.mask32(REG_ANTWT, 1 << 16, v);
    b.mask32(REG_HTSTFWT, 1 << 28, v);
    b.mask32(REG_MRC, 1 << 23, v);
    // RF 모드 표 쓰기 준비가 될 때까지 (리눅스 100 번)
    let mut ok = false;
    for _ in 0..100 {
        rf_write(b, 0, RF_LUTWE, RFREG_MASK, 0x80000);
        rf_write(b, 0, RF_LUTWA, RFREG_MASK, 0x00001);
        b.delay_us(2);
        if rf_read(b, 0, 0x33, RFREG_MASK) == 0x00001 {
            ok = true;
            break;
        }
    }
    if !ok {
        dnote!(*b, "RTW.trxmode res=fail chip=8822B why=rf_lut");
        return;
    }
    rf_write(b, 0, RF_LUTWE, RFREG_MASK, 0x80000);
    rf_write(b, 0, RF_LUTWA, RFREG_MASK, 0x00001);
    rf_write(b, 0, RF_LUTWD1, RFREG_MASK, 0x00034);
    rf_write(b, 0, RF_LUTWD0, RFREG_MASK, 0x4080c);
    rf_write(b, 0, RF_LUTWE, RFREG_MASK, 0x00000);
    rf_write(b, 0, RF_LUTWE, RFREG_MASK, 0x00000);
    toggle_igi(b, rx);
    set_channel_cca(b, 1, p);
    set_channel_rfe(b, 1, p); // 리눅스는 현재 채널(처음엔 0 = 5G 쪽 갈래) — 곧 채널 설정이 다시 쓴다
}

/// CCA 값 표 [82C, 830, 838] × [1R 2G, 2R 2G, 1R 5G, 2R 5G]
const CCA_IFEM: [[u32; 4]; 3] = [[0x75C97010, 0x75C97010, 0x75C97010, 0x75C97010], [0x79a0eaaa, 0x79A0EAAC, 0x79a0eaaa, 0x79a0eaaa], [0x87765541, 0x87746341, 0x87765541, 0x87746341]];
const CCA_EFEM: [[u32; 4]; 3] = [[0x75B86010, 0x75B76010, 0x75B86010, 0x75B76010], [0x79A0EAA8, 0x79A0EAAC, 0x79A0EAA8, 0x79a0eaaa], [0x87766451, 0x87766431, 0x87766451, 0x87766431]];
const CCA_IFEM_EXT: [[u32; 4]; 3] = [[0x75da8010, 0x75da8010, 0x75da8010, 0x75da8010], [0x79a0eaaa, 0x97A0EAAC, 0x79a0eaaa, 0x79a0eaaa], [0x87765541, 0x86666341, 0x87765561, 0x86666361]];

/// `rtw8822b_set_channel_cca` (20 MHz)
fn set_channel_cca<B: RegIo>(b: &mut B, ch: u8, p: &Params) {
    let g2 = ch <= 14;
    let one_rx = !p.two_path;
    let col = match (g2, one_rx) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    };
    let t = if !p.efem() {
        &CCA_IFEM_EXT
    } else if g2 {
        &CCA_IFEM
    } else {
        &CCA_EFEM
    };
    let (r82c, mut r830, r838) = (t[0][col], t[1][col], t[2][col]);
    let ifem_cca = !p.efem() || g2;
    if ifem_cca && p.rfe == 5 && col == 3 {
        r830 = 0x79a0ea28; // 20 MHz 에서 남는 조건은 RFE 5 · 2R 5G 하나
    }
    b.mask32(REG_CCASEL, MASKDWORD, r82c);
    b.mask32(REG_PDMFTH, MASKDWORD, r830);
    b.mask32(REG_CCA2ND, MASKDWORD, r838);
    if !ifem_cca && p.cut != 1 {
        b.mask32(REG_L1WT, MASKDWORD, 0x9194b2b9); // 외장 FEM, 컷 B 아님
    }
    if (52..=64).contains(&ch) || (100..=144).contains(&ch) {
        // IS_CH_5G_BAND_MID: 20 MHz
        b.mask32(REG_CCA2ND, 0xf0, 0x4);
    }
}

/// `rtw8822b_set_channel_rfe_efem` / `_ifem`: RFE 핀 신호원·반전·송수신 스위치
fn set_channel_rfe<B: RegIo>(b: &mut B, ch: u8, p: &Params) {
    let g2 = ch <= 14;
    if p.efem() {
        if g2 {
            w32s(b, REG_RFESEL0, 0xffffff, 0x705770);
            w32s(b, REG_RFESEL8, MASKBYTE1, 0x57);
            w32s(b, REG_RFECTL, 1 << 4, 0);
        } else {
            w32s(b, REG_RFESEL0, 0xffffff, 0x177517);
            w32s(b, REG_RFESEL8, MASKBYTE1, 0x75);
            w32s(b, REG_RFECTL, 1 << 5, 0);
        }
    } else if g2 {
        w32s(b, REG_RFESEL0, 0xffffff, 0x745774);
        w32s(b, REG_RFESEL8, MASKBYTE1, 0x57);
    } else {
        w32s(b, REG_RFESEL0, 0xffffff, 0x477547);
        w32s(b, REG_RFESEL8, MASKBYTE1, 0x75);
    }
    w32s(b, REG_RFEINV, (1 << 11) | (1 << 10) | 0x3f, 0x0);
    // 송수신 경로가 같으므로 (A+B 또는 A)
    let trsw = if !p.efem() && !g2 {
        0xa5a5
    } else if p.two_path {
        0xa501
    } else {
        0xa500
    };
    w32s(b, REG_TRSW, MASKLWORD, trsw);
}

/// `rtw8822b_toggle_igi`: IGI 를 2 내렸다 올려 AGC 를 다시 잡고, 수신 경로를 다시 고른다
fn toggle_igi<B: RegIo>(b: &mut B, rx: u32) {
    let igi = b.get32(REG_RXIGI_A, 0x7f);
    b.mask32(REG_RXIGI_A, 0x7f, igi.wrapping_sub(2));
    b.mask32(REG_RXIGI_A, 0x7f, igi);
    b.mask32(REG_RXIGI_B, 0x7f, igi.wrapping_sub(2));
    b.mask32(REG_RXIGI_B, 0x7f, igi);
    b.mask32(REG_RXPSEL, MASKBYTE0, 0x0);
    b.mask32(REG_RXPSEL, MASKBYTE0, rx | (rx << 4));
}

/// 5 GHz RF 0xBE 값 (리눅스 low/middle/high_band)
const LOW_BAND: [u8; 15] = [0x7, 0x6, 0x6, 0x5, 0x0, 0x0, 0x7, 0xff, 0x6, 0x5, 0x0, 0x0, 0x7, 0x6, 0x6];
const MIDDLE_BAND: [u8; 23] = [0x6, 0x5, 0x0, 0x0, 0x7, 0x6, 0x6, 0xff, 0x0, 0x0, 0x7, 0x6, 0x6, 0x5, 0x0, 0xff, 0x7, 0x6, 0x6, 0x5, 0x0, 0x0, 0x7];
const HIGH_BAND: [u8; 15] = [0x5, 0x5, 0x0, 0x7, 0x7, 0x6, 0x5, 0xff, 0x0, 0x7, 0x7, 0x6, 0x5, 0x5, 0x0];

/// `rtw8822b_set_channel_rf` (20 MHz)
fn set_channel_rf<B: RegIo>(b: &mut B, ch: u8, p: &Params) {
    let mut rf18 = rf_read(b, 0, 0x18, RFREG_MASK);
    rf18 &= !(((1 << 16) | (1 << 9) | (1 << 8)) | 0xff | ((1 << 18) | (1 << 17)) | ((1 << 11) | (1 << 10)));
    if ch > 14 {
        rf18 |= (1 << 16) | (1 << 8);
    }
    rf18 |= u32::from(ch);
    if ch > 144 {
        rf18 |= 1 << 18;
    } else if ch >= 80 {
        rf18 |= 1 << 17;
    }
    rf18 |= (1 << 11) | (1 << 10); // 20 MHz
    let c = usize::from(ch);
    let be = if ch <= 14 {
        0
    } else if (36..=64).contains(&ch) {
        LOW_BAND[(c - 36) >> 1]
    } else if (100..=144).contains(&ch) {
        MIDDLE_BAND[(c - 100) >> 1]
    } else if (149..=177).contains(&ch) {
        HIGH_BAND[(c - 149) >> 1]
    } else {
        return;
    };
    rf_write(b, 0, RF_MALSEL, (1 << 17) | (1 << 16) | (1 << 15), u32::from(be));
    rf_write(b, 0, RF_LUTDBG, 1 << 18, u32::from(ch == 144));
    rf_write(b, 0, 0x18, RFREG_MASK, rf18);
    if p.two_path {
        rf_write(b, 1, 0x18, RFREG_MASK, rf18);
    }
    rf_write(b, 0, RF_XTALX2, 1 << 19, 0);
    rf_write(b, 0, RF_XTALX2, 1 << 19, 1);
}

/// `rtw8822b_set_channel_bb` (20 MHz)
fn set_channel_bb<B: RegIo>(b: &mut B, ch: u8) {
    if ch <= 14 {
        b.mask32(REG_RXPSEL, 1 << 28, 0x1);
        b.mask32(REG_CCK_CHECK, 1 << 7, 0x0);
        b.mask32(REG_ENTXCCK, 1 << 18, 0x0);
        b.mask32(REG_RXCCAMSK, 0x0000_FC00, 15);
        b.mask32(REG_ACGG2TBL, 0x1f, 0x0);
        b.mask32(REG_CLKTRK, 0x1ffe_0000, 0x96a);
        if ch == 14 {
            b.mask32(REG_TXSF2, MASKDWORD, 0x0000_6577);
            b.mask32(REG_TXSF6, MASKLWORD, 0x0000);
        } else {
            b.mask32(REG_TXSF2, MASKDWORD, 0x384f_6577);
            b.mask32(REG_TXSF6, MASKLWORD, 0x1525);
        }
        b.mask32(REG_RFEINV, 0x300, 0x2);
    } else if ch > 35 {
        b.mask32(REG_ENTXCCK, 1 << 18, 0x1);
        b.mask32(REG_CCK_CHECK, 1 << 7, 0x1);
        b.mask32(REG_RXPSEL, 1 << 28, 0x0);
        b.mask32(REG_RXCCAMSK, 0x0000_FC00, 34);
        if (36..=64).contains(&ch) {
            b.mask32(REG_ACGG2TBL, 0x1f, 0x1);
        } else if (100..=144).contains(&ch) {
            b.mask32(REG_ACGG2TBL, 0x1f, 0x2);
        } else if ch >= 149 {
            b.mask32(REG_ACGG2TBL, 0x1f, 0x3);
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
        b.mask32(0xcbc, 0x300, 0x1);
    }
    // 20 MHz
    let v = b.get32(REG_ADCCLK, MASKDWORD) & 0xFFCF_FC00; // | RTW_CHANNEL_WIDTH_20 (= 0)
    b.mask32(REG_ADCCLK, MASKDWORD, v);
    b.mask32(REG_ADC160, 1 << 30, 0x1);
}

/// `rtw8822b_set_channel_rxdfir` (20 MHz)
fn set_channel_rxdfir<B: RegIo>(b: &mut B) {
    b.mask32(REG_ACBB0, (1 << 29) | (1 << 28), 0x2);
    b.mask32(REG_ACBBRXFIR, (1 << 29) | (1 << 28), 0x2);
    w32s(b, REG_TXDFIR, 1 << 31, 0x1);
}

/// `rtw8822b_set_channel` (20 MHz): BB → MAC → RF → RX DFIR → IGI → CCA → RFE
pub fn set_channel<B: RegIo>(b: &mut B, ch: u8, p: &Params) {
    set_channel_bb(b, ch);
    set_channel_mac(b, ch);
    set_channel_rf(b, ch, p);
    set_channel_rxdfir(b);
    toggle_igi(b, p.paths());
    set_channel_cca(b, ch, p);
    set_channel_rfe(b, ch, p);
}

/// 송신 전력: efuse 그룹 기준값에서 4(=1dB) 낮춘 한 값을 경로마다 모든 속도에 쓴다 (8821C 와 같은 단순한 방식, 2.4GHz 만 의미 있음). 돌려줌: 경로 A (cck, ofdm)
pub fn txpwr<B: RegIo>(b: &mut B, ef: &[u8], ch: u8, p: &Params) -> (u32, u32) {
    let g = txpwr_group(ch);
    let mut first = (0, 0);
    let paths = if p.two_path { 2 } else { 1 };
    for path in 0..paths {
        let base = 0x10 + 42 * path; // efuse txpwr_idx_table[path] (42 바이트씩)
        let mut c = u32::from(ef[base + g]);
        let mut o = u32::from(ef[base + 6 + g.min(4)]);
        if ch > 14 || c > 0x3F {
            c = 0x24; // 8822B 최대 전력 지수 0x3F
        }
        if ch > 14 || o > 0x3F {
            o = 0x24;
        }
        let (c, o) = (c.saturating_sub(4), o.saturating_sub(4));
        let reg = if path == 0 { 0x1D00 } else { 0x1D80 };
        b.w32(reg, c * 0x0101_0101);
        let mut off = 4;
        while off <= 0x3C {
            b.w32(reg + off, o * 0x0101_0101); // OFDM · HT 1/2SS · VHT 1/2SS
            off += 4;
        }
        if path == 0 {
            first = (c, o);
        }
    }
    first
}

/// 공존: `rtw8822b_coex_cfg_init` + `coex_cfg_rfe_type`(스위치 버퍼·LTE 끔) + 무선 전용(`COEX_SET_ANT_WONLY`: GNT 고정, 경로 제어권 무선, BB 스위치를 2.4G 무선 쪽으로) + 무선 전용 공존 표 + 송신 일시정지 해제
pub fn coex<B: RegIo>(b: &mut B, rfe: u8) {
    // rtw8822b_coex_cfg_init
    b.set8(0x0550, 1 << 3); // BCN_CTRL: TBTT 인터럽트
    b.mask8(0x0790, 0x3F, 0x5); // BT 보고 주기
    b.w8(0x0778, 1); // BT 통계
    b.set32(0x0040, 1 << 5); // PTA (BT 쪽 3선)
    b.set32(0x0040, 1 << 9);
    b.set8(0x04C6, 1 << 4); // PTA_WL_TX_EN
    b.clr8(0x04C6, 1 << 5); // EDCCA 끔
    b.set16(0x0762, 1 << 12); // GNT_BT 극성
    // rtw8822b_coex_cfg_rfe_type: 외부 스위치 버퍼, LTE 공존 끔
    b.w8(0x0974, 0xff);
    b.mask8(0x1991, 0x3, 0x0);
    b.mask8(0x0cbe, 1 << 3, 0x0);
    let v = coex_rd(b, 0x38) & !(1 << 7);
    coex_wr(b, 0x38, v);
    let v = (coex_rd(b, 0xa0) & !0xFFFF) | 0xFFFF;
    coex_wr(b, 0xa0, v);
    let v = (coex_rd(b, 0xa4) & !0xFFFF) | 0xFFFF;
    coex_wr(b, 0xa4, v);
    // 무선 전용: GNT_BT 낮춤·GNT_WL 높임 고정, 경로 제어권 = 무선
    let g = (coex_rd(b, 0x38) & !0xFF00) | 0x7700;
    coex_wr(b, 0x38, g);
    b.set32(0x70, 1 << 26);
    // rtw8822b_coex_cfg_ant_switch(BBSW, WLG): DPDT 는 RFE 8·9 핀, 극성 반전 없음 → 2
    b.clr32(0x004C, 1 << 23);
    b.set32(0x004C, 1 << 24);
    b.mask8(0x0cb4, 0xFF, 0x77);
    b.mask8(0x0cbd, 0x3, 0x2);
    b.w32(0x6C0, 0x5555_5555);
    b.w32(0x6C4, 0x5555_5555);
    b.w32(0x6C8, 0xf0ff_ffff);
    b.w16(0x522, 0); // 송신 일시정지 해제
    let after = coex_rd(b, 0x38);
    dnote!(*b, "RTW.coex res=ok chip=8822B rfe={:02x} g38={:08x} led={:08x} rfe8={:08x} r70={:08x} txpause={:04x}", rfe, after, b.r32(0x4C), b.r32(0xCB4), b.r32(0x70), b.r16(0x522));
}
