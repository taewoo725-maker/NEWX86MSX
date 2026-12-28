// made in Kim.T.W. 수정일 : 2026-12-28
//! MIDI 믹서 창 (U-15) — 9.0.23 `kernel/fe_midimix.inc`(창 19, 5.2.53·5.2.66 디자인 A안 콘솔 스트립)를 옮김.
//!
//! 꽂힌 기계마다 세로 띠: 번호·이름·설명, LCD, 받는 채널 4×4 불(받음 = 파란 칸, Note On 이 오면 노란 불), 좌우, 페이더 + LED 계기, 값·켜기.
//! 빈 자리는 "+ 음원 꽂기". 모든 기계 소리의 합은 소리 믹서의 MIDI 채널(여기에는 합침 띠가 없음). 소리 믹서처럼 화면 아래 팝업이고 MSX 는 멈추지 않는다.
//! 값은 기계(`MidiDev`)에 바로 들어가 다음 프레임부터 소리에 쓰인다.
//!
//! 키(세트 1 스캔 코드, 확장 키 + 0x80): Tab 다음 기계 · ↑/↓·+/− 음량 ±5 · ←/→ 좌우 ±10 · `\` 가운데 · 1~9 0 Q~Y 채널 1~16 ·
//! Enter 켜기/끄기 · A 모두 켜기/끄기 번갈아 · D 기본값(MT-32 는 채널 2~10) · Esc 닫기. 바꾼 값은 닫을 때 자동 저장(부르는 쪽).
//! 이 파일은 모델과 그리기만 — 장치 접근은 없어 호스트에서 시험한다.

use crate::font::Font;
use crate::lang::{S, tr};
use crate::overlay::{self, Canvas};
use msx_core::mididev::{
    self, MDK_FILE, MDK_GM, MDK_GS, MDK_MT32, MDK_USB, MIDI_DEV_MAX, MIDI_PLUG_MAX, MidiBus, MidiDev,
};

/// 키 하나의 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MmEvent {
    None,
    /// 기계 값이 바뀌었다 (부르는 쪽이 설정 줄에 옮김)
    Changed,
    /// 닫기 — 바꾼 것이 있으면 부르는 쪽이 이때 설정을 저장한다 (자동 저장)
    Close,
}

/// 기계가 지금 실제로 내는 음원 (부르는 쪽이 `Msx::midi_dev_eng`·`Gm5::mode` 로 채움)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DevSound {
    #[default]
    None,
    Fm,
    Sf2,
    Mt32,
    Sc55,
    Sc88,
    Sc88Pro,
    Sc8850,
    Sc8820,
    Sc880,
    Sk88Pro,
    VeGsPro,
    Xpgs,
    Sc155,
    Sc55St,
    ScB55,
    Scc1a,
    /// Roland JV-1080 (GM 모드, 2026-12-13)
    Jv1080,
    /// Roland XV-3080 (GM 모드, 2026-12-13)
    Xv3080,
    /// Roland MV-30 (GM 이 아닌 뮤직 스튜디오, 2026-12-13)
    Mv30,
    /// MT-32 에 CM-32P 가 붙은 CM-64
    Cm64,
    /// CM-32L 롬의 MT-32 음원 (앞면 단추·LCD 없음, 2026-12-12)
    Cm32l,
    /// SC-55 초기형 (mkII 와 같은 단추, 그림만 다름, 2026-12-12)
    Sc55Mk1,
    /// USB MIDI 장치로 내보내는 기계 (음원 없음, 전면창 그림만, 2026-12-12)
    UsbOut,
    /// `.mid` 녹음기 (음원 없음, 전면창 그림만, 2026-12-12)
    MidRec,
}

/// 그릴 때의 바깥 상태
#[derive(Clone, Copy, Debug, Default)]
pub struct MmEnv<'a> {
    pub sound: [DevSound; MIDI_DEV_MAX],
    /// 불러온 SoundFont 이름 (없으면 빈 글)
    pub sf: &'a str,
    /// USB MIDI 장치가 있음
    pub usb_ok: bool,
    /// `.mid` 녹음기가 모으는 중
    pub recording: bool,
    /// ms (채널 불 400 ms)
    pub now: u32,
}

/// 칸: 0 음량, 1 좌우, 2 켜기, 3~18 채널 1~16 (9.0.23 `mm_col`)
const MM_COLS: usize = 19;

/// 색 (0x00RRGGBB) — 9.0.23 UI 색 이름
const C_ACC: u32 = 0x0040_A0F0;
const C_ACC2: u32 = 0x0070_C8FF;
const C_WARN: u32 = 0x00F0_C040;
const C_OK: u32 = 0x0050_D070;
const C_BAD: u32 = 0x00E0_5050;
const C_FIELD: u32 = 0x0010_1820;
const C_FAINT: u32 = 0x0060_7080;
const C_CARD: u32 = 0x0028_3040;
const C_ROWSEL: u32 = 0x0034_4660;

pub struct MidiMixWin {
    pub row: usize,
    pub col: usize,
    /// 채널 불: 마지막 Note On 수, 켜진 시각 (9.0.23 `mm_cnt`·`mm_lit`)
    cnt: [[u16; 16]; MIDI_DEV_MAX],
    lit: [[u32; 16]; MIDI_DEV_MAX],
}

