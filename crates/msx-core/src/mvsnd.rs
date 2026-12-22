// made in Kim.T.W. 수정일 : 2026-12-22
//! X86 Multimedia 카트리지의 소리 쪽 (9.0.23 `src/mvsnd.c`·`mvsnd.h`, `MAPPER_MMEDIA`) — 메모리 창 없음, I/O 2Ch~2Fh.
//!
//! MSX 쪽 재생기(X86MV 의 MV2 등)가 MP3 바이트를 2Dh 로 흘려 보내면 이 장치가 해독해 믹서의 `MMX` 채널로 낸다.
//! 흐름: 2Dh 쓰기 → FIFO(64 KB 고리) → **minimp3 와 비트까지 같은 Rust 이식(`nanomp3-core`)** 이 MPEG-1 Layer 3 프레임 단위로 해독 → 스트림 주파수 → **48 kHz 선형 보간(16.16)** →
//! PCM 고리(미리 0.5초, 모노 = 좌우 평균 + 왼쪽 따로) → 믹서가 프레임마다 n 표본씩 가져감. 해독은 9.0.23 이 일꾼 코어에 올리지만 여기서는 **메인이 직접**(`write`·`render_stereo` 안에서
//! 조금씩 — 일꾼이 없을 때의 9.0.23 경로와 같음).
//!
//! 포트: 읽기 2Ch 상태(비트 7 = 1 항상, 3 = 재생 중, 1 = FIFO 빈자리 2 KB 이상, 0 = 끊김(읽으면 0)) · 2Dh 식별 `M V S 01h`(IDENT 뒤부터 차례로, 5·6번째는 기능 비트 = 0) ·
//! 2Eh 위치 아래 8비트(읽는 순간 16비트를 붙잡음) · 2Fh 붙잡은 값의 위 8비트. 쓰기 2Ch 명령(00 IDENT·01 OPEN·02 PLAY·03 PAUSE·04 STOP·05 SETFPS·06 SETVOL·07 LFN_PATH·08 LFN_READ·
//! 09 OPEN_FILE·0A FILE_INFO·0B SEEK·0C OPEN_USB_MP3·0D LFN_READ_UTF8·0E LEVEL, 모르는 명령은 무시) · 2Dh MP3 바이트 → FIFO · 2Eh/2Fh 매개값.
//! 위치 = OPEN 의 첫 프레임 번호 + 내보낸 48 kHz 표본 수 × fps / 48000.
//!
//! 이번에 옮기지 않은 것(기획안 §8-20 "뒤로"): 파일 직접 재생(09h·0Bh·0Ch — USB 파일 서비스 필요; 이 명령들은 **파일 연산이 없는 호스트**처럼 무시, 0Ah 는 정보 블록 0 을 돌려줌)·
//! 긴 이름 조회 함수(호스트가 없으므로 07h/08h/0Dh 는 "못 찾음"으로 답함)·외부 PCM 입력(영상 쪽).

use crate::mvflac::{self, FlacHdr, FlacInfo, MAXBS};
use crate::state::{Field, Visit};
use nanomp3_core::{__private::init as dec_init, Decoder, MAX_SAMPLES_PER_FRAME};

/// MP3 바이트 고리 크기 (16 KB/s → 약 4초)
pub const FIFO_SIZE: usize = 65536;
/// 48 kHz 해독 결과 고리 크기 (표본, 약 1.4초)
pub const PCM_SIZE: usize = 65536;
/// 미리 해독해 둘 양 (0.5초)
pub const PRE_SAMPLES: u32 = 24000;
/// 해독기에 한 번에 보여 주는 이어 붙인 바이트 수 (MP3 한 프레임 최대 1440)
const LIN: usize = 4096;
/// 이만큼은 모여야 해독 시도 (최대 프레임 1440 + 다음 머리 + 여유). 마지막 조각은 다음 바이트가 올 때 해독됨
const MIN: u32 = 1800;

/// USB 의 MP3 파일 직접 재생(0Ch)에서 카트리지가 파일을 읽는 길 (9.0.23 `MvFileOps` 중 `read_at`·`now_ms` + `mvsnd_set_usbfile` 의 `cur`).
/// 호스트가 없으면(`None`) 0Ch·0Bh·09h 는 무시된다.
pub trait MvFile {
    /// 지금 USB 접근(`mmusb`)에서 열어 둔 파일의 경로를 `out` 에 (NUL 없이) 복사하고 (길이, 크기). 열린 파일이 없으면 `None`
    fn cur(&mut self, out: &mut [u8]) -> Option<(usize, u32)>;
    /// `path` 의 `off` 부터 `buf.len()` 바이트를 읽는다. 성공하면 `true`
    fn read_at(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> bool;
    /// 기다리지 않는 읽기: 받아 둔 것이 있으면 `Some(성공)`, 아직이면 요청만 걸고 `None`(다음 프레임에 같은 읽기를 다시). 기본은 기다리는 `read_at`
    fn read_nb(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        Some(self.read_at(path, off, buf))
    }
    /// 기다리지 않는 읽기의 덩어리 크기 — 한 번의 읽기가 이 경계를 넘지 않게 자른다 (0 = 없음, 늘 기다리는 읽기)
    fn nb_chunk(&self) -> u32 {
        0
    }
    /// 시계(ms). 있으면 한 번 채울 때 8 ms 를 넘기지 않음
    fn now_ms(&mut self) -> Option<u32> {
        None
    }
    /// 09h: MSX 쪽이 07h 로 준 DOS 경로(NUL 없음) → 실제 파일 경로를 `out` 에 (NUL 없이) 복사하고 (길이, 크기). 못 찾으면 `None` (9.0.23 `MvFileOps.find`)
    fn find(&mut self, _dos: &[u8], _out: &mut [u8]) -> Option<(usize, u32)> {
        None
    }
    /// 07h 로 준 DOS 경로(NUL 없음)의 긴 이름(UTF-8, NUL 없이)을 `out` 에 복사하고 길이. 못 찾으면 `None` (9.0.23 `lfn_hook`)
    fn lfn(&mut self, _dos: &[u8], _out: &mut [u8]) -> Option<usize> {
        None
    }
}

/// 8.3 형식 그대로(대문자·숫자·허용 기호만, 이름 8 + 확장 3)인 이름인가 — 그러면 긴 이름이 따로 없는 것 (9.0.23 `short83`)
fn short83(n: &[u8]) -> bool {
    let (mut l, mut dot) = (0usize, None);
    for (i, &c) in n.iter().enumerate() {
        l = i + 1;
        if c == b'.' {
            if dot.is_some() || i == 0 {
                return false;
            }
            dot = Some(i);
            continue;
        }
        if !(c.is_ascii_uppercase() || c.is_ascii_digit() || (c > 0x20 && c < 0x7F && b"!#$%&'()-@^_`{}~".contains(&c))) {
            return false;
        }
    }
    if l == 0 {
        return false;
    }
    let (base, ext) = match dot {
        Some(d) => (d, l - d - 1),
        None => (l, 0),
    };
    base <= 8 && ext <= 3 && !(dot.is_some() && ext == 0)
}

/// 소리 장치 상태. 약 330 KB — 기계 영역 밖에서 따로 잡아 빌린다([`crate::msx::enable_mmedia`]). 모든 필드는 **0 으로 채워도 유효**하며
/// 0 으로 채운 메모리에 놓은 뒤에는 [`MvSnd::reset`] 을 한 번 불러야 9.0.23 의 전원 투입 상태(fps 15·음량 100)가 된다.
pub struct MvSnd {
    fifo: [u8; FIFO_SIZE],
    fr: u32,
    fw: u32,
    pcm: [i16; PCM_SIZE],
    pcm_l: [i16; PCM_SIZE],
    pr: u32,
    pw: u32,
    last: i16,
    last_l: i16,
    phase: u32,
    underrun: bool,
    /// 밖(카트리지)이 해독한 PCM 을 직접 넣는 중 / 더 넣을 것 없음 (9.0.23 S.ext·S.ext_done)
    ext: bool,
    ext_done: bool,
    dec: Decoder,
    fbuf: [i16; MAX_SAMPLES_PER_FRAME],
    lin: [u8; LIN],
    opened: bool,
    play: bool,
    first: u32,
    elapsed: u32,
    fps10: u32,
    vol: i32,
    ident_pos: i32,
    /// 0Eh LEVEL: 직전 0Eh 뒤로 내보낸 표본(음량 적용 뒤)의 절댓값 최대 (L, R)
    peak: [u16; 2],
    /// 0Eh 가 붙잡은 값과 읽은 수 (2 = 읽을 것 없음)
    level: [u8; 2],
    level_pos: u8,
    id3_chk: bool,
    id3_skip: u32,
    lfn_mode: bool,
    lfn_n: usize,
    lfn_path: [u8; 80],
    u8_on: bool,
    u8_pos: usize,
    /// 0Dh 결과: 길이 1바이트 + UTF-8 (최대 100)
    u8: [u8; 104],
    u8_n: usize,
    /// 08h 결과: ASCII 만 앞 40 글자 + NUL, 읽는 위치
    lfn_out: [u8; 44],
    lfn_pos: usize,
    // 0Ah FILE_INFO: 이후 2Dh 읽기는 정보 블록
    rd_mode: bool,
    finfo_pos: usize,
    finfo: [u8; 96],
    // USB 의 MP3 파일 직접 재생(0Ch): 카트리지가 파일을 FIFO 로 채운다
    mfeed: bool,
    feof: bool,
    fpos: u32,
    fend: u32,
    fsize: u32,
    m_off: u32,
    m_bps: u32,
    m_len10: u32,
    m_toc: bool,
    m_tocv: [u8; 100],
    hpath: [u8; 260],
    hlen: usize,
    /// 호스트가 USB MP3 직접 재생을 해 줄 수 있는가 (IDENT 5번째 바이트 bit2). 리셋에도 남음, 저장하지 않음
    usb_cap: bool,
    /// 호스트가 파일 직접 재생(WAV·FLAC, 09h)을 해 줄 수 있는가 (IDENT 5번째 bit1, 6번째 형식 비트) / 긴 이름 조회가 되는가 (5번째 bit0·bit3)
    file_cap: bool,
    lfn_cap: bool,
    // 파일 직접 재생 (09h): src 0 = 2Dh 로 받는 MP3, 1 = WAV, 2 = FLAC
    src: u8,
    dec_done: bool,
    w_sr: u32,
    w_off: u32,
    w_ch: i32,
    w_bits: i32,
    w_ba: i32,
    fi: FlacInfo,
    fl_audio: u32,
    fl_need: u32,
    fl_skip: u32,
    fl_n: u32,
    fl_i: u32,
    cv: [i16; 1024],
    fa: [i32; MAXBS],
    fb: [i32; MAXBS],
    flin: [u8; 65536],
    pos_latch: u16,
    param: u16,
    /// 진단: 해독한 프레임 수, 건너뛴 바이트 수
    pub frames: u32,
    pub skipped: u32,
}

impl MvSnd {
    /// 0 으로 채운 상태(`reset` 을 불러야 전원 투입 상태). 값으로 넘기면 330 KB 가 스택을 지나므로 호스트 시험은 `Box::new`, UEFI 는 0 으로 채운 페이지에 놓는다.
    pub const fn new() -> Self {
        Self {
            fifo: [0; FIFO_SIZE],
            fr: 0,
            fw: 0,
            pcm: [0; PCM_SIZE],
            pcm_l: [0; PCM_SIZE],
            pr: 0,
            pw: 0,
            last: 0,
            last_l: 0,
            phase: 0,
            underrun: false,
            ext: false,
            ext_done: false,
            dec: Decoder::new_minimp3_compat(),
            fbuf: [0; MAX_SAMPLES_PER_FRAME],
            lin: [0; LIN],
            opened: false,
            play: false,
            first: 0,
            elapsed: 0,
            fps10: 0,
            vol: 0,
            ident_pos: 0,
            peak: [0; 2],
            level: [0; 2],
            level_pos: 2,
            id3_chk: false,
            id3_skip: 0,
            lfn_mode: false,
            lfn_n: 0,
            lfn_path: [0; 80],
            u8_on: false,
            u8_pos: 0,
            u8: [0; 104],
            u8_n: 0,
            lfn_out: [0; 44],
            lfn_pos: 0,
            rd_mode: false,
            finfo_pos: 0,
            finfo: [0; 96],
            mfeed: false,
            feof: false,
            fpos: 0,
            fend: 0,
            fsize: 0,
            m_off: 0,
            m_bps: 0,
            m_len10: 0,
            m_toc: false,
            m_tocv: [0; 100],
            hpath: [0; 260],
            hlen: 0,
            usb_cap: false,
            file_cap: false,
            lfn_cap: false,
            src: 0,
            dec_done: false,
            w_sr: 0,
            w_off: 0,
            w_ch: 0,
            w_bits: 0,
            w_ba: 0,
            fi: FlacInfo::zero(),
            fl_audio: 0,
            fl_need: 0,
            fl_skip: 0,
            fl_n: 0,
            fl_i: 0,
            cv: [0; 1024],
            fa: [0; MAXBS],
            fb: [0; MAXBS],
            flin: [0; 65536],
            pos_latch: 0,
            param: 0,
            frames: 0,
            skipped: 0,
        }
    }

