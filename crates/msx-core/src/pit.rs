// made in Kim.T.W. 수정일 : 2026-11-28
//! 8253 PIT 카운터 (9.0.23 `msx.c` `pit_*` + `cart.h` `PitCounter`) — MSX-MIDI(E8h~EFh)와 RS-232C 카트리지(84h~87h)가 같이 쓰는 꼴.
//!
//! 시계 4 MHz (카운터 0 = 8251 보내기·받기 시계, 1 = 쓰지 않음, 2 = 타이머 IRQ). 시간은 CPU 사이클(3.58 MHz)로 재고 읽을 때 4 MHz 로 바꾼다.
//! 카운터 2 출력이 올라가는 순간([`pit_edge`])이 타이머 깃발을 세우는 때 (모드 2·3 은 N 클록마다, 모드 0·4 는 한 번).
//! 시각 인자 `now` = 9.0.23 의 `m->cpu.cycles`.

/// 8253 클록 (Hz)
pub const PIT_HZ: u64 = 4_000_000;

use msx_types::{Cycles, MSX_CLOCK_HZ};

/// 8253 카운터 하나 (9.0.23 `PitCounter`)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PitCounter {
    pub reload: u16,
    pub latch: u16,
    pub mode: u8,
    pub rw: u8,
    pub wlow: bool,
    pub rlow: bool,
    pub latched: bool,
    pub armed: bool,
    /// 세기 시작 시각 (CPU 사이클)
    pub start: u64,
    /// 다음 출력 올라감 시각 (0 = 없음)
    pub edge: u64,
}

impl crate::state::Field for PitCounter {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; reload, latch, mode, rw, wlow, rlow, latched, armed, start, edge);
        v.leave();
    }
}

/// `since` 부터 `now` 까지 지난 8253 클록 (내림, `now < since` 면 0)
fn pit_ticks(now: u64, since: u64) -> u64 {
    Cycles::new(now).saturating_sub(Cycles::new(since)).mul_div(PIT_HZ, MSX_CLOCK_HZ)
}

/// 8253 클록 `ticks` 번이 지나는 데 드는 CPU 사이클 (올림)
fn pit_cyc(ticks: u64) -> u64 {
    Cycles::from_ticks_of_ceil(ticks, PIT_HZ).get()
}

fn pit_n(p: &PitCounter) -> u32 {
    if p.reload != 0 { u32::from(p.reload) } else { 65536 }
}

/// 값을 다 썼을 때: 세기 시작, 다음 올라감 시각 (9.0.23 `pit_arm`)
pub fn pit_arm(now: u64, p: &mut PitCounter) {
    let n = u64::from(pit_n(p));
    p.start = now;
    p.armed = true;
    p.edge = match p.mode {
        2 | 3 => now + pit_cyc(n),
        0 | 4 => now + pit_cyc(n + 1),
        _ => 0, // 모드 1·5 는 게이트 신호가 없어 시작하지 않음
    };
}

/// 지금 카운터 값 (9.0.23 `pit_count`)
pub fn pit_count(now: u64, p: &PitCounter) -> u16 {
    if !p.armed {
        return p.reload;
    }
    let n = pit_n(p);
    let t = pit_ticks(now, p.start);
    match p.mode {
        2 => (n - (t % u64::from(n)) as u32) as u16,
        3 => {
            let h = if n / 2 != 0 { n / 2 } else { 1 };
            let k = (t % u64::from(n)) as u32;
            ((n - 2 * (k % h)) & 0xFFFE) as u16 // 반 주기마다 N 에서 2씩
        }
        _ => (n - t.min(u64::from(n)) as u32) as u16,
    }
}

/// 출력이 올라갔으면 true (다음 올라감 시각으로 넘김, 9.0.23 `pit_edge`)
pub fn pit_edge(now: u64, p: &mut PitCounter) -> bool {
    if !(p.armed && p.edge != 0 && now >= p.edge) {
        return false;
    }
    if p.mode == 2 || p.mode == 3 {
        let per = pit_cyc(u64::from(pit_n(p))).max(16);
        while p.edge <= now {
            p.edge += per;
        }
    } else {
        p.edge = 0;
    }
    true
}

/// 카운터 읽기 (9.0.23 `pit_read`)
pub fn pit_read(now: u64, p: &mut PitCounter) -> u8 {
    let v = if p.latched { p.latch } else { pit_count(now, p) };
    let r = match p.rw {
        1 => v as u8,
        2 => (v >> 8) as u8,
        _ => {
            let r = if p.rlow { (v >> 8) as u8 } else { v as u8 };
            p.rlow = !p.rlow;
            if p.rlow {
                return r;
            }
            r
        }
    };
    p.latched = false;
    r
}

/// 카운터 쓰기: `reg` 0~2 = 카운터 값, 3 = 제어 단어 (9.0.23 `pit_write`)
pub fn pit_write(now: u64, pit: &mut [PitCounter; 3], reg: usize, v: u8) {
    if reg == 3 {
        let c = usize::from(v >> 6);
        if c == 3 {
            return; // 8254 되읽기 명령은 없음 (8253)
        }
        let p = &mut pit[c];
        let rw = (v >> 4) & 3;
        if rw == 0 {
            p.latch = pit_count(now, p);
            p.latched = true;
            return;
        }
        p.rw = rw;
        p.mode = (v >> 1) & 7;
        if p.mode > 5 {
            p.mode &= 3;
        }
        p.wlow = false;
        p.rlow = false;
        p.armed = false;
        p.edge = 0;
        return;
    }
    let p = &mut pit[reg];
    if p.rw == 1 {
        p.reload = (p.reload & 0xFF00) | u16::from(v);
    } else if p.rw == 2 {
        p.reload = (p.reload & 0x00FF) | (u16::from(v) << 8);
    } else if !p.wlow {
        p.reload = (p.reload & 0xFF00) | u16::from(v);
        p.wlow = true;
        if p.mode == 0 {
            p.armed = false;
        }
        return;
    } else {
        p.reload = (p.reload & 0x00FF) | (u16::from(v) << 8);
        p.wlow = false;
    }
    pit_arm(now, p);
}

