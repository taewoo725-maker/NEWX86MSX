// made in Kim.T.W. 수정일 : 2026-12-30
//! 9.0.23 `.sta` 가져오기 (S-4) — C 판이 저장한 상태 파일(`X86MSXS2` 머리)을 읽어 같은 기종으로 만든 Rust 기계에 덮는다.
//!
//! 9.0.23 파일 = 머리 8 바이트 + 덩이들(`msxstate.c`): 장치마다 **C 구조체 메모리 통째**(`CPU `·`VDP `·`PSG0` …)와 CORE 필드 표 `COR2`
//! (이름·크기·내용), 매퍼 RAM `MRAM`. Rust 는 구조체가 다르므로(영역 메모리·정수 폭·포인터 없음) **필드 이름으로 맞춘다**:
//! [`state_c_tab`](crate::state_c_tab)(= `tools/sta_ref/gen_map.py` 가 C 구조체 배치(clang)와 Rust 상태 필드 목록에서 만든 표)이
//! "Rust 필드 ↔ C 덩이 안 오프셋·크기" 를 담고, 여기서 정수 폭을 바꿔(부호 확장·bool) 덮는다. 같은 기종·같은 매체(롬·카트리지)로 만든 기계여야 한다.
//!
//! 가져오는 것: CPU·VDP·PSG·SN76489·RTC·FDC 레지스터·SCSI·기계 시각·슬롯·매퍼 레지스터·PPI·키 행·마우스·터보 R 등 표에 있는 필드와
//! 주 RAM(`ram` 64 KiB)·매퍼 RAM(`MRAM`), 그리고 9.0.23 처럼 MSX-MUSIC 레지스터(`OPLL` 64 바이트)·MSX-AUDIO 레지스터(`Y895` 256 바이트)·ADPCM 샘플 RAM(`YRAM`)
//! — 9.0.23 도 이 칩들은 구조체를 되살리지 않고 리셋한 뒤 레지스터를 다시 쓴다(`msx_state_fixup`·`msx_state_fixup_audio`).
//! 못 가져오는 것(표에 없음, 보고에 이름): 영역 포인터(롬 위치 — Rust 가 기종에서 다시 만듦), OPL4·OPM·Makoto 같은 음원 칩의 내부(C 는 라이브러리 구조체 통째, Rust 는 자체 구조),
//! 외장 매퍼 RAM(`XRAM` — 이 판에 없는 장치). 옛 판(VDP 판 1~5, CART 판 1·2, COR2 없는 5.2.86 까지의 CORE 통째)은 읽지 않는다 — 9.0.23 COR2 판(5.2.87) 이후 파일만.
//! 내보내기(R → 9.0.23)는 만들지 않았다(보고서 참조).

use crate::machine::Machine;
use crate::msx::{IoObserver, Msx};
use crate::state::{Leaf, Visit};

/// 9.0.23 머리
pub const MAGIC_C: &[u8; 8] = b"X86MSXS2";

/// 표의 C 쪽 위치: 장치 덩이(`[u8;4]` 이름) 안 오프셋·크기, 또는 COR2 필드(이름) 안 오프셋·크기
#[derive(Clone, Copy, Debug)]
pub enum Src {
    Dev(&'static [u8], u32, u32),
    Cor(&'static [u8], u32, u32),
}

#[path = "state_c_tab.rs"]
mod tab;

/// 가져오기 실패
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CError {
    /// 머리가 `X86MSXS2` 가 아님
    NotC,
    /// COR2·MRAM 이 없거나 깨짐 (5.2.86 이전 CORE 통째 형식은 안 읽음)
    Broken,
    /// 이 기계와 다름 (매퍼 RAM 크기)
    Mismatch,
}

/// 가져온 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CReport {
    /// 덮은 필드 수
    pub applied: usize,
    /// 표에 있으나 건너뜀(덩이 판·크기가 다름, 폭 변환 불가) 수
    pub skipped: usize,
    /// 건너뛴 앞 몇 개 이름
    pub first: [[u8; 40]; 4],
}

impl CReport {
    pub fn name(&self, i: usize) -> &str {
        let b = &self.first[i];
        let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        core::str::from_utf8(&b[..n]).unwrap_or("?")
    }
}

const HDR: usize = 12;

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// 덩이 찾기 (9.0.23 `st_find`): 머리 뒤에서. (판, 내용)
fn find<'a>(buf: &'a [u8], tag: &[u8]) -> Option<(u32, &'a [u8])> {
    let mut p = 0usize;
    while p + HDR <= buf.len() {
        let ver = u32le(buf, p + 4)?;
        let len = u32le(buf, p + 8)? as usize;
        if len > buf.len() - p - HDR {
            return None;
        }
        if buf[p..p + 4] == *tag {
            return Some((ver, &buf[p + HDR..p + HDR + len]));
        }
        p += HDR + len + ((4 - (len & 3)) & 3);
    }
    None
}