    /// 호스트(USB)가 MP3 직접 재생을 해 주는지 알림 — IDENT 5번째 바이트 bit2 (9.0.23 `fops && usbcur`)
    pub fn set_usb_mp3(&mut self, on: bool) {
        self.usb_cap = on;
    }

    /// 호스트가 해 주는 일 알림 — `file` = 파일 직접 재생(WAV·FLAC, 9.0.23 `fops`), `usb_mp3` = USB MP3 직접 재생(`usbcur`), `lfn` = 긴 이름 조회(`lfn_hook`)
    pub fn set_caps(&mut self, file: bool, usb_mp3: bool, lfn: bool) {
        self.file_cap = file;
        self.usb_cap = usb_mp3;
        self.lfn_cap = lfn;
    }

    /// 9.0.23 `mvsnd_reset`: 전원·리셋·꽂을 때 — STOP, FIFO 비움, fps 15.0, 음량 100. IDENT 를 쓰기 전에는 식별 글자가 안 나옴.
    pub fn reset(&mut self) {
        self.ext = false;
        self.ext_done = false;
        self.dec = Decoder::new_minimp3_compat();
        self.opened = false;
        self.play = false;
        self.first = 0;
        self.elapsed = 0;
        self.lfn_mode = false;
        self.lfn_n = 0;
        self.u8_on = false;
        self.u8_pos = 0;
        self.u8 = [0; 104];
        self.u8_n = 0;
        self.lfn_out = [0; 44];
        self.lfn_pos = 0;
        self.rd_mode = false;
        self.finfo_pos = 0;
        self.finfo = [0; 96];
        self.mfeed = false;
        self.fpos = 0;
        self.fend = 0;
        self.fsize = 0;
        self.m_off = 0;
        self.m_bps = 0;
        self.m_len10 = 0;
        self.m_toc = false;
        self.m_tocv = [0; 100];
        self.hlen = 0;
        self.src = 0;
        self.w_sr = 0;
        self.w_off = 0;
        self.w_ch = 0;
        self.w_bits = 0;
        self.w_ba = 0;
        self.fi = FlacInfo::zero();
        self.fl_audio = 0;
        self.fl_need = 0;
        self.pos_latch = 0;
        self.param = 0;
        self.frames = 0;
        self.skipped = 0;
        self.stream_clear();
        self.fps10 = 150;
        self.vol = 100;
        self.ident_pos = 6;
        self.peak = [0; 2];
        self.level_pos = 2;
    }

    fn stream_clear(&mut self) {
        self.fr = 0;
        self.fw = 0;
        self.pr = 0;
        self.pw = 0;
        dec_init(&mut self.dec); // mp3dec_init: 동기 글자만 잊음 (겹침·저장소는 그대로 — 9.0.23 과 같음)
        self.last = 0;
        self.last_l = 0;
        self.phase = 0;
        self.underrun = false;
        self.id3_chk = false;
        self.id3_skip = 0;
        self.feof = false;
        self.dec_done = false;
        self.fl_n = 0;
        self.fl_i = 0;
        self.fl_skip = 0;
    }

    fn fifo_used(&self) -> u32 {
        self.fw.wrapping_sub(self.fr) & (FIFO_SIZE as u32 - 1)
    }

    pub fn pcm_ready(&self) -> u32 {
        self.pw.wrapping_sub(self.pr) & (PCM_SIZE as u32 - 1)
    }

    /// FIFO 에 든 바이트 수 (진단·시험)
    pub fn fifo_len(&self) -> u32 {
        self.fifo_used()
    }

    /// 해독해 둔 48 kHz 표본 수 (진단·시험)
    pub fn pcm_len(&self) -> u32 {
        self.pcm_ready()
    }

    /// 재생 중인가 (믹서 활동 표시용)
    pub fn playing(&self) -> bool {
        self.play
    }

    /// 지금 위치(프레임 번호, 16비트로 자르기 전 값)
    pub fn position(&self) -> u32 {
        self.first.wrapping_add(((u64::from(self.elapsed) * u64::from(self.fps10)) / 480_000) as u32)
    }

    /// 상태 저장용: (첫 프레임, 흐른 표본, 재생 중)
    pub fn state_get(&self) -> (u32, u32, bool) {
        (self.first, self.elapsed, self.play)
    }

