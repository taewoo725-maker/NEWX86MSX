// made in Kim.T.W. 수정일 : 2026-12-23
//! X86 Multimedia 영상 썸네일(작은 장면 그림) — 명령 02h EXTCAP·31h THUMB·32h THUMBGET·33h THUMBABORT (설계 `docs\X86MM_영상썸네일_명령_설계_20261220.md`, 구현 결과는 그 문서 끝).
//!
//! X86MV 가 `파일 + 위치(전체 길이의 n/256)` 를 주면 카트리지가 **재생으로 열지 않고** 그 근처 키프레임 한 장을 풀어 112×32 점, 점마다 밝기 4비트(1792 바이트)로 돌려준다.
//! 요청(31h)은 바로 돌아오고, 프레임 끝([`Thumb::step`], `MmVid::tick`)마다 **한 단계씩** 진행한다: 열기(표 읽기) → 찾기 → 해독(키프레임 한 장) → 줄이기.
//! 파일 읽기는 기다리지 않는 읽기(`vrd_nb`)이며 못 받았으면 같은 단계를 다음 프레임에 다시 한다:
//! - 열기는 읽기가 하나라도 아직이면 실패로 끝나므로 **처음부터 다시** 부르되, 받아 둔 덩어리는 [`Memo`](엔진의 샘플 읽기 칸 2 MiB 를 열기 동안 빌려 씀)가 기억해 다시 안 받는다.
//! - 해독은 엔진의 `soft_read` 가 켜져 있어 샘플 읽기가 아직이면 그 샘플을 버리지 않고 멈춰 두었다가 같은 호출로 이어 받는다.
//!
//! 남는 멈춤은 **키프레임 해독 한 번**(쪼갤 수 없음, 목록 화면 전용 — 재생 중에는 거절)과 코어 1개(기다리지 않는 읽기 없음) PC 의 읽기뿐이다. 후자는 EXTCAP bit1 로 알린다.
//! **MV 형식 영상(MV2·MV5·MV6·MV7·MV8·MVA·MVB·MVC, 머리 `MMCSD_MV`)** 은 해독기 없이 같은 명령으로 낸다(능력 bit3): 첫 걸음에 파일 머리 64 바이트를 읽어 MV 인지 보고,
//! MV 면 위치 n/256 의 프레임 하나를 통째로(그림 + 팔레트) 읽어 밝기만 112×32 로 줄인다 — 압축이 없는 VRAM 덩어리라 계산은 한 걸음에 끝난다. MP4 가 아니라 MV 인 파일은 해독기가 없는 판에서도 된다.
//! 프레임을 읽을 칸은 `MmVid::mvf` 를 빌린다(재생 중이 아닐 때만 이 길이 돈다).
//! 썸네일이 쓰는 엔진 상태(열림·`set_raw`·`soft_read`)는 끝·취소·오류 어디서든 되돌린다. 재생 상태 변수(`opened`·`playing`…)·소리·VDP 는 건드리지 않는다.
//!
//! **결과 캐시·앞서 만들기** ([`crate::mmthumbcache`]): 만든 결과를 메모리에 기억해 같은 요청(파일·위치·플래그)이면 계산 없이 바로 준비됨으로 돌려준다.
//! 요청이 끝난(또는 캐시에서 답한) 뒤 MSX 가 다음 요청을 보내기 전의 틈에, 마지막 LIST 의 **같은 폴더 다음 항목들**(항목+1, +2 … 최대 19 개)을 같은 위치·플래그로 미리 만들어 캐시에 넣는다.
//! 새 요청·취소·재생 시작(OPEN·STOP)이 오면 그 자리에서 멈춘다(걸음 사이에서만 멈추므로 한 걸음 길이가 양보 지연). 앞서 만들기는 기다리지 않는 읽기가 있을 때만(코어 1개 판은 끔), MV 형식만이 기본이고
//! MP4 는 직전 실제 MP4 요청의 가장 긴 멈춤이 [`PF_MP4_STALL_MS`] 이하일 때만 한 번에 하나씩 한다.
//!
//! **색 썸네일**: 34h THUMBFMT 로 크기(최대 192×54)와 16색 색표를 받은 뒤 31h 플래그 bit2 를 켜면 점마다 색표 번호를 준다(능력 bit4). 줄이기와 색 고르기는 두 걸음(두 프레임)으로 나눈다. 계산은 [`crate::mmthumbcol`].

use crate::mmplay::{Memo, Mp4Engine};
use crate::mmthumbcache::{Key, ThumbCache, ThumbEnt, hash2, key_of};
use crate::mmusb::{DiskFind, ROUTE_THUMB, UsbHost, usb_route};
use crate::mmthumbcol::{CH, CPIC_BYTES, CW, FMT_ARGS, Rect, ThumbFmt, mv_rgb, pack_color};
use crate::mmvid::{VidDev, vrd_nb};
use crate::mp4info::{self, MP4E_DECODE, MP4E_NODECODER, MP4E_PROFILE, MP4E_READ, MP4E_SCREEN, Mp4Read};

/// 그림 가로·세로 (점)
pub const TW: usize = 112;
pub const TH: usize = 32;
/// 그림 바이트 수 (한 바이트에 두 점, 왼쪽 점이 위 4비트)
pub const PIC_BYTES: usize = TW * TH / 2;
/// THUMBGET 이 25h 로 내는 바이트 수: 결과 코드 1 + 영상 길이(1/15초) 2 + 그림
pub const RES_BYTES: usize = 3 + PIC_BYTES;
/// 색 그림까지 담는 결과 칸 (밝기 그림이면 뒤는 0)
pub const RES_MAX: usize = 3 + CPIC_BYTES;
/// 31h 플래그: 색 그림
pub const FL_COLOR: u8 = 4;

/// 재생 중이라 바쁨 (31h 는 재생 중이 아닐 때만)
pub const ERR_PLAYING: u8 = 15;
/// 요청이 없었거나 취소됨
pub const ERR_NONE: u8 = 16;
/// 장면을 못 만듦 (키프레임에서 그림이 안 나옴)
pub const ERR_NOSCENE: u8 = 17;
/// 시간 초과
pub const ERR_TIMEOUT: u8 = 18;
const ERR_READ: u8 = MP4E_READ;
/// 디스크 파일을 못 읽음 / 가상 하드 폴더가 아님 (OPEN 과 같은 번호)
const ERR_DISK: u8 = 8;
const ERR_NOTVHD: u8 = 9;

/// 요청 한 번의 제한 시간 (ms) — 호스트 시계가 없으면 프레임 수로 센다
const TIMEOUT_MS: u32 = 20_000;
const TIMEOUT_TICKS: u32 = 1500;
/// 키프레임에서 그림이 안 나오면 한 걸음씩(시각 +80 ms, 순서 바꾸기로 그림이 늦게 나오는 영상을 위해) 더 시도하는 최대 횟수
const MAX_TRIES: u8 = 12;
const TRY_STEP_MS: u32 = 80;

/// 앞서 만들기: 한 번 요청 뒤 더 만들 같은 폴더의 항목 수 (한 화면 20 개 이내)
pub const PF_AHEAD: u8 = 19;
/// MP4 앞서 만들기를 허락하는 기준: 직전 실제 MP4 요청에서 MSX 가 한 걸음에 멈춘 가장 긴 시간(ms) 이 이 값 이하 (한 프레임 16.7 ms 의 절반)
pub const PF_MP4_STALL_MS: u32 = 8;

/// EXTCAP 능력 비트
pub const CAP_THUMB: u8 = 1;
pub const CAP_SLOW: u8 = 2;
pub const CAP_CONTRAST: u8 = 4;
/// MV 형식(MV2·5·6·7·8·A·B·C) 영상도 썸네일을 냄 (해독기 없이)
pub const CAP_MV: u8 = 8;
/// 색 썸네일(34h + 31h 플래그 bit2) — 끝 바이트 caps2 의 같은 비트(Q 로 보기 바꾸기)와 다른 것
pub const CAP_COLOR: u8 = 0x10;
/// EXTCAP 규격 번호
pub const EXT_VER: u8 = 1;

