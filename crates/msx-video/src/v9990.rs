// made in Kim.T.W. 수정일 : 2026-12-23
//! Yamaha V9990 (E-VDP-III) — Gfx9000 카트리지(포트 60h~6Fh) (장치 이관 2차 V1, 기획안 §8-14).
//! 정답지: 9.0.23 `src/v9990.c`·`v9990.h` — 그 코드는 openMSX 의 V9990 *동작*을 참고해 새로 쓴 것(THIRD-PARTY-NOTICES 6.2)이고,
//! 여기는 9.0.23 과 같은 결과가 나오게 그 코드를 줄 단위로 옮긴 것이다.
//!
//! 시간은 MSX 줄 고리에 맞춘다: [`V9990::line_start`] 는 줄 처음(인터럽트), [`V9990::line_end`] 는 줄 끝(그리기).
//! 명령(블리터)은 시작하면 바로 끝까지 실행한다(CPU 가 자료를 주고받는 LMMC·LMCM·CMMC·POINT 만 포트 2 로 한 단계씩).
//! VRAM(512 KiB)과 출력 버퍼(640×290 점, 점마다 0x00RRGGBB 작은 끝 4 바이트)는 기계 영역(arena)에서 빌린다 — [`MEM_BYTES`].
//! 점은 [`Rgb32`] 로 다루고, 공개 함수 [`V9990::px`] 도 `Rgb32` 를 돌려준다(구조조정 P3-2 Wave 2 B2).

use crate::ix;
use msx_types::Rgb32;

/// VRAM 크기
pub const VRAM_BYTES: usize = 0x80000;
/// 출력 버퍼 가로 (4 UC 클럭 = 1 점, 2560 클럭 창) — 9.0.23 `V9_FBW`
pub const FBW: usize = 640;
/// 출력 버퍼 세로 (PAL 최대) — 9.0.23 `V9_FBH`
pub const FBH: usize = 290;
/// 출력 버퍼 바이트
pub const FB_BYTES: usize = FBW * FBH * 4;
/// V9990 이 기계 영역에서 빌리는 바이트 (VRAM + 출력 버퍼)
pub const MEM_BYTES: usize = VRAM_BYTES + FB_BYTES;

/// 화면 모드 (9.0.23 `V9_P1` … `V9_B7`)
pub const P1: u8 = 0;
pub const P2: u8 = 1;
pub const B0: u8 = 2;
pub const B1: u8 = 3;
pub const B2: u8 = 4;
pub const B3: u8 = 5;
pub const B4: u8 = 6;
pub const B5: u8 = 7;
pub const B6: u8 = 8;
pub const B7: u8 = 9;

// 레지스터 번호
const R_WA0: usize = 0;
const R_WA2: usize = 2;
const R_RA0: usize = 3;
const R_RA2: usize = 5;
const R_SM0: usize = 6;
const R_SM1: usize = 7;
const R_CTL: usize = 8;
const R_INT0: usize = 9;
const R_INT1: usize = 10;
const R_INT2: usize = 11;
const R_PALCTL: usize = 13;
const R_PALPTR: usize = 14;
const R_BACK: usize = 15;
const R_ADJ: usize = 16;
const R_AY0: usize = 17;
const R_AY1: usize = 18;
const R_AX0: usize = 19;
const R_AX1: usize = 20;
const R_BY0: usize = 21;
const R_BY1: usize = 22;
const R_BX0: usize = 23;
const R_BX1: usize = 24;
const R_SPAT: usize = 25;
const R_PRIO: usize = 27;
const R_SPAL: usize = 28;
const R_BX_LO: usize = 53;

// 명령 색 방식 (9.0.23 `CM_*`)
const CM_P1: u8 = 0;
const CM_P2: u8 = 1;
const CM_BP2: u8 = 2;
const CM_BP4: u8 = 3;
const CM_BP8: u8 = 4;
const CM_BP16: u8 = 5;
// 명령 상태
const TR: u8 = 0x80;
const BD: u8 = 0x10;
const CE: u8 = 0x01;
// ARG 비트
const DIY: u8 = 8;
const DIX: u8 = 4;
const NEQ: u8 = 2;
const MAJ: u8 = 1;
// 접근 표
const ACC_R: u8 = 1;
const ACC_W: u8 = 2;

const REG_ACC: [u8; 64] = [
    2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 2, 2, 3, //
    3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 2, 0, 0, 0, //
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, //
    2, 2, 2, 2, 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
const REG_MASK: [u8; 32] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x87, 0xFF, 0x83, 0x0F, 0xFF, 0xFF, 0xFF, //
    0xFF, 0xFF, 0xDF, 0x07, 0xFF, 0xFF, 0xC1, 0x07, 0x3F, 0xCF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];

/// openMSX 와 같은 색 곡선 — 5 비트 → 255·(i/31)^(1/1.1) (9.0.23 `gam5`)
const GAM5: [u8; 32] = [0, 11, 21, 30, 39, 48, 57, 65, 74, 82, 91, 99, 107, 115, 123, 131, 139, 147, 155, 163, 171, 178, 186, 194, 202, 209, 217, 224, 232, 239, 247, 255];

/// 15 비트 GRB → 점 (0x00RRGGBB). 위 1 비트(15)는 보지 않는다
#[inline]
fn rgb15(i: u16) -> Rgb32 {
    let (g, r, b) = (usize::from((i >> 10) & 31), usize::from((i >> 5) & 31), usize::from(i & 31));
    Rgb32::from_rgb(GAM5[r], GAM5[g], GAM5[b])
}

// ---------- VRAM 주소 변환 ----------
#[inline]
fn tr_bx(a: u32) -> u32 {
    ((a & 1) << 18) | ((a & 0x7FFFE) >> 1)
}
#[inline]
fn tr_p2(a: u32) -> u32 {
    if a < 0x78000 {
        tr_bx(a)
    } else if a < 0x7C000 {
        a - 0x3C000
    } else {
        a
    }
}

// 색 방식 (9.0.23 `C_*`)
const C_BP2: u8 = 0;
const C_BP4: u8 = 1;
const C_BP6: u8 = 2;
const C_BD8: u8 = 3;
const C_YJK: u8 = 4;
const C_YUV: u8 = 5;
const C_BD16: u8 = 6;

/// 팔레트 15 비트 값의 투명(YS) 표시 — 색 변환([`rgb15`])은 보지 않음
const KEY15: u16 = 0x8000;
/// 출력 버퍼 점의 투명 표시 (위 바이트) — Video9000 겹치기 때만 섬
pub const KEY32: u32 = 0xFF00_0000;
/// 6Fh 래치의 리셋 값 (0x80 = Video9000 있음, 10h = MSX 화면)
const V9000_RESET: u8 = 0x90;

/// 9.0.23 `c_bd8` (8 비트 직접색 → 15 비트) — 처음 그릴 때 만들던 것을 컴파일 때
const C_BD8_TAB: [u16; 256] = {
    const RG: [u16; 8] = [0, 4, 9, 13, 18, 22, 27, 31];
    const BB: [u16; 4] = [0, 11, 21, 31];
    let mut t = [0u16; 256];
    let mut g = 0;
    while g < 8 {
        let mut r = 0;
        while r < 8 {
            let mut b = 0;
            while b < 4 {
                t[(g << 5) | (r << 2) | b] = (RG[g] << 10) | (RG[r] << 5) | BB[b];
                b += 1;
            }
            r += 1;
        }
        g += 1;
    }
    t
};

/// 화면 모드별 점 하나의 클럭 (9.0.23 `tpp_tab`)
const TPP_TAB: [i32; 10] = [8, 4, 12, 8, 6, 4, 3, 8, 8, 2];

/// V9990 상태
#[derive(Debug)]
pub struct V9990<'a> {
    /// 512 KiB, openMSX 와 같은 물리 배치 (Bx 는 홀짝 주소를 위·아래 256 KiB 로)
    pub vram: &'a mut [u8],
    /// 출력 버퍼 640×290 (점마다 0x00RRGGBB, 작은 끝 4 바이트)
    pub fb: &'a mut [u8],
    pub regs: [u8; 64],
    /// 64 색 × (R, G, B, 0)
    pub pal: [u8; 256],
    /// 15 비트 (G<<10 | R<<5 | B)
    pub pal15: [u16; 64],
    /// 인터럽트 깃발: 1 수직, 2 수평, 4 명령 끝
    pub pending: u8,
    /// 비트 1 = 홀짝 필드, 비트 2 = 시스템 제어 비트 0 (MCLK 방식)
    pub status: u8,
    pub regsel: u8,
    pub sysreset: u8,
    /// Video9000 카트리지의 영상 고르기 래치(포트 6Fh): 0 = Video9000 아님(Gfx9000), 아니면 0x80 | 쓴 값. 리셋 값 10h = MSX(VDP) 화면
    pub v9000: u8,
    pub rdbuf: u8,
    pub mode: u8,
    pub cur_line: i32,
    pub total: i32,
    pub disp_en: bool,
    pub pal_t: bool,
    pub interlaced: bool,
    pub ay_hi: u8,
    pub by_hi: u8,
    pub voff_a: i32,
    pub voff_b: i32,
    /// 출력 줄 수 (늘 240 — 9.0.23 과 같음)
    pub rows: i32,
    /// 한 번이라도 화면을 켰으면 (MSX 리셋·시스템 리셋 전까지 V9990 화면을 계속 보여 줌)
    pub shown: bool,
    // 명령 엔진
    pub sx: u16,
    pub sy: u16,
    pub dx: u16,
    pub dy: u16,
    pub nx: u16,
    pub ny: u16,
    pub wm: u16,
    pub fg: u16,
    pub bg: u16,
    pub arg: u8,
    pub log: u8,
    pub cmd: u8,
    /// 0x80 TR, 0x10 BD, 0x01 CE
    pub cst: u8,
    pub asx: u16,
    pub adx: u16,
    pub anx: u16,
    pub any: u16,
    pub border_x: u16,
    pub src_a: u32,
    pub dst_a: u32,
    pub nbytes: u32,
    pub cdata: u8,
    pub cpart: u8,
    pub cbits: u8,
    pub cend: u8,
    pub cmode: u8,
    /// 줄 하나 그리기 임시
    lbuf: [u16; 1300],
    /// 가로 늘리기 표 (P6 — 상태가 아님: 저장하지 않고 Debug 에도 안 보임)
    scale: ScaleCache,
}

