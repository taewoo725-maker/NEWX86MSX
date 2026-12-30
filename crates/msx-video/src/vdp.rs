// made in Kim.T.W. 수정일 : 2026-12-30
//! VDP — TMS9918A · V9938 · V9958 (단계 2b + D3). 정답지: 9.0.23 `src/vdp.c`(V9968 확장 — 256 KiB VRAM·확장 팔레트·
//! 스프라이트 모드 3·LRMM/LFMM/LFMC·포트 9Ch — 은 뺌, 뒤 단계) + 커널 `vdpk.inc`.
//!
//! - 화면 모드: TEXT1·TEXT2·MC·G1~G7 (M1 = R1.4, M2 = R1.3, M3 = R0.1, M4 = R0.2, M5 = R0.3; TMS 는 M4·M5 없음).
//! - VRAM 은 늘 "지금 모드의 논리 주소" 순서. G6·G7 은 실제 칩처럼 두 뱅크에 끼워 넣으므로, 끼우는 모드와 아닌 모드를
//!   오갈 때 128 KiB 를 다시 배치한다(9.0.23 `il_convert` 3.4.2 VID-06) — 그래야 모드를 바꿔 읽는 값이 실기와 같다.
//! - 화면은 줄 단위: 기계가 줄 끝마다 [`Vdp::render_line`] → `fb[y]` 512 점(256 폭 모드는 점마다 두 번).
//!   `line_direct[y]`: 0 = 팔레트 번호, 1 = SCREEN 8 직접색(GGGRRRBB), 2 = YJK, 3 = YJK + YAE (원래 바이트). 줄마다 팔레트 묶음(`line_pal`),
//!   테두리색(`line_bd`), R#18(`line_adj`), 인터레이스 짝·홀 페이지(`line_eo` → `fb_odd`).
//! - 줄 중간에 표시 켬·끔(R#1 BL)이나 모드·주소·색 레지스터를 바꾸면 그 가로 위치에서 둘로 나눠 그린다(9.0.23 4.0.29·5.3.43).
//! - 명령 엔진: 결과는 바로(줄 단위 명령 HMMV·HMMM·YMMM·LMMV·LMMM 은 기계가 시간에 맞춰 줄마다 — [`Vdp::job_run`]),
//!   걸리는 시간은 [`Vdp::cmd_cost`] 로 기계에 알림(기계가 CE 비트를 그 시간 동안 세움). CPU 전송 HMMC·LMMC·LMCM 은 바이트마다.
//! - 스프라이트 상태(5번째·충돌·번호)는 그리기에서 정해진다(9.0.23 과 같음) — 그래서 그리기도 비교 대상.

use crate::ix;

/// 화면 폭(점)·높이(줄) — 9.0.23 `VDP_W`·`VDP_H`
pub const VDP_W: usize = 512;
pub const VDP_H: usize = 212;
/// VRAM 크기 (V9938 이상 128 KiB, TMS 는 앞 16 KiB 만)
pub const VRAM: usize = 131072;
/// [`VRAM`] 의 u32 (주소 가림 `vram_mask` 와 견주는 값)
const VRAM32: u32 = 131072;
const _: () = assert!(ix(VRAM32) == VRAM);
/// 줄마다 팔레트 묶음 수 (9.0.23 `VDP_PAL_SNAPS`)
pub const PAL_SNAPS: usize = 48;
/// VDP 큰 버퍼(VRAM + 화면 + 홀수 필드 + YJK 스프라이트)에 필요한 바이트 — 8 KiB 배수로 올림
pub const MEM_BYTES: usize = (VRAM + 2 * VDP_W * VDP_H + 256 * VDP_H).div_ceil(8192) * 8192;

/// VDP 칩 종류 (9.0.23 `kind` 0~2)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VdpKind {
    Tms9918,
    V9938,
    V9958,
    /// MSX2++ VDP (9.0.23 종류 3): 256 KiB VRAM·확장 레지스터·확장 팔레트·스프라이트 모드 3·새 명령 — [`Vdp::set_kind`] 로 위쪽 VRAM 128 KiB 를 받는다
    V9968,
}

impl VdpKind {
    /// 기종 설정 `[Video] version` 이름 → 종류 (9.0.23 `prof_vdp_kind`: "V9968" / "V9958" / 'V' 로 시작 = V9938 / 그 밖 TMS).
    pub fn from_name(name: &str) -> Self {
        if name == "V9968" {
            Self::V9968
        } else if name == "V9958" {
            Self::V9958
        } else if name.starts_with('V') {
            Self::V9938
        } else {
            Self::Tms9918
        }
    }
}

/// 기종 설정의 VDP 이름을 이 판이 다루는가 (9.0.23 `machine_load`: 없음·TMS…·V9938·V9958·V9968)
pub fn vdp_supported(name: &str) -> bool {
    name.is_empty() || name.starts_with("TMS") || name == "V9938" || name == "V9958" || name == "V9968"
}

/// V9968 기본 팔레트 (HRA! vdp_color_palette.v, 각 5비트 R,G,B — 9.0.23 `pal_9968`)
const PAL_9968: [[u8; 3]; 16] = [
    [0, 0, 0],
    [0, 0, 0],
    [4, 27, 4],
    [13, 31, 13],
    [4, 4, 31],
    [9, 13, 31],
    [22, 4, 4],
    [9, 27, 31],
    [31, 4, 4],
    [31, 13, 13],
    [27, 27, 4],
    [27, 27, 13],
    [4, 18, 4],
    [27, 9, 22],
    [22, 22, 22],
    [31, 31, 31],
];

/// V9938 기본 팔레트 (RGB 각 3비트)
const PAL_9938: [[u8; 3]; 16] = [
    [0, 0, 0],
    [0, 0, 0],
    [1, 6, 1],
    [3, 7, 3],
    [1, 1, 7],
    [2, 3, 7],
    [5, 1, 1],
    [2, 6, 7],
    [7, 1, 1],
    [7, 3, 3],
    [6, 6, 1],
    [6, 6, 4],
    [1, 4, 1],
    [6, 2, 5],
    [5, 5, 5],
    [7, 7, 7],
];
/// 3비트 DAC → 8비트 (openMSX 감마 1.1, V9938)
const G7_9938: [u8; 8] = [0, 43, 81, 118, 153, 187, 221, 255];
/// 5비트 → 8비트 (V9958)
const G31: [u8; 32] = [
    0, 11, 21, 30, 39, 48, 57, 65, 74, 82, 91, 99, 107, 115, 123, 131, 139, 147, 155, 163, 171, 178, 186, 194, 202, 209, 217, 224, 232, 239, 247, 255,
];

/// TMS9918A 팔레트 (9.0.23 `pal_tms`: openMSX TMS9XXXA 출력값 → RGB, 감마 1.1)
pub const PAL_TMS: [[u8; 3]; 16] = [
    [0, 5, 0],
    [0, 5, 0],
    [60, 197, 72],
    [115, 217, 124],
    [91, 96, 223],
    [130, 130, 238],
    [189, 105, 80],
    [98, 228, 235],
    [221, 112, 89],
    [254, 146, 124],
    [204, 204, 92],
    [221, 216, 134],
    [55, 175, 64],
    [185, 112, 181],
    [202, 211, 201],
    [249, 255, 248],
];

/// SCREEN 8 스프라이트 색 (9.0.23 `g7spr`)
const G7SPR: [u8; 16] = [0x00, 0x02, 0x10, 0x12, 0x80, 0x82, 0x90, 0x92, 0x49, 0x0B, 0x59, 0x4B, 0xD9, 0xCB, 0xDB, 0xFF];

/// 레지스터 쓰기 마스크 (TMS)
const REG_MASK_TMS: [u8; 8] = [0x03, 0xFB, 0x0F, 0xFF, 0x07, 0x7F, 0x07, 0xFF];

// 화면 모드 (9.0.23 enum 순서 — 범위 비교에 씀)
const M_TEXT1: u8 = 0;
const M_TEXT2: u8 = 1;
const M_MC: u8 = 2;
const M_G1: u8 = 3;
const M_G2: u8 = 4;
const M_G3: u8 = 5;
const M_G4: u8 = 6;
const M_G5: u8 = 7;
const M_G6: u8 = 8;
const M_G7: u8 = 9;
const M_UNKNOWN: u8 = 10;

/// 패턴 한 줄(8비트) → 켜진 점마다 0xFF 인 8바이트 (맨 앞 점 = 가장 낮은 바이트) — 9.0.23 `glyph_mask`
const GLYPH_MASK: [u64; 256] = {
    let mut t = [0u64; 256];
    let mut p = 0;
    while p < 256 {
        let mut m = 0u64;
        let mut k = 0;
        while k < 8 {
            if p & (0x80 >> k) != 0 {
                m |= 0xFF << (8 * k);
            }
            k += 1;
        }
        t[p] = m;
        p += 1;
    }
    t
};

/// VDP.
#[derive(Debug)]
pub struct Vdp<'a> {
    pub v9938: bool,
    pub v9958: bool,
    /// V9968 (9.0.23 `v9968`)
    pub v9968: bool,
    pub vram_mask: u32,
    /// VRAM (기계 영역 메모리에서 빌림)
    pub vram: &'a mut [u8],
    /// V9968 의 위쪽 VRAM 128 KiB (9.0.23 `vram_x`) — V9968 이 아니면 빈 조각. 모자라면 그 주소는 읽으면 0, 쓰면 버려짐
    pub vram_x: &'a mut [u8],
    /// 포트 9Ch 비트 7: 1 이면 R#20·R#21 쓰기 무시 (처음엔 0 = 풀림)
    pub lock_ext: bool,
    /// V9968 실기 카트리지의 딥스위치 `force_highspeed`: 켜져 있으면 R#20 HS 가 0 이어도 VDP 명령이 고속 (2026-12-22 마스터님 "v9968모드면 고속모드로 해줘").
    /// 보드 설정이라 리셋에도 남고 상태 파일에는 안 넣음
    pub force_hs: bool,
    /// 확장 팔레트 세 번 쓰기 진행 (R, G, B 각 5비트)
    pal_ptr: u8,
    pal_r: u8,
    pal_g: u8,
    /// 확장 팔레트 (8비트 RGB). 0~15 는 `palette` 와 같은 값
    pub pal256: [[u8; 3]; 256],
    /// 없는 위쪽 VRAM 에 쓰는 것을 받아 버리는 자리 (저장하지 않음)
    sink: u8,
    /// FG4 (R#45 비트 7, 확장 명령 모드): 어떤 화면에서도 명령이 4비트 256폭 점으로
    pub fg4: bool,
    /// LFMC: 글자색·남은 비트 수·지금 바이트
    fcol: u8,
    fwc: u8,
    fsrc: u8,
    /// SPS(R#25 비트 7): 이번 프레임에 맨 앞인 스프라이트 번호 (프레임마다 +5)
    sps_top: u8,
    pub reg: [u8; 64],
    /// 방금 시작한 명령이 걸리는 시간 (VDP 클럭: 화면 안 / 화면 밖 속도). 기계가 읽고 `cmd_cost` 를 0 으로
    pub cmd_cost: u32,
    pub cmd_cost_off: u32,
    /// R#46 에 새 명령(STOP 포함)이 써짐 — 기계가 앞 명령의 CE 시간을 버리고 `false` 로 돌림
    pub cmd_issued: bool,
    /// 줄 단위 명령을 시간에 맞춰 조금씩 (9.0.23 `progressive` = 명령 시간 흉내, 기본 켬)
    pub progressive: bool,
    pub job_active: bool,
    job_kind: u8,
    pub job_done: i32,
    pub job_tny: i32,
    job_p: [i32; 12],
    pub job_t0: u64,
    pub job_t1: u64,
    /// VRAM 배열이 G6·G7 끼워 넣기 순서
    pub il: bool,
    /// 줄 시작 때 잡아 둔 가로 스크롤 레지스터 (V9958)
    pub hs25: u8,
    pub hs26: u8,
    pub hs27: u8,
    /// R800 에서 줄 끝 뒤 표시 끄기 미루기 (9.0.23 5.3.46)
    pub late_defer: bool,
    pend_off: bool,
    /// 줄 안 경과 클럭 (기계가 VDP 쓰기 전에 정함)
    pub line_t: i32,
    /// 이 줄에서 표시 켬·끔이 바뀐 가로 위치(256 폭, -1 = 없음)와 줄 시작 때 상태
    de_pos: i32,
    de_start: u8,
    /// 상태 S#0 ~ S#9
    pub stat: [u8; 10],
    /// 17비트 VRAM 주소
    pub addr: u32,
    latch: u8,
    latch_full: bool,
    read_buf: u8,
    pal_latch: u8,
    pal_latch_full: bool,
    /// 팔레트가 바뀌면 true (껍데기가 지움)
    pub pal_dirty: bool,
    /// 수평 귀선 중 (기계가 상태 읽기 전에 정함)
    pub hr: bool,
    pub frame: i32,
    /// 진행 중인 CPU 전송 명령 (0 = 없음)
    pub cmd: u8,
    c_x: i32,
    c_y: i32,
    c_nx: i32,
    c_ny: i32,
    c_dx: i32,
    c_dy: i32,
    c_left: i32,
    c_x0: i32,
    /// 이번 프레임 표시 줄 (192 / 212)
    pub lines: u32,
    /// 화면 [VDP_H] × [VDP_W] (줄은 [Vdp::line])
    pub fb: &'a mut [u8],
    pub line_direct: [u8; VDP_H],
    pub fb_odd: &'a mut [u8],
    pub line_direct_odd: [u8; VDP_H],
    pub line_eo: [u8; VDP_H],
    /// YJK 줄의 스프라이트 (0xFF = 없음, 값 = SCREEN 8 색)
    pub spr_ov: &'a mut [u8],
    /// 줄마다 그릴 때의 테두리색
    pub line_bd: [u8; VDP_H],
    /// 스프라이트 그리기만 숨김 / 한 줄 제한 풀기 (상태는 실제대로)
    pub spr_hide: bool,
    pub spr_nolimit: bool,
    /// 들여다보기: 이 번호의 스프라이트만 그리지 않음 (비트 = 번호, 충돌·상태는 그대로, 상태 저장에는 안 담음)
    pub spr_mask: u32,
    /// 팔레트 번호 → RGB
    pub palette: [[u8; 3]; 16],
    /// 줄마다 팔레트 (프레임 안에서 팔레트를 바꾸는 게임)
    pub pal_snap: [[[u8; 3]; 16]; PAL_SNAPS],
    pub line_pal: [u8; VDP_H],
    /// 줄마다 R#18 (화면 위치 조정)
    pub line_adj: [u8; VDP_H],
    pub pal_nsnap: usize,
    pub pal_cur: usize,
    pub pal_changed: bool,
    /// V9958: 5비트 늘림 곡선
    pub pal_58: bool,
    /// 줄 중간 레지스터 변경 위치 (-1 = 없음)와 줄 시작 때 레지스터 (9.0.23 정적 변수 `ml_pos`·`ml_reg`)
    ml_pos: i32,
    ml_reg: [u8; 48],
}

/// 줄 하나 (512 점)
type Line = [u8; VDP_W];

