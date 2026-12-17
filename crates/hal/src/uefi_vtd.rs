// made in Kim.T.W. 수정일 : 2026-11-28
//! 부팅 전 DMA 보호(인텔 VT-d)가 켜진 PC 에서 HD Audio DMA 를 허락받기 — 9.0.23 `uefi/vtd.c` 이식.
//!
//! UEFI 는 부팅 서비스를 끝내지 않으므로(ExitBootServices 안 함) 펌웨어가 켠 IOMMU 보호가 계속 켜져 있다.
//! 하는 일 (UEFI 표준 방법, 하드웨어 레지스터는 **읽기만**, 보호를 끄지 않음):
//! 1. ACPI DMAR 표에서 VT-d 장치(DRHD)를 찾아 상태를 읽음 — 문서 `베어메탈_HDA_IOMMU_심층` §8-3 순서:
//!    VER·CAP·ECAP·GSTS(TES)·RTADDR(TTM)·PMEN(EPM·PRS)·PLM/PHM 범위·FSTS·FRCD(SID·FR·FI), RMRR 목록. 진단 줄 + 판정(`dmar::judge`).
//!    **PMR 위반은 FRCD 에 안 남으므로** 우리 DMA 영역이 보호 영역과 겹치는지 직접 비교한다.
//! 2. 모든 HD Audio PCI 장치(클래스 04:03·04:01)의 `EFI_PCI_IO` 로 메모리·버스 마스터를 켜고, 소리 DMA 영역을 `Map(BusMasterCommonBuffer)`
//!    → 펌웨어가 그 장치에 이 영역 읽기·쓰기를 허락함. 장치 주소가 물리 주소와 다르면 그 차이를 컨트롤러별로 기록 →
//!    [`crate::hda::Hda`] 가 CORB·RIRB·BDL·위치 버퍼 주소에 더해 씀.
//!
//! 허락 방법(문서 §8-1 #5): UEFI 2.10 §14.4.11 은 공통 버퍼를 `AllocateBuffer` 로 받은 메모리만 `Map` 하라고 정한다.
//! 그래서 VT-d 번역·보호(PMR)가 켜진 PC 에서는 컨트롤러마다 `AllocateBuffer`+`Map` 으로 전용 영역을 받아 쓰고(실패하면 공용 영역 `Map`),
//! IOMMU 가 안 켜진 PC 는 오래 검증된 공용 영역(UC 지정) `Map` 을 그대로 쓴다. `Map` 이 일부만 허락하면(`Short`) 나머지를 이어서 `Map` 해 본다.
//! 공용 영역 `Map` 이 오류·일부만이면 마지막으로 `AllocateBuffer` 를 시도한다.
//!
//! 9.0.23 과 다른 점: 주소 차이를 컨트롤러마다 따로 기록한다(9.0.23 은 마지막 한 값을 모두에게 씀 — 장치마다 허락 구역이
//! 다를 때만 차이). QEMU `intel-iommu` 는 부팅 전 보호를 켜지 않으므로 허락이 항등으로만 시험됨(실기 LG gram류는 QEMU 검증 불가).

use super::{ACPI20_GUID, SUCCESS, st};
use crate::BspToken;
use crate::dmar::{self, DmaMap, DmaMaps, Line, MAX_HDA, MapResult, UnitRegs};
use crate::mmio::Mmio;

struct VLog;
impl VLog {
    const fn new() -> Self {
        VLog
    }
    #[inline(always)]
    fn push(&mut self, _: &str) -> bool {
        false
    }
}

struct DLine;
impl DLine {
    const fn new() -> Self {
        DLine
    }
    #[inline(always)]
    fn add(&mut self, _: &str) -> &mut Self {
        self
    }
    #[inline(always)]
    fn hex(&mut self, _: u64, _: u32) -> &mut Self {
        self
    }
    #[inline(always)]
    fn dec(&mut self, _: u32) -> &mut Self {
        self
    }
}

/// 허락받기 결과
pub struct HdaMap {
    /// 컨트롤러별 주소 차이
    pub maps: DmaMaps,
    /// DMAR 진단 줄
    pub vt: Line<96>,
    /// 허락 진단 줄 (`HDA DMA map: 00:1F.3 bm ok`)
    pub map: Line<96>,
}

