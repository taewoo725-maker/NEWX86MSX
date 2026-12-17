// made in Kim.T.W. 수정일 : 2026-12-09
//! 소리 칩 엔진 고르기 — 설정·화면이 부르는 함수 ([`crate::engine`]).

use super::*;
use crate::engine::MusicEngine;

impl<O: IoObserver> Msx<'_, O> {
    pub fn music_engine(&self) -> MusicEngine {
        self.ext.music.alt.engine()
    }

    /// MSX-MUSIC 엔진을 바꾼다. 실행 중에 불러도 된다(새 엔진에 레지스터를 다시 씀)
    pub fn set_music_engine(&mut self, e: MusicEngine) {
        let mu = &mut self.ext.music;
        mu.alt.select(e, &mut mu.opll);
        mu.opll_quiet = 0;
    }

    /// FM 칩(MSX-MUSIC·MSX-AUDIO)의 49,716 Hz → 48 kHz 변환을 창 사인으로 할지 (설정). 끄면 9.0.23 과 같은 직선 보간
    pub fn set_fm_sinc(&mut self, on: bool) {
        if on {
            self.sound.sinc.build();
        }
        self.sound.fm_sinc = on;
        self.ext.music.hist = [0; 16];
        for a in self.ext.msx_audio.iter_mut() {
            a.opl_tail = [0; 16];
        }
    }

    /// 상태를 불러온 뒤: 기본이 아닌 엔진은 레지스터 사본으로 다시 맞춘다
    pub(crate) fn sound_engines_resync(&mut self) {
        let mu = &mut self.ext.music;
        mu.alt.resync(&mu.opll);
        if mu.alt.engine() != MusicEngine::Emu2413 {
            mu.opll_quiet = 0;
        }
    }
}