const S_IDLE: u8 = 0;
const S_OPEN: u8 = 1;
const S_SEEK: u8 = 2;
const S_DEC: u8 = 3;
const S_SCALE: u8 = 4;
/// 파일 머리 64 바이트를 읽어 MV 인지 봄 / MV 프레임 읽기 / MV 줄이기
const S_HDR: u8 = 5;
const S_MVRD: u8 = 6;
const S_MVPX: u8 = 7;
/// 색 그림: 줄인 RGB 를 색표 번호로 (MP4·MV 공통)
const S_COLOR: u8 = 8;

/// MV 머리 크기·프레임 시작 (`mmvid` 의 `MV2_HDR`)
const MV_HDR: u32 = 0x4000;
/// 머리를 읽는 바이트 수
const HDR_LEN: usize = 0x40;

/// MV 형식 한 종류의 프레임 모양 (X86MV 의 형식표·`MVF`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MvKind {
    /// SCREEN 2: 무늬 6144 + 색 6144 (타일 768개), 팔레트는 0x3000 에 15칸(1~15번)
    Tile2,
    /// 4비트 점 (MV5·MV7): 바이트당 2점, 왼쪽이 위 4비트
    Pal4,
    /// 2비트 점 (MV6): 바이트당 4점, 팔레트 번호 0~3
    Pal2,
    /// GRB 3-3-2 (MV8)
    Grb,
    /// YJK 4비트 밝기 (MVA·MVB: 바이트 위 4비트 = Y)
    Yjk4,
    /// YJK 5비트 밝기 (MVC: 바이트 위 5비트 = Y)
    Yjk5,
}

/// 형식 한 줄: 종류·프레임 크기·그림 가로(점)·팔레트 위치·프레임에서 읽을 바이트 수·머리에 속도가 없을 때 쓰는 k(1/15초 단위)
#[derive(Clone, Copy, Debug)]
pub struct MvFmt {
    pub kind: MvKind,
    pub fsz: u32,
    pub w: u32,
    pub pal: usize,
    pub rd: usize,
    pub k_def: u8,
}

/// 머리 글자(대문자) → 프레임 모양. 모르는 글자는 `None`
pub fn mv_fmt(letter: u8) -> Option<MvFmt> {
    let f = |kind, fsz, w, pal, rd, k_def| Some(MvFmt { kind, fsz, w, pal, rd, k_def });
    match letter {
        b'2' => f(MvKind::Tile2, 0x4000, 256, 0x3000, 0x3000 + 30, 1),
        b'5' => f(MvKind::Pal4, 29696, 256, 0x6000, 0x6000 + 32, 3),
        b'6' => f(MvKind::Pal2, 29696, 512, 0x6000, 0x6000 + 32, 3),
        b'7' => f(MvKind::Pal4, 54272, 512, 0xC000, 0xC000 + 32, 3),
        b'8' => f(MvKind::Grb, 54272, 256, 0, 49152, 3),
        b'A' | b'B' => f(MvKind::Yjk4, 54272, 256, 0, 49152, 3),
        b'C' => f(MvKind::Yjk5, 54272, 256, 0, 49152, 3),
        _ => None,
    }
}

/// 3비트 R·G·B → 밝기 0..255 (Y = 0.30 R + 0.59 G + 0.11 B)
fn rgb3_luma(r: u8, g: u8, b: u8) -> u8 {
    let (r8, g8, b8) = (u32::from(r & 7) * 255 / 7, u32::from(g & 7) * 255 / 7, u32::from(b & 7) * 255 / 7);
    ((77 * r8 + 150 * g8 + 29 * b8) >> 8) as u8
}

/// MV 프레임 `buf`(그림 + 팔레트, `fmt.rd` 바이트 이상) 의 점 (x, y) 의 밝기 0..255
fn mv_px(fmt: &MvFmt, buf: &[u8], pal: &[u8; 16], x: u32, y: u32) -> u8 {
    let (x, y) = (x as usize, y as usize);
    match fmt.kind {
        MvKind::Tile2 => {
            let a = ((y >> 3) * 32 + (x >> 3)) * 8 + (y & 7);
            let (pat, col) = (buf[a], buf[6144 + a]);
            pal[usize::from(if pat >> (7 - (x & 7)) & 1 != 0 { col >> 4 } else { col & 15 })]
        }
        MvKind::Pal4 => {
            let b = buf[y * (fmt.w as usize / 2) + x / 2];
            pal[usize::from(if x & 1 == 0 { b >> 4 } else { b & 15 })]
        }
        MvKind::Pal2 => pal[usize::from((buf[y * 128 + x / 4] >> (6 - 2 * (x & 3))) & 3)],
        MvKind::Grb => {
            let b = buf[y * 256 + x];
            let (g, r, bl) = (u32::from(b >> 5), u32::from((b >> 2) & 7), u32::from(b & 3));
            ((77 * (r * 255 / 7) + 150 * (g * 255 / 7) + 29 * (bl * 255 / 3)) >> 8) as u8
        }
        MvKind::Yjk4 => ((u32::from(buf[y * 256 + x] >> 4) * 255) / 15) as u8,
        MvKind::Yjk5 => ((u32::from(buf[y * 256 + x] >> 3) * 255) / 31) as u8,
    }
}

/// MV 프레임 한 장의 밝기 면을 `w`×`h` 점(`dst`, 점마다 1바이트·줄 우선)으로 줄임 — 칸마다 원본 점의 평균(상자 필터), 영상 밝기 범위(16~235)로 옮겨 [`pack`] 이 MP4 와 같게 다룸.
/// 원본은 가로 `fmt.w`(256 또는 512) × 세로 192 점이고 화면에는 늘 4:3 으로 보인다. `letterbox` 가 거짓이면 전체를 늘려 채우고, 참이면 점이 16:9 로 보인다고 보고 4:3 을 가운데에 놓는다(남는 곳 0).
/// 돌려줌: 그림 영역의 줄 범위 (MP4 의 `luma_thumb` 와 같은 약속). `buf` 가 `fmt.rd` 보다 짧으면 `None`
pub fn mv_luma(fmt: &MvFmt, buf: &[u8], dst: &mut [u8], w: u32, h: u32, letterbox: bool) -> Option<(u32, u32)> {
    if buf.len() < fmt.rd || w == 0 || h == 0 || dst.len() < (w * h) as usize {
        return None;
    }
    // 팔레트 칸의 밝기 (SCREEN 2 는 0번이 검정이고 1~15번이 30바이트에 있음)
    let mut pal = [0u8; 16];
    match fmt.kind {
        MvKind::Tile2 => {
            for i in 1..16usize {
                let p = &buf[fmt.pal + (i - 1) * 2..];
                pal[i] = rgb3_luma((p[0] >> 4) & 7, p[1] & 7, p[0] & 7);
            }
        }
        MvKind::Pal4 | MvKind::Pal2 => {
            for (i, e) in pal.iter_mut().enumerate() {
                let p = &buf[fmt.pal + i * 2..];
                *e = rgb3_luma((p[0] >> 4) & 7, p[1] & 7, p[0] & 7);
            }
        }
        _ => {}
    }
    let (sw, sh) = (u64::from(fmt.w), 192u64);
    let (mut tw, th) = (w, h);
    if letterbox {
        // 보이는 비율은 4:3 (점 가로세로비를 보정한 16:9 칸 안)
        tw = (u64::from(w) * 9 * 4 / (16 * 3)).clamp(1, u64::from(w)) as u32;
    }
    let (ox, oy) = ((w - tw) / 2, (h - th) / 2);
    dst[..(w * h) as usize].fill(0);
    for y in 0..th {
        let sy0 = (u64::from(y) * sh / u64::from(th)) as u32;
        let sy1 = ((u64::from(y + 1) * sh).div_ceil(u64::from(th)) as u32).clamp(sy0 + 1, 192);
        for x in 0..tw {
            let sx0 = (u64::from(x) * sw / u64::from(tw)) as u32;
            let sx1 = ((u64::from(x + 1) * sw).div_ceil(u64::from(tw)) as u32).clamp(sx0 + 1, fmt.w);
            let (mut acc, mut n) = (0u32, 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    acc += u32::from(mv_px(fmt, buf, &pal, sx, sy));
                    n += 1;
                }
            }
            let v = acc.checked_div(n).unwrap_or(0);
            dst[((oy + y) * w + ox + x) as usize] = (16 + v * 219 / 255) as u8;
        }
    }
    Some((oy, oy + th))
}

