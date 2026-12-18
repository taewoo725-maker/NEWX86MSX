// made in Kim.T.W. 수정일 : 2026-12-19
//! 블록 설명 파일 `DRV\<종류>\<블록>\BLOCK.INI` 읽기 (할당 없음). 종류와 상관없는 공통 부분.
//!
//! ```text
//! [Block]
//! Name=RTL8822CE
//! Class=WIFI
//! Ids=10EC:C822
//! Data=rtw8822c_fw.bin,rtw8822c_phy.bin
//!
//! [RTL8822CE_v1.DRV]
//! Version=1
//! Abi=1
//! Sha256=<64자>
//! Protected=1
//!
//! [rtw8822c_fw.bin]
//! Sha256=<64자>
//! ```
//! `;`·`#` 로 시작하는 줄은 설명. 모르는 키·구역은 지나친다(다음 판이 키를 더해도 옛 X86MSX 가 읽는다). `Data=` 는 자료 구역보다 앞에 둔다.

use crate::sha256;

/// 짧은 이름 칸 (파일 이름 등, 47 바이트까지)
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Name {
    b: [u8; 47],
    n: u8,
}

impl Name {
    pub const EMPTY: Name = Name { b: [0; 47], n: 0 };

    pub fn new(s: &str) -> Option<Name> {
        let s = s.trim();
        if s.is_empty() || s.len() > 47 {
            return None;
        }
        let mut n = Name::EMPTY;
        n.b[..s.len()].copy_from_slice(s.as_bytes());
        n.n = s.len() as u8;
        Some(n)
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..usize::from(self.n)]).unwrap_or("")
    }

    /// 대소문자 상관없이 같은가 (FAT 파일 이름)
    pub fn same(&self, s: &str) -> bool {
        self.as_str().eq_ignore_ascii_case(s.trim())
    }
}

impl core::fmt::Debug for Name {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl core::fmt::Display for Name {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 드라이버 파일 한 줄 (`[<이름>.DRV]` 구역)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrvEntry {
    pub file: Name,
    /// `_v<N>` 의 N (없으면 이름에서)
    pub version: u32,
    pub abi: u32,
    pub sha: Option<[u8; 32]>,
    pub protected: bool,
}

/// 자료 파일 한 줄
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataEntry {
    pub file: Name,
    pub sha: Option<[u8; 32]>,
}

pub const MAX_IDS: usize = 8;

/// `Ids=` 의 PCI 번호 말고 다른 모양 (읽어 두기만 — 맞춰 보기는 뒤 단계)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherId {
    /// `ACPI:<HID>` (터치패드 등, 예 `ACPI:ELAN0001`) — 15 자까지
    Acpi([u8; 15], u8),
    /// `PCI:<bus>:<dev>.<fn>/<분류 코드>` (예 `PCI:00:1f.3/040300`) — 자리와 분류로 고르는 장치
    PciAt { bus: u8, dev: u8, func: u8, class: u32 },
}

impl OtherId {
    pub fn acpi_hid(&self) -> Option<&str> {
        match self {
            OtherId::Acpi(b, n) => core::str::from_utf8(&b[..usize::from(*n)]).ok(),
            OtherId::PciAt { .. } => None,
        }
    }
}

/// `Ids=` 한 칸
enum IdForm {
    Pci(u16, u16),
    Other(OtherId),
    /// `SMBIOS:…`·`SUB:…` (기종 블록 — 맞춤은 `board::ids_score` 가 글에서 직접 한다)
    Board,
}

fn parse_id(id: &str) -> Option<IdForm> {
    let id = id.trim();
    let (head, rest) = id.split_once(':')?;
    if head.eq_ignore_ascii_case("ACPI") {
        let h = rest.trim();
        if h.is_empty() || h.len() > 15 || !h.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return None;
        }
        let mut b = [0u8; 15];
        b[..h.len()].copy_from_slice(h.as_bytes());
        return Some(IdForm::Other(OtherId::Acpi(b, h.len() as u8)));
    }
    if head.eq_ignore_ascii_case("SMBIOS") || head.eq_ignore_ascii_case("SUB") {
        return Some(IdForm::Board);
    }
    if head.eq_ignore_ascii_case("PCI") {
        let (loc, cls) = rest.split_once('/')?;
        let (bus, df) = loc.split_once(':')?;
        let (dev, func) = df.split_once('.')?;
        let b = u8::from_str_radix(bus.trim(), 16).ok()?;
        let d = u8::from_str_radix(dev.trim(), 16).ok().filter(|&d| d < 32)?;
        let f = u8::from_str_radix(func.trim(), 16).ok().filter(|&f| f < 8)?;
        let c = cls.trim();
        let class = u32::from_str_radix(c, 16).ok().filter(|_| (2..=6).contains(&c.len()))?;
        return Some(IdForm::Other(OtherId::PciAt { bus: b, dev: d, func: f, class }));
    }
    Some(IdForm::Pci(hex16(head)?, hex16(rest)?))
}
pub const MAX_DRVS: usize = 8;
/// `Use=` 줄 칸 수
pub const MAX_USES: usize = 8;