impl<'a> Vdp<'a> {
    /// 9.0.23 `vdp_init`: 모두 0, 기본 팔레트. `mem` = 큰 버퍼 자리 [`MEM_BYTES`] 바이트 (기계 영역 메모리의 끝 — 0 으로 지움).
    pub fn new(kind: VdpKind, mem: &'a mut [u8]) -> Self {
        let v9938 = kind != VdpKind::Tms9918;
        let v9968 = kind == VdpKind::V9968;
        let v9958 = kind == VdpKind::V9958 || v9968;
        mem.fill(0);
        let (vram, rest) = mem.split_at_mut(VRAM);
        let (fb, rest) = rest.split_at_mut(VDP_W * VDP_H);
        let (fb_odd, rest) = rest.split_at_mut(VDP_W * VDP_H);
        let spr_ov = &mut rest[..256 * VDP_H];
        let mut v = Self {
            v9938,
            v9958,
            v9968,
            vram_mask: if v9968 {
                0x3FFFF
            } else if v9938 {
                VRAM32 - 1
            } else {
                0x3FFF
            },
            vram,
            vram_x: &mut [],
            lock_ext: false,
            force_hs: true,
            pal_ptr: 0,
            pal_r: 0,
            pal_g: 0,
            pal256: [[0; 3]; 256],
            sink: 0,
            fg4: false,
            fcol: 0,
            fwc: 0,
            fsrc: 0,
            sps_top: 0,
            reg: [0; 64],
            cmd_cost: 0,
            cmd_cost_off: 0,
            cmd_issued: false,
            progressive: true,
            job_active: false,
            job_kind: 0,
            job_done: 0,
            job_tny: 0,
            job_p: [0; 12],
            job_t0: 0,
            job_t1: 0,
            il: false,
            hs25: 0,
            hs26: 0,
            hs27: 0,
            late_defer: false,
            pend_off: false,
            line_t: 0,
            de_pos: 0,
            de_start: 0,
            stat: [0; 10],
            addr: 0,
            latch: 0,
            latch_full: false,
            read_buf: 0,
            pal_latch: 0,
            pal_latch_full: false,
            pal_dirty: false,
            hr: false,
            frame: 0,
            cmd: 0,
            c_x: 0,
            c_y: 0,
            c_nx: 0,
            c_ny: 0,
            c_dx: 0,
            c_dy: 0,
            c_left: 0,
            c_x0: 0,
            lines: 0,
            fb,
            line_direct: [0; VDP_H],
            fb_odd,
            line_direct_odd: [0; VDP_H],
            line_eo: [0; VDP_H],
            spr_ov,
            line_bd: [0; VDP_H],
            spr_hide: false,
            spr_nolimit: false,
            spr_mask: 0,
            palette: [[0; 3]; 16],
            pal_snap: [[[0; 3]; 16]; PAL_SNAPS],
            line_pal: [0; VDP_H],
            line_adj: [0; VDP_H],
            pal_nsnap: 1,
            pal_cur: 0,
            pal_changed: false,
            pal_58: v9958,
            ml_pos: -1,
            ml_reg: [0; 48],
        };
        v.default_palette();
        v
    }

    /// 화면 줄 `y` (512 점)
    pub fn line(&self, y: usize) -> &[u8; VDP_W] {
        self.fb[y * VDP_W..(y + 1) * VDP_W].try_into().unwrap_or(&[0; VDP_W])
    }
    /// 인터레이스 홀수 필드 줄 `y`
    pub fn line_odd(&self, y: usize) -> &[u8; VDP_W] {
        self.fb_odd[y * VDP_W..(y + 1) * VDP_W].try_into().unwrap_or(&[0; VDP_W])
    }
    /// YJK 줄 `y` 의 스프라이트 (0xFF = 없음)
    pub fn spr_line(&self, y: usize) -> &[u8] {
        &self.spr_ov[y * 256..(y + 1) * 256]
    }
    fn set_line(&mut self, y: usize, l: &Line) {
        self.fb[y * VDP_W..(y + 1) * VDP_W].copy_from_slice(l);
    }

    fn dac3(&self, i: u8) -> u8 {
        let i = usize::from(i & 7);
        if self.pal_58 { G31[(i << 2) | (i >> 1)] } else { G7_9938[i] }
    }

    /// 9.0.23 `vdp_default_palette`: TMS = 칩 고유 색, V99x8 = 기본 팔레트
    pub fn default_palette(&mut self) {
        if !self.v9938 {
            self.palette = PAL_TMS;
            return;
        }
        if self.v9968 {
            self.v9968_default_palette();
            return;
        }
        for i in 0..16 {
            for c in 0..3 {
                self.palette[i][c] = self.dac3(PAL_9938[i][c]);
            }
        }
    }

    /// 확장 팔레트가 켜져 있나 (9.0.23 `vdp_epal`: V9968 + R#20 비트 4)
    pub fn epal(&self) -> bool {
        self.v9968 && self.reg[20] & 0x10 != 0
    }

    /// 확장 VRAM(256 KiB)인가 (9.0.23 `vdp_evr`: V9968 + R#21 비트 0(V58) = 0)
    pub fn evr(&self) -> bool {
        self.v9968 && self.reg[21] & 1 == 0
    }

    /// 5비트 RGB → 8비트(V9958 곡선) 로 확장 팔레트 한 칸 (9.0.23 `set_pal5`)
    fn set_pal5(&mut self, i: usize, r5: u8, g5: u8, b5: u8) {
        self.pal256[i] = [G31[usize::from(r5 & 31)], G31[usize::from(g5 & 31)], G31[usize::from(b5 & 31)]];
        if i < 16 {
            self.palette[i] = self.pal256[i];
            self.pal_changed = true;
        }
        self.pal_dirty = true;
    }

    fn v9968_default_palette(&mut self) {
        for i in 0..256 {
            let p = PAL_9968[i & 15];
            self.set_pal5(i, p[0], p[1], p[2]);
        }
    }

    /// 9.0.23 `vdp_g7_rgb`: SCREEN 8 직접색(GGGRRRBB) → RGB (확장 팔레트면 팔레트 번호)
    pub fn g7_rgb(&self, c: u8) -> [u8; 3] {
        if self.epal() {
            return self.pal256[usize::from(c)];
        }
        let b = c & 3;
        [self.dac3((c >> 2) & 7), self.dac3((c >> 5) & 7), self.dac3(if b == 3 { 7 } else { b * 2 })]
    }

    /// 3비트 RGB 로 팔레트 한 칸 (9.0.23 dp_set_pal3 — X86 Multimedia 영상이 씀). V9938 이상만
    pub fn set_pal3(&mut self, i: usize, r: u8, g: u8, b: u8) {
        if self.v9938 {
            self.set_pal_entry(i & 15, r & 7, g & 7, b & 7);
        }
    }

    fn set_pal_entry(&mut self, i: usize, r: u8, g: u8, b: u8) {
        self.palette[i] = [self.dac3(r), self.dac3(g), self.dac3(b)];
        if self.v9968 {
            self.pal256[i] = self.palette[i];
        }
        self.pal_dirty = true;
        self.pal_changed = true;
    }

    /// 9.0.23 `vdp_reset`: 레지스터·상태·주소·래치·명령 지움, 팔레트 기본값, 화면 지움. VRAM 은 그대로(끼워 넣기는 풂).
    pub fn reset(&mut self) {
        if self.il {
            self.il_convert(false);
            self.il = false;
        }
        self.lock_ext = false;
        self.pal_ptr = 0;
        self.fg4 = false;
        self.reg = [0; 64];
        self.stat = [0; 10];
        if self.v9968 {
            // 규격대로 R#21 = V58=1(V9958 흉내, 128 KiB), 명령 창 기본값 (9.0.23 8.0.72·8.0.100)
            self.reg[21] = 0x01;
            self.reg[55] = 0xFF;
            self.reg[56] = 1;
            self.reg[57] = 0xFF;
            self.reg[58] = 7;
            self.vram_mask = 0x1FFFF;
        }
        self.addr = 0;
        self.latch_full = false;
        self.pal_latch_full = false;
        self.read_buf = 0;
        self.cmd = 0;
        self.job_active = false;
        self.lines = 192;
        self.check_il();
        if self.v9938 {
            if self.v9968 {
                self.v9968_default_palette();
            } else {
                for (i, p) in PAL_9938.iter().enumerate() {
                    self.set_pal_entry(i, p[0], p[1], p[2]);
                }
            }
            self.stat[2] = 0x0C; // 쓰이지 않는 비트
        } else {
            self.default_palette();
        }
        self.fb.fill(0);
        self.line_direct = [0; VDP_H];
    }

    // ------------------------------------------------------------ 모드
    fn mode(&self) -> u8 {
        let m1 = self.reg[1] & 0x10 != 0;
        let m2 = self.reg[1] & 0x08 != 0;
        let m3 = (self.reg[0] >> 1) & 1;
        let (m4, m5) = if self.v9938 { ((self.reg[0] >> 2) & 1, (self.reg[0] >> 3) & 1) } else { (0, 0) };
        if m1 {
            return if m4 != 0 { M_TEXT2 } else { M_TEXT1 };
        }
        if m2 {
            return M_MC;
        }
        match m3 | (m4 << 1) | (m5 << 2) {
            0 => M_G1,
            1 => M_G2,
            2 => M_G3,
            3 => M_G4,
            4 => M_G5,
            5 => M_G6,
            7 => M_G7,
            _ => M_UNKNOWN,
        }
    }

    /// 지금 모드가 512 폭인가 (9.0.23 `vdp_hres`)
    pub fn hres512(&self) -> bool {
        matches!(self.mode(), M_G5 | M_G6)
    }

    /// 테두리(배경)색 (9.0.23 `vdp_backdrop`)
    pub fn backdrop(&self) -> u8 {
        if self.v9938 && self.mode() == M_G5 { self.reg[7] & 0x03 } else { self.reg[7] & 0x0F }
    }

    /// 인터럽트 요청 (9.0.23 `vdp_irq`: F·IE0 또는 FH·IE1)
    pub fn irq(&self) -> bool {
        (self.stat[0] & 0x80 != 0 && self.reg[1] & 0x20 != 0) || (self.v9938 && self.stat[1] & 0x01 != 0 && self.reg[0] & 0x10 != 0)
    }

    /// PAL(313줄)인가 — V99x8 은 R#9 NT (TMS9929A 기종은 아직 없음)
    pub fn pal(&self) -> bool {
        self.v9938 && self.reg[9] & 0x02 != 0
    }

    #[inline(always)]
    fn vr(&self, a: u32) -> u8 {
        let a = ix(a & self.vram_mask);
        if a < VRAM { self.vram[a] } else { self.vram_x.get(a - VRAM).copied().unwrap_or(0) }
    }
    #[inline(always)]
    fn vw(&mut self, a: u32, v: u8) {
        let a = ix(a & self.vram_mask);
        if a < VRAM {
            self.vram[a] = v;
        } else if let Some(x) = self.vram_x.get_mut(a - VRAM) {
            *x = v;
        }
    }
    /// 실제 배열 번호 `i`(0 ~ 256 KiB) 의 바이트 자리 (위쪽은 `vram_x`) — 끼워 넣기 변환용 (9.0.23 `vraw`)
    #[inline(always)]
    fn vraw(&mut self, i: u32) -> &mut u8 {
        let i = ix(i);
        if i < VRAM {
            &mut self.vram[i]
        } else {
            // 위쪽이 없으면 버려지는 자리
            self.vram_x.get_mut(i - VRAM).unwrap_or(&mut self.sink)
        }
    }

    // ------------------------------------------------------------ 포트
    fn addr_inc(&mut self) {
        // V9938 은 MSX2 모드(M4·M5)에서만 14비트 넘김이 R#14 로 올라감 (openMSX 와 같음)
        if self.v9938 && self.reg[0] & 0x0C == 0 {
            self.addr = (self.addr & !0x3FFF) | ((self.addr + 1) & 0x3FFF);
            self.addr &= self.vram_mask;
            return;
        }
        self.addr = (self.addr + 1) & self.vram_mask;
        if self.v9938 {
            self.reg[14] = ((self.addr >> 14) & if self.evr() { 15 } else { 7 }).to_le_bytes()[0];
        }
    }

    /// 98h 읽기
    pub fn read_data(&mut self) -> u8 {
        let r = self.read_buf;
        self.read_buf = self.vr(self.addr);
        self.addr_inc();
        self.latch_full = false;
        r
    }

    /// 99h 읽기 (R#15 가 고른 상태). 기계가 먼저 [`Vdp::hr`] 를 정한다.
    pub fn read_status(&mut self) -> u8 {
        self.latch_full = false;
        let s = if self.v9938 { usize::from(self.reg[15] & 0x0F) } else { 0 };
        match s {
            0 => {
                let r = self.stat[0];
                self.stat[0] &= 0x1F; // F, 5S, C 해제
                r
            }
            1 => {
                // FH, 칩 번호 (V9938 0, V9958 2, V9968 3 — R#21 비트 0 이 1 이면 V9958 흉내)
                let id = if self.v9968 {
                    if self.reg[21] & 1 != 0 { 0x04 } else { 0x06 }
                } else if self.v9958 {
                    0x04
                } else {
                    0x00
                };
                let r = (self.stat[1] & 0x01) | id;
                if self.reg[0] & 0x10 != 0 {
                    self.stat[1] &= !0x01; // IE1=0 이면 읽어도 안 지워짐 (그 줄이 끝날 때 꺼짐)
                }
                r
            }
            // TR(비트 7)은 명령 없이 R#44 에 쓴 뒤에만 0
            2 => (self.stat[2] & !0xA0) | if self.hr { 0x20 } else { 0 } | if self.stat[2] & 0x20 != 0 { 0 } else { 0x80 },
            7 => {
                let r = self.stat[7];
                if self.cmd == 0xA0 {
                    self.cmd_lmcm_next();
                }
                r
            }
            4 => self.stat[4] | 0xFE,
            6 => self.stat[6] | 0xFC,
            5 => {
                // S#5 를 읽으면 충돌 좌표를 지움
                let r = self.stat[5];
                self.stat[3..7].fill(0);
                r
            }
            3 | 8 | 9 => self.stat[s],
            _ => 0xFF,
        }
    }

    /// 98h 쓰기
    pub fn write_data(&mut self, v: u8) {
        self.vw(self.addr, v);
        self.read_buf = v;
        self.addr_inc();
        self.latch_full = false;
    }

    /// 끼워 넣기 배치 ↔ 논리 배치 (9.0.23 `il_convert`: 하위 17비트를 오른쪽으로 한 칸 돌리는 순열, 제자리).
    /// 256 KiB(EVR)는 위·아래 128 KiB 덩어리를 따로 돈다.
    fn il_convert(&mut self, to_logical: bool) {
        const N: u32 = VRAM32;
        let n = self.vram_mask + 1;
        let mut base = 0;
        while base < n {
            for l0 in 0..N {
                let mut o = l0;
                let mut lead = true;
                for _ in 0..17 {
                    o = (o >> 1) | ((o & 1) << 16);
                    if o < l0 {
                        lead = false;
                        break;
                    }
                    if o == l0 {
                        break;
                    }
                }
                if !lead {
                    continue;
                }
                let tmp = *self.vraw(base + l0);
                let mut l = l0;
                loop {
                    let nl = if to_logical { (l >> 1) | ((l & 1) << 16) } else { ((l << 1) & 0x1FFFF) | (l >> 16) };
                    if nl == l0 {
                        break;
                    }
                    let x = *self.vraw(base + nl);
                    *self.vraw(base + l) = x;
                    l = nl;
                }
                *self.vraw(base + l) = tmp;
            }
            base += N;
        }
    }

