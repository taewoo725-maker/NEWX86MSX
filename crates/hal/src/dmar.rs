// made in Kim.T.W. 수정일 : 2026-11-28
//! ACPI DMAR 표(인텔 VT-d) 해석과 소리 DMA 허락 결과 계산 — 9.0.23 `uefi/vtd.c` 의 순수 계산 부분.
//!
//! 펌웨어·레지스터를 만지는 부분은 `uefi::vtd`(UEFI 전용)에 있고, 여기는 바이트 표만 읽으므로 호스트에서 시험된다.
//!
//! 배경(9.0.23 vtd.c 머리말): 최신 노트북(LG gram, Core Ultra 등)은 펌웨어가 부팅 중에도 IOMMU(VT-d)를 켜 둔다.
//! 그러면 장치는 펌웨어가 `EFI_PCI_IO.Map` 으로 허락한 메모리만 DMA 로 읽고 쓸 수 있어, 허락 없이 잡은 소리 버퍼를
//! HDA 가 못 읽는다 → 코덱 명령은 직접 명령(PIO)으로 되지만 소리 스트림은 멈춘다("stream stuck").

/// 해석할 DRHD(VT-d 장치) 최대 수
pub const MAX_UNITS: usize = 8;
/// 해석할 RMRR(BIOS 예약 영역) 최대 수
pub const MAX_RMRR: usize = 4;

/// DMAR 표 해석 결과
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dmar {
    /// 표 머리의 플래그 (비트 2 = 부팅 전 DMA 보호 옵트인)
    pub flags: u8,
    /// DRHD(VT-d 장치) 총 수
    pub units: u32,
    /// 앞쪽 DRHD 의 레지스터 주소 (0 이 아닌 것만, `units` 가 `MAX_UNITS` 를 넘어도 앞 `MAX_UNITS` 개까지)
    pub regs: [u64; MAX_UNITS],
    pub n_regs: usize,
    /// `regs` 와 같은 순서의 DRHD Flags (bit0 = INCLUDE_PCI_ALL — 이 장치가 나머지 PCI 장치 전부를 맡음)
    pub drhd_flags: [u8; MAX_UNITS],
    /// 호스트 주소 폭 − 1 (표 머리 +36)
    pub haw: u8,
    /// RMRR 의 (기준, 한계) — BIOS 가 OS 이후에도 DMA 를 허용해 둔 영역(USB·UMA 그래픽 등). 앞 `MAX_RMRR` 개
    pub rmrr: [(u64, u64); MAX_RMRR],
    pub n_rmrr: usize,
    /// RMRR 총 수
    pub rmrr_total: u32,
}

impl Dmar {
    /// 부팅 전 DMA 보호가 켜진다는 표시 (9.0.23: `flags & 4`)
    pub fn pre_boot(&self) -> bool {
        self.flags & 4 != 0
    }
}

fn rd16(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(o)?, *b.get(o + 1)?]))
}
fn rd32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes([*b.get(o)?, *b.get(o + 1)?, *b.get(o + 2)?, *b.get(o + 3)?]))
}
fn rd64(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from(rd32(b, o)?) | (u64::from(rd32(b, o + 4)?) << 32))
}

