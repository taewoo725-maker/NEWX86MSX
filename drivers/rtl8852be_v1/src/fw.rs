// made in Kim.T.W. 수정일 : 2026-12-19
//! 펌웨어 파일 읽기 (리눅스 `fw.c`: `rtw89_mfw_recognize`, `rtw89_fw_hdr_parser_v0`, `__parse_security_section`, `__rtw89_fw_download_tweak_hdr_v0`).
//! linux-firmware 의 `rtw89/rtw8852b_fw-N.bin` 은 "묶음"(맨 앞 0xFF) 이다: 칩 판(cv)·종류별 펌웨어 여러 개. 그중 종류(NORMAL_CE → NORMAL 순)와 `cv <= 칩 cv` 중 가장 큰 것을 고른다.
//! 원본: Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽).
//! 1단계 제한: 머리 판 0 만, **보안 부팅(secure boot) 칩은 아직 못 올린다** (키 조각 끼우기를 안 옮김 → `FwErr::SecureBoot`).

/// 묶음 머리 표지
const MFW_SIG: u8 = 0xFF;
/// 펌웨어 종류 (`enum rtw89_fw_type`)
pub const TYPE_NORMAL: u8 = 1;
pub const TYPE_NORMAL_CE: u8 = 5;
/// 구역 최대 수 (`FWDL_SECTION_MAX_NUM`)
pub const SEC_MAX: usize = 10;
/// 구역 끝에 붙는 검사합 길이 (`FWDL_SECTION_CHKSUM_LEN`)
const SEC_CHKSUM_LEN: u32 = 8;
/// 보안 구역 종류 (`FWDL_SECURITY_SECTION_TYPE`)
const SEC_TYPE_SECURITY: u32 = 9;
/// 한 꾸러미에 싣는 크기 (`FWDL_SECTION_PER_PKT_LEN`, AX 칩)
pub const PART_SIZE: u32 = 2020;
const MSS_SIG: [u8; 8] = [0x4D, 0x53, 0x53, 0x4B, 0x50, 0x4F, 0x4F, 0x4C];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FwErr {
    /// 파일이 너무 짧거나 모양이 깨짐
    Bad,
    /// 맞는 칩 판·종류의 펌웨어가 없음
    NoSuit,
    /// 머리 판이 0 이 아님 (1단계는 판 0 만)
    HdrVer(u8),
    /// 구역 수가 이상함
    SecNum,
    /// 구역 크기 합이 파일과 안 맞음
    Size,
    /// 보안 부팅 칩 (아직 못 올림)
    SecureBoot,
}

fn le32(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}
fn le16(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?))
}

/// 묶음에서 `ty` 종류 중 `cv` 이하에서 가장 높은 판을 고른다 (`rtw89_mfw_recognize`). 묶음이 아니면(0xFF 로 시작 안 함) 옛 판으로 보고 파일 전체(NORMAL 만).
pub fn mfw_select(file: &[u8], ty: u8, cv: u8) -> Result<&[u8], FwErr> {
    if file.first() != Some(&MFW_SIG) {
        return if ty == TYPE_NORMAL { Ok(file) } else { Err(FwErr::NoSuit) };
    }
    let nr = *file.get(1).ok_or(FwErr::Bad)? as usize;
    if nr == 0 || 16 + nr * 16 > file.len() {
        return Err(FwErr::Bad);
    }
    let mut best: Option<(u8, usize)> = None;
    for i in 0..nr {
        let o = 16 + i * 16;
        let (icv, ity, mp) = (file[o], file[o + 1], file[o + 2]);
        if ity != ty || icv > cv || mp != 0 {
            continue;
        }
        if best.is_none_or(|(c, _)| c < icv) {
            best = Some((icv, o));
        }
    }
    let (_, o) = best.ok_or(FwErr::NoSuit)?;
    let shift = le32(file, o + 4).ok_or(FwErr::Bad)? as usize;
    let size = le32(file, o + 8).ok_or(FwErr::Bad)? as usize;
    file.get(shift..shift.checked_add(size).ok_or(FwErr::Bad)?).ok_or(FwErr::Bad)
}

