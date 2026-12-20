// made in Kim.T.W. 수정일 : 2026-12-19
//! 펌웨어에 보내는 H2C 명령 (3단계): 접속할 때 필요한 것만 — 기본 CMAC 표, 역할(role) 만들기, 결합 정보(join), 주소 CAM(+BSSID CAM).
//! 원본: 리눅스 rtw89 `fw.c`(`rtw89_h2c_pkt_set_hdr`·`rtw89_fw_h2c_default_cmac_tbl`·`role_maintain`·`join_info`·`cam`), `cam.c`(`rtw89_cam_fill_addr_cam_info`·`fill_bssid_cam_info`),
//! `fw.h` 의 `SET_CMC_TBL_*`. Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 칸 위치·값만 새로 써서 옮겼다.
//!
//! 하지 않은 것: `assoc_cmac_tbl`(속도 표·HT/VHT/HE 능력 — 우리는 고정 속도로 보내므로 쓰지 않음), `set_edca`(칩 기본 EDCA 로 둠), 보안 CAM(암호는 소프트웨어 CCMP), `ba_cam`.
//! **실기 증명 없음**: 펌웨어가 이 명령을 받아들이는지는 칩이 있어야만 안다.

use crate::io::ffs;
use crate::regs::*;

/// 가장 큰 H2C 몸통 (주소 CAM 15 칸 = 60 바이트)
pub const H2C_MAX: usize = 68;

/// 필드를 넣는다 (`le32_encode_bits`)
#[inline]
fn enc(v: u32, mask: u32) -> u32 {
    (v << ffs(mask)) & mask
}

/// `rtw89_h2c_pkt_set_hdr`: H2C 머리 8 바이트. AX 는 `seq.is_multiple_of(4)` 이면 받음 확인(rack)을 강제한다.
pub fn pkt_hdr(seq: u8, class: u32, func: u32, len: u32) -> [u8; 8] {
    let rack = seq.is_multiple_of(4);
    let h0 = enc(FWCMD_TYPE_H2C, H2C_HDR_DEL_TYPE) | enc(H2C_CAT_MAC, H2C_HDR_CAT) | enc(class, H2C_HDR_CLASS) | enc(func, H2C_HDR_FUNC) | enc(u32::from(seq), H2C_HDR_H2C_SEQ);
    let h1 = enc(len + H2C_HEADER_LEN, H2C_HDR_TOTAL_LEN) | if rack { H2C_HDR_REC_ACK } else { 0 };
    let mut o = [0u8; 8];
    o[0..4].copy_from_slice(&h0.to_le_bytes());
    o[4..8].copy_from_slice(&h1.to_le_bytes());
    o
}

/// 몸통 하나 (길이와 내용)
pub struct Body {
    pub buf: [u8; H2C_MAX],
    pub len: usize,
    pub class: u32,
    pub func: u32,
}