/// 커서 하나 (9.0.23 `Cur`)
struct Cur {
    x: u32,
    pat: u32,
    color: u16,
    xorf: bool,
}

impl<'a> V9990<'a> {
    /// 9.0.23 `v9990_init`: 모두 0, VRAM 은 512 바이트씩 00h·FFh, 리셋. `mem` 은 [`MEM_BYTES`] 이상.
    pub fn new(mem: &'a mut [u8]) -> Self {
        let (vram, rest) = mem.split_at_mut(VRAM_BYTES);
        let fb = &mut rest[..FB_BYTES];
        for (i, c) in vram.as_chunks_mut::<512>().0.iter_mut().enumerate() {
            c.fill(if i & 1 == 0 { 0x00 } else { 0xFF });
        }
        fb.fill(0);
        let mut v = Self {
            vram,
            fb,
            regs: [0; 64],
            pal: [0; 256],
            pal15: [0; 64],
            pending: 0,
            status: 0,
            regsel: 0,
            sysreset: 0,
            v9000: 0,
            rdbuf: 0,
            mode: P1,
            cur_line: 0,
            total: 0,
            disp_en: false,
            pal_t: false,
            interlaced: false,
            ay_hi: 0,
            by_hi: 0,
            voff_a: 0,
            voff_b: 0,
            rows: 0,
            shown: false,
            sx: 0,
            sy: 0,
            dx: 0,
            dy: 0,
            nx: 0,
            ny: 0,
            wm: 0,
            fg: 0,
            bg: 0,
            arg: 0,
            log: 0,
            cmd: 0,
            cst: 0,
            asx: 0,
            adx: 0,
            anx: 0,
            any: 0,
            border_x: 0,
            src_a: 0,
            dst_a: 0,
            nbytes: 0,
            cdata: 0,
            cpart: 0,
            cbits: 0,
            cend: 0,
            cmode: 0,
            lbuf: [0; 1300],
            scale: ScaleCache { map: [SCALE_BORDER; FBW], key: (i32::MIN, 0, 0, 0) },
        };
        v.reset();
        v
    }

    /// 9.0.23 `v9990_reset`
    pub fn reset(&mut self) {
        self.regs = [0; 64];
        self.status = 0;
        self.regsel = 0xFF;
        self.rdbuf = 0;
        self.sysreset = 0;
        if self.v9000 != 0 {
            self.v9000 = V9000_RESET;
        }
        self.pending = 0;
        self.mode = self.calc_mode();
        for i in 0..64 {
            self.pal_set(i * 4, 0x9F);
            self.pal_set(i * 4 + 1, 0x1F);
            self.pal_set(i * 4 + 2, 0x1F);
            self.pal_set(i * 4 + 3, 0);
        }
        self.cmd = 0;
        self.cst = 0;
        self.cend = 0;
        self.border_x = 0;
        self.disp_en = false;
        self.shown = false;
        self.rows = 240;
        self.voff_a = 0;
        self.voff_b = 0;
        self.fb.fill(0);
    }

    /// 출력 버퍼의 점 ([`Rgb32`] = 0x00RRGGBB)
    #[inline]
    pub fn px(&self, row: usize, x: usize) -> Rgb32 {
        let o = (row * FBW + x) * 4;
        Rgb32::new(u32::from_le_bytes([self.fb[o], self.fb[o + 1], self.fb[o + 2], self.fb[o + 3]]))
    }
    /// 출력 버퍼 한 줄 (바이트, 점마다 4)
    pub fn fb_row(&self, row: usize) -> &[u8] {
        &self.fb[row * FBW * 4..(row + 1) * FBW * 4]
    }

    #[inline]
    fn map_addr(&self, a: u32) -> u32 {
        let a = a & 0x7FFFF;
        match self.mode {
            P1 => a,
            P2 => tr_p2(a),
            _ => tr_bx(a),
        }
    }
    #[inline]
    fn rd_bx(&self, a: u32) -> u8 {
        self.vram[ix(tr_bx(a & 0x7FFFF))]
    }
    #[inline]
    fn wr_bx(&mut self, a: u32, d: u8) {
        self.vram[ix(tr_bx(a & 0x7FFFF))] = d;
    }

    // ---------- 색 ----------
    fn pal_set(&mut self, reg: usize, val: u8) {
        let val = match reg & 3 {
            0 => val & 0x9F,
            1 | 2 => val & 0x1F,
            _ => 0,
        };
        self.pal[reg & 255] = val;
        let i = (reg & 255) >> 2;
        // YS(투명) 비트가 켜진 색은 openMSX 처럼 검정 — Chase HQ 의 아래 띠
        self.pal15[i] = if self.pal[i * 4] & 0x80 != 0 {
            0
        } else {
            (u16::from(self.pal[i * 4 + 1] & 31) << 10) | (u16::from(self.pal[i * 4] & 31) << 5) | u16::from(self.pal[i * 4 + 2] & 31)
        };
    }