/// 구역 하나 (파일 안 위치는 `suit` 맨 앞 기준)
#[derive(Clone, Copy, Default, Debug)]
pub struct Section {
    pub ty: u32,
    pub off: u32,
    /// 검사합 포함 길이
    pub len: u32,
    pub dladdr: u32,
    pub ignore: bool,
    pub len_override: u32,
}

/// 펌웨어 머리를 읽은 결과 (`struct rtw89_fw_bin_info` 의 쓰는 칸)
#[derive(Clone, Copy, Debug)]
pub struct FwInfo {
    pub section_num: usize,
    pub hdr_len: u32,
    pub dynamic_hdr_len: u32,
    pub part_size: u32,
    pub idmem_share_mode: u32,
    pub secure_section_exist: bool,
    pub sec: [Section; SEC_MAX],
    pub ver: [u8; 4],
    pub commit: u32,
    pub cmd_ver: u8,
}

/// 머리 판 0 읽기 (`rtw89_fw_hdr_parser_v0`). `secure_boot` 는 efuse 에서 읽은 값 (보안 키 고르기 때문).
pub fn parse(suit: &[u8], secure_boot: bool) -> Result<FwInfo, FwErr> {
    let w = |i: usize| le32(suit, i * 4).ok_or(FwErr::Bad);
    let (w1, w2, w3, w6, w7) = (w(1)?, w(2)?, w(3)?, w(6)?, w(7)?);
    let hdr_ver = (w3 >> 24) as u8;
    if hdr_ver != 0 {
        return Err(FwErr::HdrVer(hdr_ver));
    }
    let n = ((w6 >> 8) & 0xFF) as usize;
    if n == 0 || n > SEC_MAX {
        return Err(FwErr::SecNum);
    }
    let base = 32 + n * 16;
    if base > suit.len() {
        return Err(FwErr::Bad);
    }
    let dyn_hdr = (w7 >> 16) & 1 != 0;
    let (hdr_len, dynamic_hdr_len) = if dyn_hdr {
        let hl = (w3 >> 16) & 0xFF;
        if hl < base as u32 {
            return Err(FwErr::Bad);
        }
        let dl = hl - base as u32;
        if le32(suit, base).ok_or(FwErr::Bad)? != dl {
            return Err(FwErr::Bad);
        }
        (hl, dl)
    } else {
        (base as u32, 0)
    };
    let mut info = FwInfo {
        section_num: n,
        hdr_len,
        dynamic_hdr_len,
        part_size: PART_SIZE,
        idmem_share_mode: (w7 >> 18) & 0xF,
        secure_section_exist: false,
        sec: [Section::default(); SEC_MAX],
        ver: [w1 as u8, (w1 >> 8) as u8, (w1 >> 16) as u8, (w1 >> 24) as u8],
        commit: w2,
        cmd_ver: (w7 >> 24) as u8,
    };
    let mut bin = hdr_len as usize;
    for i in 0..n {
        let o = 32 + i * 16;
        let (s0, s1, s2) = (le32(suit, o).ok_or(FwErr::Bad)?, le32(suit, o + 4).ok_or(FwErr::Bad)?, le32(suit, o + 8).ok_or(FwErr::Bad)?);
        let ty = (s1 >> 24) & 0xF;
        let mut len = s1 & 0x00FF_FFFF;
        if s1 & (1 << 28) != 0 {
            len += SEC_CHKSUM_LEN;
        }
        let mut sec = Section { ty, off: bin as u32, len, dladdr: s0 & 0x1FFF_FFFF, ignore: false, len_override: 0 };
        let mut mssc_len = 0usize;
        if ty == SEC_TYPE_SECURITY {
            mssc_len = parse_security(suit, &mut info, &mut sec, s2, secure_boot)?;
            if secure_boot {
                return Err(FwErr::SecureBoot);
            }
        }
        info.sec[i] = sec;
        bin += len as usize + mssc_len;
    }
    if bin != suit.len() {
        return Err(FwErr::Size);
    }
    Ok(info)
}

