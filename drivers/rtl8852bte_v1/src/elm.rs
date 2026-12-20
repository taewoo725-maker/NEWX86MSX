// made in Kim.T.W. 수정일 : 2026-12-20
//! 펌웨어 파일 뒤에 붙은 "요소(element)" 읽기 — 리눅스 `fw.c` 의 `__rtw89_fw_recognize_elements`·`rtw89_build_phy_tbl_from_elm`, `fw.h` 의 `struct rtw89_fw_element_hdr`·`enum rtw89_fw_element_id`.
//! 8852BT 는 `bb_table`·`rf_table`·`nctl_table` 이 드라이버 안에 없고(NULL) 이 요소들에서만 온다. 리눅스 `rtw8852bt.c` 의 `needed_fw_elms`.
//! 원본: Copyright(c) 2019-2024 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 함수 몸체를 옮기지 않고 칸 위치·번호·순서만 새로 썼다.
//!
//! 한 요소 = 머리 32 바이트(`id`·`size`·`ver[4]`·`aid`·rsvd… + 합집합 앞 8 바이트) + `size` 바이트 내용, 다음 요소는 16 바이트 맞춤.
//! 리눅스는 `size` 가 파일을 넘으면 그냥 멈춘다(경고만). 여기서는 같은 곳에서 멈추되 **멈춘 이유를 기록**하고, 머리·내용이 파일 밖이면 그 요소를 쓰지 않는다.
//! 표 요소(`reg2`)의 내용은 (주소 u32, 값 u32) 쌍을 이어 놓은 것이라 복사하지 않고 파일 조각을 그대로 가리킨다 ([`Tbl`]).

/// 요소 시작 맞춤 (`RTW89_FW_ELEMENT_ALIGN`)
pub const ALIGN: usize = 16;
/// 요소 머리 크기: `sizeof(struct rtw89_fw_element_hdr)` = 24 + 합집합(가장 큰 고정 부분 8) = 32. 표 요소는 이 안에 `idx`·rsvd 8 바이트를 가진다.
pub const HDR_LEN: usize = 32;
/// 한 파일에서 읽을 요소 개수 상한 (무한 반복·거짓 파일 방어; 진짜 파일은 29개, 리눅스 id 는 31개 미만)
pub const MAX_ELEMENTS: usize = 64;

/// `enum rtw89_fw_element_id`
pub const ID_BBMCU0: u32 = 0;
pub const ID_BBMCU1: u32 = 1;
pub const ID_BB_REG: u32 = 2;
pub const ID_BB_GAIN: u32 = 3;
pub const ID_RADIO_A: u32 = 4;
pub const ID_RADIO_B: u32 = 5;
pub const ID_RADIO_C: u32 = 6;
pub const ID_RADIO_D: u32 = 7;
pub const ID_RF_NCTL: u32 = 8;
pub const ID_TXPWR_BYRATE: u32 = 9;
pub const ID_TXPWR_LMT_2GHZ: u32 = 10;
pub const ID_TXPWR_LMT_5GHZ: u32 = 11;
pub const ID_TXPWR_LMT_6GHZ: u32 = 12;
pub const ID_TXPWR_LMT_RU_2GHZ: u32 = 13;
pub const ID_TXPWR_LMT_RU_5GHZ: u32 = 14;
pub const ID_TXPWR_LMT_RU_6GHZ: u32 = 15;
pub const ID_TX_SHAPE_LMT: u32 = 16;
pub const ID_TX_SHAPE_LMT_RU: u32 = 17;
pub const ID_TXPWR_TRK: u32 = 18;
pub const ID_RFKLOG_FMT: u32 = 19;
pub const ID_REGD: u32 = 20;
pub const ID_TXPWR_DA_LMT_2GHZ: u32 = 21;
pub const ID_TXPWR_DA_LMT_5GHZ: u32 = 22;
pub const ID_TXPWR_DA_LMT_6GHZ: u32 = 23;
pub const ID_TXPWR_DA_LMT_RU_2GHZ: u32 = 24;
pub const ID_TXPWR_DA_LMT_RU_5GHZ: u32 = 25;
pub const ID_TXPWR_DA_LMT_RU_6GHZ: u32 = 26;
pub const ID_AFE_PWR_SEQ: u32 = 27;
pub const ID_DIAG_MAC: u32 = 28;
pub const ID_TX_COMP: u32 = 29;
/// `RTW89_FW_ELEMENT_ID_NUM` 직전 번호 = 30(`__RTW89_FW_ELEMENT_ID_INTL_TRANSITION`) 다음. 리눅스는 `id >= ARRAY_SIZE(handlers)` 면 그냥 건너뛴다.
pub const ID_NUM: u32 = 31;

