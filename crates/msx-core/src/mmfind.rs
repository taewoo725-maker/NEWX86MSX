// made in Kim.T.W. 수정일 : 2026-11-27
//! MSX 가 주는 **DOS 경로**(`A:\MUSIC\SONG~1.WAV` 처럼 8.3 짧은 이름 조각 또는 긴 이름 그대로)를 **USB 의 실제 파일**로 찾고, 긴 이름을 알려 준다
//! (소리 쪽 09h `find`·07h/08h/0Dh `lfn_hook` — [`crate::mvsnd::MvFile`]).
//!
//! **이 규칙은 우리가 정한 것이다**(9.0.23 의 `find`·`lfn_hook` 구현은 참조 트리에 없어 같다고 말할 수 없음):
//! - 드라이브 글자(`A:`)·앞 `\`는 버리고 **USB 루트 기준**으로 본다. 구분은 `\` 와 `/` 둘 다, `.` 조각은 무시, `..` 은 한 단계 위(맨 위에서는 실패).
//! - 조각마다 폴더 목록([`UsbHost::list_range`]를 32 개씩 이어 받음 — 큰 폴더도 통째로 올리지 않음)에서 **대소문자 무시로 같은 이름**을 먼저 찾고, 없으면
//!   **VFAT 식 짧은 이름**(`MYLONG~1.WAV`)으로 찾는다. 짧은 이름 = 이름이 이미 8.3 이면(글자가 허용 글자이고 몸통 ≤ 8·확장 ≤ 3, 몸통·확장 각각 대문자만 또는 소문자만) 그 대문자,
//!   아니면 정리한 몸통(공백·점 뺌, 허용 안 되는 글자와 비ASCII 는 글자당 `_`, 대문자)의 앞 6 글자 + `~N` + 정리한 확장자 앞 3 글자.
//!   `N` 은 **목록 순서로** 같은 앞 6 글자·같은 확장자인 8.3 아닌 항목 중 몇 번째인가(1 부터). 실제 FAT 의 번호는 만든 순서라 다를 수 있다.
//! - 결과 경로는 호스트가 읽을 수 있는 꼴(`키 + 구분 + 이름 …`, 이름은 목록의 실제 이름).

use crate::mmusb::{NAME_LEN, UsbEnt, UsbHost, UsbVol};

/// 폴더 목록을 한 번에 받는 항목 수
const PAGE: usize = 32;
/// 경로 조각 수 최대
const MAX_COMP: usize = 16;
/// 경로 길이 최대
const PATH: usize = 1024;

/// 찾은 항목
pub struct Found {
    pub size: u32,
    pub is_dir: bool,
    pub name: [u8; NAME_LEN],
    pub nlen: usize,
}

fn slen(s: &[u8]) -> usize {
    s.iter().position(|&c| c == 0).unwrap_or(s.len())
}

/// 이름 조각: 정리한 몸통·확장자(대문자), 8.3 그대로인가
struct Short {
    base: [u8; 260],
    bl: usize,
    ext: [u8; 260],
    el: usize,
    pure: bool,
}

fn legal(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"!#$%&'()-@^_`{}~".contains(&c)
}

/// `raw` 를 정리해 `out` 에 (공백·점 뺌, 허용 안 되는 글자·비ASCII 글자는 글자당 `_`, 대문자). 바뀐 것이 있으면 `true`. 길이는 `out` 이 허용하는 만큼
fn sanitize(raw: &[u8], out: &mut [u8; 260], n: &mut usize) -> bool {
    let mut changed = false;
    *n = 0;
    for &c in raw {
        let o = if c == b' ' || c == b'.' {
            changed = true;
            continue;
        } else if c >= 0x80 {
            changed = true;
            if c & 0xC0 == 0x80 {
                continue; // 한 글자의 이어지는 바이트
            }
            b'_'
        } else if legal(c) {
            c.to_ascii_uppercase()
        } else {
            changed = true;
            b'_'
        };
        if *n < out.len() {
            out[*n] = o;
            *n += 1;
        }
    }
    changed
}

fn mixed_case(s: &[u8]) -> bool {
    s.iter().any(|c| c.is_ascii_lowercase()) && s.iter().any(|c| c.is_ascii_uppercase())
}

fn short_parts(name: &[u8]) -> Short {
    let lead = name.iter().take_while(|&&c| c == b'.').count();
    let rest = &name[lead..];
    let (braw, eraw) = match rest.iter().rposition(|&c| c == b'.') {
        Some(d) => (&rest[..d], &rest[d + 1..]),
        None => (rest, &rest[rest.len()..]),
    };
    let mut s = Short { base: [0; 260], bl: 0, ext: [0; 260], el: 0, pure: false };
    let cb = sanitize(braw, &mut s.base, &mut s.bl);
    let ce = sanitize(eraw, &mut s.ext, &mut s.el);
    s.pure = lead == 0 && !cb && !ce && s.bl >= 1 && s.bl <= 8 && s.el <= 3 && !mixed_case(braw) && !mixed_case(eraw);
    s
}

