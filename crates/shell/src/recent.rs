// made in Kim.T.W. 수정일 : 2026-12-04
//! 최근 파일 목록 — 9.0.23 `kernel/fe_state.inc` 의 `recent_add`·`recent_save`·`recent_load`·`recent_open` 과 `fe.c` 의 `recent_kind_of`·`recent_cart_of`.
//!
//! 종류 셋(0 롬 · 1 디스크 · 2 테이프)마다 8 개, 새로 넣은 것이 맨 위, 같은 경로는 맨 위로 올림(9.0.23 `RECENT_N` = 8).
//! 설정 파일 키도 9.0.23 과 같다: `RecentR0`~`7`(롬)·`RecentD0`~`7`(디스크)·`RecentT0`~`7`(테이프) = `경로|이름`.
//! 경로는 9.0.23 꼴(`0:\ROMS\a.rom` — 부팅 USB = `0:`)로 쓰고 읽어서, 두 판의 설정 파일을 서로 옮겨도 목록이 이어진다.
//! R 안에서는 USB 메뉴 꼴(`ROMS/a.rom`)로 가진다. 다른 USB(`1:\` 등)의 경로는 R 메뉴가 열 수 없어 읽을 때 건너뛴다.

/// 종류마다 개수 (9.0.23 `RECENT_N`)
pub const N: usize = 8;
/// 종류 수: 0 롬 · 1 디스크 · 2 테이프
pub const KINDS: usize = 3;
/// 경로 최대(바이트) — USB 메뉴의 경로 칸과 같음
pub const PATH_MAX: usize = io_svc::PATH_MAX;
/// 보이는 이름 최대(바이트)
pub const NAME_MAX: usize = 48;
/// 최근 파일 메뉴 수 (9.0.23 `RECENT_MENUS`: 카트리지 8 칸 + 디스크 A·B + 테이프)
pub const MENUS: u8 = 11;

/// 9.0.23 `recent_kind_of`: 메뉴 번호(0~3 카트리지 1~4, 4·5 디스크 A·B, 6 테이프, 7 카트리지 5, 8~10 카트리지 6~8) → 목록 종류
pub const fn kind_of_menu(k: u8) -> usize {
    if k < 4 || k == 7 || k >= 8 {
        0
    } else if k < 6 {
        1
    } else {
        2
    }
}

/// 9.0.23 `recent_cart_of`: 카트리지용 메뉴 번호 → 카트리지 칸(0~7)
pub const fn cart_of_menu(k: u8) -> u8 {
    if k < 4 {
        k
    } else if k == 7 {
        4
    } else {
        k.saturating_sub(3)
    }
}

/// 카트리지 칸(0~7) → 메뉴 번호 (`cart_of_menu` 의 거꾸로)
pub const fn menu_of_cart(n: u8) -> u8 {
    match n {
        0..=3 => n,
        4 => 7,
        _ => n + 3,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    path: [u8; PATH_MAX],
    plen: u16,
    name: [u8; NAME_MAX],
    nlen: u8,
}

impl Entry {
    const EMPTY: Self = Self {
        path: [0; PATH_MAX],
        plen: 0,
        name: [0; NAME_MAX],
        nlen: 0,
    };

    fn path(&self) -> &str {
        core::str::from_utf8(&self.path[..usize::from(self.plen)]).unwrap_or("")
    }
    fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.nlen)]).unwrap_or("")
    }
}

/// 최근 파일 목록
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recent {
    e: [[Entry; N]; KINDS],
}

impl Default for Recent {
    fn default() -> Self {
        Self::new()
    }
}

/// `s` 를 `max` 바이트 이하로 자른다 (UTF-8 글자 가운데서 자르지 않음 — 9.0.23 `copy_str` 는 바이트로 자르지만 R 은 글자가 깨지지 않게)
fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut n = max;
    while n > 0 && !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}