impl Default for MidiMixWin {
    fn default() -> Self {
        Self::new()
    }
}

/// 9.0.23 `mm_default`: MT-32 실기 기본 채널 2~10, 그 밖 모두
fn mm_default(d: &mut MidiDev) {
    // CM-64(opt 2)는 PCM 쪽이 채널 11~16 을 맡으므로 2~16 (2026-12-28)
    d.rx_mask = match (d.kind, d.opt) {
        (MDK_MT32, 2) => 0xFFFE,
        (MDK_MT32, _) => 0x03FE,
        _ => 0xFFFF,
    };
}

/// 1~9 0 = 채널 1~10, Q~Y = 11~16 (세트 1)
const CHK: [u8; 16] = [
    0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15,
];

impl MidiMixWin {
    pub const fn new() -> Self {
        Self {
            row: 0,
            col: 0,
            cnt: [[0; 16]; MIDI_DEV_MAX],
            lit: [[0; 16]; MIDI_DEV_MAX],
        }
    }

    /// 창을 열 때 (9.0.23 `open_midimix`)
    pub fn open(&mut self, bus: &MidiBus) {
        if self.row >= bus.n {
            self.row = 0;
        }
        if self.col >= MM_COLS {
            self.col = 0;
        }
    }

    /// 키 하나 (9.0.23 `midimix_key`) — `code` = 세트 1 스캔 코드(확장 + 0x80)
    pub fn key(&mut self, code: u8, bus: &mut MidiBus) -> MmEvent {
        if bus.n == 0 {
            return if code == 0x01 || code == 0x1C {
                MmEvent::Close
            } else {
                MmEvent::None
            };
        }
        if self.row >= bus.n {
            self.row = bus.n - 1;
        }
        let n = bus.n;
        let d = &mut bus.dev[self.row];
        if let Some(c) = CHK.iter().position(|&k| k == code) {
            d.rx_mask ^= 1 << c;
            self.col = 3 + c;
            return MmEvent::Changed;
        }
        // 키 약속 (2026-12-13 점검 31번 — 화살표는 늘 이동만, 값은 [ ], 처음 값은 \):
        // ←/→·Tab = 음원 고르기, ↑/↓ = 줄 이동(채널 ↔ 좌우 ↔ 음량 ↔ 켜기/끄기), [ ] = 고른 줄의 값, \ = 처음 값, Enter = 켜기/끄기(채널 줄이면 그 채널)
        // 세로 차례: 채널(3~18) → 좌우(1) → 음량(0) → 켜기/끄기(2)
        let line = |col: usize| match col {
            3.. => 0usize,
            1 => 1,
            0 => 2,
            _ => 3,
        };
        let col_of = |ln: usize, keep: usize| match ln {
            0 => if keep >= 3 { keep } else { 3 },
            1 => 1,
            2 => 0,
            _ => 2,
        };
        match code {
            0x01 => return MmEvent::Close,
            // Tab·→ = 다음 음원, ← = 앞 음원 (끝에서 처음으로)
            0x0F | 0xCD => {
                self.row = (self.row + 1) % n;
                return MmEvent::None;
            }
            0xCB => {
                self.row = (self.row + n - 1) % n;
                return MmEvent::None;
            }
            0xC8 => {
                let ln = line(self.col);
                self.col = col_of(ln.saturating_sub(1), self.col);
                return MmEvent::None;
            }
            0xD0 => {
                let ln = line(self.col);
                self.col = col_of((ln + 1).min(3), self.col);
                return MmEvent::None;
            }
            // [ ] = 값 (채널 줄에서는 고를 채널을 옮김)
            0x1A | 0x1B => {
                let up = code == 0x1B;
                match self.col {
                    0 => {
                        d.vol = if up { (d.vol + 5).min(100) } else { d.vol.saturating_sub(5) };
                        if up {
                            d.mute = false;
                        }
                    }
                    1 => d.pan = if up { (d.pan + 10).min(100) } else { (d.pan - 10).max(-100) },
                    2 => d.mute = !up,
                    c => {
                        self.col = if up { (c + 1).min(MM_COLS - 1) } else { (c - 1).max(3) };
                        return MmEvent::None;
                    }
                }
            }
            // \ = 처음 값 (음량 100 · 가운데 · 켬 · 채널 모두)
            0x2B => match self.col {
                0 => {
                    d.vol = 100;
                    d.mute = false;
                }
                1 => d.pan = 0,
                2 => d.mute = false,
                _ => d.rx_mask = 0xFFFF,
            },
            // 숫자판 + / − 와 = / − 키 = 음량 (바로 가기)
            0x0D | 0x4E => {
                d.vol = (d.vol + 5).min(100);
                d.mute = false;
                self.col = 0;
            }
            0x0C | 0x4A => {
                d.vol = d.vol.saturating_sub(5);
                self.col = 0;
            }
            0x1C | 0x9C => {
                if self.col >= 3 {
                    d.rx_mask ^= 1 << (self.col - 3);
                } else {
                    d.mute = !d.mute;
                    self.col = 2;
                }
            }
            // A: 채널이 다 켜져 있으면 모두 끄고, 아니면 모두 켠다
            0x1E => d.rx_mask = if d.rx_mask == 0xFFFF { 0 } else { 0xFFFF },
            0x20 => {
                mm_default(d);
                d.vol = 100;
                d.pan = 0;
                d.mute = false;
            }
            _ => return MmEvent::None,
        }
        MmEvent::Changed
    }

