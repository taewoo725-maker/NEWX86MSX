// made in Kim.T.W. 수정일 : 2026-12-30
//! X86 Multimedia 의 영상 쪽 (9.0.23 `src/mmvid.c`·`mmvid.h`) — I/O 24h~27h. 규격: 쓰기 24h 명령 · 25h 글자 줄 자료 · 26h 인자(차례로), 읽기 24h 상태 · 25h 결과 바이트(차례로) · 26h/27h 위치(1/15초).
//!   명령 01 IDENT('X','V','D',01h + 능력) 10 LIST 11 OPEN 03 PLAY 04 PAUSE 05 STOP 06 SEEK 07 VOL 08 INFO 09 POS 0D OVL 0E OVLON 30 TEXT, 02 EXTCAP 31 THUMB 32 THUMBGET 33 THUMBABORT([`crate::mmthumb`]), 그리고 USB 직접 접근 20h~29h([`crate::mmusb`]).
//!
//! **이 판이 하는 것**: 영상 파일 MV2(SCREEN 2)·MV5/MV8/MVC(SCREEN 5·8·12, 머리 `MMCSD_MV`)를 USB 에서 직접 읽어 VRAM 에 쓰고 소리 칸(MP3 조각)을 소리 쪽 FIFO 에 먹이며 재생·일시정지·찾기·글자 줄(OVL)·파란 표시줄을 낸다.
//! MP4/MOV/M4V/AVI 는 상자 구조만 읽어(`mp4info`·`avi`) INFO·오류 코드를 주고, 열기는 크기·프로파일·화면 검사까지 9.0.23 과 같이 한 뒤 해독기([`Mp4Engine`], Baseline·Main/High)로 푼다. 해독기가 없는 판(`mp4: None`)은 **오류 5**(해독기 없음).
//! IDENT 능력의 MP4 비트(08h)는 해독기가 있을 때만 켠다.
//! 9.0.23 의 호스트 폴더 방식(`MmHost.list`)은 실제 커널이 `list = 0` 으로 두므로(`tests/mmreal.c`) LIST(10h)는 항상 "목록 끝", 폴더 번호 OPEN 은 오류 — 영상은 USB 직접 접근(P0P1 = FFFFh)으로 연다.
//! MSX 디스크 파일 열기(P0P1 = FFFDh, SETPATH 2Ah)는 호스트가 [`UsbHost::disk_find`] 를 내줄 때(가상 하드 폴더) 동작하고, 플로피·하드 이미지 안 파일은 오류 9 이다. 진단 흔적(`crumb`)·시간 재기는 이 판에 없다. MP4·MOV·AVI 는 해독기([`Mp4Engine`])가 있으면 재생하고, Gfx9000(V9990)이 있으면 화면 13·14 로 V9990 에 내보낸다([`crate::mmv9`]).

use crate::mmbar::{self, BarState};
use crate::mmcart::{self, CartScreen};
use crate::mmplay::Mp4Engine;
use crate::mmthumb::{self, Thumb};
use crate::mp4conv::Duo;
use crate::mmv9::{self, V9Out, V9Prev};
use crate::v9990::V9990;
use crate::mmtext::{self, TextFont};
use crate::mmusb::{DiskFind, MmUsb, UsbHost, ROUTE_VID_DRAW, ROUTE_VID_FEED, usb_route};
use crate::mp4info::{self, MP4E_NODECODER, MP4E_NOMOOV, MP4E_NONE, MP4E_PROFILE, MP4E_READ, MP4E_SCREEN, MP4E_TOOBIG, Mp4Info, Mp4Read};
use crate::mvsnd::{FIFO_SIZE, MvSnd};
use crate::vdp::Vdp;

const MV2_HDR: u32 = 0x4000;
const MV2_FRAME: u32 = 0x4000;
const MV2_VID: usize = 0x3020;
const MV2_SND: u32 = 0x3200;
/// OPEN 의 P4 = 16 "SUPERIMPOSE": VRAM 출력·상태·명령은 P4 = 5 와 똑같고, 셸이 원래 화질 그림을 겹치는 것만 다름
pub const P4_SUPER: u8 = 16;
/// 소리를 위치보다 이만큼 앞(프레임)까지 먹여 둠 (3초)
const AHEAD: u32 = 45;
/// 한 프레임 끝에 먹이는 최대 프레임 수 (USB 읽기 시간 제한)
const FEED_MAX: u32 = 8;
/// 이만큼 먹인 뒤 소리를 시작 (끊김 없이)
const START_MIN: u32 = 10;
const VRAM: usize = 131_072;

const ST_OVLOK: u8 = 2;
const ST_END: u8 = 4;
const ST_ERR: u8 = 8;
const ST_LISTEND: u8 = 16;
const ST_PLAY: u8 = 32;
const ST_PAUSE: u8 = 64;
/// 영상 썸네일(31h): bit0 = 요청 처리 중, bit7 = 결과 준비됨 (THUMBGET 으로 읽거나 새 요청·취소가 오면 꺼짐)
const ST_TBUSY: u8 = 1;
const ST_TREADY: u8 = 0x80;

/// MSX 디스크 파일을 못 읽음 (경로를 못 받았거나 그런 파일이 없음)
const MMV_DISKERR: u8 = 8;
/// 가상 하드 폴더가 아닌 드라이브 (플로피·하드 이미지·디스크 없음·없는 글자): 가상 하드 폴더에서만 동작
const MMV_DISKNOTVHD: u8 = 9;

/// 글자 줄이 쓰는 초록 (3비트 RGB)
const OV_GREEN_R: i32 = 0;
const OV_GREEN_G: i32 = 6;
const OV_GREEN_B: i32 = 2;
/// YJK: 켜진 점 Y = 8 (위 5비트), 아래 3비트는 J·K 조각이 들어갈 자리
const OV_YJK_LIT_Y: i32 = 0x40;
/// SCREEN 8 (GRB 3-3-2): G = 7, R = B = 0
const OV_GREEN_GRB8: i32 = 0x1C;
/// 번호표를 보이는 시간 (초)
const BADGE_SECONDS: u32 = 4;
const BADGE_SCALE: usize = 2;
const BADGE_Y: usize = 26;

/// MV5~MVC 형식표 (9.0.23 `MVF`): 머리 글자, 화면 번호, 프레임 크기, 그림 크기, 팔레트 위치, 소리 칸 위치, R#0, R#25
struct Mvf {
    c: u8,
    scr: i32,
    fsz: u32,
    pic: u32,
    pal: u32,
    snd: u32,
    r0: u8,
    r25: u8,
}

const MVF: [Mvf; 3] = [
    Mvf { c: b'5', scr: 5, fsz: 29696, pic: 24576, pal: 0x6000, snd: 0x6200, r0: 0x06, r25: 0x00 },
    Mvf { c: b'8', scr: 8, fsz: 54272, pic: 49152, pal: 0, snd: 0xC200, r0: 0x0E, r25: 0x00 },
    Mvf { c: b'C', scr: 12, fsz: 54272, pic: 49152, pal: 0, snd: 0xC200, r0: 0x0E, r25: 0x08 },
];

/// 호출마다 넘기는 바깥 장치들 (9.0.23 은 전역 변수)
pub struct VidDev<'d, 'v> {
    /// USB 직접 접근 상자 (`mmusb`)
    pub usb: &'d mut MmUsb,
    /// 실제 USB. `avail` 이 거짓이면 아무것도 못 하는 자리(`NoUsb`)
    pub host: &'d mut dyn UsbHost,
    pub avail: bool,
    /// 화면 장치 (VRAM·레지스터·팔레트)
    pub vdp: &'d mut Vdp<'v>,
    /// 소리 쪽 (`mvsnd`): 위치·FIFO·명령. 소리 장치가 없으면 `None`
    pub snd: Option<&'d mut MvSnd>,
    /// TEXT(30h) 에 쓰는 글꼴 (기본, 높이 11 이상용). 없으면 TEXT 는 오류
    pub text: Option<(&'d dyn TextFont, Option<&'d dyn TextFont>)>,
    /// MP4 재생 엔진. 없으면 MP4 열기는 오류 5(해독기 없음), IDENT 의 MP4 비트도 꺼짐
    pub mp4: Option<&'d mut dyn Mp4Engine>,
    /// 일꾼 코어 (영상 해독을 맡김 — 없으면 이 코어에서)
    pub fork: Option<&'d dyn crate::msx::Fork>,
    /// Gfx9000(V9990)과 그림 작업 메모리. 없으면 화면 13·14 는 오류 6, IDENT 의 V9990 비트(40h)도 꺼짐
    pub v9: Option<V9Out<'d, 'v>>,
    /// 카트리지 자체 화면의 그림 버퍼 (`mmcart`, 점 `0x00RRGGBB`). 없으면 OPEN 의 P4 = 15 는 오류 6, EXTCAP caps2 bit0 도 꺼짐
    pub cart: Option<&'d mut [u32]>,
    /// 영상 화면 변환(줄이기·YUV→RGB)을 일꾼 코어와 나눠 할 길 (구조조정 P6). `None` 이면 늘 혼자 — 결과는 같다
    pub par: Option<&'d dyn Duo>,
}

/// 영상 쪽 상태. 크기가 커서(약 160 KB) 호출 쪽이 0 으로 채운 메모리에 놓고 [`MmVid::reset`] 을 한 번 부른다.
pub struct MmVid {
    /// MP4 재생 해독기가 있어 IDENT 능력에 MP4 비트(08h)를 세우는가 (껍데기·시험이 정함, `reset` 이 지우지 않음)
    pub mp4_caps: bool,
    res: [u8; 64],
    res_n: usize,
    res_pos: usize,
    dpath: [u8; 136],
    ddrv: u8,
    /// SETPATH(2Ah) 로 경로를 끝까지 받았는가 (9.0.23 `dpath_ok`)
    dpath_ok: bool,
    arg: [u8; 208],
    argn: usize,
    cmd: u8,
    status: u8,
    txtm: bool,
    tstat: u8,
    txt: [u8; mmtext::OUTMAX],
    txt_n: usize,
    txt_pos: usize,
    usbm: bool,
    ustat: u8,
    opened: bool,
    playing: bool,
    paused: bool,
    snd_started: bool,
    path: [u8; 1100],
    fsize: u32,
    frames: u32,
    /// 보이는 프레임 (-1 = 아직)
    shown: i32,
    /// 소리를 먹인 다음 프레임
    feed: u32,
    ov: [u8; 4096],
    ov_on: bool,
    ov_rx: usize,
    mi: Mp4Info,
    mi_ok: bool,
    /// 프레임 읽기
    buf: [u8; MV2_VID],
    /// 소리 칸 읽기 (MV2 3584, MV5~MVC 4608)
    sbuf: [u8; 4608],
    /// 기다리지 않는 화면 읽기가 걸려 있는 프레임 번호 ([`NO_FRAME`] = 없음)와 그 프레임에서 이미 받아 `buf` 에 넣은 바이트 수
    rd_key: u32,
    rd_done: usize,
    /// 기다리지 않는 소리 조각 읽기에서 이미 받아 `sbuf` 에 넣은 바이트 수
    fd_done: usize,
    /// 진단: 읽기가 아직 안 와서 화면 그리기를 다음 프레임으로 미룬 횟수 / 소리 조각 읽기가 아직이라 이번 프레임 먹이기를 접은 횟수 / 소리가 모자라 화면을 건너뛴 횟수
    pub late_draws: u32,
    pub late_feeds: u32,
    pub sound_first: u32,
    /// MV5~MVC: 화면 번호(0 = MV2), 프레임 크기, 그림 크기, 팔레트·소리 위치, k, 줄 수, 가로
    mv: i32,
    mv_fsz: u32,
    mv_pic: u32,
    mv_pal: u32,
    mv_snd: u32,
    mv_k: i32,
    mv_lines: i32,
    mv_w: i32,
    /// MV5~MVC 프레임 (그림 + 팔레트)
    mvf: [u8; 0xC200 + 16],
    /// 글자 줄·표시줄을 얹은 그림
    img: [u8; 54272 + 16],
    bar: bool,
    bar_level: i32,
    bar_key: u32,
    /// MV5~MVC: 표시줄에 쓰려고 마지막으로 그린 프레임 번호
    mv_bar_frame: u32,
    pos_latch: u16,
    last_pos: u32,
    stall: i32,
    /// MP4 재생 중: 시계(µs)·길이(ms)·부드러운 시계가 잡혔는가
    mp4: bool,
    /// 영상 시각 (마이크로초). `u32` 이면 71 분에서 한 바퀴 돌아 그림이 처음으로 되돌아갔음
    mp_us: u64,
    /// 일꾼이 첫 그림을 푸는 중인 넘기기
    seek: Option<SeekWait>,
    mp_len_ms: u32,
    mp_clk: bool,
    /// MP4 소리: 소리 있음 / 소리 내는 중 / 다 넣음 / 소리 시계를 버리고 프레임 시계로, 소리 시계 기준(ms)·마지막 경과·멈춘 프레임 수
    mp_au: bool,
    mp_aon: bool,
    mp_afin: bool,
    mp_aoff: bool,
    mp_base: u32,
    mp_el_last: u32,
    /// 섞어 놓고 아직 소리 카드에서 안 나온 만큼 (ms) — 그림을 그만큼 늦춰 입 모양을 맞춤
    snd_lag: u32,
    /// `snd_lag` 를 고르게 하는 값 (ms × 64) — 대기 양은 순간마다 크게 흔들려 그대로 쓰면 그림이 들쭉날쭉
    snd_lag_q: u32,
    /// 시험판 기록: 영상 명령·오류·상태·출력 길 (셸이 가져가 로그에 남김, 바이트뿐 — 글자는 셸 쪽). 16 바이트 + 영상 시각.
    /// 명령(`c < 0xE0`): [명령, 인자0~5, 상태, 열기 오류, 비트(`dbits`), 파일 확장자 3, 인자8·9·10]
    /// 0xE1 오류 [E1, 줄(2), 코드, 이유, 상태, 인자4(P4), 화면, 비트, …] · 0xE2 상태 바뀜 [E2, 앞, 뒤, 까닭] · 0xE3 능력 [E3, 1 IDENT·2 EXTCAP, 능력, 비트]
    /// 0xE4 출력 길 [E4, 플래그, P4, 쓴 화면, R#20, 길, VRAM 마스크>>12, R#25, 파일 크기(4)] · 0xE5 첫 그림 · 0xE6 첫 소리 · 0xE7 첫 포트 쓰기 [E7, 포트, 값] · 0xEE 끝남
    notes: [([u8; 16], u32); 32],
    note_n: u8,
    /// 명령마다 받은 횟수와 마지막으로 적은 값의 지문 (되풀이를 줄여 적으려고), 포트 쓰기 수·명령 바이트 수·오류 수·마지막 명령
    cmd_n: [u32; 64],
    cmd_sig: [u32; 64],
    n_wr: u32,
    n_cw: u32,
    n_err: u32,
    last_cmd: u8,
    /// 지금 명령을 받을 때의 장치 비트 (오류 기록에 붙임)
    cmd_bits: u8,
    /// 이번에 연 영상의 첫 그림·첫 소리를 이미 적었는가
    first_pic: bool,
    first_au: bool,
    open_err: u8,
    mp_stall: u32,
    /// V9990 으로 내보내는 중이면 그 화면 번호(13·14), 첫 프레임을 이미 냈는가, 앞 프레임 오차 확산 결과 상태
    v9m: i32,
    /// 이 영상을 연 V9990 화면 (13·14, 0 = 아님) — 끝난 뒤 다시 PLAY 하면 `v9m` 을 되살림
    v9_scr: i32,
    v9_first: bool,
    v9prev: V9Prev,
    /// 카트리지 자체 화면 (P4 = 15) 상태: 켜짐·크기·`seq` — 그림 점은 `VidDev.cart` 버퍼에
    cart: CartScreen,
    /// 이번에 연 MP4 가 자체 화면(P4 = 15)용인가 — 영상이 끝나 화면이 꺼진 뒤에도 VDP 를 쓰지 않고, 다시 PLAY 하면 자체 화면을 다시 켬
    cart_mode: bool,
    /// 이번에 연 MP4 를 P4 = 16 (SUPERIMPOSE) 으로 열었는가 — 겹침은 이 영상에서만
    superimpose: bool,
    /// 시험판 기록에 낸 TEXT 줄 수 (상한 [`TEXT_LOG_MAX`])
    text_lines: u16,
    /// 영상 썸네일 (02h EXTCAP·31h THUMB·32h THUMBGET·33h THUMBABORT) — 재생 상태와 따로
    thumb: Thumb,
}

