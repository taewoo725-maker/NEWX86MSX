// made in Kim.T.W. 수정일 : 2026-12-28
//! MIDI 탭 롬 · 음원 풀다운에 보여 줄 목록 만들기 — 9.0.23 `kernel/fe_romsets.inc`(MT-32/CM-32L 롬 묶음 찾기·SC-55 묶음 확인)와 `fe_miditab.inc` 의 `mt_dd_sel`(기계 종류별 풀다운).
//!
//! `MidiSound\MT32` 의 `.ROM` 파일을 내용(SHA-1)으로 알아봐 "MT-32 v1.07" 처럼 이름 붙이고, 같은 내용의 파일은 한 묶음으로 합친다. 소리 롬(PCM)은 크기로 짝 지운다
//! (MT-32 = 512 KiB, CM-32L = 1 MiB). 소리 롬이 없거나 munt 가 모르는 롬은 줄은 보이되 못 고른다. SC-55 는 mkII·원판 파일 묶음이 다 있는지 본다.
//! 파일 목록·읽기는 [`RomIo`] 로 받아 호스트에서 시험한다 (껍데기가 USB·펌웨어 볼륨으로 이어 줌). 목록 자체는 [`crate::propwin::Pick`].

use crate::lang::{S, tr};
use crate::propwin::{PICK_MAX, Pick, PickAct, PickItem, Txt};
use msx_core::mididev::{MDK_GM, MDK_GS, MDK_MT32};
use msx_core::romdb::sha1_hex;
use msx_core::sc55::{SC55_FILES, SC55_NFILE};

/// 한 번에 알아볼 MT-32 롬 묶음 수 (9.0.23 `RS_MAX`)
pub const MAX: usize = 12;
/// 읽어 볼 `MidiSound\MT32` 파일 수 한도 (9.0.23 목록 64)
const FILES_MAX: usize = 64;
/// 제어 롬 후보 최대 크기 (읽기 칸 크기)
pub const CTL_MAX: usize = 131_072;
/// MT-32 롬 소리 롬(PCM) 크기: MT-32 512 KiB, CM-32L 1 MiB
const PCM_SIZE: [usize; 2] = [524_288, 1_048_576];

/// 제어 롬 SHA-1 → 이름·종류 (9.0.23 `rs_ctl_tab`; munt 가 아는 롬)
const CTL_TAB: [(&str, &str, u8); 12] = [
    ("5a5cb5a77d7d55ee69657c2f870416daed52dea7", "MT-32 v1.04", 0),
    ("e17a3a6d265bf1fa150312061134293d2b58288c", "MT-32 v1.05", 0),
    ("a553481f4e2794c10cfe597fef154eef0d8257de", "MT-32 v1.06", 0),
    ("b083518fffb7f66b03c23b7eb4f868e62dc5a987", "MT-32 v1.07", 0),
    (
        "7b8c2a5ddb42fd0732e2f22b3340dcf5360edf92",
        "MT-32 BlueRidge",
        0,
    ),
    ("5837064c9df4741a55f7c4d8787ac158dff2d3ce", "MT-32 v2.03", 0),
    ("2c16432b6c73dd2a3947cba950a0f4c19d6180eb", "MT-32 v2.04", 0),
    ("2869cf4c235d671668cfcb62415e2ce8323ad4ed", "MT-32 v2.06", 0),
    ("47b52adefedaec475c925e54340e37673c11707c", "MT-32 v2.07", 0),
    (
        "73683d585cd6948cc19547942ca0e14a0319456d",
        "CM-32L v1.00",
        1,
    ),
    (
        "a439fbb390da38cada95a7cbb1d6ca199cd66ef8",
        "CM-32L v1.02",
        1,
    ),
    (
        "dc1c5b1b90a4646d00f7daf3679733c7badc7077",
        "CM-32LN v1.00",
        1,
    ),
];