    /// 짧은 이름 (9.0.23 `mm_dev_name`)
    pub fn dev_name(d: &MidiDev) -> &'static str {
        match d.kind {
            MDK_GM => {
                if d.opt != 0 {
                    "GM-FM"
                } else {
                    "GM-SF"
                }
            }
            MDK_GS => "SC-55",
            k => mididev::class(k).short_name,
        }
    }

    /// 설명 줄 (9.0.23 `mm_dev_full`)
    fn dev_full(d: &MidiDev, snd: DevSound, env: &MmEnv<'_>, out: &mut Txt) {
        match d.kind {
            MDK_MT32 => {
                out.put(if snd == DevSound::Cm64 {
                    "Roland CM-64 (munt + CM-32P)"
                } else if d.opt != 0 {
                    "Roland CM-32L (munt)"
                } else {
                    "Roland MT-32 (munt)"
                });
                if !matches!(snd, DevSound::Mt32 | DevSound::Cm64 | DevSound::Cm32l) {
                    out.put(" · ");
                    out.put(tr(S::MmNoRomFm));
                }
            }
            MDK_GS if matches!(snd, DevSound::Sc55 | DevSound::Sc55Mk1) => out.put("Roland SC-55 · Nuked-SC55"),
            MDK_GS if snd == DevSound::Sc88 => out.put("Roland SC-88 · H8/500 + XP"),
            MDK_GS if snd == DevSound::Sc88Pro => out.put("Roland SC-88Pro · H8/500 + XP + LSP"),
            MDK_GS if snd == DevSound::Sc8850 => out.put("Roland SC-8850 · SH-2 + XP×2 + LSP"),
            MDK_GS if snd == DevSound::Sc8820 => out.put("Roland SC-8820 · SH-2 + XP + LSP"),
            MDK_GS if snd == DevSound::Sc880 => out.put("Roland SC-880 · H8/500 + XP + LSP"),
            MDK_GS if snd == DevSound::Sk88Pro => out.put("Roland SK-88Pro · H8/500 + XP + LSP"),
            MDK_GS if snd == DevSound::VeGsPro => out.put("Roland VE-GS Pro · H8/500 + XP + LSP"),
            MDK_GS if snd == DevSound::Xpgs => out.put("Roland XP-GS · H8/500 + XP"),
            MDK_GS if snd == DevSound::Sc155 => out.put("Roland SC-155 · H8/532 + Nuked-SC55"),
            MDK_GS if snd == DevSound::Sc55St => out.put("Roland SC-55ST · H8/532 + Nuked-SC55"),
            MDK_GS if snd == DevSound::ScB55 => out.put("Roland SC-B55 · H8/532 + Nuked-SC55"),
            MDK_GS if snd == DevSound::Scc1a => out.put("Roland SCC-1A · H8/532 + Nuked-SC55"),
            MDK_GS if snd == DevSound::Jv1080 => out.put("Roland JV-1080 · SH-1 + XP"),
            MDK_GS if snd == DevSound::Xv3080 => out.put("Roland XV-3080 · SH-2 + XP×2"),
            MDK_GS if snd == DevSound::Mv30 => out.put("Roland MV-30 · 80C196 + LP/TVF/RCC"),
            MDK_GS => {
                out.put("Roland SC-55 · GS · ");
                out.put(if snd == DevSound::Sf2 && !env.sf.is_empty() {
                    env.sf
                } else {
                    "FM"
                });
            }
            MDK_GM => {
                out.put(tr(S::MmGmModule));
                out.put(if d.opt != 0 {
                    tr(S::MmBuiltinFm)
                } else if snd == DevSound::Sf2 && !env.sf.is_empty() {
                    env.sf
                } else {
                    tr(S::MmNoSf)
                });
            }
            MDK_USB => {
                out.put(tr(S::MmUsbDev));
                if !env.usb_ok {
                    out.put(tr(S::MmNotFound));
                }
            }
            _ => out.put(tr(S::MmRecorder)),
        }
        if d.port == mididev::MDP_SFG {
            out.put(tr(S::MmJackSfg));
        } else if d.port == mididev::MDP_MSXMIDI {
            out.put(tr(S::MmJackMsx));
        }
    }

    /// LCD 글 (9.0.23 `mm_lcd_text` — 곡이 보낸 글자가 있으면 그것)
    fn lcd_text(d: &MidiDev, snd: DevSound, env: &MmEnv<'_>, out: &mut Txt) {
        if d.lcd_seq != 0 && matches!(d.kind, MDK_MT32 | MDK_GS) {
            out.put(d.lcd_text());
            return;
        }
        match d.kind {
            MDK_MT32 => {
                out.put(if snd == DevSound::Cm64 {
                    "CM-64 "
                } else if d.opt != 0 {
                    "CM-32L "
                } else {
                    "MT-32 "
                });
                if matches!(snd, DevSound::Mt32 | DevSound::Cm64 | DevSound::Cm32l) {
                    out.put("READY");
                }
            }
            MDK_GM => out.put(if snd == DevSound::Sf2 {
                "GM SoundFont"
            } else {
                "GM FM"
            }),
            MDK_GS => out.put(match snd {
                DevSound::Sc55 | DevSound::Sc55Mk1 => "SC-55",
                DevSound::Sc88 => "SC-88",
                DevSound::Sc88Pro => "SC-88Pro",
                DevSound::Sc8850 => "SC-8850",
                DevSound::Sc8820 => "SC-8820",
                DevSound::Sc880 => "SC-880",
                DevSound::Sk88Pro => "SK-88Pro",
                DevSound::VeGsPro => "VE-GS Pro",
                DevSound::Xpgs => "XPGS",
                DevSound::Sc155 => "SC-155",
                DevSound::Sc55St => "SC-55ST",
                DevSound::ScB55 => "SC-B55",
                DevSound::Scc1a => "SCC-1A",
                DevSound::Jv1080 => "JV-1080",
                DevSound::Xv3080 => "XV-3080",
                DevSound::Mv30 => "MV-30",
                DevSound::Sf2 => "SC-55 GS",
                _ => "SC-55 FM",
            }),
            MDK_USB => out.put(if env.usb_ok { "USB OUT" } else { "USB --" }),
            MDK_FILE => out.put(if env.recording { "REC" } else { "REC STBY" }),
            _ => {}
        }
    }

    /// 창 자리 (9.0.23 `midipop_rect`): 띠 4개가 들어가는 폭, 화면 아래
    fn rect(cw: u32, ch: u32, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        let lh = (f.height + 4) * sc;
        let slh = (f.height + 2) * sc;
        let m = 10 * sc;
        let mut w = if cw > 2 * m { cw - 2 * m } else { cw };
        let want = MIDI_PLUG_MAX as u32 * 240 * sc + (MIDI_PLUG_MAX as u32 - 1) * 14 * sc + 2 * 14 * sc + 8 * sc;
        w = w.min(want);
        let minh = 2 * lh + 2 * slh + 3 * lh + 4 * (slh + 10 * sc) + 2 * slh + 220 * sc + lh;
        let h = (ch * 3 / 5).max(minh).min(ch.saturating_sub(2 * m));
        let x = m + if cw > 2 * m { (cw - 2 * m - w) / 2 } else { 0 };
        (x, ch.saturating_sub(h + m), w, h)
    }

    /// 그린다 — 그린 사각형 `(x, y, w, h)`
    pub fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        bus: &MidiBus,
        env: &MmEnv<'_>,
        status: &str,
    ) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c, bus, env, status);
            return crate::browse_ui::card_rect(c);
        }
        let (ox, oy, ow, oh) = Self::rect(c.w, c.h, f, sc);
        let fh = f.height * sc;
        let lh = fh + 4 * sc;
        let slh = fh + 2 * sc;
        let tw = |s: &str| f.text_width(s) * sc;
        // 카드: 제목 띠 + 바탕 + 아래 명령 줄
        c.fill_rect(ox, oy, ow, oh, overlay::BACK);
        c.frame(ox, oy, ow, oh, overlay::BORDER);
        let head = lh + slh + 6 * sc;
        c.fill_rect(
            ox + 1,
            oy + 1,
            ow.saturating_sub(2),
            head,
            overlay::TITLE_BG,
        );
        c.text_s(
            f,
            ox + 12 * sc,
            oy + 3 * sc,
            tr(S::MmTitle),
            overlay::TEXT,
            None,
            sc,
        );
        c.text_s(
            f,
            ox + 12 * sc,
            oy + 3 * sc + lh,
            overlay::fit(f, tr(S::MmSub), ow.saturating_sub(24 * sc) / sc),
            overlay::HELP,
            None,
            sc,
        );
        if !status.is_empty() {
            let sw = tw(status);
            c.text_s(
                f,
                ox + ow.saturating_sub(sw + 12 * sc),
                oy + 3 * sc,
                status,
                overlay::NOTE,
                None,
                sc,
            );
        }
        let cmd_h = lh + 6 * sc;
        let cy = oy + oh - cmd_h;
        c.fill_rect(
            ox + 1,
            cy,
            ow.saturating_sub(2),
            cmd_h - 1,
            overlay::TITLE_BG,
        );
        c.text_s(
            f,
            ox + 12 * sc,
            cy + 3 * sc,
            overlay::fit(f, tr(S::MmHelp), ow.saturating_sub(24 * sc) / sc),
            overlay::HELP,
            None,
            sc,
        );
        let bx = ox + 14 * sc;
        let by = oy + head + 10 * sc;
        let bw = ow.saturating_sub(28 * sc);
        let bh = cy.saturating_sub(by + 10 * sc);
        let gap = 14 * sc;
        let sw = (bw.saturating_sub(gap * 3) / 4).min(300 * sc);
        let x0 = bx + bw.saturating_sub(sw * 4 + gap * 3) / 2;
        if bus.n > 0 && self.row >= bus.n {
            self.row = bus.n - 1;
        }
        if bus.n == 0 {
            let t = tr(S::MmNoDev);
            c.text_s(
                f,
                ox + ow.saturating_sub(tw(t)) / 2,
                by + bh / 2,
                t,
                C_FAINT,
                None,
                sc,
            );
        }
        for i in 0..MIDI_PLUG_MAX {
            let sx = x0 + i as u32 * (sw + gap);
            if i >= bus.n {
                // 빈 자리
                c.frame(sx, by, sw, bh, overlay::BORDER);
                let mut nb = [0u8; 1];
                nb[0] = b'1' + i as u8;
                let num = core::str::from_utf8(&nb).unwrap_or("");
                let mid = by + bh / 2;
                c.text_s(
                    f,
                    sx + sw.saturating_sub(tw(num)) / 2,
                    mid.saturating_sub(slh + 4 * sc),
                    num,
                    C_FAINT,
                    None,
                    sc,
                );
                let e = overlay::fit(f, tr(S::MmEmptySlot), sw.saturating_sub(8 * sc) / sc);
                c.text_s(
                    f,
                    sx + sw.saturating_sub(tw(e)) / 2,
                    mid + 2 * sc,
                    e,
                    C_FAINT,
                    None,
                    sc,
                );
                continue;
            }
            let d = &bus.dev[i];
            let snd = env.sound[i];
            let foc = i == self.row;
            let on = !d.mute;
            c.fill_rect(sx, by, sw, bh, if foc { C_ROWSEL } else { C_CARD });
            c.frame(
                sx,
                by,
                sw,
                bh,
                if foc {
                    overlay::SEL_BG
                } else {
                    overlay::BORDER
                },
            );
            let ix = sx + 12 * sc;
            let iw = sw.saturating_sub(24 * sc);
            let iwc = iw / sc.max(1);
            let mut y = by + 12 * sc;
            // 번호 + 이름
            let bs = slh + 4 * sc;
            c.fill_rect(
                ix,
                y,
                bs,
                bs,
                if foc {
                    overlay::SEL_BG
                } else {
                    overlay::TITLE_BG
                },
            );
            let nb = [b'1' + i as u8];
            let num = core::str::from_utf8(&nb[..]).unwrap_or("");
            c.text_s(
                f,
                ix + bs.saturating_sub(tw(num)) / 2,
                y + 3 * sc,
                num,
                if foc {
                    overlay::SEL_TEXT
                } else {
                    overlay::HELP
                },
                None,
                sc,
            );
            let nm = Self::dev_name(d);
            c.text_s(
                f,
                ix + bs + 8 * sc,
                y + 3 * sc,
                overlay::fit(f, nm, iwc.saturating_sub((bs + 8 * sc) / sc)),
                if on { overlay::TEXT } else { overlay::HELP },
                None,
                sc,
            );
            y += bs + 6 * sc;
            let mut t = Txt::new();
            Self::dev_full(d, snd, env, &mut t);
            c.text_s(
                f,
                ix,
                y,
                overlay::fit(f, t.as_str(), iwc),
                overlay::HELP,
                None,
                sc,
            );
            y += slh + 8 * sc;
            // LCD
            let lcd_h = slh + 10 * sc;
            c.fill_rect(ix, y, iw, lcd_h, C_FIELD);
            c.frame(ix, y, iw, lcd_h, overlay::BORDER);
            let mut t = Txt::new();
            Self::lcd_text(d, snd, env, &mut t);
            let lc = if !on {
                C_FAINT
            } else if d.kind == MDK_MT32 {
                C_OK
            } else if d.kind == MDK_GS {
                C_WARN
            } else {
                C_ACC
            };
            c.text_s(
                f,
                ix + 8 * sc,
                y + 6 * sc,
                overlay::fit(f, t.as_str(), iwc.saturating_sub(16)),
                lc,
                None,
                sc,
            );
            y += lcd_h + 10 * sc;
            // 받는 채널 4×4
            let cg = 4 * sc;
            let cw = iw.saturating_sub(3 * cg) / 4;
            let chh = slh + 6 * sc;
            for ch in 0..16usize {
                let gx = ix + (ch % 4) as u32 * (cw + cg);
                let gy = y + (ch / 4) as u32 * (chh + cg);
                let rx = d.rx_mask >> ch & 1 != 0;
                let sel = foc && self.col == 3 + ch;
                if self.cnt[i][ch] != d.ch_on[ch] {
                    self.cnt[i][ch] = d.ch_on[ch];
                    self.lit[i][ch] = env.now.max(1);
                }
                let lit =
                    rx && on && self.lit[i][ch] != 0 && env.now.wrapping_sub(self.lit[i][ch]) < 400;
                let fill = if lit {
                    C_WARN
                } else if rx {
                    if on { C_ACC } else { C_FAINT }
                } else {
                    C_FIELD
                };
                c.fill_rect(gx, gy, cw, chh, fill);
                c.frame(
                    gx,
                    gy,
                    cw,
                    chh,
                    if sel {
                        overlay::TEXT
                    } else if rx {
                        fill
                    } else {
                        overlay::BORDER
                    },
                );
                let mut tb = [0u8; 2];
                let tn = if ch + 1 >= 10 {
                    tb = [b'1', b'0' + (ch + 1 - 10) as u8];
                    2
                } else {
                    tb[0] = b'1' + ch as u8;
                    1
                };
                let ts = core::str::from_utf8(&tb[..tn]).unwrap_or("");
                c.text_s(
                    f,
                    gx + cw.saturating_sub(tw(ts)) / 2,
                    gy + 4 * sc,
                    ts,
                    if rx { overlay::SEL_TEXT } else { C_FAINT },
                    None,
                    sc,
                );
            }
            y += 4 * (chh + cg) + 8 * sc;
            // 좌우
            let mut pt = Txt::new();
            if d.pan == 0 {
                pt.put("C");
            } else {
                pt.put(if d.pan < 0 { "L" } else { "R" });
                pt.num(u32::from(d.pan.unsigned_abs()));
            }
            let psel = foc && self.col == 1;
            c.text_s(f, ix, y, "L", overlay::HELP, None, sc);
            c.text_s(
                f,
                ix + iw.saturating_sub(tw("R")),
                y,
                "R",
                overlay::HELP,
                None,
                sc,
            );
            c.text_s(
                f,
                ix + iw.saturating_sub(tw(pt.as_str())) / 2,
                y,
                pt.as_str(),
                if psel { overlay::TEXT } else { overlay::HELP },
                None,
                sc,
            );
            y += slh + 4 * sc;
            let pby = y + 4 * sc;
            c.fill_rect(ix, pby, iw, 6 * sc, C_FIELD);
            c.fill_rect(ix + iw / 2, pby, sc, 6 * sc, overlay::BORDER);
            let kx = ix + iw * (i32::from(d.pan) + 100) as u32 / 200;
            c.fill_rect(
                kx.saturating_sub(2 * sc),
                pby.saturating_sub(4 * sc),
                4 * sc,
                14 * sc,
                if psel { overlay::TEXT } else { C_ACC2 },
            );
            y = pby + 18 * sc;
            // 페이더 + LED 계기
            let vbh = lh + 10 * sc;
            let fb = (by + bh).saturating_sub(12 * sc + vbh + 10 * sc);
            if fb > y + 40 * sc {
                let fh2 = fb - y;
                let trw = 8 * sc;
                let tx = (sx + sw / 2).saturating_sub(trw + 6 * sc);
                let vsel = foc && self.col == 0;
                for k in 0..=4u32 {
                    let yy = y + fh2 - fh2 * k / 4;
                    c.fill_rect(
                        tx.saturating_sub(14 * sc),
                        yy.saturating_sub(sc).max(y),
                        if k % 2 == 0 { 8 * sc } else { 5 * sc },
                        2 * sc,
                        overlay::BORDER,
                    );
                }
                c.fill_rect(tx, y, trw, fh2, C_FIELD);
                let fill = fh2 * u32::from(d.vol.min(100)) / 100;
                if fill > 0 {
                    c.fill_rect(
                        tx,
                        y + fh2 - fill,
                        trw,
                        fill,
                        if on { C_ACC } else { C_FAINT },
                    );
                }
                let segs = (fh2 / (6 * sc)).clamp(6, 24);
                let sh = fh2 / segs;
                let mx = tx + trw + 10 * sc;
                let lv = if on {
                    (u32::from(d.lvl) * 1000 / 20000).min(1000)
                } else {
                    0
                };
                let lit = lv * segs / 1000;
                for g in 0..segs {
                    let yy = y + fh2 - (g + 1) * sh;
                    let col = if g >= lit {
                        C_FIELD
                    } else if g >= segs * 85 / 100 {
                        C_BAD
                    } else if g >= segs * 65 / 100 {
                        C_WARN
                    } else {
                        C_OK
                    };
                    c.fill_rect(mx, yy + sc, 7 * sc, sh.saturating_sub(2 * sc).max(1), col);
                }
                let kh = 14 * sc;
                let kw = sw * 3 / 10;
                let ky = (y + fh2 - fill).saturating_sub(kh / 2).max(y);
                let kx = (tx + trw / 2).saturating_sub(kw / 2);
                c.fill_rect(
                    kx,
                    ky,
                    kw,
                    kh,
                    if vsel { overlay::SEL_BG } else { overlay::TEXT },
                );
                c.fill_rect(
                    kx + 4 * sc,
                    ky + kh / 2 - sc,
                    kw.saturating_sub(8 * sc),
                    2 * sc,
                    if on { C_ACC } else { C_FAINT },
                );
            }
            // 값 + 켜기
            let vy = (by + bh).saturating_sub(12 * sc + vbh);
            let mut vt = Txt::new();
            vt.num(u32::from(d.vol));
            c.text_s(
                f,
                ix,
                vy + 7 * sc,
                vt.as_str(),
                if on { overlay::TEXT } else { C_FAINT },
                None,
                sc,
            );
            let bt = if on { "ON" } else { "OFF" };
            let pw = tw(bt) + 30 * sc;
            let px = ix + iw.saturating_sub(pw);
            let msel = foc && self.col == 2;
            c.fill_rect(px, vy, pw, vbh, C_FIELD);
            c.frame(
                px,
                vy,
                pw,
                vbh,
                if msel {
                    overlay::TEXT
                } else if on {
                    C_OK
                } else {
                    C_BAD
                },
            );
            c.fill_rect(
                px + 10 * sc,
                vy + vbh / 2 - 3 * sc,
                6 * sc,
                6 * sc,
                if on { C_OK } else { C_BAD },
            );
            c.text_s(
                f,
                px + 20 * sc,
                vy + 7 * sc,
                bt,
                if on { C_OK } else { C_BAD },
                None,
                sc,
            );
        }
        (ox, oy, ow, oh)
    }
}