/// DMAR 표(머리 36 바이트 + 호스트 주소 폭·플래그 + 예약 10 바이트 = 48 바이트부터 구조들)를 읽는다.
/// 서명이 `DMAR` 이 아니거나 길이가 이상하면 `None`. 구조 길이가 4 미만이면 거기서 멈춤(9.0.23 과 같음).
pub fn parse(t: &[u8]) -> Option<Dmar> {
    if t.len() < 48 || &t[..4] != b"DMAR" {
        return None;
    }
    let dl = rd32(t, 4)? as usize;
    if !(48..0x10000).contains(&dl) || dl > t.len() {
        return None;
    }
    let mut d = Dmar { flags: t[37], haw: t[36], ..Dmar::default() };
    let mut o = 48usize;
    while o + 4 <= dl {
        let ty = rd16(t, o)?;
        let ln = usize::from(rd16(t, o + 2)?);
        if ln < 4 || o + ln > dl {
            break;
        }
        if ty == 0 && ln >= 16 {
            // DRHD: +8 = 레지스터 기준 주소
            let base = rd64(t, o + 8)?;
            d.units += 1;
            if base != 0 && d.n_regs < MAX_UNITS {
                d.regs[d.n_regs] = base;
                d.drhd_flags[d.n_regs] = t[o + 4];
                d.n_regs += 1;
            }
        } else if ty == 1 && ln >= 24 {
            // RMRR: +8 = 기준, +16 = 한계(포함)
            d.rmrr_total += 1;
            if d.n_rmrr < MAX_RMRR {
                d.rmrr[d.n_rmrr] = (rd64(t, o + 8)?, rd64(t, o + 16)?);
                d.n_rmrr += 1;
            }
        }
        o += ln;
    }
    Some(d)
}

/// 소리 DMA 영역 `Map` 결과 (9.0.23 `vtd_hda_map` 의 판정)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapResult {
    /// 장치 주소 = 물리 주소 (IOMMU 변환 없음)
    Identity,
    /// 장치 주소가 다름: 장치 주소 − 물리 주소
    Offset(i64),
    /// 펌웨어가 요청보다 적게 허락함 (9.0.23: " short" — 주소 차이는 쓰지 않음)
    Short(u64),
}

/// `Map` 이 돌려준 장치 주소·바이트 수로 판정.
pub fn classify_map(host: u64, size: usize, dev: u64, bytes: usize) -> MapResult {
    if dev == host && bytes >= size {
        MapResult::Identity
    } else if bytes < size {
        MapResult::Short(dev)
    } else {
        MapResult::Offset(dev.wrapping_sub(host) as i64)
    }
}

/// HD Audio 컨트롤러 하나에 허락받은 결과
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DmaMap {
    pub bus: u8,
    pub dev: u8,
    pub func: u8,
    /// 장치 주소 − 물리 주소 (0 = 같음)
    pub off: i64,
    /// 이 컨트롤러 전용으로 `AllocateBuffer`+`Map` 해서 받은 DMA 영역의 물리 주소 (0 = 공용 영역을 씀).
    /// UEFI 규격상 공통 버퍼(BusMasterCommonBuffer)는 `AllocateBuffer` 로 받은 메모리만 `Map` 할 수 있다.
    pub host: usize,
}

/// 컨트롤러별 주소 차이 (최대 6개 — `hda.rs` 의 컨트롤러 목록 한도와 같다)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DmaMaps {
    pub e: [DmaMap; MAX_HDA],
    pub n: usize,
}

/// 소리 컨트롤러 최대 수
pub const MAX_HDA: usize = 6;

impl DmaMaps {
    /// 위치 `bus:dev.func` 컨트롤러의 주소 차이 (모르면 0 — 9.0.23 은 마지막 값 하나를 모두에게 썼음)
    pub fn offset_for(&self, bus: u8, dev: u8, func: u8) -> i64 {
        self.e[..self.n].iter().find(|m| (m.bus, m.dev, m.func) == (bus, dev, func)).map_or(0, |m| m.off)
    }
    /// 위치 `bus:dev.func` 컨트롤러 전용 DMA 영역의 물리 주소 (0 = 공용 영역)
    pub fn host_for(&self, bus: u8, dev: u8, func: u8) -> usize {
        self.e[..self.n].iter().find(|m| (m.bus, m.dev, m.func) == (bus, dev, func)).map_or(0, |m| m.host)
    }
    pub fn push(&mut self, m: DmaMap) {
        if self.n < self.e.len() {
            self.e[self.n] = m;
            self.n += 1;
        }
    }
}

/// 짧은 진단 글 (고정 크기, 넘치면 버림)
#[derive(Clone, Copy)]
pub struct Line<const N: usize> {
    b: [u8; N],
    n: usize,
}