    /// 상태 불러오기: 그 위치에서 STOP (FIFO 는 버림)
    pub fn state_set(&mut self, first: u32, elapsed: u32) {
        self.reset();
        self.first = first;
        self.elapsed = elapsed;
    }

    /// 해독 결과(입력 주파수 `hz`, 모노 또는 스테레오 인터리브)를 48 kHz 로 바꿔 PCM 고리에
    fn push_resampled(&mut self, n: usize, ch: usize, hz: u32) {
        let hz = if hz == 0 { 44100 } else { hz };
        let step = ((u64::from(hz) << 16) / 48000) as u32;
        for i in 0..n {
            let (cur, cur_l) = if ch >= 2 {
                let (a, b) = (i32::from(self.fbuf[i * 2]), i32::from(self.fbuf[i * 2 + 1]));
                ((a + b) / 2, a)
            } else {
                (i32::from(self.fbuf[i]), i32::from(self.fbuf[i]))
            };
            // phase 는 last(지난 입력) 와 cur(이번 입력) 사이의 위치
            while self.phase < 65536 {
                let ph = self.phase as i64;
                let v = i32::from(self.last) + (((i64::from(cur - i32::from(self.last))) * ph) >> 16) as i32;
                let vl = i32::from(self.last_l) + (((i64::from(cur_l - i32::from(self.last_l))) * ph) >> 16) as i32;
                if (self.pw + 1) & (PCM_SIZE as u32 - 1) == self.pr {
                    return; // 고리가 가득 (pump 가 미리 막지만 안전망)
                }
                self.pcm[self.pw as usize] = v as i16;
                self.pcm_l[self.pw as usize] = vl as i16;
                self.pw = (self.pw + 1) & (PCM_SIZE as u32 - 1);
                self.phase = self.phase.wrapping_add(step);
            }
            self.phase -= 65536;
            self.last = cur as i16;
            self.last_l = cur_l as i16;
        }
    }

    // ---- 외부 PCM 입력 (9.0.23 `mvsnd_ext_*`: X86 Multimedia 가 MP4 의 소리를 해독해 넣음). 시계 = 내보낸 48 kHz 표본 수 ----

    /// 소리 상태를 처음으로(음량은 유지) 하고 외부 입력 모드로
    pub fn ext_open(&mut self) {
        let vol = self.vol;
        self.reset();
        if vol > 0 {
            self.vol = vol;
        }
        self.ext = true;
    }

    /// 멈추고 고리를 비움, 시계 0 (이동할 때)
    pub fn ext_clear(&mut self) {
        self.play = false;
        self.pr = 0;
        self.pw = 0;
        self.last = 0;
        self.last_l = 0;
        self.phase = 0;
        self.underrun = false;
        self.elapsed = 0;
        self.ext_done = false;
    }

    pub fn ext_close(&mut self) {
        if !self.ext {
            return;
        }
        self.ext_clear();
        self.ext = false;
    }

    pub fn ext_active(&self) -> bool {
        self.ext
    }

    /// 고리에 더 넣을 수 있는 48 kHz 표본 수
    pub fn ext_free(&self) -> u32 {
        if self.ext { PCM_SIZE as u32 - 1 - self.pcm_ready() } else { 0 }
    }

    /// 입력 주파수 `hz`, 인터리브 `ch` 채널 `n` 표본 → 48 kHz 모노(+왼쪽)
    pub fn ext_push(&mut self, x: &[i16], n: usize, ch: usize, hz: u32) {
        if !self.ext {
            return;
        }
        let hz = if hz == 0 { 44100 } else { hz };
        let step = ((u64::from(hz) << 16) / 48000) as u32;
        for i in 0..n {
            let (cur, cur_l) = if ch >= 2 {
                let (a, b) = (i32::from(x[i * 2]), i32::from(x[i * 2 + 1]));
                ((a + b) / 2, a)
            } else {
                (i32::from(x[i]), i32::from(x[i]))
            };
            while self.phase < 65536 {
                let ph = self.phase as i64;
                let v = i32::from(self.last) + (((i64::from(cur - i32::from(self.last))) * ph) >> 16) as i32;
                let vl = i32::from(self.last_l) + (((i64::from(cur_l - i32::from(self.last_l))) * ph) >> 16) as i32;
                if (self.pw + 1) & (PCM_SIZE as u32 - 1) == self.pr {
                    return;
                }
                self.pcm[self.pw as usize] = v as i16;
                self.pcm_l[self.pw as usize] = vl as i16;
                self.pw = (self.pw + 1) & (PCM_SIZE as u32 - 1);
                self.phase = self.phase.wrapping_add(step);
            }
            self.phase -= 65536;
            self.last = cur as i16;
            self.last_l = cur_l as i16;
        }
    }

    pub fn ext_play(&mut self, on: bool) {
        if self.ext {
            self.play = on;
        }
    }

    /// 더 넣을 것 없음
    pub fn ext_finish(&mut self) {
        self.ext_done = true;
    }

    /// 다 넣었고 다 나갔음
    pub fn ext_ended(&self) -> bool {
        self.ext && self.ext_done && self.pr == self.pw
    }

    /// 지금까지 내보낸 48 kHz 표본 수
    pub fn ext_elapsed(&self) -> u32 {
        self.elapsed
    }

    /// 음량 0~100
    pub fn ext_volume(&mut self, v: i32) {
        self.vol = v.clamp(0, 100);
    }
    /// FIFO 맨 앞이 MPEG 오디오 레이어 3 머리이고 그 프레임이 통째로 들어와 있는가 (9.0.23 `low_whole`)
    fn low_whole(&self, used: u32) -> bool {
        const BR1: [u16; 16] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
        const BR2: [u8; 16] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0];
        const SR1: [u16; 4] = [44100, 48000, 32000, 0];
        if used < 4 {
            return false;
        }
        let at = |k: u32| self.fifo[(self.fr.wrapping_add(k) as usize) & (FIFO_SIZE - 1)];
        let h = [at(0), at(1), at(2), at(3)];
        if h[0] != 0xFF || (h[1] & 0xE0) != 0xE0 {
            return false;
        }
        let (ver, layer, bi, si) = ((h[1] >> 3) & 3, (h[1] >> 1) & 3, usize::from(h[2] >> 4), usize::from((h[2] >> 2) & 3));
        if ver == 1 || layer != 1 || bi == 0 || bi == 15 || si == 3 {
            return false; // 레이어 3 만 (다른 것은 보통 경로로)
        }
        let sr = u32::from(SR1[si]) >> (if ver == 3 { 0 } else if ver == 2 { 1 } else { 2 });
        let len = (if ver == 3 { 144_000 * u32::from(BR1[bi]) } else { 72_000 * u32::from(BR2[bi]) }) / sr + u32::from((h[2] >> 1) & 1);
        if used < len + 4 {
            return false; // 다음 머리까지 와야 해독기가 이 프레임을 믿음
        }
        at(len) == 0xFF && (at(len + 1) & 0xE0) == 0xE0
    }

    /// FIFO 의 앞부분을 이어 붙여 해독기에 넣고, 쓴 만큼 FIFO 에서 뺀다. 최대 `budget` 프레임 (9.0.23 `pump`)
    fn pump(&mut self, mut budget: i32, minb: u32) {
        if !self.opened {
            return;
        }
        if self.src != 0 {
            self.pump_file(budget);
            return;
        }
        while budget > 0 && self.pcm_ready() < PRE_SAMPLES {
            budget -= 1;
            let used = self.fifo_used();
            if used < minb {
                break; // 프레임 하나 + 다음 머리까지 있어야 동기 글자를 믿고 찾는다
            }
            if !self.id3_chk {
                // 맨 앞이 "ID3" 면 태그 크기만큼 통째로 건너뜀 (앨범 그림 안의 가짜 동기 글자에 속지 않게)
                if used < 10 {
                    break;
                }
                let mut h = [0u8; 10];
                for (i, b) in h.iter_mut().enumerate() {
                    *b = self.fifo[(self.fr as usize + i) & (FIFO_SIZE - 1)];
                }
                if h[0] == b'I' && h[1] == b'D' && h[2] == b'3' && h[3] < 0xFF && h[4] < 0xFF && (h[6] | h[7] | h[8] | h[9]) & 0x80 == 0 {
                    self.id3_skip = 10 + ((u32::from(h[6]) << 21) | (u32::from(h[7]) << 14) | (u32::from(h[8]) << 7) | u32::from(h[9])) + if h[5] & 0x10 != 0 { 10 } else { 0 };
                }
                self.id3_chk = true;
            }
            if self.id3_skip > 0 {
                let k = used.min(self.id3_skip);
                self.fr = (self.fr + k) & (FIFO_SIZE as u32 - 1);
                self.id3_skip -= k;
                self.skipped += k;
                continue;
            }
            if minb < MIN && !self.low_whole(used) {
                break; // 바닥난 소리를 채우는 짧은 해독은 프레임이 통째로 들어와 있을 때만
            }
            let n = (used as usize).min(LIN);
            let a = FIFO_SIZE - self.fr as usize;
            if a >= n {
                self.lin[..n].copy_from_slice(&self.fifo[self.fr as usize..self.fr as usize + n]);
            } else {
                self.lin[..a].copy_from_slice(&self.fifo[self.fr as usize..]);
                self.lin[a..n].copy_from_slice(&self.fifo[..n - a]);
            }
            let (consumed, res) = self.dec.decode::<i16>(&self.lin[..n], &mut self.fbuf);
            if consumed == 0 {
                // 아직 프레임 하나가 다 안 들어옴 → 더 기다림 (창이 가득인데도 못 찾으면 앞 2048 바이트를 버림)
                if used as usize >= LIN {
                    self.fr = (self.fr + 2048) & (FIFO_SIZE as u32 - 1);
                    self.skipped += 2048;
                    continue;
                }
                break;
            }
            self.fr = (self.fr + consumed as u32) & (FIFO_SIZE as u32 - 1);
            match res {
                Ok(info) if info.samples_produced > 0 => {
                    self.frames += 1;
                    self.push_resampled(info.samples_produced, usize::from(info.channels.num()), info.sample_rate);
                }
                _ => self.skipped += consumed as u32, // 동기 글자 찾느라 건너뛴 바이트
            }
        }
    }

