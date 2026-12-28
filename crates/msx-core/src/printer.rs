// made in Kim.T.W. 수정일 : 2026-11-26
//! 프린터 포트 (9.0.23 `msx.c` 의 `ior_prn`·`iow_prn`): 90h 읽기 = 상태(비트 1 = 바쁨), 90h 쓰기 = 스트로브(비트 0), 91h 쓰기 = 자료.
//!
//! - `on` 이면 늘 준비됨(상태 FDh). 스트로브가 1 → 0 으로 내려갈 때 마지막 자료를 보내기 큐에 쌓는다 (최대 [`TX_Q`], 넘치면 버림).
//! - 꺼져 있으면 읽기 FFh(바쁨), 쓰기 무시, 대신 `poked` 를 세운다 (프런트엔드가 "프린터가 연결되지 않음"을 알림).
//! - 큐는 프런트엔드가 [`Printer::take`] 로 비운다. 프레임마다 비우지 않는다.

/// 보내기 큐 크기 (9.0.23 `prn_q[2048]`)
pub const TX_Q: usize = 2048;

/// 프린터 상태. `on` = 프런트엔드가 프린터 출력을 켰는가 (9.0.23 `prn_on`).
#[derive(Debug, Clone)]
pub struct Printer {
    /// 프린터가 연결(출력 켬)되어 있는가 — 꺼져 있으면 포트가 안 보인다
    pub on: bool,
    /// 스트로브가 내려가 있는가 (90h 비트 0 = 0 을 쓴 뒤)
    strobe: bool,
    /// 91h 로 쓴 자료
    data: u8,
    /// 꺼져 있는데 프로그램이 프린터를 불렀음 ([`Printer::poked`] 가 읽고 지움)
    poked: bool,
    n: u16,
    q: [u8; TX_Q],
    /// 동작음용: 찍은 글자 · 줄 넘김(LF·FF) · 머리 되돌림(CR) 수
    pub chars: crate::iosnd::Tally,
    pub lines: crate::iosnd::Tally,
    pub returns: crate::iosnd::Tally,
}

impl Printer {
    pub const fn new() -> Self {
        let t = crate::iosnd::Tally(0);
        Self { on: false, strobe: false, data: 0, poked: false, n: 0, q: [0; TX_Q], chars: t, lines: t, returns: t }
    }

    /// 기계 리셋: 9.0.23 `msx_reset` 은 프린터 칸을 건드리지 않는다 — 스트로브·자료·큐 모두 그대로 (프런트엔드가 비움).
    pub fn reset(&mut self) {}

    /// 90h 읽기 (9.0.23 `ior_prn`)
    pub fn read_status(&mut self) -> u8 {
        if self.on {
            0xFD
        } else {
            self.poked = true;
            0xFF
        }
    }

    /// 90h(스트로브)·91h(자료) 쓰기 (9.0.23 `iow_prn`)
    pub fn write(&mut self, p: u8, v: u8) {
        if p == 0x91 {
            self.data = v;
            if !self.on {
                self.poked = true;
            }
            return;
        }
        if self.on && !self.strobe && v & 1 == 0 {
            match self.data {
                0x0A | 0x0C => self.lines.add(),
                0x0D => self.returns.add(),
                _ => self.chars.add(),
            }
        }
        if self.on && !self.strobe && v & 1 == 0 && usize::from(self.n) < TX_Q {
            self.q[usize::from(self.n)] = self.data;
            self.n += 1;
        }
        self.strobe = v & 1 == 0;
    }

    /// 쌓인 바이트 수
    pub fn pending(&self) -> usize {
        usize::from(self.n)
    }

    /// 쌓인 바이트를 `out` 에 앞에서부터 옮기고(비움) 옮긴 수를 돌려준다. 못 옮긴 나머지는 큐에 남는다.
    pub fn take(&mut self, out: &mut [u8]) -> usize {
        let n = usize::from(self.n);
        let k = out.len().min(n);
        out[..k].copy_from_slice(&self.q[..k]);
        self.q.copy_within(k..n, 0);
        self.n -= k as u16;
        k
    }

    /// 꺼져 있는데 프로그램이 프린터를 불렀는가 — 읽으면 지운다 (9.0.23 프런트엔드 `prn_poked`)
    pub fn poked(&mut self) -> bool {
        core::mem::take(&mut self.poked)
    }
}

impl Default for Printer {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::state::Field for Printer {
    /// 상태 저장 (9.0.23 `msxstate.c` 의 prn_* 칸). `on` 은 프런트엔드 설정이라 저장하지 않는다.
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; strobe, data, poked, n, q);
        v.leave();
        if v.loading() {
            self.n = self.n.min(TX_Q as u16);
        }
    }
}
