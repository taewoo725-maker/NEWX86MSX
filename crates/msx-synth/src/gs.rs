// made in Kim.T.W. 수정일 : 2026-12-13
//! GS 음원(롬으로 도는 Roland 모듈)이 기계에 꽂힐 때 보이는 공통 얼굴. 지금은 SC-55 와 SC-88 이 같은 자리를 쓴다.

/// 48 kHz 스테레오로 소리를 내는 GS 롬 음원 (큰 객체라 호출 쪽이 한 번 놓고 빌려 쓴다)
pub trait GsSynth: core::fmt::Debug + Send {
    /// 켜져 있나. 롬이 엉뚱해서 소리가 안 나오면 꺼진다.
    fn ready(&self) -> bool;
    /// MIDI 바이트 하나
    fn midi(&mut self, b: u8);
    /// GS 리셋 SysEx (처리에 1 초 넘게 걸린다)
    fn reset(&mut self);
    /// 48 kHz 스테레오 표본 `min(l.len(), r.len())` 개 (±32767)
    fn render(&mut self, l: &mut [i32], r: &mut [i32]);
    /// 끔
    fn close(&mut self);
    /// 모델 이름 (화면 표시용)
    fn model_name(&self) -> &'static str {
        "SC-55"
    }
    /// SC-55 초기형(mkII 가 아닌 것)인가 — 이름은 둘 다 "SC-55" 라 전면창 그림을 고를 때만 쓴다 (2026-12-12)
    fn mk1(&self) -> bool {
        false
    }
    /// 소리 크기 맞춤 표([`crate::level`])에서 이 모델의 줄 — 모델 이름으로 고른다 (기계 틀이 섞을 때 곱함)
    fn level_kind(&self) -> crate::level::LevelKind {
        crate::level::kind_of_gs(self.model_name(), self.mk1())
    }
    /// 지금까지 돌린 CPU 명령 수 (진단)
    fn steps(&self) -> u32;
    /// 전면판에 보일 값의 읽기 전용 사본: LCD 윗줄 20 글자와 16×16 점 그림(비트 15 = 왼쪽). 안 내주는 모델·순간은 `None`
    /// (SC-88 계열은 펌웨어가 화면을 다시 쓰는 도중에 글자 칸이 잠깐 비므로, 그런 순간도 `None` — 부르는 쪽은 직전 값을 그대로 둔다).
    /// MIDI 바이트·소리 계산과 무관하게 읽기만 한다 (전면창이 음원 안을 건드리지 않는 길).
    fn panel(&self) -> Option<([u8; 20], [u16; 16])> {
        None
    }
    /// 지금 소리 내는 목소리 수 (VOICES 표시). 못 읽는 모델은 `None`. 읽기만 한다.
    fn voices(&self) -> Option<u8> {
        None
    }
    /// 점 화면(SC-880 136×32 · SC-8850 160×64)을 한 점 한 비트로 `out` 에 담고 `(폭, 높이)` 를 돌려준다. 한 줄은 `GFX_STRIDE` 바이트, 왼쪽 점이 높은 비트.
    /// 점 화면이 없는 모델·순간은 `None`. 읽기만 한다 (화면 메모리를 그림으로 풀 뿐 음원 안은 안 바꿈).
    fn lcd_bits(&self, _out: &mut [u8; GFX_BYTES]) -> Option<(u8, u8)> {
        None
    }
    /// 전면 단추 눌림 판 (눌린 단추의 `1 << 번호` 합, 0 = 모두 뗌). 번호는 모델마다 다르다 (`sc55::button`·`sc88::pro_button` …).
    /// 전원 단추(0 번)는 무시한다 (SC-880 은 0 번이 WRITE, SC-8850 은 EDIT 라 받는다). 단추 판이 없는 모델·카드는 아무 일도 안 한다 (기본). 늘 0 이면 단추를 안 단 것과 비트까지 같다.
    fn set_buttons(&mut self, _mask: u32) {}
    /// 글자 LCD (JV-1080 의 2 줄 × 40 글자): 80 글자(윗줄 40 + 아랫줄 40, 0~7 = 사용자 글꼴)와 사용자 글꼴 8 × 8 줄(아래 5 비트). 없는 모델·꺼진 화면은 `None`. 읽기만 한다
    fn char_lcd(&self) -> Option<CharLcd> {
        None
    }
    /// 음원 안을 두 코어로 나눠 도는 길이 끼워져 있으면 그것 (SC-8850 의 XP 두 칩, [`crate::sc8850::par::ParRun`]). 렌더를 맡긴 쪽이 묶음 앞뒤로 `begin`·`end` 를 부른다. 기본은 없음
    fn par(&self) -> Option<&'static (dyn crate::sc8850::par::ParRun + Sync)> {
        None
    }
    /// MIDI IN 줄(31.25 kbaud 선 흉내)이 차서 버린 메시지 수 — 켠 뒤 모두 (진단). 줄이 없는 모델은 0. 읽기만 한다
    fn midi_dropped(&self) -> u32 {
        0
    }
    /// MIDI IN 줄에 쌓여 아직 펌웨어에 안 들어간 바이트 수 (진단 — 곡이 선 속도보다 빽빽하면 는다). 줄이 없는 모델은 0
    fn midi_backlog(&self) -> u32 {
        0
    }
    /// 넓은 점 화면(MV-30 240×64)이 바뀔 때마다 느는 수. 없는 모델·꺼진 화면은 `None`. 읽기만 한다 (바뀐 때만 그림을 다시 뽑으려고)
    fn lcd_wide_gen(&self) -> Option<u32> {
        None
    }
    /// 넓은 점 화면을 한 점 한 비트로 `out` 에 (한 줄 [`WIDE_STRIDE`] 바이트, 왼쪽 점 = 높은 비트). 없으면 `false`. 읽기만 한다
    fn lcd_wide(&self, _out: &mut [u8; WIDE_BYTES]) -> bool {
        false
    }
}