impl MidiMixWin {
    /// 새 모양 (시안 `MidiMix`): 가운데 카드에 기계 띠 4개 (번호·이름·설명, LCD, 받는 채널 4×4, 좌우, 페이더+계기, 값, 켜기)
    fn draw_new(&mut self, c: &mut Canvas<'_>, bus: &MidiBus, env: &MmEnv<'_>, status: &str) {
        use crate::browse_ui::{
            ACC, BLUE, CHIP, CHIPLINE, DARK, FAINT, LINE, MUTED, OK, ON_ACC, Scale, TEXT, THUMB,
            boxed, frame, wrapped,
        };
        use crate::status::rrect;
        use crate::ui_mix::{self as um, FILL, YELLOW};
        use crate::uifont::{self, Face};
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let mut keys = [("", ""); 12];
        let nk = help_keys(tr(S::MmHelp), &mut keys);
        let sh_u = 490;
        let f = frame(
            c,
            k,
            1040,
            2 + 65 + 18 + sh_u + 18 + 42,
            tr(S::MmTitle),
            tr(S::MmSub),
            status,
            &keys[..nk],
        );
        let (x0, bw) = (f.x + p(21), f.w.saturating_sub(p(42)));
        let sw = um::strip_w(k, bw, MIDI_PLUG_MAX as u32, 14);
        let (y0, sh) = (f.body_y + p(18), p(sh_u));
        if bus.n > 0 && self.row >= bus.n {
            self.row = bus.n - 1;
        }
        for i in 0..MIDI_PLUG_MAX {
            let sx = x0 + i as u32 * (sw + p(14));
            let (ix, iw) = (sx + p(12), sw.saturating_sub(p(24)));
            let num = [b'1' + i as u8];
            let num = core::str::from_utf8(&num).unwrap_or("");
            if i >= bus.n {
                // 빈 자리
                boxed(c, sx, y0, sw, sh, p(12), t, LINE, DARK);
                um::center(
                    c,
                    Face::Bold,
                    ix,
                    y0 + sh / 2 - p(30),
                    iw,
                    p(24),
                    num,
                    p(16),
                    THUMB,
                );
                let msg = if bus.n == 0 && i == 0 {
                    tr(S::MmNoDev)
                } else {
                    tr(S::MmEmptySlot)
                };
                if uifont::width(Face::Regular, msg, p(12)) <= iw {
                    um::center(
                        c,
                        Face::Regular,
                        ix,
                        y0 + sh / 2,
                        iw,
                        p(18),
                        msg,
                        p(12),
                        FAINT,
                    );
                } else {
                    wrapped(Some(c), ix, y0 + sh / 2, p(18), msg, p(12), iw, FAINT);
                }
                continue;
            }
            let d = &bus.dev[i];
            let snd = env.sound[i];
            let foc = i == self.row;
            let on = !d.mute;
            um::strip(c, k, sx, y0, sw, sh, foc);
            let bg = if foc { um::STRIPSEL } else { DARK };
            let mut y = y0 + p(14);
            // 번호 + 이름
            let nm = Self::dev_name(d);
            let nw = uifont::width(Face::Bold, nm, p(13)).min(iw.saturating_sub(p(26)));
            let nx = ix + iw.saturating_sub(p(26) + nw) / 2;
            rrect(c, nx, y, p(18), p(18), p(5), if foc { ACC } else { CHIP });
            um::center(
                c,
                Face::Bold,
                nx,
                y,
                p(18),
                p(18),
                num,
                p(11),
                if foc { ON_ACC } else { MUTED },
            );
            uifont::draw(
                c,
                Face::Bold,
                nx + p(26),
                y,
                p(18),
                nm,
                p(13),
                if on { TEXT } else { MUTED },
                nw + p(2),
            );
            y += p(22);
            let mut tx = Txt::new();
            Self::dev_full(d, snd, env, &mut tx);
            let full = tx.as_str();
            if uifont::width(Face::Regular, full, p(11)) <= iw {
                um::center(c, Face::Regular, ix, y, iw, p(16), full, p(11), MUTED);
            } else {
                wrapped(Some(c), ix, y, p(16), full, p(11), iw, MUTED);
            }
            y += p(38);
            // LCD
            boxed(c, ix, y, iw, p(30), p(7), t, LINE, [0x10, 0x14, 0x2e]);
            let mut tx = Txt::new();
            Self::lcd_text(d, snd, env, &mut tx);
            let lc = if !on {
                THUMB
            } else if d.kind == MDK_MT32 {
                OK
            } else if d.kind == MDK_GS {
                YELLOW
            } else {
                BLUE
            };
            um::center(
                c,
                Face::Mono,
                ix + p(6),
                y,
                iw.saturating_sub(p(12)),
                p(30),
                tx.as_str(),
                p(12),
                lc,
            );
            y += p(40);
            // 받는 채널 4×4
            let cw = um::strip_w(k, iw, 4, 5);
            for ch in 0..16usize {
                let gx = ix + (ch % 4) as u32 * (cw + p(5));
                let gy = y + (ch / 4) as u32 * p(31);
                let rx = d.rx_mask >> ch & 1 != 0;
                if self.cnt[i][ch] != d.ch_on[ch] {
                    self.cnt[i][ch] = d.ch_on[ch];
                    self.lit[i][ch] = env.now.max(1);
                }
                let lit =
                    rx && on && self.lit[i][ch] != 0 && env.now.wrapping_sub(self.lit[i][ch]) < 400;
                let (fill, fg) = if lit {
                    (YELLOW, ON_ACC)
                } else if rx {
                    (if on { FILL } else { CHIPLINE }, [0xff, 0xff, 0xff])
                } else {
                    (DARK, THUMB)
                };
                if foc && self.col == 3 + ch {
                    rrect(
                        c,
                        gx.saturating_sub(p(2)),
                        gy.saturating_sub(p(2)),
                        cw + p(4),
                        p(30),
                        p(8),
                        TEXT,
                    );
                }
                boxed(
                    c,
                    gx,
                    gy,
                    cw,
                    p(26),
                    p(6),
                    t,
                    if rx { fill } else { LINE },
                    fill,
                );
                let mut nb = crate::toolwin::Txt::<4>::new();
                let _ = core::fmt::Write::write_fmt(&mut nb, format_args!("{}", ch + 1));
                um::center(c, Face::Mono, gx, gy, cw, p(26), nb.as_str(), p(11), fg);
            }
            y += p(4 * 26 + 3 * 5 + 14);
            // 좌우
            let psel = foc && self.col == 1;
            uifont::draw(c, Face::Regular, ix, y, p(14), "L", p(11), MUTED, p(14));
            uifont::draw(
                c,
                Face::Regular,
                ix + iw.saturating_sub(p(8)),
                y,
                p(14),
                "R",
                p(11),
                MUTED,
                p(14),
            );
            let (bx, bww) = (ix + p(16), iw.saturating_sub(p(32)));
            rrect(c, bx, y + p(4), bww, p(6), p(3), CHIP);
            let kx = bx + bww * (i32::from(d.pan) + 100) as u32 / 200;
            rrect(
                c,
                kx.saturating_sub(p(7)),
                y,
                p(14),
                p(14),
                p(7),
                if psel { ACC } else { TEXT },
            );
            y += p(16);
            let mut pt = Txt::new();
            if d.pan == 0 {
                pt.put("C");
            } else {
                pt.put(if d.pan < 0 { "L" } else { "R" });
                pt.num(u32::from(d.pan.unsigned_abs()));
            }
            um::center(
                c,
                Face::Regular,
                ix,
                y,
                iw,
                p(14),
                pt.as_str(),
                p(11),
                if psel { ACC } else { FAINT },
            );
            y += p(28);
            // 페이더 + 계기
            let (mid, fh) = (sx + sw / 2, p(130));
            let vsel = foc && self.col == 0;
            um::fader(
                c,
                k,
                mid,
                y,
                fh,
                d.vol,
                !on,
                if foc { ACC } else { FILL },
                if vsel { ACC } else { TEXT },
            );
            um::meter(
                c,
                k,
                mid + p(23),
                y,
                fh,
                if on {
                    (u32::from(d.lvl) * 1000 / 20000).min(1000)
                } else {
                    0
                },
            );
            y += fh + p(4);
            let mut vt = Txt::new();
            vt.num(u32::from(d.vol));
            um::center(
                c,
                Face::Mono,
                ix,
                y,
                iw,
                p(18),
                vt.as_str(),
                p(12),
                if on { TEXT } else { FAINT },
            );
            y += p(28);
            um::onoff(c, k, ix, y, iw, d.mute, foc && self.col == 2, bg);
        }
    }
}

