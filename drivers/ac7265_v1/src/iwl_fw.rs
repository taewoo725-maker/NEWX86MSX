// made in Kim.T.W. 수정일 : 2026-12-19
//! 인텔 iwlwifi 펌웨어 파일(`.ucode`) 읽기 — 리눅스 iwlwifi `iwl-drv.c`(`iwl_parse_tlv_firmware`)·`fw/file.h` 의 TLV 형식을 옮겼다
//! (SPDX GPL-2.0 OR BSD-3-Clause, Copyright Intel Corporation · Intel Mobile Communications GmbH · Intel Deutschland GmbH, THIRD-PARTY-NOTICES 참조).
//!
//! 파일 모양: 앞머리 88 바이트(0 · 마법수 · 이름 64 · 판 · 빌드 · 8 바이트) 뒤에 TLV(종류 u32 · 길이 u32 · 내용 · 4 바이트 맞춤)가 이어진다.
//! 프로그램 조각(TLV 19 `SEC_RT`)은 앞 4 바이트가 칩 안 주소이고, 주소 `0xFFFFCCCC`(LMAC↔UMAC 경계)와 `0xAAAABBBB`(페이징 경계)가 칸막이다.
//! 그래서 조각은 LMAC · UMAC · 페이징 세 묶음으로 나뉜다. 할당 없이 파일 안 자리(오프셋)만 적어 둔다.
//! 7000 집안(AC 3165·7265D, [`parse_gen1`])은 켜기용 펌웨어(TLV 20 `SEC_INIT`)와 본 펌웨어(TLV 19)가 따로이고 CPU 가 하나라
//! 본 펌웨어 조각은 모두 LMAC 묶음에 든다 (칸막이 뒤는 비어 있다).

/// TLV 종류 (리눅스 `enum iwl_ucode_tlv_type`)
pub const TLV_SEC_RT: u32 = 19;
/// 켜기용(INIT) 펌웨어 조각 — 7000 집안만 따로 있다
pub const TLV_SEC_INIT: u32 = 20;
/// 기본 보정 (`iwl_tlv_calib_data`: 펌웨어 종류 0 본·1 켜기·2 WOWLAN, 흐름·사건 비트)
pub const TLV_DEF_CALIB: u32 = 22;
pub const TLV_PHY_SKU: u32 = 23;
pub const TLV_NUM_OF_CPU: u32 = 27;
pub const TLV_API_CHANGES_SET: u32 = 29;
pub const TLV_ENABLED_CAPABILITIES: u32 = 30;
pub const TLV_N_SCAN_CHANNELS: u32 = 31;
pub const TLV_PAGING: u32 = 32;
pub const TLV_CMD_VERSIONS: u32 = 48;
/// IML (이미지 로더, AX210 집안부터): 칩 ROM 이 먼저 읽어 펌웨어를 끌어올린다
pub const TLV_IML: u32 = 52;
/// PNVM 파일 TLV (`fw/file.h`)
pub const TLV_HW_TYPE: u32 = 58;
pub const TLV_PNVM_VERSION: u32 = 62;
pub const TLV_PNVM_SKU: u32 = 64;

/// 파일 앞머리 마법수 (`IWL_TLV_UCODE_MAGIC`)
pub const MAGIC: u32 = 0x0A4C_5749;
/// 칸막이 주소 (`CPU1_CPU2_SEPARATOR_SECTION`, `PAGING_SEPARATOR_SECTION`)
pub const SEP_CPU: u32 = 0xFFFF_CCCC;
pub const SEP_PAGING: u32 = 0xAAAA_BBBB;
/// 묶음마다 최대 조각 수 (문맥 정보의 `lmac_img[64]`·`umac_img[64]`·`virtual_img[64]`)
pub const MAX_SECS: usize = 64;

/// 능력 비트 (리눅스 `IWL_UCODE_TLV_CAPA_*`)
pub const CAPA_LAR_SUPPORT: u32 = 1;
/// 동적 큐 배정 (DQA)
pub const CAPA_DQA_SUPPORT: u32 = 12;
/// 펌웨어가 시간 몫을 스스로 나눈다 (없으면 TIME_QUOTA 를 보낸다)
pub const CAPA_DYNAMIC_QUOTA: u32 = 44;
pub const CAPA_UMAC_SCAN: u32 = 2;
pub const CAPA_SOC_LATENCY: u32 = 37;
pub const CAPA_ULTRA_HB_CHANNELS: u32 = 48;
pub const CAPA_BT_MPLUT: u32 = 67;
pub const CAPA_LAR_SUPPORT_V3: u32 = 73;
pub const CAPA_MLD_API: u32 = 110;
/// MCC 응답 v4 (`IWL_UCODE_TLV_CAPA_MCC_UPDATE_11AX_SUPPORT`)
pub const CAPA_MCC_11AX: u32 = 89;
/// PNVM 을 조각마다 따로 DMA 에 두고 주소 표를 건넨다 (`IWL_UCODE_TLV_CAPA_FRAGMENTED_PNVM_IMG`)
pub const CAPA_FRAGMENTED_PNVM: u32 = 32;
/// API 비트
pub const API_REDUCED_SCAN_CONFIG: u32 = 56;