/// 경로의 파일 이름 부분 (9.0.23 `path_base`: 마지막 `\` 뒤 — R 경로의 `/` 도)
pub fn base(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

impl Recent {
    pub const fn new() -> Self {
        Self {
            e: [[Entry::EMPTY; N]; KINDS],
        }
    }

    /// 9.0.23 `recent_add`: 맨 위에 넣는다. 같은 경로가 있으면 그것을 맨 위로, 없으면 맨 아래 것이 밀려남. 이름이 비면 경로의 파일 이름.
    /// 경로가 비었거나 너무 길면 넣지 않고 `false`.
    pub fn add(&mut self, kind: usize, path: &str, name: &str) -> bool {
        if kind >= KINDS || path.is_empty() || path.len() > PATH_MAX {
            return false;
        }
        let l = &mut self.e[kind];
        let at = l.iter().position(|x| x.path() == path).unwrap_or(N - 1);
        for i in (1..=at).rev() {
            l[i] = l[i - 1];
        }
        let nm = cut(if name.is_empty() { base(path) } else { name }, NAME_MAX);
        let mut e = Entry::EMPTY;
        e.path[..path.len()].copy_from_slice(path.as_bytes());
        e.plen = path.len() as u16;
        e.name[..nm.len()].copy_from_slice(nm.as_bytes());
        e.nlen = nm.len() as u8;
        l[0] = e;
        true
    }

    /// `kind` 의 `i` 번째 (경로, 이름). 비었으면 `None`.
    pub fn get(&self, kind: usize, i: usize) -> Option<(&str, &str)> {
        let e = self.e.get(kind)?.get(i)?;
        (e.plen > 0).then(|| (e.path(), e.name()))
    }

    /// 들어 있는 개수
    pub fn count(&self, kind: usize) -> usize {
        self.e
            .get(kind)
            .map_or(0, |l| l.iter().filter(|x| x.plen > 0).count())
    }

    /// 9.0.23 `recent_load`: `k` = 키에서 `Recent` 뒤(`R0` 등), `v` = `경로|이름`. 이 목록의 키였으면 `true`.
    /// 9.0.23 처럼 키가 틀리면 무시, 경로가 칸보다 길면 그 줄을 버림, `|` 가 없으면 이름 = 경로의 파일 이름.
    pub fn load_key(&mut self, k: &str, v: &str) -> bool {
        let kb = k.as_bytes();
        let kind = match kb.first() {
            Some(b'R') => 0,
            Some(b'D') => 1,
            Some(b'T') => 2,
            _ => return false,
        };
        if kb.len() != 2 || !(b'0'..b'0' + N as u8).contains(&kb[1]) {
            return false;
        }
        let i = usize::from(kb[1] - b'0');
        let (p, name) = match v.split_once('|') {
            Some((p, n)) => (p, Some(n)),
            None => (v, None),
        };
        let mut buf = [0u8; PATH_MAX];
        let Some(n) = from_c_path(p, &mut buf) else {
            return true;
        };
        let path = core::str::from_utf8(&buf[..n]).unwrap_or("");
        let nm = cut(name.unwrap_or_else(|| base(path)), NAME_MAX);
        let e = &mut self.e[kind][i];
        *e = Entry::EMPTY;
        e.path[..n].copy_from_slice(&buf[..n]);
        e.plen = n as u16;
        e.name[..nm.len()].copy_from_slice(nm.as_bytes());
        e.nlen = nm.len() as u8;
        true
    }

    /// 9.0.23 `recent_save`: 쓸 줄을 `f(키, 값)` 으로 넘긴다(빈 칸은 건너뜀). `f` 가 `None` 이면 멈추고 `None`.
    pub fn lines(&self, mut f: impl FnMut(&str, &str) -> Option<()>) -> Option<()> {
        const KC: [u8; KINDS] = *b"RDT";
        for (k, l) in self.e.iter().enumerate() {
            for (i, e) in l.iter().enumerate() {
                if e.plen == 0 {
                    continue;
                }
                let mut key = *b"RecentR0";
                key[6] = KC[k];
                key[7] = b'0' + i as u8;
                let mut v = [0u8; 3 + PATH_MAX + 1 + NAME_MAX];
                let mut n = to_c_path(e.path(), &mut v);
                v[n] = b'|';
                n += 1;
                v[n..n + usize::from(e.nlen)].copy_from_slice(&e.name[..usize::from(e.nlen)]);
                n += usize::from(e.nlen);
                f(
                    core::str::from_utf8(&key).unwrap_or(""),
                    core::str::from_utf8(&v[..n]).unwrap_or(""),
                )?;
            }
        }
        Some(())
    }
}

/// R 경로(`ROMS/a.rom`) → 9.0.23 꼴(`0:\ROMS\a.rom`). 쓴 바이트 수 (`out` 은 3 + `PATH_MAX` 이상)
fn to_c_path(p: &str, out: &mut [u8]) -> usize {
    out[..3].copy_from_slice(b"0:\\");
    let mut n = 3;
    for &c in p.as_bytes().iter().take(PATH_MAX) {
        out[n] = if c == b'/' { b'\\' } else { c };
        n += 1;
    }
    n
}

/// 9.0.23 꼴(`0:\ROMS\a.rom`) → R 경로(`ROMS/a.rom`). 부팅 USB(`0:`) 가 아니거나 비었거나 너무 길면 `None`.
/// 앞에 드라이브가 없는 글(R 이 예전에 쓴 꼴 등)은 그대로 경로로 본다.
fn from_c_path(p: &str, out: &mut [u8; PATH_MAX]) -> Option<usize> {
    let b = p.as_bytes();
    let rest = if b.len() >= 2 && b[1] == b':' {
        if b[0] != b'0' {
            return None;
        }
        &b[2..]
    } else {
        b
    };
    let rest = rest
        .strip_prefix(b"\\")
        .or_else(|| rest.strip_prefix(b"/"))
        .unwrap_or(rest);
    if rest.is_empty() || rest.len() > PATH_MAX {
        return None;
    }
    for (o, &c) in out.iter_mut().zip(rest) {
        *o = if c == b'\\' { b'/' } else { c };
    }
    Some(rest.len())
}

