// made in Kim.T.W. 수정일 : 2026-12-29
//! 치트 찾기: RAM 을 "지금 몇 / 늘었다 / 줄었다 / 그대로 / 바뀌었다" 로 좁혀 가고, 고른 자리를 고정한다.
//! 자리(`off`)는 RAM 처음부터의 바이트 수. 버퍼는 부르는 쪽이 준다 (할당 없음). 장면마다 하는 일은 고정 쓰기뿐이다.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    /// 화면에 보이는 숫자 (그대로 또는 BCD)
    Is(u8),
    Up,
    Down,
    Same,
    Changed,
}

fn bcd(v: u8) -> Option<u8> {
    (v < 100).then_some(((v / 10) << 4) | (v % 10))
}

impl Filter {
    fn keeps(self, old: u8, new: u8, first: bool) -> bool {
        match self {
            Self::Is(v) => new == v || bcd(v) == Some(new),
            _ if first => true,
            Self::Up => new > old,
            Self::Down => new < old,
            Self::Same => new == old,
            Self::Changed => new != old,
        }
    }
}

/// 찾는 중의 상태
pub struct Search<'b> {
    prev: &'b mut [u8],
    cand: &'b mut [u64],
    len: usize,
    count: usize,
    /// 좁힌 횟수 (0 = 아직)
    steps: u32,
}

impl<'b> Search<'b> {
    /// `prev` 는 RAM 크기만큼, `cand` 는 그 64 분의 1 (올림)
    pub fn new(prev: &'b mut [u8], cand: &'b mut [u64]) -> Self {
        Self { prev, cand, len: 0, count: 0, steps: 0 }
    }

    pub fn reset(&mut self) {
        (self.len, self.count, self.steps) = (0, 0, 0);
    }

    pub fn steps(&self) -> u32 {
        self.steps
    }

    /// 남은 후보 수
    pub fn count(&self) -> usize {
        self.count
    }

    /// 한 번 좁힘. 처음이면 RAM 전부에서 시작. 돌려줌 = 남은 수
    pub fn step(&mut self, ram: &[u8], f: Filter) -> usize {
        let len = ram.len().min(self.prev.len()).min(self.cand.len() * 64);
        let first = self.steps == 0 || len != self.len;
        if first {
            self.len = len;
            self.cand.fill(0);
            for i in 0..len {
                self.cand[i / 64] |= 1 << (i % 64);
            }
            self.steps = 0;
        }
        let mut count = 0;
        for w in 0..len.div_ceil(64) {
            let mut bits = self.cand[w];
            while bits != 0 {
                let b = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let i = w * 64 + b;
                if f.keeps(self.prev[i], ram[i], first) {
                    count += 1;
                } else {
                    self.cand[w] &= !(1 << b);
                }
            }
        }
        self.prev[..len].copy_from_slice(&ram[..len]);
        self.steps += 1;
        self.count = count;
        count
    }

    /// 후보 자리를 앞에서부터 `out` 에. 돌려줌 = 담은 수
    pub fn list(&self, out: &mut [u32]) -> usize {
        let mut n = 0;
        if self.steps == 0 {
            return 0;
        }
        for (w, &word) in self.cand.iter().take(self.len.div_ceil(64)).enumerate() {
            let mut bits = word;
            while bits != 0 && n < out.len() {
                out[n] = (w * 64 + bits.trailing_zeros() as usize) as u32;
                n += 1;
                bits &= bits - 1;
            }
            if n == out.len() {
                break;
            }
        }
        n
    }
}

/// 저장한 치트 수
pub const CHEAT_MAX: usize = 32;

/// 저장한 자리 하나 (이름 붙인 값)
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Cheat {
    pub off: u32,
    /// 고정할 값
    pub value: u8,
    /// 고정 켜짐
    pub hold: bool,
    /// 이름 (0 끝남)
    pub name: [u8; 24],
}

impl Cheat {
    pub fn name(&self) -> &str {
        let n = self.name.iter().position(|&c| c == 0).unwrap_or(self.name.len());
        core::str::from_utf8(&self.name[..n]).unwrap_or("")
    }
    pub fn set_name(&mut self, s: &str) {
        self.name = [0; 24];
        let mut n = 0;
        for ch in s.chars() {
            let l = ch.len_utf8();
            if n + l > self.name.len() {
                break;
            }
            ch.encode_utf8(&mut self.name[n..n + l]);
            n += l;
        }
    }
}

/// 한 게임의 치트 목록
#[derive(Clone, Copy, Debug)]
pub struct Cheats {
    pub list: [Cheat; CHEAT_MAX],
    pub n: usize,
}

impl Default for Cheats {
    fn default() -> Self {
        Self::new()
    }
}

impl Cheats {
    pub const fn new() -> Self {
        Self { list: [Cheat { off: 0, value: 0, hold: false, name: [0; 24] }; CHEAT_MAX], n: 0 }
    }

    pub fn items(&self) -> &[Cheat] {
        &self.list[..self.n]
    }

    pub fn find(&self, off: u32) -> Option<usize> {
        self.items().iter().position(|c| c.off == off)
    }

    pub fn add(&mut self, c: Cheat) -> Option<usize> {
        if let Some(i) = self.find(c.off) {
            self.list[i] = c;
            return Some(i);
        }
        if self.n == CHEAT_MAX {
            return None;
        }
        self.list[self.n] = c;
        self.n += 1;
        Some(self.n - 1)
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.n {
            self.list.copy_within(i + 1..self.n, i);
            self.n -= 1;
        }
    }

    /// 켜진 것이 있나 (없으면 장면마다 할 일이 없음)
    pub fn holding(&self) -> bool {
        self.items().iter().any(|c| c.hold)
    }

    /// 장면 끝마다: 고정 켜진 자리에 값을 다시 씀
    pub fn apply(&self, ram: &mut [u8]) {
        for c in self.items().iter().filter(|c| c.hold) {
            if let Some(b) = ram.get_mut(c.off as usize) {
                *b = c.value;
            }
        }
    }

    /// 글 파일로: 줄마다 `자리(16진) 값(16진) 고정(0/1) 이름`
    pub fn write_text(&self, w: &mut dyn core::fmt::Write) -> core::fmt::Result {
        for c in self.items() {
            writeln!(w, "{:06X} {:02X} {} {}", c.off, c.value, u8::from(c.hold), c.name())?;
        }
        Ok(())
    }

    pub fn read_text(&mut self, text: &[u8]) {
        self.n = 0;
        for line in text.split(|&b| b == b'\n') {
            let Ok(line) = core::str::from_utf8(line) else { continue };
            let mut it = line.trim_end().splitn(4, ' ');
            let (Some(o), Some(v), Some(h)) = (it.next(), it.next(), it.next()) else { continue };
            let (Ok(off), Ok(value)) = (u32::from_str_radix(o, 16), u8::from_str_radix(v, 16)) else { continue };
            let mut c = Cheat { off, value, hold: h == "1", name: [0; 24] };
            c.set_name(it.next().unwrap_or(""));
            self.add(c);
        }
    }
}