/// 조각 하나: 파일 안 자리·길이·칩 안 주소
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sec {
    pub off: u32,
    pub len: u32,
    pub addr: u32,
}

/// 읽기 실패 까닭
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FwErr {
    Short,
    Magic,
    Tlv,
    NoSections,
    TooMany,
}

/// 읽은 펌웨어 (파일 안 자리만)
#[derive(Clone, Copy, Debug)]
pub struct Image {
    pub ver: u32,
    pub build: u32,
    pub lmac: [Sec; MAX_SECS],
    pub n_lmac: usize,
    pub umac: [Sec; MAX_SECS],
    pub n_umac: usize,
    pub paging: [Sec; MAX_SECS],
    pub n_paging: usize,
    /// TLV 32 값 (페이징 메모리 크기)
    pub paging_size: u32,
    pub phy_sku: u32,
    pub n_cpu: u32,
    pub n_scan_channels: u32,
    pub capa: [u32; 8],
    pub api: [u32; 8],
    /// 켜기용(INIT) 펌웨어 조각 (7000 집안, 칸막이 앞까지)
    pub init: [Sec; MAX_SECS],
    pub n_init: usize,
    /// 기본 보정 (흐름, 사건) — 칸 0 본 펌웨어, 1 켜기용
    pub calib: [(u32, u32); 3],
    /// IML 의 파일 안 자리·길이 (없으면 0)
    pub iml_off: u32,
    pub iml_len: u32,
    /// TLV 48 (명령 판 표) 의 파일 안 자리·길이
    cmd_ver_off: u32,
    cmd_ver_len: u32,
}

impl Default for Image {
    fn default() -> Self {
        Self {
            ver: 0,
            build: 0,
            lmac: [Sec::default(); MAX_SECS],
            n_lmac: 0,
            umac: [Sec::default(); MAX_SECS],
            n_umac: 0,
            paging: [Sec::default(); MAX_SECS],
            n_paging: 0,
            paging_size: 0,
            init: [Sec::default(); MAX_SECS],
            n_init: 0,
            calib: [(0, 0); 3],
            phy_sku: 0,
            n_cpu: 1,
            n_scan_channels: 0,
            capa: [0; 8],
            api: [0; 8],
            iml_off: 0,
            iml_len: 0,
            cmd_ver_off: 0,
            cmd_ver_len: 0,
        }
    }
}