    // ---------- 모드 ----------
    fn calc_mode(&self) -> u8 {
        match self.regs[R_SM0] & 0xC0 {
            0x00 => return P1,
            0x40 => return P2,
            0x80 => {
                if self.status & 4 != 0 {
                    match self.regs[R_SM0] & 0x30 {
                        0x00 => return B0,
                        0x10 => return B2,
                        0x20 => return B4,
                        _ => {}
                    }
                } else {
                    match self.regs[R_SM0] & 0x30 {
                        0x00 => return B1,
                        0x10 => return B3,
                        0x20 => return B7,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        P1
    }
    fn color_mode(&self) -> u8 {
        if self.regs[R_SM0] & 0x80 == 0 {
            return C_BP4;
        }
        match self.regs[R_SM0] & 3 {
            0 => C_BP2,
            1 => C_BP4,
            2 => match self.regs[R_PALCTL] & 0xC0 {
                0x00 => C_BP6,
                0x40 => C_BD8,
                0x80 => C_YJK,
                _ => C_YUV,
            },
            _ => C_BD16,
        }
    }
    #[inline]
    fn image_width(&self) -> u32 {
        match self.regs[R_SM0] & 0xC0 {
            0x00 => 256,
            0x40 => 512,
            _ => 256u32 << ((self.regs[R_SM0] & 0x0C) >> 2),
        }
    }
    #[inline]
    fn overscan(&self) -> bool {
        matches!(self.mode, B0 | B2 | B4)
    }
    /// 세로 배치: (blank, border1, display, border2)
    fn ver_timing(&self) -> (i32, i32, i32, i32) {
        if self.overscan() {
            (15, 0, if self.pal_t { 290 } else { 240 }, 0)
        } else if self.pal_t {
            (15, 41, 212, 37)
        } else {
            (15, 14, 212, 14)
        }
    }
    fn top_line(&self) -> i32 {
        let (bl, b1, _, _) = self.ver_timing();
        bl + b1 + ((i32::from(self.regs[R_ADJ] >> 4) ^ 7) - 8)
    }
    fn bottom_line(&self) -> i32 {
        self.top_line() + self.ver_timing().2
    }
    fn left_tick(&self) -> i32 {
        let (blank, b1) = if self.overscan() { (372, 0) } else { (400, 112) };
        blank + b1 + ((i32::from(self.regs[R_ADJ] & 0x0F) ^ 7) - 8) * 8
    }
    fn right_tick(&self) -> i32 {
        self.left_tick() + if self.overscan() { 2304 } else { 2048 }
    }

    // ---------- 인터럽트 ----------
    /// 인터럽트 선 (9.0.23 `v9990_irq`)
    pub fn irq(&self) -> bool {
        self.pending & self.regs[R_INT0] & 7 != 0
    }

    // ---------- 명령 엔진 ----------
    #[inline]
    fn dxd(&self) -> u16 {
        if self.arg & DIX != 0 { 0xFFFF } else { 1 }
    }
    #[inline]
    fn dyd(&self) -> u16 {
        if self.arg & DIY != 0 { 0xFFFF } else { 1 }
    }
    #[inline]
    fn wnx(&self) -> u32 {
        if self.nx != 0 { u32::from(self.nx) } else { 2048 }
    }
    #[inline]
    fn wny(&self) -> u32 {
        if self.ny != 0 { u32::from(self.ny) } else { 4096 }
    }
    /// [`Self::wnx`] 의 u16 (값이 늘 2048 이하라 잘리지 않음 — 옛 u16 잘림 변환과 같은 값)
    #[inline]
    fn wnx16(&self) -> u16 {
        if self.nx != 0 { self.nx } else { 2048 }
    }
    /// [`Self::wny`] 의 u16 (값이 늘 4096 이하라 잘리지 않음 — 옛 u16 잘림 변환과 같은 값)
    #[inline]
    fn wny16(&self) -> u16 {
        if self.ny != 0 { self.ny } else { 4096 }
    }

    fn c_point(&self, cm: u8, x: u32, y: u32, pitch: u32) -> u16 {
        let a = ix(c_addr(cm, x, y, pitch));
        if cm == CM_BP16 {
            return u16::from(self.vram[a]) | (u16::from(self.vram[a + 0x40000]) << 8);
        }
        u16::from(self.vram[a])
    }
    /// 원본 색은 목적지 점 위치에 맞춰져 있는 바이트
    fn c_pset(&mut self, cm: u8, x: u32, y: u32, pitch: u32, src: u16) {
        let (mask, op) = (self.wm, self.log);
        let a = ix(c_addr(cm, x, y, pitch));
        if cm == CM_BP16 {
            let dst = u16::from(self.vram[a]) | (u16::from(self.vram[a + 0x40000]) << 8);
            let nw = lop16(op, src, dst);
            let res = (dst & !mask) | (nw & mask);
            let [lo, hi] = res.to_le_bytes();
            self.vram[a] = lo;
            self.vram[a + 0x40000] = hi;
            return;
        }
        let dst = self.vram[a];
        let nw = lop(op, c_gbits(cm), src.to_le_bytes()[0], dst);
        let m1 = if a & 0x40000 != 0 { mask.to_le_bytes()[1] } else { mask.to_le_bytes()[0] };
        let m2 = m1 & c_smask(cm, x);
        self.vram[a] = (dst & !m2) | (nw & m2);
    }
    fn c_psetc(&mut self, cm: u8, x: u32, y: u32, pitch: u32, col: u16) {
        let (mask, op) = (self.wm, self.log);
        let a = ix(c_addr(cm, x, y, pitch));
        if cm == CM_BP16 {
            self.c_pset(cm, x, y, pitch, col);
            return;
        }
        let src = if a & 0x40000 != 0 { col.to_le_bytes()[1] } else { col.to_le_bytes()[0] };
        let dst = self.vram[a];
        let nw = lop(op, c_gbits(cm), src, dst);
        let m1 = if a & 0x40000 != 0 { mask.to_le_bytes()[1] } else { mask.to_le_bytes()[0] };
        let m2 = m1 & c_smask(cm, x);
        self.vram[a] = (dst & !m2) | (nw & m2);
    }

    fn cmd_ready(&mut self) {
        self.cmd = 0;
        self.cst &= !(CE | TR);
        self.pending |= 4;
    }

    fn cmd_set_mode(&mut self) {
        self.cmode = if self.mode == P1 {
            CM_P1
        } else if self.mode == P2 {
            CM_P2
        } else {
            match self.color_mode() {
                C_BP2 => CM_BP2,
                C_BP4 => CM_BP4,
                C_BD16 => CM_BP16,
                _ => CM_BP8,
            }
        };
    }

    /// CPU 와 주고받는 명령의 한 단계 (TR 이 꺼져 있을 때)
    fn cmd_step(&mut self) {
        let cm = self.cmode;
        let pitch = c_pitch(cm, self.image_width());
        let op = self.cmd >> 4;
        if self.cst & TR != 0 {
            return;
        }
        match op {
            1 => {
                // LMMC
                self.cst |= TR;
                if cm == CM_BP16 {
                    if self.cbits != 0 {
                        self.cbits = 0;
                        self.cpart = self.cdata;
                        return;
                    }
                    self.cbits = 1;
                    let val = (u16::from(self.cdata) << 8) | u16::from(self.cpart);
                    self.c_pset(cm, u32::from(self.dx), u32::from(self.dy), pitch, val);
                    let dx = self.dxd();
                    self.dx = self.dx.wrapping_add(dx);
                    self.anx = self.anx.wrapping_sub(1);
                    if self.anx == 0 {
                        self.dx = self.dx.wrapping_sub(self.nx.wrapping_mul(dx));
                        self.dy = self.dy.wrapping_add(self.dyd());
                        self.any = self.any.wrapping_sub(1);
                        if self.any == 0 {
                            self.cmd_ready();
                        } else {
                            self.anx = self.wnx16();
                        }
                    }
                    return;
                }
                let mut i = 0;
                while self.any > 0 && i < c_ppb(cm) {
                    let d = c_shift(cm, self.cdata, i, u32::from(self.dx));
                    self.c_pset(cm, u32::from(self.dx), u32::from(self.dy), pitch, u16::from(d));
                    let dx = self.dxd();
                    self.dx = self.dx.wrapping_add(dx);
                    self.anx = self.anx.wrapping_sub(1);
                    if self.anx == 0 {
                        self.dx = self.dx.wrapping_sub(self.nx.wrapping_mul(dx));
                        self.dy = self.dy.wrapping_add(self.dyd());
                        self.any = self.any.wrapping_sub(1);
                        if self.any == 0 {
                            self.cmd_ready();
                        } else {
                            self.anx = self.nx;
                        }
                    }
                    i += 1;
                }
            }
            3 => {
                // LMCM
                self.cst |= TR;
                if cm == CM_BP16 && self.cbits != 0 {
                    self.cbits = 0;
                    self.cdata = self.cpart;
                    return;
                }
                let mut d: u32 = 0;
                let lim = if cm == CM_BP16 { 1 } else { c_ppb(cm) };
                let mut i = 0;
                while self.any > 0 && i < lim {
                    let src = self.c_point(cm, u32::from(self.sx), u32::from(self.sy), pitch);
                    if cm == CM_BP16 {
                        d = u32::from(src);
                    } else {
                        d |= u32::from(c_shift(cm, src.to_le_bytes()[0], u32::from(self.sx), i) & c_smask(cm, i));
                    }
                    let dx = self.dxd();
                    self.sx = self.sx.wrapping_add(dx);
                    self.anx = self.anx.wrapping_sub(1);
                    if self.anx == 0 {
                        self.sx = self.sx.wrapping_sub(self.nx.wrapping_mul(dx));
                        self.sy = self.sy.wrapping_add(self.dyd());
                        self.any = self.any.wrapping_sub(1);
                        if self.any == 0 {
                            self.cend = 1;
                        } else {
                            self.anx = self.wnx16();
                        }
                    }
                    i += 1;
                }
                if cm == CM_BP16 {
                    let [lo, hi, ..] = d.to_le_bytes();
                    self.cdata = lo;
                    self.cpart = hi;
                    self.cbits = 1;
                } else {
                    self.cdata = d.to_le_bytes()[0];
                }
            }
            5 => {
                // CMMC
                self.cst |= TR;
                for _ in 0..8 {
                    let bit = self.cdata & 0x80 != 0;
                    self.cdata <<= 1;
                    let col = if bit { self.fg } else { self.bg };
                    self.c_psetc(cm, u32::from(self.dx), u32::from(self.dy), pitch, col);
                    let dx = self.dxd();
                    self.dx = self.dx.wrapping_add(dx);
                    self.anx = self.anx.wrapping_sub(1);
                    if self.anx == 0 {
                        self.dx = self.dx.wrapping_sub(self.nx.wrapping_mul(dx));
                        self.dy = self.dy.wrapping_add(self.dyd());
                        self.any = self.any.wrapping_sub(1);
                        if self.any == 0 {
                            self.cmd_ready();
                            return;
                        }
                        self.anx = self.wnx16();
                    }
                }
            }
            0xD => {
                // POINT 16 비트 두 번째 바이트
                self.cst |= TR;
                self.cdata = self.cpart;
                self.cend = 1;
            }
            _ => {}
        }
    }

    fn cmd_start(&mut self, value: u8) {
        self.cmd_set_mode();
        let cm = self.cmode;
        self.cmd = value;
        self.cst |= CE;
        let width = self.image_width();
        let pitch = c_pitch(cm, width);
        let (dx, dy) = (self.dxd(), self.dyd());
        match value >> 4 {
            0x0 => self.cmd_ready(), // STOP
            0x1 => {
                // LMMC
                self.anx = self.wnx16();
                self.any = self.wny16();
                self.cst |= TR;
                if cm == CM_BP16 {
                    self.cbits = 1;
                }
            }
            0x2 => {
                // LMMV
                for _ in 0..self.wny() {
                    for _ in 0..self.wnx() {
                        self.c_psetc(cm, u32::from(self.dx), u32::from(self.dy), pitch, self.fg);
                        self.dx = self.dx.wrapping_add(dx);
                    }
                    self.dx = self.dx.wrapping_sub(self.nx.wrapping_mul(dx));
                    self.dy = self.dy.wrapping_add(dy);
                }
                self.cmd_ready();
            }
            0x3 => {
                // LMCM
                self.anx = self.wnx16();
                self.any = self.wny16();
                self.cst &= !TR;
                self.cend = 0;
                self.cbits = 0;
                self.cmd_step();
            }
            0x4 => {
                // LMMM
                for _ in 0..self.wny() {
                    for _ in 0..self.wnx() {
                        let mut s = self.c_point(cm, u32::from(self.sx), u32::from(self.sy), pitch);
                        if cm != CM_BP16 {
                            s = u16::from(c_shift(cm, s.to_le_bytes()[0], u32::from(self.sx), u32::from(self.dx)));
                        }
                        self.c_pset(cm, u32::from(self.dx), u32::from(self.dy), pitch, s);
                        self.dx = self.dx.wrapping_add(dx);
                        self.sx = self.sx.wrapping_add(dx);
                    }
                    self.dx = self.dx.wrapping_sub(self.nx.wrapping_mul(dx));
                    self.sx = self.sx.wrapping_sub(self.nx.wrapping_mul(dx));
                    self.dy = self.dy.wrapping_add(dy);
                    self.sy = self.sy.wrapping_add(dy);
                }
                self.cmd_ready();
            }
            0x5 => {
                // CMMC
                self.anx = self.wnx16();
                self.any = self.wny16();
                self.cst |= TR;
            }
            0x6 => self.cmd_ready(), // CMMK (구현 안 됨, openMSX 와 같이 바로 끝)
            0x7 => {
                // CMMM: VRAM 의 1 비트 글꼴 → 사각형
                let mut sa = u32::from(self.sx & 0xFF) + (u32::from(self.sy & 0x7FF) << 8);
                let mut bits = 0;
                let mut d: u8 = 0;
                for _ in 0..self.wny() {
                    for _ in 0..self.wnx() {
                        if bits == 0 {
                            d = self.rd_bx(sa);
                            sa = sa.wrapping_add(1);
                            bits = 8;
                        }
                        bits -= 1;
                        let bit = d & 0x80 != 0;
                        d <<= 1;
                        let col = if bit { self.fg } else { self.bg };
                        self.c_psetc(cm, u32::from(self.dx), u32::from(self.dy), pitch, col);
                        self.dx = self.dx.wrapping_add(dx);
                    }
                    self.dx = self.dx.wrapping_sub(self.nx.wrapping_mul(dx));
                    self.dy = self.dy.wrapping_add(dy);
                }
                self.cmd_ready();
            }
            0x8 => {
                // BMXL: 선형 VRAM → 사각형
                let mut sa = u32::from(self.sx & 0xFF) + (u32::from(self.sy & 0x7FF) << 8);
                let (mut ny, mut nx) = (self.wny(), self.wnx());
                if cm == CM_BP16 {
                    while ny != 0 {
                        let s = u16::from(self.rd_bx(sa)) | (u16::from(self.rd_bx(sa.wrapping_add(1))) << 8);
                        sa = sa.wrapping_add(2);
                        self.c_pset(cm, u32::from(self.dx), u32::from(self.dy), pitch, s);
                        self.dx = self.dx.wrapping_add(dx);
                        nx -= 1;
                        if nx == 0 {
                            self.dx = self.dx.wrapping_sub(self.nx.wrapping_mul(dx));
                            self.dy = self.dy.wrapping_add(dy);
                            ny -= 1;
                            if ny == 0 {
                                break;
                            }
                            nx = self.wnx();
                        }
                    }
                } else {
                    let ppb = c_ppb(cm);
                    while ny != 0 {
                        let d = self.rd_bx(sa);
                        sa = sa.wrapping_add(1);
                        let mut i = 0;
                        while ny != 0 && i < ppb {
                            let s = c_shift(cm, d, i, u32::from(self.dx));
                            self.c_pset(cm, u32::from(self.dx), u32::from(self.dy), pitch, u16::from(s));
                            self.dx = self.dx.wrapping_add(dx);
                            nx -= 1;
                            if nx == 0 {
                                self.dx = self.dx.wrapping_sub(self.nx.wrapping_mul(dx));
                                self.dy = self.dy.wrapping_add(dy);
                                ny -= 1;
                                if ny == 0 {
                                    break;
                                }
                                nx = self.wnx();
                            }
                            i += 1;
                        }
                    }
                }
                self.cmd_ready();
            }
            0x9 => {
                // BMLX: 사각형 → 선형 VRAM
                let mut da = u32::from(self.dx & 0xFF) + (u32::from(self.dy & 0x7FF) << 8);
                let (mut ny, mut nx) = (self.wny(), self.wnx());
                if cm == CM_BP16 {
                    while ny != 0 {
                        let s = self.c_point(cm, u32::from(self.sx), u32::from(self.sy), pitch);
                        let [lo, hi] = s.to_le_bytes();
                        self.wr_bx(da, lo);
                        da = da.wrapping_add(1);
                        self.wr_bx(da, hi);
                        da = da.wrapping_add(1);
                        self.sx = self.sx.wrapping_add(dx);
                        nx -= 1;
                        if nx == 0 {
                            self.sx = self.sx.wrapping_sub(self.nx.wrapping_mul(dx));
                            self.sy = self.sy.wrapping_add(dy);
                            ny -= 1;
                            if ny == 0 {
                                break;
                            }
                            nx = self.wnx();
                        }
                    }
                } else {
                    let ppb = c_ppb(cm);
                    let mut fin = false;
                    while !fin {
                        let mut d: u8 = 0;
                        for i in 0..ppb {
                            let s = self.c_point(cm, u32::from(self.sx), u32::from(self.sy), pitch).to_le_bytes()[0];
                            d |= c_shift(cm, s, u32::from(self.sx), i) & c_smask(cm, i);
                            self.sx = self.sx.wrapping_add(dx);
                            nx -= 1;
                            if nx == 0 {
                                self.sx = self.sx.wrapping_sub(self.nx.wrapping_mul(dx));
                                self.sy = self.sy.wrapping_add(dy);
                                ny -= 1;
                                if ny == 0 {
                                    fin = true;
                                    break;
                                }
                                nx = self.wnx();
                            }
                        }
                        self.wr_bx(da, d);
                        da = da.wrapping_add(1);
                    }
                }
                self.cmd_ready();
            }
            0xA => {
                // BMLL: 선형 → 선형
                let mut sa = u32::from(self.sx & 0xFF) + (u32::from(self.sy & 0x7FF) << 8);
                let mut da = u32::from(self.dx & 0xFF) + (u32::from(self.dy & 0x7FF) << 8);
                let mut nb = u32::from(self.nx & 0xFF) + (u32::from(self.ny & 0x7FF) << 8);
                if nb == 0 {
                    nb = 0x80000;
                }
                if cm == CM_BP16 {
                    sa >>= 1;
                    da >>= 1;
                    nb >>= 1;
                    while nb != 0 {
                        let (si, di) = (ix(sa & 0x3FFFF), ix(da & 0x3FFFF));
                        let s = u16::from(self.vram[si]) | (u16::from(self.vram[si + 0x40000]) << 8);
                        let d = u16::from(self.vram[di]) | (u16::from(self.vram[di + 0x40000]) << 8);
                        let n = lop16(self.log, s, d);
                        let r = (d & !self.wm) | (n & self.wm);
                        let [lo, hi] = r.to_le_bytes();
                        self.vram[di] = lo;
                        self.vram[di + 0x40000] = hi;
                        sa = (sa + 1) & 0x3FFFF;
                        da = (da + 1) & 0x3FFFF;
                        nb -= 1;
                    }
                } else {
                    while nb != 0 {
                        let s = self.rd_bx(sa);
                        let ad = ix(tr_bx(da));
                        let d = self.vram[ad];
                        let n = lop(self.log, c_gbits(cm), s, d);
                        let m = if ad & 0x40000 != 0 { self.wm.to_le_bytes()[1] } else { self.wm.to_le_bytes()[0] };
                        self.vram[ad] = (d & !m) | (n & m);
                        sa = (sa + 1) & 0x7FFFF;
                        da = (da + 1) & 0x7FFFF;
                        nb -= 1;
                    }
                }
                self.cmd_ready();
            }
            0xB => {
                // LINE
                let mut asx = ((i32::from(self.nx) - 1) / 2) as u16;
                let mut adx = self.dx;
                let mut anx: u16 = 0;
                let (tx, ty) = (dx, dy);
                loop {
                    self.c_psetc(cm, u32::from(adx), u32::from(self.dy), pitch, self.fg);
                    if self.arg & MAJ == 0 {
                        adx = adx.wrapping_add(tx);
                        if asx < self.ny {
                            asx = asx.wrapping_add(self.nx);
                            self.dy = self.dy.wrapping_add(ty);
                        }
                    } else {
                        self.dy = self.dy.wrapping_add(ty);
                        if asx < self.ny {
                            asx = asx.wrapping_add(self.nx);
                            adx = adx.wrapping_add(tx);
                        }
                    }
                    asx = asx.wrapping_sub(self.ny);
                    let was = anx;
                    anx = anx.wrapping_add(1);
                    if was == self.nx || u32::from(adx) & width != 0 {
                        break;
                    }
                }
                self.cmd_ready();
            }
            0xC => {
                // SRCH
                let mut asx = self.sx;
                let aeq = self.arg & NEQ != 0;
                loop {
                    let hit = if cm == CM_BP16 {
                        self.c_point(cm, u32::from(asx), u32::from(self.sy), pitch) == self.fg
                    } else {
                        let a = ix(c_addr(cm, u32::from(asx), u32::from(self.sy), pitch));
                        let val = self.vram[a];
                        let col = if a & 0x40000 != 0 { self.fg.to_le_bytes()[1] } else { self.fg.to_le_bytes()[0] };
                        let bm = if cm == CM_BP2 {
                            3
                        } else if cm == CM_BP8 {
                            0xFF
                        } else {
                            0x0F
                        };
                        let m2 = c_shift(cm, bm, 3, u32::from(asx));
                        (val & m2) == (col & m2)
                    };
                    if hit ^ aeq {
                        self.cst |= BD;
                        self.border_x = asx;
                        break;
                    }
                    asx = asx.wrapping_add(dx);
                    if u32::from(asx) & width != 0 {
                        self.cst &= !BD;
                        self.border_x = asx;
                        break;
                    }
                }
                self.cmd_ready();
            }
            0xD => {
                // POINT
                let d = self.c_point(cm, u32::from(self.sx), u32::from(self.sy), pitch);
                let [lo, hi] = d.to_le_bytes();
                self.cdata = lo;
                if cm == CM_BP16 {
                    self.cpart = hi;
                    self.cend = 0;
                } else {
                    self.cend = 1;
                }
                self.cst |= TR;
            }
            0xE => {
                // PSET
                self.c_psetc(cm, u32::from(self.dx), u32::from(self.dy), pitch, self.fg);
                self.cmd_ready();
            }
            _ => self.cmd_ready(), // ADVN (구현 안 됨)
        }
    }

    fn cmd_reg(&mut self, reg: usize, val: u8) {
        let v = u16::from(val);
        match reg - 32 {
            0 => self.sx = (self.sx & 0x0700) | v,
            1 => self.sx = (self.sx & 0x00FF) | ((v & 7) << 8),
            2 => self.sy = (self.sy & 0x0F00) | v,
            3 => self.sy = (self.sy & 0x00FF) | ((v & 15) << 8),
            4 => self.dx = (self.dx & 0x0700) | v,
            5 => self.dx = (self.dx & 0x00FF) | ((v & 7) << 8),
            6 => self.dy = (self.dy & 0x0F00) | v,
            7 => self.dy = (self.dy & 0x00FF) | ((v & 15) << 8),
            8 => self.nx = (self.nx & 0x0F00) | v,
            9 => self.nx = (self.nx & 0x00FF) | ((v & 15) << 8),
            10 => self.ny = (self.ny & 0x0F00) | v,
            11 => self.ny = (self.ny & 0x00FF) | ((v & 15) << 8),
            12 => self.arg = val & 15,
            13 => self.log = val & 0x1F,
            14 => self.wm = (self.wm & 0xFF00) | v,
            15 => self.wm = (self.wm & 0x00FF) | (v << 8),
            16 => self.fg = (self.fg & 0xFF00) | v,
            17 => self.fg = (self.fg & 0x00FF) | (v << 8),
            18 => self.bg = (self.bg & 0xFF00) | v,
            19 => self.bg = (self.bg & 0x00FF) | (v << 8),
            20 => self.cmd_start(val),
            _ => {}
        }
    }

    // ---------- 레지스터 ----------
    #[inline]
    fn get_addr(&self, base: usize) -> u32 {
        u32::from(self.regs[base]) + (u32::from(self.regs[base + 1]) << 8) + ((u32::from(self.regs[base + 2]) & 7) << 16)
    }
    #[inline]
    fn set_addr(&mut self, base: usize, a: u32) {
        let [b0, b1, b2, _] = a.to_le_bytes();
        self.regs[base] = b0;
        self.regs[base + 1] = b1;
        self.regs[base + 2] = (b2 & 7) | (self.regs[base + 2] & 0x80);
    }
    fn write_reg(&mut self, reg: usize, val: u8) {
        if REG_ACC[reg] & ACC_W == 0 {
            return;
        }
        if reg >= 32 {
            self.cmd_reg(reg, val);
            return;
        }
        let val = val & REG_MASK[reg];
        if reg == R_AY0 && self.disp_en {
            self.voff_a = self.cur_line;
        }
        if reg == 21 && self.disp_en {
            self.voff_b = self.cur_line;
        }
        self.regs[reg] = val;
        match reg {
            R_RA2 => self.rdbuf = self.vram[ix(self.map_addr(self.get_addr(R_RA0)))],
            R_SM0 | R_SM1 => self.mode = self.calc_mode(),
            _ => {}
        }
    }
    fn read_reg(&self, reg: usize) -> u8 {
        if self.sysreset != 0 {
            return 0xFF;
        }
        if REG_ACC[reg] & ACC_R == 0 {
            return 0xFF;
        }
        if reg < R_BX_LO {
            return self.regs[reg];
        }
        let [lo, hi] = self.border_x.to_le_bytes();
        if reg == R_BX_LO { lo } else { hi }
    }

    // ---------- 포트 ----------
    /// 포트 읽기 (`port` 0~15, `tick` = 줄 안 위치 0~2735 — HR 상태용). 9.0.23 `v9990_read`
    pub fn read(&mut self, port: u8, tick: i32) -> u8 {
        let port = port & 15;
        let r = match port {
            0 => self.rdbuf,
            1 => self.pal[usize::from(self.regs[R_PALPTR])],
            2 => {
                let mut r = 0xFF;
                if self.cst & TR != 0 {
                    r = self.cdata;
                    self.cst &= !TR;
                    if self.cend != 0 {
                        self.cend = 0;
                        self.cmd_ready();
                    } else {
                        self.cmd_step();
                    }
                }
                return r;
            }
            3 => self.read_reg(usize::from(self.regsel & 0x3F)),
            5 => {
                let (left, right, top, bot) = (self.left_tick(), self.right_tick(), self.top_line(), self.bottom_line());
                let hr = tick < left || tick >= right;
                let vr = self.cur_line < top || self.cur_line >= bot;
                return self.cst | if vr { 0x40 } else { 0 } | if hr { 0x20 } else { 0 } | (self.status & 6);
            }
            6 => return self.pending,
            _ => return 0xFF,
        };
        if self.sysreset != 0 {
            return r;
        }
        match port {
            0 => {
                if self.regs[R_RA2] & 0x80 == 0 {
                    let p = self.get_addr(R_RA0) + 1;
                    self.set_addr(R_RA0, p);
                    self.rdbuf = self.vram[ix(self.map_addr(p))];
                }
            }
            1 => {
                if self.regs[R_PALCTL] & 0x10 == 0 {
                    let pp = &mut self.regs[R_PALPTR];
                    *pp = match *pp & 3 {
                        0 | 1 => pp.wrapping_add(1),
                        2 => pp.wrapping_add(2),
                        _ => pp.wrapping_sub(3),
                    };
                }
            }
            3 if self.regsel & 0x40 == 0 => self.regsel = self.regsel.wrapping_add(1) & !0x40,
            _ => {}
        }
        r
    }

    /// 포트 0 에 같은 바이트 열을 연달아 쓰는 것과 같음 (9.0.23 `v9990_write_vram`)
    pub fn write_vram(&mut self, p: &[u8]) {
        if self.sysreset != 0 {
            return;
        }
        let mut a = self.get_addr(R_WA0);
        let inc = self.regs[R_WA2] & 0x80 == 0;
        for &b in p {
            let m = ix(self.map_addr(a));
            self.vram[m] = b;
            if inc {
                a += 1;
            }
        }
        if inc {
            self.set_addr(R_WA0, a);
        }
    }

    /// 포트 쓰기 (`port` 0~15). 9.0.23 `v9990_write`
    pub fn write(&mut self, port: u8, val: u8) {
        match port & 15 {
            0 => {
                if self.sysreset != 0 {
                    return;
                }
                let a = self.get_addr(R_WA0);
                let m = ix(self.map_addr(a));
                self.vram[m] = val;
                if self.regs[R_WA2] & 0x80 == 0 {
                    self.set_addr(R_WA0, a + 1);
                }
            }
            1 => {
                if self.sysreset != 0 {
                    self.pal_set(0, 0);
                    return;
                }
                let p = usize::from(self.regs[R_PALPTR]);
                self.pal_set(p, val);
                let pp = &mut self.regs[R_PALPTR];
                *pp = match *pp & 3 {
                    0 | 1 => pp.wrapping_add(1),
                    2 => pp.wrapping_add(2),
                    _ => pp.wrapping_sub(3),
                };
            }
            2 => {
                self.cdata = val;
                self.cst &= !TR;
                self.cmd_step();
            }
            3 => {
                let val = if self.sysreset != 0 { 0 } else { val };
                self.write_reg(usize::from(self.regsel & 0x3F), val);
                if self.regsel & 0x80 == 0 {
                    self.regsel = (self.regsel & 0xC0) | (self.regsel.wrapping_add(1) & 0x3F);
                }
            }
            4 => self.regsel = if self.sysreset != 0 { 0 } else { val },
            6 => self.pending &= !val,
            15 if self.v9000 != 0 => self.v9000 = 0x80 | val,
            7 => {
                self.status = (self.status & 0xFB) | ((val & 1) << 2);
                self.mode = self.calc_mode();
                let nr = u8::from(val & 2 != 0);
                if nr != self.sysreset {
                    self.sysreset = nr;
                    if nr != 0 {
                        for i in 0..64 {
                            self.write_reg(i, 0);
                        }
                        self.pending = 0;
                    }
                }
            }
            _ => {}
        }
    }

    /// Video9000 카트리지로 켜거나 끔 (끄면 그냥 Gfx9000). 이미 켜져 있으면 래치는 그대로
    pub fn set_video9000(&mut self, on: bool) {
        if !on {
            self.v9000 = 0;
        } else if self.v9000 == 0 {
            self.v9000 = V9000_RESET;
        }
    }

    /// Video9000 이 지금 내보내는 영상 `(MSX VDP 를 보임, V9990 을 보임)` — Video9000 이 아니면 `None` (openMSX `Video9000::recalculate` 와 같은 규칙)
    pub fn video9000(&self) -> Option<(bool, bool)> {
        (self.v9000 != 0).then_some((self.v9000 & 0x10 != 0, self.v9000 & 0x18 != 0x10))
    }

    /// MSX 화면 위에 V9990 을 얹는 중 (6Fh 비트 4·3 = 1·1, R#8 비트 5 = 바깥 영상 받기) — 투명 색 점에 표시를 남긴다
    pub fn superimposing(&self) -> bool {
        self.v9000 & 0x18 == 0x18 && self.regs[R_CTL] & 0x20 != 0
    }

    /// 스크롤 없는 비트맵 화면이 나가는 중이면 (출력 점마다 원본 점 번호 — [`NO_DOT`] = 테두리, 출력 첫 줄의 원본 줄 번호, R#6). 동영상 위에 원래 화질 그림을 겹칠 자리를 찾는 데 씀
    pub fn bitmap_view(&self) -> Option<(&[u16; FBW], i32, u8)> {
        if !self.disp_en || !self.visible() || self.superimposing() || self.mode < B0 || self.regs[17..=20] != [0; 4] {
            return None;
        }
        let (bl, b1, disp, _) = self.ver_timing();
        Some((&self.scale.map, bl + b1 + (disp - 240) / 2 - self.top_line(), self.regs[R_SM0]))
    }

    /// 화면을 V9990 으로 보여야 하나 (9.0.23 `v9990_visible`)
    pub fn visible(&self) -> bool {
        self.sysreset == 0 && self.shown
    }

    /// V9990 자기 프레임의 줄 수 — PAL 시간표(R#7 비트 3)면 313, 아니면 262
    pub fn frame_lines(&self) -> i32 {
        if self.regs[R_SM1] & 0x08 != 0 { 313 } else { 262 }
    }

    // ---------- 프레임·줄 ----------
    fn frame_start(&mut self, total: i32) {
        self.disp_en = self.regs[R_CTL] & 0x80 != 0;
        self.pal_t = self.regs[R_SM1] & 0x08 != 0;
        self.interlaced = self.regs[R_SM1] & 0x02 != 0;
        self.ay_hi = self.regs[R_AY1];
        self.by_hi = self.regs[R_BY1];
        self.status ^= 0x02;
        self.total = total;
        let t = self.top_line();
        self.voff_a = t;
        self.voff_b = t;
        self.rows = 240;
        if self.disp_en && self.sysreset == 0 {
            self.shown = true;
        }
    }

    /// 줄 처음 (9.0.23 `v9990_line_start`)
    pub fn line_start(&mut self, line: i32, total: i32) {
        self.cur_line = line;
        if line == 0 {
            self.frame_start(total);
        }
        // 표시가 끝나는 줄이 MSX 한 화면보다 뒤면(60 Hz 기계에 PAL 시간) 수직 인터럽트가 영영 안 와서 VI 로 시간을 재는 게임이 멈춤 → 마지막 줄에서 세움
        let bot = self.bottom_line();
        if line == bot || (line == total - 1 && bot >= total) {
            self.pending |= 1;
        }
        if self.regs[R_INT2] & 0x80 != 0 || line == i32::from(self.regs[R_INT1]) + 256 * i32::from(self.regs[R_INT2] & 3) + self.top_line() {
            self.pending |= 2;
        }
    }

    // ---------- 그리기 ----------
    fn roll_mask(&self, max: u32) -> u32 {
        const RM: [u32; 4] = [0xFFFF, 0x00FF, 0x01FF, 0x00FF];
        let t = usize::from(self.regs[R_AY1] >> 6);
        if t != 0 { RM[t] } else { max }
    }
    fn prio_x(&self) -> u32 {
        let t = u32::from(self.regs[R_PRIO] & 3);
        if t == 0 { 256 } else { t << 6 }
    }
    fn prio_y(&self) -> u32 {
        let t = u32::from(self.regs[R_PRIO] & 0x0C);
        if t == 0 { 256 } else { t << 4 }
    }

    fn sprites(&self, buf: &mut [u16], info: &mut [u8], n: usize, disp_y: u32, p2: bool) {
        const TAB: u32 = 0x3FE00;
        // VRAM 을 고정 길이 배열로 (P6 — 경계 검사 빠짐, 읽는 값은 같음)
        let Some(vr) = self.vram.first_chunk::<VRAM_BYTES>() else {
            return;
        };
        let mut vis = [-1i32; 17];
        let mut cnt = 0usize;
        let mut maxn = 16i32;
        let spat = if p2 { u32::from(self.regs[R_SPAT] & 0x0F) << 15 } else { u32::from(self.regs[R_SPAT] & 0x0E) << 14 };
        for s in 0..125u32 {
            let ai = ix(TAB + 4 * s);
            let sy = vr[ai].wrapping_add(1);
            let py = disp_y.to_le_bytes()[0].wrapping_sub(sy);
            if py < 16 {
                if vr[ai + 3] & 0x10 != 0 {
                    maxn -= 1;
                } else {
                    vis[cnt] = s as i32;
                    cnt += 1;
                }
                if cnt as i32 == maxn {
                    break;
                }
            }
        }
        vis[cnt] = -1;
        let mut k = 0;
        while vis[k] != -1 {
            let a = (TAB + 4 * vis[k] as u32) as usize;
            let attr = vr[a + 3];
            let level: u8 = if attr & 0x20 != 0 { 1 } else { 2 };
            let mut sx = i32::from(vr[a + 2]) + 256 * i32::from(attr & 3);
            if sx > 1008 {
                sx -= 1024;
            }
            let (sy, no) = (vr[a], u32::from(vr[a + 1]));
            let row = u32::from(disp_y.to_le_bytes()[0].wrapping_sub(sy.wrapping_add(1)));
            let mut pa = spat + if p2 { 256 * (((no & 0xE0) >> 1) + row) + 8 * (no & 0x1F) } else { 128 * ((no & 0xF0) + row) + 8 * (no & 0x0F) };
            let po = u32::from((attr >> 2) & 0x30);
            let mut x = 0;
            while x < 16 {
                let d = if p2 { vr[ix(tr_bx(pa & 0x7FFFF) & 0x7FFFF)] } else { vr[ix(pa & 0x7FFFF)] };
                pa = pa.wrapping_add(1);
                for h in 0..2 {
                    let xp = sx + x + h;
                    let p = if h != 0 { u32::from(d & 15) } else { u32::from(d >> 4) };
                    if xp >= 0 && (xp as usize) < n && p != 0 {
                        let xp = xp as usize;
                        if info[xp] < level {
                            buf[xp] = self.pal15[ix(po + p)];
                        }
                        info[xp] = 2;
                    }
                }
                x += 2;
            }
            k += 1;
        }
    }

    fn line_p1(&self, buf: &mut [u16], n: usize, disp_y: u32, dya: u32, dyb: u32) {
        let mut info = [0u8; 256];
        let (mut px, py) = (self.prio_x(), self.prio_y());
        if disp_y >= py {
            px = 0;
        }
        let roll = self.roll_mask(0x1FF);
        let s_ay = u32::from(self.regs[R_AY0]) + 256 * u32::from(self.ay_hi);
        let s_by = u32::from(self.regs[R_BY0]) + 256 * u32::from(self.by_hi);
        let s_ax = u32::from(self.regs[R_AX0]) + 8 * u32::from(self.regs[R_AX1]);
        let s_bx = u32::from(self.regs[R_BX0]) + 8 * u32::from(self.regs[R_BX1]);
        let base = s_ay & !roll & 0x1FF;
        let ay = base.wrapping_add(dya.wrapping_add(s_ay) & roll);
        let by = dyb.wrapping_add(s_by) & 0x1FF;
        let off = u32::from(self.regs[R_PALCTL] & 15);
        let (pal_a, pal_b) = ((off & 3) << 4, (off & 12) << 2);
        let bg = self.pal15[usize::from(self.regs[R_BACK] & 63)];
        // 두 층을 먼저 낱칸(8 점)씩 펼침 — 이름표는 칸마다, 패턴 바이트는 두 점마다 한 번 (P6, 점 값은 p1_pix 와 같음)
        let n = n.min(256);
        let (mut la, mut lb) = ([0u8; 256], [0u8; 256]);
        if let Some(vr) = self.vram.first_chunk::<VRAM_BYTES>() {
            p1_layer(vr, &mut la[..n], s_ax, ay & 511, 0x7C000, 0x00000);
            p1_layer(vr, &mut lb[..n], s_bx, by, 0x7E000, 0x40000);
        }
        // 층별 색표 (칸 0 = 바탕색 — 뒤 층도 투명이면 바탕), 우선 층은 가로 위치 px 앞뒤로 갈림 (P6, 고르는 규칙은 옛 판 그대로)
        let tab = |pal: u32| -> [u16; 16] { core::array::from_fn(|p| if p == 0 { bg } else { self.pal15[ix((pal + p as u32) & 63)] }) };
        let (ca, cb) = (tab(pal_a), tab(pal_b));
        let split = usize::try_from(px).unwrap_or(usize::MAX).min(n);
        for (lo, hi, lf, cf, lk, ck) in [(0, split, &la, &ca, &lb, &cb), (split, n, &lb, &cb, &la, &ca)] {
            for x in lo..hi {
                let (f, k) = (usize::from(lf[x] & 15), usize::from(lk[x] & 15));
                buf[x] = if f != 0 { cf[f] } else { ck[k] };
                info[x] = u8::from(f != 0);
            }
        }
        if self.regs[R_CTL] & 0x40 == 0 {
            self.sprites(buf, &mut info, n, disp_y, false);
        }
    }
    fn line_p2(&self, buf: &mut [u16], n: usize, disp_y: u32, dya: u32) {
        let mut info = [0u8; 512];
        let roll = self.roll_mask(0x1FF);
        let s_y = u32::from(self.regs[R_AY0]) + 256 * u32::from(self.ay_hi);
        let s_x = u32::from(self.regs[R_AX0]) + 8 * u32::from(self.regs[R_AX1]);
        let base = s_y & !roll & 0x1FF;
        let ay = base.wrapping_add(dya.wrapping_add(s_y) & roll);
        let off = u32::from(self.regs[R_PALCTL] & 15);
        let (pal0, pal1) = ((off & 3) << 4, (off & 12) << 2);
        let bg = self.pal15[usize::from(self.regs[R_BACK] & 63)];
        // 층을 낱칸(8 점)씩 펼침 (P6, 점 값은 p2_pix 와 같음 — 홀짝 바이트 = 점 위치 비트 1)
        let n = n.min(512);
        let mut lp = [0u8; 512];
        if let Some(vr) = self.vram.first_chunk::<VRAM_BYTES>() {
            p2_layer(vr, &mut lp[..n], s_x, ay & 511);
        }
        // 홀짝 바이트별 색표 (칸 0 = 바탕색)
        let tab = |pal: u32| -> [u16; 16] { core::array::from_fn(|p| if p == 0 { bg } else { self.pal15[ix((pal + p as u32) & 63)] }) };
        let ct = [tab(pal0), tab(pal1)];
        for x in 0..n {
            let p = usize::from(lp[x] & 15);
            let odd = ix(((x as u32).wrapping_add(s_x) >> 1) & 1);
            info[x] = u8::from(p != 0);
            buf[x] = ct[odd][p];
        }
        if self.regs[R_CTL] & 0x40 == 0 {
            self.sprites(buf, &mut info, n, disp_y, true);
        }
    }

    /// Bx 한 줄을 15 비트로 (`x` = 시작 점, `y` = 이미지 줄)
    fn raster_bx(&self, out: &mut [u16], n: usize, x: u32, y: u32) {
        // VRAM 을 고정 길이 배열로 보고 읽음 — 가린 주소라 경계 검사가 빠짐 (P6, 읽는 값은 rd_bx 와 같음)
        let Some(vr) = self.vram.first_chunk::<VRAM_BYTES>() else {
            return;
        };
        let rd = |a: u32| vr[ix(tr_bx(a & 0x7FFFF) & 0x7FFFF)];
        let iw = self.image_width();
        let hi = matches!(self.mode, B4 | B5 | B6 | B7);
        let off = u32::from(self.regs[R_PALCTL] & 15);
        match self.color_mode() {
            C_BD16 => {
                let mut a = 2u32.wrapping_mul(x.wrapping_add(y.wrapping_mul(iw)));
                for o in out.iter_mut().take(n) {
                    *o = (u16::from(rd(a)) + 256 * u16::from(rd(a.wrapping_add(1)))) & 0x7FFF;
                    a = a.wrapping_add(2);
                }
            }
            C_BD8 => {
                let mut a = x.wrapping_add(y.wrapping_mul(iw));
                // 256 색 0 번(검정): 겹치기에서는 투명 (openMSX resetPalette)
                let zero = if self.superimposing() { KEY15 } else { 0 };
                for o in out.iter_mut().take(n) {
                    let d = rd(a);
                    *o = if d == 0 { zero } else { C_BD8_TAB[usize::from(d)] };
                    a = a.wrapping_add(1);
                }
            }
            C_BP6 => {
                let mut a = x.wrapping_add(y.wrapping_mul(iw));
                for o in out.iter_mut().take(n) {
                    *o = self.pal15[usize::from(rd(a) & 0x3F)];
                    a = a.wrapping_add(1);
                }
            }
            C_BP4 => {
                let mut ad = x.wrapping_add(y.wrapping_mul(iw)) / 2;
                let mut i = 0;
                if hi {
                    let o = (off & 4) << 2;
                    if x & 1 != 0 {
                        let d = rd(ad);
                        ad = ad.wrapping_add(1);
                        out[i] = self.pal15[ix(o + (32 | u32::from(d & 15)))];
                        i += 1;
                    }
                    while i < n {
                        let d = rd(ad);
                        ad = ad.wrapping_add(1);
                        out[i] = self.pal15[ix(o + u32::from(d >> 4))];
                        i += 1;
                        if i < n {
                            out[i] = self.pal15[ix(o + (32 | u32::from(d & 15)))];
                            i += 1;
                        }
                    }
                } else {
                    let o = (off & 12) << 2;
                    if x & 1 != 0 {
                        let d = rd(ad);
                        ad = ad.wrapping_add(1);
                        out[i] = self.pal15[ix(o + u32::from(d & 15))];
                        i += 1;
                    }
                    while i < n {
                        let d = rd(ad);
                        ad = ad.wrapping_add(1);
                        out[i] = self.pal15[ix(o + u32::from(d >> 4))];
                        i += 1;
                        if i < n {
                            out[i] = self.pal15[ix(o + u32::from(d & 15))];
                            i += 1;
                        }
                    }
                }
            }
            C_BP2 => {
                let mut ad = x.wrapping_add(y.wrapping_mul(iw)) / 4;
                let mut i = 0;
                let o = if hi { (off & 7) << 2 } else { off << 2 };
                let mut k = x & 3;
                while i < n {
                    let d = rd(ad);
                    ad = ad.wrapping_add(1);
                    while k < 4 && i < n {
                        let p = u32::from((d >> (6 - 2 * k)) & 3);
                        let idx = if hi { (if (x.wrapping_add(i as u32)) & 1 != 0 { 32 } else { 0 }) | p } else { p };
                        out[i] = self.pal15[ix((o + idx) & 63)];
                        k += 1;
                        i += 1;
                    }
                    k = 0;
                }
            }
            _ => {
                // C_YJK · C_YUV
                let yjk = self.color_mode() == C_YJK;
                let mut a = (x & !3).wrapping_add(y.wrapping_mul(iw));
                let mut i = 0;
                let mut first = ix(x & 3);
                while i < n {
                    let mut g = [0u16; 4];
                    yjk_group(&rd, &mut g, a, yjk);
                    a = a.wrapping_add(4);
                    let mut k = first;
                    while k < 4 && i < n {
                        out[i] = g[k];
                        i += 1;
                        k += 1;
                    }
                    first = 0;
                }
            }
        }
    }

    fn cur_setup(&self, attr: u32, pat_a: u32, cy: i32) -> Cur {
        let mut c = Cur { x: u32::MAX, pat: 0, color: 0, xorf: false };
        let mut ay = u32::from(self.rd_bx(attr)) + u32::from(self.rd_bx(attr + 2) & 1) * 256;
        ay += if self.interlaced { 2 } else { 1 };
        let cl = cy.cast_unsigned().wrapping_sub(ay) & 511;
        if cl >= 32 {
            return c;
        }
        let at = self.rd_bx(attr + 6);
        if at & 0x10 != 0 || at & 0xE0 == 0 {
            return c;
        }
        let pt = (u32::from(self.rd_bx(pat_a + 4 * cl)) << 24)
            | (u32::from(self.rd_bx(pat_a + 4 * cl + 1)) << 16)
            | (u32::from(self.rd_bx(pat_a + 4 * cl + 2)) << 8)
            | u32::from(self.rd_bx(pat_a + 4 * cl + 3));
        if pt == 0 {
            return c;
        }
        c.pat = pt;
        c.x = u32::from(self.rd_bx(attr + 4)) + u32::from(at & 3) * 256;
        c.xorf = at & 0xE0 == 0x20;
        c.color = self.pal15[ix(((u32::from(self.regs[R_SPAL]) << 2) + u32::from(at >> 6)) & 63)];
        if at & 0x20 != 0 {
            c.color ^= 0x7FFF;
        }
        c
    }

    fn line_bx(&self, buf: &mut [u16], n: usize, disp_y: u32, dya: u32) {
        let cyo = if self.overscan() {
            if self.pal_t { 41 } else { 14 }
        } else {
            0
        };
        let x = u32::from(self.regs[R_AX0]) + 8 * u32::from(self.regs[R_AX1]);
        let mut dya = dya;
        let mut cursor_y = disp_y as i32 - cyo;
        if self.regs[R_SM1] & 4 != 0 {
            dya = dya.wrapping_mul(2);
            if self.status & 2 != 0 {
                dya = dya.wrapping_add(1);
                cursor_y += 1;
            }
        }
        let s_y = u32::from(self.regs[R_AY0]) + 256 * u32::from(self.ay_hi);
        let roll = self.roll_mask(0x1FFF);
        let base = s_y & !roll & 0x1FFF;
        let y = base.wrapping_add(dya.wrapping_add(s_y) & roll);
        self.raster_bx(buf, n, x, y);
        if self.regs[R_CTL] & 0x40 == 0 {
            let mut c0 = self.cur_setup(0x7FE00, 0x7FF00, cursor_y);
            let mut c1 = self.cur_setup(0x7FE08, 0x7FF80, cursor_y);
            if c0.x != u32::MAX || c1.x != u32::MAX {
                for b in buf.iter_mut().take(n) {
                    let dot0 = c0.x == 0 && c0.pat & 0x8000_0000 != 0;
                    let dot1 = c1.x == 0 && c1.pat & 0x8000_0000 != 0;
                    if dot0 {
                        if c0.xorf {
                            *b ^= 0x7FFF;
                        } else {
                            *b = c0.color;
                        }
                    } else if dot1 {
                        if c1.xorf {
                            *b ^= 0x7FFF;
                        } else {
                            *b = c1.color;
                        }
                    }
                    for c in [&mut c0, &mut c1] {
                        if c.x != 0 {
                            c.x = c.x.wrapping_sub(1);
                        } else {
                            c.pat <<= 1;
                        }
                    }
                    if c0.pat == 0 && c1.pat == 0 {
                        break;
                    }
                }
            }
        }
    }

    /// 줄 끝 — 한 줄 그리기 (9.0.23 `v9990_line_end`)
    pub fn line_end(&mut self, line: i32) {
        // 겹치기: 이 줄을 그리는 동안만 YS 색에 투명 표시를 붙임 (팔레트 값은 평소에 그대로 — 상태 파일이 달라지지 않음)
        let keyed = self.superimposing();
        if keyed {
            for (c, p) in self.pal15.iter_mut().zip(self.pal.as_chunks::<4>().0) {
                if p[0] & 0x80 != 0 {
                    *c |= KEY15;
                }
            }
        }
        self.line_out(line);
        if keyed {
            for c in &mut self.pal15 {
                *c &= !KEY15;
            }
        }
    }

    fn line_out(&mut self, line: i32) {
        let (bl, b1, disp, _) = self.ver_timing();
        // openMSX 처럼 가운데 240 줄만 (PAL 은 위아래를 잘라 냄)
        let row = line - (bl + b1 + (disp - 240) / 2);
        if !(0..240).contains(&row) {
            return;
        }
        let row = row as usize;
        let back15 = self.pal15[usize::from(self.regs[R_BACK] & 63)];
        // 겹치기: 투명 색 점은 위 바이트에 표시 (화면 합치기가 MSX 점을 남김)
        let key = if self.superimposing() { KEY32 } else { 0 };
        let back = rgb15(back15).get() | if back15 & KEY15 != 0 { key } else { 0 };
        let border = if self.overscan() { Rgb32::BLACK.get() } else { back };
        let top = self.top_line();
        if !self.disp_en || self.sysreset != 0 || line < top || line >= top + disp {
            let mut c = if self.disp_en && self.sysreset == 0 { border } else { back };
            if self.overscan() {
                c = Rgb32::BLACK.get();
            }
            let c = c.to_le_bytes();
            for px in self.fb[row * FBW * 4..(row + 1) * FBW * 4].as_chunks_mut::<4>().0 {
                *px = c;
            }
            return;
        }
        let tpp = TPP_TAB[usize::from(self.mode)];
        let dticks = if self.overscan() { 2304 } else { 2048 };
        let colzero = if self.overscan() { 244 } else { 256 };
        let (ds, dw) = ((self.left_tick() - colzero) / 4, dticks / 4);
        let srcw = dticks / tpp;
        // i32 → u32 비트 그대로 (음수는 큰 값 — 옛 u32 변환과 같음)
        let disp_y = (line - top).cast_unsigned();
        let dya = (line - self.voff_a).cast_unsigned();
        let dyb = (line - self.voff_b).cast_unsigned();
        let mut buf = [0u16; 1300];
        buf.copy_from_slice(&self.lbuf);
        match self.mode {
            P1 => self.line_p1(&mut buf, srcw as usize, disp_y, dya, dyb),
            P2 => self.line_p2(&mut buf, srcw as usize, disp_y, dya),
            _ => self.line_bx(&mut buf, srcw as usize, disp_y, dya),
        }
        // openMSX 화면과 가로 폭을 맞춤 (37/32 배) — 표시 영역 가운데 기준, 영역 밖은 테두리색
        let cx = ds + dw / 2;
        if self.scale.key != (cx, dw, tpp, srcw) {
            self.scale.key = (cx, dw, tpp, srcw);
            build_scale_map(&mut self.scale.map, cx, dw, tpp, srcw);
        }
        let out = &mut self.fb[row * FBW * 4..(row + 1) * FBW * 4];
        scale_row(out, &buf, &self.scale.map, border, key);
        self.lbuf = buf;
    }
}

impl crate::state::Field for V9990<'_> {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; vram, fb, regs, pal, pal15, pending, status, regsel, sysreset, rdbuf, mode, cur_line, total, disp_en, pal_t, interlaced,
            ay_hi, by_hi, voff_a, voff_b, rows, shown, sx, sy, dx, dy, nx, ny, wm, fg, bg, arg, log, cmd, cst, asx, adx, anx, any, border_x,
            src_a, dst_a, nbytes, cdata, cpart, cbits, cend, cmode, lbuf);
        v.leave();
    }
}

/// YJK·YUV 4 점 묶음 → 15 비트 (`rd` = Bx 주소 읽기)
#[inline(always)]
fn yjk_group(rd: &impl Fn(u32) -> u8, out: &mut [u16; 4], addr: u32, yjk: bool) {
    let d: [u8; 4] = [0u32, 1, 2, 3].map(|i| rd(addr.wrapping_add(i)));
    let u = i32::from(d[2] & 7) + (i32::from(d[3] & 3) << 3) - (i32::from(d[3] & 4) << 3);
    let vv = i32::from(d[0] & 7) + (i32::from(d[1] & 3) << 3) - (i32::from(d[1] & 4) << 3);
    for i in 0..4 {
        let y = i32::from((d[i] & 0xF8) >> 3);
        let (mut r, mut g, mut b) = (y + u, (5 * y - 2 * u - vv) / 4, y + vv);
        r = r.clamp(0, 31);
        g = g.clamp(0, 31);
        b = b.clamp(0, 31);
        if yjk {
            core::mem::swap(&mut g, &mut b);
        }
        out[i] = ((g << 10) + (r << 5) + b) as u16;
    }
}

/// P1 한 층 한 줄 → 팔레트 번호 0~15 (`out[i]` = 화면 점 `i`, 층 가로 위치 = (i + `sx0`) & 511, `y` = 층 줄 0~511).
/// 옛 판의 점마다 계산(9.0.23 그대로)과 같은 주소를 낱칸(8 점)마다 한 번 구해 펼친다:
/// 이름 = `nametab` + ((y/8)·64 + x/8)·2 (2 바이트, 13 비트), 패턴 = `pattab` + (pn/32)·1024 + (y&7)·128 + (pn&31)·4 + (x&7)/2, 짝수 점 = 위 4 비트.
fn p1_layer(vr: &[u8; VRAM_BYTES], out: &mut [u8], sx0: u32, y: u32, nametab: u32, pattab: u32) {
    let n = out.len();
    let mut x = 0usize;
    while x < n {
        let xx = (x as u32).wrapping_add(sx0) & 511;
        let na = nametab.wrapping_add(((y >> 3) * 64 + (xx >> 3)) * 2);
        let pn = (u32::from(vr[ix(na & 0x7FFFF)]) + u32::from(vr[ix((na + 1) & 0x7FFFF)]) * 256) & 0x1FFF;
        let rb = pattab + (pn >> 5) * 1024 + (y & 7) * 128 + (pn & 31) * 4;
        // 낱칸의 패턴 4 바이트 → 8 점을 한 번에 펼쳐, 필요한 부분만 옮김
        let b: [u8; 4] = [0u32, 1, 2, 3].map(|j| vr[ix((rb + j) & 0x7FFFF)]);
        let t = [b[0] >> 4, b[0] & 15, b[1] >> 4, b[1] & 15, b[2] >> 4, b[2] & 15, b[3] >> 4, b[3] & 15];
        let k = ix(xx & 7);
        let m = (8 - k).min(n - x);
        out[x..x + m].copy_from_slice(&t[k..k + m]);
        x += m;
    }
}

/// P2 한 줄 → 팔레트 번호 0~15 (가로 위치 = (i + `sx0`) & 1023). 이름표 0x7C000 + ((y/8)·128 + x/8)·2,
/// 패턴 = (pn/64)·2048 + (y&7)·256 + (pn&63)·4 + (x&7)/2 를 Bx 배치로 읽음 — 옛 판 `p2_pix` 와 같은 값.
fn p2_layer(vr: &[u8; VRAM_BYTES], out: &mut [u8], sx0: u32, y: u32) {
    let n = out.len();
    let mut x = 0usize;
    while x < n {
        let xx = (x as u32).wrapping_add(sx0) & 1023;
        let na = 0x7C000 + ((y >> 3) * 128 + (xx >> 3)) * 2;
        let pn = (u32::from(vr[ix(na & 0x7FFFF)]) + u32::from(vr[ix((na + 1) & 0x7FFFF)]) * 256) & 0x1FFF;
        let rb = (pn >> 6) * 2048 + (y & 7) * 256 + (pn & 63) * 4;
        // 낱칸의 패턴 4 바이트 → 8 점을 한 번에 펼쳐, 필요한 부분만 옮김
        let b: [u8; 4] = [0u32, 1, 2, 3].map(|j| vr[ix(tr_bx((rb + j) & 0x7FFFF) & 0x7FFFF)]);
        let t = [b[0] >> 4, b[0] & 15, b[1] >> 4, b[1] & 15, b[2] >> 4, b[2] & 15, b[3] >> 4, b[3] & 15];
        let k = ix(xx & 7);
        let m = (8 - k).min(n - x);
        out[x..x + m].copy_from_slice(&t[k..k + m]);
        x += m;
    }
}

/// 가로 늘리기 표의 테두리 칸
const SCALE_BORDER: u16 = u16::MAX;
/// [`V9990::bitmap_view`] 의 테두리 칸
pub const NO_DOT: u16 = SCALE_BORDER;

/// 가로 늘리기 표와 그 열쇠 (cx, dw, tpp, srcw) — 열쇠가 같을 때만 다시 쓰는 계산 캐시.
/// 기계 상태가 아니므로 상태 저장에도 Debug 에도 넣지 않는다(상태 비교 시험이 Debug 글로 견줌).
struct ScaleCache {
    /// 출력 점마다 원본 점 번호, [`SCALE_BORDER`] = 테두리
    map: [u16; FBW],
    key: (i32, i32, i32, i32),
}

impl core::fmt::Debug for ScaleCache {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("ScaleCache")
    }
}