    /// 파일에서 FIFO 로 채움 (9.0.23 `feed_file`): 빈자리가 16 KB 이상일 때 한 번에 16 KB(고리 끝까지만), 최대 `maxreads` 번, 시계가 있으면 8 ms 안에서
    /// `nb` = 재생 중(프레임마다) 채우기: 본 코어가 USB 를 기다리지 않게 [`MvFile::read_nb`] 로 읽고, 아직이면 다음 프레임에 다시 (FIFO 에 몇 초 분량이 있어 늦어도 소리가 안 끊김)
    fn feed_file(&mut self, mut maxreads: i32, f: &mut dyn MvFile, nb: bool) {
        if (self.src == 0 && !self.mfeed) || self.feof {
            return;
        }
        let chunk = if nb { f.nb_chunk() } else { 0 };
        let t0 = f.now_ms();
        while maxreads > 0 {
            maxreads -= 1;
            let freeb = FIFO_SIZE as u32 - 1 - self.fifo_used();
            if freeb < 16384 {
                break;
            }
            let left = self.fend.saturating_sub(self.fpos);
            if left == 0 {
                self.feof = true;
                break;
            }
            let mut n = left.min(16384).min(FIFO_SIZE as u32 - self.fw);
            if chunk > 0 {
                n = n.min(chunk - self.fpos % chunk); // 받아 둔 덩어리 하나 안에서만
            }
            let fw = self.fw as usize;
            let path = &self.hpath[..self.hlen];
            let dst = &mut self.fifo[fw..fw + n as usize];
            let ok = if chunk > 0 {
                match f.read_nb(path, self.fpos, dst) {
                    Some(ok) => ok,
                    None => break, // 아직 — 다음 프레임에
                }
            } else {
                f.read_at(path, self.fpos, dst)
            };
            if !ok {
                self.feof = true; // 읽기 실패 = 거기서 끝
                break;
            }
            self.fpos += n;
            self.fw = (self.fw + n) & (FIFO_SIZE as u32 - 1);
            if self.fpos >= self.fend {
                self.feof = true;
                break;
            }
            if let Some(t0) = t0
                && let Some(t) = f.now_ms()
                && t.wrapping_sub(t0) >= 8
            {
                break;
            }
        }
    }