/// `MmHelp`(두 칸 이상으로 나뉜 "키 설명" 조각)를 (키, 설명)으로. `[ ]`·`1~0 Q~Y` 는 두 낱말이 키
fn help_keys<'a>(s: &'a str, out: &mut [(&'a str, &'a str); 12]) -> usize {
    let mut n = 0;
    for part in s.split("  ").map(str::trim).filter(|p| !p.is_empty()) {
        if n == out.len() {
            break;
        }
        let mut at = part.find(' ').unwrap_or(part.len());
        let rest = part[at..].trim_start();
        if let Some(second) = rest.split(' ').next()
            && (second == "]" || second.starts_with("Q~") || second.starts_with("Q-"))
        {
            at = part.len() - rest.len() + second.len();
        }
        let key = match &part[..at] {
            "Left/Right" => "←/→",
            "Up/Down" => "↑/↓",
            k => k,
        };
        out[n] = (key, part[at..].trim());
        n += 1;
    }
    n
}

/// 작은 글 버퍼 (설명·LCD·값)
struct Txt {
    b: [u8; 160],
    n: usize,
}

impl Txt {
    const fn new() -> Self {
        Self { b: [0; 160], n: 0 }
    }
    fn put(&mut self, s: &str) {
        // 글자 경계를 지켜 자름
        let room = self.b.len() - self.n;
        let mut e = s.len().min(room);
        while !s.is_char_boundary(e) {
            e -= 1;
        }
        self.b[self.n..self.n + e].copy_from_slice(&s.as_bytes()[..e]);
        self.n += e;
    }
    fn num(&mut self, v: u32) {
        let mut t = [0u8; 10];
        let (mut i, mut x) = (0, v);
        loop {
            t[i] = b'0' + (x % 10) as u8;
            i += 1;
            x /= 10;
            if x == 0 {
                break;
            }
        }
        while i > 0 {
            i -= 1;
            let c = [t[i]];
            self.put(core::str::from_utf8(&c).unwrap_or(""));
        }
    }
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
}