impl<const N: usize> Default for Line<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Line<N> {
    pub const fn new() -> Self {
        Self { b: [0; N], n: 0 }
    }
    pub fn add(&mut self, s: &str) -> &mut Self {
        for &c in s.as_bytes() {
            if self.n < N {
                self.b[self.n] = c;
                self.n += 1;
            }
        }
        self
    }
    pub fn hex(&mut self, v: u64, digits: u32) -> &mut Self {
        for i in (0..digits).rev() {
            let d = ((v >> (4 * i)) & 15) as usize;
            if self.n < N {
                self.b[self.n] = b"0123456789ABCDEF"[d];
                self.n += 1;
            }
        }
        self
    }
    pub fn dec(&mut self, mut v: u32) -> &mut Self {
        let mut t = [0u8; 10];
        let mut k = 0;
        loop {
            t[k] = b'0' + (v % 10) as u8;
            k += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        while k > 0 {
            k -= 1;
            if self.n < N {
                self.b[self.n] = t[k];
                self.n += 1;
            }
        }
        self
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("?")
    }
}

/// 진단 줄 `VT-d: units N translate N pmr N flags XX [pre-boot]` (9.0.23 `vtd_scan`)
pub fn dmar_line(d: &Dmar, translate: u32, pmr: u32) -> Line<96> {
    let mut l = Line::new();
    l.add("VT-d: units ").dec(d.units).add(" translate ").dec(translate).add(" pmr ").dec(pmr).add(" flags ").hex(u64::from(d.flags), 2);
    if d.pre_boot() {
        l.add(" pre-boot");
    }
    l
}

// ---------------------------------------------------------------------------------------------------------------------
// VT-d 레지스터 해석 (읽은 값을 풀기만 한다 — 문서 `베어메탈_HDA_IOMMU_심층` §8-3, VT-d 사양 Rev 5.0 §11)

/// DRHD 레지스터에서 읽은 값 한 벌
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnitRegs {
    /// VER (00h)
    pub ver: u32,
    /// CAP (08h)
    pub cap: u64,
    /// ECAP (10h)
    pub ecap: u64,
    /// GSTS (1Ch)
    pub gsts: u32,
    /// RTADDR (20h)
    pub rtaddr: u64,
    /// FSTS (34h)
    pub fsts: u32,
    /// PMEN (64h)
    pub pmen: u32,
    /// PLMBASE (68h)·PLMLIMIT (6Ch)
    pub plm: (u32, u32),
    /// PHMBASE (70h)·PHMLIMIT (78h)
    pub phm: (u64, u64),
}

impl UnitRegs {
    /// 번역 켜짐 (GSTS.TES, bit31)
    pub fn tes(&self) -> bool {
        self.gsts & 0x8000_0000 != 0
    }
    /// 루트 표 설정됨 (GSTS.RTPS, bit30)
    pub fn rtps(&self) -> bool {
        self.gsts & 0x4000_0000 != 0
    }
    /// 보호 메모리 영역(PMR) 켜짐 (PMEN.PRS, bit0)
    pub fn prs(&self) -> bool {
        self.pmen & 1 != 0
    }
    /// PMR 허용 (PMEN.EPM, bit31)
    pub fn epm(&self) -> bool {
        self.pmen & 0x8000_0000 != 0
    }
    /// 주 버전 (VER bit7:4) — 2 이상이면 PMR 이 번역 켜짐 여부와 무관하게 막는다
    pub fn major(&self) -> u32 {
        (self.ver >> 4) & 0xF
    }
    /// CAP.PLMR (bit5): PLM 레지스터가 있음
    pub fn plmr(&self) -> bool {
        self.cap & (1 << 5) != 0
    }
    /// CAP.PHMR (bit6): PHM 레지스터가 있음
    pub fn phmr(&self) -> bool {
        self.cap & (1 << 6) != 0
    }
    /// 첫 Fault Recording 레지스터 위치 (CAP.FRO, bits33:24 → ×16 바이트)
    pub fn fro_off(&self) -> usize {
        (((self.cap >> 24) & 0x3FF) as usize) * 16
    }
    /// Fault Recording 레지스터 수 (CAP.NFR bits47:40 + 1)
    pub fn nfr(&self) -> usize {
        (((self.cap >> 40) & 0xFF) as usize) + 1
    }
    /// ECAP.ADMS (bit52): Abort DMA Mode 지원
    pub fn adms(&self) -> bool {
        self.ecap & (1 << 52) != 0
    }
    /// RTADDR.TTM (bits11:10): 0 레거시 · 1 확장 · 3 Abort DMA
    pub fn ttm(&self) -> u32 {
        ((self.rtaddr >> 10) & 3) as u32
    }
    /// FSTS.PFO (bit0, 폴트 기록 넘침 — 지울 때까지 새 기록 없음)
    pub fn pfo(&self) -> bool {
        self.fsts & 1 != 0
    }
    /// FSTS.PPF (bit1, 보류 중인 폴트 있음)
    pub fn ppf(&self) -> bool {
        self.fsts & 2 != 0
    }
    /// FSTS.FRI (bits15:8): 처음 볼 폴트 기록 번호
    pub fn fri(&self) -> usize {
        ((self.fsts >> 8) & 0xFF) as usize
    }
    /// 보호 영역 범위 (낮은 쪽·높은 쪽). 한계의 하위 비트는 모르므로 **1 MiB 단위로 넓게**(보수적) 잡는다. PRS=0 이면 없음.
    pub fn pmr_ranges(&self) -> [Option<(u64, u64)>; 2] {
        if !self.prs() {
            return [None, None];
        }
        let wide = |b: u64, l: u64| (b & !0xF_FFFF, l | 0xF_FFFF);
        [self.plmr().then(|| wide(u64::from(self.plm.0), u64::from(self.plm.1))), self.phmr().then(|| wide(self.phm.0, self.phm.1))]
    }
}

/// `[lo, lo+len)` 이 `[a, b]`(양 끝 포함)와 겹치는가
pub fn overlaps(lo: u64, len: u64, a: u64, b: u64) -> bool {
    len != 0 && lo <= b && a < lo.saturating_add(len)
}

/// 우리 DMA 영역 `[host, host+len)` 이 이 DRHD 의 보호 영역(PMR)과 겹치나 — PMR 위반은 Fault 기록에 안 남으므로 직접 비교한다.
pub fn overlaps_pmr(u: &UnitRegs, host: u64, len: u64) -> bool {
    u.pmr_ranges().iter().flatten().any(|&(a, b)| overlaps(host, len, a, b))
}

/// 우리 DMA 영역이 RMRR 과 겹치나 (사양 §3.16: 겹치면 안 됨)
pub fn overlaps_rmrr(d: &Dmar, host: u64, len: u64) -> bool {
    d.rmrr[..d.n_rmrr].iter().any(|&(a, b)| overlaps(host, len, a, b))
}

/// Fault Recording 항목 하나(128비트)에서 읽은 내용
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    /// 요청한 장치 (버스<<8 | 장치<<3 | 기능)
    pub sid: u16,
    /// 실패 이유 (사양 Table 30)
    pub fr: u8,
    /// 거부된 주소(페이지, 하위 12비트 0)
    pub fi: u64,
    /// 읽기 요청이었나 (T1, bit126)
    pub read: bool,
}