const fn bit(id: u32) -> u32 {
    1 << id
}

/// 8852BT 가 필요로 하는 요소 (`RTW89_AX_GEN_DEF_NEEDED_FW_ELEMENTS_NO_6GHZ`, `fw.h`): BB·RADIO A·B·NCTL·TXPWR_TRK + 송신 세기 요소(6 GHz 빼고)
pub const NEEDED: u32 = bit(ID_BB_REG)
    | bit(ID_RADIO_A)
    | bit(ID_RADIO_B)
    | bit(ID_RF_NCTL)
    | bit(ID_TXPWR_TRK)
    | bit(ID_TXPWR_BYRATE)
    | bit(ID_TXPWR_LMT_2GHZ)
    | bit(ID_TXPWR_LMT_5GHZ)
    | bit(ID_TXPWR_LMT_RU_2GHZ)
    | bit(ID_TXPWR_LMT_RU_5GHZ)
    | bit(ID_TX_SHAPE_LMT)
    | bit(ID_TX_SHAPE_LMT_RU);
/// 이 블록이 실제로 쓰는 표 요소 (없으면 켜기를 못 한다)
pub const NEEDED_TABLES: u32 = bit(ID_BB_REG) | bit(ID_RADIO_A) | bit(ID_RADIO_B) | bit(ID_RF_NCTL);

/// 읽다가 만난 문제
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElmErr {
    /// 시작 위치가 파일 밖이거나 0 (`rtw89_fw_recognize_elements` 의 `-EINVAL`)
    NoStart,
    /// 표 요소가 꼭 필요한데 없음 (`NEEDED_TABLES` 중 빠진 비트)
    MissingTable(u32),
    /// 표 요소 내용 길이가 8 의 배수가 아님 (거짓 길이)
    BadTableSize,
}

/// 요소 하나의 머리를 읽은 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Elm {
    pub id: u32,
    /// 내용 길이 (머리 제외)
    pub size: u32,
    pub ver: [u8; 4],
    pub aid: u16,
    /// 파일 안 머리 시작 위치
    pub off: usize,
    /// 파일 안 내용 시작 위치 (= `off + 32`)
    pub body: usize,
    /// `reg2.idx` / `txpwr.rfe_type` 같은, 합집합 첫 바이트 (파일 24 번째 바이트)
    pub b0: u8,
}

/// (주소, 값) 쌍을 이어 놓은 표 — 파일 조각을 그대로 가리킨다. 한 줄 8 바이트, 작은 쪽 먼저.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tbl<'a> {
    raw: &'a [u8],
}

impl<'a> Tbl<'a> {
    pub fn new(raw: &'a [u8]) -> Self {
        Self { raw }
    }
    pub fn len(&self) -> usize {
        self.raw.len() / 8
    }
    pub fn is_empty(&self) -> bool {
        self.raw.len() < 8
    }
    /// `i` 번째 줄의 [주소, 값]. 범위 밖이면 [0, 0]
    pub fn row(&self, i: usize) -> [u32; 2] {
        let Some(c) = self.raw.get(i * 8..i * 8 + 8) else { return [0, 0] };
        [u32::from_le_bytes([c[0], c[1], c[2], c[3]]), u32::from_le_bytes([c[4], c[5], c[6], c[7]])]
    }
    pub fn addr(&self, i: usize) -> u32 {
        self.row(i)[0]
    }
    pub fn raw(&self) -> &'a [u8] {
        self.raw
    }
}

/// 읽은 요소 목록과 표
#[derive(Clone, Debug)]
pub struct Elements<'a> {
    /// 읽은 요소 머리들 (앞에서부터, 중복 포함)
    pub list: [Option<Elm>; MAX_ELEMENTS],
    pub count: usize,
    /// 본 요소 id 의 비트 (id < 31)
    pub seen: u32,
    /// 표로 채택한 요소 id 의 비트 (`seen` 의 부분집합; 둘째 이후 중복·aid≠0 은 빠짐)
    pub taken: u32,
    pub bb: Option<Tbl<'a>>,
    pub bb_gain: Option<Tbl<'a>>,
    /// `rf_radio[idx]` (idx 0..4)
    pub rf: [Option<Tbl<'a>>; 4],
    pub nctl: Option<Tbl<'a>>,
    /// 파일 끝에서 멈춘 이유: `None` = 정확히 끝까지, `Some(off)` = 그 위치의 요소가 파일 밖으로 나가서 멈춤
    pub stopped_at: Option<usize>,
    /// 표 요소 중 중복이라 버린 개수, aid 가 달라 버린 개수, 거짓 길이로 버린 개수
    pub dup: u32,
    pub aid_skipped: u32,
    pub bad_size: u32,
    /// 요소가 이어진 시작 위치
    pub start: usize,
    /// 펌웨어 파일 전체 (송신 세기 요소 내용을 복사 없이 가리키려고)
    file: &'a [u8],
}

