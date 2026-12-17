// made in Kim.T.W. 수정일 : 2026-12-12
//! MT-32 앞면 단추 흉내 (2026-12-12). Munt 는 펌웨어 없이 소리 부분만 옮긴 것이라 단추를 받는 곳이 없다 —
//! 실물 단추가 하는 일(파트 고르기·음색 묶음·음색·파트 음량·전체 음량)을 RAM 과 표시창에 직접 한다.
//! 단추 번호는 88emu `c_interface.h` 의 MT-32 번호(= Nuked-SC55-P256)를 따르고, −/+ 를 위해 우리 번호 넷을 더했다.
//! 소리는 MIDI 로 같은 일을 한 것과 같다 (음색 = 그 파트에 프로그램 체인지, 음량 = CC7·시스템 마스터 볼륨).

use super::core::Core;
use super::display::LCD_TEXT_SIZE;

/// 단추 비트 번호
pub mod bit {
    /// PART 1~3 (88emu 0·1·2)
    pub const PART1: u8 = 0;
    pub const PART2: u8 = 1;
    pub const PART3: u8 = 2;
    /// SOUND GROUP + (88emu 3 = SOUND GROUP)
    pub const GROUP_UP: u8 = 3;
    /// VOLUME + (88emu 4 = VOLUME)
    pub const VOL_UP: u8 = 4;
    /// PART 4·5 (88emu 8·9)
    pub const PART4: u8 = 8;
    pub const PART5: u8 = 9;
    /// RHYTHM (88emu 10)
    pub const RHYTHM: u8 = 10;
    /// SOUND + (88emu 11 = SOUND)
    pub const SOUND_UP: u8 = 11;
    /// MASTER VOLUME + (88emu 12 = MASTER VOLUME)
    pub const MASTER_UP: u8 = 12;
    /// 여기부터 우리 번호: 같은 단추의 − 쪽
    pub const GROUP_DOWN: u8 = 16;
    pub const VOL_DOWN: u8 = 17;
    pub const SOUND_DOWN: u8 = 19;
    pub const MASTER_DOWN: u8 = 20;
}

/// 음량 단추 한 번에 바뀌는 양 (0~100)
const VOL_STEP: i32 = 5;
/// 파트 번호 → 표시 글자
const PART_CH: [u8; 9] = *b"12345678R";

/// 앞면 단추 흉내 상태 (`Core` 안)
#[derive(Clone, Copy, Debug, Default)]
pub struct Panel {
    /// 앞 판 (새로 눌린 단추만 처리)
    pub prev: u32,
    /// 고른 파트 (0~4, 리듬 = 8)
    pub part: u8,
}

impl Core {
    /// 앞면 단추 판 (눌린 단추 `1 << bit::*` 의 합, 0 = 모두 뗌). 새로 눌린 단추마다 한 번 일한다
    pub fn panel_buttons(&mut self, mask: u32) {
        let new = mask & !self.panel.prev;
        self.panel.prev = mask;
        if !self.opened || new == 0 {
            return;
        }
        for b in 0..32u8 {
            if new & (1 << b) != 0 {
                self.panel_press(b);
            }
        }
    }

    fn panel_press(&mut self, b: u8) {
        use bit::*;
        let sel = |s: &mut Self, p: u8| {
            s.panel.part = p;
            s.panel_show_tone();
        };
        match b {
            PART1 => sel(self, 0),
            PART2 => sel(self, 1),
            PART3 => sel(self, 2),
            PART4 => sel(self, 3),
            PART5 => sel(self, 4),
            RHYTHM => sel(self, 8),
            GROUP_UP | GROUP_DOWN => self.panel_tone(if b == GROUP_UP { 64 } else { -64 }),
            SOUND_UP | SOUND_DOWN => self.panel_tone(if b == SOUND_UP { 1 } else { -1 }),
            VOL_UP | VOL_DOWN => {
                let p = usize::from(self.panel.part);
                let v = (i32::from(self.patch_output_level(p)) + if b == VOL_UP { VOL_STEP } else { -VOL_STEP }).clamp(0, 100);
                // CC7 과 같은 길 (0~127 → 0~100)
                self.part_set_volume(p, ((v * 127 + 99) / 100) as u32);
                let mut t = [b' '; LCD_TEXT_SIZE];
                t[0] = PART_CH[p];
                t[1] = b'|';
                t[2..8].copy_from_slice(b"Volume");
                Self::panel_num(&mut t[9..12], self.patch_output_level(p));
                self.panel_message(&t);
            }
            MASTER_UP | MASTER_DOWN => {
                let v = (i32::from(self.system_master_vol()) + if b == MASTER_UP { VOL_STEP } else { -VOL_STEP }).clamp(0, 100);
                self.ram[super::core::SYSTEM_OFF + 22] = v as u8;
                self.refresh_system_master_vol();
                self.display_set_main_display_mode();
            }
            _ => {}
        }
    }

    /// 고른 파트의 음색을 `d` 만큼 (±1 = 음색, ±64 = 묶음 A·B·I·R) 옮긴다. 리듬 파트는 음색이 없다
    fn panel_tone(&mut self, d: i32) {
        let p = usize::from(self.panel.part);
        if p == 8 {
            self.panel_show_tone();
            return;
        }
        let abs = i32::from(self.patch_timbre_group(p) & 3) * 64 + i32::from(self.patch_timbre_num(p) & 63);
        let n = (abs + d).rem_euclid(256);
        let o = Self::patch_temp_off(p);
        self.ram[o] = (n / 64) as u8;
        self.ram[o + 1] = (n % 64) as u8;
        self.part_reset_timbre(p);
        self.part_refresh(p);
        self.panel_show_tone();
    }

    /// 고른 파트의 음색을 표시창에 (프로그램 체인지 때와 같은 글: `1|A11 AcouPiano1`). 리듬은 `R|Rhythm`
    fn panel_show_tone(&mut self) {
        let p = usize::from(self.panel.part);
        if p == 8 {
            let mut t = [b' '; LCD_TEXT_SIZE];
            t[..8].copy_from_slice(b"R|Rhythm");
            self.panel_message(&t);
        } else {
            self.display_program_changed(p);
        }
    }

    /// 잠깐 보이는 글 (프로그램 체인지 글처럼 조금 뒤 원래 화면으로)
    fn panel_message(&mut self, t: &[u8; LCD_TEXT_SIZE]) {
        self.display_panel_message(t);
    }

    /// 0~100 을 오른쪽 맞춤 세 자리로
    fn panel_num(out: &mut [u8], v: u8) {
        let s = [v / 100, v / 10 % 10, v % 10];
        let mut lead = true;
        for (i, &d) in s.iter().enumerate() {
            lead &= d == 0 && i < 2;
            out[i] = if lead { b' ' } else { b'0' + d };
        }
    }
}