/// 파일 목록·읽기 (껍데기가 USB·펌웨어 볼륨으로 이음). 경로는 `MidiSound\...` 아래 이름만
pub trait RomIo {
    /// `MidiSound\MT32` 의 파일들 — (이름, 크기)
    fn mt32_files(&mut self, f: &mut dyn FnMut(&str, usize));
    /// `MidiSound\MT32` 의 파일을 `buf` 앞에 읽는다 — 읽은 바이트 수 (못 읽으면 `None`)
    fn read_mt32(&mut self, name: &str, buf: &mut [u8]) -> Option<usize>;
    /// `MidiSound\SC55` 에 그 이름의 파일이 있나
    fn sc55_has(&mut self, name: &str) -> bool;
    /// `MidiSound\<dir>` (`SC88`·`SC88PRO`·`SC8850`) 에 그 이름의 파일이 있나
    fn has_in(&mut self, dir: &str, name: &str) -> bool;
    /// `MidiSound\SoundFont` 의 파일 이름들 (읽힌 차례)
    fn sf_files(&mut self, f: &mut dyn FnMut(&str));
}

/// 켤 때 한 번 물어 둔 롬 폴더의 답 (2026-12-28). 롬 고르기 목록을 열 때마다 USB 에 수십 번 묻느라 MSX 가 서던 것을 없앤다:
/// MSX 가 돌기 전에 [`MemoRec`] 로 적어 두고, 창에서는 [`MemoPlay`] 가 그 답을 돌려준다 (적어 두지 않은 물음만 실제로 묻는다).
/// 기록 꼴: `h` 열쇠 4 답 1 · `m` 크기 4 길이 1 이름 · `s` 길이 1 이름. 자리가 모자라면 `full` (그때는 쓰지 않음)
pub struct RomMemo<'a> {
    buf: &'a mut [u8],
    len: usize,
    /// 자리가 모자라 다 적지 못했다
    pub full: bool,
    /// MT32 폴더·SoundFont 폴더 목록을 적어 두었다
    lists: [bool; 2],
}

fn memo_key(dir: &str, name: &str) -> u32 {
    dir.bytes().chain(core::iter::once(b'/')).chain(name.bytes()).fold(2_166_136_261u32, |h, b| (h ^ u32::from(b.to_ascii_lowercase())).wrapping_mul(16_777_619))
}

impl<'a> RomMemo<'a> {
    pub fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, len: 0, full: false, lists: [false; 2] }
    }
    fn put(&mut self, tag: u8, num: u32, name: &str) {
        let n = name.len().min(255);
        let need = 1 + 4 + 1 + n;
        let Some(d) = self.buf.get_mut(self.len..self.len + need) else {
            self.full = true;
            return;
        };
        d[0] = tag;
        d[1..5].copy_from_slice(&num.to_le_bytes());
        d[5] = n as u8;
        d[6..].copy_from_slice(&name.as_bytes()[..n]);
        self.len += need;
    }
    fn each(&self, tag: u8, f: &mut dyn FnMut(u32, &str) -> bool) {
        let mut p = 0;
        while p + 6 <= self.len {
            let n = usize::from(self.buf[p + 5]);
            let num = u32::from_le_bytes([self.buf[p + 1], self.buf[p + 2], self.buf[p + 3], self.buf[p + 4]]);
            if self.buf[p] == tag
                && let Ok(nm) = core::str::from_utf8(&self.buf[p + 6..p + 6 + n])
                && f(num, nm)
            {
                return;
            }
            p += 6 + n;
        }
    }
    fn has(&self, key: u32) -> Option<bool> {
        let mut r = None;
        self.each(b'h', &mut |k, v| {
            if k == key {
                r = Some(v == "1");
            }
            r.is_some()
        });
        r
    }
}

/// 실제로 물으면서 답을 적어 둔다
pub struct MemoRec<'m, 'a> {
    pub io: &'m mut dyn RomIo,
    pub memo: &'m mut RomMemo<'a>,
}