/// 가로 늘리기 표 (37/32 배, 표시 영역 가운데 기준) — 출력 점 x 마다 원본 점 번호, 영역 밖은 [`SCALE_BORDER`].
/// 식은 9.0.23(옛 판 줄 끝)과 같다: q = ⌊(x − cx)·32/37⌋, o = dw/2 + q, sx = min(o·4/tpp, srcw − 1).
fn build_scale_map(map: &mut [u16; FBW], cx: i32, dw: i32, tpp: i32, srcw: i32) {
    for (x, m) in map.iter_mut().enumerate() {
        let t = (x as i32 - cx) * 32;
        let q = if t >= 0 { t / 37 } else { -((-t + 36) / 37) };
        let o = dw / 2 + q;
        *m = if o < 0 || o >= dw || tpp == 0 {
            SCALE_BORDER
        } else {
            let mut sx = o * 4 / tpp;
            if sx >= srcw {
                sx = srcw - 1;
            }
            u16::try_from(sx).unwrap_or(SCALE_BORDER)
        };
    }
}

/// 줄 하나를 출력 버퍼 한 줄(`out`, 점마다 4 바이트)로 늘려 씀 — 표 `map` 대로, 테두리 칸은 `border`.
/// 바로 앞 점과 같은 원본이면 색 변환을 다시 하지 않는다(P6).
#[inline(always)]
fn scale_row(out: &mut [u8], buf: &[u16; 1300], map: &[u16; FBW], border: u32, key: u32) {
    let border = border.to_le_bytes();
    let mut last = SCALE_BORDER;
    let mut lc = border;
    for (px, &m) in out.as_chunks_mut::<4>().0.iter_mut().zip(map) {
        *px = if m == SCALE_BORDER {
            border
        } else {
            if m != last {
                last = m;
                lc = buf
                    .get(usize::from(m))
                    .map_or(0, |&v| rgb15(v).get() | if v & KEY15 != 0 { key } else { 0 })
                    .to_le_bytes();
            }
            lc
        };
    }
}