/// COR2 에서 이름으로 필드 내용
fn cor2_field<'a>(c: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let mut at = 0usize;
    while at < c.len() {
        let nl = usize::from(*c.get(at)?);
        if nl == 0 {
            return None;
        }
        let nm = c.get(at + 1..at + 1 + nl)?;
        let sz = u32le(c, at + 1 + nl)? as usize;
        let d = c.get(at + 5 + nl..at + 5 + nl + sz)?;
        if nm == name {
            return Some(d);
        }
        at += 5 + nl + sz;
    }
    None
}

fn signed(kind: u8) -> bool {
    matches!(kind, 2 | 4 | 6 | 8)
}

struct Imp<'b, 't> {
    file: &'b [u8],
    cor2: &'b [u8],
    tag: [u8; 4],
    path: [u8; 120],
    n: usize,
    marks: [u8; 8],
    depth: usize,
    tmp: &'t mut [u8],
    rep: CReport,
}

impl Imp<'_, '_> {
    fn skip(&mut self, name: &[u8]) {
        if self.rep.skipped < self.rep.first.len() {
            let k = name.len().min(39);
            self.rep.first[self.rep.skipped][..k].copy_from_slice(&name[..k]);
        }
        self.rep.skipped += 1;
    }
}

impl Visit for Imp<'_, '_> {
    fn loading(&self) -> bool {
        true
    }
    fn chunk(&mut self, tag: [u8; 4]) {
        self.tag = tag;
        self.n = 0;
        self.depth = 0;
    }
    fn enter(&mut self, name: &str) {
        if self.depth < self.marks.len() {
            self.marks[self.depth] = self.n as u8;
        }
        self.depth += 1;
        self.add(name);
    }
    fn leave(&mut self) {
        if self.depth > 0 {
            self.depth -= 1;
            if self.depth < self.marks.len() {
                self.n = usize::from(self.marks[self.depth]);
            }
        }
    }
    fn leaf(&mut self, name: &str, l: &mut dyn Leaf) {
        let keep = self.n;
        self.add(name);
        let mut full = [0u8; 120];
        let fl = self.n;
        full[..fl].copy_from_slice(&self.path[..fl]);
        self.n = keep;
        let full = &full[..fl];
        let Some((_, _, src)) = tab::MAP.iter().find(|(t, p, _)| *t == self.tag && *p == full) else { return };
        // C 쪽 바이트
        let (data, off, size) = match *src {
            Src::Dev(ct, off, size) => {
                let Some((_, dsz, dver)) = tab::DEV_VER.iter().find(|d| d.0 == *ct.first_chunk::<4>().unwrap_or(&[0; 4])).map(|d| (d.1, d.2, d.3)) else {
                    return self.skip(full);
                };
                let Some((v, d)) = find(self.file, ct) else { return self.skip(full) };
                if v != dver || d.len() != dsz as usize {
                    return self.skip(full);
                }
                (d, off as usize, size as usize)
            }
            Src::Cor(name, off, size) => {
                let Some(d) = cor2_field(self.cor2, name) else { return self.skip(full) };
                (d, off as usize, size as usize)
            }
        };
        let Some(src) = data.get(off..off + size) else { return self.skip(full) };
        let (cnt, rs) = (l.count(), l.elem());
        let cs = if cnt != 0 && size % cnt == 0 { size / cnt } else { rs };
        if cnt == 0 || size < cnt * cs || !matches!(cs, 1 | 2 | 4 | 8) {
            return self.skip(full);
        }
        if cs == rs && l.kind() != 9 {
            l.get(&src[..cnt * rs]);
            self.rep.applied += 1;
            return;
        }
        if l.kind() == 10 && cs != 8 || cnt * rs > self.tmp.len() {
            return self.skip(full);
        }
        let (kind, sg) = (l.kind(), signed(l.kind()));
        for i in 0..cnt {
            let e = &src[i * cs..(i + 1) * cs];
            let mut raw = 0u64;
            for (k, &b) in e.iter().enumerate() {
                raw |= u64::from(b) << (8 * k);
            }
            if sg && cs < 8 && raw >> (cs * 8 - 1) & 1 != 0 {
                raw |= u64::MAX << (cs * 8);
            }
            if kind == 9 {
                raw = u64::from(raw != 0);
            }
            self.tmp[i * rs..(i + 1) * rs].copy_from_slice(&raw.to_le_bytes()[..rs]);
        }
        l.get(&self.tmp[..cnt * rs]);
        self.rep.applied += 1;
    }
}

impl Imp<'_, '_> {
    fn add(&mut self, s: &str) {
        if self.n > 0 && self.n < self.path.len() {
            self.path[self.n] = b'.';
            self.n += 1;
        }
        for &c in s.as_bytes() {
            if self.n < self.path.len() {
                self.path[self.n] = c;
                self.n += 1;
            }
        }
    }
}