    fn check_il(&mut self) {
        let m = self.mode();
        // 스프라이트 모드 3 이 켜지면 끼워 넣지 않음 (9.0.23 8.0.72)
        let il = self.v9938 && self.vram_mask >= VRAM32 - 1 && (m == M_G6 || m == M_G7) && !(self.v9968 && self.reg[20] & 8 != 0);
        if il == self.il {
            return;
        }
        self.il_convert(il);
        self.il = il;
    }

    /// R#21 비트 0 이 바뀌면(V9968: 256 KiB ↔ 128 KiB) 끼워 넣기를 풀고 → 마스크를 바꾸고 → 다시 끼움 (9.0.23 `vdp_remask`)
    fn remask(&mut self) {
        if !self.v9968 {
            return;
        }
        let nm = if self.evr() { 0x3FFFF } else { 0x1FFFF };
        if nm == self.vram_mask {
            return;
        }
        if self.il {
            self.il_convert(false);
            self.il = false;
        }
        self.vram_mask = nm;
        self.addr &= nm;
        self.check_il();
    }

    /// 실제 칩 주소 배치의 VRAM (9.0.23 `vdp_vram_physical`) — `out` 에 쓰고 바이트 수를 돌려줌 (V9968 256 KiB, 그 밖 128 KiB)
    pub fn vram_physical(&self, out: &mut [u8]) -> usize {
        let n = if self.v9968 { 2 * VRAM } else { VRAM };
        let big = self.vram_mask > VRAM32 - 1;
        for l in 0..n {
            let ph = if self.il { ix(il_phys(l as u32, big)) } else { l };
            out[ph] = if l < VRAM { self.vram[l] } else { self.vram_x.get(l - VRAM).copied().unwrap_or(0) };
        }
        n
    }

    /// 칩 종류를 그 자리에서 바꿈 — V9968 롬팩을 꽂으면 본체 VDP 가 V9968 로, 빼면 기종 원래 종류로 (9.0.23 `vdp_set_kind`).
    /// VRAM 내용·화면 주파수(줄 수)는 두고 칩만 리셋한다. `vram_x` = V9968 이 쓸 위쪽 VRAM 128 KiB (V9968 이 아니면 `None`).
    pub fn set_kind(&mut self, kind: VdpKind, vram_x: Option<&'a mut [u8]>) {
        if self.il {
            self.il_convert(false);
            self.il = false;
        }
        self.v9938 = kind != VdpKind::Tms9918;
        self.v9968 = kind == VdpKind::V9968;
        self.v9958 = kind == VdpKind::V9958 || self.v9968;
        self.pal_58 = self.v9958;
        self.vram_mask = if self.v9968 {
            0x3FFFF
        } else if self.v9938 {
            VRAM32 - 1
        } else {
            0x3FFF
        };
        if let Some(x) = vram_x {
            self.vram_x = x;
        }
        self.default_palette();
        self.reset();
    }

    /// 기록 도구용 깃발 14 바이트 (9.0.23 기록 도구 `v68` 칸과 같은 순서): 잠금·팔레트 진행 셋·SPS·LFMC 셋·VRAM 마스크(작은 끝 4)·팔레트 진행·FG4
    pub fn v68_flags(&self) -> [u8; 14] {
        let m = self.vram_mask.to_le_bytes();
        [u8::from(self.lock_ext), self.pal_ptr, self.pal_r, self.pal_g, self.sps_top, self.fcol, self.fwc, self.fsrc, m[0], m[1], m[2], m[3], self.pal_ptr, u8::from(self.fg4)]
    }

    /// 카트리지·Geo3D 가 레지스터를 직접 씀 (9.0.23 `vdp_set_reg` — 줄 중간 변경 기록 등은 `write_reg` 와 같음, Z80 의 R#14 래치는 안 건드림)
    pub fn set_reg(&mut self, r: usize, val: u8) {
        self.write_reg(r, val);
    }

    /// 포트 9Ch 읽기: 비트 7 = 잠금, 0 = F, 1 = FH (9.0.23 `vdp_read_9c`)
    pub fn read_9c(&self) -> u8 {
        (if self.lock_ext { 0x80 } else { 0 }) | (if self.stat[0] & 0x80 != 0 { 0x01 } else { 0 }) | (if self.stat[1] & 0x01 != 0 { 0x02 } else { 0 })
    }

    /// 포트 9Ch 쓰기: 비트 7 = 잠금, 비트 0 = F 지움, 비트 1 = FH 지움 (9.0.23 `vdp_write_9c`)
    pub fn write_9c(&mut self, val: u8) {
        self.lock_ext = val & 0x80 != 0;
        if val & 0x01 != 0 {
            self.stat[0] &= 0x7F;
        }
        if val & 0x02 != 0 {
            self.stat[1] &= !0x01;
        }
    }

    fn write_reg(&mut self, r: usize, val: u8) {
        if !self.v9938 {
            let r = r & 7;
            self.reg[r] = val & REG_MASK_TMS[r];
            return;
        }
        if r >= 47 && !(self.v9968 && r <= 58) {
            return; // V9968 은 R#47~58 (LRMM 이동량·창)
        }
        if r == 0 && self.reg[0] & !val & 0x10 != 0 {
            self.stat[1] &= !0x01; // IE1 을 끄면 걸려 있던 줄 인터럽트도 없어짐 (openMSX VDP::changeRegister)
        }
        if r == 1 && (val ^ self.reg[1]) & 0x40 != 0 {
            // 줄 중간에 표시를 켜고 끄면 그 위치부터 바뀜 (9.0.23 4.0.29)
            let x = (self.line_t * 6 - 270) / 4;
            self.de_pos = x.clamp(0, 256);
            // R800 이 줄 끝을 넘겨 끄면 다음 줄 x≈190 으로 (9.0.23 5.3.46)
            if self.late_defer && val & 0x40 == 0 {
                if x >= 256 {
                    self.pend_off = true;
                } else if x < 190 {
                    self.de_pos = 190;
                }
            }
        }
        if self.ml_pos < 0 && (r == 0 || (2..=8).contains(&r) || r == 12 || r == 13) && self.reg[r] != val {
            let x = (self.line_t * 6 - 270) / 4;
            self.ml_pos = x.clamp(0, 256);
        }
        let mut val = val;
        if self.v9968 && (r == 20 || r == 21) {
            // 확장 레지스터 (포트 9Ch 비트 7 이 1 이면 쓰기 무시)
            if self.lock_ext {
                return;
            }
            if r == 21 {
                val &= 0xC1; // FID(비트 0), FIL(6), CEIE(7)
            }
        }
        if self.v9968 && r == 20 && (val ^ self.reg[20]) & 0x10 != 0 {
            self.pal_dirty = true; // 확장 팔레트 켬/끔 → 화면 색표 다시
        }
        let old21 = self.reg[21];
        if r == 25 && self.v9968 && (self.lock_ext || self.reg[21] & 1 != 0) {
            // SPS(비트 7)는 V58 = 0 이고 확장 레지스터 잠금이 아닐 때만 바뀜 (9.0.23 8.7.3)
            val = (val & 0x7F) | (self.reg[25] & 0x80);
        }
        self.reg[r] = val;
        if r == 14 && self.v9968 && !self.evr() {
            val &= 7; // R#14 상위 비트는 256 KiB 일 때만
            self.reg[14] = val;
        }
        if r == 14 {
            self.addr = (self.addr & 0x3FFF) | (u32::from(val & if self.evr() { 15 } else { 7 }) << 14);
        }
        if r == 21 && self.v9968 && (val ^ old21) & 1 != 0 {
            // 256 KiB ↔ 128 KiB 전환 (V58 = R#21 비트 0)
            self.remask();
            if !self.evr() {
                self.reg[14] &= 7;
                self.addr &= self.vram_mask;
            }
        }
        if r == 20 && self.v9968 {
            self.check_il(); // SP3 비트가 바뀌면 끼워 넣기 여부가 바뀜
        }
        if r == 16 {
            self.pal_latch_full = false;
            self.pal_ptr = 0;
        }
        // CPU 전송 명령이 없는데 R#44 에 쓰면 TR 이 꺼진다 (openMSX VDPCmdEngine, 2026-12-06 — Bubble Bobble 등은 명령이 끝난 뒤
        // 한 바이트를 더 보내고 TR·CE 가 모두 0 이 되기를 기다린다). stat[2] 비트 5(읽을 때 HR 자리라 안 쓰임) = TR 꺼짐
        if r == 44 && !matches!(self.cmd, 0x20 | 0xB0 | 0xF0) {
            self.stat[2] |= 0x20;
        }
        if r == 44 && (self.cmd == 0xF0 || self.cmd == 0xB0) {
            self.cmd_cpu_byte(val);
        }
        if r == 44 && self.cmd == 0x20 {
            self.cmd_lfmc_byte(val);
        }
        if r == 46 {
            self.cmd_start();
        }
        if r <= 1 {
            self.check_il();
        }
    }

    /// 99h 쓰기: 2바이트 래치 (주소 설정 또는 레지스터 쓰기). 기계가 먼저 [`Vdp::line_t`]·[`Vdp::late_defer`] 를 정한다.
    pub fn write_ctrl(&mut self, val: u8) {
        if !self.latch_full {
            self.latch = val;
            self.latch_full = true;
            return;
        }
        self.latch_full = false;
        if val & 0x80 != 0 {
            let r = usize::from(val & if self.v9938 { 0x3F } else { 0x07 });
            self.write_reg(r, self.latch);
        } else {
            let hi = if self.v9938 { u32::from(self.reg[14] & if self.evr() { 15 } else { 7 }) << 14 } else { 0 };
            self.addr = (hi | (u32::from(val & 0x3F) << 8) | u32::from(self.latch)) & self.vram_mask;
            if val & 0x40 == 0 {
                // 읽기 준비
                self.read_buf = self.vr(self.addr);
                self.addr_inc();
            }
        }
    }

    /// 9Ah 쓰기: 팔레트 (2바이트: 0RRR0BBB, 00000GGG)
    pub fn write_palette(&mut self, val: u8) {
        if !self.v9938 {
            return;
        }
        if self.epal() {
            // 확장 팔레트: R, G, B 각 5비트 세 번 쓰기, R#16 은 8비트
            if self.pal_ptr == 0 {
                self.pal_r = val & 31;
            } else if self.pal_ptr == 1 {
                self.pal_g = val & 31;
            }
            self.pal_ptr += 1;
            if self.pal_ptr >= 3 {
                self.pal_ptr = 0;
                self.set_pal5(usize::from(self.reg[16]), self.pal_r, self.pal_g, val & 31);
                self.reg[16] = self.reg[16].wrapping_add(1);
            }
            return;
        }
        if !self.pal_latch_full {
            self.pal_latch = val;
            self.pal_latch_full = true;
            return;
        }
        self.pal_latch_full = false;
        let i8 = self.reg[16] & 15;
        let i = usize::from(i8);
        self.pal_ptr = 0;
        let l = self.pal_latch;
        self.set_pal_entry(i, (l >> 4) & 7, val & 7, l & 7);
        self.reg[16] = (i8 + 1) & 15;
    }

    /// 9Bh 쓰기: 간접 레지스터 (R#17)
    pub fn write_indirect(&mut self, val: u8) {
        if !self.v9938 {
            return;
        }
        let r8 = self.reg[17] & 0x3F;
        let r = usize::from(r8);
        if r != 17 {
            self.write_reg(r, val);
        }
        if self.reg[17] & 0x80 == 0 {
            self.reg[17] = (self.reg[17] & 0xC0) | ((r8 + 1) & 0x3F);
        }
    }

    // ------------------------------------------------------------ 프레임·줄
    /// 9.0.23 `vdp_frame_start`: VR 해제, 표시 줄 수
    pub fn frame_start(&mut self) {
        self.stat[2] &= !0x40;
        self.stat[2] ^= 0x02; // S#2 EO: 프레임마다 짝·홀 필드가 바뀜 (openMSX VDP::frameStart)
        self.lines = if self.v9938 && self.reg[9] & 0x80 != 0 { 212 } else { 192 };
        self.frame = self.frame.wrapping_add(1);
        if self.v9968 {
            self.sps_top = (self.sps_top + 5) & 63; // SPS: 프레임마다 맨 앞 스프라이트가 +5
        }
    }

    /// 9.0.23 `vdp_frame_end`: 수직 귀선 → F, VR
    pub fn frame_end(&mut self) {
        self.stat[0] |= 0x80;
        self.stat[2] |= 0x40;
    }

    /// 9.0.23 `vdp_line_start`: 줄 중간 변경 기록 초기화, 가로 스크롤 잡기
    pub fn line_start(&mut self) {
        self.ml_pos = -1;
        self.ml_reg.copy_from_slice(&self.reg[..48]);
        self.de_pos = -1;
        self.de_start = (self.reg[1] >> 6) & 1;
        if self.pend_off {
            self.pend_off = false;
            if self.reg[1] & 0x40 == 0 {
                self.de_start = 1;
                self.de_pos = 190;
            }
        }
        if !self.v9938 {
            return;
        }
        self.hs25 = self.reg[25];
        self.hs26 = self.reg[26];
        self.hs27 = self.reg[27];
    }

    /// 9.0.23 `vdp_line_end`: 줄 인터럽트 (FH — IE1 일 때, R#19 − R#23 줄)
    pub fn line_end(&mut self, line: u32) {
        if !self.v9938 {
            return;
        }
        // ILNS (R#20 비트 2): 줄 인터럽트 비교에서 세로 스크롤(R#23)을 빼지 않음
        let vs = if self.v9968 && self.reg[20] & 0x04 != 0 { 0 } else { self.reg[23] };
        let hit = line == u32::from(self.reg[19].wrapping_sub(vs));
        if self.reg[0] & 0x10 != 0 {
            if hit {
                self.stat[1] |= 0x01;
            }
        } else {
            // IE1=0 이어도 FH 는 맞는 줄 동안 보임 (openMSX VDP::peekStatusReg) — 인터럽트 없이 S#1 을 읽으며 화면을 나누는 게임
            self.stat[1] = (self.stat[1] & !0x01) | u8::from(hit);
        }
    }

    // ------------------------------------------------------------ 디지타이저
    /// R#0 비트 6(DG)이 서 있고 비트맵 화면(SCREEN 5~8·10~12)이라 바깥 영상을 VRAM 에 담는 중
    pub fn digitizing(&self) -> bool {
        self.v9938 && self.reg[0] & 0x40 != 0 && (M_G4..=M_G7).contains(&self.mode())
    }

    /// MSX 가 바깥 영상을 쓰겠다고 한 상태: R#9 S1·S0(비트 4~5, `SET VIDEO`) 또는 DG — 영상 원본을 미리 켜 둔다
    pub fn wants_video(&self) -> bool {
        self.v9938 && (self.reg[9] & 0x30 != 0 || self.reg[0] & 0x40 != 0)
    }