/// 걸려 있는 읽기가 없음을 뜻하는 표시 (`key`)
const NO_KEY: (u32, usize) = (0, 0);

/// 엔진이 부르는 읽기: 기다리지 않는 읽기로 받고, 아직이면 `pending`, 호스트가 실패를 답하면 `failed` 를 세운다
struct ThumbRd<'a> {
    host: &'a mut dyn UsbHost,
    path: &'a [u8],
    /// 지금 걸려 있는 읽기 (위치, 길이)와 이미 받은 바이트 수 — 같은 읽기를 다음 프레임에 다시 부르면 이어 받음
    key: &'a mut (u32, usize),
    done: &'a mut usize,
    pending: &'a mut bool,
    failed: &'a mut bool,
}

impl Mp4Read for ThumbRd<'_> {
    fn read(&mut self, off: u32, buf: &mut [u8]) -> bool {
        if buf.is_empty() {
            return true;
        }
        if *self.key != (off, buf.len()) {
            *self.key = (off, buf.len());
            *self.done = 0;
        }
        match vrd_nb(self.host, 0, self.path, off, buf, self.done) {
            Some(ok) => {
                *self.key = NO_KEY;
                *self.done = 0;
                if !ok {
                    *self.failed = true;
                }
                ok
            }
            None => {
                *self.pending = true;
                false
            }
        }
    }

    fn now_ms(&mut self) -> Option<u32> {
        self.host.now_ms()
    }
}

/// 썸네일 상자 (`MmVid` 안). 0 으로 채운 메모리도 "쉼" 상태로 유효하다.
pub struct Thumb {
    stage: u8,
    busy: bool,
    ready: bool,
    /// THUMBGET 으로 25h 를 읽는 중 / 아직 진행 중일 때 읽음 (오류 15 만 냄)
    getm: bool,
    get_busy: bool,
    get_pos: usize,
    /// THUMBGET 이 내는 결과 (코드·길이·그림)
    res: [u8; RES_MAX],
    path: [u8; 1100],
    fsize: u32,
    /// 요청: 위치(전체 길이의 n/256)·플래그(bit0 레터박스, bit1 대비 자동 조정 끔)
    pos: u8,
    flags: u8,
    memo: Memo,
    /// 시험판 기록: 지금 MP4 요청이 단계마다 쓴 프레임 수 [열기, 자리 옮김, 해독, 줄이기]와 끝난 요청의 값
    stage_ticks: [u16; 4],
    done_ticks: Option<[u16; 4]>,
    key: (u32, usize),
    done: usize,
    len_ms: u32,
    key_t: u32,
    t_cur: u32,
    tries: u8,
    luma: [u8; TW * TH],
    /// 색 그림: 34h 로 받아 둔 모양 / 지금 만드는(이어서 만들) 요청의 모양 / 줄인 RGB 와 그림이 놓인 네모
    cfmt: ThumbFmt,
    rfmt: ThumbFmt,
    rgb: [u8; CW * CH * 3],
    crect: Rect,
    /// 엔진을 열거나 `set_raw`·`soft_read` 를 건드렸음 — `reset` 이 지우지 않고 다음 틱·OPEN 이 되돌린다
    dirty: bool,
    t0: Option<u32>,
    ticks: u32,
    /// 시험판 길이 재기 (diag 전용 값이지만 필드는 같게 둔다 — 제품판에서는 쓰는 곳이 없어 최적화로 사라짐)
    stall_max: u32,
    dec_ms: u32,
    step_t0: Option<u32>,
    in_dec: bool,
    rec_pending: bool,
    last_code: u8,
    /// MV 요청: 머리 칸·MV 인가·형식·프레임 위치·영상 길이(1/15초)·시험판 기록용 형식 글자(0 = MP4)
    hdr: [u8; HDR_LEN],
    is_mv: bool,
    mv: Option<MvFmt>,
    mv_off: u32,
    mv_len15: u16,
    last_fmt: u8,
    /// 결과 캐시와 지금 만드는 것의 열쇠 (`ckey_ok` = 이 요청의 결과를 캐시에 넣어도 됨, `epoch0` = 시작할 때의 무효화 세대)
    cache: ThumbCache,
    ckey: Key,
    ckey_ok: bool,
    epoch0: u32,
    /// 앞서 만들기: 만드는 중 / 이어서 할 것이 있음 / 이 요청의 폴더에서 이어 감(LIST 항목 요청일 때) / 기준 항목·몇 번째까지 봤나·기준 위치·플래그·폴더 해시
    pf: bool,
    pf_want: bool,
    pf_arm: bool,
    pf_base: usize,
    pf_k: u8,
    pf_pos: u8,
    pf_flags: u8,
    pf_dir: (u32, u32),
    /// 직전 실제 MP4 요청이 가벼웠나 (MP4 앞서 만들기를 허락)
    mp4_pf_ok: bool,
    /// 가상 하드 쓰기 번호 (`MmVid::note_vhd_write` 가 알려 줌)
    vseq: u32,
}

/// 경로 맨 끝 폴더 구분 글자까지의 해시 (같은 폴더인지 보려는 것)
fn dir_hash(p: &[u8], sep: u8) -> (u32, u32) {
    let n = p.iter().rposition(|&c| c == sep).map_or(0, |i| i + 1);
    hash2(&p[..n])
}

fn slen(s: &[u8]) -> usize {
    s.iter().position(|&c| c == 0).unwrap_or(s.len())
}

/// 파일 이름의 끝으로 본 종류: 1 = MV 형식(mv2·5·6·7·8·a·b·c), 2 = MP4 류, 0 = 그 밖(앞서 만들지 않음)
fn ext_kind(p: &[u8]) -> u8 {
    let Some(d) = p.iter().rposition(|&c| c == b'.') else { return 0 };
    let e = &p[d + 1..];
    if e.len() != 3 {
        return 0;
    }
    let l = [e[0] | 0x20, e[1] | 0x20, e[2] | 0x20];
    if l[0] == b'm' && l[1] == b'v' && matches!(l[2], b'2' | b'5' | b'6' | b'7' | b'8' | b'a' | b'b' | b'c') {
        1
    } else if matches!(&l, b"mp4" | b"m4v" | b"mov" | b"avi" | b"mkv") {
        2
    } else {
        0
    }
}

