// made in Kim.T.W. 수정일 : 2026-12-05
//! 매체 동작의 순수한 부분 (3차 B2, 9.0.23 `fe_state.inc` `disk_next`·`fe.c` `A_TAPE_*`·`A_DISK*_WP`·`A_HD_*`):
//! "다음 디스크"가 같은 폴더에서 고를 이미지 이름. 파일 읽기·드라이브에 넣기는 `main.rs` 의 동작 처리가 한다.
//!
//! 0. (새로 더함, 2026-12-05) 맥이 남긴 `._` 찌꺼기 파일은 보지 않는다. 이름에 TOSEC 식 `(Disk 2 of 3)`·`(Side B)`·`(Part 2)` 가
//!    있으면 그 앞 제목과 "of M" 이 같은 파일끼리 한 묶음 — 뒤에 붙은 `[a]`·`[cr ...]` 변종 표시나 `(Game Disk)` 같은 설명이 달라도 된다.
//!    다음 번호가 여럿이면 뒤 글이 똑같은 것, 그다음 변종 표시가 가장 비슷한 것, 그다음 짧은 이름. (모은 이름 23,382 개로 시험:
//!    9.0.23 규칙은 TOSEC 묶음 1,662 곳 중 495 곳에서 다른 변종·다른 게임으로 갔음 → 0 곳)
//!
//! 아래 1~3 은 9.0.23 그대로 (C 를 잘라 만든 기준 도구 `tools\disknext_ref` 와 같은 답):
//! 1. 이름 속 번호 자리(오른쪽부터 — 숫자 덩어리, 또는 홀로 떨어진 알파벳 한 글자)를 하나씩 보며, 그 자리만 다르고 앞·뒤가 같은
//!    디스크 파일(`.dsk`·`.di1`·`.di2`·압축)이 둘 이상이면 그 번호 차례로 다음(끝이면 처음). "Disk 1 of 6" → "Disk 2 of 6", "Side A" → "Side B".
//! 2. 없으면 이름순(대소문자 무시)으로 다음, 끝이면 처음.
//! 3. 고른 것이 지금 것이면 "다음 디스크 없음".

use io_svc::dirent::{self, Kind};

/// 다음 디스크 고르기 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextDisk<'a> {
    /// 이 이름(같은 폴더 안)·크기
    Name(&'a str, u64),
    /// 폴더에 다른 디스크가 없음 (9.0.23 `S_DISK_NO_NEXT`)
    NoNext,
    /// 디스크 파일이 하나도 없음 (아무 일 없음)
    None,
}

fn lower(c: u8) -> u8 {
    c.to_ascii_lowercase()
}

fn alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

/// 9.0.23 `ext_is(nm, "dsk", "di1", "di2") || is_zip(nm)` (`is_zip`: .zip·.7z·.arj·.pma·.lzh·.lha·.lzs)
pub fn is_disk_or_archive(n: &str) -> bool {
    let b = n.as_bytes();
    let ext = match n.rfind('.') {
        Some(i) => &b[i + 1..],
        None => return false,
    };
    let eq =
        |e: &str| ext.len() == e.len() && ext.iter().zip(e.bytes()).all(|(&x, y)| lower(x) == y);
    let k = b.len();
    let z7 = k > 3 && b[k - 3] == b'.' && b[k - 2] == b'7' && b[k - 1] | 32 == b'z';
    eq("dsk")
        || eq("di1")
        || eq("di2")
        || z7
        || ["zip", "arj", "pma", "lzh", "lzs", "lha"]
            .iter()
            .any(|e| k > 4 && b[k - 4] == b'.' && eq(e))
}

/// 9.0.23 `name_cmp` (대소문자 무시, 바이트 차)
pub fn name_cmp(a: &str, b: &str) -> i32 {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    while i < a.len() && i < b.len() && lower(a[i]) == lower(b[i]) {
        i += 1;
    }
    i32::from(a.get(i).map_or(0, |&c| lower(c))) - i32::from(b.get(i).map_or(0, |&c| lower(c)))
}

/// 묶음 번호 칸 수 한도 (몇째·모두 몇 장 셀 때)
const SET_MAX: usize = 32;

/// 서로 다른 번호 모음 (작은 고정 배열)
struct Vals {
    v: [i64; SET_MAX],
    n: usize,
}

impl Vals {
    fn new() -> Self {
        Self {
            v: [0; SET_MAX],
            n: 0,
        }
    }
    fn add(&mut self, x: i64) {
        if self.n < SET_MAX && !self.v[..self.n].contains(&x) {
            self.v[self.n] = x;
            self.n += 1;
        }
    }
    /// `cur` 가 몇째(1 부터)·모두 몇 장
    fn pos(&self, cur: i64) -> (u8, u8) {
        let below = self.v[..self.n].iter().filter(|&&x| x < cur).count();
        ((below + 1).min(255) as u8, self.n.min(255) as u8)
    }
}

/// 같은 낱말인가 (대소문자 무시)
fn eq_ic(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| lower(*x) == lower(*y))
}