impl RomIo for MemoRec<'_, '_> {
    fn mt32_files(&mut self, f: &mut dyn FnMut(&str, usize)) {
        let first = !core::mem::replace(&mut self.memo.lists[0], true);
        let memo = &mut *self.memo;
        self.io.mt32_files(&mut |nm, sz| {
            if first {
                memo.put(b'm', sz as u32, nm);
            }
            f(nm, sz);
        });
    }
    fn read_mt32(&mut self, name: &str, buf: &mut [u8]) -> Option<usize> {
        self.io.read_mt32(name, buf)
    }
    fn sc55_has(&mut self, name: &str) -> bool {
        let r = self.io.sc55_has(name);
        self.memo.put(b'h', memo_key("SC55", name), if r { "1" } else { "0" });
        r
    }
    fn has_in(&mut self, dir: &str, name: &str) -> bool {
        let r = self.io.has_in(dir, name);
        self.memo.put(b'h', memo_key(dir, name), if r { "1" } else { "0" });
        r
    }
    fn sf_files(&mut self, f: &mut dyn FnMut(&str)) {
        let first = !core::mem::replace(&mut self.memo.lists[1], true);
        let memo = &mut *self.memo;
        self.io.sf_files(&mut |nm| {
            if first {
                memo.put(b's', 0, nm);
            }
            f(nm);
        });
    }
}

/// 적어 둔 답을 돌려준다. 적어 두지 않은 물음만 `io` 로 실제로 묻는다
pub struct MemoPlay<'m, 'a> {
    pub io: &'m mut dyn RomIo,
    pub memo: &'m RomMemo<'a>,
}

impl RomIo for MemoPlay<'_, '_> {
    fn mt32_files(&mut self, f: &mut dyn FnMut(&str, usize)) {
        if self.memo.lists[0] && !self.memo.full {
            self.memo.each(b'm', &mut |sz, nm| {
                f(nm, sz as usize);
                false
            });
        } else {
            self.io.mt32_files(f);
        }
    }
    fn read_mt32(&mut self, name: &str, buf: &mut [u8]) -> Option<usize> {
        self.io.read_mt32(name, buf)
    }
    fn sc55_has(&mut self, name: &str) -> bool {
        match self.memo.has(memo_key("SC55", name)) {
            Some(r) => r,
            None => self.io.sc55_has(name),
        }
    }
    fn has_in(&mut self, dir: &str, name: &str) -> bool {
        match self.memo.has(memo_key(dir, name)) {
            Some(r) => r,
            None => self.io.has_in(dir, name),
        }
    }
    fn sf_files(&mut self, f: &mut dyn FnMut(&str)) {
        if self.memo.lists[1] && !self.memo.full {
            self.memo.each(b's', &mut |_, nm| {
                f(nm);
                false
            });
        } else {
            self.io.sf_files(f);
        }
    }
}

/// 못 고르는 이유
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// 고를 수 있음
    None,
    /// 소리 롬(PCM) 없음
    NoPcm,
    /// munt 가 알아보지 못하는 롬
    Unknown,
}

/// 알아본 MT-32/CM-32L 롬 묶음 하나
#[derive(Clone, Copy, Debug)]
pub struct MtSet {
    /// 이름 ("MT-32 v1.07"), 모르는 롬이면 빈 글
    pub label: &'static str,
    /// 고르면 저장될 파일 이름 (제어 롬 · 소리 롬)
    pub ctl: Txt<64>,
    pub pcm: Txt<64>,
    /// 같은 내용인 제어 롬 파일 이름들 (보이기용)
    pub files: Txt<96>,
    /// 0 = MT-32, 1 = CM-32L
    pub model: u8,
    /// 같은 내용의 제어 롬 파일 수
    pub nfiles: u8,
    pub why: Why,
}

impl MtSet {
    const fn empty() -> Self {
        Self {
            label: "",
            ctl: Txt::new(),
            pcm: Txt::new(),
            files: Txt::new(),
            model: 0,
            nfiles: 0,
            why: Why::None,
        }
    }
}

/// 알아본 MT-32/CM-32L 롬 묶음들 (잘 보이는 것부터: 쓸 수 있는 것 → MT-32 → CM-32L, 같은 종류는 새 판이 위)
#[derive(Debug)]
pub struct MtScan {
    pub sets: [MtSet; MAX],
    pub n: usize,
}

/// 지금 고른 롬이 목록의 어느 것인가
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cur {
    /// 자동 (파일을 고르지 않음)
    Auto,
    /// `sets[i]`
    Set(usize),
    /// 목록에 없는 파일 (설정 파일에 직접 적은 것)
    Other,
}

