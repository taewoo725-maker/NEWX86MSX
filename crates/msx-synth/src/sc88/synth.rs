// made in Kim.T.W. 수정일 : 2026-12-16
//! SC-88 을 GS 음원 자리([`GsSynth`])에 꽂는 껍데기: 32 kHz 로 도는 보드를 48 kHz 로 바꿔 주고(거르는 변환, [`crate::resample`]) 24비트 소리를 16비트로 줄인다.
//! 롬(펌웨어 512 KiB + 웨이브 8 MiB)은 호출 쪽이 끝까지 들고 있다가 빌려 준다 (`'static`).

use super::board::{ROM_SIZE, SAMPLE_RATE, Sc88, WAVE_CHIP_SIZE};
use super::pro::{Sc88Pro, Variant};
use super::xp::WaveRoms;
use crate::gs::GsSynth;
use crate::sc8850::par::ParRun;

/// 32 kHz → 48 kHz 한 표본이 32 kHz 표본을 얼마나 먹나 (16.16 고정소수점)
const STEP: u32 = ((SAMPLE_RATE as u64) << 16) as u32 / 48_000;
const GS_RESET: [u8; 11] = [0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41, 0xF7];

/// 롬으로 도는 SC-88
pub struct Sc88Synth {
    board: Sc88,
    rom: &'static [u8],
    wave: &'static [u8],
    ready: bool,
    frac: u32,
    prev: [i32; 2],
    cur: [i32; 2],
    steps: u32,
    /// 48 kHz 변환기 (2026-12-12 선형 보간 → 거르는 변환, [`crate::resample`])
    rs: crate::resample::Resampler,
    /// MIDI IN 선 흉내 줄 (몰려 온 설정이 보드 대기줄에서 버려지지 않게)
    wire: crate::wire::WireQueue,
}

impl Default for Sc88Synth {
    fn default() -> Self {
        Self::new()
    }
}

impl Sc88Synth {
    /// 꺼진 상태
    pub const fn new() -> Self {
        Self { board: Sc88::new(), rom: &[], wave: &[], ready: false, frac: 0, prev: [0; 2], cur: [0; 2], steps: 0, rs: crate::resample::Resampler::new(), wire: crate::wire::WireQueue::new() }
    }

    /// 롬을 물리고 전원을 켠다. 펌웨어는 512 KiB 여야 하고 웨이브는 2 MiB 칩 한 개 이상(최대 8 개)이어야 한다. `vl` = SC-88VL.
    pub fn start(&mut self, rom: &'static [u8], wave: &'static [u8], vl: bool) -> bool {
        if rom.len() != ROM_SIZE || wave.len() < WAVE_CHIP_SIZE {
            return false;
        }
        self.wire.clear();
        self.rom = rom;
        self.wave = wave;
        if !self.board.setup(rom, wave.len(), vl) {
            return false;
        }
        self.ready = true;
        self.frac = 0;
        self.prev = [0; 2];
        self.cur = [0; 2];
        self.steps = 0;
        self.rs.design(SAMPLE_RATE);
        true
    }

    /// XPGS(G-800 / XP-GS 카드)로 롬을 물리고 전원을 켠다. 펌웨어 512 KiB, 웨이브는 2 MiB 칩 5 개를 이은 10 MiB:
    /// 앞 8 MiB 는 SC-88 의 칩 넷(칩 선택선 0~3, `start` 와 같음), 뒤 2 MiB 는 XP-GS 카드 칩(칩 선택선 4)이다. 머리가 없어 LCD 는 비어 있다.
    pub fn start_xpgs(&mut self, rom: &'static [u8], wave: &'static [u8]) -> bool {
        if rom.len() != ROM_SIZE || wave.len() < 5 * WAVE_CHIP_SIZE {
            return false;
        }
        self.wire.clear();
        self.rom = rom;
        self.wave = wave;
        if !self.board.setup_xpgs(rom, wave.len()) {
            return false;
        }
        self.ready = true;
        self.frac = 0;
        self.prev = [0; 2];
        self.cur = [0; 2];
        self.steps = 0;
        self.rs.design(SAMPLE_RATE);
        true
    }

