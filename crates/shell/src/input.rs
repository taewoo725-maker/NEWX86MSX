// made in Kim.T.W. 수정일 : 2026-12-09
//! 스캔 코드 바이트 → MSX 키 행렬, 누름 시간 규칙 — 9.0.23 `kernel/input.c` 와 같음 (S1b).
//!
//! BIOS 는 키 행렬을 3 프레임마다 읽는다. 그래서:
//! 1. 누른 키는 최소 3 프레임 눌림(방향키는 1) — 빠른 뗌은 그 키만 미룸
//! 2. 같은 키를 다시 누를 때는 뗀 상태가 최소 3 프레임 보인 뒤
//! 3. 서로 다른 일반 키의 새 누름 사이는 최소 3 프레임 (Shift·Ctrl·Alt, MSX 8행 키는 예외)
//! 4. 그 키 행을 Z80 이 한 번은 읽어야 뗌 (안 읽혀도 20 프레임 지나면 뗌)
//!
//! 조건이 안 되면 [`Input::byte`] 가 `false`(미룸)를 돌려주고, 부르는 쪽은 그 바이트부터 다음 프레임에 다시 넣는다.

use crate::keymap::{KeyState, Keymap};

const KEY_MIN_FRAMES: u64 = 3;

/// 입력 계층 (9.0.23 `Input`)
pub struct Input {
    pub km: Keymap,
    pub ks: KeyState,
    e0: bool,
    e1: u8,
    press_frame: [u64; 256],
    release_frame: [u64; 256],
    last_new_press: u64,
    release_pending: [bool; 256],
    press_row: [i8; 256],
    press_reads: [u32; 256],
    /// 진단(앱 기록): MSX 가 그 키의 행을 한 번도 안 읽어 20 프레임 만에 억지로 뗀 수와 마지막 그 키·행 (= 프로그램이 키를 못 봄)
    pub unread: u32,
    pub unread_key: u16,
    pub unread_row: i8,
}

fn is_modifier(key: usize) -> bool {
    matches!(key, 0x2A | 0x36 | 0x1D | 0x9D | 0x38 | 0xB8 | 0xAA | 0xB6)
}

impl Input {
    /// 9.0.23 `input_init` (배열 `layout`, 기종 키보드 `mkbd`)
    pub fn new(layout: u8, mkbd: u8) -> Self {
        let mut s = Self {
            km: Keymap::new(layout, mkbd),
            ks: KeyState::default(),
            e0: false,
            e1: 0,
            press_frame: [0; 256],
            release_frame: [0u64.wrapping_sub(KEY_MIN_FRAMES); 256],
            last_new_press: 0u64.wrapping_sub(KEY_MIN_FRAMES),
            release_pending: [false; 256],
            press_row: [0; 256],
            press_reads: [0; 256],
            unread: 0,
            unread_key: 0,
            unread_row: -1,
        };
        s.km.init(&mut s.ks);
        s
    }

    fn min_frames(&self, key: usize) -> u64 {
        if matches!(key, 0xC8 | 0xCB | 0xCD | 0xD0) && self.km.press_row(&self.ks, key) == 8 {
            1
        } else {
            KEY_MIN_FRAMES
        }
    }

    /// 뗄 때: 그 키 행을 MSX 가 한 번도 안 읽었으면 앱 기록에 셈
    fn note_release(&mut self, reads: &[u32; 11], key: usize) {
        let row = self.press_row[key];
        if (0..=10).contains(&row) && reads[row as usize] == self.press_reads[key] {
            self.unread = self.unread.wrapping_add(1);
            self.unread_key = key as u16;
            self.unread_row = row;
        }
    }

    fn release_ok(&self, frame: u64, reads: &[u32; 11], key: usize) -> bool {
        if frame.wrapping_sub(self.press_frame[key]) < self.min_frames(key) {
            return false;
        }
        let row = self.press_row[key];
        if !(0..=10).contains(&row) {
            return true;
        }
        reads[row as usize] != self.press_reads[key]
            || frame.wrapping_sub(self.press_frame[key]) >= 20
    }

    /// 바이트 하나 (9.0.23 `input_byte`). `false` = 미룸(다음 프레임에 이 바이트부터 다시).
    /// `frame` = MSX 프레임 수, `reads` = 행마다 Z80 이 읽은 횟수.
    pub fn byte(&mut self, frame: u64, reads: &[u32; 11], c: u8) -> bool {
        if c == 0xE0 {
            self.e0 = true;
            return true;
        }
        if c == 0xE1 {
            self.e1 = 5;
            return true;
        }
        if self.e1 > 0 {
            self.e1 -= 1;
            return true;
        }
        if matches!(c, 0xFA | 0xFE | 0xEE | 0x00 | 0xFF) {
            self.e0 = false;
            return true;
        }
        let key = usize::from(c & 0x7F) | if self.e0 { 0x80 } else { 0 };
        let press = c & 0x80 == 0;
        if press && self.release_pending[key] {
            return false; // 규칙 2: 미뤄 둔 뗌이 먼저
        }
        if press && !self.ks.held[key] {
            if frame.wrapping_sub(self.release_frame[key]) < self.min_frames(key) {
                return false;
            }
            if !is_modifier(key)
                && frame.wrapping_sub(self.last_new_press) < KEY_MIN_FRAMES
                && self.km.press_row(&self.ks, key) != 8
            {
                return false; // 규칙 3
            }
        }
        self.e0 = false;
        if press {
            if !self.ks.held[key] {
                self.press_frame[key] = frame;
                let r = self.km.press_row(&self.ks, key);
                let ok = (0..=10).contains(&r);
                self.press_row[key] = if ok { r } else { -1 };
                self.press_reads[key] = if ok { reads[r as usize] } else { 0 };
                if !is_modifier(key) {
                    self.last_new_press = frame;
                }
            }
            self.km.event(&mut self.ks, key, true);
        } else if self.ks.held[key] && !self.release_ok(frame, reads, key) {
            self.release_pending[key] = true; // 규칙 1
        } else {
            if self.ks.held[key] {
                self.note_release(reads, key);
            }
            self.km.event(&mut self.ks, key, false);
            self.release_frame[key] = frame;
        }
        true
    }

    /// 프레임마다: 미뤄 둔 뗌 반영 후 키 행렬 (9.0.23 `input_frame`)
    pub fn frame(&mut self, frame: u64, reads: &[u32; 11], kbd: &mut [u8; 16]) {
        for key in 0..256 {
            if self.release_pending[key] && self.release_ok(frame, reads, key) {
                self.release_pending[key] = false;
                self.note_release(reads, key);
                self.km.event(&mut self.ks, key, false);
                self.release_frame[key] = frame;
            }
        }
        self.km.matrix(&self.ks, kbd);
    }
}