/// 짧은 이름 조각 `BASE~N.EXT` 를 (접두, N, 확장자) 로 쪼갬. 모양이 아니면 `None`
fn parse_tail(comp: &[u8]) -> Option<(&[u8], u32, &[u8])> {
    let dot = comp.iter().rposition(|&c| c == b'.');
    let (base, ext) = match dot {
        Some(d) => (&comp[..d], &comp[d + 1..]),
        None => (comp, &comp[comp.len()..]),
    };
    let t = base.iter().rposition(|&c| c == b'~')?;
    let digits = &base[t + 1..];
    if digits.is_empty() || digits.len() > 6 || !digits.iter().all(u8::is_ascii_digit) || t == 0 {
        return None;
    }
    let n = digits.iter().fold(0u32, |a, &d| a * 10 + u32::from(d - b'0'));
    if n == 0 {
        return None;
    }
    Some((&base[..t], n, ext))
}

fn found(e: &UsbEnt) -> Found {
    Found { size: e.size, is_dir: e.is_dir, name: e.name, nlen: slen(&e.name) }
}

/// 폴더 `dir` 에서 조각 `comp` 에 맞는 항목
fn find_in<H: UsbHost + ?Sized>(host: &mut H, dir: &[u8], comp: &[u8]) -> Option<Found> {
    let mut up = [0u8; 260];
    let cl = comp.len().min(260);
    for (u, c) in up.iter_mut().zip(comp) {
        *u = c.to_ascii_uppercase();
    }
    let tail = parse_tail(&up[..cl]);
    let mut buf = [UsbEnt::zero(); PAGE];
    let (mut skip, mut k) = (0u32, 0u32);
    let mut cand: Option<Found> = None;
    while let Some((n, consumed)) = host.list_range(dir, skip, &mut buf) {
        for e in &buf[..n] {
            let name = &e.name[..slen(&e.name)];
            if name == b"." || name == b".." {
                continue;
            }
            if name.eq_ignore_ascii_case(comp) {
                return Some(found(e));
            }
            if let Some((prefix, want, cext)) = tail
                && cand.is_none()
            {
                let s = short_parts(name);
                if !s.pure && s.bl >= prefix.len() && s.base[..prefix.len()] == *prefix && s.ext[..s.el.min(3)] == *cext {
                    k += 1;
                    if k == want {
                        cand = Some(found(e));
                    }
                }
            }
        }
        skip += consumed;
        if n < PAGE || consumed == 0 {
            break; // 한 쪽을 다 채우지 못했으면 폴더 끝
        }
    }
    cand
}

/// DOS 경로 → (결과 경로 길이, 찾은 항목). 결과 경로는 `path` 앞에 (NUL 없이). 못 찾거나 폴더 아닌 조각이 가운데 끼면 `None`
pub fn resolve<H: UsbHost + ?Sized>(host: &mut H, dos: &[u8], path: &mut [u8]) -> Option<(usize, Found)> {
    let dos = if dos.len() >= 2 && dos[1] == b':' { &dos[2..] } else { dos };
    let mut comps = [(0usize, 0usize); MAX_COMP];
    let mut nc = 0usize;
    let mut i = 0usize;
    while i < dos.len() {
        while i < dos.len() && (dos[i] == b'\\' || dos[i] == b'/') {
            i += 1;
        }
        let s = i;
        while i < dos.len() && dos[i] != b'\\' && dos[i] != b'/' {
            i += 1;
        }
        let c = &dos[s..i];
        if c.is_empty() || c == b"." {
            continue;
        }
        if c == b".." {
            nc = nc.checked_sub(1)?;
            continue;
        }
        *comps.get_mut(nc)? = (s, i);
        nc += 1;
    }
    let mut vol = [UsbVol::zero(); 1];
    let key: &[u8] = if host.vols(&mut vol) >= 1 { &vol[0].key[..slen(&vol[0].key)] } else { b"0:" };
    let sep = host.sep();
    let mut cur = [0u8; PATH];
    let mut cl = key.len().min(PATH);
    cur[..cl].copy_from_slice(&key[..cl]);
    let mut last = Found { size: 0, is_dir: true, name: [0; NAME_LEN], nlen: 0 };
    for (k, &(s, e)) in comps[..nc].iter().enumerate() {
        let dir = cur;
        let f = find_in(host, &dir[..cl], &dos[s..e])?;
        if k + 1 < nc && !f.is_dir {
            return None;
        }
        if cl + 1 + f.nlen > PATH {
            return None;
        }
        cur[cl] = sep;
        cur[cl + 1..cl + 1 + f.nlen].copy_from_slice(&f.name[..f.nlen]);
        cl += 1 + f.nlen;
        last = f;
    }
    if cl > path.len() {
        return None;
    }
    path[..cl].copy_from_slice(&cur[..cl]);
    Some((cl, last))
}