/// `RTW89_TXPWR_CONF_DFLT_RFE_TYPE` (`core.h`) — RFE 가 맞는 요소가 없을 때 받아들이는 기본 요소의 번호
pub const TXPWR_DFLT_RFE: u8 = 0;

/// 송신 세기 요소 하나(`struct __rtw89_fw_txpwr_element`): 합집합 첫 바이트부터 rsvd0·rsvd1·rfe_type(파일 26)·ent_sz(27)·num_ents(28..32), 내용은 32 부터.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TxConf<'a> {
    pub rfe_type: u8,
    pub ent_sz: usize,
    /// 머리가 말한 개수 (거짓일 수 있음 — [`TxConf::entries`] 는 파일 안에 온전히 있는 것만 센다)
    pub num_ents: usize,
    data: &'a [u8],
}

impl<'a> TxConf<'a> {
    /// 한 칸 `ent_sz` 바이트 조각들. `num_ents` 와 실제 길이 중 작은 쪽까지만 (리눅스는 거짓 `num_ents` 로 파일 밖을 읽는다 — 여기서는 안 읽는다).
    pub fn entries(&self) -> impl Iterator<Item = &'a [u8]> {
        let n = self.data.len().checked_div(self.ent_sz).map_or(0, |k| self.num_ents.min(k));
        self.data.chunks_exact(self.ent_sz.max(1)).take(n)
    }
}

/// 칸 하나를 `N` 바이트 구조체로 읽는다 (`rtw89_txpwr_entcpy` + `__fw_txpwr_entry_acceptable`): 칸이 구조체보다 짧으면 모자란 뒤쪽은 0, 길면 넘치는 바이트가 모두 0 이어야 받아들인다(아니면 `None`).
pub fn ent_fields<const N: usize>(e: &[u8]) -> Option<[u8; N]> {
    let mut out = [0u8; N];
    let k = e.len().min(N);
    out[..k].copy_from_slice(&e[..k]);
    if e.len() > N && e[N..].iter().any(|&b| b != 0) {
        return None;
    }
    Some(out)
}

fn le32(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o.checked_add(4)?)?.try_into().ok()?))
}
fn le16(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o.checked_add(2)?)?.try_into().ok()?))
}

/// 묶음 머리가 가리키는 마지막 펌웨어의 끝 (`rtw89_mfw_get_size`): 맨 앞 0xFF, `fw_nr`, 16 바이트 칸마다 shift·size. 묶음이 아니면 `None`.
pub fn mfw_end(file: &[u8]) -> Option<usize> {
    if file.first() != Some(&0xFF) {
        return None;
    }
    let nr = usize::from(*file.get(1)?);
    if nr == 0 {
        return None;
    }
    let o = 16usize.checked_add((nr - 1).checked_mul(16)?)?;
    let shift = le32(file, o + 4)? as usize;
    let size = le32(file, o + 8)? as usize;
    shift.checked_add(size)
}

/// 요소를 모두 읽는다. `file` 은 펌웨어 파일 전체. 시작 위치 = `mfw_end` 를 16 으로 올림.
pub fn recognize(file: &[u8]) -> Result<Elements<'_>, ElmErr> {
    let end = mfw_end(file).ok_or(ElmErr::NoStart)?;
    let start = end.checked_add(ALIGN - 1).ok_or(ElmErr::NoStart)? & !(ALIGN - 1);
    if start == 0 || start >= file.len() {
        return Err(ElmErr::NoStart);
    }
    let mut e = Elements {
        list: [None; MAX_ELEMENTS],
        count: 0,
        seen: 0,
        taken: 0,
        bb: None,
        bb_gain: None,
        rf: [None; 4],
        nctl: None,
        stopped_at: None,
        dup: 0,
        aid_skipped: 0,
        bad_size: 0,
        start,
        file,
    };
    let mut off = start;
    // 리눅스: while (offset + sizeof(*hdr) < firmware->size)
    while off.checked_add(HDR_LEN).is_some_and(|x| x < file.len()) && e.count < MAX_ELEMENTS {
        let (Some(id), Some(size)) = (le32(file, off), le32(file, off + 4)) else { break };
        let body = off + HDR_LEN;
        // 리눅스: if (offset + elm_size >= firmware->size) break; — 더 엄격하게 머리 32 바이트까지 합쳐 파일 안인지 본다.
        let Some(fin) = body.checked_add(size as usize) else {
            e.stopped_at = Some(off);
            break;
        };
        if fin > file.len() {
            e.stopped_at = Some(off);
            break;
        }
        let ver = [file[off + 8], file[off + 9], file[off + 10], file[off + 11]];
        let aid = le16(file, off + 12).unwrap_or(0);
        let b0 = file[off + 24];
        let elm = Elm { id, size, ver, aid, off, body, b0 };
        e.list[e.count] = Some(elm);
        e.count += 1;
        if id < 31 {
            e.seen |= bit(id);
        }
        e.take_table(file, &elm);
        off = (fin + ALIGN - 1) & !(ALIGN - 1);
    }
    // 실제로 쓰는 칸 기준: BB, rf_radio[0]·[1], NCTL (요소 id 와 idx 가 어긋나도 칸이 비면 빠진 것)
    let mut missing = 0;
    if e.bb.is_none() {
        missing |= bit(ID_BB_REG);
    }
    if e.rf[0].is_none() {
        missing |= bit(ID_RADIO_A);
    }
    if e.rf[1].is_none() {
        missing |= bit(ID_RADIO_B);
    }
    if e.nctl.is_none() {
        missing |= bit(ID_RF_NCTL);
    }
    if missing != 0 {
        return Err(ElmErr::MissingTable(missing));
    }
    Ok(e)
}