/// 이름이 `.rom` 으로 끝나는가 (9.0.23 `rs_is_rom`: 점 앞에 한 글자 이상, 대소문자 무시)
pub fn is_rom(nm: &str) -> bool {
    let b = nm.as_bytes();
    b.len() > 4 && b[b.len() - 4] == b'.' && nm[b.len() - 3..].eq_ignore_ascii_case("rom")
}

fn has_ci(hay: &str, needle: &str) -> bool {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    h.len() >= n.len() && (0..=h.len() - n.len()).any(|i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

impl MtScan {
    /// 아무것도 못 찾은 목록
    pub const EMPTY: MtScan = MtScan {
        sets: [MtSet::empty(); MAX],
        n: 0,
    };

    /// 롬 묶음을 찾는다 (9.0.23 `rs_scan_mt` + `rs_sort_mt`). `buf` 는 제어 롬을 읽는 칸 ([`CTL_MAX`] 이상)
    pub fn scan(io: &mut dyn RomIo, buf: &mut [u8]) -> Self {
        let mut out = Self {
            sets: [MtSet::empty(); MAX],
            n: 0,
        };
        let mut files: [(Txt<64>, usize); FILES_MAX] = [(Txt::new(), 0); FILES_MAX];
        let mut nf = 0;
        io.mt32_files(&mut |name, size| {
            if nf < FILES_MAX && name.len() <= 64 && is_rom(name) {
                files[nf].0.set(name);
                files[nf].1 = size;
                nf += 1;
            }
        });
        let files = &files[..nf];
        // 모델별 첫 소리 롬
        let mut pcm: [Option<&Txt<64>>; 2] = [None, None];
        for (nm, size) in files {
            for (m, slot) in pcm.iter_mut().enumerate() {
                if *size == PCM_SIZE[m] && slot.is_none() {
                    *slot = Some(nm);
                }
            }
        }
        let mut shas: [[u8; 40]; MAX] = [[0; 40]; MAX];
        let Some(rb) = buf.get_mut(..CTL_MAX) else {
            return out;
        };
        for (nm, size) in files {
            if out.n >= MAX {
                break;
            }
            // 제어 롬 후보: 1 KiB~128 KiB, 64·128 KiB 이거나 이름에 control·ctrl
            let nm = nm.as_str();
            if *size > CTL_MAX
                || *size < 1024
                || (*size != 65_536
                    && *size != CTL_MAX
                    && !has_ci(nm, "control")
                    && !has_ci(nm, "ctrl"))
            {
                continue;
            }
            if io.read_mt32(nm, rb) != Some(*size) {
                continue;
            }
            let hex = sha1_hex(&rb[..*size]);
            // 같은 내용: 한 묶음으로
            if let Some(k) = shas[..out.n].iter().position(|h| *h == hex) {
                let s = &mut out.sets[k];
                s.nfiles = s.nfiles.saturating_add(1);
                if s.files.as_str().len() + nm.len() + 4 < 96 {
                    let mut t = Txt::<96>::new();
                    t.set(s.files.as_str());
                    let _ = core::fmt::Write::write_str(&mut t, ", ");
                    let _ = core::fmt::Write::write_str(&mut t, nm);
                    s.files = t;
                }
                continue;
            }
            shas[out.n] = hex;
            let s = &mut out.sets[out.n];
            out.n += 1;
            s.ctl.set(nm);
            s.files.set(nm);
            s.nfiles = 1;
            let Some(&(_, label, model)) = CTL_TAB.iter().find(|t| t.0.as_bytes() == hex) else {
                s.why = Why::Unknown;
                continue;
            };
            s.label = label;
            s.model = model;
            match pcm[usize::from(model)] {
                Some(p) => s.pcm.set(p.as_str()),
                None => s.why = Why::NoPcm,
            }
        }
        out.sort();
        out
    }

    /// 9.0.23 `rs_sort_mt`: 쓸 수 있는 것 먼저 → MT-32 먼저 → 같은 종류는 이름이 큰 것(새 판)이 위 (끼워 넣기 정렬 — 같으면 먼저 나온 것이 앞)
    fn sort(&mut self) {
        for i in 1..self.n {
            let t = self.sets[i];
            let mut k = i;
            while k > 0 {
                let a = self.sets[k - 1];
                let (aw, bw) = (a.why != Why::None, t.why != Why::None);
                let shift = if aw != bw {
                    aw
                } else if a.model != t.model {
                    a.model > t.model
                } else {
                    a.label < t.label
                };
                if !shift {
                    break;
                }
                self.sets[k] = a;
                k -= 1;
            }
            self.sets[k] = t;
        }
    }

    /// 이 기계가 고른 제어·소리 롬 파일이 목록의 어느 묶음인가 (9.0.23 `rs_mt_cur`)
    pub fn current(&self, ctl: &str, pcm: &str) -> Cur {
        if ctl.is_empty() && pcm.is_empty() {
            return Cur::Auto;
        }
        let sets = &self.sets[..self.n];
        sets.iter()
            .position(|s| s.ctl.as_str() == ctl && s.why == Why::None && s.pcm.as_str() == pcm)
            .or_else(|| sets.iter().position(|s| s.ctl.as_str() == ctl))
            .map_or(Cur::Other, Cur::Set)
    }
}

/// SC-55 묶음(0 = mkII, 1 = 원판)에 롬 파일이 몇 개 있나 (9.0.23 `rs_scan_sc`)
pub fn sc55_have(io: &mut dyn RomIo) -> [usize; 2] {
    let mut have = [0usize; 2];
    for (m, h) in have.iter_mut().enumerate() {
        *h = SC55_FILES[m].iter().filter(|f| io.sc55_has(f)).count();
    }
    have
}

/// 고르기 줄 하나를 만든다
fn item(label: &str, act: PickAct, ok: bool, cur: bool) -> PickItem {
    let mut it = PickItem::new();
    it.label.set(label);
    (it.act, it.ok, it.cur) = (act, ok, cur);
    it
}

/// 못 고르는 줄의 앞표시 (9.0.23 은 "— 이름  (이유)")
fn dim(t: &mut Txt<96>, name: &str) {
    use core::fmt::Write;
    t.set("- ");
    let _ = t.write_str(name);
}

/// `MidiSound\MT32` 에 CM-32P 롬 네 개(CM-64 의 PCM 쪽)가 다 있나 — 폴더 목록 한 번으로 봄
pub fn cm32p_have(io: &mut dyn RomIo) -> bool {
    let mut seen = 0u8;
    io.mt32_files(&mut |name, _| {
        if let Some(i) = crate::midiload::CM32P_FILES.iter().position(|f| f.eq_ignore_ascii_case(name)) {
            seen |= 1 << i;
        }
    });
    seen == 0x0F
}

/// 기계 종류별 롬 · 음원 고르기 목록 (9.0.23 `mt_dd_sel`). `dev` = 기계 번호, `opt` = 기계의 종류별 설정,
/// `sf` = 지금 고른 SoundFont 파일 이름, `(ctl, pcm)` = 고른 MT-32 롬 파일, `sc55_set` = SC-55 묶음(0 자동 · 1 mkII · 2 원판)
#[allow(clippy::too_many_arguments)] // 9.0.23 mt_dd_sel 이 받는 값을 그대로 넘김(호출이 한 곳이라 묶음 구조체는 이득이 없음)
pub fn build_pick(
    io: &mut dyn RomIo,
    scan: Option<&MtScan>,
    dev: usize,
    kind: u8,
    opt: u8,
    sfs: (&str, &str),
    rom: (&str, &str),
    sc55_set: u8,
) -> Pick {
    let (sf, gs) = sfs; // (GM 음원의 SoundFont, GS 기계의 SoundFont — 비면 GM 쪽과 같은 파일)
    use core::fmt::Write;
    let mut pk = Pick::new(dev);
    pk.title.set(tr(S::PrRomTitle));
    match kind {
        MDK_MT32 => {
            let scan = scan.unwrap_or(&MtScan::EMPTY); // 아직 못 찾았으면 빈 목록 (부르는 쪽이 먼저 `scan` 해 둠)
            let cur = scan.current(rom.0, rom.1);
            for (i, s) in scan.sets[..scan.n].iter().enumerate() {
                // 같은 CM-32L 롬을 CM-64 줄도 쓰므로, 지금 고른 표시는 기계 설정(opt 2 = CM-64)으로 가른다
                let mut it = item("", PickAct::MtSet, s.why == Why::None, cur == Cur::Set(i) && opt != 2);
                let name = if s.label.is_empty() {
                    tr(S::PrRomUnknown)
                } else {
                    s.label
                };
                let mut t = Txt::<96>::new();
                if s.why != Why::None {
                    dim(&mut t, name);
                    let why = if s.why == Why::NoPcm {
                        tr(S::PrRomWhyNopcm)
                    } else {
                        tr(S::PrRomWhyUnknown)
                    };
                    let _ = write!(t, "  ({why})");
                } else {
                    let _ = t.write_str(name);
                    if s.nfiles > 1 {
                        let _ = crate::lang::fill(
                            &mut t,
                            tr(S::PrRomSame),
                            format_args!("{}", s.nfiles),
                        );
                    }
                }
                it.label = t;
                it.a = s.ctl;
                it.b = s.pcm;
                it.opt = s.model;
                pk.push(it);
            }
            // CM-64 = CM-32L 롬 + CM-32P 롬 네 개 (2026-12-28: 따로 고름 — 고르면 기계 설정이 2 가 되고 CM-32P 를 읽어 채널 11~16 을 맡김)
            let cm = cm32p_have(io);
            for (i, s) in scan.sets[..scan.n].iter().enumerate() {
                if s.model != 1 || s.why != Why::None {
                    continue;
                }
                let mut it = item("", PickAct::MtSet, cm, cur == Cur::Set(i) && opt == 2);
                let mut t = Txt::<96>::new();
                if cm {
                    t.set("CM-64  (");
                } else {
                    dim(&mut t, "CM-64  (");
                }
                let _ = t.write_str(if s.label.is_empty() { "CM-32L" } else { s.label });
                let _ = t.write_str(if cm { " + CM-32P)" } else { " + CM-32P ROM ?)" });
                it.label = t;
                (it.a, it.b, it.opt) = (s.ctl, s.pcm, 2);
                pk.push(it);
            }
            if scan.n == 0 {
                pk.push(item(tr(S::PrRomMtNone), PickAct::Info, false, false));
            }
            pk.push(item(
                tr(S::PrRomAuto),
                PickAct::MtAuto,
                true,
                cur == Cur::Auto,
            ));
        }
        MDK_GS => {
            let have = sc55_have(io);
            let sets = [(tr(S::PrRomScMk2), 1u8, 0usize), (tr(S::PrRomScMk1), 2, 1)];
            for (name, set, m) in sets {
                let ok = have[m] >= SC55_NFILE;
                let mut t = Txt::<96>::new();
                if ok {
                    t.set(name);
                } else {
                    dim(&mut t, name);
                    if have[m] == 0 {
                        let _ = write!(t, "  ({})", tr(S::PrRomWhyNofiles));
                    } else {
                        let mut w = Txt::<64>::new();
                        let _ = crate::lang::fill(
                            &mut w,
                            tr(S::PrRomWhyMissing),
                            format_args!("{}/{}", have[m], SC55_NFILE),
                        );
                        let _ = write!(t, "  ({})", w.as_str());
                    }
                }
                let mut it = item("", PickAct::Sc55Set(set), ok, opt == 0 && sc55_set == set);
                it.label = t;
                pk.push(it);
            }
            pk.push(item(
                tr(S::PrRomScAuto),
                PickAct::Sc55Set(0),
                true,
                opt == 0 && sc55_set == 0,
            ));
            // SC-88·88Pro·8850: 펌웨어 파일이 없으면 흐리게 (고를 수 없음)
            let has88 = crate::midiload::SC88_ALIAS[0].iter().chain(crate::midiload::SC88_VL_ALIAS).any(|n| io.has_in("SC88", n));
            let has_p88 = crate::midiload::P88_FILES[0].iter().any(|n| io.has_in("SC88PRO", n));
            let has_p50 = crate::midiload::P50_ALIAS[0].iter().any(|n| io.has_in("SC8850", n));
            let has_p20 = crate::midiload::P20_ALIAS[0].iter().any(|n| io.has_in("SC8820", n));
            let has_880 = has_p88 && ["sc880_control_1.04.bin", "sc880_control.bin"].iter().any(|n| io.has_in("SC880", n));
            let has_sk = has_p88 && ["sk88pro_program_1.01.bin", "sk88pro_program.bin"].iter().any(|n| io.has_in("SK88PRO", n));
            let has_xp = has88 && io.has_in("XPGS", "xpgs_control.bin") && io.has_in("XPGS", "xpgs_wave4.bin");
            let any_in = |io: &mut dyn RomIo, c: &[(&str, &str)]| c.iter().any(|(d, n)| io.has_in(d, n));
            let sc55_waves = (0..3).all(|k| any_in(io, &[("SC55", ["sc55_wave0.bin", "sc55_wave1.bin", "sc55_wave2.bin"][k]), ("SC55", ["sc55_waverom1.bin", "sc55_waverom2.bin", "sc55_waverom3.bin"][k])]));
            let mk2_parts = any_in(io, &[("SC55MK2", "sc55mk2_wave0.bin"), ("SC55", "waverom1.bin")]) && any_in(io, &[("SC55MK2", "sc55mk2_wave1.bin"), ("SC55", "waverom2.bin")]);
            let mk2_int = any_in(io, &[("SC55MK2", "sc55mk2_internal.bin"), ("SC55", "rom1.bin")]);
            let mk2_sm = any_in(io, &[("SC55MK2", "rom_sm.bin"), ("SC55", "rom_sm.bin")]);
            let has_155 = io.has_in("SC155", "sc155_internal.bin") && io.has_in("SC155", "sc155_program_1.00-rev1.bin") && sc55_waves;
            let has_st = io.has_in("SC55ST", "sc55st_program_1.00.bin") && mk2_int && mk2_parts && mk2_sm;
            let has_b55 = io.has_in("SCB55", "scb55_internal.bin") && io.has_in("SCB55", "scb55_program.bin") && mk2_parts;
            let has_jv = crate::midiload::JV_ALIAS.iter().all(|c| c.iter().any(|n| io.has_in("JV1080", n)));
            let has_xv = crate::midiload::XV_ALIAS.iter().all(|c| c.iter().any(|n| io.has_in("XV3080", n)));
            // MV-30: 글꼴(칸 2)은 없어도 됨, 웨이브 A~C(칸 3~5)는 MV30 이나 MT32(CM-64 의 CM-32P 웨이브) 폴더
            let has_mv = crate::midiload::MV_ALIAS.iter().enumerate().filter(|&(k, _)| k != 2).all(|(k, c)| c.iter().any(|n| io.has_in("MV30", n) || ((3..6).contains(&k) && io.has_in("MT32", n))));
            let has_cc = ["scc1a_internal.bin", "scc1a_program_1.30.bin", "scc1a_wave0.bin", "scc1a_wave1.bin", "scc1a_wave2.bin"].iter().all(|n| io.has_in("SCC1A", n));
            for (name, set, ok) in [("SC-88", 3u8, has88), ("SC-88Pro", 4, has_p88), ("SC-8850", 5, has_p50), ("SC-8820", 6, has_p20), ("SC-880", 7, has_880), ("SK-88Pro", 8, has_sk), ("XPGS", 9, has_xp), ("SC-155", 10, has_155), ("SC-55ST", 11, has_st), ("SC-B55", 12, has_b55), ("SCC-1A", 13, has_cc), ("JV-1080", 14, has_jv), ("XV-3080", 15, has_xv), ("MV-30", 16, has_mv)] {
                let mut t = Txt::<96>::new();
                if ok {
                    t.set(name);
                    if (5..=8).contains(&set) || set == 15 {
                        let _ = write!(t, "  ({})", tr(S::PrRomHeavy)); // 일꾼 코어가 모자란 PC 에서는 소리가 줄 수 있다는 알림 (흐리게 하지 않음)
                    }
                } else {
                    dim(&mut t, name);
                    let _ = write!(t, "  ({})", tr(S::PrRomWhyNofiles));
                }
                let mut it = item("", PickAct::Sc55Set(set), ok, opt == 0 && sc55_set == set);
                it.label = t;
                pk.push(it);
            }
            let same = gs.is_empty() || gs == sf; // 9.0.23 `gs_slot`: 이름이 없거나 GM 쪽과 같으면 칸 0 을 같이 씀
            pk.push(item(
                tr(S::PrRomGsSame),
                PickAct::GsSame,
                true,
                opt == 1 && same,
            ));
            let mut got = 0;
            io.sf_files(&mut |nm| {
                if got < PICK_MAX - 5 && nm.len() <= 64 && crate::midicfg::is_sf2(nm) {
                    let mut t = Txt::<96>::new();
                    let _ = write!(t, "GS SoundFont: {nm}");
                    let mut it = item("", PickAct::GsSf, true, opt == 1 && !same && nm == gs);
                    it.label = t;
                    it.a.set(nm);
                    pk.push(it);
                    got += 1;
                }
            });
        }
        _ => {
            // GM: 내장 FM, SoundFont 파일들
            pk.push(item(tr(S::PrRomFm), PickAct::Fm, true, opt == 1));
            let mut got = 0;
            io.sf_files(&mut |nm| {
                if got < PICK_MAX - 2 && nm.len() <= 64 && crate::midicfg::is_sf2(nm) {
                    let mut t = Txt::<96>::new();
                    let _ = write!(t, "SoundFont: {nm}");
                    let mut it = item("", PickAct::Sf, true, opt == 0 && nm == sf);
                    it.label = t;
                    it.a.set(nm);
                    pk.push(it);
                    got += 1;
                }
            });
            if got == 0 {
                pk.push(item(tr(S::PrRomSfNone), PickAct::Info, false, false));
            }
        }
    }
    pk
}

/// 기계 줄의 롬 · 음원 값 글 (9.0.23 `mt_sel_text`). MT-32/GM/GS 만 뜻이 있다
pub fn rom_text(
    scan: Option<&MtScan>,
    kind: u8,
    opt: u8,
    sfs: (&str, &str),
    rom: (&str, &str),
    sc55_set: u8,
    out: &mut Txt<96>,
) {
    let (sf, gs) = sfs;
    match kind {
        MDK_MT32 => match scan.map(|s| (s, s.current(rom.0, rom.1))) {
            _ if rom.0.is_empty() && rom.1.is_empty() => out.set(tr(S::PrRomAutoShort)),
            Some((s, Cur::Set(i))) if !s.sets[i].label.is_empty() => out.set(s.sets[i].label),
            _ => out.set(rom.0),
        },
        MDK_GM => out.set(if opt != 0 {
            tr(S::PrRomFm)
        } else if sf.is_empty() {
            tr(S::PrRomSfNoneShort)
        } else {
            sf
        }),
        MDK_GS => out.set(if opt != 0 {
            if gs.is_empty() || gs == sf {
                tr(S::PrRomGsSame)
            } else {
                gs
            }
        } else {
            match sc55_set {
                1 => tr(S::PrRomScMk2),
                2 => tr(S::PrRomScMk1),
                3 => "SC-88",
                4 => "SC-88Pro",
                5 => "SC-8850",
                6 => "SC-8820",
                7 => "SC-880",
                8 => "SK-88Pro",
                9 => "XPGS",
                10 => "SC-155",
                11 => "SC-55ST",
                12 => "SC-B55",
                13 => "SCC-1A",
                14 => "JV-1080",
                15 => "XV-3080",
                16 => "MV-30",
                _ => tr(S::PrRomAutoShort),
            }
        }),
        _ => out.set(""),
    }
}

/// 롬 폴더 이름 → `MidiSound/<이름>`. 폴더 이름을 따로 적어 두지 않는다 (2026-12-13 점검 30번: 표에 없던 SC8820·SC880·XPGS 등이 늘 흐려져 고를 수 없던 것)
pub fn midi_dir<'a>(dir: &str, out: &'a mut [u8; 32]) -> Option<&'a str> {
    const HEAD: &[u8] = b"MidiSound/";
    let end = HEAD.len() + dir.len();
    out.get_mut(..HEAD.len())?.copy_from_slice(HEAD);
    out.get_mut(HEAD.len()..end)?.copy_from_slice(dir.as_bytes());
    core::str::from_utf8(&out[..end]).ok()
}