impl Thumb {
    pub const fn new() -> Self {
        Self {
            stage: S_IDLE,
            busy: false,
            ready: false,
            getm: false,
            get_busy: false,
            get_pos: 0,
            res: [0; RES_MAX],
            path: [0; 1100],
            fsize: 0,
            pos: 0,
            flags: 0,
            memo: Memo::new(),
            stage_ticks: [0; 4],
            done_ticks: None,
            key: NO_KEY,
            done: 0,
            len_ms: 0,
            key_t: 0,
            t_cur: 0,
            tries: 0,
            luma: [0; TW * TH],
            cfmt: ThumbFmt::NONE,
            rfmt: ThumbFmt::NONE,
            rgb: [0; CW * CH * 3],
            crect: (0, 0, 0, 0),
            dirty: false,
            t0: None,
            ticks: 0,
            stall_max: 0,
            dec_ms: 0,
            step_t0: None,
            in_dec: false,
            rec_pending: false,
            last_code: 0,
            hdr: [0; HDR_LEN],
            is_mv: false,
            mv: None,
            mv_off: 0,
            mv_len15: 0,
            last_fmt: 0,
            cache: ThumbCache::new(),
            ckey: Key::ZERO,
            ckey_ok: false,
            epoch0: 0,
            pf: false,
            pf_want: false,
            pf_arm: false,
            pf_base: 0,
            pf_k: 0,
            pf_pos: 0,
            pf_flags: 0,
            pf_dir: (0, 0),
            mp4_pf_ok: false,
            vseq: 0,
        }
    }

    /// 결과 캐시 자리를 단다 (`None`·빈 조각 = 캐시와 앞서 만들기 꺼짐)
    pub fn set_cache(&mut self, mem: Option<&'static mut [ThumbEnt]>) {
        self.cache.set_store(mem);
        self.pf = false;
        self.pf_want = false;
    }

    /// 캐시를 전부 무효로 (하드 카드 바꿈·가상 하드 마운트/내림)
    pub fn cache_clear(&mut self) {
        self.cache.clear();
    }

    /// 가상 하드 쓰기 번호를 알림 — 바뀌었으면(MSX 가 디스크에 씀) 다음 걸음에 캐시를 비움
    pub fn note_vhd_write(&mut self, seq: u32) {
        self.vseq = seq;
    }

    /// USB 상태 표시: 바뀜 번호(꽂기·빼기) + 호스트 있음
    fn stamp(dev: &VidDev<'_, '_>) -> u32 {
        u32::from(dev.usb.gen_no()) | u32::from(dev.avail) << 8
    }

    /// 지금 캐시에 든 개수·쓸 수 있는 칸 수 (시험용)
    pub fn cache_used(&self) -> (usize, usize) {
        (self.cache.used(), self.cache.capacity())
    }

    /// 끝난 MP4 요청의 단계별 프레임 수 (시험판 로그)
    pub fn take_stage_ticks(&mut self) -> Option<[u16; 4]> {
        self.done_ticks.take()
    }

    /// 앞서 만드는 중이거나 이어서 할 것이 남았나 (시험용)
    pub fn prefetching(&self) -> bool {
        self.pf || self.pf_want
    }

    /// 전원 투입·리셋·상태 불러온 뒤: 진행 중인 요청을 버림 (엔진 되돌리기는 `dirty` 로 미뤄 다음 틱·OPEN 이 함)
    pub fn reset(&mut self) {
        let dirty = self.dirty;
        self.stage = S_IDLE;
        self.busy = false;
        self.ready = false;
        self.getm = false;
        self.get_busy = false;
        self.get_pos = 0;
        self.set_result(ERR_NONE, 0);
        self.path.fill(0);
        self.fsize = 0;
        self.memo.clear();
        self.key = NO_KEY;
        self.done = 0;
        self.rec_pending = false;
        self.pf = false;
        self.pf_want = false;
        self.cache.clear();
        self.cfmt = ThumbFmt::NONE;
        self.dirty = dirty;
    }