fn le32(d: &[u8], o: usize) -> Option<u32> {
    let b = d.get(o..o + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// 파일을 읽는다 (리눅스 `iwl_parse_tlv_firmware` 중 이 드라이버가 쓰는 TLV 만) — 22000·AX210 집안 (LMAC·UMAC 둘 다 있어야)
pub fn parse(d: &[u8]) -> Result<Image, FwErr> {
    let im = parse_tlv(d)?;
    if im.n_lmac == 0 || im.n_umac == 0 {
        return Err(FwErr::NoSections);
    }
    Ok(im)
}

/// 7000 집안 파일 (AC 3165·7265D): 본 펌웨어 조각(→ `lmac`)과 켜기용 조각(`init`)이 둘 다 있어야
pub fn parse_gen1(d: &[u8]) -> Result<Image, FwErr> {
    let im = parse_tlv(d)?;
    if im.n_lmac == 0 || im.n_init == 0 {
        return Err(FwErr::NoSections);
    }
    Ok(im)
}

fn parse_tlv(d: &[u8]) -> Result<Image, FwErr> {
    if d.len() < 88 {
        return Err(FwErr::Short);
    }
    if le32(d, 0) != Some(0) || le32(d, 4) != Some(MAGIC) {
        return Err(FwErr::Magic);
    }
    let mut im = Image { ver: le32(d, 72).unwrap_or(0), build: le32(d, 76).unwrap_or(0), ..Image::default() };
    // 0 = LMAC, 1 = UMAC, 2 = 페이징
    let mut part = 0usize;
    let mut init_done = false;
    let mut o = 88usize;
    while o + 8 <= d.len() {
        let t = le32(d, o).ok_or(FwErr::Tlv)?;
        let l = le32(d, o + 4).ok_or(FwErr::Tlv)? as usize;
        let p = o + 8;
        if p.checked_add(l).is_none_or(|e| e > d.len()) {
            return Err(FwErr::Tlv);
        }
        match t {
            TLV_SEC_RT => {
                if l < 4 {
                    return Err(FwErr::Tlv);
                }
                let addr = le32(d, p).ok_or(FwErr::Tlv)?;
                if addr == SEP_CPU {
                    part = 1;
                } else if addr == SEP_PAGING {
                    part = 2;
                } else {
                    let s = Sec { off: (p + 4) as u32, len: (l - 4) as u32, addr };
                    let (arr, n) = match part {
                        0 => (&mut im.lmac, &mut im.n_lmac),
                        1 => (&mut im.umac, &mut im.n_umac),
                        _ => (&mut im.paging, &mut im.n_paging),
                    };
                    if *n >= MAX_SECS {
                        return Err(FwErr::TooMany);
                    }
                    arr[*n] = s;
                    *n += 1;
                }
            }
            TLV_SEC_INIT => {
                if l < 4 {
                    return Err(FwErr::Tlv);
                }
                let addr = le32(d, p).ok_or(FwErr::Tlv)?;
                if addr == SEP_CPU || addr == SEP_PAGING {
                    init_done = true;
                } else if !init_done {
                    if im.n_init >= MAX_SECS {
                        return Err(FwErr::TooMany);
                    }
                    im.init[im.n_init] = Sec { off: (p + 4) as u32, len: (l - 4) as u32, addr };
                    im.n_init += 1;
                }
            }
            TLV_DEF_CALIB if l >= 12 => {
                let i = le32(d, p).unwrap_or(9) as usize;
                if let Some(e) = im.calib.get_mut(i) {
                    *e = (le32(d, p + 4).unwrap_or(0), le32(d, p + 8).unwrap_or(0));
                }
            }
            TLV_PHY_SKU if l >= 4 => im.phy_sku = le32(d, p).unwrap_or(0),
            TLV_NUM_OF_CPU if l >= 4 => im.n_cpu = le32(d, p).unwrap_or(1),
            TLV_N_SCAN_CHANNELS if l >= 4 => im.n_scan_channels = le32(d, p).unwrap_or(0),
            TLV_PAGING if l >= 4 => im.paging_size = le32(d, p).unwrap_or(0),
            TLV_API_CHANGES_SET | TLV_ENABLED_CAPABILITIES if l >= 8 => {
                let idx = le32(d, p).unwrap_or(0) as usize;
                let bits = le32(d, p + 4).unwrap_or(0);
                let arr = if t == TLV_API_CHANGES_SET { &mut im.api } else { &mut im.capa };
                if let Some(w) = arr.get_mut(idx) {
                    *w |= bits;
                }
            }
            TLV_IML => {
                im.iml_off = p as u32;
                im.iml_len = l as u32;
            }
            TLV_CMD_VERSIONS => {
                im.cmd_ver_off = p as u32;
                im.cmd_ver_len = l as u32;
            }
            _ => {}
        }
        o = p + ((l + 3) & !3);
    }
    Ok(im)
}

impl Image {
    /// 능력 비트가 켜졌나
    pub fn has_capa(&self, bit: u32) -> bool {
        self.capa.get((bit / 32) as usize).is_some_and(|w| w & (1 << (bit % 32)) != 0)
    }

    pub fn has_api(&self, bit: u32) -> bool {
        self.api.get((bit / 32) as usize).is_some_and(|w| w & (1 << (bit % 32)) != 0)
    }

    /// 명령 판 (리눅스 `iwl_fw_lookup_cmd_ver`): 표에 없으면 `def`. 묶음 0 은 1(LONG)로 찾는다.
    pub fn cmd_ver(&self, file: &[u8], grp: u8, cmd: u8, def: u8) -> u8 {
        self.lookup(file, if grp == 0 { 1 } else { grp }, cmd).map_or(def, |e| e.0)
    }

    /// 명령 판, 묶음 번호 그대로 (7000 집안 표는 옛 명령을 묶음 0 으로 적는다)
    pub fn cmd_ver_raw(&self, file: &[u8], grp: u8, cmd: u8, def: u8) -> u8 {
        self.lookup(file, grp, cmd).map_or(def, |e| e.0)
    }

    /// 알림 판 (리눅스 `iwl_fw_lookup_notif_ver`: 묶음 번호 그대로)
    pub fn notif_ver(&self, file: &[u8], grp: u8, cmd: u8, def: u8) -> u8 {
        self.lookup(file, grp, cmd).map_or(def, |e| e.1)
    }

    fn lookup(&self, file: &[u8], grp: u8, cmd: u8) -> Option<(u8, u8)> {
        let s = file.get(self.cmd_ver_off as usize..(self.cmd_ver_off + self.cmd_ver_len) as usize)?;
        s.as_chunks::<4>().0.iter().find(|e| e[0] == cmd && e[1] == grp).map(|e| (e[2], e[3]))
    }

    /// 모든 조각 (LMAC → UMAC → 페이징)
    pub fn total_secs(&self) -> usize {
        self.n_lmac + self.n_umac + self.n_paging
    }

    /// 순서 번호로 조각 (0 부터 LMAC, UMAC, 페이징 차례)
    pub fn sec(&self, i: usize) -> Option<Sec> {
        if i < self.n_lmac {
            Some(self.lmac[i])
        } else if i < self.n_lmac + self.n_umac {
            Some(self.umac[i - self.n_lmac])
        } else if i < self.total_secs() {
            Some(self.paging[i - self.n_lmac - self.n_umac])
        } else {
            None
        }
    }

    /// 조각마다 4 KiB 로 올림한 크기의 합 (DMA 자리)
    pub fn dma_bytes(&self) -> usize {
        (0..self.total_secs()).filter_map(|i| self.sec(i)).map(|s| (s.len as usize + 0xFFF) & !0xFFF).sum()
    }

    /// PHY_SKU 의 송신·수신 안테나 (`FW_PHY_CFG_TX_CHAIN` 16..19, `RX_CHAIN` 20..23)
    pub fn tx_ant(&self) -> u8 {
        ((self.phy_sku >> 16) & 0xF) as u8
    }

    pub fn rx_ant(&self) -> u8 {
        ((self.phy_sku >> 20) & 0xF) as u8
    }
}

/// PNVM 조각 최대 수 (`IPC_DRAM_MAP_ENTRY_NUM_MAX`)
pub const PNVM_MAX_CHUNKS: usize = 64;

/// PNVM 에서 고른 조각들 (파일 안 자리·길이)
#[derive(Clone, Copy, Debug)]
pub struct Pnvm {
    pub chunks: [(u32, u32); 8],
    pub n: usize,
    pub version: u32,
}

/// `.pnvm` 파일에서 이 칩 묶음을 찾는다 (리눅스 `iwl_pnvm_parse` → `iwl_pnvm_handle_section`):
/// SKU TLV 세 값이 ALIVE 의 `sku_id` 와 같고, 그 뒤 HW_TYPE 중 하나가 (MAC 종류, RF 종류) 와 맞는 묶음의 SEC_RT 조각들.
/// 조각은 앞 4 바이트(offset)를 뺀 몸만 쓴다. 0xddddeeee 는 옛 구분자라 건너뛴다.
pub fn pnvm_find(d: &[u8], sku: [u32; 3], mac_type: u16, rf_type: u16) -> Option<Pnvm> {
    let mut o = 0usize;
    while o + 8 <= d.len() {
        let t = le32(d, o)?;
        let l = le32(d, o + 4)? as usize;
        let p = o + 8;
        if p.checked_add(l).is_none_or(|e| e > d.len()) {
            return None;
        }
        let next = p + ((l + 3) & !3);
        if t == TLV_PNVM_SKU && l >= 12 {
            let s = [le32(d, p)?, le32(d, p + 4)?, le32(d, p + 8)?];
            if s == sku
                && let Some(r) = pnvm_section(d, next, mac_type, rf_type)
            {
                return Some(r);
            }
        }
        o = next;
    }
    None
}

fn pnvm_section(d: &[u8], mut o: usize, mac_type: u16, rf_type: u16) -> Option<Pnvm> {
    let mut r = Pnvm { chunks: [(0, 0); 8], n: 0, version: 0 };
    let mut hw = false;
    while o + 8 <= d.len() {
        let t = le32(d, o)?;
        let l = le32(d, o + 4)? as usize;
        let p = o + 8;
        if p.checked_add(l).is_none_or(|e| e > d.len()) {
            return None;
        }
        match t {
            TLV_PNVM_SKU => break,
            TLV_PNVM_VERSION if l >= 4 => r.version = le32(d, p)?,
            TLV_HW_TYPE if l >= 4 && !hw => {
                let v = le32(d, p)?;
                hw = (v & 0xFFFF) as u16 == mac_type && (v >> 16) as u16 == rf_type;
            }
            // 0xddddeeee = 옛 구분자 (건너뜀)
            TLV_SEC_RT if l >= 4 && le32(d, p)? != 0xDDDD_EEEE => {
                if r.n >= r.chunks.len() {
                    return None;
                }
                r.chunks[r.n] = ((p + 4) as u32, (l - 4) as u32);
                r.n += 1;
            }
            _ => {}
        }
        o = p + ((l + 3) & !3);
    }
    (hw && r.n > 0).then_some(r)
}