/// TOSEC 식 묶음 자리 `(Disk 2 of 3)`·`(Disc A)`·`(Side B)`·`(Part 2/3)` — 이름에서 마지막 것:
/// (여는 괄호 자리, 닫는 괄호 다음 자리, 번호 값, "of" 뒤 숫자 글)
fn set_token(n: &str) -> Option<(usize, usize, i64, &str)> {
    let b = n.as_bytes();
    let mut found = None;
    for (open, _) in n.match_indices('(') {
        let mut i = open + 1;
        let word = b[i..]
            .iter()
            .take_while(|c| c.is_ascii_alphabetic())
            .count();
        if !["disk", "disc", "side", "part"]
            .iter()
            .any(|w| eq_ic(&b[i..i + word], w.as_bytes()))
        {
            continue;
        }
        i += word;
        while i < b.len() && b[i] == b' ' {
            i += 1;
        }
        let d = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        let v = if d > 0 {
            let v = b[i..i + d].iter().fold(0i64, |v, &c| {
                v.saturating_mul(10).saturating_add(i64::from(c - b'0'))
            });
            i += d;
            v
        } else if i < b.len()
            && b[i].is_ascii_alphabetic()
            && b.get(i + 1).is_some_and(|c| !c.is_ascii_alphanumeric())
        {
            i += 1;
            1000 + i64::from(lower(b[i - 1]))
        } else {
            continue;
        };
        // "of M" / "/M" (있으면)
        let mut j = i;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        let mut of = "";
        let k = if b[j..].len() >= 2 && eq_ic(&b[j..j + 2], b"of") {
            j + 2
        } else if b.get(j) == Some(&b'/') {
            j + 1
        } else {
            usize::MAX
        };
        if k != usize::MAX {
            let mut k = k;
            while k < b.len() && b[k] == b' ' {
                k += 1;
            }
            let m = b[k..].iter().take_while(|c| c.is_ascii_digit()).count();
            if m > 0 {
                of = &n[k..k + m];
                i = k + m;
            }
        }
        if b.get(i) == Some(&b')') {
            found = Some((open, i + 1, v, of));
        }
    }
    found
}

/// `[...]` 변종 표시들
fn tags(s: &str) -> impl Iterator<Item = &str> + '_ {
    s.split('[')
        .skip(1)
        .filter_map(|t| t.split_once(']').map(|(a, _)| a))
}

/// 두 뒤 글의 변종 표시가 얼마나 다른가 (한쪽에만 있는 표시 수)
fn tag_diff(a: &str, b: &str) -> usize {
    let only = |x: &str, y: &str| {
        tags(x)
            .filter(|t| !tags(y).any(|u| eq_ic(t.as_bytes(), u.as_bytes())))
            .count()
    };
    only(a, b) + only(b, a)
}

/// TOSEC 식 묶음에서 다음 장: (고른 것, (지금 몇째, 모두 몇 장))
fn tosec_next<'p>(packed: &'p [u8], cur: &str) -> Option<(dirent::Entry<'p>, (u8, u8))> {
    let (cs, ce, cv, cof) = set_token(cur)?;
    let title = cur[..cs].trim_end().as_bytes();
    let rest = &cur[ce..];
    let same_set = |n: &'p str| {
        let (s, e, v, of) = set_token(n)?;
        (eq_ic(n[..s].trim_end().as_bytes(), title) && of == cof).then_some((v, &n[e..]))
    };
    let mut vals = Vals::new();
    let (mut first, mut later) = (i64::MAX, i64::MAX);
    for e in files(packed) {
        if let Some((v, _)) = same_set(e.name) {
            vals.add(v);
            first = first.min(v);
            if v > cv {
                later = later.min(v);
            }
        }
    }
    if vals.n < 2 {
        return None;
    }
    let want = if later != i64::MAX { later } else { first };
    // 그 번호 가운데: 뒤 글이 같은 것 → 변종 표시가 비슷한 것 → 짧은 이름 → 이름순
    let rank = |n: &str, r: &str| {
        (
            !eq_ic(r.as_bytes(), rest.as_bytes()),
            tag_diff(r, rest),
            n.len(),
        )
    };
    let mut best: Option<dirent::Entry<'p>> = None;
    for e in files(packed) {
        if let Some((v, r)) = same_set(e.name)
            && v == want
            && best.is_none_or(|b| {
                let (rb, rn) = (
                    rank(b.name, same_set(b.name).map_or("", |x| x.1)),
                    rank(e.name, r),
                );
                rn < rb || rn == rb && name_cmp(e.name, b.name) < 0
            })
        {
            best = Some(e);
        }
    }
    best.map(|b| (b, vals.pos(cv)))
}

/// 폴더의 디스크 파일들 (`._` 찌꺼기 빼고)
fn files(packed: &[u8]) -> impl Iterator<Item = dirent::Entry<'_>> {
    dirent::entries(packed)
        .filter(|e| e.kind == Kind::File && is_disk_or_archive(e.name) && !e.name.starts_with("._"))
}