    /// XPGS: 진짜 MIDI OUT 으로 나간 바이트 하나 (다른 기종은 늘 `None`)
    pub fn pop_physical_midi_out(&mut self) -> Option<u8> {
        self.board.pop_physical_midi_out()
    }

    /// 서비스 LCD (25 칸이 두 줄로 이어진 글자 메모리)
    pub fn lcd(&self) -> &crate::cm32p::board::Lcd {
        self.board.lcd()
    }

    fn pull(&mut self) {
        let gap = if self.board.is_xpgs() { crate::wire::GAP_XPGS } else { crate::wire::GAP_MIDI };
        if let Some(b) = self.wire.tick(gap) {
            self.board.midi_in(0, b);
        }
        let roms = WaveRoms::from_chunks(self.wave, WAVE_CHIP_SIZE);
        let (l, r) = self.board.render_sample(self.rom, &roms);
        self.steps = self.steps.wrapping_add(1);
        self.prev = self.cur;
        self.cur = [(l >> SC88_SHIFT).clamp(-32767, 32767), (r >> SC88_SHIFT).clamp(-32767, 32767)];
        self.rs.push(self.cur[0], self.cur[1]);
    }
}

/// SC-88·XPGS 보드(XP 직렬 출력 C) 소리를 16비트로 줄이는 자리 옮김. SC-88Pro·SC-8850 껍데기와 같은 `>> 8` (XP 출력 끝 값 `1 << 23`).
/// 2026-12-13 에 `>> 11` 로 줄였던 것은 웨이브 롬 넷을 풀지 않고 써서 잡음이 크게 나던 때의 값이라 2026-12-15 에 되돌렸다.
/// (기기 사이의 남은 크기 차이는 기기 크기 맞춤 표 [`crate::level`] 에서 맞춘다)
const SC88_SHIFT: u32 = 8;

impl GsSynth for Sc88Synth {
    fn ready(&self) -> bool {
        self.ready
    }

    fn midi(&mut self, b: u8) {
        if self.ready {
            self.wire.push(b);
        }
    }

    fn reset(&mut self) {
        for b in GS_RESET {
            self.midi(b);
        }
    }

    fn render(&mut self, l: &mut [i32], r: &mut [i32]) {
        let n = l.len().min(r.len());
        for i in 0..n {
            if !self.ready {
                l[i] = 0;
                r[i] = 0;
                continue;
            }
            self.frac = self.frac.wrapping_add(STEP);
            while self.frac >= 0x10000 {
                self.frac -= 0x10000;
                self.pull();
            }
            (l[i], r[i]) = self.rs.out(self.frac);
        }
    }

    fn model_name(&self) -> &'static str {
        if self.board.is_xpgs() { "XPGS" } else { "SC-88" }
    }

    fn close(&mut self) {
        self.ready = false;
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn midi_dropped(&self) -> u32 {
        self.wire.dropped() + self.board.midi_dropped()
    }

    fn midi_backlog(&self) -> u32 {
        self.wire.backlog()
    }

    fn panel(&self) -> Option<([u8; 20], [u16; 16])> {
        // XPGS 는 화면이 없는 카드
        if self.board.is_xpgs() {
            return None;
        }
        crate::gs::lcd_line20(self.board.lcd().ddram()).map(|t| (t, [0; 16]))
    }

    fn voices(&self) -> Option<u8> {
        Some(self.board.active_voices())
    }

    fn set_buttons(&mut self, mask: u32) {
        self.board.set_buttons(mask & !1); // 전원(0 번)은 받지 않음
    }
}

impl core::fmt::Debug for Sc88Synth {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sc88Synth").field("ready", &self.ready).finish_non_exhaustive()
    }
}