/// `Use=` 한 칸: 이 칩이 쓰는 자료 파일 (`Data=` 번호의 비트 묶음). `chip` 이 `None` 이면 어느 칩이든 (`*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UseEntry {
    pub chip: Option<(u16, u16)>,
    pub mask: u32,
}

/// 읽은 BLOCK.INI
#[derive(Clone, Copy, Debug)]
pub struct BlockIni {
    pub name: Name,
    /// `Class=` 의 장치 종류 번호 (`drvabi::CLASS_*`, 없거나 모르면 0)
    pub class: u32,
    pub ids: [(u16, u16); MAX_IDS],
    pub n_ids: usize,
    /// PCI 번호가 아닌 `Ids=` 칸 (ACPI·PCI 자리)
    pub other: [Option<OtherId>; MAX_IDS],
    /// 모르는 모양이라 버린 `Ids=` 칸 수 (부르는 쪽이 `DRVM.ini` 줄로 남김)
    pub ids_ignored: u8,
    pub data: [DataEntry; drvabi::MAX_FILES],
    pub n_data: usize,
    pub drvs: [DrvEntry; MAX_DRVS],
    pub n_drvs: usize,
    /// `Use=` (칩마다 쓰는 자료 파일, 없으면 모두 읽음)
    pub uses: [UseEntry; MAX_USES],
    pub n_uses: usize,
}

impl BlockIni {
    pub fn serves(&self, vendor: u16, device: u16) -> bool {
        self.ids[..self.n_ids].contains(&(vendor, device))
    }
    pub fn drvs(&self) -> &[DrvEntry] {
        &self.drvs[..self.n_drvs]
    }
    pub fn data(&self) -> &[DataEntry] {
        &self.data[..self.n_data]
    }
    /// 이 칩이 쓰는 자료 파일의 `Data=` 번호 비트 묶음. `Use=` 가 이 칩을 말하지 않으면 `None` (= 모두 읽는다)
    pub fn data_mask(&self, vendor: u16, device: u16) -> Option<u32> {
        self.uses[..self.n_uses].iter().find(|u| u.chip.is_none_or(|c| c == (vendor, device))).map(|u| u.mask)
    }
    pub fn drv(&self, file: &str) -> Option<&DrvEntry> {
        self.drvs().iter().find(|d| d.file.same(file))
    }
}

/// `RTL8822CE_v12.DRV` → (`RTL8822CE`, 12). `.DRV` 가 아니거나 `_v<수>` 가 없으면 `None`
pub fn drv_name_version(file: &str) -> Option<(&str, u32)> {
    let f = file.trim();
    let stem = f.len().checked_sub(4).filter(|&k| f.is_char_boundary(k) && f[k..].eq_ignore_ascii_case(".DRV")).map(|k| &f[..k])?;
    let at = stem.rfind(['_'])?;
    let (base, v) = (&stem[..at], &stem[at + 1..]);
    let num = v.strip_prefix(['v', 'V'])?;
    if base.is_empty() || num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) || num.len() > 6 {
        return None;
    }
    Some((base, num.parse().ok()?))
}

fn hex16(s: &str) -> Option<u16> {
    u16::from_str_radix(s.trim(), 16).ok()
}

