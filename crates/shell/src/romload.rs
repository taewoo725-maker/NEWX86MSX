// made in Kim.T.W. 수정일 : 2026-12-04
//! 설정 창 소리 탭에서 처음 켜는 MoonSound·Makoto 의 롬을 **MSX 를 돌리면서 뒤에서** 읽는 차례 (장치 접근이 없어 호스트에서 시험).
//!
//! - [`Wants`]: 켜 달라고 했지만 롬이 아직 안 온 장치. 스위치를 누를 때 지금 할 일([`Plan`])과 미룰 일을 가르고, 창에는 켠 것처럼 보인다(다시 누르면 취소).
//! - [`Fetch`]: 후보 파일을 앞에서부터 크기 → 조각 읽기. [`reply`]: 넘겨받은 USB 의 완료를 어떻게 볼지. [`Rest`]: 펌웨어 길에서 오래 걸린 조각 뒤의 쉼.
//!
//! 읽기 자체와 장치 켜기는 껍데기(`romio.rs`·`main.rs`)가 한다.

use crate::defdirs::SLOW_MS;
use crate::sndsw::{self, View};
use io_svc::status;
use msx_core::msx::SndDev;

/// 롬을 읽어야 켜는 장치
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rom {
    Moon,
    Makoto,
}

impl Rom {
    pub const ALL: [Rom; 2] = [Rom::Moon, Rom::Makoto];

    /// 소리 탭 칸 번호
    pub const fn cell(self) -> usize {
        match self {
            Rom::Moon => sndsw::MOON,
            Rom::Makoto => sndsw::MAKOTO,
        }
    }

    pub const fn dev(self) -> SndDev {
        match self {
            Rom::Moon => SndDev::Moon,
            Rom::Makoto => SndDev::Makoto,
        }
    }
}

/// 스위치 하나를 누른 일에서 지금 바로 [`sndsw::set`] 할 (칸, 값) 차례
#[derive(Clone, Copy, Default)]
pub struct Plan {
    acts: [(u8, u8); 8],
    n: usize,
}

impl Plan {
    fn push(&mut self, cell: usize, v: u8) {
        if let Some(a) = self.acts.get_mut(self.n) {
            *a = (cell as u8, v);
            self.n += 1;
        }
    }

    pub fn acts(&self) -> &[(u8, u8)] {
        &self.acts[..self.n]
    }
}

/// "전체"가 켜는 칸 (`SndDev::ALL` 차례에서 MSX-MUSIC 을 뺌)
const PACK_CELLS: [usize; 5] = [
    sndsw::MOON,
    sndsw::DUAL,
    sndsw::JOY,
    sndsw::MAKOTO,
    sndsw::AUDIO,
];

/// 롬을 기다리는 장치
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wants([bool; 2]);

impl Wants {
    pub fn any(&self) -> bool {
        self.0[0] || self.0[1]
    }

    pub fn has(&self, r: Rom) -> bool {
        self.0[r as usize]
    }

    /// 차례대로 첫 번째
    pub fn first(&self) -> Option<Rom> {
        Rom::ALL.into_iter().find(|&r| self.has(r))
    }

    pub fn clear(&mut self, r: Rom) {
        self.0[r as usize] = false;
    }

    /// 특수 카트리지를 꽂거나 빼서 그 장치가 카트리지를 따르게 됨
    pub fn cancel(&mut self, d: SndDev) {
        for r in Rom::ALL {
            if r.dev() == d {
                self.clear(r);
            }
        }
    }

    /// 칸 `cell` 에 값 `v` 를 눌렀다. `need` = 켜려면 롬을 읽어야 하는가 ([`Rom::ALL`] 차례)
    pub fn click(&mut self, cell: usize, v: u8, need: [bool; 2]) -> Plan {
        let mut p = Plan::default();
        let rom_of = |c: usize| Rom::ALL.into_iter().find(|r| r.cell() == c);
        if let Some(r) = rom_of(cell) {
            self.0[r as usize] = v == 2 && need[r as usize];
            if !self.has(r) {
                p.push(cell, v);
            }
        } else if cell == sndsw::PACK && v == 2 && (need[0] || need[1]) {
            for c in PACK_CELLS {
                match rom_of(c) {
                    Some(r) if need[r as usize] => self.0[r as usize] = true,
                    _ => p.push(c, 2),
                }
            }
        } else {
            p.push(cell, v);
            // 기다리던 것을 끄는 일: 바로 켰다가 끈 것과 같은 값이 남게
            let off_all = cell == sndsw::PACK && v == 1;
            let fm = cell == sndsw::FMT && v == 2; // FM Towns 를 켜면 Makoto 는 끔
            for r in Rom::ALL {
                if self.has(r) && (off_all || fm && r == Rom::Makoto) {
                    self.clear(r);
                    p.push(r.cell(), 1);
                }
            }
        }
        p
    }