/// 폴더 목록 꾸러미(`io_svc::dirent`, `packed`)에서 지금 디스크 `cur`(파일 이름만) 다음 것을 고른다 (9.0.23 `disk_next` + TOSEC 묶음)
pub fn next_disk<'p>(packed: &'p [u8], cur: &str) -> NextDisk<'p> {
    find(packed, cur).0
}

/// 지금 디스크가 묶음의 몇째·모두 몇 장인가 (묶음이 아니면 (1, 1)) — 디스크 창의 보관함 그림
pub fn disk_set(packed: &[u8], cur: &str) -> (u8, u8) {
    find(packed, cur).1
}

fn find<'p>(packed: &'p [u8], cur: &str) -> (NextDisk<'p>, (u8, u8)) {
    if let Some((b, set)) = tosec_next(packed, cur) {
        return (
            if b.name == cur {
                NextDisk::NoNext
            } else {
                NextDisk::Name(b.name, b.size)
            },
            set,
        );
    }
    let mut set = (1, 1);
    let files = || files(packed);
    let c = cur.as_bytes();
    let cl = c.len();
    let mut de = cl;
    while de > 0 && c[de - 1] != b'.' {
        de -= 1;
    }
    let base_end = if de > 0 { de - 1 } else { cl };
    let mut best: Option<dirent::Entry<'p>> = None;
    let mut e = base_end;
    while e > 0 && best.is_none() {
        // 오른쪽부터 토큰: 숫자 덩어리, 또는 홀로 떨어진 알파벳 한 글자 (Disk A / Side B / (C))
        let mut isnum = false;
        while e > 0 {
            let ch = c[e - 1];
            if ch.is_ascii_digit() {
                isnum = true;
                break;
            }
            if ch.is_ascii_alphabetic()
                && (e - 1 == 0 || !alnum(c[e - 2]))
                && (e >= cl || !alnum(c[e]))
            {
                break;
            }
            e -= 1;
        }
        if e == 0 {
            break;
        }
        let mut b = e - 1;
        if isnum {
            b = e;
            while b > 0 && c[b - 1].is_ascii_digit() {
                b -= 1;
            }
        }
        let curn: i64 = if isnum {
            c[b..e].iter().fold(0i64, |v, &d| {
                v.wrapping_mul(10).wrapping_add(i64::from(d - b'0'))
            })
        } else {
            i64::from(lower(c[b]))
        };
        let (mut bestn, mut firstn, mut cnt) = (-1i64, -1i64, 0);
        let (mut besti, mut firsti): (Option<dirent::Entry<'p>>, Option<dirent::Entry<'p>>) =
            (None, None);
        let mut vals = Vals::new();
        for ent in files() {
            let nm = ent.name.as_bytes();
            let nl = nm.len();
            if (0..b).any(|k| k >= nl || lower(nm[k]) != lower(c[k])) {
                continue; // 앞부분 같음
            }
            let mut q = b;
            let mut v: i64 = 0;
            if isnum {
                let mut nd = 0;
                while q < nl && nm[q].is_ascii_digit() {
                    v = v.wrapping_mul(10).wrapping_add(i64::from(nm[q] - b'0'));
                    q += 1;
                    nd += 1;
                }
                if nd == 0 {
                    continue;
                }
            } else {
                if q >= nl || !nm[q].is_ascii_alphabetic() || (q + 1 < nl && alnum(nm[q + 1])) {
                    continue;
                }
                v = i64::from(lower(nm[q]));
                q += 1;
            }
            if nl - q != cl - e {
                continue; // 뒷부분 길이 같음
            }
            if (0..cl - e).any(|k| lower(nm[q + k]) != lower(c[e + k])) {
                continue;
            }
            cnt += 1;
            vals.add(v);
            if firsti.is_none() || v < firstn {
                firstn = v;
                firsti = Some(ent);
            }
            if v > curn && (besti.is_none() || v < bestn) {
                bestn = v;
                besti = Some(ent);
            }
        }
        if cnt >= 2 {
            best = besti.or(firsti);
            set = vals.pos(curn);
            break;
        }
        e = b;
    }
    if best.is_none() {
        let mut first: Option<dirent::Entry<'p>> = None;
        for ent in files() {
            if first.is_none_or(|f| name_cmp(ent.name, f.name) < 0) {
                first = Some(ent);
            }
            if name_cmp(ent.name, cur) > 0 && best.is_none_or(|bb| name_cmp(ent.name, bb.name) < 0)
            {
                best = Some(ent);
            }
        }
        best = best.or(first);
    }
    let r = match best {
        None => NextDisk::None,
        Some(b) if b.name == cur => NextDisk::NoNext,
        Some(b) => NextDisk::Name(b.name, b.size),
    };
    (r, if set.1 > 1 { set } else { (1, 1) })
}

/// 경로를 폴더와 파일 이름으로 (`/`·`\` 마지막에서)
pub fn split_path(p: &str) -> (&str, &str) {
    match p.rfind(['/', '\\']) {
        Some(i) => (&p[..i], &p[i + 1..]),
        None => ("", p),
    }
}