impl<'a> Elements<'a> {
    /// `rtw89_build_phy_tbl_from_elm`: aid 가 0 이 아니면 무시(AX 칩은 `hal->aid` = 0), 이미 있으면 무시, 그 외 채택.
    fn take_table(&mut self, file: &'a [u8], m: &Elm) {
        let is_tbl = matches!(m.id, ID_BB_REG | ID_BB_GAIN | ID_RADIO_A | ID_RADIO_B | ID_RADIO_C | ID_RADIO_D | ID_RF_NCTL);
        if !is_tbl {
            return;
        }
        if m.aid != 0 {
            self.aid_skipped += 1;
            return;
        }
        if !m.size.is_multiple_of(8) {
            self.bad_size += 1;
            return;
        }
        let Some(raw) = file.get(m.body..m.body + m.size as usize) else { return };
        let t = Tbl::new(raw);
        let slot = match m.id {
            ID_BB_REG => &mut self.bb,
            ID_BB_GAIN => &mut self.bb_gain,
            ID_RF_NCTL => &mut self.nctl,
            _ => {
                let idx = usize::from(m.b0);
                match self.rf.get_mut(idx) {
                    Some(s) => s,
                    None => {
                        self.bad_size += 1;
                        return;
                    }
                }
            }
        };
        if slot.is_some() {
            self.dup += 1;
            return;
        }
        *slot = Some(t);
        self.taken |= bit(m.id);
    }

    /// 송신 세기 요소 `id` 중 이 장치(`rfe_type` = efuse 의 RFE)에 쓸 것 (`rtw89_fw_recognize_txpwr_from_elm`):
    /// aid≠0 은 건너뛴다. RFE 가 같으면 채택(여럿이면 마지막). 같은 것이 없을 때만 기본(`TXPWR_DFLT_RFE`) 요소를 받되, 이미 RFE 가 맞는 것을 잡았으면 기본은 건너뛴다.
    /// `ent_sz` 가 0 이면(리눅스는 무한 반복) 그 요소를 버린다.
    pub fn txpwr(&self, id: u32, rfe_type: u8) -> Option<TxConf<'a>> {
        let mut cur: Option<TxConf<'a>> = None;
        for m in self.iter().filter(|m| m.id == id) {
            if m.aid != 0 {
                continue;
            }
            let (Some(&rfe), Some(&esz), Some(num)) = (self.file.get(m.off + 26), self.file.get(m.off + 27), le32(self.file, m.off + 28)) else { continue };
            let Some(data) = self.file.get(m.body..m.body + m.size as usize) else { continue };
            if esz == 0 {
                continue;
            }
            let c = TxConf { rfe_type: rfe, ent_sz: usize::from(esz), num_ents: num as usize, data };
            let take = rfe == rfe_type || (rfe == TXPWR_DFLT_RFE && cur.is_none_or(|x| x.rfe_type == TXPWR_DFLT_RFE));
            if take {
                cur = Some(c);
            }
        }
        cur
    }

    /// 읽은 요소 목록 (앞에서부터)
    pub fn iter(&self) -> impl Iterator<Item = &Elm> {
        self.list[..self.count].iter().flatten()
    }

    /// 필요한 요소 중 파일에 없는 것의 비트 (`NEEDED & !seen`)
    pub fn missing_needed(&self) -> u32 {
        NEEDED & !self.seen
    }
}