    /// THUMBFMT(34h): 색 그림의 크기·색표. 다음 색 요청(31h)부터 쓰고, 지금 하는 요청은 받은 때의 모양 그대로 끝낸다.
    /// 앞의 것과 같으면 아무 일도 없고, 다르면 옛 모양으로 앞서 만들던 것만 버린다
    pub fn set_fmt(&mut self, args: &[u8; FMT_ARGS], eng: Option<&mut (dyn Mp4Engine + '_)>) {
        let f = ThumbFmt::from_args(args);
        if f == self.cfmt {
            return;
        }
        self.cfmt = f;
        self.pf_want = false;
        self.pf_arm = false;
        if self.pf {
            self.pf = false;
            self.stage = S_IDLE;
            self.sweep(eng);
        }
    }

    /// 24h 읽기의 bit0(바쁨)·bit7(결과 준비됨)
    pub fn status(&self) -> u8 {
        u8::from(self.busy) | if self.ready { 0x80 } else { 0 }
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    /// 25h 를 THUMBGET 결과로 읽는 중인가
    pub fn getting(&self) -> bool {
        self.getm
    }

    /// 다른 명령이 왔으면 THUMBGET 읽기를 끝냄
    pub fn end_get(&mut self) {
        self.getm = false;
    }

    /// THUMBGET(32h): 결과를 처음부터 읽기 시작. 결과 준비됨 비트는 꺼진다. 아직 진행 중이면 오류 15 만 내고 비트는 그대로
    pub fn get_begin(&mut self) {
        self.getm = true;
        self.get_pos = 0;
        self.get_busy = self.busy;
        if !self.busy {
            self.ready = false;
        }
    }

    /// THUMBGET 으로 25h 에서 다음 바이트
    pub fn get_byte(&mut self) -> u8 {
        let i = self.get_pos;
        if i >= RES_MAX {
            return 0;
        }
        self.get_pos += 1;
        if self.get_busy {
            return if i == 0 { ERR_PLAYING } else { 0 };
        }
        self.res[i]
    }

    /// 결과 칸을 비우고 코드·길이만 (그림은 [`Thumb::picture`])
    fn set_result(&mut self, code: u8, len15: u16) {
        self.res.fill(0);
        self.res[0] = code;
        self.res[1] = len15 as u8;
        self.res[2] = (len15 >> 8) as u8;
        self.last_code = code;
    }

    /// 줄여 둔 장면을 결과 칸 `out`(그림 자리, 0 으로 비운 것)에: 색 그림이면 색표 번호, 아니면 밝기 4비트
    fn picture(&self, rows: (u32, u32), out: &mut [u8]) {
        if self.flags & FL_COLOR != 0 {
            pack_color(&self.rgb, self.crect, &self.rfmt, self.flags & 2 != 0, out);
        } else {
            pack(&self.luma, rows, self.flags, out);
        }
    }

    /// 재생 중이라 거절 (엔진을 건드리지 않음)
    pub fn reject_playing(&mut self) {
        self.stage = S_IDLE;
        self.busy = false;
        self.ready = true;
        self.set_result(ERR_PLAYING, 0);
    }

    /// 엔진에 남긴 것(열림·`set_raw`·`soft_read`)을 되돌림
    fn sweep(&mut self, eng: Option<&mut (dyn Mp4Engine + '_)>) {
        if self.dirty
            && let Some(e) = eng
        {
            e.close();
            e.set_raw(false);
            e.set_soft_read(false);
            self.dirty = false;
        }
        self.memo.clear();
        self.key = NO_KEY;
        self.done = 0;
    }

    /// 취소 (OPEN·STOP·RESET·THUMBABORT·새 THUMB): 진행 중인 것을 버리고 엔진을 되돌림. 결과는 "없음/취소됨"(16), 준비됨 비트는 꺼짐
    pub fn cancel(&mut self, eng: Option<&mut (dyn Mp4Engine + '_)>) {
        self.stage = S_IDLE;
        self.busy = false;
        self.ready = false;
        self.rec_pending = false;
        self.pf = false; // 앞서 만들던 것도 같이 멈춤 (이어서 할 것도 버림)
        self.pf_want = false;
        self.sweep(eng);
        self.set_result(ERR_NONE, 0);
    }

    /// OPEN·STOP 이 옴: 진행 중이면 취소(결과 16), 아니면 엔진에 남은 것만 되돌림 — 이미 끝나 읽기를 기다리는 결과는 지우지 않는다
    pub fn interrupt(&mut self, eng: Option<&mut (dyn Mp4Engine + '_)>) {
        if self.busy {
            self.cancel(eng);
        } else {
            self.pf = false; // 재생이 시작되면 앞서 만들기는 즉시 멈추고 이어서 하지도 않음 (결과·준비됨 비트는 그대로)
            self.pf_want = false;
            self.sweep(eng);
        }
    }

    /// 끝냄 (성공 `code` 0 이면 `luma` 를 그림으로): 엔진을 되돌리고 준비됨. 앞서 만들던 것이면 결과는 캐시에만 넣고 MSX 가 보는 것(준비됨·결과·바쁨)은 건드리지 않음
    fn finish(&mut self, code: u8, rows: (u32, u32), eng: Option<&mut (dyn Mp4Engine + '_)>) {
        let len15 = if self.is_mv { self.mv_len15 } else { (u64::from(self.len_ms) * 15 / 1000).min(65535) as u16 };
        let cost = match (self.t0, self.step_t0) {
            (Some(a), Some(b)) => b.wrapping_sub(a),
            _ => 0,
        };
        let cacheable = code == 0 && self.ckey_ok && self.cache.epoch() == self.epoch0;
        self.sweep(eng);
        self.stage = S_IDLE;
        if self.pf {
            self.pf = false;
            if cacheable
                && let Some(slot) = self.cache.victim()
            {
                let mut cache = core::mem::take(&mut self.cache);
                if let Some(buf) = cache.begin_fill(slot) {
                    buf.fill(0);
                    buf[1] = len15 as u8;
                    buf[2] = (len15 >> 8) as u8;
                    self.picture(rows, &mut buf[3..]);
                    cache.commit(slot, &self.ckey, self.step_t0, cost);
                }
                self.cache = cache;
            }
            if code == ERR_READ || code == ERR_TIMEOUT {
                self.pf_want = false; // USB 가 안 읽히면 더 이어 가지 않음
            }
            #[cfg(feature = "usb-route")]
            diag::prefetched(cost, code == 0); // [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨
            return;
        }
        self.busy = false;
        self.ready = true;
        if code == 0 {
            self.set_result(0, len15);
            let mut res = core::mem::replace(&mut self.res, [0; RES_MAX]);
            self.picture(rows, &mut res[3..]);
            self.res = res;
            if !self.is_mv {
                self.mp4_pf_ok = self.t0.is_some() && self.stall_max <= PF_MP4_STALL_MS; // 이 영상 형식이 얼마나 오래 멈추게 하는지로 MP4 앞서 만들기를 허락
            }
            if cacheable
                && let Some(slot) = self.cache.victim()
            {
                let key = self.ckey;
                if let Some(buf) = self.cache.begin_fill(slot) {
                    buf.copy_from_slice(&self.res);
                    self.cache.commit(slot, &key, self.step_t0, cost);
                }
            }
        } else {
            self.set_result(code, 0);
        }
        self.pf_want = self.pf_arm && self.cache.capacity() > 0 && code != ERR_READ && code != ERR_TIMEOUT;
        self.rec_pending = true;
    }

    /// 새 요청 (31h): 인자 6바이트 = f(2, OPEN 과 같음) + it(2) + 위치(1) + 플래그(1).
    /// 경로는 **요청 때** 정한다(그 뒤 LIST 가 바뀌어도 이 요청의 항목이 그대로). 디스크 파일은 `disk` = (드라이브, SETPATH 로 받은 경로) — `None` 이면 오류 8.
    /// 오류는 바로 결과로(준비됨). 이미 하는 중이면 옛 것을 버리고 이것으로. 같은 요청의 결과가 캐시에 있으면 계산 없이 바로 준비됨.
    /// 앞서 만들던 것이 바로 이 요청이면 버리지 않고 이어받는다
    pub fn start(&mut self, dev: &mut VidDev<'_, '_>, disk: Option<(u8, &[u8])>, args: &[u8; 6]) {
        let f = u16::from(args[0]) | u16::from(args[1]) << 8;
        let it = usize::from(args[2]) | usize::from(args[3]) << 8;
        let (pos, flags) = (args[4], args[5]);
        self.cache.sync(Self::stamp(dev), self.vseq);
        let color = flags & FL_COLOR != 0;
        if color && !self.cfmt.ok() {
            // 34h 를 받은 적이 없거나 크기가 범위 밖
            self.cancel(dev.mp4.as_deref_mut());
            self.pf_arm = false;
            self.ready = true;
            self.set_result(MP4E_SCREEN, 0);
            return;
        }
        let fmt = if color { self.cfmt } else { ThumbFmt::NONE };
        let sig = if color { fmt.sig() } else { 0 };
        let mut tmp = [0u8; 1100];
        let resolved: Result<u32, u8> = if f == 0xFFFD {
            match disk.filter(|_| dev.host.has_disk()) {
                None => Err(ERR_DISK),
                Some((drv, dp)) => match dev.host.disk_find(usize::from(drv), dp, &mut tmp) {
                    DiskFind::Host(_, sz) => Ok(sz),
                    DiskFind::Missing => Err(ERR_DISK),
                    DiskFind::NotVhd => Err(ERR_NOTVHD),
                },
            }
        } else if f == 0xFFFF {
            if dev.avail {
                let sep = dev.host.sep();
                dev.usb.entry_file(it, sep, &mut tmp).ok_or(ERR_READ)
            } else {
                Err(ERR_READ)
            }
        } else {
            Err(ERR_READ)
        };
        let key = resolved.ok().map(|sz| key_of(&tmp[..slen(&tmp)], sz, pos, flags, sig));
        if self.pf && key == Some(self.ckey) && self.cache.epoch() == self.epoch0 {
            // 앞서 만들던 바로 그 요청 — 하던 걸음을 이어 이 요청의 결과로 삼는다 (버리고 처음부터 하지 않음).
            // 그 사이 USB 가 바뀌었거나(캐시 세대가 달라짐) 하면 옛 머리·메모를 믿지 않고 아래에서 취소 후 새로 시작
            self.ready = false;
            // 시간 초과·진단 셈은 이 요청이 들어온 때부터 새로 (앞서 만들던 시간은 이 요청 몫이 아님)
            self.t0 = dev.host.now_ms();
            self.ticks = 0;
            self.stall_max = 0;
            self.dec_ms = 0;
            self.set_result(ERR_NONE, 0);
            self.pf = false;
            self.pf_want = false;
            self.busy = true;
            self.flags = flags;
            self.arm_chain(dev, f, it, pos, flags, &tmp);
            #[cfg(feature = "usb-route")]
            diag::miss(true); // [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨
            return;
        }
        self.cancel(dev.mp4.as_deref_mut());
        self.pos = pos;
        self.flags = flags;
        self.rfmt = fmt;
        self.len_ms = 0;
        self.is_mv = false;
        self.mv = None;
        self.mv_len15 = 0;
        self.last_fmt = 0;
        self.ckey_ok = false;
        self.pf_arm = false;
        let fail = |t: &mut Self, code: u8| {
            t.ready = true;
            t.set_result(code, 0);
        };
        let fsize = match resolved {
            Ok(sz) => sz,
            Err(code) => {
                fail(self, code);
                return;
            }
        };
        let key = key_of(&tmp[..slen(&tmp)], fsize, pos, flags, sig);
        self.arm_chain(dev, f, it, pos, flags, &tmp);
        let now = dev.host.now_ms();
        if let Some(i) = self.cache.find(&key, now)
            && let Some(r) = self.cache.res(i)
        {
            // 캐시 적중: 계산 없이 바로 준비됨 (재생 뒤 목록 복귀가 즉시)
            self.res.copy_from_slice(r);
            self.last_code = 0;
            self.ready = true;
            self.pf_want = self.pf_arm && self.cache.capacity() > 0;
            #[cfg(feature = "usb-route")]
            diag::hit(self.cache.cost(i)); // [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨
            return;
        }
        #[cfg(feature = "usb-route")]
        diag::miss(false); // [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨
        self.path = tmp;
        self.fsize = fsize;
        self.ckey = key;
        self.ckey_ok = true;
        self.epoch0 = self.cache.epoch();
        if (self.fsize as usize) < HDR_LEN {
            // 머리조차 없는 파일은 MV 일 수 없음 — MP4 길로 (해독기가 없으면 그 오류)
            if dev.mp4.is_none() {
                fail(self, MP4E_NODECODER);
                return;
            }
            self.stage = S_OPEN;
        } else {
            self.stage = S_HDR; // 먼저 머리를 읽어 MV 인지 본다
        }
        self.busy = true;
        self.memo.clear();
        self.key = NO_KEY;
        self.done = 0;
        self.ticks = 0;
        self.stall_max = 0;
        self.dec_ms = 0;
        self.t0 = dev.host.now_ms();
    }

    /// 이 요청이 LIST 항목(`f` = FFFFh)이면 같은 폴더의 다음 항목들을 이어서 만들 준비 (기준 항목·위치·플래그·폴더). 디스크 파일 요청은 폴더를 몰라 앞서 만들지 않음
    fn arm_chain(&mut self, dev: &VidDev<'_, '_>, f: u16, it: usize, pos: u8, flags: u8, path: &[u8]) {
        self.pf_arm = f == 0xFFFF;
        if self.pf_arm {
            self.pf_base = it;
            self.pf_k = 0;
            self.pf_pos = pos;
            self.pf_flags = flags;
            self.pf_dir = dir_hash(&path[..slen(path)], dev.host.sep());
        }
    }

    /// 앞서 만들기 한 건을 시작: 기준 항목 다음부터 같은 폴더의 항목 중 아직 캐시에 없는 첫 파일. 더 없으면 끝
    fn pf_begin(&mut self, dev: &mut VidDev<'_, '_>) {
        if self.cache.capacity() == 0 || !dev.avail || dev.host.nb_chunk() == 0 {
            self.pf_want = false; // 캐시 자리가 없거나, 기다리지 않는 읽기가 없는 판(코어 1개)에서는 앞서 만들지 않음 — 읽는 동안 MSX 가 멈추므로
            return;
        }
        let sep = dev.host.sep();
        let now = dev.host.now_ms();
        loop {
            if self.pf_k >= PF_AHEAD {
                self.pf_want = false;
                return;
            }
            self.pf_k += 1;
            let it = self.pf_base + usize::from(self.pf_k);
            let Some(sz) = (it <= 0xFFFF).then(|| dev.usb.entry_file(it, sep, &mut self.path)).flatten() else {
                self.pf_want = false; // 목록 끝(또는 폴더) — 이 아래는 없음
                return;
            };
            let n = slen(&self.path);
            if dir_hash(&self.path[..n], sep) != self.pf_dir {
                self.pf_want = false; // 그 사이 LIST 가 다른 폴더로 바뀜
                return;
            }
            let kind = ext_kind(&self.path[..n]);
            if kind == 0 || (kind == 2 && !self.mp4_pf_ok) || (sz as usize) < HDR_LEN {
                continue;
            }
            let sig = if self.pf_flags & FL_COLOR != 0 { self.rfmt.sig() } else { 0 };
            let key = key_of(&self.path[..n], sz, self.pf_pos, self.pf_flags, sig);
            if self.cache.has(&key, now) {
                continue;
            }
            if self.cache.victim().is_none() {
                self.pf_want = false;
                return;
            }
            self.pf = true;
            self.stage = S_HDR;
            self.fsize = sz;
            self.pos = self.pf_pos;
            self.flags = self.pf_flags;
            self.len_ms = 0;
            self.is_mv = false;
            self.mv = None;
            self.mv_len15 = 0;
            self.last_fmt = 0;
            self.ckey = key;
            self.ckey_ok = true;
            self.epoch0 = self.cache.epoch();
            self.memo.clear();
            self.key = NO_KEY;
            self.done = 0;
            self.ticks = 0;
            self.stall_max = 0;
            self.dec_ms = 0;
            self.t0 = now;
            return;
        }
    }

    /// 프레임 끝마다 한 단계. 쉬는 중이면 엔진에 남은 것만 되돌림 (재생 중에는 부르지 않는다)
    /// `mvbuf` = MV 프레임을 읽을 칸 (재생 중이 아닐 때 `MmVid::mvf` 를 빌려 줌, 49184 바이트 이상)
    pub fn step(&mut self, dev: &mut VidDev<'_, '_>, mvbuf: &mut [u8]) {
        self.cache.sync(Self::stamp(dev), self.vseq);
        if !self.busy && !self.pf {
            if self.dirty {
                self.sweep(dev.mp4.as_deref_mut());
            }
            if self.pf_want {
                self.pf_begin(dev); // 요청이 끝난 뒤의 틈: 다음 항목 하나를 시작 (걸음은 다음 프레임부터)
            }
            return;
        }
        let was_pf = self.pf;
        usb_route(ROUTE_THUMB); // 시험판 길 이름표
        self.step_t0 = dev.host.now_ms();
        self.ticks += 1;
        self.in_dec = false;
        let late = match (self.t0, self.step_t0) {
            (Some(a), Some(b)) => b.wrapping_sub(a) >= TIMEOUT_MS,
            _ => self.ticks >= TIMEOUT_TICKS,
        };
        if late {
            self.finish(ERR_TIMEOUT, (0, 0), dev.mp4.as_deref_mut());
        } else {
            self.one(dev, mvbuf);
        }
        usb_route(0);
        if let (Some(a), Some(b)) = (self.step_t0, dev.host.now_ms()) {
            let d = b.wrapping_sub(a);
            self.stall_max = self.stall_max.max(d);
            if self.in_dec {
                self.dec_ms += d;
            }
            if was_pf && !self.is_mv && d > PF_MP4_STALL_MS {
                self.mp4_pf_ok = false; // 앞서 만든 MP4 한 걸음이 너무 길었음 — 다음 실제 MP4 요청이 가벼웠다고 보일 때까지 MP4 는 앞서 만들지 않음
            }
        }
        if self.rec_pending {
            self.rec_pending = false;
            #[cfg(feature = "usb-route")]
            {
                let total = match (self.t0, dev.host.now_ms()) {
                    (Some(a), Some(b)) => b.wrapping_sub(a),
                    _ => 0,
                };
                diag::record(total, self.stall_max, self.dec_ms, self.ticks, self.last_code, self.last_fmt);
            }
        }
    }

    /// MV 요청의 걸음들 (S_HDR·S_MVRD·S_MVPX): 해독기를 쓰지 않음
    fn one_mv(&mut self, dev: &mut VidDev<'_, '_>, mvbuf: &mut [u8]) {
        let host: &mut dyn UsbHost = &mut *dev.host;
        let (mut pend, mut fail) = (false, false);
        match self.stage {
            S_HDR => {
                let ok = {
                    let mut rd = ThumbRd { host, path: &self.path, key: &mut self.key, done: &mut self.done, pending: &mut pend, failed: &mut fail };
                    rd.read(0, &mut self.hdr)
                };
                if !ok {
                    if fail || !pend {
                        self.finish(ERR_READ, (0, 0), dev.mp4.as_deref_mut());
                    }
                    return; // 읽기가 아직 — 다음 프레임에 이어 받음
                }
                let h = &self.hdr;
                if &h[..8] != b"MMCSD_MV" {
                    // MV 가 아님 → MP4 길 (해독기 없으면 그 오류)
                    if dev.mp4.is_none() {
                        self.finish(MP4E_NODECODER, (0, 0), None);
                    } else if self.pf && !self.mp4_pf_ok {
                        self.finish(ERR_NOSCENE, (0, 0), dev.mp4.as_deref_mut()); // MP4 는 앞서 만들 만큼 가볍지 않음 — 버림
                    } else {
                        self.stage = S_OPEN;
                    }
                    return;
                }
                let letter = crate::mmvid::mv_header_letter(h).to_ascii_uppercase();
                let Some(fmt) = mv_fmt(letter) else {
                    self.finish(ERR_NOSCENE, (0, 0), dev.mp4.as_deref_mut()); // 모르는 MV 형식은 "못 만듦"
                    return;
                };
                let fit = if self.fsize > MV_HDR { (self.fsize - MV_HDR) / fmt.fsz } else { 0 };
                let mut n = u32::from(h[0x18]) | u32::from(h[0x19]) << 8 | u32::from(h[0x1A]) << 16 | u32::from(h[0x1B]) << 24;
                if n == 0 || n > fit {
                    n = fit;
                }
                if n == 0 {
                    self.finish(ERR_READ, (0, 0), dev.mp4.as_deref_mut()); // 프레임이 하나도 없음
                    return;
                }
                let idx = (u64::from(n) * u64::from(self.pos) / 256).min(u64::from(n - 1)) as u32;
                let k = if fmt.k_def == 1 { 1 } else if h[0x20] != 0 { u32::from(h[0x20]) } else { u32::from(fmt.k_def) };
                self.mv_len15 = (u64::from(n) * u64::from(k)).min(65535) as u16;
                self.mv_off = MV_HDR.wrapping_add(idx.wrapping_mul(fmt.fsz));
                self.mv = Some(fmt);
                self.is_mv = true;
                self.last_fmt = letter;
                self.key = NO_KEY;
                self.done = 0;
                self.stage = S_MVRD;
            }
            S_MVRD => {
                let Some(fmt) = self.mv else {
                    self.finish(ERR_NOSCENE, (0, 0), dev.mp4.as_deref_mut());
                    return;
                };
                let Some(buf) = mvbuf.get_mut(..fmt.rd) else {
                    self.finish(ERR_NOSCENE, (0, 0), dev.mp4.as_deref_mut());
                    return;
                };
                let ok = {
                    let mut rd = ThumbRd { host, path: &self.path, key: &mut self.key, done: &mut self.done, pending: &mut pend, failed: &mut fail };
                    rd.read(self.mv_off, buf)
                };
                if ok {
                    self.stage = S_MVPX;
                } else if fail || !pend {
                    self.finish(ERR_READ, (0, 0), dev.mp4.as_deref_mut());
                }
            }
            _ => {
                // S_MVPX: 줄이기 (쪼갤 필요 없는 짧은 계산)
                self.in_dec = true;
                let (Some(fmt), letterbox) = (self.mv, self.flags & 1 != 0) else {
                    self.finish(ERR_NOSCENE, (0, 0), dev.mp4.as_deref_mut());
                    return;
                };
                if self.flags & FL_COLOR != 0 {
                    match mv_rgb(&fmt, mvbuf, &mut self.rgb, u32::from(self.rfmt.w), u32::from(self.rfmt.h), letterbox) {
                        Some(r) => {
                            self.crect = r;
                            self.stage = S_COLOR;
                        }
                        None => self.finish(ERR_NOSCENE, (0, 0), dev.mp4.as_deref_mut()),
                    }
                    return;
                }
                match mv_luma(&fmt, mvbuf, &mut self.luma, TW as u32, TH as u32, letterbox) {
                    Some(rows) => self.finish(0, rows, dev.mp4.as_deref_mut()),
                    None => self.finish(ERR_NOSCENE, (0, 0), dev.mp4.as_deref_mut()),
                }
            }
        }
    }

    fn one(&mut self, dev: &mut VidDev<'_, '_>, mvbuf: &mut [u8]) {
        if matches!(self.stage, S_HDR | S_MVRD | S_MVPX) {
            self.one_mv(dev, mvbuf);
            return;
        }
        if self.stage == S_COLOR {
            self.finish(0, (0, 0), dev.mp4.as_deref_mut()); // 색 고르기 (엔진의 그림은 이미 줄여 두었음)
            return;
        }
        let host: &mut dyn UsbHost = &mut *dev.host;
        let Some(eng) = dev.mp4.as_deref_mut() else {
            self.finish(MP4E_NODECODER, (0, 0), None);
            return;
        };
        let (mut pend, mut fail) = (false, false);
        let k = match self.stage {
            S_OPEN => 0,
            S_SEEK => 1,
            S_DEC => 2,
            _ => 3,
        };
        self.stage_ticks[k] = self.stage_ticks[k].saturating_add(1);
        match self.stage {
            S_OPEN => {
                self.dirty = true;
                let e = {
                    let mut rd = ThumbRd { host, path: &self.path, key: &mut self.key, done: &mut self.done, pending: &mut pend, failed: &mut fail };
                    eng.open_memo(&mut rd, &mut self.memo, self.fsize, 5, 192, 0, 0, 0)
                };
                if e == 0 {
                    self.memo.clear(); // 빌린 칸을 이제 해독이 씀
                    eng.set_raw(true);
                    eng.set_soft_read(true);
                    self.len_ms = eng.len_ms();
                    self.stage = S_SEEK;
                    return;
                }
                if pend && !fail {
                    return; // 읽기가 아직 — 다음 프레임에 열기를 처음부터 (받은 덩어리는 기억됨)
                }
                let code = if fail {
                    ERR_READ
                } else if e == MP4E_PROFILE {
                    mp4info::lim_error_from_why(eng.why())
                } else {
                    e
                };
                self.finish(code, (0, 0), Some(eng));
            }
            S_SEEK => {
                let t = (u64::from(self.len_ms) * u64::from(self.pos) / 256) as u32;
                let mut rd = ThumbRd { host, path: &self.path, key: &mut self.key, done: &mut self.done, pending: &mut pend, failed: &mut fail };
                self.key_t = eng.seek(&mut rd, t);
                self.t_cur = self.key_t;
                self.tries = 0;
                self.stage = S_DEC;
            }
            S_DEC => {
                self.in_dec = true;
                let r = {
                    let mut rd = ThumbRd { host, path: &self.path, key: &mut self.key, done: &mut self.done, pending: &mut pend, failed: &mut fail };
                    eng.frame(&mut rd, self.t_cur, 0)
                };
                if r > 0 {
                    self.stage = S_SCALE;
                    return;
                }
                if fail {
                    self.finish(ERR_READ, (0, 0), Some(eng));
                    return;
                }
                if pend {
                    return; // 샘플 읽기가 아직 — 같은 호출을 다음 프레임에 (엔진이 그 샘플에서 멈춰 있음)
                }
                self.tries += 1;
                if r < 0 || self.tries > MAX_TRIES {
                    self.finish(ERR_NOSCENE, (0, 0), Some(eng));
                } else {
                    self.t_cur = self.key_t + TRY_STEP_MS * u32::from(self.tries);
                }
            }
            S_SCALE => {
                let letterbox = self.flags & 1 != 0;
                if self.flags & FL_COLOR != 0 {
                    match eng.rgb_thumb(&mut self.rgb, u32::from(self.rfmt.w), u32::from(self.rfmt.h), letterbox) {
                        Some(r) => {
                            self.done_ticks = Some(core::mem::take(&mut self.stage_ticks));
                            self.crect = r;
                            self.stage = S_COLOR;
                        }
                        None => self.finish(ERR_NOSCENE, (0, 0), Some(eng)),
                    }
                    return;
                }
                match eng.luma_thumb(&mut self.luma, TW as u32, TH as u32, letterbox) {
                    Some(rows) => {
                        self.done_ticks = Some(core::mem::take(&mut self.stage_ticks));
                        self.finish(0, rows, Some(eng));
                    }
                    None => self.finish(ERR_NOSCENE, (0, 0), Some(eng)),
                }
            }
            _ => self.finish(MP4E_DECODE, (0, 0), Some(eng)),
        }
    }
}

impl Default for Thumb {
    fn default() -> Self {
        Self::new()
    }
}

/// 밝기 면(점마다 0~255, 112×32) → 4비트 그림 1792 바이트. `rows` = 그림이 있는 줄 범위(레터박스 밖은 0 = 검정).
/// 대비 자동 조정(플래그 bit1 이 0): 그림 영역의 밝기 분포에서 아래 2 %·위 2 % 를 잘라 0~15 로 늘림(밝기 차가 24 미만인 평평한 장면은 늘리지 않음). 끔이면 영상 밝기 범위(16~235)를 0~15 로 그대로
pub fn pack(luma: &[u8], rows: (u32, u32), flags: u8, out: &mut [u8]) {
    let (r0, r1) = (rows.0 as usize, (rows.1 as usize).min(TH));
    let mut hist = [0u16; 256];
    for &v in &luma[r0 * TW..r1 * TW] {
        hist[usize::from(v)] += 1;
    }
    let n = ((r1 - r0) * TW) as u32;
    let pct = |p: u32| -> u8 {
        let want = (n * p / 100).max(1);
        let mut acc = 0u32;
        for (i, &c) in hist.iter().enumerate() {
            acc += u32::from(c);
            if acc >= want {
                return i as u8;
            }
        }
        255
    };
    let (lo, hi) = if flags & 2 == 0 { (u32::from(pct(2)), u32::from(pct(98))) } else { (0, 0) };
    let stretch = hi >= lo + 24;
    out[..PIC_BYTES].fill(0);
    for y in r0..r1 {
        for x in 0..TW {
            let v = u32::from(luma[y * TW + x]);
            let v8 = if stretch { (v.clamp(lo, hi) - lo) * 255 / (hi - lo) } else { (v.clamp(16, 235) - 16) * 255 / 219 };
            let v4 = ((v8 * 15 + 127) / 255) as u8;
            let p = y * TW + x;
            if p & 1 == 0 {
                out[p / 2] |= v4 << 4;
            } else {
                out[p / 2] |= v4;
            }
        }
    }
}

/// 시험판(`diag`)에서 요청 한 건의 총 시간·MSX 가 멈춘 시간을 재어 두는 곳 — `shell` 의 부팅 기록이 한 줄로 적는다
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨
#[cfg(feature = "usb-route")]
pub mod diag {
    use core::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);
    static SAID: AtomicU32 = AtomicU32::new(0);
    static TOTAL_MS: AtomicU32 = AtomicU32::new(0);
    static STALL_MS: AtomicU32 = AtomicU32::new(0);
    static DEC_MS: AtomicU32 = AtomicU32::new(0);
    static TICKS: AtomicU32 = AtomicU32::new(0);
    static CODE: AtomicU32 = AtomicU32::new(0);
    static FMT: AtomicU32 = AtomicU32::new(0);

    /// 한 요청의 결과: 총 시간(ms)·한 걸음에 MSX 가 멈춘 가장 긴 시간(ms)·해독 걸음들의 합(ms)·걸린 프레임 수·결과 코드
    #[derive(Clone, Copy, Debug)]
    pub struct Rec {
        pub n: u32,
        pub total_ms: u32,
        pub stall_ms: u32,
        pub dec_ms: u32,
        pub ticks: u32,
        pub code: u8,
        /// MV 형식 글자 ('2'·'5'·…·'C'), MP4 등 그 밖은 0
        pub fmt: u8,
    }

    pub(super) fn record(total_ms: u32, stall_ms: u32, dec_ms: u32, ticks: u32, code: u8, fmt: u8) {
        FMT.store(u32::from(fmt), Ordering::Relaxed);
        TOTAL_MS.store(total_ms, Ordering::Relaxed);
        STALL_MS.store(stall_ms, Ordering::Relaxed);
        DEC_MS.store(dec_ms, Ordering::Relaxed);
        TICKS.store(ticks, Ordering::Relaxed);
        CODE.store(u32::from(code), Ordering::Relaxed);
        SEQ.fetch_add(1, Ordering::Release);
    }

    static C_SEQ: AtomicU32 = AtomicU32::new(0);
    static C_SAID: AtomicU32 = AtomicU32::new(0);
    static C_HIT: AtomicU32 = AtomicU32::new(0);
    static C_MISS: AtomicU32 = AtomicU32::new(0);
    static C_ADOPT: AtomicU32 = AtomicU32::new(0);
    static C_PF: AtomicU32 = AtomicU32::new(0);
    static C_PF_MS: AtomicU32 = AtomicU32::new(0);
    static C_PF_FAIL: AtomicU32 = AtomicU32::new(0);
    static C_SAVED_MS: AtomicU32 = AtomicU32::new(0);

    /// 결과 캐시 셈: 적중·못 찾음·앞서 만들기가 이어받아진 수·앞서 만든 수(와 걸린 합 ms)·못 만든 수·적중으로 아낀 시간 합(ms, 그 항목을 만들 때 걸린 시간)
    #[derive(Clone, Copy, Debug)]
    pub struct CacheRec {
        pub hit: u32,
        pub miss: u32,
        pub adopted: u32,
        pub prefetch: u32,
        pub prefetch_ms: u32,
        pub prefetch_fail: u32,
        pub saved_ms: u32,
    }

    pub(super) fn hit(cost_ms: u32) {
        C_HIT.fetch_add(1, Ordering::Relaxed);
        C_SAVED_MS.fetch_add(cost_ms, Ordering::Relaxed);
        C_SEQ.fetch_add(1, Ordering::Release);
    }

    pub(super) fn miss(adopted: bool) {
        C_MISS.fetch_add(1, Ordering::Relaxed);
        if adopted {
            C_ADOPT.fetch_add(1, Ordering::Relaxed);
        }
        C_SEQ.fetch_add(1, Ordering::Release);
    }

    pub(super) fn prefetched(cost_ms: u32, ok: bool) {
        if ok {
            C_PF.fetch_add(1, Ordering::Relaxed);
            C_PF_MS.fetch_add(cost_ms, Ordering::Relaxed);
        } else {
            C_PF_FAIL.fetch_add(1, Ordering::Relaxed);
        }
        C_SEQ.fetch_add(1, Ordering::Release);
    }

    /// 캐시 셈이 바뀌었으면 그 누적값 (없으면 `None`)
    pub fn take_cache() -> Option<CacheRec> {
        let n = C_SEQ.load(Ordering::Acquire);
        if n == C_SAID.load(Ordering::Relaxed) {
            return None;
        }
        C_SAID.store(n, Ordering::Relaxed);
        Some(CacheRec {
            hit: C_HIT.load(Ordering::Relaxed),
            miss: C_MISS.load(Ordering::Relaxed),
            adopted: C_ADOPT.load(Ordering::Relaxed),
            prefetch: C_PF.load(Ordering::Relaxed),
            prefetch_ms: C_PF_MS.load(Ordering::Relaxed),
            prefetch_fail: C_PF_FAIL.load(Ordering::Relaxed),
            saved_ms: C_SAVED_MS.load(Ordering::Relaxed),
        })
    }

    /// 아직 안 적은 마지막 요청 결과 (없으면 `None`)
    pub fn take() -> Option<Rec> {
        let n = SEQ.load(Ordering::Acquire);
        if n == SAID.load(Ordering::Relaxed) {
            return None;
        }
        SAID.store(n, Ordering::Relaxed);
        Some(Rec {
            n,
            total_ms: TOTAL_MS.load(Ordering::Relaxed),
            stall_ms: STALL_MS.load(Ordering::Relaxed),
            dec_ms: DEC_MS.load(Ordering::Relaxed),
            ticks: TICKS.load(Ordering::Relaxed),
            code: CODE.load(Ordering::Relaxed) as u8,
            fmt: FMT.load(Ordering::Relaxed) as u8,
        })
    }
}