/// 롬으로 도는 SC-88Pro (SC-88 과 같은 껍데기: 32 kHz → 48 kHz, 24비트 → 16비트)
pub struct Sc88ProSynth {
    board: Sc88Pro,
    variant: Variant,
    rom: &'static [u8],
    wave: &'static [u8],
    ready: bool,
    frac: u32,
    prev: [i32; 2],
    cur: [i32; 2],
    steps: u32,
    /// 48 kHz 변환기 (2026-12-12 선형 보간 → 거르는 변환, [`crate::resample`])
    rs: crate::resample::Resampler,
    /// 앞 표본의 LSP 와 이번 표본의 XP 목소리 준비를 두 코어에 나눌 길 (`None` 이면 혼자 차례로 — 소리는 같다)
    par: Option<&'static (dyn ParRun + Sync)>,
    /// MIDI IN 선 흉내 줄
    wire: crate::wire::WireQueue,
}

impl Default for Sc88ProSynth {
    fn default() -> Self {
        Self::new()
    }
}

impl Sc88ProSynth {
    /// 꺼진 상태
    pub const fn new() -> Self {
        Self { variant: Variant::Sc88Pro, board: Sc88Pro::new(), rom: &[], wave: &[], ready: false, frac: 0, prev: [0; 2], cur: [0; 2], steps: 0, rs: crate::resample::Resampler::new(), par: None, wire: crate::wire::WireQueue::new() }
    }

    /// LSP 와 XP 목소리 준비를 나란히 돌릴 길을 끼운다 (`None` 이면 혼자). 소리는 비트까지 같다. 껍데기가 일꾼 풀로 만든 [`ParRun`] 을 준다.
    pub fn set_par(&mut self, par: Option<&'static (dyn ParRun + Sync)>) {
        self.par = par;
    }

    /// 롬을 물리고 전원을 켠다. 펌웨어는 1 MiB(글자 짝 바로잡힘), 웨이브는 핀 순서를 푼 20 MiB 여야 한다.
    pub fn start(&mut self, rom: &'static [u8], wave: &'static [u8]) -> bool {
        self.start_variant(rom, wave, Variant::Sc88Pro)
    }

    /// 제품을 골라 롬을 물리고 전원을 켠다. 펌웨어 크기는 제품마다 다르다 (Pro 1 MiB, SK-88Pro·SC-880 2 MiB), 웨이브는 셋 다 같은 20 MiB.
    /// SK-88Pro 의 2 MiB 이미지는 [`super::pro::build_sk88pro_image`] 로 짠다. 공장 초기화는 하지 않는다 (필요하면 [`Sc88ProSynth::board_mut`] 로 [`Sc88Pro::factory_reset`]).
    pub fn start_variant(&mut self, rom: &'static [u8], wave: &'static [u8], variant: Variant) -> bool {
        if rom.len() != variant.rom_size() || wave.len() != super::pro::WAVE_SIZE {
            return false;
        }
        self.wire.clear();
        self.rom = rom;
        self.wave = wave;
        self.variant = variant;
        if !self.board.setup_variant(rom, wave.len(), variant) {
            return false;
        }
        self.ready = true;
        self.frac = 0;
        self.prev = [0; 2];
        self.cur = [0; 2];
        self.steps = 0;
        self.rs.design(SAMPLE_RATE);
        true
    }

    /// 보드 (화면·램프·단추를 보려면)
    pub fn board(&self) -> &Sc88Pro {
        &self.board
    }

    /// 보드 (단추 누르기)
    pub fn board_mut(&mut self) -> &mut Sc88Pro {
        &mut self.board
    }

    /// 공장 초기화를 이 롬으로 돈다 ([`Sc88Pro::factory_reset`])
    pub fn factory_reset(&mut self) {
        let roms = WaveRoms::from_chunks(self.wave, super::pro::WAVE_WINDOW);
        self.board.factory_reset(self.rom, &roms);
    }

    /// SC-880 의 점 화면을 그림으로 ([`Sc88Pro::render_lcd`])
    pub fn render_lcd(&self, out: &mut [u8]) {
        self.board.render_lcd(out);
    }