/// `__parse_security_section` (보안 부팅이 아닐 때의 길: 구역 뒤 덧붙은 길이만 계산하고, 보안 구역이 둘이면 둘째부터 건너뜀)
fn parse_security(suit: &[u8], info: &mut FwInfo, sec: &mut Section, mssc: u32, _secure_boot: bool) -> Result<usize, FwErr> {
    let content = sec.off as usize;
    let mssc_len = if mssc & 0xFF == 0xFF {
        // __parse_formatted_mssc
        let h = content + sec.len as usize;
        let hdr = suit.get(h..h + 32).ok_or(FwErr::Bad)?;
        if hdr[0..8] != MSS_SIG {
            return Err(FwErr::Bad);
        }
        let key_raw_off = le32(hdr, 12).ok_or(FwErr::Bad)? as usize;
        let defen = hdr[16];
        let rmpfmt = hdr[20];
        let mssdev_max = usize::from(hdr[21]);
        let keypair_num = usize::from(le16(hdr, 22).ok_or(FwErr::Bad)?);
        let msscust_max = usize::from(le16(hdr, 24).ok_or(FwErr::Bad)?);
        let msskey_num_max = usize::from(le16(hdr, 26).ok_or(FwErr::Bad)?);
        if rmpfmt != 0 {
            return Err(FwErr::Bad);
        }
        let mut rmp = (msskey_num_max * msscust_max * mssdev_max) >> 3;
        if defen != 0 {
            rmp += 8;
        }
        if rmp + 32 != key_raw_off {
            return Err(FwErr::Bad);
        }
        let mut ksl = usize::from(le16(suit, content + 60).ok_or(FwErr::Bad)? >> 2);
        if ksl == 0 {
            ksl = 512;
        }
        32 + rmp + keypair_num * ksl
    } else {
        (mssc as usize) * 512
    };
    if info.secure_section_exist {
        sec.ignore = true;
    } else {
        info.secure_section_exist = true;
    }
    if content + sec.len as usize + mssc_len > suit.len() {
        return Err(FwErr::Bad);
    }
    Ok(mssc_len)
}

/// 올릴 머리 바이트 수 (`hdr_len - dynamic_hdr_len`)
pub fn hdr_download_len(i: &FwInfo) -> usize {
    (i.hdr_len - i.dynamic_hdr_len) as usize
}

/// 머리 복사본에 `__rtw89_fw_download_tweak_hdr_v0` 를 적용: w7 의 PART_SIZE 를 `part_size` 로, `len_override` 가 있는 구역은 크기 칸을 덮는다. `out` 은 `hdr_download_len` 바이트 이상.
pub fn tweak_hdr_v0(suit: &[u8], i: &FwInfo, out: &mut [u8]) -> usize {
    let n = hdr_download_len(i);
    out[..n].copy_from_slice(&suit[..n]);
    let w7 = u32::from_le_bytes(out[28..32].try_into().unwrap_or([0; 4]));
    let w7 = (w7 & !0xFFFF) | (i.part_size & 0xFFFF);
    out[28..32].copy_from_slice(&w7.to_le_bytes());
    for (k, s) in i.sec[..i.section_num].iter().enumerate() {
        let ov = s.len_override;
        if ov == 0 {
            continue;
        }
        let o = 32 + k * 16 + 4;
        let w1 = u32::from_le_bytes(out[o..o + 4].try_into().unwrap_or([0; 4]));
        let w1 = (w1 & !0x00FF_FFFF) | (ov & 0x00FF_FFFF);
        out[o..o + 4].copy_from_slice(&w1.to_le_bytes());
    }
    n
}