/// BLOCK.INI 글을 읽는다. `[Block]` 의 `Name` 이 없으면 `None`
pub fn parse(text: &[u8]) -> Option<BlockIni> {
    let text = core::str::from_utf8(text).ok()?;
    let mut b = BlockIni {
        name: Name::EMPTY,
        class: 0,
        ids: [(0, 0); MAX_IDS],
        n_ids: 0,
        other: [None; MAX_IDS],
        ids_ignored: 0,
        data: [DataEntry { file: Name::EMPTY, sha: None }; drvabi::MAX_FILES],
        n_data: 0,
        drvs: [DrvEntry { file: Name::EMPTY, version: 0, abi: 0, sha: None, protected: false }; MAX_DRVS],
        n_drvs: 0,
        uses: [UseEntry { chip: None, mask: 0 }; MAX_USES],
        n_uses: 0,
    };
    // 지금 구역: 0 = 없음, 1 = Block, 2 = 드라이버 칸 i, 3 = 자료 칸 i
    let mut sec = (0u8, 0usize);
    for line in text.lines() {
        let l = line.trim().trim_start_matches('\u{feff}');
        if l.is_empty() || l.starts_with(';') || l.starts_with('#') {
            continue;
        }
        if let Some(h) = l.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            let h = h.trim();
            sec = if h.eq_ignore_ascii_case("Block") {
                (1, 0)
            } else if let Some((_, v)) = drv_name_version(h) {
                match b.drvs().iter().position(|d| d.file.same(h)) {
                    Some(i) => (2, i),
                    None if b.n_drvs < MAX_DRVS => {
                        b.drvs[b.n_drvs] = DrvEntry { file: Name::new(h)?, version: v, abi: 1, sha: None, protected: false };
                        b.n_drvs += 1;
                        (2, b.n_drvs - 1)
                    }
                    None => (0, 0),
                }
            } else {
                // 자료 구역은 `[Block]` 의 `Data=` 에 있는 이름만 (모르는 구역은 지나친다)
                match b.data().iter().position(|d| d.file.same(h)) {
                    Some(i) => (3, i),
                    None => (0, 0),
                }
            };
            continue;
        }
        let Some((k, v)) = l.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match sec {
            (1, _) if k.eq_ignore_ascii_case("Name") => b.name = Name::new(v)?,
            (1, _) if k.eq_ignore_ascii_case("Class") => b.class = drvabi::class_of(v).unwrap_or(0),
            (1, _) if k.eq_ignore_ascii_case("Ids") => {
                for id in v.split(',').filter(|i| !i.trim().is_empty()) {
                    match parse_id(id) {
                        Some(IdForm::Pci(a, d)) if b.n_ids < MAX_IDS => {
                            b.ids[b.n_ids] = (a, d);
                            b.n_ids += 1;
                        }
                        Some(IdForm::Other(o)) => {
                            if let Some(slot) = b.other.iter_mut().find(|x| x.is_none()) {
                                *slot = Some(o);
                            }
                        }
                        Some(IdForm::Pci(..) | IdForm::Board) => {}
                        None => b.ids_ignored = b.ids_ignored.saturating_add(1),
                    }
                }
            }
            (1, _) if k.eq_ignore_ascii_case("Data") => {
                // 순서가 드라이버에 건넬 파일 순서다
                let mut order = [DataEntry { file: Name::EMPTY, sha: None }; drvabi::MAX_FILES];
                let mut n = 0;
                for f in v.split(',').filter(|f| !f.trim().is_empty()) {
                    let Some(nm) = Name::new(f) else { continue };
                    if n < order.len() {
                        order[n] = b.data().iter().find(|d| d.file.same(f)).copied().unwrap_or(DataEntry { file: nm, sha: None });
                        n += 1;
                    }
                }
                b.data = order;
                b.n_data = n;
            }
            // `Use=8086:7E40=a.ucode+a.pnvm;*=b.ucode` — 칩마다 쓰는 자료 파일 (`Data=` 뒤에 둔다). 모르는 파일 이름이 있는 칸은 버린다 (그 칩은 모두 읽음)
            (1, _) if k.eq_ignore_ascii_case("Use") => {
                for ent in v.split(';').filter(|e| !e.trim().is_empty()) {
                    let Some((who, files)) = ent.split_once('=') else { continue };
                    let who = who.trim();
                    let chip = if who == "*" {
                        None
                    } else {
                        match who.split_once(':').and_then(|(a, d)| Some((hex16(a)?, hex16(d)?))) {
                            Some(c) => Some(c),
                            None => continue,
                        }
                    };
                    let mut mask = 0u32;
                    let mut ok = true;
                    for fl in files.split('+').filter(|f| !f.trim().is_empty()) {
                        match b.data().iter().position(|d| d.file.same(fl)) {
                            Some(i) => mask |= 1 << i,
                            None => ok = false,
                        }
                    }
                    if ok && b.n_uses < MAX_USES {
                        b.uses[b.n_uses] = UseEntry { chip, mask };
                        b.n_uses += 1;
                    }
                }
            }
            (2, i) if k.eq_ignore_ascii_case("Version") => b.drvs[i].version = v.parse().unwrap_or(b.drvs[i].version),
            (2, i) if k.eq_ignore_ascii_case("Abi") => b.drvs[i].abi = v.parse().unwrap_or(1),
            (2, i) if k.eq_ignore_ascii_case("Sha256") => b.drvs[i].sha = sha256::from_hex(v),
            (2, i) if k.eq_ignore_ascii_case("Protected") => b.drvs[i].protected = v == "1" || v.eq_ignore_ascii_case("yes"),
            (3, i) if k.eq_ignore_ascii_case("Sha256") => b.data[i].sha = sha256::from_hex(v),
            _ => {}
        }
    }
    (b.name.n != 0).then_some(b)
}