    /// 슈퍼임포즈 방식: 0 없음 · 1 겹침(색 0 인 점에 바깥 영상 — `SET VIDEO 2`) · 2 바깥 영상만(`SET VIDEO 3`).
    /// 겹침은 R#9 S1·S0 = 01, TP = 0, SCREEN 0~7 일 때. `SET VIDEO 1`(담기)은 TP = 1 이라 겹치지 않음
    pub fn superimpose(&self) -> u8 {
        if !self.v9938 || self.epal() {
            return 0;
        }
        match self.reg[9] & 0x30 {
            0x10 if self.reg[8] & 0x20 == 0 && self.mode() != M_G7 => 1,
            0x20 => 2,
            _ => 0,
        }
    }

    /// 바깥 영상 한 장(`0x00RRGGBB`, `sw` × `sh`)을 지금 화면 방식으로 바꿔 보이는 페이지에 담는다. 담는 중([`Self::digitizing`])이 아니면 아무것도 안 함.
    /// 팔레트 화면은 지금 팔레트에서 가장 가까운 색 번호. 인터레이스로 두 페이지를 번갈아 보이는 중이면 두 페이지에 한 줄씩 어긋나게 담는다.
    pub fn digitize(&mut self, src: &[u32], sw: usize, sh: usize) {
        if !self.digitizing() || sw == 0 || sh == 0 || src.len() < sw * sh {
            return;
        }
        let m = self.mode();
        let lines: usize = if self.reg[9] & 0x80 != 0 { 212 } else { 192 };
        let (page, step, stride) = match m {
            M_G4 | M_G5 => (u32::from(self.reg[2] & 0x60) << 10, 0x8000u32, 128u32),
            _ => (u32::from(self.reg[2] & 0x20) << 11, 0x1_0000, 256),
        };
        let two = self.reg[9] & 0x04 != 0 && page & step != 0;
        let fields: usize = if two { 2 } else { 1 };
        // 색 번호 표: R·G·B 3 비트씩 → 가장 가까운 팔레트 번호 (TP=0 이면 색 0 은 비쳐 보여 쓰지 않음)
        let mut near = [0u8; 512];
        let colors: usize = if m == M_G5 { 4 } else { 16 };
        if m != M_G7 {
            let first = usize::from(self.reg[8] & 0x20 == 0);
            for (i, n) in near.iter_mut().enumerate() {
                let level = |v: usize| (v as i32 & 7) * 255 / 7;
                let c = [level(i >> 6), level(i >> 3), level(i)];
                let far = |p: &[u8; 3]| {
                    let d = |k: usize| i32::from(p[k]) - c[k];
                    3 * d(0) * d(0) + 4 * d(1) * d(1) + 2 * d(2) * d(2)
                };
                *n = (first..colors).min_by_key(|&k| far(&self.palette[k])).unwrap_or(0) as u8;
            }
        }
        let yjk = m == M_G7 && self.v9958 && self.reg[25] & 0x08 != 0;
        let yae = yjk && self.reg[25] & 0x10 != 0;
        for field in 0..fields {
            let base = if two { (page & !step) | (field as u32 * step) } else { page };
            for y in 0..lines {
                let sy = (y * fields + field) * sh / (lines * fields);
                let line = &src[sy * sw..(sy + 1) * sw];
                let at = base + y as u32 * stride;
                let rgb = |x: usize, width: usize| {
                    let v = line[x * sw / width];
                    [(v >> 16 & 255) as i32, (v >> 8 & 255) as i32, (v & 255) as i32]
                };
                let num = |x: usize, width: usize| {
                    let c = rgb(x, width);
                    near[(c[0] >> 5 << 6 | c[1] >> 5 << 3 | c[2] >> 5) as usize]
                };
                match m {
                    M_G4 => {
                        for x in 0..128usize {
                            let b = num(2 * x, 256) << 4 | num(2 * x + 1, 256);
                            self.vw(at + x as u32, b);
                        }
                    }
                    M_G5 => {
                        for x in 0..128usize {
                            let b = (0..4).fold(0u8, |b, k| b << 2 | num(4 * x + k, 512));
                            self.vw(at + x as u32, b);
                        }
                    }
                    M_G6 => {
                        for x in 0..256usize {
                            let b = num(2 * x, 512) << 4 | num(2 * x + 1, 512);
                            self.vw(at + x as u32, b);
                        }
                    }
                    _ if yjk => {
                        // 넉 점이 색(J·K) 하나를 같이 쓴다: R = Y+J, G = Y+K, B = (5Y−2J−K)/4
                        for x in (0..256usize).step_by(4) {
                            let (mut ys, mut j, mut k) = ([0i32; 4], 0, 0);
                            for (i, out) in ys.iter_mut().enumerate() {
                                let [r, g, b] = rgb(x + i, 256).map(|v| v >> 3);
                                *out = ((4 * b + 2 * r + g + 4) / 8).min(31);
                                j += r - *out;
                                k += g - *out;
                            }
                            let (j, k) = ((j / 4).clamp(-32, 31) & 63, (k / 4).clamp(-32, 31) & 63);
                            let low = [k & 7, k >> 3, j & 7, j >> 3];
                            for i in 0..4 {
                                // SCREEN 10·11: 비트 3 은 팔레트 점 표시라 0 으로
                                let top = if yae { ys[i] >> 1 << 4 } else { ys[i] << 3 };
                                self.vw(at + (x + i) as u32, (top | low[i]) as u8);
                            }
                        }
                    }
                    _ => {
                        for x in 0..256usize {
                            let [r, g, b] = rgb(x, 256);
                            self.vw(at + x as u32, (g >> 5 << 5 | r >> 5 << 2 | b >> 6) as u8);
                        }
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------ 그리기
    #[inline]
    fn col0b(&self, bd: u8, c: u8) -> u8 {
        if c != 0 {
            c
        } else if self.v9938 && self.reg[8] & 0x20 != 0 {
            0
        } else {
            bd
        }
    }

    /// 스프라이트 (9.0.23 `render_sprites`, 256 폭 좌표). `line` = 256 폭 색 번호, `g7` = SCREEN 8 색으로
    /// 스프라이트 충돌: S#0 비트 5 를 세우고, V99x8 은 처음 겹친 좌표를 S#3~S#6 에 남김 (X = 점 + 12, Y = 화면 줄 + 8)
    fn collide(&mut self, x: u32, y: usize) {
        if self.stat[0] & 0x20 != 0 {
            return;
        }
        self.stat[0] |= 0x20;
        if self.v9938 {
            let [x0, x1, ..] = (x + 12).to_le_bytes();
            let [y0, y1, ..] = (y as u32 + 8).to_le_bytes();
            self.stat[3..7].copy_from_slice(&[x0, x1, y0, y1]);
        }
    }

    fn render_sprites(&mut self, y: usize, line: &mut [u8; 256], mode2: bool, g7: bool) {
        if self.v9968 && self.reg[20] & 8 != 0 {
            return; // SP3: 스프라이트 모드 3 이 따로 그림 (render_into 끝)
        }
        let g7 = g7 && !self.epal(); // 확장 팔레트면 SCREEN 8 스프라이트도 팔레트 번호(0~15) 그대로
        let big = self.reg[1] & 0x02 != 0;
        let mag = u32::from(self.reg[1] & 0x01);
        let size = (if big { 16 } else { 8 }) << mag;
        let mut spg = u32::from(self.reg[6]) << 11;
        let sat = if !self.v9938 {
            spg &= 0x3800;
            u32::from(self.reg[5] & 0x7F) << 7
        } else if mode2 {
            (u32::from(self.reg[11] & if self.evr() { 7 } else { 3 }) << 15) | (u32::from(self.reg[5] & 0xFC) << 7)
        } else {
            (u32::from(self.reg[11] & if self.evr() { 7 } else { 3 }) << 15) | (u32::from(self.reg[5]) << 7)
        };
        if self.v9938 && self.reg[8] & 0x02 != 0 {
            return; // SPD
        }
        let sct = sat.wrapping_sub(512);
        // S16 (R#20 비트 7): 한 줄 16 개
        let max_per_line = if self.v9968 && self.reg[20] & 0x80 != 0 {
            16
        } else if mode2 {
            8
        } else {
            4
        };
        let end_y = if mode2 { 216 } else { 208 };
        // SVNS (R#20 비트 1): 스프라이트가 세로 스크롤을 따라가지 않음
        let scroll = if self.v9968 && self.reg[20] & 0x02 != 0 { 0 } else { u32::from(self.reg[23]) };
        let sy_line = if self.v9938 { (y as u32 + scroll) & 0xFF } else { y as u32 };
        let mut list = [0u32; 32];
        let mut n = 0usize;
        let mut over = false;
        for i in 0..32u32 {
            let sy = u32::from(self.vr(sat + i * 4));
            if sy == end_y {
                break;
            }
            let row = sy_line.wrapping_sub(sy + 1) & 0xFF;
            if row >= size {
                continue;
            }
            if n >= max_per_line && !over {
                if self.stat[0] & 0x40 == 0 {
                    self.stat[0] = (self.stat[0] & 0xE0) | 0x40 | i.to_le_bytes()[0];
                }
                over = true;
                if !self.spr_nolimit {
                    break;
                }
            }
            list[n] = i;
            n += 1;
        }
        if !over && self.stat[0] & 0x40 == 0 {
            self.stat[0] = (self.stat[0] & 0xE0) | if n > 0 { list[n - 1].to_le_bytes()[0] } else { 0 };
        }
        if n == 0 {
            return;
        }
        let mut hide = [0u8; 256];
        let line: &mut [u8; 256] = if self.spr_hide { &mut hide } else { line };
        let mut occupied = [false; 256];
        // 충돌을 따지는 점: CC·IC 스프라이트는 빠지고, V99x8 은 TP=0 이면 색 0 도 빠짐 (MSX1 은 색 0 도 충돌)
        let mut solid = [false; 256];
        let mut hit_x = 256usize; // 이 줄에서 겹친 점 가운데 가장 왼쪽
        let mut shown = [false; 256];
        let mut chainvis = [false; 256];
        let mut acc = [0u8; 256];
        let tp = self.v9938 && self.reg[8] & 0x20 != 0;
        let paint = |c: u8| if g7 { G7SPR[usize::from(c & 15)] } else { c };
        for &i in &list[..n] {
            let sy = u32::from(self.vr(sat + i * 4));
            let mut x = i32::from(self.vr(sat + i * 4 + 1));
            let mut pat = u32::from(self.vr(sat + i * 4 + 2));
            let row = (sy_line.wrapping_sub(sy + 1) & 0xFF) >> mag;
            let attr = if mode2 { self.vr(sct.wrapping_add(i * 16 + row)) } else { self.vr(sat + i * 4 + 3) };
            let cc = mode2 && attr & 0x40 != 0;
            let ic = mode2 && attr & 0x20 != 0;
            let col = attr & 0x0F;
            let seen = self.spr_mask >> i & 1 == 0;
            if attr & 0x80 != 0 {
                x -= 32;
            }
            if big {
                pat &= 0xFC;
            }
            let pa = spg + pat * 8 + row;
            let mut bits = u16::from(self.vr(pa)) << 8;
            if big {
                bits |= u16::from(self.vr(pa + 16));
            }
            for px in 0..size {
                if bits & (0x8000 >> (px >> mag)) == 0 {
                    continue;
                }
                let sx = x + px as i32;
                if !(0..=255).contains(&sx) {
                    continue;
                }
                let sx = sx as usize;
                if !cc {
                    if !ic && (col != 0 || tp || !self.v9938) {
                        if solid[sx] {
                            hit_x = hit_x.min(sx);
                        }
                        solid[sx] = true;
                    }
                    occupied[sx] = true;
                    acc[sx] = col;
                    chainvis[sx] = seen && !shown[sx];
                    if chainvis[sx] && (col != 0 || tp) {
                        shown[sx] = true;
                        line[sx] = paint(col);
                    }
                } else if occupied[sx] {
                    // 앞 번호 스프라이트와 겹침: 색 OR (MSX2 스프라이트 색 합치기)
                    acc[sx] |= col;
                    if seen && chainvis[sx] && (acc[sx] != 0 || tp) {
                        shown[sx] = true;
                        line[sx] = paint(acc[sx]);
                    }
                } else if seen && !shown[sx] && (col != 0 || tp) {
                    shown[sx] = true;
                    chainvis[sx] = true;
                    acc[sx] = col;
                    line[sx] = paint(col);
                }
            }
        }
        if hit_x < 256 {
            self.collide(hit_x as u32, y);
        }
    }

    /// V9958 가로 스크롤 (R#26 8점 단위, R#27 1점 단위), MSK 면 왼쪽 8점을 테두리로 (9.0.23 `hscroll`)
    fn hscroll(&self, line: &mut [u8], border: u8) {
        if !self.v9958 {
            return;
        }
        let w = line.len();
        let mut sc = ((usize::from(self.hs26 & 0x3F) * 8).wrapping_sub(usize::from(self.hs27 & 7))) & 255;
        if w == 512 {
            sc *= 2;
        }
        if sc != 0 {
            line.rotate_left(sc % w);
        }
        if self.hs25 & 0x02 != 0 {
            line[..if w == 512 { 16 } else { 8 }].fill(border);
        }
    }

    fn sp2_on(&self) -> bool {
        self.v9958 && self.hs25 & 0x01 != 0 && self.reg[2] & 0x20 != 0
    }

    /// SP2: 두 페이지 폭 가로 스크롤 (9.0.23 `hscroll_sp2`)
    fn hscroll_sp2(&self, line: &mut [u8], other: &[u8], line_is_odd: bool, border: u8) {
        let w = line.len();
        let mut t = [0u8; 1024];
        let (left, right): (&[u8], &[u8]) = if line_is_odd { (other, line) } else { (line, other) };
        t[..w].copy_from_slice(&left[..w]);
        t[w..2 * w].copy_from_slice(&right[..w]);
        let mut sc = ((usize::from(self.hs26 & 0x3F) * 8).wrapping_sub(usize::from(self.hs27 & 7))) & 511;
        if w == 512 {
            sc *= 2;
        }
        for (x, o) in line.iter_mut().enumerate() {
            *o = t[(x + sc) % (2 * w)];
        }
        if self.hs25 & 0x02 != 0 {
            line[..if w == 512 { 16 } else { 8 }].fill(border);
        }
    }

    /// VRAM 연속 바이트 `out.len()` 개 = `vr(base + i)` (P6 — 주소가 가림에 걸려 돌지 않고 아래 128 KiB 안이면 한 번에 복사)
    #[inline]
    fn vrow(&self, base: u32, out: &mut [u8]) {
        let m = self.vram_mask;
        let s = base & m;
        let len = u32::try_from(out.len()).unwrap_or(u32::MAX);
        if m.wrapping_add(1).is_power_of_two()
            && len > 0
            && s.checked_add(len - 1).is_some_and(|e| e <= m)
            && let Some(src) = self.vram.get(ix(s)..ix(s) + out.len())
        {
            out.copy_from_slice(src);
            return;
        }
        for (i, o) in out.iter_mut().enumerate() {
            *o = self.vr(base.wrapping_add(i as u32));
        }
    }

    /// 4비트 점 펼치기 (9.0.23 `c_nib16`): VRAM `base` 부터 `n` 바이트 → 2n 점
    /// 색표 `cm` 은 늘 [`Self::colmap16`] (칸 0 만 바뀌고 나머지는 번호 그대로) — 그래서 표를 찾지 않고 "0 이면 cm[0]" 으로 고른다
    /// (P6 — 갈래 없는 바이트 연산이라 컴파일러가 SIMD 로 펼침, 값은 표 찾기와 같음)
    fn nib16(&self, o: &mut [u8], base: u32, n: usize, cm: &[u8; 16]) {
        let s = ix(base & self.vram_mask);
        let src = &self.vram[s..s + n];
        if cm.iter().enumerate().skip(1).all(|(i, &c)| usize::from(c) == i) {
            let c0 = cm[0];
            let pick = |v: u8| if v == 0 { c0 } else { v };
            for (p, &b) in o.as_chunks_mut::<2>().0.iter_mut().zip(src) {
                *p = [pick(b >> 4), pick(b & 15)];
            }
            return;
        }
        for (p, &b) in o.as_chunks_mut::<2>().0.iter_mut().zip(src) {
            *p = [cm[usize::from(b >> 4)], cm[usize::from(b & 15)]];
        }
    }

    /// 9.0.23 `render_into0`: 줄 하나 그리기 → `out`, 돌려줌 = 줄 표시 종류(`line_direct`)
    /// 한 줄 그리기 + 스프라이트 모드 3 (9.0.23 `render_into`: `render_into0` 뒤에 SP3 를 얹음). 돌려주는 값 = 줄 종류(`line_direct`)
    fn render_into(&mut self, y: usize, out: &mut Line) -> u8 {
        let mut d = self.render_into0(y, out);
        if self.v9968 && self.reg[20] & 8 != 0 && self.reg[1] & 0x40 != 0 && y < self.lines as usize {
            let m = self.mode();
            if m == M_TEXT1 || m == M_TEXT2 {
                return d;
            }
            if d >= 2 {
                self.spr_ov[y * 256..(y + 1) * 256].fill(0xFF);
            }
            self.render_sprites3(y, out, &mut d, m == M_G5 || m == M_G6);
        }
        d
    }

    /// 스프라이트 모드 3 (R#20 비트 3, 확장 팔레트 필요) — V9968 의 동작 설명 기준 (9.0.23 8.0.73).
    /// 속성표 64개 × 8바이트 (R#11·R#5 로 정한 512바이트 구역):
    ///  +0 Y 하위 · +1 비트0~1 Y 상위 비트6~7 크기(16<<n 줄) · +2 세로 배율(0=256) · +3 비트0~3 팔레트 묶음, 4 세로 뒤집기·5 가로 뒤집기·6~7 투명도
    ///  +4 X 하위 · +5 비트0~1 X 상위 비트4~6 패턴 묶음 · +6 가로 배율(0=256) · +7 비트0~3 패턴 X(16점 단위) 비트4~7 패턴 Y(16줄 단위)
    /// 패턴은 256×256 점 4비트 그림 (R#6<<11 부터 줄당 128바이트, 끼워 넣지 않음). 색 0 = 투명, 색 = pal256[(묶음<<4)|색].
    /// 한 줄 16개까지 (17번째는 상태 S#0 의 5번째 스프라이트 표시), 앞 번호가 위. 투명도 0/25/50/75% 는 바탕색과 섞음
    #[allow(clippy::too_many_lines)]
    fn render_sprites3(&mut self, y: usize, out: &mut Line, dflag: &mut u8, _w512: bool) {
        #[derive(Clone, Copy, Default)]
        struct Vis {
            x: i32,
            mgx: i32,
            pat: u64,
            ps: u8,
            tp: u8,
            id: u8,
        }
        if self.reg[8] & 0x02 != 0 {
            return; // SPD
        }
        let sat = ((u32::from(self.reg[11] & 7) << 15) | (u32::from(self.reg[5]) << 7)) & 0x3FE00;
        let spg = u32::from(self.reg[6]) << 11;
        let line = y as i32 + if self.reg[20] & 0x02 != 0 { 0 } else { i32::from(self.reg[23]) };
        let sps = self.reg[25] & 0x80 != 0;
        let maxvis = 16usize;
        let mut nvis = 0usize;
        let mut fifth: i32 = -1;
        let mut spr: i32 = if sps { i32::from(self.sps_top & 63) } else { 0 };
        let mut vis = [Vis::default(); 64];
        'outer: for _ in 0..64 {
            'body: {
                let a = sat.wrapping_add(spr as u32 * 8);
                let mut sy = i32::from(self.vr(a)) | (i32::from(self.vr(a + 1) & 3) << 8);
                if sy & 0x200 != 0 {
                    sy -= 0x400;
                }
                if sy == 216 && !sps {
                    break 'outer;
                }
                let mut mgy = i32::from(self.vr(a + 2));
                if mgy == 0 {
                    mgy = 256;
                }
                let mut sl = line - sy;
                if sl < 0 || sl >= mgy {
                    break 'body;
                }
                if nvis == maxvis {
                    if fifth < 0 {
                        fifth = spr;
                    }
                    if !self.spr_nolimit {
                        break 'body;
                    }
                }
                if nvis >= 64 {
                    break 'body;
                }
                let mut x = i32::from(self.vr(a + 4)) | (i32::from(self.vr(a + 5) & 3) << 8);
                if x & 0x200 != 0 {
                    x -= 0x400;
                }
                let mut mgx = i32::from(self.vr(a + 6));
                if mgx == 0 {
                    mgx = 256;
                }
                let sz = u32::from(self.vr(a + 1) >> 6) & 3;
                let pts = u32::from(self.vr(a + 5) >> 4) & 7;
                let (px, py) = (u32::from(self.vr(a + 7) & 15), u32::from(self.vr(a + 7) >> 4) & 15);
                let at = self.vr(a + 3);
                if at & 0x20 != 0 {
                    sl = mgy - sl - 1; // 세로 뒤집기
                }
                let src_y = (16u32 << sz) * (sl as u32) / (mgy as u32);
                let row = ((pts << 8) | (py << 4)) + src_y;
                let off = spg.wrapping_add((row << 7) | (px << 3)) & 0x3FFFF;
                let mut pat: u64 = 0;
                if at & 0x10 != 0 {
                    // 가로 뒤집기: 바이트 순서·낱 4비트 뒤바꿈
                    for i in 0..8u32 {
                        let b = self.vr(off + i);
                        pat |= u64::from(b.rotate_right(4)) << (8 * i);
                    }
                } else {
                    for i in 0..8u32 {
                        pat |= u64::from(self.vr(off + i)) << (56 - 8 * i);
                    }
                }
                vis[nvis] = Vis { x, mgx, pat, ps: at & 15, tp: (at >> 6) & 3, id: spr.to_le_bytes()[0] };
                nvis += 1;
            }
            spr = if sps { (spr + 19) & 63 } else { spr + 1 };
        }
        // 상태 S#0: 17번째 스프라이트 / 마지막으로 본 번호
        {
            let mut st = self.stat[0];
            if fifth >= 0 && st & 0xC0 == 0 {
                st = 0x40 | (st & 0x20) | (fifth as u8 & 0x1F);
            }
            if st & 0x40 == 0 {
                st = (st & 0x20) | ((if spr < 63 { spr } else { 63 }) as u8 & 0x1F);
            }
            self.stat[0] = st;
        }
        if nvis == 0 {
            return;
        }
        let count = nvis.min(maxvis);
        // 충돌: 색이 있는 점끼리 겹침
        if self.stat[0] & 0x20 == 0 {
            let mut col = [0u8; 256];
            let mut i = 0;
            while i < count && self.stat[0] & 0x20 == 0 {
                let (mut dx, mut wd, mut ox) = (vis[i].x, vis[i].mgx, 0i32);
                i += 1;
                let v = vis[i - 1];
                if dx >= 256 || dx + wd <= 0 {
                    continue;
                }
                if dx < 0 {
                    wd += dx;
                    ox += dx;
                    dx = 0;
                }
                while ox < wd {
                    let mut pxn = ox * 16 / v.mgx;
                    if ox < 0 {
                        pxn = 0;
                    }
                    let pxx = (v.pat >> (60 - pxn * 4)) & 15;
                    if pxx != 0 {
                        if col[dx as usize] != 0 {
                            self.collide(dx.cast_unsigned(), y);
                            break;
                        }
                        col[dx as usize] = 1;
                    }
                    dx += 1;
                    if dx >= 256 {
                        break;
                    }
                    ox += 1;
                }
            }
        }
        if self.spr_hide || !self.epal() {
            return; // 그림은 확장 팔레트가 있을 때만 (팔레트 번호 0~255)
        }
        // 그리기: 앞 번호가 위, 색이 있는 점 하나가 그려지면 뒤 스프라이트는 그 점에 못 그림
        let mut prio = [0u8; 256];
        let use_ov = *dflag >= 2; // YJK 줄은 스프라이트를 따로 둠
        let mut drew = false;
        for v in &vis[..count] {
            if v.pat == 0 || (v.id < 32 && self.spr_mask >> v.id & 1 != 0) {
                continue;
            }
            let (mut sx, mut dx, mut nx) = (0i32, v.x, v.mgx);
            if dx < 0 {
                sx = -dx;
                nx -= sx;
                dx = 0;
            }
            if nx <= 0 {
                continue;
            }
            if dx + nx > 256 {
                nx = 256 - dx;
            }
            if nx <= 0 {
                continue;
            }
            while nx > 0 {
                if prio[dx as usize] == 0 {
                    let c = ((v.pat >> (60 - (16 * sx / v.mgx) * 4)) & 15) as usize;
                    if c != 0 {
                        let mut idx = (usize::from(v.ps) << 4) | c;
                        prio[dx as usize] = 1;
                        if use_ov {
                            if idx != 0xFF {
                                self.spr_ov[y * 256 + dx as usize] = idx as u8;
                                drew = true;
                            }
                        } else {
                            if !drew && *dflag == 0 {
                                *dflag = 1; // 팔레트 줄 → pal256 번호 줄 (0~15 는 같은 색)
                            }
                            drew = true;
                            if v.tp != 0 {
                                // 투명도: 5비트 값으로 섞은 뒤 가장 가까운 팔레트 칸
                                let dsti = usize::from(out[dx as usize * 2]);
                                let (s, d) = (self.pal256[idx], self.pal256[dsti]);
                                let mut rc = [0i32; 3];
                                for k in 0..3 {
                                    let (ss, mut dd) = (i32::from(s[k] >> 3), i32::from(d[k] >> 3));
                                    dd = match v.tp {
                                        1 => (ss * 3 + dd) >> 2,
                                        2 => (ss + dd) >> 1,
                                        _ => (dd * 3 + ss) >> 2,
                                    };
                                    rc[k] = (dd << 3) | (dd >> 2);
                                }
                                let (mut best, mut bd2) = (0usize, 1i32 << 30);
                                for (e, pe) in self.pal256.iter().enumerate() {
                                    let (a0, a1, a2) = (i32::from(pe[0]) - rc[0], i32::from(pe[1]) - rc[1], i32::from(pe[2]) - rc[2]);
                                    let dd2 = a0 * a0 + a1 * a1 + a2 * a2;
                                    if dd2 < bd2 {
                                        bd2 = dd2;
                                        best = e;
                                    }
                                }
                                idx = best;
                            }
                            out[dx as usize * 2] = idx as u8;
                            out[dx as usize * 2 + 1] = idx as u8;
                        }
                    }
                }
                nx -= 1;
                dx += 1;
                sx += 1;
            }
        }
    }

    fn render_into0(&mut self, y: usize, out: &mut Line) -> u8 {
        let mut l = [0u8; 256];
        let bd = self.backdrop();
        let m = self.mode();
        if self.reg[1] & 0x40 == 0 || y >= self.lines as usize {
            // 표시 꺼짐 또는 192줄 모드의 아래쪽
            if m == M_G7 && self.v9938 {
                out.fill(self.reg[7]);
                return 1;
            }
            out.fill(bd);
            return 0;
        }
        let sy = if self.v9938 { (y as u32 + u32::from(self.reg[23])) & 0xFF } else { y as u32 };
        let row = sy >> 3;
        let yy = sy & 7;
        let r = &self.reg;
        let name_base = |mask_tms: u8| if self.v9938 { (u32::from(r[2]) << 10) & 0x1FC00 } else { u32::from(r[2] & mask_tms) << 10 };
        match m {
            M_TEXT1 | M_TEXT2 => {
                let w80 = m == M_TEXT2;
                let fg = self.col0b(bd, r[7] >> 4);
                let bg = self.col0b(bd, r[7] & 0x0F);
                let pg = if self.v9938 { (u32::from(r[4]) << 11) & 0x1F800 } else { u32::from(r[4] & 7) << 11 };
                let nt = if self.v9938 {
                    if w80 { u32::from(r[2] & 0xFC) << 10 } else { u32::from(r[2]) << 10 }
                } else {
                    u32::from(r[2] & 0x0F) << 10
                };
                let tr = y as u32 >> 3; // 글자 모드는 화면 줄 기준
                let yy = y as u32 & 7;
                let rows = if self.lines == 212 { 26 } else { 24 };
                if tr >= rows {
                    out.fill(bg);
                    return 0;
                }
                if !w80 {
                    l.fill(bg);
                    let mut names = [0u8; 40];
                    self.vrow(nt + tr * 40, &mut names); // 이름표 한 줄을 한 번에 (P6)
                    for c in 0..40u32 {
                        let p = self.vr(pg + u32::from(names[ix(c)]) * 8 + yy);
                        glyph6(&mut l[ix(8 + c * 6)..], p, fg, bg);
                    }
                    put256(out, &l);
                } else {
                    let ct = (u32::from(r[10]) << 14) | (u32::from(r[3] & 0xF8) << 6);
                    let bfg = self.col0b(bd, r[12] >> 4);
                    let bbg = self.col0b(bd, r[12] & 0x0F);
                    let on = i32::from(r[13] >> 4);
                    let off = i32::from(r[13] & 15);
                    let per = (on + off) * 10;
                    let blink_on = per != 0 && (self.frame % per) < on * 10;
                    out.fill(bg);
                    let mut names = [0u8; 80];
                    self.vrow(nt + tr * 80, &mut names); // 이름표·깜박임 속성 한 줄을 한 번에 (P6)
                    let mut blink = [0u8; 10];
                    self.vrow(ct + tr * 10, &mut blink);
                    for c in 0..80u32 {
                        let p = self.vr(pg + u32::from(names[ix(c)]) * 8 + yy);
                        let battr = (blink[ix(c >> 3)] >> (7 - (c & 7))) & 1;
                        let (f, b) = if battr != 0 && blink_on { (bfg, bbg) } else { (fg, bg) };
                        glyph6(&mut out[ix(16 + c * 6)..], p, f, b);
                    }
                }
                0 // 글자 모드에는 스프라이트 없음
            }
            M_MC => {
                let nt = name_base(0x0F);
                let pg = if self.v9938 { (u32::from(r[4]) << 11) & 0x1F800 } else { u32::from(r[4] & 7) << 11 };
                let mut names = [0u8; 32];
                self.vrow(nt + row * 32, &mut names); // 이름표 한 줄 32 바이트를 한 번에 (P6)
                for c in 0..32u32 {
                    let cb = self.vr(pg + u32::from(names[ix(c)]) * 8 + ((row & 3) << 1) + ((sy >> 2) & 1));
                    let i = ix(c * 8);
                    l[i..i + 4].fill(self.col0b(bd, cb >> 4));
                    l[i + 4..i + 8].fill(self.col0b(bd, cb & 15));
                }
                self.hscroll(&mut l, bd);
                self.render_sprites(y, &mut l, false, false);
                put256(out, &l);
                0
            }
            M_G1 => {
                let nt = name_base(0x0F);
                let pg = if self.v9938 { (u32::from(r[4]) << 11) & 0x1F800 } else { u32::from(r[4] & 7) << 11 };
                let ct = if self.v9938 { (u32::from(r[10]) << 14) | (u32::from(r[3]) << 6) } else { u32::from(r[3]) << 6 };
                let mut names = [0u8; 32];
                self.vrow(nt + row * 32, &mut names); // 이름표 한 줄 32 바이트를 한 번에 (P6)
                for c in 0..32u32 {
                    let name = u32::from(names[ix(c)]);
                    let cb = self.vr(ct + (name >> 3));
                    let gp = self.vr(pg + name * 8 + yy);
                    glyph8(&mut l, ix(c), gp, self.col0b(bd, cb >> 4), self.col0b(bd, cb & 15));
                }
                self.hscroll(&mut l, bd);
                self.render_sprites(y, &mut l, false, false);
                put256(out, &l);
                0
            }
            M_G2 | M_G3 => {
                let nt = name_base(0x0F);
                let pg = if self.v9938 { u32::from(r[4] & 0x3C) << 11 } else { u32::from(r[4] & 0x04) << 11 };
                let ct = if self.v9938 { (u32::from(r[10]) << 14) | (u32::from(r[3] & 0x80) << 6) } else { u32::from(r[3] & 0x80) << 6 };
                let pmask = (u32::from(r[4] & 3) << 8) | 0xFF;
                let cmask = (u32::from(r[3] & 0x7F) << 3) | 7;
                let third = (sy >> 6) << 8;
                let mut names = [0u8; 32];
                self.vrow(nt + row * 32, &mut names); // 이름표 한 줄 32 바이트를 한 번에 (P6)
                for c in 0..32u32 {
                    let ch = u32::from(names[ix(c)]) + third;
                    let cb = self.vr(ct + ((ch & cmask) << 3) + yy);
                    let gp = self.vr(pg + ((ch & pmask) << 3) + yy);
                    glyph8(&mut l, ix(c), gp, self.col0b(bd, cb >> 4), self.col0b(bd, cb & 15));
                }
                self.hscroll(&mut l, bd);
                self.render_sprites(y, &mut l, m == M_G3, false);
                put256(out, &l);
                0
            }
            M_G4 => {
                // 256 × 212, 4비트
                let base = (u32::from(r[2] & 0x60) << 10) + sy * 128;
                let cm = self.colmap16(bd);
                self.nib16(&mut l, base, 128, &cm);
                if self.sp2_on() {
                    let mut o = [0u8; 256];
                    for x in 0..128u32 {
                        let b = self.vr((base ^ 0x8000) + x);
                        o[2 * ix(x)] = self.col0b(bd, b >> 4);
                        o[2 * ix(x) + 1] = self.col0b(bd, b & 15);
                    }
                    self.hscroll_sp2(&mut l, &o, base & 0x8000 != 0, bd);
                } else {
                    self.hscroll(&mut l, bd);
                }
                self.render_sprites(y, &mut l, true, false);
                put256(out, &l);
                0
            }
            M_G5 => {
                // 512 × 212, 2비트
                let base = (u32::from(r[2] & 0x60) << 10) + sy * 128;
                let cm4 = [self.col0b(bd, 0), self.col0b(bd, 1), self.col0b(bd, 2), self.col0b(bd, 3)];
                let s = ix(base & self.vram_mask);
                // 네 점 묶음으로 씀 (P6 — col0b 는 0 이 아닌 색을 그대로 두므로 cm4 = [c0, 1, 2, 3]: "0 이면 c0" 으로 갈래 없이, 값은 같음)
                let c0 = cm4[0];
                let pick = |v: u8| if v == 0 { c0 } else { v };
                for (q, &b) in out.as_chunks_mut::<4>().0.iter_mut().zip(&self.vram[s..s + 128]) {
                    *q = [pick(b >> 6), pick((b >> 4) & 3), pick((b >> 2) & 3), pick(b & 3)];
                }
                if self.sp2_on() {
                    let mut o = [0u8; 512];
                    for x in 0..128u32 {
                        let b = self.vr((base ^ 0x8000) + x);
                        for k in 0..4 {
                            o[4 * ix(x) + k] =self.col0b(bd, (b >> (6 - 2 * k)) & 3);
                        }
                    }
                    self.hscroll_sp2(out, &o, base & 0x8000 != 0, bd);
                } else {
                    self.hscroll(out, bd);
                }
                l.fill(0xFF);
                self.render_sprites(y, &mut l, true, false);
                // 스프라이트 점 하나 = 화면 점 둘: 왼쪽 = 색의 위 2비트, 오른쪽 = 아래 2비트 (V9938 규칙)
                for x in 0..256 {
                    if l[x] != 0xFF {
                        out[2 * x] = self.col0b(bd, (l[x] >> 2) & 3);
                        out[2 * x + 1] = self.col0b(bd, l[x] & 3);
                    }
                }
                0
            }
            M_G6 => {
                // 512 × 212, 4비트
                let base = (u32::from(r[2] & 0x20) << 11) + sy * 256;
                let cm = self.colmap16(bd);
                self.nib16(out, base, 256, &cm);
                if self.sp2_on() {
                    let mut o = [0u8; 512];
                    for x in 0..256u32 {
                        let b = self.vr((base ^ 0x10000) + x);
                        o[2 * ix(x)] = self.col0b(bd, b >> 4);
                        o[2 * ix(x) + 1] = self.col0b(bd, b & 15);
                    }
                    self.hscroll_sp2(out, &o, base & 0x10000 != 0, bd);
                } else {
                    self.hscroll(out, bd);
                }
                l.fill(0xFF);
                self.render_sprites(y, &mut l, true, false);
                for x in 0..256 {
                    if l[x] != 0xFF {
                        out[2 * x] = l[x];
                        out[2 * x + 1] = l[x];
                    }
                }
                0
            }
            M_G7 => {
                // 256 × 212, 직접색 (V9958 YJK)
                let base = (u32::from(r[2] & 0x20) << 11) + sy * 256;
                let yjk = self.v9958 && r[25] & 0x08 != 0;
                let dflag = if yjk { if r[25] & 0x10 != 0 { 3 } else { 2 } } else { 1 };
                self.vrow(base, &mut l);
                let border = r[7];
                if self.sp2_on() {
                    let mut o = [0u8; 256];
                    self.vrow(base ^ 0x10000, &mut o);
                    self.hscroll_sp2(&mut l, &o, base & 0x10000 != 0, border);
                } else {
                    self.hscroll(&mut l, border);
                }
                let mut spr = [0xFFu8; 256];
                self.render_sprites(y, &mut spr, true, true);
                if yjk {
                    self.spr_ov[y * 256..(y + 1) * 256].copy_from_slice(&spr); // YJK: 원래 바이트는 그대로, 스프라이트는 따로
                } else {
                    for x in 0..256 {
                        if spr[x] != 0xFF {
                            l[x] = spr[x];
                        }
                    }
                }
                put256(out, &l);
                dflag
            }
            _ => {
                out.fill(bd);
                0
            }
        }
    }

    fn colmap16(&self, bd: u8) -> [u8; 16] {
        let mut m: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        m[0] = self.col0b(bd, 0);
        m
    }

    /// 줄 하나 그리기 (9.0.23 `vdp_render_line`). `y` < [`VDP_H`].
    pub fn render_line(&mut self, y: usize) {
        if y >= VDP_H {
            return;
        }
        if y == 0 {
            self.pal_nsnap = 1;
            self.pal_cur = 0;
            self.pal_snap[0] = self.palette;
            self.pal_changed = false;
        } else if self.pal_changed {
            // 이 줄부터 새 팔레트
            if self.pal_nsnap < PAL_SNAPS {
                self.pal_cur = self.pal_nsnap;
                self.pal_nsnap += 1;
            } else {
                self.pal_cur = self.pal_nsnap - 1;
            }
            self.pal_snap[self.pal_cur] = self.palette;
            self.pal_changed = false;
        }
        self.line_pal[y] = self.pal_cur.to_le_bytes()[0];
        self.line_adj[y] = self.reg[18];
        self.line_bd[y] = self.backdrop();
        let m = self.mode();
        let eo = self.v9938 && self.reg[9] & 0x0C == 0x0C && (M_G4..=M_G7).contains(&m);
        self.line_eo[y] = u8::from(eo);
        let mut out = [0u8; VDP_W];
        if !eo {
            let de_cur = (self.reg[1] >> 6) & 1;
            if self.de_pos >= 0 && self.de_start != de_cur && m != M_G7 {
                // 줄 중간에 표시가 바뀜: 켜진 쪽만 그림 (꺼지면 보이는 왼쪽은 줄 시작 때 레지스터로)
                let r1 = self.reg[1];
                let old = de_cur == 0;
                let mut sv = [0u8; 48];
                if old {
                    sv.copy_from_slice(&self.reg[..48]);
                    self.reg[..48].copy_from_slice(&self.ml_reg);
                }
                self.reg[1] = r1 | 0x40;
                self.line_direct[y] = self.render_into(y, &mut out);
                if old {
                    self.reg[..48].copy_from_slice(&sv);
                }
                self.reg[1] = r1;
                let px = self.de_pos as usize * (VDP_W / 256);
                let bd = self.line_bd[y];
                if de_cur != 0 {
                    out[..px].fill(bd); // 꺼져 있다가 켜짐: 앞쪽은 테두리색
                } else {
                    out[px..].fill(bd); // 켜져 있다가 꺼짐: 뒤쪽
                }
                self.set_line(y, &out);
                return;
            }
            if self.ml_pos > 0 && self.ml_pos < 256 {
                // 줄 중간에 레지스터가 바뀜: 왼쪽 앞것, 오른쪽 뒤것
                let mut cur = [0u8; 48];
                cur.copy_from_slice(&self.reg[..48]);
                self.reg[..48].copy_from_slice(&self.ml_reg);
                let mut tmp = [0u8; VDP_W];
                let dold = self.render_into(y, &mut tmp);
                self.reg[..48].copy_from_slice(&cur);
                let dnew = self.render_into(y, &mut out);
                self.line_direct[y] = dnew;
                if dold == dnew {
                    let px = self.ml_pos as usize * (VDP_W / 256);
                    out[..px].copy_from_slice(&tmp[..px]);
                }
                self.set_line(y, &out);
                return;
            }
            self.line_direct[y] = self.render_into(y, &mut out);
            self.set_line(y, &out);
            return;
        }
        // 인터레이스 + 짝·홀 페이지: 짝수 필드 = 짝수 페이지, 홀수 필드 = R#2 가 가리키는 페이지
        let r2 = self.reg[2];
        self.reg[2] = r2 & !0x20;
        self.line_direct[y] = self.render_into(y, &mut out);
        self.set_line(y, &out);
        self.reg[2] = r2 | 0x20;
        self.line_direct_odd[y] = self.render_into(y, &mut out);
        self.fb_odd[y * VDP_W..(y + 1) * VDP_W].copy_from_slice(&out);
        self.reg[2] = r2;
    }

    // ------------------------------------------------------------ 명령 엔진
    /// 명령의 점 크기 모드: G4·G5·G6 그대로, 그 밖은 G7 처럼
    fn cmd_mode(&self) -> u8 {
        if self.fg4 {
            return M_G4; // FG4: 어떤 화면에서도 4비트 256폭 점으로 (9.0.23 8.0.72)
        }
        let m = self.mode();
        if matches!(m, M_G4 | M_G5 | M_G6) { m } else { M_G7 }
    }

    /// 실제 칩 주소 → 논리 주소 (끼워 넣은 배열일 때). FG4·LFMM 글꼴 주소는 실제 배치 기준이라 필요 (9.0.23 `pa2l`)
    #[inline]
    fn pa2l(&self, a: u32) -> u32 {
        if self.il { (a & !0x1FFFF) | ((a << 1) & 0x1FFFF) | ((a >> 16) & 1) } else { a }
    }

    #[inline]
    fn pix_addr(&self, m: u8, x: i32, y: i32) -> u32 {
        let a = self.pix_addr_l(m, x, y);
        if self.fg4 { self.pa2l(a) } else { a }
    }

    fn pix_addr_l(&self, m: u8, x: i32, y: i32) -> u32 {
        let e = self.evr(); // EVR: 세로 두 배 (G4·G5 2048줄, G6·G7 1024줄)
        (match m {
            M_G4 => (y & if e { 2047 } else { 1023 }) * 128 + ((x & 255) >> 1),
            M_G5 => (y & if e { 2047 } else { 1023 }) * 128 + ((x & 511) >> 2),
            M_G6 => (y & if e { 1023 } else { 511 }) * 256 + ((x & 511) >> 1),
            _ => (y & if e { 1023 } else { 511 }) * 256 + (x & 255),
        })
        .cast_unsigned()
    }

    fn pget(&self, m: u8, x: i32, y: i32) -> u8 {
        let b = self.vr(self.pix_addr(m, x, y));
        match m {
            M_G4 | M_G6 => {
                if x & 1 != 0 {
                    b & 15
                } else {
                    b >> 4
                }
            }
            M_G5 => (b >> (6 - 2 * (x & 3))) & 3,
            _ => b,
        }
    }

    fn pset(&mut self, m: u8, x: i32, y: i32, c: u8, op: u8) {
        let a = self.pix_addr(m, x, y);
        let b = self.vr(a);
        let (sh, mask, c) = match m {
            M_G4 | M_G6 => {
                let sh = if x & 1 != 0 { 0 } else { 4 };
                (sh, 15u8 << sh, c & 15)
            }
            M_G5 => {
                let sh = (6 - 2 * (x & 3)).to_le_bytes()[0];
                (sh, 3u8 << sh, c & 3)
            }
            _ => (0, 0xFF, c),
        };
        if op & 8 != 0 && c == 0 {
            return; // T 연산: 색 0 은 건너뜀
        }
        if op & 7 >= 5 {
            return; // 정의 안 된 연산
        }
        let d = (b & mask) >> sh;
        let r = match op & 7 {
            0 => c,
            1 => c & d,
            2 => c | d,
            3 => c ^ d,
            _ => !c,
        };
        self.vw(a, (b & !mask) | ((r << sh) & mask));
    }

    fn cmd_done(&mut self) {
        self.cmd = 0;
        self.stat[2] &= !0x01;
    }

    /// CPU → VRAM 전송 (HMMC F0h, LMMC B0h): R#44 에 쓸 때마다 한 점(바이트)
    fn cmd_cpu_byte(&mut self, val: u8) {
        let m = self.cmd_mode();
        if self.cmd == 0xF0 {
            self.vw(self.pix_addr(m, self.c_x, self.c_y), val);
            self.c_x += self.c_dx * ppb(m);
        } else {
            let op = self.reg[46] & 15;
            self.pset(m, self.c_x, self.c_y, val, op);
            self.c_x += self.c_dx;
        }
        self.c_left -= 1;
        if self.c_left <= 0 {
            self.c_left = self.c_nx;
            self.c_x = self.c_x0;
            self.c_y += self.c_dy;
            self.c_ny -= 1;
            if self.c_ny <= 0 {
                self.cmd_done();
            }
        }
    }

    /// VRAM → CPU (LMCM A0h): S#7 을 읽을 때마다 다음 점
    fn cmd_lmcm_next(&mut self) {
        let m = self.cmd_mode();
        self.c_left -= 1;
        if self.c_left <= 0 {
            self.c_left = self.c_nx;
            self.c_x = self.c_x0;
            self.c_y += self.c_dy;
            self.c_ny -= 1;
            if self.c_ny <= 0 {
                self.cmd_done();
                return;
            }
        } else {
            self.c_x += self.c_dx;
        }
        self.stat[7] = self.pget(m, self.c_x, self.c_y);
    }

    /// 줄 단위 명령 몸체 한 줄 (9.0.23 `job_row`)
    fn job_row(&mut self, j: i32) {
        let [m, _w, op, clr, sx, sy, dx, dy, dix, diy, bn, p] = self.job_p;
        let m = m as u8;
        let (op, clr) = (op as u8, clr as u8);
        match self.job_kind {
            0xC0 => {
                let bx = (dx & 511) / p;
                for i in 0..bn {
                    self.vw(self.pix_addr(m, (bx + i * dix) * p, dy + j * diy), clr);
                }
            }
            0xD0 => {
                for i in 0..bn {
                    let b = self.vr(self.pix_addr(m, sx + i * dix * p, sy + j * diy));
                    self.vw(self.pix_addr(m, dx + i * dix * p, dy + j * diy), b);
                }
            }
            0xE0 => {
                let mut x = dx;
                for _ in 0..bn {
                    let b = self.vr(self.pix_addr(m, x, sy + j * diy));
                    self.vw(self.pix_addr(m, x, dy + j * diy), b);
                    x += dix * p;
                }
            }
            0x80 => {
                for i in 0..bn {
                    self.pset(m, dx + i * dix, dy + j * diy, clr, op);
                }
            }
            0x90 => {
                for i in 0..bn {
                    let c = self.pget(m, sx + i * dix, sy + j * diy);
                    self.pset(m, dx + i * dix, dy + j * diy, c, op);
                }
            }
            _ => {}
        }
    }

    /// 진행 중인 줄 단위 명령을 `upto` 줄까지 실행 (9.0.23 `vdp_job_run`)
    pub fn job_run(&mut self, upto: i32) {
        if !self.job_active {
            return;
        }
        let upto = upto.min(self.job_tny);
        while self.job_done < upto {
            let j = self.job_done;
            self.job_done += 1;
            self.job_row(j);
        }
        if self.job_done >= self.job_tny {
            self.job_active = false;
            self.cmd_done();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn job_set(&mut self, kind: u8, m: u8, w: i32, op: u8, clr: u8, sx: i32, sy: i32, dx: i32, dy: i32, dix: i32, diy: i32, bn: i32, p: i32, tny: i32) {
        self.job_p = [i32::from(m), w, i32::from(op), i32::from(clr), sx, sy, dx, dy, dix, diy, bn, p];
        self.job_kind = kind;
        self.job_done = 0;
        self.job_tny = tny;
        self.job_active = true;
        self.job_t0 = 0;
        self.job_t1 = 0;
        if !self.progressive {
            self.job_run(tny);
        }
    }

    // ---- V9968 새 명령 (LRMM·LFMM·LFMC — 9.0.23 8.0.72, HRA! V9968 의 동작 설명 기준)
    /// LRMM (30h): 회전·확대·축소 복사. 목적지 한 점마다 원본 좌표(12.8 고정소수)를 (R#47~48, R#49~50) 만큼 옮기며 읽음.
    /// 줄이 끝나면 시작 좌표를 (-VY, +VX) 만큼 옮김 (XHR 이면 세로 해상도 2배: Y 는 <<9, 줄 이동은 2배)
    fn cmd_lrmm(&mut self, m: u8, w: i32, op: u8) {
        let ym = 2047;
        let (sx, sy, dx_, mut dy) = (self.r16(32) & 0xFFF, self.r16(34) & 0x1FFF, self.r16(36) & 0x1FF, self.r16(38) & 0x7FF);
        let (nx, ny) = (self.r16(40) & 0x7FF, self.r16(42) & ym);
        let arg = self.reg[45];
        let xhr = arg & 0x40 != 0;
        let dix = if arg & 4 != 0 { -1 } else { 1 };
        let diy = if arg & 8 != 0 { -1 } else { 1 };
        let vx = i32::from(i16::from_le_bytes([self.reg[47], self.reg[48]]));
        let vy = i32::from(i16::from_le_bytes([self.reg[49], self.reg[50]]));
        let wsx = i32::from(self.reg[51]) | (i32::from(self.reg[52] & 1) << 8);
        let wsy = i32::from(self.reg[53]) | (i32::from(self.reg[54] & 7) << 8);
        let wex = i32::from(self.reg[55]) | (i32::from(self.reg[56] & 1) << 8);
        let wey = i32::from(self.reg[57]) | (i32::from(self.reg[58] & 7) << 8);
        let tnx = span1_px(dx_, nx, w, dix);
        let ny0 = if ny != 0 { ny } else { 2048 };
        let tny = if diy < 0 && ny0 > dy + 1 { dy + 1 } else { ny0 };
        let mut sx0 = sext(sx, 12).wrapping_mul(256);
        let mut sy0 = sext(sy, 13).wrapping_mul(if xhr { 512 } else { 256 });
        let col = self.reg[44];
        for _ in 0..tny {
            let (mut ax, mut ay) = (sx0, sy0);
            let mut x = dx_;
            for _ in 0..tnx {
                let xx = ax / 256;
                let yy = if xhr { ay / 512 } else { ay / 256 };
                let src = if wsx <= xx && xx <= wex && wsy <= yy && yy <= wey { self.pget(m, xx, yy) } else { col };
                self.pset(m, x, dy, src, op);
                ax = ax.wrapping_add(vx);
                ay = ay.wrapping_add(vy);
                x += dix;
            }
            if xhr {
                sx0 = sx0.wrapping_sub(vy.wrapping_mul(2));
                sy0 = sy0.wrapping_add(vx.wrapping_mul(2));
            } else {
                sx0 = sx0.wrapping_sub(vy);
                sy0 = sy0.wrapping_add(vx);
            }
            dy += diy;
        }
    }

    /// LFMM (10h): VRAM 의 글꼴 비트(1바이트 = 가로 8점)를 그림. 원본 주소 = R#32·33(바이트)·R#34 하위 2비트 (실제 칩 주소)
    fn cmd_lfmm(&mut self, m: u8, w: i32, op: u8) {
        let (nx, ny) = (self.r16(40) & 0x1FF, self.r16(42) & 2047);
        let (mut dx, dy) = (self.r16(36) & 0x1FF, self.r16(38) & 0x7FF);
        let arg = self.reg[45];
        let tx = if arg & 4 != 0 { -1 } else { 1 };
        let ty = if arg & 8 != 0 { -1 } else { 1 };
        let mut asa = u32::from(self.reg[32]) | (u32::from(self.reg[33]) << 8) | (u32::from(self.reg[34] & 3) << 16);
        let mut tnx = span1_px(dx, nx * 8, w, tx);
        let rows = if ny != 0 { ny } else { 2048 };
        let (mut adx, mut ady, mut anx, mut any, mut fwc) = (dx, dy, tnx, rows, 0);
        let (mut src, bg) = (0u8, self.reg[12]);
        loop {
            if fwc <= 0 {
                let a = self.pa2l(asa & self.vram_mask);
                src = self.vr(a);
                asa = asa.wrapping_add(1);
                fwc = 8;
            }
            let c = if src & 0x80 != 0 { self.reg[44] } else { bg };
            self.pset(m, adx, ady, c, op);
            src <<= 1;
            fwc -= 1;
            adx += tx;
            anx -= 1;
            if anx == 0 || fwc == 0 {
                fwc = 0;
                any -= 1;
                if any == 0 {
                    any = rows;
                    ady = dy;
                    dx += tx * 8;
                    tnx = if tnx < 8 { 0 } else { tnx - 8 };
                } else {
                    ady += ty;
                }
                adx = dx;
                anx = tnx;
                if tnx <= 0 {
                    break;
                }
            }
        }
    }

    /// LFMC (20h): CPU 가 R#44 로 보내는 글꼴 바이트를 그림 (한 줄이 끝나면 그 바이트의 남은 비트는 버림)
    fn cmd_lfmc_byte(&mut self, val: u8) {
        let m = self.cmd_mode();
        let op = self.reg[46] & 15;
        self.fsrc = val;
        self.fwc = 8;
        while self.fwc > 0 {
            let c = if self.fsrc & 0x80 != 0 { self.fcol } else { self.reg[12] };
            self.pset(m, self.c_x, self.c_y, c, op);
            self.fsrc <<= 1;
            self.fwc -= 1;
            self.c_x += self.c_dx;
            self.c_left -= 1;
            if self.c_left <= 0 {
                self.fwc = 0;
                self.c_y += self.c_dy;
                self.c_x = self.c_x0;
                self.c_left = self.c_nx;
                self.c_ny -= 1;
                if self.c_ny <= 0 {
                    self.cmd_done();
                    return;
                }
            }
        }
    }

    fn cmd_lfmc_start(&mut self, _m: u8, w: i32) {
        let (nx, ny) = (self.r16(40) & 0x1FF, self.r16(42) & 2047);
        let (dx, dy) = (self.r16(36) & 0x1FF, self.r16(38) & 0x7FF);
        let arg = self.reg[45];
        let tx = if arg & 4 != 0 { -1 } else { 1 };
        let ty = if arg & 8 != 0 { -1 } else { 1 };
        self.cmd = 0x20;
        self.c_x = dx;
        self.c_x0 = dx;
        self.c_y = dy;
        self.c_dx = tx;
        self.c_dy = ty;
        self.c_nx = span1_px(dx, nx, w, tx);
        self.c_left = self.c_nx;
        let ny0 = if ny != 0 { ny } else { 2048 };
        self.c_ny = if ty < 0 && ny0 > dy + 1 { dy + 1 } else { ny0 };
        self.fcol = self.reg[44];
        self.fwc = 0;
    }

    fn r16(&self, lo: usize) -> i32 {
        i32::from(self.reg[lo]) | (i32::from(self.reg[lo + 1]) << 8)
    }

    /// R#46 쓰기 = 명령 시작 (9.0.23 `cmd_start`)
    fn cmd_start(&mut self) {
        self.cmd_issued = true;
        if self.job_active {
            if self.reg[46] & 0xF0 == 0 {
                self.job_active = false;
                self.cmd_done();
            } else {
                let t = self.job_tny;
                self.job_run(t);
            }
        }
        self.cmd = 0; // 새 명령이 앞 명령(CPU 전송)의 남은 받기를 물려받지 않게
        let cmd = self.reg[46] & 0xF0;
        let op = self.reg[46] & 15;
        // 확장 명령 = R#21 비트 0(V58) 이 0 (9.0.23 8.7.1)
        let ecom = self.v9968 && self.reg[21] & 1 == 0;
        self.fg4 = ecom && self.reg[45] & 0x80 != 0;
        let m = self.cmd_mode();
        let w = width_of(m);
        let ym = if self.evr() { 2047 } else { 1023 }; // EVR: 세로 11비트
        let sx = self.r16(32) & 511;
        let sy = self.r16(34) & ym;
        let dx = self.r16(36) & 511;
        let dy = self.r16(38) & ym;
        let mut nx = self.r16(40) & if ecom { 511 } else { 1023 };
        let mut ny = self.r16(42) & ym;
        let raw_nx = nx;
        let arg = self.reg[45];
        let dix = if arg & 4 != 0 { -1 } else { 1 };
        let diy = if arg & 8 != 0 { -1 } else { 1 };
        let (line_nx, line_ny) = (nx, ny); // LINE 의 NX = 0 은 점 하나
        if nx == 0 {
            nx = w;
        }
        if ny == 0 {
            ny = ym + 1;
        }
        self.stat[2] |= 0x01; // CE
        self.stat[2] &= !0x20; // TR 다시 1
        // SRCH 는 먼저 찾아 봄 — 걸리는 시간이 찾은 자리까지라서
        let (mut srch_n, mut srch_hit) = (0u32, None);
        if cmd == 0x60 {
            let eq = arg & 2 != 0;
            let c = self.reg[44] & if m == M_G5 { 3 } else if m == M_G7 { 0xFF } else { 15 };
            let mut x = sx;
            loop {
                srch_n += 1;
                let v = self.pget(m, x, sy);
                if if eq { v != c } else { v == c } {
                    srch_hit = Some(x);
                    break;
                }
                x += dix;
                if x < 0 || x >= w {
                    break;
                }
            }
        }
        // LINE 은 화면 밖으로 나가면 멈추므로 실제 점 수·꺾임 수를 먼저 셈
        let (mut line_n, mut line_minor) = (0i32, 0i32);
        if cmd == 0x70 {
            let y_major = arg & 1 != 0;
            let mut last = None;
            line_walk(dx, dy, line_nx, line_ny, dix, diy, y_major, w, |x, y| {
                let other = if y_major { x } else { y };
                line_minor += i32::from(last.is_some_and(|l| l != other));
                last = Some(other);
                line_n += 1;
            });
            if line_n == line_nx + 1 {
                line_minor = line_ny.min(line_nx); // 잘리지 않은 선
            }
        }
        // 명령 시간 (VDP 클럭): 시작 지연 + 점·바이트마다 VRAM 접근(자리 간격으로 올림) + 줄 끝. 화면 안 / 밖 두 가지.
        {
            let p = ppb(m);
            // 시간은 화면 끝에서 잘린 뒤 실제로 처리하는 크기로 셈 (한 줄의 바이트·점 `run`, 줄 수 `rows`)
            let (run, rows) = match cmd {
                0x80 => (span1_px(dx, nx, w, dix), rows1(dy, ny, diy)),
                0x90 => (span2_px(sx, dx, nx, w, dix), rows2(sy, dy, ny, diy)),
                0xC0 => (span1_byte(dx & 511, raw_nx, w, p, dix), rows1(dy, ny, diy)),
                0xD0 => (span2_byte(sx, dx, raw_nx, w, p, dix), rows2(sy, dy, ny, diy)),
                0xE0 => (span1_byte(dx, 512, w, p, dix), rows2(sy, dy, ny, diy)),
                // V9968 LFMM (가로 = NX×8 점)·LRMM
                0x10 => (span1_px(dx, (self.r16(40) & 0x1FF) * 8, w, dix), rows1(0, ny, 1)),
                0x30 => (span1_px(dx, self.r16(40) & 0x7FF, w, dix), rows1(dy, ny, diy)),
                _ => (nx, ny),
            };
            let dots = run * rows;
            for pass in 0..2 {
                let sp: u32 = if pass == 1 || self.reg[1] & 0x40 == 0 {
                    888
                } else if self.reg[8] & 0x02 != 0 {
                    1555
                } else {
                    4413
                };
                let acc = |d: u32| (d * 100).div_ceil(sp) * sp / 100;
                let u = |x: i32| x.cast_unsigned();
                let cc: u32 = match cmd {
                    0xC0 => 112u32.wrapping_add(u(dots).wrapping_mul(acc(46))).wrapping_add(u(rows).wrapping_mul(58)),
                    0xD0 => 100u32.wrapping_add(u(dots).wrapping_mul(acc(24) + acc(60))).wrapping_add(u(rows).wrapping_mul(68)),
                    0xE0 => 100u32.wrapping_add(u(dots).wrapping_mul(acc(24) + acc(36))).wrapping_add(u(rows).wrapping_mul(68)),
                    0x80 => 88u32.wrapping_add(u(dots).wrapping_mul(acc(24) + acc(72))).wrapping_add(u(rows).wrapping_mul(58)),
                    0x90 => 64u32.wrapping_add(u(dots).wrapping_mul(acc(32) + acc(24) + acc(60))).wrapping_add(u(rows).wrapping_mul(68)),
                    0x70 => 112u32.wrapping_add(u(line_n).wrapping_mul(acc(24) + acc(84))).wrapping_add(u(line_minor).wrapping_mul(36)),
                    // SRCH: 본 점마다 (openMSX 계산값: 화면 꺼짐 92, 스프라이트 끔 97, 켬 124 VDP 클럭)
                    0x60 => 88u32.wrapping_add(srch_n.wrapping_mul(match sp {
                        888 => 92,
                        1555 => 97,
                        _ => 124,
                    })),
                    0x50 => 88 + acc(24) + acc(24),
                    0x10 | 0x30 => 64u32.wrapping_add(u(dots).wrapping_mul(3)),
                    0x40 => 63 + acc(24),
                    _ => 0,
                };
                // HS (R#20 비트 0): 호환 모드의 대기를 건너뜀 → 고속 엔진, 점·바이트당 3클럭 (9.0.23 8.0.102)
                let cc = if self.v9968 && (self.force_hs || self.reg[20] & 1 != 0) {
                    match cmd {
                        0x80 | 0x90 | 0xC0 | 0xD0 | 0xE0 => 64u32.wrapping_add(u(dots).wrapping_mul(3)),
                        0x70 => 64u32.wrapping_add(u(line_n).wrapping_mul(3)),
                        0x60 => 64u32.wrapping_add(srch_n.wrapping_mul(3) / 2),
                        0x50 => 64 + 6,
                        0x40 => 64 + 3,
                        _ => cc,
                    }
                } else {
                    cc
                };
                if pass == 1 {
                    self.cmd_cost_off = cc;
                } else {
                    self.cmd_cost = cc;
                }
            }
        }
        match cmd {
            0x10 => {
                // LFMM (확장 명령)
                if ecom {
                    self.cmd_lfmm(m, w, op);
                }
                self.cmd_done();
            }
            0x20 => {
                // LFMC (확장 명령): CPU 가 R#44 로 글꼴 바이트를 보냄
                if ecom {
                    self.cmd_lfmc_start(m, w);
                } else {
                    self.cmd_done();
                }
            }
            0x30 => {
                // LRMM (확장 명령)
                if ecom {
                    self.cmd_lrmm(m, w, op);
                }
                self.cmd_done();
            }
            0x40 => {
                // POINT
                self.stat[7] = self.pget(m, sx, sy);
                self.cmd_done();
            }
            0x50 => {
                // PSET
                let c = self.reg[44];
                self.pset(m, dx, dy, c, op);
                self.cmd_done();
            }
            0x60 => {
                // SRCH (찾기는 위에서 함)
                self.stat[2] &= !0x10;
                if let Some(x) = srch_hit {
                    self.stat[2] |= 0x10;
                    let [x0, x1, ..] = x.to_le_bytes();
                    self.stat[8] = x0;
                    self.stat[9] = x1 | 0xFE;
                }
                self.cmd_done();
            }
            0x70 => {
                // LINE
                let c = self.reg[44];
                line_walk(dx, dy, line_nx, line_ny, dix, diy, arg & 1 != 0, w, |x, y| self.pset(m, x, y & ym, c, op));
                self.cmd_done();
            }
            0x80 => {
                // LMMV
                let tnx = span1_px(dx, nx, w, dix);
                let tny = rows1(dy, ny, diy);
                let clr = self.reg[44];
                self.job_set(0x80, m, w, op, clr, 0, 0, dx, dy, dix, diy, tnx, 1, tny);
            }
            0x90 => {
                // LMMM
                let tnx = span2_px(sx, dx, nx, w, dix);
                let tny = rows2(sy, dy, ny, diy);
                self.job_set(0x90, m, w, op, 0, sx, sy, dx, dy, dix, diy, tnx, 1, tny);
            }
            0xA0 => {
                // LMCM
                self.cmd = 0xA0;
                self.c_x = sx;
                self.c_x0 = sx;
                self.c_y = sy;
                self.c_dx = dix;
                self.c_dy = diy;
                self.c_nx = nx;
                self.c_left = nx;
                self.c_ny = ny;
                self.stat[7] = self.pget(m, sx, sy);
            }
            0xB0 | 0xF0 => {
                // LMMC / HMMC
                self.cmd = cmd;
                self.c_x = dx;
                self.c_x0 = dx;
                self.c_y = dy;
                self.c_dx = dix;
                self.c_dy = diy;
                let nx = if cmd == 0xF0 {
                    let n = span1_byte(dx & 511, raw_nx, w, ppb(m), dix);
                    self.c_x = dx & !(ppb(m) - 1);
                    self.c_x0 = self.c_x;
                    n
                } else {
                    span1_px(dx, raw_nx, w, dix)
                };
                let ny = rows1(dy, ny, diy);
                self.c_nx = nx;
                self.c_left = nx;
                self.c_ny = ny;
                let first = self.reg[44];
                self.cmd_cpu_byte(first); // 첫 바이트는 CLR
            }
            0xC0 => {
                // HMMV
                let bn = span1_byte(dx & 511, raw_nx, w, ppb(m), dix);
                let tny = rows1(dy, ny, diy);
                let clr = self.reg[44];
                self.job_set(0xC0, m, w, op, clr, 0, 0, dx, dy, dix, diy, bn, ppb(m), tny);
            }
            0xD0 => {
                // HMMM
                let p = ppb(m);
                let bn = span2_byte(sx, dx, raw_nx, w, p, dix);
                let tny = rows2(sy, dy, ny, diy);
                self.job_set(0xD0, m, w, op, 0, sx, sy, dx, dy, dix, diy, bn, p, tny);
            }
            0xE0 => {
                // YMMM (X 는 DX 부터 끝까지)
                let p = ppb(m);
                let bn = span1_byte(dx, 512, w, p, dix);
                let tny = rows2(sy, dy, ny, diy);
                self.job_set(0xE0, m, w, op, 0, sx, sy, dx, dy, dix, diy, bn, p, tny);
            }
            _ => self.cmd_done(), // STOP·그 밖
        }
    }
}

/// 부호 확장 (9.0.23 `sext`)
fn sext(x: i32, bits: u32) -> i32 {
    if x & (1 << (bits - 1)) != 0 { x - (1 << bits) } else { x }
}

fn ppb(m: u8) -> i32 {
    match m {
        M_G5 => 4,
        M_G4 | M_G6 => 2,
        _ => 1,
    }
}
fn width_of(m: u8) -> i32 {
    if matches!(m, M_G5 | M_G6) { 512 } else { 256 }
}
/// 한 줄(또는 한 열)에서 실제로 처리하는 개수 — 끝에 닿으면 거기서 멈춤 (9.0.23 `run_room` 8.7.20)
fn run_room(pos: i32, count: i32, line: i32, back: bool) -> i32 {
    let room = if back { pos + 1 } else { line - pos };
    let count = if count == 0 { line } else { count };
    count.min(room)
}
fn far_edge(a: i32, b: i32, back: bool) -> i32 {
    if back { a.min(b) } else { a.max(b) }
}
fn span1_px(x: i32, nx: i32, w: i32, dix: i32) -> i32 {
    if x >= w { 1 } else { run_room(x, nx, w, dix < 0) }
}
fn span2_px(sx: i32, dx: i32, nx: i32, w: i32, dix: i32) -> i32 {
    if sx >= w || dx >= w {
        return 1;
    }
    run_room(far_edge(sx, dx, dix < 0), nx, w, dix < 0)
}
fn span1_byte(x: i32, nx: i32, w: i32, p: i32, dix: i32) -> i32 {
    span1_px(x / p, nx / p, w / p, dix)
}
fn span2_byte(sx: i32, dx: i32, nx: i32, w: i32, p: i32, dix: i32) -> i32 {
    span2_px(sx / p, dx / p, nx / p, w / p, dix)
}
/// LINE 의 점을 차례로 (주축 NX 걸음, 오차 누적기로 부축 NY 걸음). 화면 좌우 밖이나 위로 나가면 끝
#[allow(clippy::too_many_arguments)]
fn line_walk(mut x: i32, mut y: i32, nx: i32, ny: i32, dix: i32, diy: i32, y_major: bool, w: i32, mut f: impl FnMut(i32, i32)) {
    // i32 → u32 는 비트 그대로 (옛 u32 변환과 같음)
    let mut err = ((nx - 1) >> 1).cast_unsigned();
    let mut count = 0;
    loop {
        f(x & (w - 1), y);
        if !y_major {
            x += dix;
            let end = count == nx;
            count += 1;
            if end || x & w != 0 {
                break;
            }
        } else {
            y += diy;
            if diy < 0 && y < 0 {
                break;
            }
        }
        if err < ny.cast_unsigned() {
            err = err.wrapping_add(nx.cast_unsigned());
            if !y_major {
                y += diy;
                if diy < 0 && y < 0 {
                    break;
                }
            } else {
                x += dix;
            }
        }
        err = err.wrapping_sub(ny.cast_unsigned()) & 1023;
        if y_major {
            let end = count == nx;
            count += 1;
            if end || x & w != 0 {
                break;
            }
        }
    }
}
fn rows1(y: i32, ny: i32, diy: i32) -> i32 {
    if diy < 0 && y + 1 < ny { y + 1 } else { ny }
}
fn rows2(sy: i32, dy: i32, ny: i32, diy: i32) -> i32 {
    rows1(far_edge(sy, dy, true), ny, diy)
}

/// 점 하나를 두 번 (256 → 512) — 9.0.23 `c_put256`
#[inline]
fn put256(o: &mut Line, l: &[u8; 256]) {
    let (pairs, _) = o.as_chunks_mut::<2>();
    for (pair, &c) in pairs.iter_mut().zip(l.iter()) {
        *pair = [c, c];
    }
}

/// 글자 모드 한 글자(6점) 펼치기: `d[k]` = 비트 (0x80 >> k) 가 서면 `fg`, 아니면 `bg` (P6 — 점마다 쓰던 것을 glyph8 과 같은 표로 한 번에)
#[inline]
fn glyph6(d: &mut [u8], pat: u8, fg: u8, bg: u8) {
    let m = GLYPH_MASK[usize::from(pat)];
    let f = u64::from(fg) * 0x0101_0101_0101_0101;
    let b = u64::from(bg) * 0x0101_0101_0101_0101;
    if let (Some(dst), Some(src)) = (d.get_mut(..6), ((f & m) | (b & !m)).to_le_bytes().get(..6)) {
        dst.copy_from_slice(src);
    }
}

/// 칸 하나(8점) 펼치기 — 9.0.23 `c_glyph8`
#[inline]
fn glyph8(l: &mut [u8; 256], c: usize, pat: u8, fg: u8, bg: u8) {
    let m = GLYPH_MASK[usize::from(pat)];
    let f = u64::from(fg) * 0x0101_0101_0101_0101;
    let b = u64::from(bg) * 0x0101_0101_0101_0101;
    l[c * 8..c * 8 + 8].copy_from_slice(&((f & m) | (b & !m)).to_le_bytes());
}

/// YJK 한 줄 해독 (9.0.23 `vdp_yjk_line`): `raw` 256 바이트 → 점마다 RGB, YAE 면 A 비트가 선 점은 팔레트 번호(`pal_idx` ≠ 0xFF)
/// 논리 주소 `l` → 실제 칩 주소. 128 KiB: (l >> 1) | ((l & 1) << 16). 256 KiB(EVR): 위·아래 128 KiB 가 따로 끼워짐 (9.0.23 `il_phys`)
#[inline]
fn il_phys(l: u32, big: bool) -> u32 {
    if big { ((l & 0x20000) | ((l << 16) & 0x10000) | ((l >> 1) & 0xFFFF)) & 0x3FFFF } else { (l >> 1) | ((l & 1) << 16) }
}

pub fn yjk_line(raw: &[u8; 256], yae: bool, rgb: &mut [[u8; 3]; 256], pal_idx: &mut [u8; 256]) {
    for x in (0..256).step_by(4) {
        let p = &raw[x..x + 4];
        let mut k = i32::from(p[0] & 7) | (i32::from(p[1] & 7) << 3);
        let mut j = i32::from(p[2] & 7) | (i32::from(p[3] & 7) << 3);
        if k & 0x20 != 0 {
            k -= 64;
        }
        if j & 0x20 != 0 {
            j -= 64;
        }
        for i in 0..4 {
            pal_idx[x + i] = 0xFF;
            if yae && p[i] & 0x08 != 0 {
                pal_idx[x + i] = p[i] >> 4;
                continue;
            }
            let y = if yae { i32::from(p[i] >> 4) * 2 } else { i32::from(p[i] >> 3) };
            let r = (y + j).clamp(0, 31);
            let g = (y + k).clamp(0, 31);
            let b = ((5 * y - 2 * j - k) / 4).clamp(0, 31);
            rgb[x + i] = [G31[r as usize], G31[g as usize], G31[b as usize]];
        }
    }
}

impl<'a> crate::state::Field for Vdp<'a> {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        if self.v9968 {
            // 9.0.23 판 2·3·5: 새 필드는 V9968 일 때만 쓰고 읽는다 (그 밖 기계의 상태 파일은 그대로)
            crate::st_fields!(v, self; v9968, lock_ext, pal_ptr, pal_r, pal_g, pal256, vram_x, fg4, fcol, fwc, fsrc, sps_top);
        }
        crate::st_fields!(v, self; v9938, v9958, vram_mask, vram, reg, cmd_cost, cmd_cost_off, progressive, job_active, job_kind, job_done, job_tny, job_p, job_t0, job_t1, il, hs25, hs26, hs27, late_defer, pend_off, line_t, de_pos, de_start, stat, addr, latch, latch_full, read_buf, pal_latch, pal_latch_full, pal_dirty, hr, frame, cmd, c_x, c_y, c_nx, c_ny, c_dx, c_dy, c_left, c_x0, lines, fb, line_direct, fb_odd, line_direct_odd, line_eo, spr_ov, line_bd, spr_hide, spr_nolimit, palette, pal_snap, line_pal, line_adj, pal_nsnap, pal_cur, pal_changed, pal_58, ml_pos, ml_reg);
        v.leave();
    }
}