    /// 기다리는 칸은 창에 켠 것으로 보인다 (Enter 를 다시 누르면 끄기 = 취소)
    pub fn overlay(&self, v: &mut View) {
        if !self.any() {
            return;
        }
        for r in Rom::ALL {
            if self.has(r) {
                v[r.cell()].st = 2;
                v[r.cell()].on = true;
            }
        }
        let on = PACK_CELLS.iter().filter(|&&c| v[c].on).count();
        v[sndsw::PACK].st = if on == PACK_CELLS.len() {
            2
        } else if on == 0 {
            1
        } else {
            0
        };
        v[sndsw::PACK].on = on == PACK_CELLS.len();
    }
}

/// 롬 하나를 찾는 조건
#[derive(Clone, Copy)]
pub struct Spec {
    /// 후보 파일 (앞에서부터)
    pub names: &'static [&'static str],
    /// 가장 큰 크기
    pub cap: usize,
    /// 가장 작은 크기
    pub min: usize,
}

/// 다음에 할 파일 일
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Size(&'static str),
    Read {
        path: &'static str,
        off: usize,
        len: usize,
    },
}

/// 후보를 훑는 자리
#[derive(Clone, Copy, Default)]
pub struct Fetch {
    cand: usize,
    /// 지금 후보의 크기 (0 = 아직 안 잼)
    size: usize,
    off: usize,
}

impl Fetch {
    /// 다음 일 (한 번에 `chunk` 까지). 후보가 더 없으면 `None`
    pub fn next(&self, s: &Spec, chunk: usize) -> Option<Want> {
        let path = *s.names.get(self.cand)?;
        Some(if self.size == 0 {
            Want::Size(path)
        } else {
            Want::Read {
                path,
                off: self.off,
                len: chunk.min(self.size - self.off),
            }
        })
    }

    fn skip(&mut self) {
        *self = Fetch {
            cand: self.cand + 1,
            size: 0,
            off: 0,
        };
    }

    /// [`Want::Size`] 의 답
    pub fn sized(&mut self, s: &Spec, size: Option<u64>) {
        match size {
            Some(n) if n > 0 && n >= s.min as u64 && n <= s.cap as u64 => self.size = n as usize,
            _ => self.skip(),
        }
    }

    /// [`Want::Read`] 의 답(읽은 수). 다 읽었으면 롬 길이
    pub fn got(&mut self, n: Option<usize>) -> Option<usize> {
        match n {
            Some(n) if n > 0 && n <= self.size - self.off => {
                self.off += n;
                (self.off == self.size).then_some(self.size)
            }
            _ => {
                self.skip();
                None
            }
        }
    }
}

/// 넘겨받은 USB 의 완료를 보는 법
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// 크기 또는 읽은 수
    Ok(u64),
    /// 같은 요청을 다시 (서버가 바빴거나, 완료를 꺼낸 쪽의 자리가 작아 자료를 잃음)
    Again,
    Fail,
}

/// `read` = 읽기 요청이었나, `room` = 완료를 꺼낸 쪽이 자료를 받은 자리 크기
pub fn reply(st: u8, value: u64, read: bool, room: usize) -> Reply {
    match st {
        status::OK if read && value > room as u64 => Reply::Again,
        status::OK => Reply::Ok(value),
        status::BUSY => Reply::Again,
        _ => Reply::Fail,
    }
}

/// 펌웨어 길: 오래 걸린 조각 뒤의 쉼 (`defdirs` 와 같은 셈)
#[derive(Clone, Copy, Default)]
pub struct Rest {
    until: u64,
}

impl Rest {
    pub fn ready(&self, now: u64) -> bool {
        now >= self.until
    }

    pub fn took(&mut self, tsc_hz: u64, t0: u64, t1: u64) {
        let took = t1 - t0;
        if took > SLOW_MS * (tsc_hz / 1000).max(1) {
            self.until = t1 + (took * 4).min(tsc_hz / 2);
        }
    }
}