/// FRCD 의 dword 4개(아래부터)를 푼다. 최상위 비트 F(bit127)가 0 이면 `None`.
pub fn decode_frcd(d: [u32; 4]) -> Option<Fault> {
    if d[3] & 0x8000_0000 == 0 {
        return None;
    }
    Some(Fault {
        sid: (d[2] & 0xFFFF) as u16,
        fr: (d[3] & 0xFF) as u8,
        fi: (u64::from(d[1]) << 32) | u64::from(d[0] & 0xFFFF_F000),
        read: d[3] & 0x4000_0000 != 0,
    })
}

/// `bus:dev.func` → SID
pub fn sid_of(bus: u8, dev: u8, func: u8) -> u16 {
    (u16::from(bus) << 8) | (u16::from(dev & 0x1F) << 3) | u16::from(func & 7)
}

/// 판정표 (문서 §8-3): 상태 조합 → 짧은 해석
pub fn judge(u: &UnitRegs, faults: usize, ours_in_pmr: bool) -> &'static str {
    if u.tes() && u.ttm() == 3 {
        return "abort-dma";
    }
    if !u.tes() && !u.prs() {
        return "passthru";
    }
    if !u.tes() && u.prs() {
        return if ours_in_pmr { "pmr-hit" } else { "pmr-miss" };
    }
    if faults > 0 {
        return "fault";
    }
    if u.pfo() {
        return "pfo-silent";
    }
    "tr-no-fault"
}

