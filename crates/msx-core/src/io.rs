// made in Kim.T.W. 수정일 : 2026-11-25
//! I/O 포트 사슬 (단계 2a). 정답지: 9.0.23 `msx.c` 의 `io_chain_build`·`io_read`·`io_write`, `src/device.h`.
//!
//! 포트(아래 8비트)마다 장치 사슬(최대 [`IO_CHAIN`]개, 장치 표 순서). CPU IN/OUT 은 그 사슬을 차례로 물어
//! 처음 "내 것"이라 답한 장치에서 끝난다. 아무도 안 받으면 읽기 = FFh.
//! 사슬은 기계를 만들거나 장치를 꽂고 뺄 때 다시 만든다(포트마다 if 를 훑지 않음).
//! 장치 번호(`u8`, 0 = 없음)의 뜻과 실제 읽기·쓰기는 기계가 가진다 — 여기는 사슬만.

/// 포트 하나에 걸 수 있는 장치 수 (9.0.23 `MSX_IO_CHAIN`)
pub const IO_CHAIN: usize = 6;

/// 포트 256개의 장치 사슬.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct IoChains {
    chain: [[u8; IO_CHAIN]; 256],
    built: bool,
}

impl Default for IoChains {
    fn default() -> Self {
        Self::new()
    }
}

impl IoChains {
    pub const fn new() -> Self {
        Self { chain: [[0; IO_CHAIN]; 256], built: false }
    }

    /// 다음 I/O 접근 때 다시 만들게 표시 (9.0.23 `msx_io_rebuild`)
    pub fn invalidate(&mut self) {
        self.built = false;
    }

    pub fn is_built(&self) -> bool {
        self.built
    }

    /// 사슬을 만든다. `devices` = 장치 번호 1..n (표 순서), `owns(장치, 포트)` = 이 기계에서 이 장치가 그 포트를 가지는가
    /// (= 9.0.23 의 `ports(p) && (!present || present(m))`).
    pub fn build(&mut self, devices: core::ops::RangeInclusive<u8>, mut owns: impl FnMut(u8, u8) -> bool) {
        for p in 0..=255u8 {
            let mut k = 0;
            let c = &mut self.chain[usize::from(p)];
            for d in devices.clone() {
                if k >= IO_CHAIN {
                    break;
                }
                if d != 0 && owns(d, p) {
                    c[k] = d;
                    k += 1;
                }
            }
            c[k..].fill(0);
        }
        self.built = true;
    }

    /// 포트의 사슬 (0 이 나오기 전까지)
    #[inline(always)]
    pub fn chain(&self, port: u16) -> &[u8] {
        let c = &self.chain[usize::from(port & 0xFF)];
        let n = c.iter().position(|&d| d == 0).unwrap_or(IO_CHAIN);
        &c[..n]
    }

    /// 읽기: 사슬을 차례로 `rd(장치) -> Option<u8>` 로 묻고 처음 답을 돌려준다(없으면 FFh).
    #[inline(always)]
    pub fn read(&self, port: u16, mut rd: impl FnMut(u8) -> Option<u8>) -> u8 {
        for &d in self.chain(port) {
            if let Some(v) = rd(d) {
                return v;
            }
        }
        0xFF
    }

    /// 쓰기: 사슬을 차례로 `wr(장치) -> bool`(true = 처리 끝)로 넘긴다.
    #[inline(always)]
    pub fn write(&self, port: u16, mut wr: impl FnMut(u8) -> bool) {
        for &d in self.chain(port) {
            if wr(d) {
                return;
            }
        }
    }
}

impl crate::state::Field for IoChains {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; chain, built);
        v.leave();
    }
}