impl core::fmt::Debug for MmVid {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MmVid").field("opened", &self.opened).field("playing", &self.playing).field("frames", &self.frames).finish_non_exhaustive()
    }
}

/// 표시줄이 보여 줄 상태 (그림 위에 그리는 함수들이 `MmVid` 를 통째로 빌리지 않게 값만 모음)
#[derive(Clone, Copy)]
struct BarCtx {
    ov_on: bool,
    paused: bool,
    level: i32,
    cur: u32,
    total: u32,
}

fn slen(s: &[u8]) -> usize {
    s.iter().position(|&c| c == 0).unwrap_or(s.len())
}

/// TEXT(30h) 시험판 기록 줄의 총 상한 (이 판의 로그 폭주 방지)
const TEXT_LOG_MAX: u16 = 40;

/// 짧은 바이트열의 지문 (시험판 기록에서 같은 값이 되풀이되는지 보려고)
fn fnv_sig(b: &[u8]) -> u32 {
    b.iter().fold(0x811C_9DC5u32, |h, &x| (h ^ u32::from(x)).wrapping_mul(0x0100_0193))
}

/// 걸려 있는 화면 읽기가 없음
const NO_FRAME: u32 = u32::MAX;

/// 파일 읽기: 성공 `true`
fn vrd(host: &mut dyn UsbHost, path: &[u8], off: u32, buf: &mut [u8]) -> bool {
    host.read_at(&path[..slen(path)], off, buf)
}

/// 기다리지 않는 파일 읽기(영상 재생용): 끝났으면 `Some(성공)`, 아직이면 `None` (같은 읽기를 나중에 다시 부름).
/// 호스트가 기다리지 않는 읽기를 안 하면(`nb_chunk` 0 — 코어 1개의 펌웨어 길 등) 예전처럼 기다리는 읽기로 바로 답한다.
/// 호스트의 덩어리(`nb_chunk`) 경계를 걸치는 읽기는 **경계에서 둘 이상으로 나눠** 한 조각씩 받는다 — 걸치면 호스트가 기다리는 읽기로 되돌아가기 때문.
/// `done` = 이미 받아 `buf` 앞에 넣은 바이트 수(부른 쪽이 읽기마다 0 에서 시작해 이 함수가 끝내면 0 으로 되돌림). `which` 0 = 화면 칸, 1 = 소리 조각 칸, 2 = MP4 소리 (화면과 같은 창의 다른 줄)
pub(crate) fn vrd_nb(host: &mut dyn UsbHost, which: u8, path: &[u8], off: u32, buf: &mut [u8], done: &mut usize) -> Option<bool> {
    let p = &path[..slen(path)];
    let chunk = host.nb_chunk();
    if chunk == 0 {
        *done = 0;
        return Some(host.read_at(p, off, buf));
    }
    while *done < buf.len() {
        let cur = off.wrapping_add(*done as u32);
        let room = (chunk - cur % chunk) as usize;
        let n = (buf.len() - *done).min(room);
        match host.read_vid_nb(which, p, cur, &mut buf[*done..*done + n]) {
            None => return None,
            Some(true) => *done += n,
            Some(false) => {
                *done = 0;
                return Some(false);
            }
        }
    }
    *done = 0;
    Some(true)
}

/// 영상 해독을 맡기는 일꾼 칸 (화면 변환 분담과 같은 칸 — 그림을 올린 뒤에 맡기므로 겹치지 않음)
const VID_SLOT: usize = 1;

struct FileRd<'a> {
    host: &'a mut dyn UsbHost,
    path: &'a [u8],
}

impl Mp4Read for FileRd<'_> {
    fn read(&mut self, off: u32, buf: &mut [u8]) -> bool {
        vrd(self.host, self.path, off, buf)
    }
    fn now_ms(&mut self) -> Option<u32> {
        self.host.now_ms()
    }
}

/// 영상 재생 중의 읽기: 호스트가 받아 둔 것에서 읽고 ([`UsbHost::read_vid_nb`] — 앞을 미리 받아 둠), 아직이면 `read_nb` 는 `None`.
/// 꼭 지금 필요한 `read` 는 아직일 때만 기다림
/// 둘째 값 = 읽는 줄 (`vrd_nb` 의 `which`: 0 화면, 2 MP4 소리 — 호스트가 두 줄의 받아 둔 것을 따로 지킴)
struct StreamRd<'a>(FileRd<'a>, u8);

impl Mp4Read for StreamRd<'_> {
    fn read(&mut self, off: u32, buf: &mut [u8]) -> bool {
        match self.read_nb(off, buf) {
            Some(r) => r,
            None => self.0.read(off, buf),
        }
    }
    fn read_nb(&mut self, off: u32, buf: &mut [u8]) -> Option<bool> {
        // 받은 덩어리는 호스트에 남아 있으므로 `None` 뒤 다시 부를 때는 처음부터
        let mut done = 0usize;
        vrd_nb(&mut *self.0.host, self.1, self.0.path, off, buf, &mut done)
    }
    fn now_ms(&mut self) -> Option<u32> {
        self.0.now_ms()
    }
}

/// 일꾼에 맡긴 넘기기 하나 ([`MmVid::seek_step`])
#[derive(Clone, Copy, Debug)]
struct SeekWait {
    /// 넘기기 전의 시각, 가려는 시각 (ms)
    from: u32,
    want: u32,
    /// 엔진의 자리를 옮겼고 그림을 기다리는 중 (아니면 앞의 해독이 끝나기를 기다리는 중)
    placed: bool,
    /// 앞의 넘기기가 그림을 못 보인 채 또 넘김 (꾹 누르고 있어도 지나가는 그림이 보이게)
    show: bool,
    /// 기다린 프레임 수, 그 가운데 일꾼이 쉬는데도 그림이 안 나온 수
    ticks: u16,
    dry: u16,
}

/// 첫 그림이 안 나올 때마다 더 앞까지 풀어 보는 폭 (ms): 해독기에 따라 다음 샘플을 받아야 첫 그림을 내놓음
const SEEK_DRY_MS: u32 = 33;

/// 넘긴 뒤 첫 그림을 기다리는 한도 (프레임). 넘으면 그림 없이 이어서 재생
const SEEK_WAIT_MAX: u16 = 120;

/// 글자 줄 색 고르기: 그림 팔레트에서 초록에 가까운 칸 (초록다운 칸이 없으면 가장 가까운 칸을 진짜 초록으로 바꿈 → `forced`). `dark` 칸은 건드리지 않음 (9.0.23 `ov_green_entry`)
fn ov_green_entry(n: usize, dark: i32, forced: &mut bool, rgb: &dyn Fn(usize, usize) -> i32) -> i32 {
    let (mut best, mut best_score, mut near, mut near_d) = (-1i32, 2i32, -1i32, 1i32 << 30);
    *forced = false;
    for k in 0..n {
        let (r, g, b) = (rgb(k, 0), rgb(k, 1), rgb(k, 2));
        let score = 2 * g - r - b;
        if g >= 4 && score > best_score {
            best_score = score;
            best = k as i32;
        }
        let d = (r - OV_GREEN_R) * (r - OV_GREEN_R) + (g - OV_GREEN_G) * (g - OV_GREEN_G) + (b - OV_GREEN_B) * (b - OV_GREEN_B);
        if k as i32 != dark && d < near_d {
            near_d = d;
            near = k as i32;
        }
    }
    if best < 0 && near >= 0 {
        best = near;
        *forced = true;
    }
    best
}

/// 한 줄에 점 하나 쓰기 (SCREEN 8·12 = 바이트, 6 = 2비트, 그 밖 = 4비트)
fn px_put(scr: i32, row: &mut [u8], x: usize, code: i32) {
    if scr == 8 || scr >= 10 {
        row[x] = code as u8;
        return;
    }
    if scr == 6 {
        let sh = 6 - 2 * (x & 3);
        row[x >> 2] = (row[x >> 2] & !(3u8 << sh)) | ((code as u8) << sh);
        return;
    }
    if x & 1 != 0 {
        row[x >> 1] = (row[x >> 1] & 0xF0) | code as u8;
    } else {
        row[x >> 1] = (row[x >> 1] & 0x0F) | ((code as u8) << 4);
    }
}

/// YJK 4점 묶음이 J·K 를 같이 쓴다: 켜진 점이 하나라도 있으면 묶음 전체에 초록(J = -8, K = 12)을 입히고, 없으면 J = K = 0 (검정)
fn ov_yjk_green_row(row: &mut [u8], width_px: usize) {
    const JK_GREEN: [u8; 4] = [4, 1, 0, 7];
    let mut g = 0;
    while g + 4 <= width_px {
        let lit = (0..4).any(|i| row[g + i] >> 3 != 0);
        for (i, jk) in JK_GREEN.iter().enumerate() {
            row[g + i] = (row[g + i] & 0xF8) | if lit { *jk } else { 0 };
        }
        g += 4;
    }
}

/// 표시줄 색 고르기: 팔레트 화면은 그 그림의 팔레트에서 어두운 칸·밝은 칸·가장 파란 칸을 고름 (X86MV `b6_pick` 과 같은 규칙), SCREEN 8·12 는 고정 값
fn bar_pick(scr: i32, pal: &[[u8; 3]], npal: usize) -> [i32; 4] {
    if scr == 8 {
        return [0x00, 0xFF, 0x27, 0xFF];
    }
    if scr >= 10 {
        return [0x00, 0xF8, 0x40, 0xF8];
    }
    let mut br = [0i32; 16];
    let (mut dk, mut lt, mut bar, mut best) = (0usize, 0usize, 0usize, 0i32);
    for (k, p) in pal.iter().enumerate().take(npal) {
        br[k] = i32::from(p[0]) + i32::from(p[1]) + i32::from(p[2]);
        if br[k] < br[dk] {
            dk = k;
        }
        if br[k] > br[lt] {
            lt = k;
        }
    }
    for (k, p) in pal.iter().enumerate().take(npal) {
        if k == dk || k == lt {
            continue;
        }
        let sc = 2 * i32::from(p[2]) - i32::from(p[0]) - i32::from(p[1]) + 16;
        if sc > best {
            best = sc;
            bar = k;
        }
    }
    [dk as i32, lt as i32, bar as i32, if br[bar] >= 11 { dk as i32 } else { lt as i32 }]
}

/// 영상 위 이름표(바와 함께 보임)와 일시정지 큰 표시(일시정지 중 계속)
fn bar_overlay_picture(c: &BarCtx, img: &mut [u8], scr: i32, stride: usize, w: i32, code: &[i32; 4]) {
    let xs = if w > 256 { 2 } else { 1 };
    if c.ov_on {
        let mut badge: mmbar::Badge = [[0; mmbar::BADGE_W]; mmbar::BADGE_H];
        mmbar::badge(scr, &mut badge);
        for (j, brow) in badge.iter().enumerate() {
            for (i, &r) in brow.iter().enumerate() {
                if r != mmbar::NONE {
                    for k in 0..xs {
                        px_put(scr, &mut img[(mmbar::BADGE_Y + j) * stride..], (mmbar::BADGE_X + i) * xs + k, code[usize::from(r)]);
                    }
                }
            }
        }
    }
    if c.paused {
        let mut sign: mmbar::Sign = [[0; mmbar::SIGN_W]; mmbar::SIGN_H];
        mmbar::sign(&mut sign);
        for (j, srow) in sign.iter().enumerate() {
            for (i, &r) in srow.iter().enumerate() {
                if r != mmbar::NONE {
                    for k in 0..xs {
                        px_put(scr, &mut img[(mmbar::SIGN_Y + j) * stride..], (mmbar::SIGN_X + i) * xs + k, code[usize::from(r)]);
                    }
                }
            }
        }
    }
}

/// `img` = 그림 맨 위. 192..211 줄에 표시줄을 씀
fn bar_paint(c: &BarCtx, img: &mut [u8], scr: i32, stride: usize, w: i32, pal: &[[u8; 3]], npal: usize) {
    let st = BarState { hidden: !c.ov_on, paused: c.paused, level: c.level, cur: c.cur, total: c.total };
    let mut roles: mmbar::Roles = [[0; mmbar::MMBAR_W]; mmbar::MMBAR_H];
    mmbar::render(&st, &mut roles);
    let code = bar_pick(scr, pal, npal);
    for (j, rrow) in roles.iter().enumerate() {
        let row = &mut img[(192 + j) * stride..];
        for (x, &r) in rrow.iter().enumerate() {
            let cc = code[usize::from(r)];
            if w > 256 {
                px_put(scr, row, 2 * x, cc);
                px_put(scr, row, 2 * x + 1, cc);
            } else {
                px_put(scr, row, x, cc);
            }
        }
    }
    bar_overlay_picture(c, img, scr, stride, w, &code);
}

/// 글자 줄을 그림에 얹음 (MV5~MVC 공용)
#[allow(clippy::too_many_arguments)]
fn ov_apply(ov: &[u8; 4096], on: bool, img: &mut [u8], scr: i32, h: i32, stride: usize, w: i32, dark: i32, light: i32) {
    if !on {
        return;
    }
    for y in 0..h {
        let blk = if y < 24 {
            y >> 3
        } else if y >= h - 40 {
            3 + ((y - (h - 40)) >> 3)
        } else {
            -1
        };
        if blk < 0 {
            continue;
        }
        let row = &mut img[y as usize * stride..];
        for c in 0..32i32 {
            let ix = (blk * 256 + c * 8 + (y & 7)) as usize;
            let (pb, cb) = (ov[ix], ov[2048 + ix]);
            let fg = if cb >> 4 != 0 { light } else { dark };
            let bg = if cb & 15 != 0 { light } else { dark };
            for k in 0..8 {
                let col = if (pb >> (7 - k)) & 1 != 0 { fg } else { bg };
                let x = (c * 8 + k) as usize;
                if w > 256 {
                    px_put(scr, row, 2 * x, col);
                    px_put(scr, row, 2 * x + 1, col);
                } else {
                    px_put(scr, row, x, col);
                }
            }
        }
        if scr >= 10 {
            ov_yjk_green_row(row, w as usize);
        }
    }
}

/// 5x7 점 글자 (켜진 점 = '#')
fn badge_glyph(c: u8) -> [&'static [u8; 5]; 7] {
    match c {
        b'S' => [b".####", b"#....", b"#....", b".###.", b"....#", b"....#", b"####."],
        b'C' => [b".####", b"#....", b"#....", b"#....", b"#....", b"#....", b".####"],
        b'R' => [b"####.", b"#...#", b"#...#", b"####.", b"#.#..", b"#..#.", b"#...#"],
        b'E' => [b"#####", b"#....", b"#....", b"####.", b"#....", b"#....", b"#####"],
        b'N' => [b"#...#", b"##..#", b"#.#.#", b"#..##", b"#...#", b"#...#", b"#...#"],
        b'0' => [b".###.", b"#...#", b"#..##", b"#.#.#", b"##..#", b"#...#", b".###."],
        b'1' => [b"..#..", b".##..", b"..#..", b"..#..", b"..#..", b"..#..", b".###."],
        b'2' => [b".###.", b"#...#", b"....#", b"...#.", b"..#..", b".#...", b"#####"],
        b'5' => [b"#####", b"#....", b"####.", b"....#", b"....#", b"#...#", b".###."],
        b'6' => [b".###.", b"#....", b"#....", b"####.", b"#...#", b"#...#", b".###."],
        b'7' => [b"#####", b"....#", b"...#.", b"..#..", b".#...", b".#...", b".#..."],
        b'8' => [b".###.", b"#...#", b"#...#", b".###.", b"#...#", b"#...#", b".###."],
        _ => [b".....", b".....", b".....", b".....", b".....", b".....", b"....."],
    }
}

