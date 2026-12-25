// made in Kim.T.W. 수정일 : 2026-12-07
//! 소리 칩 엔진(백엔드) 고르기의 갈림길 — MSX-MUSIC(YM2413).
//!
//! 기본 엔진(emu2413)은 늘 있는 [`Opll`] 그대로 돌고 여기를 거쳐도 하는 일이 같다.
//! 다른 엔진을 고르면 [`Opll`] 은 **레지스터 사본**(상태 파일·9.0.23 가져오기와 같은 배치)으로만 쓰고 소리·상태는 고른 엔진이 낸다.
//! 그래서 상태 파일에는 엔진이 남지 않으며(엔진은 설정), 불러오거나 엔진을 바꾼 뒤에는 새 엔진에 레지스터를 다시 써 준다.

use crate::nuked_opll::NukedOpll;
use crate::opll::Opll;

/// MSX-MUSIC(YM2413) 엔진
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MusicEngine {
    #[default]
    Emu2413,
    /// Nuked OPLL — 칩 박자 흉내
    Nuked,
}

impl MusicEngine {
    pub const ALL: &'static [Self] = &[Self::Emu2413, Self::Nuked];
}

/// YM2413 레지스터를 처음부터 다시 쓰는 차례 (리듬 모드 → 음색·번호·음량 → 건반 → 리듬 건반)
fn replay_opll(regs: &[u8; 0x40], mut w: impl FnMut(u8, u8)) {
    for r in 0..8u8 {
        w(r, regs[usize::from(r)]);
    }
    w(0x0e, regs[0x0e] & 0x20);
    w(0x0f, regs[0x0f]);
    for base in [0x10u8, 0x30, 0x20] {
        for r in base..base + 9 {
            w(r, regs[usize::from(r)]);
        }
    }
    w(0x0e, regs[0x0e]);
}

/// 기본이 아닌 MSX-MUSIC 엔진의 칩
#[derive(Debug, Default)]
#[allow(clippy::large_enum_variant)] // 힙이 없어 칩을 그 자리에 둔다
enum MusicChip {
    /// 기본(emu2413) — 칩은 바깥의 [`Opll`]
    #[default]
    Default,
    Nuked(NukedOpll),
}

/// MSX-MUSIC 갈림길. 쓰기·표본은 늘 여기를 거친다
#[derive(Debug, Default)]
pub struct MusicAlt {
    chip: MusicChip,
}

impl MusicAlt {
    pub const fn new() -> Self {
        Self { chip: MusicChip::Default }
    }

    pub fn engine(&self) -> MusicEngine {
        match self.chip {
            MusicChip::Default => MusicEngine::Emu2413,
            MusicChip::Nuked(_) => MusicEngine::Nuked,
        }
    }

    /// 엔진을 바꾼다 (같으면 아무것도 안 함). 새 엔진을 초기화한 뒤 `shadow` 의 레지스터를 다시 쓴다
    pub fn select(&mut self, e: MusicEngine, shadow: &mut Opll) {
        if e == self.engine() {
            return;
        }
        self.chip = match e {
            MusicEngine::Emu2413 => MusicChip::Default,
            MusicEngine::Nuked => MusicChip::Nuked(NukedOpll::new()),
        };
        if e == MusicEngine::Emu2413 {
            // 쉬던 emu2413 을 처음부터 다시
            let (regs, adr) = (*shadow.regs(), shadow.addr());
            shadow.reset();
            replay_opll(&regs, |r, v| shadow.write_reg(u32::from(r), v));
            shadow.write_io(0, adr);
        } else {
            self.resync(shadow);
        }
    }

    /// 상태를 불러온 뒤: 고른 엔진을 처음 상태로 만들고 `shadow` 의 레지스터를 다시 쓴다 (기본 엔진이면 아무것도 안 함)
    pub fn resync(&mut self, shadow: &Opll) {
        if matches!(self.chip, MusicChip::Default) {
            return;
        }
        self.reset();
        replay_opll(shadow.regs(), |r, v| {
            self.write_io(0, r);
            self.write_io(1, v);
        });
        self.write_io(0, shadow.addr());
    }

    pub fn reset(&mut self) {
        match &mut self.chip {
            MusicChip::Default => {}
            MusicChip::Nuked(c) => c.reset(),
        }
    }

    /// 포트 쓰기 (기본 엔진은 바깥에서 [`Opll::write_io`] 를 이미 했으므로 아무것도 안 함)
    pub fn write_io(&mut self, port: u32, val: u8) {
        match &mut self.chip {
            MusicChip::Default => {}
            MusicChip::Nuked(c) => c.write_io(port, val),
        }
    }

    /// 표본 하나 (clk/72 Hz)
    #[inline]
    pub fn calc(&mut self, def: &mut Opll) -> i16 {
        match &mut self.chip {
            MusicChip::Default => def.calc(),
            MusicChip::Nuked(c) => c.calc_lines(&mut def.lines),
        }
    }

    /// 지난 표본이 줄 음량 때문에 조용해진 것인가 (칩을 쉬게 하면 안 됨)
    pub fn line_held(&self, def: &Opll) -> bool {
        def.lines.cut()
            && match &self.chip {
                MusicChip::Default => def.ch_out().iter().any(|&v| v != 0),
                MusicChip::Nuked(c) => c.live(),
            }
    }
}