// ---------- 명령 엔진의 순수 함수 ----------
#[inline]
fn c_pitch(cm: u8, width: u32) -> u32 {
    match cm {
        CM_P1 | CM_P2 | CM_BP4 => width / 2,
        CM_BP2 => width / 4,
        _ => width,
    }
}
#[inline]
fn c_addr(cm: u8, x: u32, y: u32, pitch: u32) -> u32 {
    match cm {
        CM_P1 => {
            let a = ((x / 2) & (pitch - 1)) + y * pitch;
            (a & 0x3FFFF) | ((x & 0x200) << 9)
        }
        CM_P2 => tr_p2(((x / 2) & (pitch - 1)) + y * pitch) & 0x7FFFF,
        CM_BP2 => tr_bx(((x / 4) & (pitch - 1)) + y * pitch) & 0x7FFFF,
        CM_BP4 => tr_bx(((x / 2) & (pitch - 1)) + y * pitch) & 0x7FFFF,
        CM_BP8 => tr_bx((x & (pitch - 1)) + y * pitch) & 0x7FFFF,
        _ => ((x & (pitch - 1)) + y * pitch) & 0x3FFFF,
    }
}
/// 바이트당 점 수 (BP16 은 0)
#[inline]
fn c_ppb(cm: u8) -> u32 {
    match cm {
        CM_P1 | CM_P2 | CM_BP4 => 2,
        CM_BP2 => 4,
        CM_BP8 => 1,
        _ => 0,
    }
}
#[inline]
fn c_shift(cm: u8, val: u8, fx: u32, tx: u32) -> u8 {
    let s: i32 = match cm {
        CM_P1 | CM_P2 | CM_BP4 => 4 * ((tx & 1) as i32 - (fx & 1) as i32),
        CM_BP2 => 2 * ((tx & 3) as i32 - (fx & 3) as i32),
        _ => return val,
    };
    // 아래 8 비트만 (옛 u8 잘림과 같음)
    if s > 0 { (u32::from(val) >> s).to_le_bytes()[0] } else { (u32::from(val) << -s).to_le_bytes()[0] }
}
#[inline]
fn c_smask(cm: u8, x: u32) -> u8 {
    match cm {
        CM_P1 | CM_P2 | CM_BP4 => {
            if x & 1 != 0 {
                0x0F
            } else {
                0xF0
            }
        }
        CM_BP2 => 0xC0u8 >> (2 * (x & 3)),
        _ => 0xFF,
    }
}
/// 논리 연산 (op 아래 4 비트 = 진리표, 0x10 = 투명 — 원본 한 점이 0 이면 목적지 그대로)
fn lop(op: u8, gbits: u32, s: u8, d: u8) -> u8 {
    let mut r: u8 = 0;
    for b in 0..8 {
        let idx = (((s >> b) & 1) << 1) | ((d >> b) & 1);
        r |= ((op >> idx) & 1) << b;
    }
    if op & 0x10 == 0 {
        return r;
    }
    let gm: u32 = (1 << gbits) - 1;
    let mut out: u32 = 0;
    let mut g = 0;
    while g < 8 {
        let pick = if (u32::from(s) >> g) & gm == 0 { d } else { r };
        out |= u32::from(pick) & (gm << g);
        g += gbits;
    }
    out.to_le_bytes()[0]
}
#[inline]
fn c_gbits(cm: u8) -> u32 {
    if cm == CM_BP2 {
        2
    } else if cm == CM_BP8 {
        8
    } else {
        4
    }
}
fn lop16(op: u8, s: u16, d: u16) -> u16 {
    if op & 0x10 != 0 && s == 0 {
        return d;
    }
    let ([s0, s1], [d0, d1]) = (s.to_le_bytes(), d.to_le_bytes());
    let lo = lop(op & 0x0F, 8, s0, d0);
    let hi = lop(op & 0x0F, 8, s1, d1);
    u16::from(lo) | (u16::from(hi) << 8)
}