impl Body {
    fn new(len: usize, class: u32, func: u32) -> Self {
        Self { buf: [0; H2C_MAX], len, class, func }
    }
    fn put(&mut self, dword: usize, v: u32) {
        let o = dword * 4;
        let old = u32::from_le_bytes([self.buf[o], self.buf[o + 1], self.buf[o + 2], self.buf[o + 3]]);
        self.buf[o..o + 4].copy_from_slice(&(old | v).to_le_bytes());
    }
    /// `le32p_replace_bits`: 칸 안의 값을 바꿔 쓴다
    fn set(&mut self, dword: usize, v: u32, mask: u32) {
        let o = dword * 4;
        let old = u32::from_le_bytes([self.buf[o], self.buf[o + 1], self.buf[o + 2], self.buf[o + 3]]);
        self.buf[o..o + 4].copy_from_slice(&((old & !mask) | enc(v, mask)).to_le_bytes());
    }
    pub fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

/// 이 블록이 쓰는 역할 값 (리눅스 `rtw89_vif_link` 의 station 기본값)
pub const MACID: u32 = 0;
const PORT: u32 = 0;
const SELF_ROLE_CLIENT: u32 = 0;

/// `rtw89_fw_h2c_default_cmac_tbl` (H2C_CMC_TBL_LEN = 68): `h2c_cctl_func_id == H2C_FUNC_MAC_CCTLINFO_UD` 인 칩 쪽
pub fn default_cmac_tbl(mgq_rpt: bool) -> Body {
    let mut b = Body::new(68, H2C_CL_MAC_FR_EXCHG, H2C_FUNC_MAC_CCTLINFO_UD);
    b.set(0, MACID, 0x7F); // SET_CTRL_INFO_MACID
    b.set(0, 1, 1 << 7); // SET_CTRL_INFO_OPERATION
    // SET_CMC_TBL_TXPWR_MODE(0): 값 칸(5)·가림 칸(13)
    b.set(5, 0, 0x7 << 9);
    b.set(13, 0x7, 0x7 << 9);
    // __rtw89_fw_h2c_set_tx_path: 두 경로 모두 (RF_AB = 3), PATH_MAP_B = 1
    b.set(6, 3, 0xF << 16);
    b.set(14, 0xF, 0xF << 16);
    b.set(6, 0, 3 << 20);
    b.set(14, 3, 3 << 20);
    b.set(6, 1, 3 << 22);
    b.set(14, 3, 3 << 22);
    b.set(6, 0, 3 << 24);
    b.set(14, 3, 3 << 24);
    b.set(6, 0, 3 << 26);
    b.set(14, 3, 3 << 26);
    // 안테나 선택 A~D = 0
    for bit in 28..32 {
        b.set(6, 0, 1 << bit);
        b.set(14, 1, 1 << bit);
    }
    // MGQ_RPT_EN
    b.set(1, u32::from(mgq_rpt), 1 << 21);
    b.set(9, 1, 1 << 21);
    // DOPPLER_CTRL(0), TXPWR_TOLERENCE(0)
    b.set(7, 0, 3 << 18);
    b.set(15, 3, 3 << 18);
    b.set(7, 0, 0xF << 24);
    b.set(15, 0xF, 0xF << 24);
    b
}

/// `rtw89_fw_h2c_role_maintain` (역할 만들기 `upd_mode` = 0 CREATE, 3 INFO_CHANGE, 4 CON_DISCONN)
pub fn role_maintain(upd_mode: u32) -> Body {
    let mut b = Body::new(4, H2C_CL_MAC_MEDIA_RPT, H2C_FUNC_MAC_FWROLE_MAINTAIN);
    b.put(
        0,
        enc(MACID, RTW89_H2C_ROLE_MAINTAIN_W0_MACID)
            | enc(SELF_ROLE_CLIENT, RTW89_H2C_ROLE_MAINTAIN_W0_SELF_ROLE)
            | enc(upd_mode, RTW89_H2C_ROLE_MAINTAIN_W0_UPD_MODE)
            | enc(RTW89_WIFI_ROLE_STATION, RTW89_H2C_ROLE_MAINTAIN_W0_WIFI_ROLE)
            | enc(0, RTW89_H2C_ROLE_MAINTAIN_W0_BAND)
            | enc(PORT, RTW89_H2C_ROLE_MAINTAIN_W0_PORT),
    );
    b
}

/// `rtw89_fw_h2c_join_info` (`dis_conn` = 끊기, `net_type`: 0 NO_LINK, 2 INFRA)
pub fn join_info(dis_conn: bool, net_type: u32) -> Body {
    let mut b = Body::new(4, H2C_CL_MAC_MEDIA_RPT, H2C_FUNC_MAC_JOININFO);
    b.put(
        0,
        enc(MACID, RTW89_H2C_JOININFO_W0_MACID)
            | enc(u32::from(dis_conn), RTW89_H2C_JOININFO_W0_OP)
            | enc(0, RTW89_H2C_JOININFO_W0_BAND)
            | enc(0, RTW89_H2C_JOININFO_W0_WMM)
            | enc(0, RTW89_H2C_JOININFO_W0_TGR)
            | enc(PORT, RTW89_H2C_JOININFO_W0_PORT_ID)
            | enc(net_type, RTW89_H2C_JOININFO_W0_NET_TYPE)
            | enc(RTW89_WIFI_ROLE_STATION, RTW89_H2C_JOININFO_W0_WIFI_ROLE)
            | enc(SELF_ROLE_CLIENT, RTW89_H2C_JOININFO_W0_SELF_ROLE),
    );
    b
}

/// `rtw89_cam_addr_hash`: 주소 `start` 번째 바이트부터 XOR
fn addr_hash(start: usize, a: &[u8; 6]) -> u32 {
    a[start..].iter().fold(0u32, |h, &x| h ^ u32::from(x))
}

/// `rtw89_fw_h2c_cam` (주소 CAM 15 칸, 버전 0): `sma` = 내 주소(또는 스캔 때 임시 주소), `tma` = BSSID, `aid` = 결합 번호, `net_type`
pub fn addr_cam(sma: &[u8; 6], tma: &[u8; 6], aid: u32, net_type: u32) -> Body {
    let mut b = Body::new(60, H2C_CL_MAC_ADDR_CAM_UPDATE, H2C_FUNC_MAC_ADDR_CAM_UPD);
    // addr cam: 번호 0, 오프셋 0, 길이 ADDR_CAM_ENT_SIZE(0x40), 유효
    b.put(1, enc(0, ADDR_CAM_W1_IDX) | enc(0, ADDR_CAM_W1_OFFSET) | enc(ADDR_CAM_ENT_SIZE, ADDR_CAM_W1_LEN));
    b.put(
        2,
        enc(1, ADDR_CAM_W2_VALID)
            | enc(net_type, ADDR_CAM_W2_NET_TYPE)
            | enc(0, ADDR_CAM_W2_BCN_HIT_COND)
            | enc(0, ADDR_CAM_W2_HIT_RULE)
            | enc(0, ADDR_CAM_W2_BB_SEL)
            | enc(0, ADDR_CAM_W2_ADDR_MASK)
            | enc(RTW89_NO_MSK, ADDR_CAM_W2_MASK_SEL)
            | enc(addr_hash(0, sma), ADDR_CAM_W2_SMA_HASH)
            | enc(addr_hash(0, tma), ADDR_CAM_W2_TMA_HASH),
    );
    b.put(3, enc(0, ADDR_CAM_W3_BSSID_CAM_IDX));
    b.put(4, enc(u32::from(sma[0]), ADDR_CAM_W4_SMA0) | enc(u32::from(sma[1]), ADDR_CAM_W4_SMA1) | enc(u32::from(sma[2]), ADDR_CAM_W4_SMA2) | enc(u32::from(sma[3]), ADDR_CAM_W4_SMA3));
    b.put(5, enc(u32::from(sma[4]), ADDR_CAM_W5_SMA4) | enc(u32::from(sma[5]), ADDR_CAM_W5_SMA5) | enc(u32::from(tma[0]), ADDR_CAM_W5_TMA0) | enc(u32::from(tma[1]), ADDR_CAM_W5_TMA1));
    b.put(6, enc(u32::from(tma[2]), ADDR_CAM_W6_TMA2) | enc(u32::from(tma[3]), ADDR_CAM_W6_TMA3) | enc(u32::from(tma[4]), ADDR_CAM_W6_TMA4) | enc(u32::from(tma[5]), ADDR_CAM_W6_TMA5));
    b.put(8, enc(PORT, ADDR_CAM_W8_PORT_INT) | enc(PORT, ADDR_CAM_W8_TSF_SYNC) | enc(0, ADDR_CAM_W8_TF_TRS) | enc(0, ADDR_CAM_W8_LSIG_TXOP) | enc(MACID, ADDR_CAM_W8_MACID));
    if net_type == RTW89_NET_TYPE_INFRA {
        b.put(9, enc(aid & 0xFFF, ADDR_CAM_W9_AID12));
    }
    // 보안 항목 없음 (SEC_ENT_VALID = 0 — 암호는 소프트웨어)
    // BSSID CAM: 번호 0, 오프셋 0, 길이 BSSID_CAM_ENT_SIZE(8), 유효, 6 바이트 모두 비교
    b.put(12, enc(0, ADDR_CAM_W12_BSSID_IDX) | enc(0, ADDR_CAM_W12_BSSID_OFFSET) | enc(BSSID_CAM_ENT_SIZE, ADDR_CAM_W12_BSSID_LEN));
    b.put(
        13,
        enc(1, ADDR_CAM_W13_BSSID_VALID)
            | enc(RTW89_BSSID_MATCH_ALL, ADDR_CAM_W13_BSSID_MASK)
            | enc(0, ADDR_CAM_W13_BSSID_BB_SEL)
            | enc(0, ADDR_CAM_W13_BSSID_BSS_COLOR)
            | enc(u32::from(tma[0]), ADDR_CAM_W13_BSSID_BSSID0)
            | enc(u32::from(tma[1]), ADDR_CAM_W13_BSSID_BSSID1),
    );
    b.put(14, enc(u32::from(tma[2]), ADDR_CAM_W14_BSSID_BSSID2) | enc(u32::from(tma[3]), ADDR_CAM_W14_BSSID_BSSID3) | enc(u32::from(tma[4]), ADDR_CAM_W14_BSSID_BSSID4) | enc(u32::from(tma[5]), ADDR_CAM_W14_BSSID_BSSID5));
    b
}