    /// 0Ch OPEN_USB_MP3 (9.0.23 `open_mp3_file`): 열어 둔 USB 파일의 ID3 를 건너뛰고 첫 프레임 머리·Xing/Info 로 길이·목차를 알아내 FIFO 를 채우기 시작. 실패 = `false`
    fn open_mp3_file(&mut self, f: &mut dyn MvFile) -> bool {
        const BR1: [u16; 16] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
        const BR2: [u8; 16] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0];
        const SR1: [u16; 4] = [44100, 48000, 32000, 0];
        self.mfeed = false;
        self.src = 0;
        let Some((n, sz)) = f.cur(&mut self.hpath[..259]) else { return false };
        if sz < 128 {
            return false;
        }
        self.hlen = n;
        self.fsize = sz;
        let mut b = [0u8; 8192];
        if !f.read_at(&self.hpath[..n], 0, &mut b[..10]) {
            return false;
        }
        let mut off = 0u32;
        if b[0] == b'I' && b[1] == b'D' && b[2] == b'3' && b[3] < 0xFF && b[4] < 0xFF && (b[6] | b[7] | b[8] | b[9]) & 0x80 == 0 {
            off = 10 + ((u32::from(b[6]) << 21) | (u32::from(b[7]) << 14) | (u32::from(b[8]) << 7) | u32::from(b[9])) + if b[5] & 0x10 != 0 { 10 } else { 0 };
        }
        if off + 4 >= sz {
            return false;
        }
        let rn = (sz - off).min(8192) as usize;
        if !f.read_at(&self.hpath[..n], off, &mut b[..rn]) {
            return false;
        }
        let (mut ver, mut bi, mut si) = (0u8, 0usize, 0usize);
        let mut found = None;
        let mut i = 0usize;
        while i + 4 <= rn {
            if b[i] == 0xFF && (b[i + 1] & 0xE0) == 0xE0 {
                ver = (b[i + 1] >> 3) & 3;
                let layer = (b[i + 1] >> 1) & 3;
                bi = usize::from(b[i + 2] >> 4);
                si = usize::from((b[i + 2] >> 2) & 3);
                if !(ver == 1 || layer != 1 || bi == 0 || bi == 15 || si == 3) {
                    found = Some(i);
                    break;
                }
            }
            i += 1;
        }
        let Some(i) = found else { return false };
        let ch: u8 = if (b[i + 3] >> 6) & 3 == 3 { 1 } else { 2 };
        let sr = u32::from(SR1[si]) >> (if ver == 3 { 0 } else if ver == 2 { 1 } else { 2 });
        let kbps = if ver == 3 { u32::from(BR1[bi]) } else { u32::from(BR2[bi]) };
        let spf: u64 = if ver == 3 { 1152 } else { 576 };
        let audio = sz - (off + i as u32);
        let mut bps = kbps * 125;
        let mut dur_ms = if bps != 0 { (u64::from(audio) * 1000 / u64::from(bps)) as u32 } else { 0 };
        self.m_toc = false;
        let xo = i + 4 + if ver == 3 { if ch == 1 { 17 } else { 32 } } else if ch == 1 { 9 } else { 17 };
        if xo + 120 <= rn && (&b[xo..xo + 4] == b"Xing" || &b[xo..xo + 4] == b"Info") {
            let be = |p: usize| (u32::from(b[p]) << 24) | (u32::from(b[p + 1]) << 16) | (u32::from(b[p + 2]) << 8) | u32::from(b[p + 3]);
            let fl = be(xo + 4);
            let mut p = xo + 8;
            let mut frames = 0u32;
            if fl & 1 != 0 {
                frames = be(p);
                p += 4;
            }
            if fl & 2 != 0 {
                p += 4;
            }
            if fl & 4 != 0 && p + 100 <= rn {
                self.m_tocv.copy_from_slice(&b[p..p + 100]);
                self.m_toc = true;
            }
            if frames != 0 && sr != 0 {
                dur_ms = (u64::from(frames) * spf * 1000 / u64::from(sr)) as u32;
                if dur_ms != 0 {
                    bps = (u64::from(audio) * 1000 / u64::from(dur_ms)) as u32;
                }
            }
        }
        self.m_off = off + i as u32;
        self.m_bps = if bps != 0 { bps } else { 16000 };
        self.m_len10 = dur_ms / 100;
        self.stream_clear();
        self.rd_mode = false;
        self.play = false;
        self.elapsed = 0;
        self.first = u32::from(self.param);
        self.opened = true;
        self.fpos = 0;
        self.fend = sz;
        self.mfeed = true; // 처음(ID3 포함)부터 먹임: 해독 쪽이 ID3 를 건너뜀
        self.make_info(3, sr, ch, 0, self.m_len10, b"", b"");
        self.feed_file(3, f, false);
        true
    }

    /// FILE_INFO 블록 (9.0.23 `make_info`): 형식·주파수(2)·채널·비트·길이 0.1초(3)·제목(≤ 47 글자 + NUL, 48 칸 안)·가수(90 칸 안 + NUL)
    #[allow(clippy::too_many_arguments)]
    fn make_info(&mut self, fmt: u8, sr: u32, ch: u8, bits: u8, len10: u32, title: &[u8], artist: &[u8]) {
        self.finfo = [0; 96];
        let o = &mut self.finfo;
        o[0] = fmt;
        o[1] = if sr > 65534 { 0xFF } else { sr as u8 };
        o[2] = if sr > 65534 { 0xFF } else { (sr >> 8) as u8 };
        o[3] = ch;
        o[4] = bits;
        o[5] = len10 as u8;
        o[6] = (len10 >> 8) as u8;
        o[7] = (len10 >> 16) as u8;
        let mut k = 8;
        for &c in title.iter().take_while(|&&c| c != 0) {
            if k >= 48 {
                break;
            }
            o[k] = c;
            k += 1;
        }
        k += 1; // NUL
        for &c in artist.iter().take_while(|&&c| c != 0) {
            if k >= 90 {
                break;
            }
            o[k] = c;
            k += 1;
        }
    }

    /// 0Bh SEEK (9.0.23 `seek_mp3`): `t10` = 0.1 초 단위. Xing 목차(100칸)가 있으면 그것, 없으면 평균 바이트율로 파일 위치를 정함
    fn seek_mp3(&mut self, mut t10: u32, f: &mut dyn MvFile) {
        let len = if self.m_len10 != 0 { self.m_len10 } else { t10 + 1 };
        let audio = self.fsize.wrapping_sub(self.m_off);
        if t10 >= len {
            t10 = len - 1;
        }
        let mut pos = if self.m_toc {
            let x = (u64::from(t10) * 10000 / u64::from(len)) as u32;
            let (k, fr) = ((x / 100) as usize, x % 100);
            let a = u32::from(self.m_tocv[k.min(99)]);
            let c = if k >= 99 { 256 } else { u32::from(self.m_tocv[k + 1]) };
            let v = a * 100 + if c > a { (c - a) * fr } else { 0 };
            self.m_off.wrapping_add((u64::from(audio) * u64::from(v) / 25600) as u32)
        } else {
            self.m_off.wrapping_add((u64::from(t10) * u64::from(self.m_bps) / 10) as u32)
        };
        if pos >= self.fsize {
            pos = self.fsize.wrapping_sub(1);
        }
        self.stream_clear();
        self.id3_chk = true; // 중간부터라 ID3 확인 안 함
        self.fpos = pos;
        self.first = (u64::from(t10) * u64::from(self.fps10) / 100) as u32;
        self.elapsed = 0;
        self.underrun = false;
        self.feed_file(3, f, false);
    }

    // ===== 긴 이름 조회 (9.0.23 8.0.62·8.0.89) =====

    /// 0Dh: 07h 로 준 경로의 긴 이름을 UTF-8 원문으로 (`lfn_utf8`). 8.3 그대로인 이름은 긴 이름이 따로 없는 것 → 길이 0. 100 바이트를 넘으면 글자 중간에서 끊지 않고 앞에서 자름
    fn lfn_utf8(&mut self, f: Option<&mut dyn MvFile>) {
        self.u8_n = 0;
        self.u8_pos = 0;
        self.u8_on = true;
        self.u8[0] = 0;
        let Some(f) = f else { return };
        let dos = self.lfn_path;
        let mut tmp = [0u8; 260];
        let Some(l) = f.lfn(&dos[..self.lfn_n.min(79)], &mut tmp) else { return };
        let l = l.min(259);
        if l == 0 || short83(&tmp[..l]) {
            return;
        }
        let mut n = l;
        if n > 100 {
            n = 100;
            while n > 0 && (tmp[n] & 0xC0) == 0x80 {
                n -= 1; // tmp[n] 가 이어지는 바이트면 그 글자 앞에서 끊음
            }
        }
        self.u8_n = n;
        self.u8[0] = n as u8;
        self.u8[1..=n].copy_from_slice(&tmp[..n]);
    }

    /// 08h: 긴 이름을 ASCII 만(그 밖의 글자는 글자 하나당 `?`) 앞 40 글자로 준비 (`lfn_lookup`)
    fn lfn_lookup(&mut self, f: Option<&mut dyn MvFile>) {
        self.lfn_out[0] = 0;
        self.lfn_pos = 0;
        let Some(f) = f else { return };
        let dos = self.lfn_path;
        let mut tmp = [0u8; 260];
        let Some(l) = f.lfn(&dos[..self.lfn_n.min(79)], &mut tmp) else { return };
        let l = l.min(259);
        if l == 0 {
            return;
        }
        let mut k = 0;
        for &c in tmp[..l].iter().take_while(|&&c| c != 0) {
            if k >= 40 {
                break;
            }
            if (0x80..0xC0).contains(&c) {
                continue; // UTF-8 이어지는 바이트
            }
            self.lfn_out[k] = if (0x20..0x7F).contains(&c) { c } else { b'?' };
            k += 1;
        }
        self.lfn_out[k] = 0;
    }

    // ===== 파일 직접 재생 (WAV·FLAC, 9.0.23 8.0.66) =====

    /// 파일 읽기 (경로 = 열어 둔 파일, 성공 = `true`)
    fn frd(&self, f: &mut dyn MvFile, off: u32, buf: &mut [u8]) -> bool {
        f.read_at(&self.hpath[..self.hlen], off, buf)
    }

    /// FIFO 앞 `n` 바이트(프레임 정수 배)를 16비트로 바꿔 48 kHz 고리로 (9.0.23 `wav_chunk`)
    fn wav_chunk(&mut self, n: u32) {
        let n_us = n as usize;
        let a = FIFO_SIZE - self.fr as usize;
        if a >= n_us {
            self.lin[..n_us].copy_from_slice(&self.fifo[self.fr as usize..self.fr as usize + n_us]);
        } else {
            self.lin[..a].copy_from_slice(&self.fifo[self.fr as usize..]);
            self.lin[a..n_us].copy_from_slice(&self.fifo[..n_us - a]);
        }
        let fr = (n / self.w_ba as u32) as usize;
        let ch = self.w_ch as usize;
        let le16 = |p: &[u8]| i32::from(p[0]) | (i32::from(p[1]) << 8);
        let mut p = 0usize;
        for i in 0..fr {
            for c in 0..ch {
                let v = match self.w_bits {
                    8 => {
                        let v = (i32::from(self.lin[p]) - 128) << 8;
                        p += 1;
                        v
                    }
                    16 => {
                        let v = i32::from(le16(&self.lin[p..]) as i16);
                        p += 2;
                        v
                    }
                    24 => {
                        let v = i32::from(le16(&self.lin[p + 1..]) as i16);
                        p += 3;
                        v
                    }
                    _ => {
                        let v = i32::from(le16(&self.lin[p + 2..]) as i16);
                        p += 4;
                        v
                    }
                };
                self.cv[i * ch + c] = v as i16;
            }
        }
        self.fr = (self.fr + n) & (FIFO_SIZE as u32 - 1);
        // push_resampled 는 fbuf 에서 읽으므로 cv 를 옮겨 담음 (9.0.23 은 입력 배열을 인자로 받음)
        self.fbuf[..fr * ch].copy_from_slice(&self.cv[..fr * ch]);
        self.push_resampled(fr, ch, self.w_sr);
    }

    fn pump_wav(&mut self, mut budget: i32) {
        let ba = self.w_ba as u32;
        while budget > 0 && self.pcm_ready() < PRE_SAMPLES {
            budget -= 1;
            let e = self.feof;
            let used = self.fifo_used();
            let mut n = used.min(512 * ba);
            n -= n % ba;
            if n == 0 {
                if e {
                    self.dec_done = true;
                }
                break;
            }
            self.wav_chunk(n);
        }
    }

    fn pump_flac(&mut self, mut budget: i32) {
        while budget > 0 && self.pcm_ready() < PRE_SAMPLES {
            budget -= 1;
            if self.fl_i < self.fl_n {
                // 풀어 둔 프레임을 조금씩 내보냄
                let k = (self.fl_n - self.fl_i).min(512);
                let ch = self.fi.ch as usize;
                let sh = self.fi.bps - 16;
                for i in 0..k as usize {
                    let mut l = self.fa[self.fl_i as usize + i];
                    let mut r = if ch > 1 { self.fb[self.fl_i as usize + i] } else { 0 };
                    if sh > 0 {
                        l >>= sh;
                        r >>= sh;
                    } else if sh < 0 {
                        l = l.wrapping_mul(1 << -sh);
                        r = r.wrapping_mul(1 << -sh);
                    }
                    self.cv[i * ch] = l as i16;
                    if ch > 1 {
                        self.cv[i * 2 + 1] = r as i16;
                    }
                }
                self.fl_i += k;
                self.fbuf[..k as usize * ch].copy_from_slice(&self.cv[..k as usize * ch]);
                self.push_resampled(k as usize, ch, self.fi.sr);
                continue;
            }
            let e = self.feof;
            let used = self.fifo_used();
            if used < self.fl_need && !e {
                break;
            }
            if used == 0 {
                if e {
                    self.dec_done = true;
                }
                break;
            }
            let n = used.min(self.fl_need) as usize;
            let a = FIFO_SIZE - self.fr as usize;
            if a >= n {
                self.flin[..n].copy_from_slice(&self.fifo[self.fr as usize..self.fr as usize + n]);
            } else {
                self.flin[..a].copy_from_slice(&self.fifo[self.fr as usize..]);
                self.flin[a..n].copy_from_slice(&self.fifo[..n - a]);
            }
            let mut h = FlacHdr::default();
            let r = mvflac::frame(&self.fi, &self.flin[..n], &mut self.fa, &mut self.fb, &mut h);
            if r > 0 {
                self.fr = (self.fr + r as u32) & (FIFO_SIZE as u32 - 1);
                self.frames += 1;
                let sk = if self.fl_skip >= h.bs { h.bs } else { self.fl_skip }; // SEEK 로 앞을 건너뜀
                self.fl_skip -= sk;
                self.fl_n = h.bs;
                self.fl_i = sk;
            } else if r == 0 && e && n as u32 == used {
                // 파일 끝에서 잘린 마지막 조각
                self.fr = self.fw;
                self.dec_done = true;
                break;
            } else {
                // 깨짐: 다음 동기 글자까지 건너뜀
                let mut k = 1usize;
                while k < n && !(self.flin[k] == 0xFF && (self.flin[if k + 1 < n { k + 1 } else { k }] & 0xFE) == 0xF8) {
                    k += 1;
                }
                if k >= n {
                    k = if n > 1 { n - 1 } else { 1 };
                }
                self.fr = (self.fr + k as u32) & (FIFO_SIZE as u32 - 1);
                self.skipped += k as u32;
            }
        }
    }

    fn pump_file(&mut self, budget: i32) {
        if self.src == 1 {
            self.pump_wav(budget);
        } else {
            self.pump_flac(budget);
        }
    }

    /// 09h: 07h 로 받은 경로의 파일을 연다 (STOP 뒤에도 다시 09h). 9.0.23 `open_file`
    fn open_file(&mut self, f: &mut dyn MvFile) {
        self.mfeed = false;
        self.stream_clear();
        self.src = 0;
        self.opened = false;
        self.play = false;
        self.elapsed = 0;
        self.first = 0;
        self.rd_mode = false;
        self.finfo = [0; 96];
        let dos = self.lfn_path;
        let dn = self.lfn_n.min(79);
        let Some((n, sz)) = f.find(&dos[..dn], &mut self.hpath[..259]) else { return };
        if sz < 44 {
            return;
        }
        self.hlen = n;
        self.fsize = sz;
        let mut m = [0u8; 4];
        if !self.frd(f, 0, &mut m) {
            return;
        }
        let ok = if &m == b"RIFF" {
            self.open_wav(f)
        } else if &m == b"fLaC" {
            self.open_flac(f)
        } else {
            false
        };
        if !ok {
            self.src = 0;
            self.finfo = [0; 96];
            return;
        }
        self.opened = true;
        self.rd_mode = false;
        self.feed_file(3, f, false); // 시작이 빠르게 미리 채움
    }

    fn open_wav(&mut self, f: &mut dyn MvFile) -> bool {
        let le16 = |b: &[u8]| i32::from(b[0]) | (i32::from(b[1]) << 8);
        let le32 = |b: &[u8]| u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16) | (u32::from(b[3]) << 24);
        let mut h = [0u8; 12];
        if !self.frd(f, 0, &mut h) || &h[..4] != b"RIFF" || &h[8..12] != b"WAVE" {
            return false;
        }
        let mut p = 12u32;
        let (mut have_fmt, mut tag, mut doff, mut dlen, mut have_data) = (false, 0i32, 0u32, 0u32, false);
        let mut it = 0;
        while it < 64 && p.wrapping_add(8) <= self.fsize {
            it += 1;
            let mut c = [0u8; 8];
            if !self.frd(f, p, &mut c) {
                return false;
            }
            let sz = le32(&c[4..]);
            if &c[..4] == b"fmt " && sz >= 16 {
                let mut fm = [0u8; 40];
                let rn = sz.min(40) as usize;
                if !self.frd(f, p.wrapping_add(8), &mut fm[..rn]) {
                    return false;
                }
                tag = le16(&fm);
                if tag == 0xFFFE && rn >= 26 {
                    tag = le16(&fm[24..]);
                }
                self.w_ch = le16(&fm[2..]);
                self.w_sr = le32(&fm[4..]);
                self.w_ba = le16(&fm[12..]);
                self.w_bits = le16(&fm[14..]);
                have_fmt = true;
            } else if &c[..4] == b"data" {
                doff = p.wrapping_add(8);
                dlen = sz;
                have_data = true;
                break;
            }
            p = p.wrapping_add(8).wrapping_add(sz).wrapping_add(sz & 1);
        }
        if !have_fmt || !have_data || tag != 1 {
            return false;
        }
        if self.w_ch < 1 || self.w_ch > 2 || !matches!(self.w_bits, 8 | 16 | 24 | 32) {
            return false;
        }
        if self.w_ba != self.w_ch * self.w_bits / 8 || self.w_sr < 1000 || self.w_sr > 400_000 {
            return false;
        }
        if doff >= self.fsize {
            return false;
        }
        if dlen == 0 || dlen == 0xFFFF_FFFF || doff.wrapping_add(dlen) > self.fsize || doff.wrapping_add(dlen) < doff {
            dlen = self.fsize - doff;
        }
        let ba = self.w_ba as u32;
        dlen -= dlen % ba;
        self.w_off = doff;
        self.fpos = doff;
        self.fend = doff + dlen;
        self.src = 1;
        let len10 = (u64::from(dlen / ba) * 10 / u64::from(self.w_sr)) as u32;
        self.make_info(1, self.w_sr, self.w_ch as u8, self.w_bits as u8, len10, b"", b"");
        true
    }

    fn open_flac(&mut self, f: &mut dyn MvFile) -> bool {
        let mut h = [0u8; 4];
        if !self.frd(f, 0, &mut h) || &h != b"fLaC" {
            return false;
        }
        let mut p = 4u32;
        let (mut got, mut last) = (false, false);
        let (mut title, mut artist) = ([0u8; 48], [0u8; 48]);
        let mut it = 0;
        while it < 256 && !last && p.wrapping_add(4) <= self.fsize {
            it += 1;
            let mut bh = [0u8; 4];
            if !self.frd(f, p, &mut bh) {
                return false;
            }
            last = bh[0] >> 7 != 0;
            let t = bh[0] & 127;
            let l = (u32::from(bh[1]) << 16) | (u32::from(bh[2]) << 8) | u32::from(bh[3]);
            if t == 0 && l >= 34 {
                let mut si = [0u8; 34];
                if !self.frd(f, p + 4, &mut si) {
                    return false;
                }
                let mut fi = self.fi;
                let ok = mvflac::info(&mut fi, &si);
                self.fi = fi;
                if !ok {
                    return false;
                }
                got = true;
            } else if t == 4 {
                let mut vb = [0u8; 2048];
                let rn = l.min(2048) as usize;
                if self.frd(f, p + 4, &mut vb[..rn]) {
                    flac_tags(&vb[..rn], &mut title, &mut artist);
                }
            }
            p = p.wrapping_add(4).wrapping_add(l);
        }
        if !got || p >= self.fsize {
            return false;
        }
        let mut need = if self.fi.max_fs != 0 { self.fi.max_fs } else { self.fi.max_bs * self.fi.ch as u32 * (self.fi.bps as u32).div_ceil(8) + 64 };
        if need < 64 {
            need = 64;
        }
        if need > 65536 {
            return false;
        }
        self.fl_need = need;
        self.fl_audio = p;
        self.fpos = p;
        self.fend = self.fsize;
        self.src = 2;
        let len10 = if self.fi.total != 0 { (self.fi.total * 10 / u64::from(self.fi.sr)) as u32 } else { 0 };
        self.make_info(2, self.fi.sr, self.fi.ch as u8, self.fi.bps as u8, len10, &title, &artist);
        true
    }

    /// FLAC 시간 이동: `from..limit` 에서 다음 프레임 머리(동기 글자 + 머리 검사 통과)를 찾아 (바이트 위치, 첫 샘플 번호, 블록 크기). 9.0.23 `flac_find`
    fn flac_find(&mut self, f: &mut dyn MvFile, from: u32, limit: u32) -> Option<(u32, u64, u32)> {
        let mut p = from;
        while p.wrapping_add(8) < limit {
            let n = (limit - p).min(16384);
            let nu = n as usize;
            if !f.read_at(&self.hpath[..self.hlen], p, &mut self.flin[..nu]) {
                return None;
            }
            let mut i = 0usize;
            while i + 16 <= nu || (n < 16384 && i + 8 < nu) {
                if self.flin[i] == 0xFF && (self.flin[i + 1] & 0xFE) == 0xF8 {
                    let mut h = FlacHdr::default();
                    let r = mvflac::header(&self.fi, &self.flin[i..nu], &mut h);
                    if r > 0 && h.nch == self.fi.ch {
                        let sm = if h.var { h.num } else { h.num.wrapping_mul(u64::from(self.fi.max_bs)) };
                        if !(self.fi.total != 0 && sm > self.fi.total) {
                            return Some((p + i as u32, sm, h.bs));
                        }
                    }
                }
                i += 1;
            }
            if n < 16384 {
                break;
            }
            p += n - 16;
        }
        None
    }

    /// 0Bh SEEK 의 WAV·FLAC 쪽 (9.0.23 `seek_file`). `t10` = 0.1 초
    fn seek_src(&mut self, t10: u32, f: &mut dyn MvFile) {
        let sr = u64::from(if self.src == 1 { self.w_sr } else { self.fi.sr });
        let mut ts = u64::from(t10) * sr / 10;
        let mut skip = 0u32;
        let mut pos;
        if self.src == 1 {
            let frames = u64::from((self.fend - self.w_off) / self.w_ba as u32);
            if ts > frames {
                ts = frames;
            }
            pos = self.w_off.wrapping_add((ts as u32).wrapping_mul(self.w_ba as u32));
        } else {
            pos = self.fl_audio;
            if ts != 0 && self.fi.total != 0 && ts < self.fi.total {
                let (mut lo_o, mut hi_o) = (self.fl_audio, self.fend);
                let (mut lo_s, mut hi_s) = (0u64, self.fi.total);
                let mut it = 0;
                while it < 40 && hi_o > lo_o + 1 {
                    it += 1;
                    let mut g = u64::from(lo_o) + if hi_s > lo_s { u64::from(hi_o - lo_o) * (ts - lo_s) / (hi_s - lo_s) } else { 0 };
                    if g <= u64::from(lo_o) {
                        g = u64::from(lo_o) + 1;
                    }
                    if g >= u64::from(hi_o) {
                        g = u64::from(hi_o) - 1;
                    }
                    match self.flac_find(f, g as u32, hi_o) {
                        None => hi_o = g as u32,
                        Some((o, sm, bs)) => {
                            if sm > ts {
                                hi_o = o;
                                hi_s = sm;
                            } else {
                                lo_o = o;
                                lo_s = sm;
                                if sm + u64::from(bs) > ts {
                                    break;
                                }
                            }
                        }
                    }
                }
                pos = lo_o;
                skip = (ts - lo_s) as u32;
            } else if ts != 0 && self.fi.total != 0 && ts >= self.fi.total {
                pos = self.fend;
            }
        }
        self.stream_clear();
        self.fpos = pos;
        self.fl_skip = skip;
        self.first = (u64::from(t10) * u64::from(self.fps10) / 100) as u32;
        self.elapsed = 0;
        self.underrun = false;
        self.feed_file(3, f, false);
    }

    /// 프레임 끝(9.0.23 `mvsnd_tick`)에 불러 파일에서 조금 채움 (파일 재생 중이 아니면 아무 일 없음)
    pub fn tick(&mut self, f: Option<&mut dyn MvFile>) {
        if let Some(f) = f {
            self.feed_file(2, f, true);
        }
    }

    fn command(&mut self, c: u8, f: Option<&mut dyn MvFile>) {
        if c != 0x0D {
            self.u8_on = false; // 0Dh 결과 읽기는 다른 명령이 오면 끝
        }
        if c != 0x00 {
            self.ident_pos = 6; // IDENT 읽기는 다른 명령이 오면 끝
        }
        self.level_pos = 2; // LEVEL 읽기도 다른 명령이 오면 끝
        if self.lfn_mode && c != 0x07 {
            self.lfn_mode = false; // 경로를 받던 중 다른 명령이 오면 받기를 끝냄
        }
        match c {
            // LFN_READ_UTF8: 07h 로 준 경로의 긴 이름 (길이 1 + UTF-8)
            0x0D => self.lfn_utf8(f),
            0x07 => {
                self.lfn_mode = true;
                self.lfn_n = 0;
            }
            // LFN_READ: 긴 이름 준비, 읽는 위치 처음으로
            0x08 => {
                self.rd_mode = false;
                self.lfn_lookup(f);
            }
            // LEVEL: 지금까지의 최대를 붙잡고 비움 (재생 중이 아니면 0,0). 다른 읽기 흐름은 그대로
            0x0E => {
                let peak = core::mem::take(&mut self.peak);
                self.level = if self.play { peak.map(|p| (p >> 7).min(255) as u8) } else { [0; 2] };
                self.level_pos = 0;
            }
            0x00 => {
                self.ident_pos = 0;
                self.rd_mode = false;
            }
            // OPEN (매개값 = 첫 프레임 번호)
            0x01 => {
                self.mfeed = false;
                self.src = 0;
                self.stream_clear();
                self.first = u32::from(self.param);
                self.elapsed = 0;
                self.play = false;
                self.opened = true;
            }
            0x02 => {
                if self.opened {
                    self.play = true;
                }
            }
            // PAUSE (FIFO·해독 상태 유지)
            0x03 => self.play = false,
            // STOP (모두 버림)
            0x04 => {
                self.mfeed = false;
                self.src = 0;
                self.play = false;
                self.opened = false;
                self.elapsed = 0;
                self.stream_clear();
            }
            // SETFPS (×10)
            0x05 => self.fps10 = if self.param != 0 { u32::from(self.param) } else { 150 },
            // SETVOL 0~100
            0x06 => self.vol = i32::from(self.param.min(100)),
            // FILE_INFO: 이후 2Dh 읽기는 정보 블록
            0x0A => {
                self.rd_mode = true;
                self.finfo_pos = 0;
            }
            // OPEN_FILE (WAV·FLAC): 07h 로 받은 DOS 경로를 호스트의 `find` 로 찾아 연다
            0x09 => {
                if let Some(f) = f {
                    self.open_file(f);
                }
            }
            // SEEK (매개값 = 0.1초): 파일 직접 재생(MP3·WAV·FLAC) 중일 때만
            0x0B => {
                if let Some(f) = f {
                    if self.mfeed {
                        self.seek_mp3(u32::from(self.param), f);
                    } else if self.src != 0 {
                        self.seek_src(u32::from(self.param), f);
                    }
                }
            }
            // OPEN_USB_MP3: 열기 실패면 멈춘 상태 + 정보 0
            0x0C => {
                if let Some(f) = f
                    && {
                        crate::mmusb::usb_route(crate::mmusb::ROUTE_MP3_OPEN); // 시험판 길 이름표
                        let ok = self.open_mp3_file(f);
                        crate::mmusb::usb_route(0);
                        !ok
                    }
                {
                    self.stream_clear();
                    self.src = 0;
                    self.mfeed = false;
                    self.opened = false;
                    self.play = false;
                    self.rd_mode = false;
                    self.finfo = [0; 96];
                }
            }
            _ => {} // 파일 연산이 없는 호스트의 09h 와 모르는 명령은 무시
        }
    }

    /// 포트 읽기 (`port` 의 아래 2비트 = 2Ch~2Fh)
    pub fn read(&mut self, port: u8) -> u8 {
        match port & 3 {
            0 => {
                let freeb = FIFO_SIZE as u32 - 1 - self.fifo_used();
                let v = 0x80 | if self.play { 0x08 } else { 0 } | if freeb >= 2048 { 0x02 } else { 0 } | u8::from(self.underrun);
                self.underrun = false;
                v
            }
            1 => {
                if self.ident_pos < 6 {
                    let i = self.ident_pos;
                    self.ident_pos += 1;
                    return match i {
                        0..=2 => b"MVS"[i as usize],
                        3 => 0x01,
                        // 5번째 = 기능 비트 (bit0 = 긴 이름 조회, bit1 = 파일 직접 재생, bit2 = MP3 직접 재생, bit3 = 0Dh 긴 이름 UTF-8, bit4 = 0Eh LEVEL)
                        4 => 0x10 | (if self.lfn_cap { 0x09 } else { 0 }) | (if self.file_cap { 0x02 } else { 0 }) | (if self.usb_cap { 0x04 } else { 0 }),
                        // 6번째 = 파일 형식 (bit0 WAV, bit1 FLAC)
                        _ => {
                            if self.file_cap {
                                0x03
                            } else {
                                0
                            }
                        }
                    };
                }
                if self.level_pos < 2 {
                    let v = self.level[usize::from(self.level_pos)];
                    self.level_pos += 1;
                    return v;
                }
                if self.rd_mode {
                    let b = if self.finfo_pos < 96 { self.finfo[self.finfo_pos] } else { 0 };
                    if self.finfo_pos < 96 {
                        self.finfo_pos += 1;
                    }
                    return b;
                }
                if self.u8_on {
                    // 0Dh 결과 (길이, 글자들)
                    return if self.u8_pos <= self.u8_n {
                        let v = self.u8[self.u8_pos];
                        self.u8_pos += 1;
                        v
                    } else {
                        0
                    };
                }
                if self.lfn_out[0] != 0 && self.lfn_pos <= 40 && self.lfn_out[self.lfn_pos] != 0 {
                    let v = self.lfn_out[self.lfn_pos];
                    self.lfn_pos += 1;
                    return v;
                }
                0x00
            }
            2 => {
                self.pos_latch = self.position() as u16;
                (self.pos_latch & 0xFF) as u8
            }
            _ => (self.pos_latch >> 8) as u8,
        }
    }

    /// 포트 쓰기
    pub fn write(&mut self, port: u8, v: u8) {
        self.write_f(port, v, None);
    }

    /// 포트 쓰기 — 파일 읽기 길(`f`, USB)이 있으면 0Ch/0Bh/09h 가 동작
    pub fn write_f(&mut self, port: u8, v: u8, f: Option<&mut dyn MvFile>) {
        match port & 3 {
            0 => self.command(v, f),
            1 => {
                if self.lfn_mode {
                    // 경로 글자 (소리 FIFO 로는 안 들어감)
                    if v == 0 || self.lfn_n >= 79 {
                        self.lfn_mode = false;
                    } else {
                        self.lfn_path[self.lfn_n] = v;
                        self.lfn_n += 1;
                    }
                    return;
                }
                if self.mfeed {
                    return; // 카트리지가 파일로 채우는 중이면 2Dh 바이트는 무시
                }
                if self.fifo_used() < FIFO_SIZE as u32 - 1 {
                    self.fifo[self.fw as usize] = v;
                    self.fw = (self.fw + 1) & (FIFO_SIZE as u32 - 1);
                }
                self.pump(2, MIN); // 들어올 때 조금씩 미리 해독
            }
            2 => self.param = (self.param & 0xFF00) | u16::from(v),
            _ => self.param = (self.param & 0x00FF) | (u16::from(v) << 8),
        }
    }

    /// 믹서용 48 kHz `out.len()` 표본: 합(모노) + 왼쪽/오른쪽(`(왼쪽+오른쪽)/2` 가 모노와 같도록 오른쪽 = 2 × 모노 − 왼쪽). 음량 반영.
    /// 재생 중이 아니면 0 을 채우고 `false`, 재생 중이면 `true`. **믹서 음량이 0 이어도 불러야** 소리 시계(위치)가 흐른다.
    pub fn render_stereo(&mut self, out: &mut [i16], out_l: &mut [i16], out_r: &mut [i16]) -> bool {
        self.render_stereo_f(out, out_l, out_r, None)
    }

    /// [`MvSnd::render_stereo`] + 파일 읽기 길(USB MP3 재생 중이면 먼저 조금 채우고, 끝까지 다 나가면 재생 끝)
    pub fn render_stereo_f(&mut self, out: &mut [i16], out_l: &mut [i16], out_r: &mut [i16], f: Option<&mut dyn MvFile>) -> bool {
        let n = out.len().min(out_l.len()).min(out_r.len());
        if let Some(f) = f {
            self.feed_file(2, f, true);
        }
        // 일꾼이 없을 때의 9.0.23 경로: 메인이 해독 (소리가 거의 바닥나면 스트림 끝도 모인 바이트만으로)
        self.pump(8, MIN);
        if self.play && self.pcm_ready() < 2400 {
            self.pump(4, 4);
        }
        if !self.play {
            out[..n].fill(0);
            out_l[..n].fill(0);
            out_r[..n].fill(0);
            return false;
        }
        let mut got = 0u32;
        for i in 0..n {
            let (mut s, mut sl) = (0i32, 0i32);
            if self.pr != self.pw {
                s = i32::from(self.pcm[self.pr as usize]);
                sl = i32::from(self.pcm_l[self.pr as usize]);
                self.pr = (self.pr + 1) & (PCM_SIZE as u32 - 1);
                got += 1;
            } else {
                if !(self.src != 0 && self.dec_done) {
                    self.underrun = true; // 해독분이 모자람 → 조용히 + 비트 0 (파일이 다 끝난 뒤는 제외)
                }
            }
            out[i] = (s * self.vol / 100) as i16;
            let l = sl * self.vol / 100;
            let r = 2 * (s * self.vol / 100) - l;
            out_l[i] = l.clamp(-32768, 32767) as i16;
            out_r[i] = r.clamp(-32768, 32767) as i16;
            self.peak[0] = self.peak[0].max(out_l[i].unsigned_abs());
            self.peak[1] = self.peak[1].max(out_r[i].unsigned_abs());
        }
        if self.src != 0 && self.dec_done && self.pr == self.pw {
            self.play = false; // 파일 끝: 소리가 다 나간 뒤 상태 비트 3 = 0
        }
        if self.mfeed && self.feof && self.pr == self.pw && self.fifo_used() < 2048 {
            self.play = false; // MP3 파일 끝: 다 먹였고 소리가 다 나갔고 남은 것이 프레임 하나 안쪽
        }
        if self.ext && self.ext_done && self.pr == self.pw {
            self.play = false; // 밖에서 넣은 PCM 이 다 나감
        }
        self.elapsed = self.elapsed.wrapping_add(got); // 실제로 내보낸 표본만 (끊긴 동안은 위치가 안 감 → 영상이 기다림)
        true
    }

    /// 저장할 상태: 첫 프레임·흐른 표본·재생 중 (불러오면 [`MvSnd::after_load`] 가 그 위치에서 STOP)
    pub fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.enter(name);
        let mut play = u8::from(self.play);
        self.first.st(v, "first");
        self.elapsed.st(v, "elapsed");
        play.st(v, "play");
        self.play = play != 0;
        v.leave();
    }

    /// 상태를 불러온 뒤 (9.0.23 `msx_mvsnd_after_load`): 그 위치에서 STOP
    pub fn after_load(&mut self) {
        let (f, e, _) = self.state_get();
        self.state_set(f, e);
    }
}