/// ACPI 표를 서명으로 찾는다 (XSDT 우선, 없으면 RSDT). 표 길이 한도 64 KiB(9.0.23 과 같음).
fn find_table(t: &BspToken, sig: &[u8; 4]) -> Option<&'static [u8]> {
    let s = st(t);
    // SAFETY: 펌웨어 설정 표(number_of_table_entries 개). ACPI 표는 펌웨어 메모리에 그대로 있고 서명·길이를 확인하며 읽기만 한다.
    unsafe {
        let mut rsdp: *const u8 = core::ptr::null();
        for i in 0..s.number_of_table_entries {
            let e = &*s.configuration_table.add(i);
            if e.guid == ACPI20_GUID {
                rsdp = e.table as *const u8;
                break;
            }
        }
        if rsdp.is_null() || core::slice::from_raw_parts(rsdp, 8) != b"RSD PTR " {
            return None;
        }
        let rd32 = |p: *const u8| u32::from_le_bytes([*p, *p.add(1), *p.add(2), *p.add(3)]);
        let rd64 = |p: *const u8| u64::from(rd32(p)) | (u64::from(rd32(p.add(4))) << 32);
        let (sdt, wide) = if *rsdp.add(15) >= 2 && rd64(rsdp.add(24)) != 0 {
            (rd64(rsdp.add(24)) as usize as *const u8, true)
        } else {
            (rd32(rsdp.add(16)) as usize as *const u8, false)
        };
        if sdt.is_null() {
            return None;
        }
        let xl = rd32(sdt.add(4)) as usize;
        if !(36..0x10000).contains(&xl) {
            return None;
        }
        let step = if wide { 8 } else { 4 };
        let mut off = 36;
        while off + step <= xl {
            let p = if wide { rd64(sdt.add(off)) as usize } else { rd32(sdt.add(off)) as usize } as *const u8;
            off += step;
            if p.is_null() || core::slice::from_raw_parts(p, 4) != sig {
                continue;
            }
            let len = rd32(p.add(4)) as usize;
            if !(36..0x10000).contains(&len) {
                return None;
            }
            return Some(core::slice::from_raw_parts(p, len));
        }
        None
    }
}

/// DRHD 한 개의 레지스터를 읽는다 (읽기만).
fn read_unit(base: u64) -> UnitRegs {
    // SAFETY: DRHD 레지스터 영역(펌웨어 표가 알려 준 VT-d 장치, 4 KiB 정렬). 읽기만(VER·CAP·ECAP·GSTS·RTADDR·FSTS·PMEN·PLM/PHM).
    let m = unsafe { Mmio::new(base) };
    let mut u = UnitRegs { ver: m.read32(0x00), cap: m.read64(0x08), ecap: m.read64(0x10), gsts: m.read32(0x1C), rtaddr: m.read64(0x20), fsts: m.read32(0x34), pmen: m.read32(0x64), ..UnitRegs::default() };
    if u.prs() {
        if u.plmr() {
            u.plm = (m.read32(0x68), m.read32(0x6C));
        }
        if u.phmr() {
            u.phm = (m.read64(0x70), m.read64(0x78));
        }
    }
    u
}

/// DMAR 읽기: 진단 줄 + 자세한 줄들(`diag`). 돌려주는 값 = (진단 줄, VT-d 가 DMA 를 막고 있을 수 있나, 우리 영역이 보호 영역과 겹치나).
/// 영역 `host`..`host+len` 이 0 이면 겹침 비교는 안 한다. 위험한 쓰기 없음(Fault 기록 지우기도 안 함).
fn scan(t: &BspToken, host: u64, len: u64, diag: &mut VLog) -> (Line<96>, bool, bool) {
    if find_table(t, b"IVRS").is_some() {
        diag.push("IVRS present (AMD IOMMU, registers not inspected)");
    }
    let Some(tab) = find_table(t, b"DMAR") else {
        let mut l = Line::new();
        l.add("VT-d: no DMAR (off)");
        return (l, false, false);
    };
    let Some(d) = dmar::parse(tab) else {
        let mut l = Line::new();
        l.add("VT-d: bad DMAR");
        return (l, false, false);
    };
    let (mut tes, mut pmr) = (0u32, 0u32);
    let (mut active, mut hit) = (false, false);
    let ours_rmrr = host != 0 && dmar::overlaps_rmrr(&d, host, len);
    diag.push(dmar::table_line(&d, ours_rmrr).as_str());
    for (i, &base) in d.regs[..d.n_regs].iter().enumerate() {
        if base & 0xFFF != 0 {
            continue; // 레지스터 영역은 4 KiB 정렬 — 아니면 표가 이상함, 읽지 않음
        }
        let u = read_unit(base);
        if u.tes() {
            tes += 1;
        }
        if u.prs() {
            pmr += 1;
        }
        let in_pmr = host != 0 && dmar::overlaps_pmr(&u, host, len);
        active |= u.tes() || u.prs();
        hit |= in_pmr;
        unit_diag(diag, i, base, &u, in_pmr);
    }
    (dmar::dmar_line(&d, tes, pmr), active, hit)
}

/// 제품판: 폴트 기록을 읽지 않는다
#[inline(always)]
fn unit_diag(_: &mut VLog, _: usize, _: u64, _: &UnitRegs, _: bool) {}

/// `Map` 을 이어서 해 `size` 바이트 전부를 허락받는다: 첫 `Map` 이 일부(`Short`)만 허락하면 나머지를 같은 주소 차이로 이어질 때만 이어 붙인다.
fn map_split(d: &super::bus::PciDev, t: &BspToken, host: usize, size: usize) -> Result<(u64, usize), super::Status> {
    let (dev0, n0) = d.map_existing(t, host, size)?;
    let off = dev0.wrapping_sub(host as u64);
    let mut total = n0;
    for _ in 0..3 {
        if total >= size || n0 == 0 {
            break;
        }
        match d.map_existing(t, host + total, size - total) {
            Ok((dv, n)) if n > 0 && dv.wrapping_sub((host + total) as u64) == off => total += n,
            _ => break,
        }
    }
    Ok((dev0, total))
}

