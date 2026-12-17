// made in Kim.T.W. 수정일 : 2026-12-16
//! 슬롯 확장기 기억: 속성 창의 슬롯마다 3단 스위치 "확장 · 끔(Keep) · 끔(Remove)".
//! 끔(Keep) = 확장기를 뽑아도 안에 꽂은 카트리지를 적어 두었다가 다시 확장하면 그대로 꽂는다. 끔(Remove) = 지운다.
//! 설정 파일에는 `ExpKeep=`(비트 0 = 슬롯 1, 비트 1 = 슬롯 2 가 Keep)과 `ExpCell<슬롯 1·2>_<서브 0~3>=` 를 적는다.
//! 칸 값: 빈 글 = 빈칸, `*번호` = 특수 카트리지 설정 번호, 그 밖 = 롬 파일 경로 (`|번호` 가 붙으면 매퍼)

/// 칸에 적을 수 있는 롬 경로 바이트 수 (설정 값이 통째로 `Copy` 라 작게 — 더 긴 경로는 적지 못함)
pub const PATH: usize = 256;
/// 서브슬롯 수
pub const SUBS: usize = 4;

/// 확장기 칸 하나
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// 특수 카트리지 설정 번호 (0 = 특수 아님)
    pub special: u8,
    /// 롬 카트리지 매퍼 번호 (255 = 자동)
    pub mapper: u8,
    path: [u8; PATH],
    len: u16,
}

impl Cell {
    pub const EMPTY: Self = Self {
        special: 0,
        mapper: 255,
        path: [0; PATH],
        len: 0,
    };

    pub fn special(code: u8) -> Self {
        Self {
            special: code,
            ..Self::EMPTY
        }
    }

    /// 롬 파일. 경로가 비었거나 너무 길면 `None`
    pub fn rom(path: &str, mapper: u8) -> Option<Self> {
        let b = path.as_bytes();
        if b.is_empty() || b.len() > PATH {
            return None;
        }
        let mut c = Self::EMPTY;
        c.path[..b.len()].copy_from_slice(b);
        c.len = b.len() as u16;
        c.mapper = mapper;
        Some(c)
    }

    pub fn path(&self) -> &str {
        core::str::from_utf8(&self.path[..usize::from(self.len)]).unwrap_or("")
    }

    pub fn is_empty(&self) -> bool {
        self.special == 0 && self.len == 0
    }

    fn parse(v: &str) -> Self {
        let v = v.trim();
        if let Some(n) = v.strip_prefix('*') {
            return n.parse().map_or(Self::EMPTY, Self::special);
        }
        let (path, mapper) = match v.rsplit_once('|') {
            Some((p, m)) => (p, m.parse().unwrap_or(255)),
            None => (v, 255),
        };
        Self::rom(path, mapper).unwrap_or(Self::EMPTY)
    }
}

impl core::fmt::Debug for Cell {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Cell({}, {:?}, {})", self.special, self.path(), self.mapper)
    }
}

impl core::fmt::Display for Cell {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.special != 0 {
            write!(f, "*{}", self.special)
        } else if self.mapper != 255 && self.len != 0 {
            write!(f, "{}|{}", self.path(), self.mapper)
        } else {
            f.write_str(self.path())
        }
    }
}

/// 두 카트리지 슬롯의 확장기 기억
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpKeep {
    /// 비트 k = 슬롯 k+1 의 끔이 Keep (아니면 Remove)
    pub keep: u8,
    pub cells: [[Cell; SUBS]; 2],
}

impl Default for ExpKeep {
    fn default() -> Self {
        Self::new()
    }
}

impl ExpKeep {
    pub const fn new() -> Self {
        Self {
            keep: 0,
            cells: [[Cell::EMPTY; SUBS]; 2],
        }
    }

    pub fn clear(&mut self, slot: usize) {
        self.cells[slot] = [Cell::EMPTY; SUBS];
    }

    pub fn has(&self, slot: usize) -> bool {
        self.cells[slot].iter().any(|c| !c.is_empty())
    }

    /// 확장을 바꿀 때 무엇을 다시 꽂을지 정하고 기억을 고친다. `units` = 카트리지 슬롯 1·2 가 놓인 기본 슬롯,
    /// `before`·`after` = 바꾸기 앞뒤의 확장 상태(비트 k = 슬롯 k+1), `live` = 꽂혀 있던 것 (기본 슬롯, 서브슬롯, 적을 수 있으면 내용).
    /// `put` 에 다시 꽂을 것을 채우고, 적지 못해 잃은 개수를 돌려준다
    pub fn replan(
        &mut self,
        units: [Option<usize>; 2],
        before: u8,
        after: u8,
        live: &[Option<(usize, usize, Option<Cell>)>],
        put: &mut [Option<(usize, usize, Cell)>],
    ) -> u32 {
        let mut lost = 0;
        let mut n = 0;
        let mut add = |v| {
            if n < put.len() {
                put[n] = Some(v);
                n += 1;
            }
        };
        let changed = |ps: usize| {
            (0..2).any(|k| units[k] == Some(ps) && (before ^ after) >> k & 1 != 0)
        };
        for &(ps, ss, cell) in live.iter().flatten() {
            if !changed(ps) {
                match cell {
                    Some(c) => add((ps, ss, c)),
                    None => lost += 1,
                }
            }
        }
        for (k, &unit) in units.iter().enumerate() {
            let Some(ps) = unit else { continue };
            let (was, now) = (before >> k & 1 != 0, after >> k & 1 != 0);
            if was && !now {
                self.clear(k);
                if self.keep >> k & 1 != 0 {
                    for &(at, ss, cell) in live.iter().flatten() {
                        if at == ps {
                            match cell {
                                Some(c) => self.cells[k][ss % SUBS] = c,
                                None => lost += 1,
                            }
                        }
                    }
                }
            } else if !was && now {
                for (ss, &c) in self.cells[k].iter().enumerate() {
                    if !c.is_empty() {
                        add((ps, ss, c));
                    }
                }
            }
        }
        lost
    }

    /// 설정 파일 한 줄. 이 모듈의 키면 `true`
    pub fn parse_line(&mut self, key: &str, v: &str) -> bool {
        if key == "ExpKeep" {
            self.keep = v.trim().parse::<u8>().unwrap_or(0) & 3;
            return true;
        }
        let Some(rest) = key.strip_prefix("ExpCell") else {
            return false;
        };
        let b = rest.as_bytes();
        if b.len() == 3 && (b'1'..=b'2').contains(&b[0]) && b[1] == b'_' && (b'0'..=b'3').contains(&b[2])
        {
            self.cells[usize::from(b[0] - b'1')][usize::from(b[2] - b'0')] = Cell::parse(v);
            return true;
        }
        false
    }
}