/// 화면 번호표를 처음 몇 초 동안 위쪽에 얹음 ("SCREEN n")
fn badge_apply(img: &mut [u8], scr: i32, stride: usize, w: i32, dark: i32, light: i32) {
    let mut text = [0u8; 12];
    let mut n = 0;
    for &c in b"SCREEN " {
        text[n] = c;
        n += 1;
    }
    if scr >= 10 {
        text[n] = b'0' + (scr / 10) as u8;
        n += 1;
    }
    text[n] = b'0' + (scr % 10) as u8;
    n += 1;
    let cell_w = 6usize;
    let width = if w > 256 { 256 } else { w };
    let mut x0 = width - (n * cell_w * BADGE_SCALE) as i32 - 4; // 오른쪽 위 모서리 (논리 점 단위)
    x0 &= !3; // YJK 4점 묶음에 맞춤
    let x0 = x0 as usize;
    for row in 0..7 * BADGE_SCALE {
        let line = &mut img[(BADGE_Y + row) * stride..];
        for (ci, &ch) in text[..n].iter().enumerate() {
            let g = badge_glyph(ch);
            for col in 0..cell_w * BADGE_SCALE {
                let (gc, gr) = (col / BADGE_SCALE, row / BADGE_SCALE);
                let on = gc < 5 && g[gr][gc] == b'#';
                let x = x0 + ci * cell_w * BADGE_SCALE + col;
                let color = if on { light } else { dark };
                if w > 256 {
                    px_put(scr, line, 2 * x, color);
                    px_put(scr, line, 2 * x + 1, color);
                } else {
                    px_put(scr, line, x, color);
                }
            }
        }
        if scr >= 10 {
            // YJK: 번호표 범위의 4점 묶음만 초록 입힘 (그림은 건드리지 않음)
            let xe = x0 + n * cell_w * BADGE_SCALE;
            let mut g4 = x0;
            while g4 + 4 <= xe {
                let lit = (0..4).any(|i| line[g4 + i] >> 3 != 0);
                const JK_GREEN: [u8; 4] = [4, 1, 0, 7];
                for (i, jk) in JK_GREEN.iter().enumerate() {
                    line[g4 + i] = (line[g4 + i] & 0xF8) | if lit { *jk } else { 0 };
                }
                g4 += 4;
            }
        }
    }
}

fn vram_w(vdp: &mut Vdp<'_>, a: usize, p: &[u8]) {
    if a + p.len() <= VRAM && a + p.len() <= vdp.vram.len() {
        vdp.vram[a..a + p.len()].copy_from_slice(p);
    }
}

/// 포트처럼 써서 G6·G7 끼워 넣기도 맞음
fn vram_put(vdp: &mut Vdp<'_>, a: u32, p: &[u8]) {
    vdp.set_reg(14, (a >> 14) as u8);
    vdp.write_ctrl(a as u8);
    vdp.write_ctrl(0x40 | ((a >> 8) & 0x3F) as u8);
    for &b in p {
        vdp.write_data(b);
    }
}

/// VDP 를 SCREEN 2 로
fn screen2(vdp: &mut Vdp<'_>) {
    const RV: [(usize, u8); 13] = [(0, 0x02), (2, 0x06), (3, 0xFF), (4, 0x03), (5, 0x36), (6, 0x07), (7, 0x00), (10, 0x00), (14, 0x00), (23, 0x00), (25, 0x00), (26, 0x00), (27, 0x00)];
    for (r, v) in RV {
        vdp.set_reg(r, v);
    }
    let r1 = vdp.reg[1];
    vdp.set_reg(1, 0x40 | (r1 & 0x23)); // 표시 켬, M1·M2 끔, 인터럽트·스프라이트 크기 유지
    let r8 = vdp.reg[8];
    vdp.set_reg(8, r8 | 0x02); // 스프라이트 끔
    let r9 = vdp.reg[9];
    vdp.set_reg(9, r9 & !0x80); // 192줄
    let mut nt = [0u8; 768];
    for (i, n) in nt.iter_mut().enumerate() {
        *n = i as u8;
    }
    vram_w(vdp, 0x1800, &nt);
    vram_w(vdp, 0x1B00, &[0xD0]);
    vdp.set_pal3(0, 0, 0, 0);
}

/// MV 머리의 형식 글자. 보통 0x11 ("MMCSD_MV" 뒤 공백 8칸 + "v2.00"). 공백 8칸이 없는 파일은 "v2.00"이 0x08부터라 글자가 0x09
pub(crate) fn mv_header_letter(h: &[u8]) -> u8 {
    if h[0x11] != 0 { h[0x11] } else { h[0x09] }
}

/// 머리가 MV5~MVC 형식이면 그 SCREEN 번호, 아니면 0
fn mv_screen_of_header(h: &[u8]) -> i32 {
    if &h[..8] != b"MMCSD_MV" {
        return 0;
    }
    let l = mv_header_letter(h).to_ascii_uppercase();
    MVF.iter().find(|m| m.c == l).map_or(0, |m| m.scr)
}

fn le32(h: &[u8]) -> u32 {
    u32::from(h[0]) | u32::from(h[1]) << 8 | u32::from(h[2]) << 16 | u32::from(h[3]) << 24
}

impl MmVid {
    /// 0 으로 채운 값(전원 투입 상태는 [MmVid::reset] 이 맞춤). 160 KB 가 스택을 지나므로 큰 상자는 호출 쪽이 0 메모리에 직접 놓는 편이 낫다(시험은 이 값을 Box 에 넣음).
    pub fn new() -> Self {
        Self {
            mp4_caps: false,
            res: [0; 64],
            res_n: 0,
            res_pos: 0,
            dpath: [0; 136],
            ddrv: 0,
            dpath_ok: false,
            arg: [0; 208],
            argn: 0,
            cmd: 0,
            status: 0,
            txtm: false,
            tstat: 0,
            txt: [0; mmtext::OUTMAX],
            txt_n: 0,
            txt_pos: 0,
            usbm: false,
            ustat: 0,
            opened: false,
            playing: false,
            paused: false,
            snd_started: false,
            path: [0; 1100],
            fsize: 0,
            frames: 0,
            shown: -1,
            feed: 0,
            ov: [0; 4096],
            ov_on: false,
            ov_rx: 0,
            mi: Mp4Info::default(),
            mi_ok: false,
            buf: [0; MV2_VID],
            sbuf: [0; 4608],
            rd_key: NO_FRAME,
            rd_done: 0,
            fd_done: 0,
            late_draws: 0,
            late_feeds: 0,
            sound_first: 0,
            mv: 0,
            mv_fsz: 0,
            mv_pic: 0,
            mv_pal: 0,
            mv_snd: 0,
            mv_k: 0,
            mv_lines: 0,
            mv_w: 0,
            mvf: [0; 0xC200 + 16],
            img: [0; 54272 + 16],
            bar: false,
            bar_level: 0,
            bar_key: 0,
            mv_bar_frame: 0,
            pos_latch: 0,
            last_pos: 0,
            stall: 0,
            mp4: false,
            mp_us: 0,
            seek: None,
            mp_len_ms: 0,
            mp_clk: false,
            mp_au: false,
            mp_aon: false,
            mp_afin: false,
            mp_aoff: false,
            mp_base: 0,
            mp_el_last: 0,
            snd_lag: 0,
            snd_lag_q: 0,
            notes: [([0; 16], 0); 32],
            cmd_n: [0; 64],
            cmd_sig: [0; 64],
            n_wr: 0,
            n_cw: 0,
            n_err: 0,
            last_cmd: 0,
            cmd_bits: 0,
            first_pic: false,
            first_au: false,
            note_n: 0,
            open_err: 0,
            mp_stall: 0,
            v9m: 0,
            v9_scr: 0,
            v9_first: false,
            v9prev: V9Prev::default(),
            cart: CartScreen::new(),
            cart_mode: false,
            superimpose: false,
            text_lines: 0,
            thumb: Thumb::new(),
        }
    }

    /// 꽂을 때·리셋·상태 불러온 뒤: 모두 멈춤 (9.0.23 `mmvid_reset`). 큰 상자를 새로 만들어 대입하지 않고 하나씩 비운다.
    pub fn reset(&mut self) {
        self.res.fill(0);
        self.res_n = 0;
        self.res_pos = 0;
        self.dpath.fill(0);
        self.dpath_ok = false;
        self.ddrv = 0;
        self.arg.fill(0);
        self.argn = 0;
        self.cmd = 0;
        self.status = 0;
        self.txtm = false;
        self.tstat = 0;
        self.txt.fill(0);
        self.txt_n = 0;
        self.txt_pos = 0;
        self.usbm = false;
        self.ustat = 0;
        self.opened = false;
        self.playing = false;
        self.paused = false;
        self.snd_started = false;
        self.path.fill(0);
        self.fsize = 0;
        self.frames = 0;
        self.shown = -1;
        self.feed = 0;
        self.ov.fill(0);
        self.ov_on = false;
        self.ov_rx = 0;
        self.mi = Mp4Info::default();
        self.mi_ok = false;
        self.buf.fill(0);
        self.sbuf.fill(0);
        self.rd_key = NO_FRAME;
        self.rd_done = 0;
        self.fd_done = 0;
        self.mv = 0;
        self.mv_fsz = 0;
        self.mv_pic = 0;
        self.mv_pal = 0;
        self.mv_snd = 0;
        self.mv_k = 0;
        self.mv_lines = 0;
        self.mv_w = 0;
        self.mvf.fill(0);
        self.img.fill(0);
        self.bar = false;
        self.bar_level = 0;
        self.bar_key = 0;
        self.mv_bar_frame = 0;
        self.pos_latch = 0;
        self.last_pos = 0;
        self.stall = 0;
        self.mp4 = false;
        self.mp_us = 0;
        self.seek = None;
        self.mp_len_ms = 0;
        self.mp_clk = false;
        self.mp_au = false;
        self.mp_aon = false;
        self.mp_afin = false;
        self.mp_aoff = false;
        self.mp_base = 0;
        self.mp_el_last = 0;
        self.mp_stall = 0;
        self.v9m = 0;
        self.v9_first = false;
        self.v9prev = V9Prev::default();
        self.cart.end(); // 자체 화면으로 내보내던 중이면 끔 (셸이 MSX 화면으로 돌아감)
        self.cart_mode = false;
        self.superimpose = false;
        self.thumb.reset();
    }

    /// 썸네일 결과 캐시 자리를 단다 (`None`·빈 조각 = 캐시·앞서 만들기 꺼짐). 호출 쪽이 0 으로 채운 메모리를 따로 잡아 줌 — 못 잡았으면 안 부르면 됨
    pub fn set_thumb_cache(&mut self, mem: Option<&'static mut [crate::mmthumbcache::ThumbEnt]>) {
        self.thumb.set_cache(mem);
    }

    /// 썸네일 캐시를 전부 무효로 (가상 하드 마운트·내림, 하드 카드 바꿈)
    pub fn thumb_cache_clear(&mut self) {
        self.thumb.cache_clear();
    }

    /// 가상 하드에 MSX 가 쓴 섹터 수의 합(되풀이 감김)을 알림 — 바뀌면 디스크 파일이 바뀌었을 수 있으니 썸네일 캐시를 비움 (`tick` 직전에 부름)
    pub fn note_vhd_write(&mut self, seq: u32) {
        self.thumb.note_vhd_write(seq);
    }

    /// 썸네일 캐시의 (든 개수, 칸 수) — 시험용
    pub fn thumb_cache_used(&self) -> (usize, usize) {
        self.thumb.cache_used()
    }

    /// 썸네일을 앞서 만드는 중이거나 이어서 할 것이 있나 — 시험용
    pub fn thumb_prefetching(&self) -> bool {
        self.thumb.prefetching()
    }

    /// 리셋 때 V9990 으로 내보내던 중이면 그 화면을 끈 뒤 [`MmVid::reset`] (9.0.23 `mmvid_reset` 의 `v9_end`)
    pub fn reset_v9(&mut self, v9: Option<&mut V9990<'_>>) {
        if let Some(v) = v9
            && self.v9m != 0
        {
            mmv9::stop(v);
        }
        self.reset();
    }