/// 2. HD Audio 장치마다 DMA 영역 `host`..`host+size` 허락받기. 못 받아도 소리 없이 계속(주소 차이 0).
pub fn hda_map(t: &BspToken, host: usize, size: usize) -> HdaMap {
    let mut diag = VLog::new();
    let (vt, active, in_pmr) = scan(t, host as u64, size as u64, &mut diag);
    let mut r = HdaMap {
        maps: DmaMaps::default(),
        vt,
        map: Line::new(),
    };
    r.map.add("HDA DMA map:");
    // 한 줄(`map`)은 짧게 유지하고(화면용), 자세한 것은 diag 로. IOMMU 가 켜져 있으면(번역 또는 보호 영역) 규격대로 AllocateBuffer 를 먼저 쓴다.
    let prefer_alloc = active || in_pmr;
    let mut devs = [None; 256];
    let n = super::bus::pci_devices(t, &mut devs);
    let mut found = 0;
    for d in devs[..n].iter().flatten() {
        if found >= MAX_HDA {
            break;
        }
        if !(d.class.0 == 4 && (d.class.1 == 3 || d.class.1 == 1)) {
            continue;
        }
        found += 1;
        let (bus, dv, func) = (d.bus as u8, d.dev as u8, d.func as u8);
        // 컨트롤러 PCI 정보 진단 줄 (시험판 전용 — 설정 공간 읽기도 이 안에만)
        if found <= 3 {
            r.map.add(" ").hex(u64::from(bus), 2).add(":").hex(u64::from(dv), 2).add(".").dec(u32::from(func));
        }
        let bm = d.enable_bus_master(t) == SUCCESS;
        if found <= 3 {
            r.map.add(if bm { " bm" } else { " bm?" });
        }
        let mut ml = DLine::new(); // 허락 방법 진단 줄 (제품판은 빈 줄 — 아무것도 담지 않음)
        ml.add("map ").hex(u64::from(bus), 2).add(":").hex(u64::from(dv), 2).add(".").dec(u32::from(func)).add(if prefer_alloc { " iommu->ab" } else { " plain" });
        let mut done = false;
        let mut ab_tried = false;
        if prefer_alloc {
            ab_tried = true;
            match d.alloc_common(t, size.div_ceil(4096)) {
                Ok((h, dev)) => {
                    let off = dev.wrapping_sub(h as u64) as i64;
                    ml.add(" ab ok host ").hex(h as u64, 8).add(" dev ").hex(dev, 8);
                    r.maps.push(DmaMap { bus, dev: dv, func, off, host: h });
                    if found <= 3 {
                        r.map.add(if off == 0 { " ab" } else { " ab dev" });
                    }
                    done = true;
                }
                Err(e) => {
                    ml.add(" ab err ").hex(e as u64, 8);
                }
            }
        }
        if !done {
            match map_split(d, t, host, size) {
                Err(e) => {
                    ml.add(" map err ").hex(e as u64, 8);
                    if found <= 3 {
                        r.map.add(" map err ").hex((e & 0xFF) as u64, 2);
                    }
                }
                Ok((dev, bytes)) => match dmar::classify_map(host as u64, size, dev, bytes) {
                    MapResult::Identity => {
                        ml.add(" map ok");
                        if found <= 3 {
                            r.map.add(" ok");
                        }
                        done = true;
                    }
                    MapResult::Offset(off) => {
                        ml.add(" map dev ").hex(dev, 8);
                        if found <= 3 {
                            r.map.add(" dev ").hex(dev, 8);
                        }
                        r.maps.push(DmaMap { bus, dev: dv, func, off, host: 0 });
                        done = true;
                    }
                    MapResult::Short(dev) => {
                        ml.add(" map short dev ").hex(dev, 8).add(" n ").hex(bytes as u64, 5);
                        if found <= 3 {
                            r.map.add(" dev ").hex(dev, 8).add(" short");
                        }
                    }
                },
            }
        }
        // 공용 영역을 못 받았으면(오류·일부만) 규격 방식으로 마지막 시도
        if !done && !ab_tried {
            match d.alloc_common(t, size.div_ceil(4096)) {
                Ok((h, dev)) => {
                    let off = dev.wrapping_sub(h as u64) as i64;
                    ml.add(" -> ab ok host ").hex(h as u64, 8).add(" dev ").hex(dev, 8);
                    r.maps.push(DmaMap { bus, dev: dv, func, off, host: h });
                    if found <= 3 {
                        r.map.add(" ab");
                    }
                }
                Err(e) => {
                    ml.add(" -> ab err ").hex(e as u64, 8);
                }
            }
        }
        let _ = ml;
    }
    if found == 0 {
        r.map.add(" none");
    }
    r
}