/// 진단 줄 1: `V0 ver 10 tes 1 rtps 1 ttm 0 epm 0 prs 0 pfo 0 ppf 0 fri 00 adm 0 -> passthru`
pub fn unit_line(i: usize, u: &UnitRegs, j: &str) -> Line<120> {
    let mut l = Line::new();
    l.add("V").dec(i as u32).add(" ver ").hex(u64::from(u.ver & 0xFF), 2).add(" tes ").dec(u32::from(u.tes())).add(" rtps ").dec(u32::from(u.rtps()));
    l.add(" ttm ").dec(u.ttm()).add(" epm ").dec(u32::from(u.epm())).add(" prs ").dec(u32::from(u.prs()));
    l.add(" pfo ").dec(u32::from(u.pfo())).add(" ppf ").dec(u32::from(u.ppf())).add(" fri ").hex(u.fri() as u64, 2).add(" adm ").dec(u32::from(u.adms()));
    l.add(" -> ").add(j);
    l
}

/// 진단 줄 2 (PMR 켜짐일 때): `V0 pmr lo 00000000-007FFFFF ours-in 1`
pub fn pmr_line(i: usize, u: &UnitRegs, ours_in: bool) -> Line<120> {
    let mut l = Line::new();
    l.add("V").dec(i as u32).add(" pmr");
    let [lo, hi] = u.pmr_ranges();
    if let Some((a, b)) = lo {
        l.add(" lo ").hex(a, 8).add("-").hex(b, 8);
    }
    if let Some((a, b)) = hi {
        l.add(" hi ").hex(a, 9).add("-").hex(b, 9);
    }
    l.add(" ours-in ").dec(u32::from(ours_in));
    l
}

/// 진단 줄 3 (폴트 하나): `V0 fault[2] sid 00:1F.3 fr 05 rd fi 000112345000`
pub fn fault_line(i: usize, n: usize, f: &Fault) -> Line<120> {
    let mut l = Line::new();
    l.add("V").dec(i as u32).add(" fault[").dec(n as u32).add("] sid ").hex(u64::from(f.sid >> 8), 2).add(":").hex(u64::from((f.sid >> 3) & 0x1F), 2);
    l.add(".").dec(u32::from(f.sid & 7)).add(" fr ").hex(u64::from(f.fr), 2).add(if f.read { " rd" } else { " wr" }).add(" fi ").hex(f.fi, 12);
    l
}

/// 진단 줄 (DMAR 표): `DMAR flags 03 haw 26 rmrr 1 7A000000-7A7FFFFF drhd 01,00 ours-in-rmrr 0`
pub fn table_line(d: &Dmar, ours_in_rmrr: bool) -> Line<120> {
    let mut l = Line::new();
    l.add("DMAR flags ").hex(u64::from(d.flags), 2).add(" haw ").hex(u64::from(d.haw), 2).add(" rmrr ").dec(d.rmrr_total);
    for &(a, b) in &d.rmrr[..d.n_rmrr.min(2)] {
        l.add(" ").hex(a, 8).add("-").hex(b, 8);
    }
    l.add(" drhd");
    for (k, &f) in d.drhd_flags[..d.n_regs].iter().enumerate() {
        l.add(if k == 0 { " " } else { "," }).hex(u64::from(f), 2);
    }
    l.add(" ours-in-rmrr ").dec(u32::from(ours_in_rmrr));
    l
}