    /// Gfx9000 이 바뀌거나 빠질 때(9.0.23 `mmvid_set_v9990` 가 다른 값을 받음): 내보내던 중이었으면 옛 V9990 화면을 끄고 VDP 로 돌아감
    pub fn v9_detach(&mut self, v9: Option<&mut V9990<'_>>, eng: Option<&mut (dyn Mp4Engine + '_)>) {
        if let Some(v) = v9
            && self.v9m != 0
        {
            mmv9::stop(v);
        }
        self.v9m = 0;
        self.v9_first = false;
        if let Some(e) = eng {
            e.set_raw(false);
        }
    }

    /// 카트리지 자체 화면의 상태 (셸이 켜짐·크기·`seq` 를 봄)
    pub fn cart_screen(&self) -> &CartScreen {
        &self.cart
    }

    /// 이번에 연 영상이 자체 화면(P4 = 15)용인가 (화면이 꺼진 뒤에도 STOP 까지 참)
    pub fn cart_mode(&self) -> bool {
        self.cart_mode
    }

    /// 지금 연 영상이 P4 = 16 (SUPERIMPOSE) 인가 — 셸은 이때만 원래 화질 그림을 겹침
    pub fn superimpose(&self) -> bool {
        self.superimpose && self.mp4 && self.opened
    }

    /// MSX 소프트 리셋: 자체 화면만 끔 (옛 길과 같이 영상·소리 재생은 그대로 두고 — 소프트 리셋은 `mmedia_reset` 을 안 부름 — MSX 화면을 가리지 않게).
    /// 다시 PLAY 하면 자체 화면이 다시 켜짐
    pub fn cart_hide(&mut self) {
        self.cart.end();
    }

    /// 셸이 알리는 그림 칸 크기 (0 = 모름) — 다음 OPEN 때 자체 화면 크기를 고르는 데 씀
    pub fn set_cart_target(&mut self, w: u32, h: u32) {
        self.cart.target_w = w;
        self.cart.target_h = h;
    }

    /// 일꾼 코어가 있어 영상 해독·화면 변환을 나눠 할 수 있나 (자체 화면 크기를 고르는 기준)
    fn workers(dev: &VidDev<'_, '_>) -> bool {
        dev.fork.is_some_and(|f| f.has_slot(VID_SLOT) && f.lanes() > 1)
    }

    /// 영상 끝·정지·리셋: V9990 화면·카트리지 자체 화면을 끄고 VDP 화면으로 (9.0.23 `v9_end`)
    fn screen_end(&mut self, dev: &mut VidDev<'_, '_>) {
        if let Some(o) = dev.v9.as_mut()
            && self.v9m != 0
        {
            mmv9::stop(o.v);
        }
        self.v9m = 0;
        self.v9_first = false;
        self.cart.end();
        if let Some(e) = dev.mp4.as_deref_mut() {
            e.set_raw(false);
        }
    }

    /// 끝난 MP4 썸네일의 단계별 프레임 수 (시험판 로그)
    pub fn take_thumb_ticks(&mut self) -> Option<[u16; 4]> {
        self.thumb.take_stage_ticks()
    }

    /// 소리가 나오기까지 걸리는 시간 (ms, 셸이 프레임마다 알려 줌)
    pub fn set_sound_lag(&mut self, ms: u32) {
        let ms = ms.min(300);
        self.snd_lag_q = if self.snd_lag_q == 0 { ms * 64 } else { self.snd_lag_q - self.snd_lag_q / 64 + ms };
        self.snd_lag = self.snd_lag_q / 64;
    }

    /// 지금 재생 중인가 (9.0.23 `mmvid_playing`)
    pub fn playing(&self) -> bool {
        self.opened && self.playing && !self.paused
    }

    /// 지금 보이는 프레임 번호 (진단·시험)
    pub fn frame(&self) -> u32 {
        if self.shown < 0 { 0 } else { self.shown as u32 }
    }

    fn res_clear(&mut self) {
        self.res_n = 0;
        self.res_pos = 0;
    }

    fn res_put(&mut self, b: u8) {
        if self.res_n < self.res.len() {
            self.res[self.res_n] = b;
            self.res_n += 1;
        }
    }

    fn need_args(c: u8) -> usize {
        if let Some(n) = MmUsb::args(c)
            && n > 0
        {
            return n;
        }
        match c {
            0x10 => 4,
            0x11 => 12,
            0x06 => 2,
            0x07 | 0x0E => 1,
            0x31 => 6,
            0x34 => crate::mmthumbcol::FMT_ARGS,
            _ => 0,
        }
    }

    fn bar_ctx(&self) -> BarCtx {
        BarCtx { ov_on: self.ov_on, paused: self.paused, level: self.bar_level, cur: self.bar_cur15(), total: self.bar_total15() }
    }

    /// 지금 시각 (1/15초 단위): MV5~MVC 는 마지막으로 그린 프레임 × k
    fn bar_cur15(&self) -> u32 {
        if self.mv != 0 { self.mv_bar_frame.wrapping_mul(self.mv_k as u32) } else { (self.mp_us * 15 / 1_000_000) as u32 }
    }

    /// 전체 길이 (1/15초 단위)
    fn bar_total15(&self) -> u32 {
        if self.mv != 0 { self.frames.wrapping_mul(self.mv_k as u32) } else { self.frames }
    }

    /// 표시줄에 보이는 것이 바뀌었는지 보는 값
    fn bar_key_now(&self) -> u32 {
        let cur = self.bar_cur15();
        (cur / 15) | if self.paused { 1u32 << 20 } else { 0 } | (self.bar_level as u32) << 21 | if self.ov_on { 1u32 << 24 } else { 0 } | (mmbar::progress(cur, self.bar_total15()) as u32) << 25
    }

    fn badge_visible(&self, frame: u32) -> bool {
        let until = BADGE_SECONDS * 15 / (if self.mv_k != 0 { self.mv_k as u32 } else { 3 });
        frame < if until != 0 { until } else { 1 }
    }

    // ---- 화면 ----
    /// 기다리는 그리기 (열기·찾기 때): 읽기가 끝날 때까지 기다린다
    fn draw(&mut self, dev: &mut VidDev<'_, '_>, f: u32) -> bool {
        self.rd_key = NO_FRAME; // 걸려 있던 기다리지 않는 읽기는 버림
        self.rd_done = 0;
        self.draw_try(dev, f, false).unwrap_or(false)
    }

    /// 프레임 `f` 읽기. `nb` 가 참이면 기다리지 않고 아직 안 왔을 때 `None` (같은 프레임으로 다시 부르면 이어서 받음, 다른 프레임이면 처음부터)
    fn draw_try(&mut self, dev: &mut VidDev<'_, '_>, f: u32, nb: bool) -> Option<bool> {
        if !dev.avail {
            return Some(false);
        }
        if nb && self.rd_key != f {
            self.rd_key = f;
            self.rd_done = 0;
        }
        if self.mv != 0 {
            return self.mv_draw(dev, f, nb);
        }
        let off = MV2_HDR.wrapping_add(f.wrapping_mul(MV2_FRAME));
        usb_route(ROUTE_VID_DRAW); // 시험판 길 이름표
        let r = if nb { vrd_nb(dev.host, 0, &self.path, off, &mut self.buf[..MV2_VID], &mut self.rd_done) } else { Some(vrd(dev.host, &self.path, off, &mut self.buf[..MV2_VID])) };
        usb_route(0);
        match r {
            None => return None,
            Some(false) => {
                self.rd_key = NO_FRAME;
                return Some(false);
            }
            Some(true) => self.rd_key = NO_FRAME,
        }
        let vdp = &mut *dev.vdp;
        vram_w(vdp, 0x0000, &self.buf[..6144]);
        vram_w(vdp, 0x2000, &self.buf[6144..12288]);
        for i in 1..=15usize {
            let p = &self.buf[0x3000 + (i - 1) * 2..];
            vdp.set_pal3(i, (p[0] >> 4) & 7, p[1] & 7, p[0] & 7);
        }
        if self.ov_on {
            // 글자 줄: 위 3줄 = 칸 줄 0~2, 아래 5줄 = 칸 줄 19~23 (패턴 줄 256 B)
            vram_w(vdp, 0x0000, &self.ov[..768]);
            vram_w(vdp, 0x2000, &self.ov[2048..2048 + 768]);
            vram_w(vdp, 19 * 256, &self.ov[768..768 + 1280]);
            vram_w(vdp, 0x2000 + 19 * 256, &self.ov[2048 + 768..2048 + 768 + 1280]);
        }
        self.shown = f as i32;
        Some(true)
    }

    fn mv_regs(&self, vdp: &mut Vdp<'_>, i: usize) {
        vdp.set_reg(0, MVF[i].r0);
        let r1 = vdp.reg[1];
        vdp.set_reg(1, 0x40 | (r1 & 0x23));
        vdp.set_reg(2, 0x1F);
        vdp.set_reg(7, 0x00);
        let r8 = vdp.reg[8];
        vdp.set_reg(8, r8 | 0x02); // 스프라이트 끔
        let r9 = vdp.reg[9];
        vdp.set_reg(9, (r9 & !0x8C) | if self.mv_lines == 212 || self.bar { 0x80 } else { 0 }); // 표시줄이 있으면 212줄
        vdp.set_reg(23, 0);
        vdp.set_reg(25, MVF[i].r25);
        vdp.set_reg(26, 0);
        vdp.set_reg(27, 0);
    }

    fn mv_draw(&mut self, dev: &mut VidDev<'_, '_>, f: u32, nb: bool) -> Option<bool> {
        let scr = self.mv;
        let h = self.mv_lines;
        let rd_len = if self.mv_pal != 0 { self.mv_pal as usize + 32 } else { self.mv_pic as usize };
        let off = MV2_HDR.wrapping_add(f.wrapping_mul(self.mv_fsz));
        usb_route(ROUTE_VID_DRAW); // 시험판 길 이름표
        let r = if nb { vrd_nb(dev.host, 0, &self.path, off, &mut self.mvf[..rd_len], &mut self.rd_done) } else { Some(vrd(dev.host, &self.path, off, &mut self.mvf[..rd_len])) };
        usb_route(0);
        match r {
            None => return None,
            Some(false) => {
                self.rd_key = NO_FRAME;
                return Some(false);
            }
            Some(true) => self.rd_key = NO_FRAME,
        }
        let pic = self.mv_pic as usize;
        self.img[..pic].copy_from_slice(&self.mvf[..pic]);
        let (mut dark, mut light, mut forced_green) = (0i32, 0xFFi32, false);
        let pal_at = self.mv_pal as usize;
        if scr == 8 {
            dark = 0x00;
            light = OV_GREEN_GRB8;
        } else if scr >= 10 {
            dark = 0x00;
            light = OV_YJK_LIT_Y;
        } else {
            let (mut lo, mut hi) = (1i32 << 30, -1i32);
            for k in 0..16usize {
                let p = &self.mvf[pal_at + k * 2..];
                let (r, g, b) = (i32::from((p[0] >> 4) & 7), i32::from(p[1] & 7), i32::from(p[0] & 7));
                let l = 2 * r + 4 * g + 3 * b;
                if l < lo {
                    lo = l;
                    dark = k as i32;
                }
                if l > hi {
                    hi = l;
                    light = k as i32;
                }
            }
            let pal = &self.mvf[pal_at..];
            let rgb = |k: usize, ch: usize| -> i32 {
                let p = &pal[k * 2..];
                i32::from(if ch == 0 {
                    (p[0] >> 4) & 7
                } else if ch == 1 {
                    p[1] & 7
                } else {
                    p[0] & 7
                })
            };
            let g = ov_green_entry(16, dark, &mut forced_green, &rgb);
            if g >= 0 {
                light = g;
            }
        }
        let stride = (self.mv_pic / 192) as usize;
        let bar = self.bar && self.mv_lines == 192;
        if !bar {
            ov_apply(&self.ov, self.ov_on, &mut self.img, scr, h, stride, self.mv_w, dark, light); // 파란 표시줄이 있으면 옛 초록 글자 줄은 안 얹음
        }
        let badge = !bar && self.badge_visible(f);
        if badge {
            badge_apply(&mut self.img, scr, stride, self.mv_w, dark, light);
        }
        if self.mv_pal != 0 {
            for i in 0..16usize {
                let p = &self.mvf[pal_at + i * 2..];
                dev.vdp.set_pal3(i, (p[0] >> 4) & 7, p[1] & 7, p[0] & 7);
            }
        }
        if forced_green && ((self.ov_on && !bar) || badge) {
            dev.vdp.set_pal3(light as usize, OV_GREEN_R as u8, OV_GREEN_G as u8, OV_GREEN_B as u8);
        }
        if bar {
            let mut lp = [[0u8; 3]; 16];
            if self.mv_pal != 0 {
                for (i, e) in lp.iter_mut().enumerate() {
                    let p = &self.mvf[pal_at + i * 2..];
                    *e = [(p[0] >> 4) & 7, p[1] & 7, p[0] & 7];
                }
            }
            self.mv_bar_frame = f;
            let ctx = self.bar_ctx();
            bar_paint(&ctx, &mut self.img, scr, stride, self.mv_w, &lp, 16);
            self.bar_key = self.bar_key_now();
            vram_put(dev.vdp, 0, &self.img[..stride * 212]);
        } else {
            vram_put(dev.vdp, 0, &self.img[..pic]);
        }
        self.shown = f as i32;
        Some(true)
    }

    // ---- MP4 ----
    /// VDP 를 비트맵 화면으로 (9.0.23 `screen_bitmap`). `lines` = 192 또는 212
    fn screen_bitmap(vdp: &mut Vdp<'_>, scr: i32, lines: i32) {
        const R0: [u8; 13] = [0, 0, 0, 0, 0, 0x06, 0x08, 0x0A, 0x0E, 0, 0, 0, 0x0E]; // SCREEN 12 = G7 + R#25 YJK
        vdp.set_reg(0, R0[scr as usize]);
        let r1 = vdp.reg[1];
        vdp.set_reg(1, 0x40 | (r1 & 0x23));
        vdp.set_reg(2, 0x1F);
        vdp.set_reg(7, 0x00);
        let r8 = vdp.reg[8];
        vdp.set_reg(8, r8 | 0x02); // 스프라이트 끔
        let r9 = vdp.reg[9];
        vdp.set_reg(9, (r9 & !0x8C) | if lines == 212 { 0x80 } else { 0 });
        vdp.set_reg(23, 0);
        vdp.set_reg(25, if scr == 12 { 0x08 } else { 0 });
        vdp.set_reg(26, 0);
        vdp.set_reg(27, 0);
    }

    /// 마지막 그림 + 글자 줄 → VRAM·팔레트 (9.0.23 `mp4_present`; V9990 출력은 없음)
    fn mp4_present(&mut self, dev: &mut VidDev<'_, '_>) {
        if dev.mp4.as_deref().is_some_and(|e| e.bg_busy()) {
            return; // 일꾼이 그림을 만드는 중 — `shown` 을 그대로 두어 다음에
        }
        if self.mp4 && !self.first_pic && (self.v9m != 0 || self.cart.active || dev.mp4.as_deref().is_some_and(|e| e.pic().is_some())) {
            self.first_pic = true;
            self.push_note([0xE5, self.v9m as u8, u8::from(self.cart.active), 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // 시험판: 첫 그림이 나옴
        }
        if self.cart_mode && !self.cart.active {
            self.shown = 0;
            return; // 자체 화면용으로 연 영상이 끝난 뒤: MSX 화면(VDP)에는 아무것도 쓰지 않음
        }
        if self.cart.active {
            // 카트리지 자체 화면으로: VDP·VRAM·팔레트는 건드리지 않고 자기 버퍼에만 그림 (영상 둘레 띠·글자 줄 바탕은 검정)
            let par = dev.par;
            let (w, h) = (self.cart.w as usize, self.cart.h as usize);
            if let (Some(buf), Some(eng)) = (dev.cart.as_deref_mut(), dev.mp4.as_deref()) {
                let bs = BarState { hidden: !self.ov_on, paused: self.paused, level: self.bar_level, cur: (self.mp_us * 15 / 1_000_000) as u32, total: self.frames };
                let ov = if self.ov_on { Some(&self.ov[..]) } else { None };
                if mmcart::frame_cart(buf, w, h, ov, if self.bar { Some(&bs) } else { None }, eng, par) {
                    self.cart.seq = self.cart.seq.wrapping_add(1);
                }
                if let Some(e) = dev.mp4.as_deref_mut() {
                    e.latch(); // 노트북 화면 전체(Q)로 보는 동안만 그림이 있음
                }
                self.bar_key = self.bar_key_now();
            }
            self.shown = 0;
            return;
        }
        if self.v9m != 0 {
            // V9990 으로 (글자 줄은 안 얹음). 위아래 띠 = 왼쪽·오른쪽 여백과 같은 MSX 테두리 색
            let p = dev.vdp.palette[usize::from(dev.vdp.backdrop() & 15)];
            let bg = u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]);
            let par = dev.par;
            if let (Some(o), Some(eng)) = (dev.v9.as_mut(), dev.mp4.as_deref()) {
                let bs = BarState { hidden: !self.ov_on, paused: self.paused, level: self.bar_level, cur: (self.mp_us * 15 / 1_000_000) as u32, total: self.frames };
                let ov = if self.ov_on { Some(&self.ov[..]) } else { None };
                mmv9::frame_bar(o.v, &mut o.mem, &mut self.v9prev, self.v9m, ov, if self.bar { Some(&bs) } else { None }, eng, bg, par);
                self.bar_key = self.bar_key_now();
                self.v9_first = true;
                // 겹쳐 그릴 원래 화질 그림을 같이 잡아 둠
                if let Some(e) = dev.mp4.as_deref_mut() {
                    e.latch_v9(o.mem.rgb);
                }
            }
            self.shown = 0;
            return;
        }
        let Some(eng) = dev.mp4.as_deref() else { return };
        let Some(pc) = eng.pic() else { return };
        let bytes = pc.bytes();
        if bytes == 0 || bytes > self.img.len() {
            return;
        }
        self.img[..bytes].copy_from_slice(&eng.image()[..bytes]);
        let (h, scr, w) = (pc.h, pc.scr, pc.w);
        let stride = pc.stride as usize;
        let npal = pc.npal as usize;
        let (mut dark, mut light, mut forced_green) = (0i32, 0i32, false);
        let bar = self.bar && h == 192 && stride * 212 <= self.img.len();
        if scr == 8 {
            dark = 0x00;
            light = OV_GREEN_GRB8;
        } else if scr >= 10 {
            dark = 0x00;
            light = OV_YJK_LIT_Y;
        } else {
            let (mut lo, mut hi) = (1i32 << 30, -1i32);
            for (k, p) in pc.pal.iter().enumerate().take(npal) {
                let l = 2 * i32::from(p[0]) + 4 * i32::from(p[1]) + 3 * i32::from(p[2]);
                if l < lo {
                    lo = l;
                    dark = k as i32;
                }
                if l > hi {
                    hi = l;
                    light = k as i32;
                }
            }
            let rgb = |k: usize, ch: usize| -> i32 { i32::from(pc.pal[k][ch]) };
            let g = ov_green_entry(npal, dark, &mut forced_green, &rgb);
            if g >= 0 {
                light = g;
            }
        }
        if !bar {
            ov_apply(&self.ov, self.ov_on, &mut self.img, scr, h, stride, w, dark, light); // 파란 표시줄이 있으면 옛 초록 글자 줄은 안 얹음
        }
        for (i, p) in pc.pal.iter().enumerate().take(npal) {
            dev.vdp.set_pal3(i, p[0], p[1], p[2]);
        }
        if forced_green && self.ov_on && !bar {
            dev.vdp.set_pal3(light as usize, OV_GREEN_R as u8, OV_GREEN_G as u8, OV_GREEN_B as u8); // 글자 줄이 켜졌을 때만
        }
        if bar {
            let ctx = self.bar_ctx();
            bar_paint(&ctx, &mut self.img, scr, stride, w, &pc.pal, npal);
            self.bar_key = self.bar_key_now();
            vram_put(dev.vdp, 0, &self.img[..stride * 212]);
        } else {
            vram_put(dev.vdp, 0, &self.img[..bytes]);
        }
        // 겹쳐 그릴 원래 화질 그림을 같이 잡아 둠
        if let Some(e) = dev.mp4.as_deref_mut() {
            e.latch();
        }
        self.shown = 0;
    }

    /// 엔진에서 소리를 해독해 믹서 고리에 넣음 (최대 `maxf` 덩어리)
    fn au_pump(&mut self, dev: &mut VidDev<'_, '_>, maxf: u32) {
        if !self.mp_au || self.mp_afin {
            return;
        }
        let (Some(eng), Some(snd)) = (dev.mp4.as_deref_mut(), dev.snd.as_deref_mut()) else { return };
        let mut rd = StreamRd(FileRd { host: &mut *dev.host, path: &self.path }, 2);
        let mut k = 0;
        while k < maxf && snd.ext_free() > 4096 && eng.audio_ready(&mut rd) {
            match eng.audio_next(&mut rd) {
                None => {
                    snd.ext_finish();
                    self.mp_afin = true;
                    break;
                }
                Some((pcm, n, ch, hz)) => snd.ext_push(pcm, n as usize, ch as usize, hz),
            }
            k += 1;
        }
    }

    /// 그 시각에서 소리를 멈춘 채 준비 (약 0.9초 미리 해독)
    fn au_start(&mut self, dev: &mut VidDev<'_, '_>, at_ms: u32) {
        self.au_seek(dev, at_ms);
        self.au_pump(dev, 40);
    }

    /// 소리 자리만 옮김 (해독은 안 함)
    fn au_seek(&mut self, dev: &mut VidDev<'_, '_>, at_ms: u32) {
        if !self.mp_au {
            return;
        }
        if let Some(s) = dev.snd.as_deref_mut() {
            s.ext_clear();
        }
        self.mp_afin = false;
        self.mp_aon = false;
        self.mp_aoff = false;
        self.mp_stall = 0;
        self.mp_el_last = 0;
        self.mp_clk = false;
        if let Some(eng) = dev.mp4.as_deref_mut() {
            self.mp_base = eng.audio_seek(at_ms);
        }
    }

    fn au_close(&mut self, dev: &mut VidDev<'_, '_>) {
        if self.mp_au
            && let Some(s) = dev.snd.as_deref_mut()
        {
            s.ext_close();
        }
        self.mp_au = false;
        self.mp_aon = false;
        self.mp_afin = false;
        self.mp_aoff = false;
    }

    /// 엔진의 찾기·그림 한 장 (`t_ms` 시각). 엔진이 없으면 -1
    fn eng_frame(&mut self, dev: &mut VidDev<'_, '_>, t: u32, budget_ms: u32) -> i32 {
        let par = dev.par;
        let Some(eng) = dev.mp4.as_deref_mut() else { return -1 };
        eng.frame_par(&mut FileRd { host: &mut *dev.host, path: &self.path }, t, budget_ms, par)
    }

    fn eng_seek(&mut self, dev: &mut VidDev<'_, '_>, t: u32) -> u32 {
        let Some(eng) = dev.mp4.as_deref_mut() else { return 0 };
        let r = eng.seek(&mut FileRd { host: &mut *dev.host, path: &self.path }, t);
        eng.fps_restart();
        r
    }

    fn eng_seek_ahead(&mut self, dev: &mut VidDev<'_, '_>, now: u32, t: u32) -> u32 {
        let Some(eng) = dev.mp4.as_deref_mut() else { return 0 };
        let r = eng.seek_ahead(&mut FileRd { host: &mut *dev.host, path: &self.path }, now, t);
        eng.fps_restart();
        r
    }

    /// 넘기기를 일꾼에 맡길 수 있으면 걸어 두고 `true` (바로 돌아감). 원본은 첫 그림과 소리 0.9 초를 그 자리에서 풀어, 큰 영상은 넘길 때마다
    /// 메인 고리가 0.1 초쯤 멈추고 MSX 소리가 끊겼다 (2026-12-23 80TV). 일꾼이 없으면 `false` — 부른 쪽이 원본처럼
    fn seek_begin(&mut self, dev: &mut VidDev<'_, '_>, want: u32) -> bool {
        if !Self::workers(dev) || !dev.mp4.as_deref().is_some_and(|e| e.bg_ready()) {
            return false;
        }
        let now = (self.mp_us / 1000) as u32;
        let (from, show) = match self.seek {
            Some(s) if !s.placed => (s.from, s.show),
            Some(_) => (now, true),
            None => (now, false),
        };
        self.seek = Some(SeekWait { from, want, placed: false, show, ticks: 0, dry: 0 });
        self.mp_us = u64::from(want) * 1000; // POS 는 곧 갈 자리를 알림
        if self.mp_au {
            if let Some(s) = dev.snd.as_deref_mut() {
                s.ext_play(false);
            }
            self.mp_aon = false;
        }
        true
    }

    /// 걸어 둔 넘기기를 한 걸음 (프레임 끝마다, 기다리지 않음): 하던 해독이 끝나면 자리를 옮기고, 새 자리의 첫 그림이 나오면 보이고 끝냄
    fn seek_step(&mut self, dev: &mut VidDev<'_, '_>, mut s: SeekWait) {
        s.ticks += 1;
        self.seek = Some(s);
        if !s.placed {
            let Some(eng) = dev.mp4.as_deref_mut() else { return };
            if eng.bg_busy() {
                return;
            }
            let old = eng.bg_collect(); // 옛 자리의 그림
            if s.show && old.is_some_and(|r| r > 0) {
                self.mp4_present(dev);
            }
            let ahead = s.want > s.from;
            let a = if ahead { self.eng_seek_ahead(dev, s.from, s.want) } else { self.eng_seek(dev, s.want) };
            self.mp_us = u64::from(a) * 1000;
            self.au_seek(dev, a);
            self.seek = if ahead && a == s.from { None } else { Some(SeekWait { placed: true, show: false, ticks: 0, ..s }) }; // 뒤에 갈 곳이 없으면 그 자리에서 이어서
            self.bg_post(dev, a);
            return;
        }
        self.au_pump(dev, 4);
        let r = dev.mp4.as_deref_mut().and_then(|e| e.bg_collect()).unwrap_or(0);
        if r > 0 {
            self.mp4_present(dev);
        }
        if r != 0 || s.ticks >= SEEK_WAIT_MAX {
            self.seek = None;
        } else if !dev.mp4.as_deref().is_some_and(|e| e.bg_busy()) {
            s.dry += 1;
            self.seek = Some(s);
            self.bg_post(dev, (self.mp_us / 1000) as u32 + u32::from(s.dry) * SEEK_DRY_MS);
        }
    }

    /// MP4 재생 중 프레임 끝마다 (9.0.23 `mp4_tick`): 소리 시계에 맞춰 영상 시계를 가게 하고 그림을 만들어 올림
    fn mp4_tick(&mut self, dev: &mut VidDev<'_, '_>) {
        // 끝난 해독 일을 칸에서 비움 (재생을 멈춘 뒤 남아 있으면 끌 때 `join slots` 에 걸려 있었음)
        if let Some(f) = dev.fork
            && f.has_slot(VID_SLOT)
        {
            f.poll(VID_SLOT);
        }
        if dev.mp4.is_none() {
            return;
        }
        if (dev.v9.is_none() && self.v9m != 0) || (dev.cart.is_none() && self.cart.active) {
            self.screen_end(dev); // 내보내던 Gfx9000 이나 자체 화면 버퍼가 없어짐
        }
        if let Some(s) = self.seek {
            self.seek_step(dev, s);
            return;
        }
        let mut post = None;
        if self.playing && !self.paused {
            let tk = if dev.vdp.reg[9] & 2 != 0 { 20000u64 } else { 16667 };
            if self.mp_au && !self.mp_aoff && dev.snd.is_some() {
                self.au_pump(dev, 4);
                let Some(snd) = dev.snd.as_deref_mut() else { return };
                if !self.mp_aon {
                    snd.ext_play(true);
                    self.mp_aon = true;
                    if !self.first_au {
                        self.first_au = true;
                        self.push_note([0xE6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // 시험판: 첫 소리가 나감
                    }
                }
                let el = snd.ext_elapsed();
                // 소리 시계(el)가 한꺼번에 뛰어도 그림이 뚝뚝 끊기지 않게, 화면 시계는 프레임마다 일정하게 가고 소리 시계 쪽으로 천천히 맞춤
                // 귀에 들리는 위치 = 섞은 위치 - 대기 중인 소리
                let heard = ((u64::from(el) * 1000 / 48000) as u32).saturating_sub(self.snd_lag);
                let a_us = u64::from(self.mp_base.wrapping_add(heard)) * 1000;
                let d = a_us as i64 - self.mp_us as i64;
                if !self.mp_clk || !(-250_000..=250_000).contains(&d) {
                    self.mp_us = a_us;
                    self.mp_clk = true;
                } else {
                    self.mp_us += tk;
                    let d = a_us as i64 - self.mp_us as i64;
                    self.mp_us = self.mp_us.saturating_add_signed(d / 16);
                }
                if snd.ext_ended() {
                    self.mp_aoff = true; // 소리가 끝남 → 이어서 프레임 시계
                } else if el == self.mp_el_last && snd.pcm_ready() > 2400 {
                    self.mp_stall += 1;
                    if self.mp_stall > 60 {
                        self.mp_aoff = true; // 1초 넘게 소리가 안 나감(믹서가 안 돎) → 프레임 시계
                        snd.ext_play(false);
                    }
                } else {
                    self.mp_stall = 0;
                }
                self.mp_el_last = el;
            } else {
                self.mp_us += tk;
            }
            let t = (self.mp_us / 1000) as u32;
            // 일꾼 코어가 있으면 해독은 거기서 (MSX 는 기다리지 않음): 다 된 그림을 거둬 올리고, 다음 것은 아래에서 맡김
            let bg = dev.fork.is_some_and(|f| f.has_slot(VID_SLOT) && f.lanes() > 1) && dev.mp4.as_deref().is_some_and(|e| e.bg_ready());
            let r = if bg {
                dev.mp4.as_deref_mut().and_then(|e| e.bg_collect()).unwrap_or(0)
            } else {
                self.eng_frame(dev, t, 12) // 해독은 한 프레임에 12 ms 까지 (9.0.23)
            };
            if r > 0 {
                self.mp4_present(dev);
            }
            post = bg.then_some(t);
            let ended = dev.mp4.as_deref().is_some_and(|e| e.ended());
            if (r < 0 || ended) && t >= self.mp_len_ms {
                self.playing = false;
                if r < 0 {
                    self.cmd_bits = self.dbits(dev);
                    self.note_err(line!() as u16, 0xF3, r); // 해독기가 프레임을 못 냄 (음수)
                }
                self.st_set(ST_END, 1);
                self.cmd_bits = self.dbits(dev);
                self.note_cmd(0xEE, true);
                if self.mp_au {
                    if let Some(s) = dev.snd.as_deref_mut() {
                        s.ext_play(false);
                    }
                    self.mp_aon = false;
                }
                self.screen_end(dev); // 영상이 끝나면 V9990 화면을 끄고 VDP 화면으로
            }
        }
        if self.bar && self.opened && self.shown >= 0 && self.bar_key_now() != self.bar_key {
            self.shown = -1; // 표시줄에 보이는 것이 바뀜
        }
        if self.shown < 0 {
            self.mp4_present(dev);
        }
        // 그림을 다 올린 뒤에 맡김 (맡긴 동안은 엔진의 그림을 못 봄)
        if let Some(t) = post
            && self.playing
        {
            self.bg_post(dev, t);
        }
    }

    fn bg_post(&mut self, dev: &mut VidDev<'_, '_>, t: u32) {
        let (Some(eng), Some(fork)) = (dev.mp4.as_deref_mut(), dev.fork) else { return };
        let mut rd = StreamRd(FileRd { host: &mut *dev.host, path: &self.path }, 0);
        let spawned = eng.bg_post(&mut rd, t).map(|job| fork.spawn(VID_SLOT, job));
        if spawned == Some(false) {
            eng.bg_unpost(); // 앞에 물린 일이 아직 칸에 있음: 다음 프레임에
        }
    }

    // ---- 소리 ----
    fn snd_cmd(dev: &mut VidDev<'_, '_>, c: u8, param: u16) {
        if let Some(s) = dev.snd.as_deref_mut() {
            s.write(2, param as u8);
            s.write(3, (param >> 8) as u8);
            s.write(0, c);
        }
    }

    /// 다음 프레임의 MP3 조각을 소리 FIFO 로. 기다리지 않는다: 읽기가 아직 안 왔으면 `None` (같은 프레임으로 다음에 다시 — 받은 만큼은 이어 받음), 못 읽으면 `Some(false)` + 오류 상태
    fn feed_one(&mut self, dev: &mut VidDev<'_, '_>) -> Option<bool> {
        if !dev.avail || self.feed >= self.frames {
            return Some(false);
        }
        let slen_ = (self.mv_fsz - self.mv_snd) as usize; // 소리 칸 길이 (MV2 3584, MV5~MVC 4608)
        let off = MV2_HDR.wrapping_add(self.feed.wrapping_mul(self.mv_fsz)).wrapping_add(self.mv_snd);
        usb_route(ROUTE_VID_FEED); // 시험판 길 이름표
        let r = vrd_nb(dev.host, 1, &self.path, off, &mut self.sbuf[..slen_], &mut self.fd_done);
        usb_route(0);
        match r {
            None => return None,
            Some(false) => {
                self.note_err(line!() as u16, 0xF4, -1); // 소리 조각 읽기 실패
                self.st_set(ST_ERR, 3);
                return Some(false);
            }
            Some(true) => {}
        }
        let mut n = usize::from(self.sbuf[0]) * 32;
        if n > slen_ - 1 {
            n = slen_ - 1;
        }
        if let Some(s) = dev.snd.as_deref_mut() {
            for i in 0..n {
                s.write(1, self.sbuf[1 + i]);
            }
        }
        self.feed += 1;
        Some(true)
    }

    /// 소리 시계를 그 프레임에서 시작 (멈춘 채)
    fn sound_open(&mut self, dev: &mut VidDev<'_, '_>, at: u32) {
        let rate = if self.mv != 0 { 150 / self.mv_k.max(1) } else { 150 }; // 프레임 속도 (MV5~MVC 는 k/15 초)
        Self::snd_cmd(dev, 0x05, rate as u16);
        Self::snd_cmd(dev, 0x04, 0);
        Self::snd_cmd(dev, 0x01, at as u16);
        self.feed = at;
        self.fd_done = 0; // 걸려 있던 소리 조각 읽기는 버림
        self.snd_started = false;
    }

    fn snd_position(dev: &VidDev<'_, '_>) -> u32 {
        dev.snd.as_deref().map_or(0, MvSnd::position)
    }

    fn snd_start_if_ready(&mut self, dev: &mut VidDev<'_, '_>) {
        if self.playing && !self.paused && !self.snd_started && (self.feed >= self.frames || self.feed >= START_MIN + Self::snd_position(dev)) {
            Self::snd_cmd(dev, 0x02, 0);
            self.snd_started = true;
        }
    }

    // ---- 열기 ----
    #[track_caller]
    fn open_fail(&mut self, code: u8) {
        self.open_fail_at(core::panic::Location::caller().line() as u16, code, -1);
    }

    /// 열기 실패: `at` = 소스 줄 또는 0x8000+자리 번호(OPEN 의 검사 사슬), `why` = 해독기 이유(없으면 음수)
    fn open_fail_at(&mut self, at: u16, code: u8, why: i32) {
        self.open_err = code;
        self.note_err(at, code, why);
        self.st_set(ST_ERR, 2);
        self.res_clear();
        self.res_put(code);
    }

    /// 머리 `h` 가 MMCSD_MV 일 때: 형식 판별·오류 검사·열기 (실패하면 오류 코드를 이미 남김)
    fn mv_open(&mut self, dev: &mut VidDev<'_, '_>, h: &[u8], scr: i32) {
        let Some(i) = MVF.iter().position(|m| m.c == mv_header_letter(h).to_ascii_uppercase()) else {
            self.open_fail(if mv_header_letter(h) == b'2' { MP4E_PROFILE } else { MP4E_READ });
            return;
        };
        if MVF[i].scr != scr {
            self.open_fail(MP4E_PROFILE); // 머리 글자와 P4 가 다름 → 오류 4
            return;
        }
        if !dev.vdp.v9938 || (scr >= 10 && !dev.vdp.v9958) {
            self.open_fail(MP4E_SCREEN); // V9938: SCREEN 10~12 불가 → 오류 6
            return;
        }
        if scr != 5 && scr != 6 && dev.vdp.vram_mask < 0x1FFFF {
            self.open_fail(MP4E_SCREEN); // VRAM 64KB: SCREEN 7·8·10~12 불가 → 오류 6
            return;
        }
        self.mv = scr;
        self.mv_fsz = MVF[i].fsz;
        self.mv_pic = MVF[i].pic;
        self.mv_pal = MVF[i].pal;
        self.mv_snd = MVF[i].snd;
        self.mv_w = if scr == 6 || scr == 7 { 512 } else { 256 };
        self.mv_k = if h[0x20] != 0 { i32::from(h[0x20]) } else { 3 };
        self.mv_lines = if h[0x21] == 212 { 212 } else { 192 };
        self.bar = self.mv_lines == 192;
        self.bar_level = 0;
        self.bar_key = !0;
        self.mv_bar_frame = 0;
        let mut n = le32(&h[0x18..]);
        let fit = if self.fsize > MV2_HDR { (self.fsize - MV2_HDR) / self.mv_fsz } else { 0 };
        if n == 0 || n > fit {
            n = fit;
        }
        if n == 0 {
            self.mv = 0;
            self.open_fail(MP4E_READ);
            return;
        }
        self.frames = n;
        self.mv_regs(dev.vdp, i);
        self.sound_open(dev, 0);
        if !self.draw(dev, 0) {
            self.mv = 0;
            self.open_fail(MP4E_READ);
            return;
        }
        self.opened = true;
        self.note_out(dev, scr, 2);
        self.res_clear();
    }

    /// 열 수 있는 MP4 화면 번호인가 (5~8·10~12, 13·14 = V9990 은 Gfx9000 이 있을 때만, 15 = 카트리지 자체 화면은 그림 버퍼가 있을 때만)
    fn scr_ok_mp4(scr: i32, v9: bool, cart: bool) -> bool {
        (5..=8).contains(&scr) || scr == 12 || scr == 10 || scr == 11 || (mmv9::is(scr) && v9) || (scr == mmcart::P4_CART && cart)
    }

    fn cmd_open(&mut self, dev: &mut VidDev<'_, '_>) {
        let f = usize::from(self.arg[0]) | usize::from(self.arg[1]) << 8;
        let it = usize::from(self.arg[2]) | usize::from(self.arg[3]) << 8;
        let mut scr = i32::from(self.arg[4]);
        self.status &= !(ST_ERR | ST_END);
        self.thumb.interrupt(dev.mp4.as_deref_mut()); // 진행 중인 썸네일이 있으면 먼저 버리고 엔진을 되돌림 (`set_raw`·열림이 재생에 섞이지 않게)
        self.au_close(dev);
        if self.mp4 {
            if let Some(e) = dev.mp4.as_deref_mut() {
                e.close();
            }
            self.mp4 = false;
        }
        self.screen_end(dev);
        self.first_pic = false;
        self.first_au = false;
        self.cart_mode = false;
        // P4 = 16 은 여기부터 SCREEN 5 와 똑같이 다룸 (겹침 표시만 따로 적어 둠)
        self.superimpose = false;
        let superimpose = scr == i32::from(P4_SUPER);
        if superimpose {
            scr = 5;
        }
        self.opened = false;
        self.playing = false;
        self.paused = false;
        self.shown = -1;
        self.mi_ok = false;
        self.frames = 0; // 앞 파일의 길이가 INFO 에 남지 않게
        self.mv = 0;
        self.mv_fsz = MV2_FRAME;
        self.mv_snd = MV2_SND;
        self.mv_k = 1;
        self.mv_lines = 192;
        self.mv_w = 256;
        if !dev.avail {
            self.open_fail(MP4E_READ);
            return;
        }
        if f == 0xFFFD {
            // 방금 SETPATH 로 보낸 MSX 디스크 파일 (9.0.23 8.0.109): 드라이브 글자 + DOS 경로 → 가상 하드 폴더 안의 호스트 파일 (`UsbHost::disk_find` = `vhd_dfind`)
            if !dev.host.has_disk() || !self.dpath_ok {
                self.open_fail(MMV_DISKERR);
                return;
            }
            let dn = slen(&self.dpath);
            match dev.host.disk_find(usize::from(self.ddrv), &self.dpath[..dn], &mut self.path) {
                DiskFind::Host(_, sz) => self.fsize = sz,
                DiskFind::Missing => {
                    self.open_fail(MMV_DISKERR);
                    return;
                }
                DiskFind::NotVhd => {
                    self.open_fail(MMV_DISKNOTVHD);
                    return;
                }
            }
        } else if f == 0xFFFF {
            // P0P1 = FFFFh → USB 직접 접근에서 마지막 LIST 의 it 번째 파일
            let sep = dev.host.sep();
            let Some(sz) = dev.usb.entry_file(it, sep, &mut self.path) else {
                self.open_fail(MP4E_READ);
                return;
            };
            self.fsize = sz;
        } else {
            // 호스트 폴더 방식은 목록이 없어 열 수 없음
            self.open_fail(MP4E_READ);
            return;
        }
        if scr != 2 {
            // 머리가 MMCSD_MV 면 MV5~MVC: 설정(P4)과 상관없이 자기 머리의 화면으로 상영한다
            let mut h16 = [0u8; 0x40];
            if vrd(dev.host, &self.path, 0, &mut h16) {
                let mvs = mv_screen_of_header(&h16);
                if mvs != 0 {
                    self.mv_open(dev, &h16, mvs);
                    return;
                }
            }
        }
        if scr == mmcart::P4_CART && mmcart::pick(dev.cart.as_deref().map_or(0, <[u32]>::len), Self::workers(dev), (self.cart.target_w, self.cart.target_h)).is_none() {
            self.open_fail_at(0x800E, MP4E_SCREEN, -1); // 자체 화면 메모리 없음 (오류 6 을 다시 씀)
            return;
        }
        if scr != 2 && !Self::scr_ok_mp4(scr, dev.v9.is_some(), dev.cart.is_some()) {
            self.open_fail_at(0x800B, MP4E_SCREEN, -1); // MP4·MOV·M4V·AVI 는 설정 SCREEN 을 따름
            return;
        }
        if scr != 2 {
            // MP4: 구조만 읽어 INFO·오류 코드
            let mut e = mp4info::probe(&mut FileRd { host: &mut *dev.host, path: &self.path }, self.fsize, &mut self.mi);
            let mut at: u16 = if e == MP4E_NONE { 0 } else { 0x8001 }; // 시험판 기록: 어느 검사에서 걸렸는가
            self.mi_ok = e == MP4E_NONE;
            let (w, hh) = (u32::from(self.mi.width), u32::from(self.mi.height));
            if (e == MP4E_NONE || e == MP4E_NOMOOV) && w != 0 && !mp4info::lim_size_ok(w, hh) {
                e = MP4E_TOOBIG; // 4K 는 조각 MP4 여도 "크기 초과" 로 안내
                at = 0x8002;
            }
            if e == MP4E_NONE && self.mi.vcodec == 0x6176_6331 /* avc1 */ && self.mi.avc_profile != 66 && self.mi.avc_profile != 77 && self.mi.avc_profile != 100 {
                e = MP4E_PROFILE;
                at = 0x8003;
            }
            let v = &*dev.vdp;
            let v9o = mmv9::is(scr); // V9990 으로 내보냄
            let cart = scr == mmcart::P4_CART; // 카트리지 자체 화면으로 내보냄 (VDP 를 안 씀: V9990 길과 같이 VDP 검사를 건너뜀)
            let v9o_or_cart = v9o || cart;
            if e == MP4E_NONE && v9o && dev.v9.is_none() {
                e = MP4E_SCREEN; // Gfx9000 없음 (AVI 도 V9990 으로 내보냄)
                at = 0x8004;
            }
            if e == MP4E_NONE && !v9o_or_cart && (!v.v9938 || scr == 10 || scr == 11) {
                e = MP4E_SCREEN; // MSX1·10/11
                at = 0x8005;
            }
            if e == MP4E_NONE && !v9o_or_cart && scr == 12 && !v.v9958 {
                e = MP4E_SCREEN; // YJK 는 V9958 이상만
                at = 0x8006;
            }
            if e == MP4E_NONE && !v9o_or_cart && (scr == 8 || scr == 12) && v.vram_mask < 0x1FFFF {
                scr = 5; // VRAM 64KB 면 SCREEN 5(16색)로 대신
            }
            if e == MP4E_NONE && !v9o_or_cart && scr == 7 && v.vram_mask < 0x1FFFF {
                e = MP4E_SCREEN;
                at = 0x8007;
            }
            let mut why = -1i32;
            self.mp_clk = false;
            if e == MP4E_NONE {
                let (lines, fit, dither, maxfps) = (i32::from(self.arg[5]), i32::from(self.arg[8]), i32::from(self.arg[9]), i32::from(self.arg[10]));
                e = match dev.mp4.as_deref_mut() {
                    None => {
                        at = 0x8008;
                        MP4E_NODECODER // 해독기가 없는 판
                    }
                    Some(eng) => {
                        let mut e = eng.open(&mut FileRd { host: &mut *dev.host, path: &self.path }, self.fsize, if v9o_or_cart { 5 } else { scr }, lines, fit, dither, maxfps);
                        if e != MP4E_NONE {
                            at = 0x8009;
                            why = eng.why();
                        }
                        if e == MP4E_PROFILE {
                            e = mp4info::lim_error_from_why(eng.why()); // 이유에 따라 4(프로파일) / 13(크기) / 14(해독 실패)
                        }
                        e
                    }
                };
            }
            if e != MP4E_NONE {
                self.open_fail_at(at, e, why);
                return;
            }
            self.note_out(dev, scr, if cart { 4 } else { u8::from(v9o) });
            self.mp4 = true;
            self.v9_scr = 0;
            self.superimpose = superimpose;
            self.mp_us = 0;
            self.seek = None;
            self.mp_len_ms = dev.mp4.as_deref().map_or(0, |e| e.len_ms());
            let f = (u64::from(self.mp_len_ms) * 15 / 1000) as u32;
            self.frames = if f != 0 { f } else { 1 };
            if cart {
                // 15 는 VDP 도 V9990 도 건드리지 않고 카트리지 자기 버퍼에 (해독 그림은 변환 없이 `rgb32` 로 바로)
                self.bar = true;
                self.bar_level = 0;
                self.bar_key = !0;
                if let Some(e) = dev.mp4.as_deref_mut() {
                    e.set_raw(true);
                    e.set_v9(mmcart::CART_SCR, 0);
                }
                let len = dev.cart.as_deref().map_or(0, <[u32]>::len);
                if let Some((w, h)) = mmcart::pick(len, Self::workers(dev), (self.cart.target_w, self.cart.target_h)) {
                    if let Some(b) = dev.cart.as_deref_mut() {
                        b[..w * h].fill(0); // 처음 한 장이 나오기 전엔 검정
                    }
                    self.cart.begin(w, h);
                    self.cart_mode = true;
                }
            } else if v9o {
                // 13·14 는 VDP 를 건드리지 않고 V9990 포트로
                self.bar = true;
                self.bar_level = 0;
                self.bar_key = !0;
                if let Some(e) = dev.mp4.as_deref_mut() {
                    e.set_raw(true);
                    e.set_v9(scr, if scr == mmv9::B2_16 { 384 } else { 768 });
                }
                self.v9m = scr;
                self.v9_scr = scr;
                if let Some(o) = dev.v9.as_mut() {
                    mmv9::start(o.v, &mut self.v9prev, scr);
                }
            } else {
                self.bar = self.arg[5] != 212;
                self.bar_level = 0;
                self.bar_key = !0;
                Self::screen_bitmap(dev.vdp, scr, if self.arg[5] == 212 || self.bar { 212 } else { 192 });
            }
            self.eng_frame(dev, 0, 0);
            self.mp4_present(dev);
            if dev.snd.is_none() {
                self.note_err(0x800C, 0xF1, -1); // 소리 장치 없음 — 소리 없이 재생
            }
            if dev.snd.is_some() {
                let au = dev.mp4.as_deref_mut().is_some_and(|e| e.audio_open(&mut FileRd { host: &mut *dev.host, path: &self.path }));
                if !au {
                    self.note_err(0x800D, 0xF2, -1); // 소리 길이 없거나 열기 실패 — 소리 없이 재생
                }
                if au {
                    if let Some(s) = dev.snd.as_deref_mut() {
                        s.ext_open();
                    }
                    self.mp_au = true;
                    self.au_start(dev, 0);
                }
            }
            self.opened = true;
            self.res_clear();
            return;
        }
        // MV2
        let mut h = [0u8; 0x40];
        if !vrd(dev.host, &self.path, 0, &mut h) || &h[..8] != b"MMCSD_MV" || mv_header_letter(&h) != b'2' {
            self.open_fail(MP4E_READ);
            return;
        }
        let mut n = le32(&h[0x18..]);
        let fit = if self.fsize > MV2_HDR { (self.fsize - MV2_HDR) / MV2_FRAME } else { 0 };
        if n == 0 || n > fit {
            n = fit;
        }
        if n == 0 {
            self.open_fail(MP4E_READ);
            return;
        }
        self.frames = n;
        screen2(dev.vdp);
        self.sound_open(dev, 0);
        if !self.draw(dev, 0) {
            self.open_fail(MP4E_READ);
            return;
        }
        self.opened = true;
        self.note_out(dev, 2, 3);
        self.res_clear(); // INFO 를 OPEN 직후에 읽어도 되게 미리 채움
    }

    fn cmd_info(&mut self) {
        self.res_clear();
        let mut v = [self.frames.min(65535) as u16, 256, 192, 1500];
        if self.mi_ok {
            // MP4: 길이(1/15초)·가로·세로·원본 fps×100·소리
            let len = (u64::from(if self.mp4 { self.mp_len_ms } else { self.mi.dur_ms }) * 15 / 1000) as u32;
            v = [len.min(65535) as u16, self.mi.width, self.mi.height, self.mi.fps100.min(65535) as u16];
        }
        if self.mv != 0 && self.opened {
            let len = self.frames.wrapping_mul(self.mv_k as u32);
            v = [len.min(65535) as u16, self.mv_w as u16, self.mv_lines as u16, (1500 / self.mv_k.max(1)) as u16]; // MV5~MVC: 길이 1/15초 = 프레임 × k
        }
        for x in v {
            self.res_put(x as u8);
            self.res_put((x >> 8) as u8);
        }
        let a = if self.mi_ok { u8::from(self.mi.has_audio != 0) } else { 1 };
        self.res_put(a);
    }

    fn command(&mut self, c: u8, dev: &mut VidDev<'_, '_>) {
        self.n_cw = self.n_cw.saturating_add(1);
        self.last_cmd = c;
        self.cmd = c;
        self.argn = 0;
        self.txtm = false;
        self.thumb.end_get();
        if let Some(n) = MmUsb::args(c) {
            // USB 직접 접근 (20h~29h)
            self.usbm = true;
            if n == 0 {
                self.ustat = dev.usb.run(dev.host, dev.avail, c, &self.arg);
                self.cmd = 0;
                self.cmd_bits = self.dbits(dev);
                self.note_cmd(c, true);
            }
            return;
        }
        self.usbm = false;
        match c {
            // IDENT: 'X' 'V' 'D' 01h + 능력 (bit0 USB 직접 접근 20h~29h, bit1 영상 OPEN 을 USB 에서, bit2 TEXT 30h 글자 그리기(글꼴이 끼워져 있을 때만), bit3 MP4 재생(해독기가 생기면), bit4 USB, bit5 MSX 디스크 파일(가상 하드 폴더 안만), bit6 V9990(없음), bit7 본체 VDP 가 지금 V9968 (옵션>화면>VDP 종류·기종·MSX1 여부를 반영 — 바꾸면 기종이 재시작되므로 새로 읽게 됨. S#1 은 처음에 V9958 로 읽혀 V9968 을 알 수 없음))
            0x01 => {
                self.res_clear();
                let caps = (if dev.avail { 0x03 } else { 0x00 }) | (if dev.text.is_some() { 0x04 } else { 0x00 }) | (if self.mp4_caps || dev.mp4.is_some() { 0x08 } else { 0x00 }) | (if dev.avail { 0x10 } else { 0x00 }) | (if dev.host.has_disk() { 0x20 } else { 0x00 }) | (if dev.v9.is_some() { 0x40 } else { 0x00 }) | (if dev.vdp.v9968 { 0x80 } else { 0x00 });
                for b in [b'X', b'V', b'D', 0x01, caps] {
                    self.res_put(b);
                }
                self.note_cap(1, caps, 0, dev);
            }
            0x08 => self.cmd_info(),
            // EXTCAP: 'E' 'X' 01h + 능력(bit0 썸네일 있음, bit1 느린 길 = 기다리지 않는 읽기가 없어 요청 동안 MSX 가 읽기를 기다림, bit2 대비 자동 조정, bit3 MV 형식, bit4 색 썸네일 34h) + 가로·세로(112·32).
            // IDENT 와 따로 둔 확장 능력: 02h 를 모르는 옛 판은 앞의 결과가 남을 수 있으므로 서명(`EX`)이 없으면 "없음"으로 본다
            0x02 => {
                self.res_clear();
                let io = dev.avail || dev.host.has_disk();
                let mp4_thumb = (self.mp4_caps || dev.mp4.is_some()) && io;
                // MV 형식(MV2~MVC) 썸네일은 해독기 없이 되므로 읽을 길만 있으면 켠다 (bit3)
                let caps = if io { (if mp4_thumb { mmthumb::CAP_THUMB } else { 0 }) | mmthumb::CAP_MV | mmthumb::CAP_CONTRAST | mmthumb::CAP_COLOR | if dev.host.nb_chunk() == 0 { mmthumb::CAP_SLOW } else { 0 } } else { 0 };
                // 끝 바이트 caps2 (옛 프로그램은 앞 6바이트만 읽어도 됨): bit0 카트리지 자체 화면 있음 · bit1 큰 화면 가능 · bit2 UI 층(꺼 둠) · bit3 SUPERIMPOSE(P4 = 16) 겹침 가능 · bit4 재생 중 Q 로 보기 바꾸기
                let blen = dev.cart.as_deref().map_or(0, <[u32]>::len);
                let caps2 = (if blen >= mmcart::SMALL_N { mmcart::CAP2_SCREEN } else { 0 }) | (if mmcart::large_ok(blen, Self::workers(dev)) { mmcart::CAP2_LARGE } else { 0 });
                // 겹침은 일꾼 해독에서만 큰 그림이 나오고, SCREEN 5 라 MSX1 에는 없음
                let over = dev.vdp.v9938 && Self::workers(dev) && dev.mp4.as_deref().is_some_and(|e| e.can_overlay());
                let caps2 = caps2 | if over { mmcart::CAP2_SUPER | mmcart::CAP2_VIEWKEY } else { 0 };
                for b in [b'E', b'X', mmthumb::EXT_VER, caps, mmthumb::TW as u8, mmthumb::TH as u8, caps2] {
                    self.res_put(b);
                }
                self.note_cap(2, caps, caps2, dev);
            }
            // TEXT: 인자(앞머리 5 + 글자)를 다 받으면 그림
            0x30 => {
                self.txtm = true;
                self.tstat = 0;
                self.txt_n = 0;
                self.txt_pos = 0;
                self.cmd_bits = self.dbits(dev);
                self.note_cmd(0x30, true); // 시험판 기록: TEXT 시작 (처음 4 번만)
            }
            // OVL: 이후 25h 쓰기 4096 바이트가 글자 줄
            0x0D => self.ov_rx = 0,
            // SETPATH: 드라이브 1바이트 + 경로(0 끝)를 인자로 받음 (MSX 디스크 파일 길이 있을 때만)
            0x2A if dev.host.has_disk() => self.dpath_ok = false,
            _ => {}
        }
        match c {
            // 인자 없는 명령은 바로 실행
            0x03 => {
                let old = false;
                if !old
                    && self.opened
                    && self.mp4
                    && self.v9_scr != 0
                    && self.v9m == 0
                    && let Some(o) = dev.v9.as_mut()
                {
                    // V9990 으로 보던 영상이 끝난 뒤 다시 재생: V9990 화면을 다시 켬 (안 켜면 VDP 화면에 그려 MSX 화면이 깨짐)
                    self.v9m = self.v9_scr;
                    mmv9::start(o.v, &mut self.v9prev, self.v9_scr);
                    if let Some(e) = dev.mp4.as_deref_mut() {
                        e.set_raw(true);
                    }
                }
                if self.opened && self.mp4 && self.cart_mode && !self.cart.active {
                    // 자체 화면용 영상이 끝난(또는 찾기만 한) 뒤 다시 재생: 자체 화면을 다시 켬
                    let (w, h) = (self.cart.w as usize, self.cart.h as usize);
                    if let Some(b) = dev.cart.as_deref_mut().filter(|b| b.len() >= w * h) {
                        b[..w * h].fill(0);
                        if let Some(e) = dev.mp4.as_deref_mut() {
                            e.set_raw(true);
                        }
                        self.cart.begin(w, h);
                    }
                }
                if self.opened && self.mp4 {
                    // 끝난 뒤 PLAY 면 처음부터
                    if self.status & ST_END != 0 && !self.seek_begin(dev, 0) {
                        let a = self.eng_seek(dev, 0);
                        self.mp_us = u64::from(a) * 1000;
                        self.eng_frame(dev, a, 0);
                        self.mp4_present(dev);
                        self.au_start(dev, a);
                    }
                    self.playing = true;
                    self.paused = false;
                    self.status &= !ST_END;
                } else if self.opened {
                    self.playing = true;
                    self.paused = false;
                    self.status &= !ST_END;
                    if self.snd_started {
                        Self::snd_cmd(dev, 0x02, 0);
                    } else {
                        self.snd_start_if_ready(dev);
                    }
                }
            }
            0x04 => {
                if self.opened && self.playing {
                    self.paused = true;
                    if !self.mp4 {
                        Self::snd_cmd(dev, 0x03, 0);
                    } else if self.mp_au {
                        if let Some(s) = dev.snd.as_deref_mut() {
                            s.ext_play(false);
                        }
                        self.mp_aon = false;
                    }
                }
            }
            // THUMBGET: 25h 에서 결과 1795 바이트 (코드 1 + 영상 길이 2 + 그림 1792). 읽기가 시작되면 "준비됨" 비트가 꺼진다
            0x32 => self.thumb.get_begin(),
            // THUMBABORT: 진행 중인 썸네일을 취소 (엔진 되돌림·바쁨 끔·결과는 "없음/취소됨" 16)
            0x33 => self.thumb.cancel(dev.mp4.as_deref_mut()),
            0x05 => {
                self.thumb.interrupt(dev.mp4.as_deref_mut()); // 목록 화면에서 정지가 오면 진행 중인 썸네일도 버림
                if self.opened {
                    if self.mp4 {
                        self.seek = None;
                        self.au_close(dev);
                        if let Some(e) = dev.mp4.as_deref_mut() {
                            e.close();
                        }
                        self.mp4 = false;
                        self.screen_end(dev);
                        self.v9_scr = 0;
                        self.cart_mode = false; // STOP: 자체 화면용 영상도 닫힘
                    } else {
                        Self::snd_cmd(dev, 0x04, 0);
                    }
                    self.opened = false;
                    self.playing = false;
                    self.paused = false;
                    self.snd_started = false;
                }
            }
            0x09 => {
                let pos = Self::snd_position(dev);
                if self.mp4 && self.opened {
                    let p = (self.mp_us / 1000 * 15 / 1000) as u32;
                    self.pos_latch = p.min(65535) as u16;
                } else if self.mv != 0 && self.opened {
                    let p = pos.min(self.frames).wrapping_mul(self.mv_k as u32); // 1/15초 단위
                    self.pos_latch = p.min(65535) as u16;
                } else {
                    self.pos_latch = if self.opened { pos.min(self.frames) as u16 } else { 0 };
                }
            }
            _ => {}
        }
        if Self::need_args(c) == 0 && !matches!(c, 0x01 | 0x02 | 0x2A | 0x30 | 0x0D) {
            self.cmd_bits = self.dbits(dev); // 시험판 기록: 인자 없는 명령(PLAY·PAUSE·STOP·INFO·POS 따위)도 한 건씩
            self.note_cmd(c, c >= 0x20);
        }
    }

    /// TEXT(30h): 인자(앞머리 5 + 글자)를 다 받았을 때
    fn run_text(&mut self, dev: &VidDev<'_, '_>) {
        let n = usize::from(self.arg[4]);
        let r = match dev.text {
            Some((small, big)) => {
                let (code, height, maxw) = (i32::from(self.arg[0]), i32::from(self.arg[1]), i32::from(self.arg[2]) | i32::from(self.arg[3]) << 8);
                mmtext::draw(code, height, maxw, &self.arg[5..5 + n], &mut self.txt, small, big)
            }
            None => 0,
        };
        self.txt_pos = 0;
        self.txt_n = r;
        self.tstat = if r != 0 { 0 } else { ST_ERR };
        self.note_text_done(n);
    }

    /// TEXT 줄 하나를 상한 안에서 넣음 (상한에 닿으면 알림 한 줄 0xE9)
    fn text_note(&mut self, e: [u8; 16]) {
        if self.text_lines < TEXT_LOG_MAX {
            self.text_lines += 1;
            self.push_note(e);
        } else if self.text_lines == TEXT_LOG_MAX {
            self.text_lines += 1;
            self.push_note([0xE9, TEXT_LOG_MAX as u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
    }

    /// 시험판 기록: TEXT 가 끝남 (글자 수·높이·너비·결과 상태·돌려줄 바이트 수 — 글자 내용은 적지 않음). 처음 4 번과 값이 바뀔 때만, 상태 오류면 오류 줄도
    fn note_text_done(&mut self, chars: usize) {
        let (h, mw) = (self.arg[1], u16::from(self.arg[2]) | u16::from(self.arg[3]) << 8);
        let rn = self.txt_n.min(0xFFFF) as u16;
        let mut e = [0u8; 16];
        e[0] = 0xE8;
        e[1] = chars.min(255) as u8;
        e[2] = h;
        e[3] = mw as u8;
        e[4] = (mw >> 8) as u8;
        e[5] = self.tstat;
        e[6] = rn as u8;
        e[7] = (rn >> 8) as u8;
        e[8] = self.arg[0];
        let k = 0x3F; // 쓰지 않는 칸을 TEXT 끝 횟수에
        self.cmd_n[k] = self.cmd_n[k].saturating_add(1);
        let sig = fnv_sig(&e[1..8]);
        // 로그 폭주 방지: 처음 4 번과 값이 바뀔 때만, 그래도 TEXT 줄은 모두 합쳐 `TEXT_LOG_MAX` 줄까지 (넘으면 한 줄 알리고 그 뒤는 `diag_summary` 의 TEXT 수로만)
        let log = self.cmd_n[k] <= 4 || sig != self.cmd_sig[k];
        if log {
            self.cmd_sig[k] = sig;
            self.text_note(e);
        }
        if self.tstat & ST_ERR != 0 {
            let k = 0x3E;
            self.cmd_n[k] = self.cmd_n[k].saturating_add(1);
            if self.cmd_n[k] <= 4 || sig != self.cmd_sig[k] {
                self.cmd_sig[k] = sig;
                self.cmd_bits = 0;
                if self.text_lines < TEXT_LOG_MAX {
                    self.note_err(line!() as u16, 0xF6, -1); // TEXT 가 상태 오류로 끝남
                    self.text_lines += 1;
                }
            }
        }
    }

    /// 장치 비트: 0 Gfx9000(V9990) 있음 · 1 열림 · 2 재생 · 3 멈춤 · 4 MP4 · 5 V9968 · 6 고속 고정(`force_hs`) · 7 V9958 이상
    fn dbits(&self, dev: &VidDev<'_, '_>) -> u8 {
        u8::from(dev.v9.is_some())
            | u8::from(self.opened) << 1
            | u8::from(self.playing) << 2
            | u8::from(self.paused) << 3
            | u8::from(self.mp4) << 4
            | u8::from(dev.vdp.v9968) << 5
            | u8::from(dev.vdp.force_hs) << 6
            | u8::from(dev.vdp.v9958) << 7
    }

    /// 기록 하나를 줄에 넣음 (바로 앞 것과 같으면 안 적음, 다 차면 버림)
    fn push_note(&mut self, e: [u8; 16]) {
        let n = usize::from(self.note_n);
        if n < self.notes.len() && (n == 0 || self.notes[n - 1].0 != e) {
            self.notes[n] = (e, (self.mp_us / 1000) as u32);
            self.note_n += 1;
        }
    }

    /// 파일 이름 끝의 확장자 3 글자 (소문자, 없으면 0)
    fn ext3(&self) -> [u8; 3] {
        let n = slen(&self.path);
        let p = &self.path[..n];
        let mut o = [0u8; 3];
        if let Some(d) = p.iter().rposition(|&b| b == b'.')
            && p.len() - d <= 4
            && !p[d..].contains(&b'/')
            && !p[d..].contains(&b'\\')
        {
            for (i, &b) in p[d + 1..].iter().enumerate().take(3) {
                o[i] = b.to_ascii_lowercase();
            }
        }
        o
    }

    /// 영상 명령 한 건 기록: 처음 4 번과, 상태·결과(되풀이 명령은 인자도)가 바뀐 때만 적음 (POS 같은 되풀이로 로그가 넘치지 않게). `quiet` = 처음 4 번만
    fn note_cmd(&mut self, c: u8, quiet: bool) {
        let mut e = [0u8; 16];
        e[0] = c;
        // 인자는 그 명령이 실제로 받은 수만 적음 (`arg` 는 명령이 바뀌어도 안 지워져 옛 TEXT 글자·경로가 남아 있을 수 있음). USB 직접 접근·TEXT·SETPATH·내부 기록은 인자를 적지 않음
        let n = if (0x20..=0x2A).contains(&c) || c == 0x30 || c >= 0xE0 { 0 } else { self.argn.min(11) };
        let mut a = [0u8; 11];
        a[..n].copy_from_slice(&self.arg[..n]);
        e[1..7].copy_from_slice(&a[..6]);
        e[7] = self.status;
        e[8] = self.open_err;
        e[9] = self.cmd_bits | u8::from(self.opened) << 1 | u8::from(self.playing) << 2 | u8::from(self.paused) << 3 | u8::from(self.mp4) << 4;
        e[10..13].copy_from_slice(&self.ext3());
        e[13] = a[8];
        e[14] = a[9];
        e[15] = a[10];
        if c == 0x2A {
            // 경로 이름은 적지 않음: 드라이브와 길이만
            e[1] = self.arg[0];
            e[2] = slen(&self.dpath).min(255) as u8;
            e[3..7].fill(0);
            e[10..16].fill(0);
        }
        let k = usize::from(c & 0x3F);
        self.cmd_n[k] = self.cmd_n[k].saturating_add(1);
        let mut sig = 0x811C_9DC5u32;
        let (from, to) = if c == 0x09 || c >= 0xE0 || quiet { (7, 10) } else { (1, 10) };
        for &b in &e[from..to] {
            sig = (sig ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
        let first = self.cmd_n[k] <= 4;
        if first || (!quiet && sig != self.cmd_sig[k]) {
            self.cmd_sig[k] = sig;
            self.push_note(e);
        }
    }

    /// 오류 한 건 기록: `at` = 소스 줄(1~) 또는 0x8000+자리 번호, `code` = 열기 오류 번호 또는 0xF0~, `why` = 해독기 이유(없으면 0xFF)
    fn note_err(&mut self, at: u16, code: u8, why: i32) {
        self.n_err = self.n_err.saturating_add(1);
        let mut e = [0u8; 16];
        e[0] = 0xE1;
        e[1] = at as u8;
        e[2] = (at >> 8) as u8;
        e[3] = code;
        e[4] = if why < 0 { 0xFF } else { why.min(254) as u8 };
        e[5] = self.status;
        e[6] = if self.cmd == 0x11 { self.arg[4] } else { 0 }; // 열기 오류에만 P4 (다른 명령의 옛 인자는 안 적음)
        e[7] = self.cmd;
        e[8] = self.cmd_bits;
        e[9] = self.open_err;
        e[10..13].copy_from_slice(&self.ext3());
        self.push_note(e);
    }

    /// 상태 비트 설정 (END·ERR 가 서는 까닭을 기록): why 1 영상 끝남·해독 끝 2 열기 실패 3 소리 읽기 실패 4 그림 읽기 실패 5 MV 끝
    fn st_set(&mut self, bit: u8, why: u8) {
        let old = self.status;
        self.status |= bit;
        if old != self.status {
            self.push_note([0xE2, old, self.status, why, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
    }

    /// 영상 출력 길 한 줄: 길 0 MP4→VDP 화면 · 1 MP4→V9990 · 2 MV5~MVC · 3 MV2 · 4 MP4→카트리지 자체 화면 (끝에 자체 화면 크기 가로·세로 u16 둘, 열 때 정함)
    fn note_out(&mut self, dev: &VidDev<'_, '_>, scr: i32, path: u8) {
        let v = &*dev.vdp;
        let fl = u8::from(v.v9968) | u8::from(v.force_hs) << 1 | u8::from(v.v9958) << 2 | u8::from(v.v9938) << 3 | u8::from(dev.v9.is_some()) << 4 | u8::from(dev.snd.is_some()) << 5 | u8::from(dev.mp4.is_some()) << 6 | u8::from(dev.fork.is_some_and(|f| f.has_slot(VID_SLOT) && f.lanes() > 1)) << 7;
        let z = self.fsize.to_le_bytes();
        // 자체 화면이면 정한 크기(가로·세로 u16 둘)도 적음 (OPEN 이 곧 같은 값으로 켬)
        let (cw, ch) = if path == 4 { mmcart::pick(dev.cart.as_deref().map_or(0, <[u32]>::len), Self::workers(dev), (self.cart.target_w, self.cart.target_h)).unwrap_or((0, 0)) } else { (0, 0) };
        self.push_note([0xE4, fl, self.arg[4], scr as u8, v.reg[20], path, (v.vram_mask >> 12) as u8, v.reg[25], z[0], z[1], z[2], z[3], cw as u8, (cw >> 8) as u8, ch as u8, (ch >> 8) as u8]);
    }

    /// 능력 응답 기록 (IDENT·EXTCAP): 처음 4 번과 값이 바뀔 때
    fn note_cap(&mut self, which: u8, caps: u8, caps2: u8, dev: &VidDev<'_, '_>) {
        let k = usize::from(which);
        self.cmd_n[k] = self.cmd_n[k].saturating_add(1);
        let sig = u32::from(caps) | u32::from(dev.vdp.v9968) << 8 | u32::from(caps2) << 16;
        if self.cmd_n[k] <= 4 || self.cmd_sig[k] != sig {
            self.cmd_sig[k] = sig;
            self.push_note([0xE3, which, caps, self.dbits(dev), caps2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
    }

    /// 시험판 요약: [포트 쓰기, 명령 바이트, 받은 명령 합, OPEN 수, PLAY 수, 오류 수, 마지막 명령, 상태, TEXT 끝 수]
    pub fn diag_summary(&self) -> [u32; 9] {
        let total = self.cmd_n.iter().fold(0u32, |a, &b| a.saturating_add(b));
        [self.n_wr, self.n_cw, total, self.cmd_n[0x11], self.cmd_n[3], self.n_err, u32::from(self.last_cmd), u32::from(self.status), self.cmd_n[0x3F]]
    }

    /// 쌓인 기록을 하나씩 가져감
    pub fn take_note(&mut self) -> Option<([u8; 16], u32)> {
        if self.note_n == 0 {
            return None;
        }
        let e = self.notes[0];
        self.notes.copy_within(1.., 0);
        self.note_n -= 1;
        Some(e)
    }

    /// 인자를 다 받은 뒤
    fn run_with_args(&mut self, dev: &mut VidDev<'_, '_>) {
        let c = self.cmd;
        if c == 0x11 {
            self.open_err = 0;
        }
        self.cmd_bits = self.dbits(dev);
        self.run_cmd(dev);
        self.cmd_bits = self.dbits(dev);
        self.note_cmd(c, c >= 0x20);
    }

    fn run_cmd(&mut self, dev: &mut VidDev<'_, '_>) {
        if let Some(n) = MmUsb::args(self.cmd)
            && n > 0
        {
            self.ustat = dev.usb.run(dev.host, dev.avail, self.cmd, &self.arg);
            return;
        }
        match self.cmd {
            // LIST: 목록이 없어(호스트 폴더 방식 없음) 목록 끝
            0x10 => {
                self.res_clear();
                self.status &= !ST_LISTEND;
                self.status |= ST_LISTEND;
                self.res_put(0xFF);
                for _ in 0..12 {
                    self.res_put(0);
                }
                self.res_put(0);
                self.res_put(0);
            }
            0x11 => self.cmd_open(dev),
            // THUMB: 인자 6바이트(파일 f 2, 항목 it 2, 위치 n/256 1, 플래그 1). 재생 중이면 오류 15 로 거절, 아니면 바로 돌아오고 일은 `tick` 이 한 단계씩
            0x31 => {
                let a = [self.arg[0], self.arg[1], self.arg[2], self.arg[3], self.arg[4], self.arg[5]];
                if self.opened {
                    self.thumb.reject_playing();
                } else {
                    let dn = slen(&self.dpath);
                    let disk = if self.dpath_ok { Some((self.ddrv, &self.dpath[..dn])) } else { None };
                    self.thumb.start(dev, disk, &a);
                }
            }
            // THUMBFMT: 색 썸네일의 가로·세로·16색 색표 (다음 31h 부터)
            0x34 => {
                let mut a = [0u8; crate::mmthumbcol::FMT_ARGS];
                a.copy_from_slice(&self.arg[..crate::mmthumbcol::FMT_ARGS]);
                self.thumb.set_fmt(&a, dev.mp4.as_deref_mut());
            }
            // SEEK: 그 프레임으로, 화면은 바로 바뀜, PLAY/PAUSE 유지
            0x06 => {
                if self.opened && self.mp4 {
                    // 키프레임으로 이동, 화면은 바로 바뀜, PLAY/PAUSE 유지
                    let want = (u64::from(u32::from(self.arg[0]) | u32::from(self.arg[1]) << 8) * 1000 / 15) as u32;
                    // 앞으로 넘기기는 반드시 지금보다 뒤로 (키프레임 사이가 넘기는 5 초보다 긴 영상에서 제자리로 돌아오지 않게)
                    let now = (self.mp_us / 1000) as u32;
                    self.status &= !ST_END;
                    if !self.seek_begin(dev, want) {
                        let a = if want > now { self.eng_seek_ahead(dev, now, want) } else { self.eng_seek(dev, want) };
                        self.mp_us = u64::from(a) * 1000;
                        self.eng_frame(dev, a, 0);
                        self.mp4_present(dev);
                        self.au_start(dev, a);
                    }
                } else if self.opened {
                    let mut t = u32::from(self.arg[0]) | u32::from(self.arg[1]) << 8;
                    if self.mv != 0 {
                        t /= self.mv_k.max(1) as u32;
                    }
                    if t >= self.frames {
                        t = self.frames.wrapping_sub(1);
                    }
                    let was = self.playing && !self.paused;
                    self.sound_open(dev, t);
                    self.shown = -1;
                    self.status &= !ST_END;
                    if was {
                        self.snd_start_if_ready(dev);
                    }
                    self.draw(dev, t);
                }
            }
            0x07 => {
                if !self.mp4 {
                    Self::snd_cmd(dev, 0x06, u16::from(self.arg[0]));
                } else if let Some(s) = dev.snd.as_deref_mut() {
                    s.ext_volume(i32::from(self.arg[0]));
                }
                self.bar_level = mmbar::level_of_percent(i32::from(self.arg[0]));
            }
            0x0E => {
                self.ov_on = self.arg[0] != 0;
                self.shown = -1;
            }
            _ => {}
        }
    }

    /// 포트 읽기 (24h~27h, `port` 아래 2비트)
    pub fn read(&mut self, port: u8, usb: &mut MmUsb) -> u8 {
        match port & 3 {
            0 => {
                let st = if self.txtm {
                    ((if self.usbm { self.ustat } else { self.status }) & (ST_END | ST_LISTEND)) | (self.tstat & ST_ERR)
                } else if self.usbm {
                    self.ustat
                } else {
                    self.status
                };
                let t = self.thumb.status();
                ST_OVLOK | (st & (ST_END | ST_ERR | ST_LISTEND)) | if self.playing && !self.paused { ST_PLAY } else { 0 } | if self.paused { ST_PAUSE } else { 0 } | (t & (ST_TBUSY | ST_TREADY))
            }
            1 => {
                if self.thumb.getting() {
                    return self.thumb.get_byte();
                }
                if self.txtm {
                    return if self.txt_pos < self.txt_n {
                        self.txt_pos += 1;
                        self.txt[self.txt_pos - 1]
                    } else {
                        0
                    };
                }
                if self.usbm {
                    return usb.get();
                }
                if self.res_pos < self.res_n {
                    self.res_pos += 1;
                    self.res[self.res_pos - 1]
                } else {
                    0
                }
            }
            2 => self.pos_latch as u8,
            _ => (self.pos_latch >> 8) as u8,
        }
    }

    /// 포트 쓰기 (24h~27h)
    pub fn write(&mut self, port: u8, v: u8, dev: &mut VidDev<'_, '_>) {
        self.n_wr = self.n_wr.saturating_add(1);
        if self.n_wr == 1 {
            self.push_note([0xE7, port & 3, v, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // 시험판: 카트리지 포트에 처음 들어온 바이트
        }
        match port & 3 {
            0 => self.command(v, dev),
            1 => {
                if self.cmd == 0x0D {
                    if self.ov_rx < 4096 {
                        self.ov[self.ov_rx] = v;
                        self.ov_rx += 1;
                    }
                    if self.ov_rx == 4096 {
                        self.shown = -1;
                        self.cmd = 0;
                    }
                }
            }
            2 => {
                if self.argn < self.arg.len() {
                    self.arg[self.argn] = v;
                    self.argn += 1;
                }
                if self.cmd == 0x2A {
                    // SETPATH: 0 을 받으면 끝 (경로 최대 128)
                    if self.argn >= 2 && self.arg[self.argn - 1] == 0 {
                        self.ddrv = self.arg[0];
                        let n = self.argn - 1;
                        self.dpath[..n].copy_from_slice(&self.arg[1..self.argn]);
                        self.dpath_ok = true;
                        self.cmd_bits = self.dbits(dev);
                        self.note_cmd(0x2A, true);
                        self.argn = 0;
                        self.cmd = 0;
                    } else if self.argn > 129 {
                        self.dpath_ok = false;
                        self.argn = 0;
                        self.cmd = 0;
                    }
                    return;
                }
                if self.cmd == 0x30 {
                    // TEXT: 글자 수(5번째)만큼 더 받음
                    if self.argn >= 5 && self.arg[4] > 200 {
                        self.tstat = ST_ERR;
                        self.txt_n = 0;
                        self.note_text_done(usize::from(self.arg[4])); // 글자 수가 너무 많아 거절
                        self.cmd = 0;
                    } else if self.argn >= 5 && self.argn >= 5 + usize::from(self.arg[4]) {
                        self.run_text(dev);
                        self.argn = 0;
                        self.cmd = 0;
                    }
                    return;
                }
                let need = Self::need_args(self.cmd);
                if need > 0 && self.argn >= need {
                    self.run_with_args(dev);
                    self.argn = 0;
                    self.cmd = 0;
                }
            }
            _ => {}
        }
    }

    /// 프레임 끝마다: 소리 먹이기·영상 갱신 (9.0.23 `mmvid_tick`)
    pub fn tick(&mut self, dev: &mut VidDev<'_, '_>) {
        if !self.opened {
            self.thumb.step(dev, &mut self.mvf); // 재생 중이 아닐 때만: 영상 썸네일을 한 단계 (쉬는 중이면 엔진에 남은 것만 되돌림)
            return;
        }
        if self.mp4 {
            self.mp4_tick(dev);
            return;
        }
        let mut pos = Self::snd_position(dev);
        if pos >= self.frames {
            pos = if self.frames != 0 { self.frames - 1 } else { 0 };
        }
        let mut feed_late = false;
        if self.playing && !self.paused {
            let mut k = 0;
            while k < FEED_MAX && self.feed < self.frames && self.feed < pos + AHEAD && dev.snd.as_deref().is_some_and(|s| FIFO_SIZE as u32 - 1 - s.fifo_len() > 8192) {
                match self.feed_one(dev) {
                    Some(true) => k += 1,
                    Some(false) => break,
                    None => {
                        feed_late = true; // 아직 안 옴 — 이번엔 접고 다음 프레임에 이어서
                        self.late_feeds += 1;
                        break;
                    }
                }
            }
            self.snd_start_if_ready(dev);
        }
        if self.bar && self.mv != 0 && self.shown >= 0 && self.bar_key_now() != self.bar_key {
            self.shown = -1; // 표시줄에 보이는 것이 바뀜
        }
        let want = if self.playing { pos as i32 } else if self.shown < 0 { 0 } else { self.shown };
        if want == self.shown {
            self.rd_key = NO_FRAME; // 보일 프레임이 이미 보이는 것이 되었으면(뒤로 찾기 등) 걸려 있던 읽기 표시를 풀어 끝 판정이 미뤄지지 않게
            self.rd_done = 0;
        } else {
            // 소리가 먼저: 소리 조각이 아직 안 왔고 먹여 둔 것도 얼마 안 남았으면 이번엔 화면을 건너뛴다 (읽기 순서를 소리에 양보, 화면은 한두 프레임 낡을 뿐)
            if feed_late && self.feed < pos + AHEAD / 3 {
                self.sound_first += 1;
            } else {
                match self.draw_try(dev, want as u32, true) {
                    Some(true) => {}
                    Some(false) => {
                        self.note_err(line!() as u16, 0xF5, -1); // 화면 읽기 실패
                        self.st_set(ST_ERR, 4);
                    }
                    None => self.late_draws += 1, // 화면 읽기가 아직 — 다음 프레임에 다시 (그때의 위치 프레임으로)
                }
            }
        }
        if self.playing && !self.paused && self.snd_started {
            // 끝: 소리를 다 먹였고 위치가 더 안 감 (끝 프레임들은 소리 길이 0 이라 위치가 끝까지 안 가기도 함)
            if pos == self.last_pos {
                self.stall += 1;
            } else {
                self.stall = 0;
                self.last_pos = pos;
            }
            // 화면 읽기가 아직 걸려 있으면 끝 프레임을 그릴 때까지 끝내기를 미룸 (바로 읽을 때는 같은 틱에 그리고 끝났음)
            if self.feed >= self.frames && self.rd_key == NO_FRAME && (Self::snd_position(dev) + 1 >= self.frames || self.stall >= 20) {
                Self::snd_cmd(dev, 0x04, 0);
                self.playing = false;
                self.snd_started = false;
                self.st_set(ST_END, 5);
                self.stall = 0;
            }
        } else {
            self.stall = 0;
        }
    }
}

impl Default for MmVid {
    fn default() -> Self {
        Self::new()
    }
}