/// 넓은 점 화면 폭·높이 (MV-30 T6963C)
pub const WIDE_W: usize = 240;
pub const WIDE_H: usize = 64;
/// 넓은 점 화면 한 줄 바이트 수
pub const WIDE_STRIDE: usize = WIDE_W / 8;
/// 넓은 점 화면 전체 바이트 수
pub const WIDE_BYTES: usize = WIDE_STRIDE * WIDE_H;

/// 글자 LCD 사본 ([`GsSynth::char_lcd`]): (두 줄 80 글자, 사용자 글꼴 64 바이트)
pub type CharLcd = ([u8; 80], [u8; 64]);

/// 점 화면 그림 한 줄의 바이트 수 (160 점)
pub const GFX_STRIDE: usize = 20;
/// 점 화면 그림 전체 바이트 수 (160×64 점)
pub const GFX_BYTES: usize = GFX_STRIDE * 64;

/// 한 점에 한 바이트(0/1)인 `w`×`h` 그림(`src`)을 한 점 한 비트로 줄여 `out` 에 담는다. 폭 160·높이 64 를 넘는 부분은 버린다.
pub fn pack_bits(src: &[u8], w: usize, h: usize, out: &mut [u8; GFX_BYTES]) {
    out.fill(0);
    for y in 0..h.min(64) {
        for x in 0..w.min(160) {
            if src.get(y * w + x).is_some_and(|&p| p != 0) {
                out[y * GFX_STRIDE + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
}

impl GsSynth for crate::sc55::Sc55 {
    fn model_name(&self) -> &'static str {
        use crate::sc55::Sc55Variant as V;
        match self.variant() {
            V::Sc55Mk2 | V::Sc55 => "SC-55",
            v => v.name(),
        }
    }
    fn mk1(&self) -> bool {
        self.variant() == crate::sc55::Sc55Variant::Sc55
    }
    fn ready(&self) -> bool {
        Self::ready(self)
    }
    fn midi(&mut self, b: u8) {
        Self::midi(self, b);
    }
    fn reset(&mut self) {
        Self::reset(self);
    }
    fn render(&mut self, l: &mut [i32], r: &mut [i32]) {
        Self::render(self, l, r);
    }
    fn close(&mut self) {
        Self::close(self);
    }
    fn steps(&self) -> u32 {
        Self::steps(self)
    }
    fn set_buttons(&mut self, mask: u32) {
        Self::set_buttons(self, mask & !1);
    }
    fn panel(&self) -> Option<([u8; 20], [u16; 16])> {
        // SC-55 화면은 16 글자라 뒤 네 칸은 빈칸
        let mut t = [b' '; 20];
        t[..16].copy_from_slice(&self.lcd_text());
        Some((t, self.lcd_dots()))
    }
    fn voices(&self) -> Option<u8> {
        Some(self.active_voices())
    }
    fn midi_dropped(&self) -> u32 {
        self.uart_dropped() // SC-55 는 바이트 고리라 버린 바이트 수 (점검 38번)
    }
    fn midi_backlog(&self) -> u32 {
        self.uart_backlog()
    }
}

/// SC-88 계열 서비스 LCD 글자 메모리(`Lcd::ddram`)의 윗줄 20 글자를 화면용으로 뽑는다: 찍을 수 없는 글자는 빈칸.
/// 펌웨어가 화면을 다시 쓰는 도중에는 글자 칸에 0 이 가득한 순간이 있다 (진짜 화면에서는 보이지 않을 만큼 짧음) — 그 순간은 `None`.
pub fn lcd_line20(ddram: &[u8; 128]) -> Option<[u8; 20]> {
    let mut o = [b' '; 20];
    let mut bad = 0;
    for (c, &d) in o.iter_mut().zip(ddram.iter()) {
        if (0x20..0x7f).contains(&d) {
            *c = d;
        } else {
            bad += 1;
        }
    }
    (bad < 8).then_some(o)
}