/// ASCII 만 옮기고 그 밖은 글자(UTF-8 한 글자)당 `?`, 앞 40글자 (9.0.23 `ascii_tag`)
fn ascii_tag(dst: &mut [u8; 48], src: &[u8]) {
    let mut k = 0;
    for &c in src {
        if c == 0 || k >= 40 {
            break;
        }
        if (0x80..0xC0).contains(&c) {
            continue; // UTF-8 이어지는 바이트
        }
        dst[k] = if (0x20..0x7F).contains(&c) { c } else { b'?' };
        k += 1;
    }
    dst[k] = 0;
}

/// 대소문자 가리지 않고 `t` 의 앞이 `key`(대문자)인가 (9.0.23 `tag_is`)
fn tag_is(t: &[u8], key: &[u8]) -> bool {
    key.iter().enumerate().all(|(i, &k)| t[i].to_ascii_uppercase() == k)
}

/// FLAC VORBIS_COMMENT 블록에서 TITLE=·ARTIST= (9.0.23 `flac_tags`)
fn flac_tags(b: &[u8], title: &mut [u8; 48], artist: &mut [u8; 48]) {
    let n = b.len() as u32;
    if n < 8 {
        return;
    }
    let le32 = |p: u32| u32::from(b[p as usize]) | (u32::from(b[p as usize + 1]) << 8) | (u32::from(b[p as usize + 2]) << 16) | (u32::from(b[p as usize + 3]) << 24);
    let mut p = 4u32.wrapping_add(le32(0));
    if p.wrapping_add(4) > n {
        return;
    }
    let cnt = le32(p);
    p += 4;
    let mut i = 0u32;
    while i < cnt && p.wrapping_add(4) <= n {
        i += 1;
        let mut l = le32(p);
        p += 4;
        if l > n - p {
            l = n - p;
        }
        let t = &b[p as usize..(p + l) as usize];
        if l >= 6 && tag_is(t, b"TITLE=") {
            ascii_tag(title, &t[6..]);
        } else if l >= 7 && tag_is(t, b"ARTIST=") {
            ascii_tag(artist, &t[7..]);
        }
        p += l;
    }
}

impl core::fmt::Debug for MvSnd {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MvSnd").field("opened", &self.opened).field("play", &self.play).field("fifo", &self.fifo_used()).field("pcm", &self.pcm_ready()).finish()
    }
}

impl Default for MvSnd {
    fn default() -> Self {
        Self::new()
    }
}