/// 9.0.23 `.sta` 파일인가
pub fn is_c_state(file: &[u8]) -> bool {
    file.starts_with(MAGIC_C)
}

/// 9.0.23 `.sta` 의 머리 덩이 `FEHD` 내용 (`StHeader` — 기종·슬롯마다 롬 경로·특수 번호·디스크·테이프·하드·속도). 판이 1 이 아니면 `None`
/// (9.0.23 `state_load_from`: `hv != ST_FEHD_VER` 이면 "not a state file")
pub fn c_header(file: &[u8]) -> Option<&[u8]> {
    let (v, d) = find(file.strip_prefix(MAGIC_C.as_slice())?, b"FEHD")?;
    (v == 1).then_some(d)
}

/// 9.0.23 `.sta` 의 기계 상태를 `m` 에 덮는다. `file` = 파일 전체(머리 포함), `tmp` = 폭 변환 작업 자리(16 KiB 이상 — 가장 큰 변환 필드 8 KiB).
/// 같은 기종·같은 카트리지로 만든 기계여야 한다(껍데기가 기종·매체를 먼저 맞춤). 실패하면(`Err`) 기계는 바뀌지 않는다.
pub fn import<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, file: &[u8], tmp: &mut [u8]) -> Result<CReport, CError> {
    if !is_c_state(file) {
        return Err(CError::NotC);
    }
    let buf = &file[8..];
    let (cv, cor2) = find(buf, b"COR2").ok_or(CError::Broken)?;
    if cv != 1 {
        return Err(CError::Broken);
    }
    let (mv, mram) = find(buf, b"MRAM").ok_or(CError::Broken)?;
    let ram = cor2_field(cor2, b"ram").ok_or(CError::Broken)?;
    if mv != 1 || ram.len() != 65536 {
        return Err(CError::Broken);
    }
    // 같은 기계인가: 매퍼 RAM 크기
    let msz = cor2_field(cor2, b"mram_size").and_then(|d| u32le(d, 0)).ok_or(CError::Broken)?;
    if msz != m.dev.sys.mapper.size || mram.len() < msz as usize {
        return Err(CError::Mismatch);
    }
    let mut imp = Imp { file: buf, cor2, tag: [0; 4], path: [0; 120], n: 0, marks: [0; 8], depth: 0, tmp, rep: CReport { applied: 0, skipped: 0, first: [[0; 40]; 4] } };
    crate::state::visit(m, &mut imp);
    let rep = imp.rep;
    // 주 RAM·매퍼 RAM (영역 블록으로)
    for b in 0..8usize {
        let s = &ram[b * 8192..(b + 1) * 8192];
        m.mem.block_mut(m.dev.sys.ram_first + b as u16).copy_from_slice(s);
    }
    for b in 0..(msz / 8192) as usize {
        let s = &mram[b * 8192..(b + 1) * 8192];
        m.mem.block_mut(m.dev.sys.mapper.first + b as u16).copy_from_slice(s);
    }
    // 슬롯·매퍼 레지스터가 바뀌었으니 칸 표를 다시
    m.dev.sys.mapper.map(&mut m.mem);
    // 카트리지의 뱅크와 DOS2 롬 뱅크도 불러온 값으로 (안 하면 불러온 뒤 첫 뱅크 쓰기 전까지 처음 뱅크를 읽는다)
    for c in m.dev.slots.carts.iter().flatten() {
        c.map(&mut m.mem);
    }
    m.dev.dos2_map(&mut m.mem);
    m.remap();
    m.dev.state_fixup();
    crate::msx::net_reapply(m);
    // 소리 칩 레지스터·ADPCM RAM (9.0.23 msx_st_load: OPLL·Y895 덩이는 판 1·크기가 맞을 때만, 아니면 0 — 대조 점검 33번).
    // XRAM(외장 매퍼 RAM 카트리지의 두 번째 매퍼)은 이 판에 그 장치가 없어 읽지 않음 (9.0.23 도 m->xram 이 없으면 버림)
    let mut opll = [0u8; 64];
    if let Some((1, d)) = find(buf, b"OPLL")
        && d.len() == opll.len()
    {
        opll.copy_from_slice(d);
    }
    let mut y895 = [0u8; 256];
    if let Some((1, d)) = find(buf, b"Y895")
        && d.len() == y895.len()
    {
        y895.copy_from_slice(d);
    }
    let audio_on = cor2_field(cor2, b"audio_on").is_some_and(|d| d.iter().any(|&b| b != 0));
    let yram = find(buf, b"YRAM").filter(|(v, _)| *v == 1).map(|(_, d)| d);
    m.dev.c_sound_fixup(&opll, &y895, audio_on, yram);
    Ok(rep)
}