    fn pull(&mut self) {
        if let Some(b) = self.wire.tick(crate::wire::GAP_MIDI) {
            self.board.midi_in(0, b);
        }
        let roms = WaveRoms::from_chunks(self.wave, super::pro::WAVE_WINDOW);
        let (l, r) = match self.par {
            Some(p) => self.board.render_sample_par(self.rom, &roms, p),
            None => self.board.render_sample(self.rom, &roms),
        };
        self.steps = self.steps.wrapping_add(1);
        self.prev = self.cur;
        self.cur = [(l >> 8).clamp(-32767, 32767), (r >> 8).clamp(-32767, 32767)];
        self.rs.push(self.cur[0], self.cur[1]);
    }
}

impl GsSynth for Sc88ProSynth {
    fn ready(&self) -> bool {
        self.ready
    }

    fn midi(&mut self, b: u8) {
        if self.ready {
            self.wire.push(b);
        }
    }

    fn reset(&mut self) {
        for b in GS_RESET {
            self.midi(b);
        }
    }

    fn render(&mut self, l: &mut [i32], r: &mut [i32]) {
        let n = l.len().min(r.len());
        for i in 0..n {
            if !self.ready {
                l[i] = 0;
                r[i] = 0;
                continue;
            }
            self.frac = self.frac.wrapping_add(STEP);
            while self.frac >= 0x10000 {
                self.frac -= 0x10000;
                self.pull();
            }
            (l[i], r[i]) = self.rs.out(self.frac);
        }
    }

    fn model_name(&self) -> &'static str {
        match self.variant {
            Variant::Sc880 => "SC-880",
            Variant::Sk88Pro => "SK-88Pro",
            Variant::Sc88Pro if self.board.uses_serial_midi() => "VE-GS Pro",
            Variant::Sc88Pro => "SC-88Pro",
        }
    }

    fn close(&mut self) {
        self.ready = false;
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn midi_dropped(&self) -> u32 {
        self.wire.dropped() + self.board.midi_dropped()
    }

    fn midi_backlog(&self) -> u32 {
        self.wire.backlog()
    }

    fn panel(&self) -> Option<([u8; 20], [u16; 16])> {
        // SC-880 은 점 화면, VE-GS Pro 는 화면이 없는 카드 — 글자 화면이 있는 SC-88Pro·SK-88Pro 만
        if self.board.has_graphic_lcd() || self.board.uses_serial_midi() {
            return None;
        }
        crate::gs::lcd_line20(self.board.lcd().ddram()).map(|t| (t, [0; 16]))
    }

    fn voices(&self) -> Option<u8> {
        Some(self.board.active_voices())
    }

    fn lcd_bits(&self, out: &mut [u8; crate::gs::GFX_BYTES]) -> Option<(u8, u8)> {
        // 점 화면은 SC-880 만 (136×32)
        if !self.board.has_graphic_lcd() {
            return None;
        }
        let mut px = [0u8; super::pro::LCD_WIDTH * super::pro::LCD_HEIGHT];
        self.board.render_lcd(&mut px);
        crate::gs::pack_bits(&px, super::pro::LCD_WIDTH, super::pro::LCD_HEIGHT, out);
        Some((super::pro::LCD_WIDTH as u8, super::pro::LCD_HEIGHT as u8))
    }

    fn par(&self) -> Option<&'static (dyn ParRun + Sync)> {
        self.par
    }

    fn set_buttons(&mut self, mask: u32) {
        // 전원(0 번)은 받지 않음 — 단 SC-880 은 0 번이 WRITE 단추 (88emu `sc88pro.h`, 2026-12-12)
        let keep0 = self.board.variant() == super::pro::Variant::Sc880;
        self.board.set_buttons(if keep0 { mask } else { mask & !1 });
    }
}

impl core::fmt::Debug for Sc88ProSynth {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sc88ProSynth").field("ready", &self.ready).finish_non_exhaustive()
    }
}
