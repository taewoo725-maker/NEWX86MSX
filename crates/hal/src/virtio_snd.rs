// made in Kim.T.W. 수정일 : 2026-11-28
//! virtio-snd 출력 드라이버 (virtio 1.2 §5.14 Sound Device, PCI 모던 전송, 폴링) — QEMU·KVM 의 가상 소리 장치.
//!
//! 근거(사실만, 값은 원문으로 확인 — 쪽수는 virtio-v1.2-cs01 PDF):
//! - 장치 번호 25(§5.14.1 p182), PCI 장치 번호 = 0x1040 + 25 = **0x1059**, 제조사 0x1AF4 (§4.1.2 p48).
//! - 가상큐 넷: 0 controlq · 1 eventq · 2 txq · 3 rxq (§5.14.2 p183). 장치 기능 비트 없음(§5.14.3).
//! - 장치 설정: `jacks`·`streams`·`chmaps` 각 le32 (§5.14.4 p183).
//! - 초기화(§5.14.5 p183): 큐 넷 설정 → JACK_INFO → PCM_INFO → CHMAP_INFO → eventq 를 빈 버퍼(장치 쓰기, `virtio_snd_event` 8 바이트 이상)로 채움.
//! - 요청 코드(p184): JACK_INFO 1, PCM_INFO 0x0100, SET_PARAMS 0x0101, PREPARE 0x0102, RELEASE 0x0103, START 0x0104, STOP 0x0105, CHMAP_INFO 0x0200;
//!   사건 JACK_CONNECTED 0x1000·DISCONNECTED 0x1001·PERIOD_ELAPSED 0x1100·XRUN 0x1101; 상태 OK 0x8000·BAD_MSG 0x8001·NOT_SUPP 0x8002·IO_ERR 0x8003.
//! - `virtio_snd_query_info` = code·start_id·count·size (각 le32, p185), 응답 = hdr + count×size.
//! - `virtio_snd_pcm_info` 32 바이트 = hda_fn_nid·features(le32)·formats(le64)·rates(le64)·direction·channels_min·channels_max·padding[5] (p188~189).
//!   형식 S16 = 5, 빠르기 48000 = 7 (p188), 방향 OUTPUT = 0 (p185).
//! - `virtio_snd_pcm_set_params` 24 바이트 = code·stream_id·buffer_bytes·period_bytes·features(le32)·channels·format·rate·padding(u8) (p189);
//!   `period_bytes` 는 `buffer_bytes` 의 약수여야 함, 공유 메모리 비트는 고르지 않음 → 데이터는 txq 로 (p190).
//! - 스트림 수명(p187): SET_PARAMS → PREPARE → (출력은 미리 채움) → START → 전송 → STOP → RELEASE.
//!   RELEASE 는 그 스트림의 남은 I/O 를 장치가 모두 끝낸 뒤에야 완료된다(p190).
//! - txq 메시지(p191) = `virtio_snd_pcm_xfer`(stream_id le32) + PCM 프레임(장치 읽기) + `virtio_snd_pcm_status`(status·latency_bytes, 장치 쓰기).
//!   장치는 버퍼를 다 소비하기 전에는 완료하지 않는다 → **완료된 주기 수 = 재생 위치**. 버퍼는 `period_bytes` 크기로(끝 제외).
//! - 메시지를 서술자로 나누는 방법은 자유(§2.7.4 p27) — 여기서는 [머리 4 + PCM] 한 서술자(장치 읽기) → [상태 8] 한 서술자(장치 쓰기).
//! - 공통 설정 영역 배치(§4.1.4.3 p51)·알림 주소 = cap.offset + queue_notify_off × notify_off_multiplier (§4.1.4.4 p54)·
//!   상태 비트 ACK 1·DRIVER 2·DRIVER_OK 4·FEATURES_OK 8·NEEDS_RESET 64·FAILED 128 (§2.1 p21)·VERSION_1 = 비트 32, ACCESS_PLATFORM = 33 (§6 p215)·
//!   split 가상큐(서술자 16 바이트, NEXT 1·WRITE 2, avail/used 링 — §2.7 p28~30).
//! - QEMU `hw/audio/virtio-snd.c`(GPL — 코드는 베끼지 않고 동작 사실만): JACK_INFO 는 NOT_SUPP 로 답한다, 기본 jacks 0·streams 2(0 출력·1 입력)·chmaps 0,
//!   S16·48000 을 지원, 채널 1~2, 한 전송의 크기를 `buffer_bytes` 로 자른다, 버퍼는 오디오 백엔드가 다 먹은 뒤 돌려준다.
//!
//! 구조: 셸의 HDA 와 같은 모양 — 48 kHz · 16비트 · 스테레오 **링 8192 프레임**(셸 `audio::Writer` 가 그대로 씀)을 드라이버가 가지고,
//! [`VirtioSnd::service`] 가 재생 위치보다 [`VirtioSnd::lead`] 주기(기본 10 × 128 프레임 ≈ 27 ms)만큼 앞까지 링 내용을 tx 버퍼로 **복사해** 넘긴다.
//! (장치가 꺼낼 때 바로 복사할 수 있으므로 앞서 넘긴 구간은 그 뒤에 써도 안 들린다 — 그래서 미리 넘기는 양을 셸의 목표 지연 1600 프레임보다 작게 둔다.)
//! 재생 위치(바이트) = 완료된 주기 수 × 512 를 링 크기로 나눈 나머지 — HDA 의 LPIB 자리. 프로그램이 멈추면 새 버퍼를 안 넘기므로 장치는 곧 무음(되풀이 없음).
//!
//! 칩 레지스터(`Regs`)와 DMA 메모리(`Dma`)는 트레이트로 가려 가짜 장치로 호스트 시험을 한다(`virtio_snd_tests.rs`).
//! UEFI 붙임(PCI 찾기·BAR·DMA 잡기)은 [`crate::virtio_snd_pci`].

// ---------------------------------------------------------------- 상수
/// PCI 제조사·장치 번호 (§4.1.2: 0x1040 + 장치 번호 25)
pub const PCI_VENDOR: u16 = 0x1AF4;
pub const PCI_DEVICE: u16 = 0x1059;

/// 링 크기(프레임 = 스테레오 16비트 한 쌍) — HDA 와 같다(셸 `audio::RING_FRAMES`)
pub const RING_FRAMES: usize = 8192;
/// 링 바이트
pub const RING_BYTES: usize = RING_FRAMES * 4;
/// 한 주기(tx 버퍼 하나)의 프레임 수 ≈ 2.7 ms — 재생 위치가 움직이는 단위
pub const PERIOD_FRAMES: usize = 128;
pub const PERIOD_BYTES: usize = PERIOD_FRAMES * 4;
/// 링 안 주기 수
pub const RING_PERIODS: usize = RING_FRAMES / PERIOD_FRAMES;
/// tx 슬롯(동시에 장치에 맡길 수 있는 버퍼) 최대 수
pub const TX_SLOTS: usize = 16;
/// 기본 미리 넘김(주기 수) — 10 × 128 = 1280 프레임 ≈ 26.7 ms. 셸이 프레임(≈16.7 ms)마다 부르므로 그 사이를 덮고, 목표 지연 1600 보다 작다.
pub const DEFAULT_LEAD: usize = 10;
/// eventq 버퍼 수
pub const EVT_BUFS: usize = 8;
/// 정보 조회 한 번에 묻는 항목 수 상한
pub const MAX_ITEMS: u32 = 16;

/// 가상큐 크기 상한(서술자 수)
pub const QMAX: usize = 64;

/// DMA 메모리 안 배치: 가상큐 영역 넷(각 4 KiB) → 제어 요청·응답 → 사건 버퍼 → tx 슬롯
pub const CTLQ_OFF: usize = 0x0000;
pub const EVTQ_OFF: usize = 0x1000;
pub const TXQ_OFF: usize = 0x2000;
pub const RXQ_OFF: usize = 0x3000;
pub const CTL_REQ_OFF: usize = 0x4000;
pub const CTL_RESP_OFF: usize = 0x4100;
/// 응답 영역 크기(0x4100~0x5000)
pub const CTL_RESP_MAX: usize = 0x0F00;
pub const EVT_OFF: usize = 0x5000;
pub const EVT_SIZE: usize = 8;
pub const TX_OFF: usize = 0x6000;
/// tx 슬롯 하나: 머리(stream_id 4) + PCM(512) 은 +0, 상태(8) 는 +0x300
pub const TX_STRIDE: usize = 0x400;
pub const TX_STATUS_AT: usize = 0x300;
pub const MEM_BYTES: usize = TX_OFF + TX_SLOTS * TX_STRIDE;
pub const MEM_PAGES: usize = MEM_BYTES / 4096;

const _: () = assert!(layout(QMAX).end <= 4096);
const _: () = assert!(MEM_BYTES.is_multiple_of(4096));
const _: () = assert!(4 + PERIOD_BYTES <= TX_STATUS_AT);
const _: () = assert!(RING_FRAMES.is_multiple_of(PERIOD_FRAMES));
const _: () = assert!(DEFAULT_LEAD <= TX_SLOTS);
const _: () = assert!(16 + (MAX_ITEMS as usize) * 32 <= CTL_RESP_MAX);

// 장치 상태 비트 (§2.1)
const ST_ACK: u8 = 1;
const ST_DRIVER: u8 = 2;
const ST_DRIVER_OK: u8 = 4;
const ST_FEATURES_OK: u8 = 8;
const ST_NEEDS_RESET: u8 = 0x40;
const ST_FAILED: u8 = 0x80;

// 공통 설정 영역 (§4.1.4.3)
const C_DEV_FEAT_SEL: usize = 0;
const C_DEV_FEAT: usize = 4;
const C_DRV_FEAT_SEL: usize = 8;
const C_DRV_FEAT: usize = 12;
const C_NUM_QUEUES: usize = 18;
const C_STATUS: usize = 20;
const C_Q_SELECT: usize = 22;
const C_Q_SIZE: usize = 24;
const C_Q_MSIX: usize = 26;
const C_Q_ENABLE: usize = 28;
const C_Q_NOTIFY_OFF: usize = 30;
const C_Q_DESC: usize = 32;
const C_Q_DRIVER: usize = 40;
const C_Q_DEVICE: usize = 48;
/// 공통 설정 영역 최소 길이(queue_device 끝)
pub const COMMON_MIN_LEN: u32 = 56;
/// 장치 설정 영역 최소 길이(jacks·streams·chmaps)
pub const DEVICE_MIN_LEN: u32 = 12;
const NO_VECTOR: u16 = 0xFFFF;

// 기능 비트 위쪽 32 (select 1): VERSION_1 = 비트 32, ACCESS_PLATFORM = 비트 33 (§6)
const F_VERSION_1_HI: u32 = 1;
const F_ACCESS_PLATFORM_HI: u32 = 1 << 1;

// 서술자 플래그 (§2.7.5)
const DESC_NEXT: u32 = 1;
const DESC_WRITE: u32 = 2;

// 장치 설정 (§5.14.4)
const D_JACKS: usize = 0;
const D_STREAMS: usize = 4;
const D_CHMAPS: usize = 8;

// 요청·사건·상태 코드 (§5.14.6 p184)
pub const R_JACK_INFO: u32 = 1;
pub const R_PCM_INFO: u32 = 0x0100;
pub const R_PCM_SET_PARAMS: u32 = 0x0101;
pub const R_PCM_PREPARE: u32 = 0x0102;
pub const R_PCM_RELEASE: u32 = 0x0103;
pub const R_PCM_START: u32 = 0x0104;
pub const R_PCM_STOP: u32 = 0x0105;
pub const R_CHMAP_INFO: u32 = 0x0200;
pub const EVT_JACK_CONNECTED: u32 = 0x1000;
pub const EVT_JACK_DISCONNECTED: u32 = 0x1001;
pub const EVT_PCM_PERIOD_ELAPSED: u32 = 0x1100;
pub const EVT_PCM_XRUN: u32 = 0x1101;
pub const S_OK: u32 = 0x8000;
pub const S_BAD_MSG: u32 = 0x8001;
pub const S_NOT_SUPP: u32 = 0x8002;
pub const S_IO_ERR: u32 = 0x8003;
/// 방향 (p185)
pub const D_OUTPUT: u8 = 0;
pub const D_INPUT: u8 = 1;
/// 형식 S16 (p188)
pub const FMT_S16: u8 = 5;
/// 빠르기 48000 (p188)
pub const RATE_48000: u8 = 7;
/// 정보 구조 크기: pcm_info 32 · jack_info 24 · chmap_info 24 (p186·p188·p192)
pub const PCM_INFO_SIZE: u32 = 32;
pub const JACK_INFO_SIZE: u32 = 24;
pub const CHMAP_INFO_SIZE: u32 = 24;

/// 제어 요청 기다림(µs) — 보통은 바로 답한다
const CTL_TIMEOUT_US: u64 = 200_000;
/// RELEASE 는 남은 I/O 가 끝나야 답하므로 길게
const RELEASE_TIMEOUT_US: u64 = 1_000_000;
/// 장치 상태 레지스터를 살피는 간격(µs)
const STATUS_POLL_US: u64 = 250_000;

// ---------------------------------------------------------------- 하드웨어 경계
/// 장치 레지스터 영역(MMIO) — 읽기·쓰기는 volatile, 펌웨어를 부르지 않는다. 지연·시계도 여기서(시험에서는 가짜 시계).
/// (nic-pci 의 `Hw` 와 같은 모양 — 나중에 hal 로 공용화할 때 하나로 합친다.)
pub trait Regs {
    fn r8(&self, off: usize) -> u8;
    fn r16(&self, off: usize) -> u16;
    fn r32(&self, off: usize) -> u32;
    fn w8(&self, off: usize, v: u8);
    fn w16(&self, off: usize, v: u16);
    fn w32(&self, off: usize, v: u32);
    /// 대략 `us` 마이크로초 기다린다(바쁜 기다림)
    fn delay_us(&self, us: u32);
    /// 지금까지의 시간(µs)
    fn now_us(&self) -> u64;
}

/// 장치와 CPU 가 같이 쓰는 DMA 메모리. 장치가 보는 주소는 [`Dma::dev_base`] 부터 연속. 읽기·쓰기는 volatile.
/// (nic-pci 의 `Mem` 과 같은 모양.)
pub trait Dma {
    /// 장치가 보는 시작 주소(4 KiB 정렬)
    fn dev_base(&self) -> u64;
    fn size(&self) -> usize;
    fn r32(&self, off: usize) -> u32;
    fn w32(&self, off: usize, v: u32);
    fn read(&self, off: usize, out: &mut [u8]);
    fn write(&self, off: usize, data: &[u8]);
}

// ---------------------------------------------------------------- 진단 줄 (시험판 전용 — feature `diag`)
// 제품판에서는 `dlog!` 가 펼쳐지지 않아(인자도 계산 안 함) 글이 EFI 에 남지 않는다. 시험판은 정적 줄 모음에 쌓고 [`diag_dump`] 로 읽는다.

macro_rules! dlog {
    ($($a:tt)*) => {
        if false {
            let _ = format_args!($($a)*);
        }
    };
}

/// 지원하지 않는 장치·설정을 조용히 넘기지 않고 남긴다(시험판 로그에 `unsupported` 한 줄). 제품판은 아무것도 안 함.
#[inline]
pub fn note_unsupported(why: &str) {
    dlog!("virtio-snd unsupported: {why}");
    let _ = why;
}

// ---------------------------------------------------------------- PCI 기능 목록 해석 (순수)
/// 장치 영역 한 곳(어느 BAR 의 어디부터 몇 바이트)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Region {
    pub bar: u8,
    pub off: u32,
    pub len: u32,
}

/// 모던 virtio 의 PCI 기능 목록 영역들(§4.1.4) — nic-pci `virtio::Caps` 와 같은 해석(공용화는 다음에)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    pub common: Option<Region>,
    /// 알림 영역과 `notify_off_multiplier`
    pub notify: Option<(Region, u32)>,
    pub isr: Option<Region>,
    pub device: Option<Region>,
}

impl Caps {
    /// 구동에 필요한 것(공통·알림·장치 설정)이 길이까지 충분한가
    pub fn usable(&self) -> bool {
        let ok = |r: &Option<Region>, min: u32| r.is_some_and(|r| r.len >= min && r.bar < 6);
        ok(&self.common, COMMON_MIN_LEN) && self.notify.is_some_and(|(r, m)| r.len >= 2 && r.bar < 6 && m <= 0x1_0000) && ok(&self.device, DEVICE_MIN_LEN)
    }
}

/// 설정 공간(`read(오프셋)` = 32비트)의 기능 목록에서 vendor 기능(id 0x09, cfg_type 1~4)을 모은다. 같은 종류가 여럿이면 첫 번째. 48 걸음 상한.
pub fn parse_caps(mut read: impl FnMut(u32) -> Option<u32>) -> Caps {
    let mut c = Caps::default();
    let Some(st) = read(0x04) else { return c };
    if (st >> 16) & 0x10 == 0 {
        return c;
    }
    let Some(first) = read(0x34) else { return c };
    let mut p = first & 0xFC;
    for _ in 0..48 {
        if p < 0x40 {
            break;
        }
        let Some(v) = read(p) else { break };
        let next = (v >> 8) & 0xFC;
        if v & 0xFF == 0x09 {
            let cap_len = (v >> 16) & 0xFF;
            let ty = (v >> 24) & 0xFF;
            if cap_len >= 16
                && let (Some(w1), Some(off), Some(len)) = (read(p + 4), read(p + 8), read(p + 12))
            {
                let r = Region { bar: (w1 & 0xFF) as u8, off, len };
                match ty {
                    1 if c.common.is_none() => c.common = Some(r),
                    2 if c.notify.is_none() && cap_len >= 20 => {
                        if let Some(m) = read(p + 16) {
                            c.notify = Some((r, m));
                        }
                    }
                    3 if c.isr.is_none() => c.isr = Some(r),
                    4 if c.device.is_none() => c.device = Some(r),
                    _ => {}
                }
            }
        }
        p = next;
    }
    c
}

/// 가상큐 영역 배치(크기 `n`): 서술자 표(16 × n) → avail 링 → used 링(4 바이트 정렬)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub desc: usize,
    pub avail: usize,
    pub used: usize,
    pub end: usize,
}

pub const fn layout(n: usize) -> Layout {
    let avail = n * 16;
    let used = (avail + 4 + 2 * n + 2 + 3) & !3;
    Layout { desc: 0, avail, used, end: used + 4 + 8 * n + 2 }
}

/// 큐 크기: 장치 최대치와 `cap` 중 작은 쪽 이하의 2 의 거듭제곱. 쓸 수 없으면 0.
pub fn pick_queue_size(max: u16, cap: usize) -> usize {
    let m = usize::from(max).min(cap);
    if m < 2 { 0 } else { 1 << (usize::BITS - 1 - m.leading_zeros()) }
}

// ---------------------------------------------------------------- 스트림 정보 (순수)
/// PCM_INFO 응답 한 항목 (p188)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PcmInfo {
    pub nid: u32,
    pub features: u32,
    pub formats: u64,
    pub rates: u64,
    pub direction: u8,
    pub ch_min: u8,
    pub ch_max: u8,
}

impl PcmInfo {
    pub fn parse(b: &[u8; 32]) -> Self {
        let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let u64_at = |o: usize| u64::from(u32_at(o)) | (u64::from(u32_at(o + 4)) << 32);
        Self { nid: u32_at(0), features: u32_at(4), formats: u64_at(8), rates: u64_at(16), direction: b[24], ch_min: b[25], ch_max: b[26] }
    }
    /// 우리가 쓰는 설정(출력 · S16 · 48000 · 2채널)을 받는가
    pub fn fits(&self) -> bool {
        self.direction == D_OUTPUT && self.formats & (1 << FMT_S16) != 0 && self.rates & (1 << RATE_48000) != 0 && self.ch_min <= 2 && self.ch_max >= 2
    }
}

/// SET_PARAMS 요청 24 바이트 (p189) — 출력 · S16 · 48000 · 2채널, 기능 0(공유 메모리 안 씀 → txq)
pub fn set_params_req(stream: u32) -> [u8; 24] {
    let mut r = [0u8; 24];
    r[0..4].copy_from_slice(&R_PCM_SET_PARAMS.to_le_bytes());
    r[4..8].copy_from_slice(&stream.to_le_bytes());
    r[8..12].copy_from_slice(&(RING_BYTES as u32).to_le_bytes());
    r[12..16].copy_from_slice(&(PERIOD_BYTES as u32).to_le_bytes());
    // features 16..20 = 0
    r[20] = 2;
    r[21] = FMT_S16;
    r[22] = RATE_48000;
    r
}

const _: () = assert!(RING_BYTES.is_multiple_of(PERIOD_BYTES)); // p190: period_bytes 는 buffer_bytes 의 약수

// ---------------------------------------------------------------- 오류·상태
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitError {
    /// DMA 메모리가 [`MEM_BYTES`] 보다 작음
    MemTooSmall,
    /// DMA 시작 주소가 4 KiB 정렬이 아님
    BadMem,
    /// 링 길이가 `RING_FRAMES × 2` 가 아님
    BadRing,
    /// 상태 0 이 읽히지 않음
    ResetTimeout,
    /// 레지스터가 모두 1(장치가 사라짐)
    NoResponse,
    /// VERSION_1 이 없거나 FEATURES_OK 가 서지 않음
    Features,
    /// 가상큐가 넷보다 적거나 켜지지 않음
    Queue,
    /// 장치가 FAILED·NEEDS_RESET
    DeviceFailed,
    /// 출력 · S16 · 48000 · 2채널 스트림이 없음
    NoStream,
    /// 제어 요청이 실패(요청 코드, 상태 코드 — 0 = 답 없음)
    Ctl(u32, u32),
}

/// 초기화 실패: 이유와 손잡이·메모리·링을 돌려준다(메모리를 펌웨어에 돌려줘야 하므로)
pub struct Failed<R, D, B> {
    pub err: InitError,
    pub common: R,
    pub mem: D,
    pub ring: B,
}

/// 스트림 상태 (p187)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcmState {
    /// 아직 없음(리셋 뒤)
    Idle,
    Prepared,
    Started,
    Stopped,
    Released,
}

/// 누적 통계
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// 완료된 tx 버퍼(상태 OK)
    pub tx_ok: u32,
    /// 완료됐으나 상태가 OK 가 아닌 tx 버퍼
    pub tx_err: u32,
    /// 이상한 used 항목(번호 범위 밖)
    pub tx_bad: u32,
    /// XRUN 사건
    pub xruns: u32,
    /// 잭 꽂힘·빠짐 사건
    pub jack_events: u32,
    /// 주기 경과 사건
    pub period_events: u32,
    /// 실패한 제어 요청(초기화 밖)
    pub ctl_fail: u32,
    /// 다시 켜기 횟수
    pub reopens: u32,
    /// 마지막 tx 상태의 장치 지연(바이트)
    pub latency_bytes: u32,
}

// ---------------------------------------------------------------- 가상큐
#[derive(Clone, Copy, Default)]
struct Vq {
    base: usize,
    lay: Layout,
    size: usize,
    avail_idx: u16,
    last_used: u16,
    notify_off: u16,
    index: u16,
}

impl Vq {
    fn desc_off(&self, i: usize) -> usize {
        self.base + self.lay.desc + i * 16
    }
    fn avail_hdr(&self) -> usize {
        self.base + self.lay.avail
    }
    fn avail_ring(&self, slot: usize) -> usize {
        self.base + self.lay.avail + 4 + 2 * slot
    }
    fn used_hdr(&self) -> usize {
        self.base + self.lay.used
    }
    fn used_elem(&self, slot: usize) -> usize {
        self.base + self.lay.used + 4 + 8 * slot
    }
}

const CTLQ: usize = 0;
const EVTQ: usize = 1;
const TXQ: usize = 2;
const RXQ: usize = 3;

/// virtio-snd 출력 하나. `common`·`notify`·`dev` 는 같은 종류의 `Regs` 를 영역 시작 주소에 맞춰 만든 것, `ring` 은 `RING_FRAMES × 2` 개 i16.
pub struct VirtioSnd<R: Regs, D: Dma, B: AsMut<[i16]> + AsRef<[i16]>> {
    common: R,
    notify: R,
    dev: R,
    notify_mult: u32,
    mem: D,
    ring: B,
    q: [Vq; 4],
    accept_platform: bool,
    jacks: u32,
    streams: u32,
    chmaps: u32,
    jacks_connected: u32,
    stream: u32,
    info: PcmInfo,
    state: PcmState,
    /// 쓰는 tx 슬롯 수(큐 크기 / 2, 최대 [`TX_SLOTS`])
    slots: usize,
    lead: usize,
    free: [u8; TX_SLOTS],
    nfree: usize,
    /// 지금까지 넘긴·완료된 주기 수
    submitted: u64,
    consumed: u64,
    muted: bool,
    /// 장치 상태가 나빠짐(NEEDS_RESET·FAILED·사라짐) — `running` 이 false, 셸이 `reopen`
    broken: bool,
    /// 끝냄(`shutdown`) — 아무것도 안 함
    dead: bool,
    status_us: u64,
    stats: Stats,
}

impl<R: Regs, D: Dma, B: AsMut<[i16]> + AsRef<[i16]>> VirtioSnd<R, D, B> {
    /// 장치를 처음부터 켜고 스트림을 시작한다(SET_PARAMS → PREPARE → 미리 채움 → START). 실패하면 손잡이·메모리·링을 돌려준다.
    pub fn init(common: R, notify: R, dev: R, notify_mult: u32, mem: D, ring: B) -> Result<Self, Failed<R, D, B>> {
        if mem.size() < MEM_BYTES {
            return Err(Failed { err: InitError::MemTooSmall, common, mem, ring });
        }
        if !mem.dev_base().is_multiple_of(4096) {
            return Err(Failed { err: InitError::BadMem, common, mem, ring });
        }
        if ring.as_ref().len() != RING_FRAMES * 2 {
            return Err(Failed { err: InitError::BadRing, common, mem, ring });
        }
        let mut s = Self {
            common,
            notify,
            dev,
            notify_mult,
            mem,
            ring,
            q: [Vq::default(); 4],
            accept_platform: false,
            jacks: 0,
            streams: 0,
            chmaps: 0,
            jacks_connected: 0,
            stream: 0,
            info: PcmInfo::default(),
            state: PcmState::Idle,
            slots: 0,
            lead: DEFAULT_LEAD,
            free: [0; TX_SLOTS],
            nfree: 0,
            submitted: 0,
            consumed: 0,
            muted: false,
            broken: false,
            dead: false,
            status_us: 0,
            stats: Stats::default(),
        };
        match s.bring_up() {
            Ok(()) => Ok(s),
            Err(err) => {
                s.reset_device();
                Err(Failed { err, common: s.common, mem: s.mem, ring: s.ring })
            }
        }
    }

    pub fn name(&self) -> &'static str {
        "virtio-snd 1.x"
    }
    pub fn stats(&self) -> Stats {
        self.stats
    }
    pub fn state(&self) -> PcmState {
        self.state
    }
    /// 쓰는 스트림 번호와 그 정보
    pub fn stream(&self) -> (u32, PcmInfo) {
        (self.stream, self.info)
    }
    /// 장치 설정의 (jacks, streams, chmaps)와 꽂힌 잭 수(JACK_INFO 가 되면)
    pub fn config(&self) -> (u32, u32, u32, u32) {
        (self.jacks, self.streams, self.chmaps, self.jacks_connected)
    }
    /// 쓰는 tx 슬롯 수
    pub fn slots(&self) -> usize {
        self.slots
    }
    /// 미리 넘기는 주기 수
    pub fn lead(&self) -> usize {
        self.lead
    }
    /// 미리 넘기는 주기 수를 바꾼다(1 ~ 슬롯 수로 자름). 셸의 목표 지연보다 작아야 새로 쓴 소리가 늦지 않는다.
    pub fn set_lead(&mut self, n: usize) {
        self.lead = n.clamp(1, self.slots.max(1));
    }
    pub fn accepted_access_platform(&self) -> bool {
        self.accept_platform
    }
    /// 장치에 맡겨 둔(아직 완료 안 된) 주기 수
    pub fn in_flight(&self) -> usize {
        (self.submitted - self.consumed) as usize
    }
    /// 지금까지 완료된 주기 수(시작·다시 켜기 뒤부터)
    pub fn consumed_periods(&self) -> u64 {
        self.consumed
    }

    // ------------------------------------------------------------ 초기화
    fn status(&self) -> u8 {
        self.common.r8(C_STATUS)
    }

    fn set_status_bit(&self, bit: u8) {
        let s = self.status();
        self.common.w8(C_STATUS, s | bit);
    }

    /// 상태 0 을 써서 리셋하고 0 이 읽힐 때까지(최대 0.5 초) 기다린다(§2.1.2).
    fn reset_device(&mut self) -> bool {
        self.common.w8(C_STATUS, 0);
        self.state = PcmState::Idle;
        let t0 = self.common.now_us();
        loop {
            if self.status() == 0 {
                return true;
            }
            if self.common.now_us().saturating_sub(t0) > 500_000 {
                return false;
            }
            self.common.delay_us(100);
        }
    }

    fn w64(&self, off: usize, v: u64) {
        self.common.w32(off, v as u32);
        self.common.w32(off + 4, (v >> 32) as u32);
    }

    fn bring_up(&mut self) -> Result<(), InitError> {
        self.broken = false;
        self.submitted = 0;
        self.consumed = 0;
        // 1) 리셋 → 알아봄 → 구동 가능 (§3.1.1)
        if !self.reset_device() {
            return Err(InitError::ResetTimeout);
        }
        self.set_status_bit(ST_ACK);
        self.set_status_bit(ST_DRIVER);
        // 2) 기능 협상: VERSION_1 필수, ACCESS_PLATFORM 은 내놓으면 받음, 장치 기능 비트는 없음(§5.14.3)
        self.common.w32(C_DEV_FEAT_SEL, 0);
        let lo = self.common.r32(C_DEV_FEAT);
        self.common.w32(C_DEV_FEAT_SEL, 1);
        let hi = self.common.r32(C_DEV_FEAT);
        dlog!("vsnd features lo={lo:08X} hi={hi:08X}");
        if lo == 0xFFFF_FFFF && hi == 0xFFFF_FFFF {
            return Err(InitError::NoResponse);
        }
        if hi & F_VERSION_1_HI == 0 {
            note_unsupported("no VERSION_1 (legacy-only device)");
            return Err(InitError::Features);
        }
        let want_hi = F_VERSION_1_HI | (hi & F_ACCESS_PLATFORM_HI);
        self.accept_platform = want_hi & F_ACCESS_PLATFORM_HI != 0;
        self.common.w32(C_DRV_FEAT_SEL, 0);
        self.common.w32(C_DRV_FEAT, 0);
        self.common.w32(C_DRV_FEAT_SEL, 1);
        self.common.w32(C_DRV_FEAT, want_hi);
        self.set_status_bit(ST_FEATURES_OK);
        if self.status() & ST_FEATURES_OK == 0 {
            return Err(InitError::Features);
        }
        // 3) 가상큐 넷 (§5.14.2, §5.14.5 1)
        let nq = self.common.r16(C_NUM_QUEUES);
        if nq < 4 {
            dlog!("vsnd num_queues={nq}");
            return Err(InitError::Queue);
        }
        self.q[CTLQ] = self.setup_queue(CTLQ as u16, CTLQ_OFF, QMAX, 2)?;
        self.q[EVTQ] = self.setup_queue(EVTQ as u16, EVTQ_OFF, EVT_BUFS, 1)?;
        self.q[TXQ] = self.setup_queue(TXQ as u16, TXQ_OFF, TX_SLOTS * 2, 2)?;
        self.q[RXQ] = self.setup_queue(RXQ as u16, RXQ_OFF, QMAX, 1)?;
        self.slots = (self.q[TXQ].size / 2).min(TX_SLOTS);
        self.lead = self.lead.clamp(1, self.slots);
        self.setup_tx_slots();
        self.fill_events();
        // 4) 장치 설정
        self.jacks = self.dev.r32(D_JACKS);
        self.streams = self.dev.r32(D_STREAMS);
        self.chmaps = self.dev.r32(D_CHMAPS);
        dlog!("vsnd cfg jacks={} streams={} chmaps={} ctlq={} evtq={} txq={} slots={}", self.jacks, self.streams, self.chmaps, self.q[CTLQ].size, self.q[EVTQ].size, self.q[TXQ].size, self.slots);
        // 5) 가동 (이 뒤부터 장치가 큐를 본다)
        self.set_status_bit(ST_DRIVER_OK);
        let st = self.status();
        if st & (ST_FAILED | ST_NEEDS_RESET) != 0 {
            dlog!("vsnd status after DRIVER_OK={st:02X}");
            return Err(InitError::DeviceFailed);
        }
        self.kick(EVTQ);
        // 6) 정보 조회 (§5.14.5 2~4) — JACK·CHMAP 은 참고(QEMU 는 JACK_INFO 를 NOT_SUPP 로 답함), PCM 은 필수
        if self.jacks > 0 {
            let n = self.jacks.min(MAX_ITEMS);
            match self.query(R_JACK_INFO, n, JACK_INFO_SIZE) {
                Ok(()) => {
                    let mut c = 0;
                    for i in 0..n as usize {
                        let mut b = [0u8; 1];
                        self.mem.read(CTL_RESP_OFF + 4 + i * JACK_INFO_SIZE as usize + 16, &mut b);
                        c += u32::from(b[0] == 1);
                    }
                    self.jacks_connected = c;
                    dlog!("vsnd jacks connected={c}/{n}");
                }
                Err(code) => dlog!("vsnd JACK_INFO status={code:04X} (ignored)"),
            }
        }
        if self.streams == 0 {
            note_unsupported("streams=0");
            return Err(InitError::NoStream);
        }
        let n = self.streams.min(MAX_ITEMS);
        self.query(R_PCM_INFO, n, PCM_INFO_SIZE).map_err(|c| InitError::Ctl(R_PCM_INFO, c))?;
        let mut pick = None;
        for i in 0..n {
            let mut b = [0u8; 32];
            self.mem.read(CTL_RESP_OFF + 4 + (i * PCM_INFO_SIZE) as usize, &mut b);
            let p = PcmInfo::parse(&b);
            dlog!("vsnd pcm{i} dir={} fmt={:X} rate={:X} ch={}-{} feat={:X}", p.direction, p.formats, p.rates, p.ch_min, p.ch_max, p.features);
            if pick.is_none() && p.fits() {
                pick = Some((i, p));
            }
        }
        let Some((id, info)) = pick else {
            note_unsupported("no output stream with S16/48000/2ch");
            return Err(InitError::NoStream);
        };
        self.stream = id;
        self.info = info;
        if self.chmaps > 0 {
            let n = self.chmaps.min(MAX_ITEMS);
            if let Err(code) = self.query(R_CHMAP_INFO, n, CHMAP_INFO_SIZE) {
                dlog!("vsnd CHMAP_INFO status={code:04X} (ignored)");
            }
        }
        // 7) 매개변수 → 준비 → 미리 채움 → 시작 (p187)
        let req = set_params_req(id);
        let code = self.ctl(&req, 4, CTL_TIMEOUT_US);
        if code != S_OK {
            dlog!("vsnd SET_PARAMS status={code:04X}");
            if code == S_NOT_SUPP {
                note_unsupported("SET_PARAMS S16/48000/2ch refused");
            }
            return Err(InitError::Ctl(R_PCM_SET_PARAMS, code));
        }
        let code = self.pcm_cmd(R_PCM_PREPARE, CTL_TIMEOUT_US);
        if code != S_OK {
            return Err(InitError::Ctl(R_PCM_PREPARE, code));
        }
        self.state = PcmState::Prepared;
        if !self.start() {
            return Err(InitError::Ctl(R_PCM_START, 0));
        }
        self.status_us = self.common.now_us();
        dlog!("vsnd ok stream={id} slots={} lead={}", self.slots, self.lead);
        Ok(())
    }

    /// 가상큐 `qi` 설정: 크기(장치 최대·`cap` 중 작은 2 의 거듭제곱, `need` 이상), 세 영역 주소, 벡터 없음, 켜기. 영역은 0 으로.
    fn setup_queue(&self, qi: u16, area: usize, cap: usize, need: usize) -> Result<Vq, InitError> {
        self.common.w16(C_Q_SELECT, qi);
        let max = self.common.r16(C_Q_SIZE);
        let size = pick_queue_size(max, cap.min(QMAX));
        if size < need.max(1) || size == 0 {
            dlog!("vsnd queue {qi} max={max}");
            return Err(InitError::Queue);
        }
        let lay = layout(size);
        let zero = [0u8; 256];
        let mut o = 0;
        while o < lay.end {
            self.mem.write(area + o, &zero[..(lay.end - o).min(256)]);
            o += 256;
        }
        let base = self.mem.dev_base() + area as u64;
        self.common.w16(C_Q_SIZE, size as u16);
        self.common.w16(C_Q_MSIX, NO_VECTOR);
        self.w64(C_Q_DESC, base + lay.desc as u64);
        self.w64(C_Q_DRIVER, base + lay.avail as u64);
        self.w64(C_Q_DEVICE, base + lay.used as u64);
        let notify_off = self.common.r16(C_Q_NOTIFY_OFF);
        self.common.w16(C_Q_ENABLE, 1);
        if self.common.r16(C_Q_ENABLE) != 1 {
            return Err(InitError::Queue);
        }
        // 알림 영역 밖을 가리키면 안 됨 — 길이 검사는 붙임 쪽(Caps)에서, 여기서는 곱이 넘치지 않게만
        if usize::from(notify_off).checked_mul(self.notify_mult as usize).is_none() {
            return Err(InitError::Queue);
        }
        Ok(Vq { base: area, lay, size, avail_idx: 0, last_used: 0, notify_off, index: qi })
    }

    fn set_desc(&self, q: &Vq, i: usize, addr: u64, len: u32, flags: u32, next: u16) {
        let o = q.desc_off(i);
        self.mem.w32(o, addr as u32);
        self.mem.w32(o + 4, (addr >> 32) as u32);
        self.mem.w32(o + 8, len);
        self.mem.w32(o + 12, flags | (u32::from(next) << 16));
    }

    /// tx 슬롯 서술자: 슬롯 s = 서술자 2s [머리+PCM, 장치 읽기, NEXT → 2s+1] + 2s+1 [상태 8, 장치 쓰기]
    fn setup_tx_slots(&mut self) {
        let q = self.q[TXQ];
        let base = self.mem.dev_base();
        for s in 0..self.slots {
            let b = TX_OFF + s * TX_STRIDE;
            self.set_desc(&q, 2 * s, base + b as u64, (4 + PERIOD_BYTES) as u32, DESC_NEXT, (2 * s + 1) as u16);
            self.set_desc(&q, 2 * s + 1, base + (b + TX_STATUS_AT) as u64, 8, DESC_WRITE, 0);
            self.free[s] = (self.slots - 1 - s) as u8;
        }
        self.nfree = self.slots;
    }

    /// eventq 를 빈 버퍼(장치 쓰기)로 채운다 (§5.14.5.1)
    fn fill_events(&mut self) {
        let q = self.q[EVTQ];
        let n = q.size.min(EVT_BUFS);
        for i in 0..n {
            self.set_desc(&q, i, self.mem.dev_base() + (EVT_OFF + i * EVT_SIZE) as u64, EVT_SIZE as u32, DESC_WRITE, 0);
            self.mem.write(q.avail_ring(i), &(i as u16).to_le_bytes());
        }
        self.mem.w32(q.avail_hdr(), 1 | (n as u32) << 16);
        self.q[EVTQ].avail_idx = n as u16;
    }

    /// 알림: 알림 영역의 `queue_notify_off × multiplier` 에 큐 번호(16비트)를 쓴다 (§4.1.4.4)
    fn kick(&self, qi: usize) {
        let q = &self.q[qi];
        let off = usize::from(q.notify_off) * self.notify_mult as usize;
        self.notify.w16(off, q.index);
    }

    /// avail 링에 머리 서술자 `head` 를 올린다(알림은 따로)
    fn push_avail(&mut self, qi: usize, head: u16) {
        let q = self.q[qi];
        let slot = usize::from(q.avail_idx) % q.size;
        self.mem.write(q.avail_ring(slot), &head.to_le_bytes());
        let idx = q.avail_idx.wrapping_add(1);
        self.q[qi].avail_idx = idx;
        // flags = 1(인터럽트 필요 없음) + idx — 32비트 하나로 써서 반쪽만 보이지 않게
        self.mem.w32(q.avail_hdr(), 1 | u32::from(idx) << 16);
    }

    fn used_idx(&self, qi: usize) -> u16 {
        (self.mem.r32(self.q[qi].used_hdr()) >> 16) as u16
    }

    // ------------------------------------------------------------ 제어 요청
    /// 요청 `req` 를 보내고 응답 `resp_len` 바이트(앞 4 바이트 = 상태)를 받는다. 돌려주는 값 = 상태 코드(0 = 답 없음·이상한 답).
    /// 한 번에 하나만(서술자 0 → 1).
    fn ctl(&mut self, req: &[u8], resp_len: usize, timeout_us: u64) -> u32 {
        let resp_len = resp_len.clamp(4, CTL_RESP_MAX);
        let q = self.q[CTLQ];
        let base = self.mem.dev_base();
        self.mem.write(CTL_REQ_OFF, req);
        self.mem.w32(CTL_RESP_OFF, 0);
        self.set_desc(&q, 0, base + CTL_REQ_OFF as u64, req.len() as u32, DESC_NEXT, 1);
        self.set_desc(&q, 1, base + CTL_RESP_OFF as u64, resp_len as u32, DESC_WRITE, 0);
        let want = self.q[CTLQ].last_used.wrapping_add(1);
        self.push_avail(CTLQ, 0);
        self.kick(CTLQ);
        let t0 = self.common.now_us();
        loop {
            let idx = self.used_idx(CTLQ);
            if idx != self.q[CTLQ].last_used {
                let slot = usize::from(self.q[CTLQ].last_used) % q.size;
                let id = self.mem.r32(q.used_elem(slot));
                self.q[CTLQ].last_used = self.q[CTLQ].last_used.wrapping_add(1);
                if id != 0 || self.q[CTLQ].last_used != want {
                    return 0;
                }
                return self.mem.r32(CTL_RESP_OFF);
            }
            if self.common.now_us().saturating_sub(t0) > timeout_us {
                // 늦은 답을 다음 요청의 답으로 오해하지 않게 장치를 못 쓰는 것으로 둔다
                self.broken = true;
                return 0;
            }
            self.common.delay_us(20);
        }
    }

    /// 정보 조회(start_id 0, `count` 개, 항목 `size` 바이트). 응답은 `CTL_RESP_OFF + 4` 부터.
    fn query(&mut self, code: u32, count: u32, size: u32) -> Result<(), u32> {
        let mut r = [0u8; 16];
        r[0..4].copy_from_slice(&code.to_le_bytes());
        // start_id 4..8 = 0
        r[8..12].copy_from_slice(&count.to_le_bytes());
        r[12..16].copy_from_slice(&size.to_le_bytes());
        let c = self.ctl(&r, 4 + (count * size) as usize, CTL_TIMEOUT_US);
        if c == S_OK { Ok(()) } else { Err(c) }
    }

    /// PCM 머리만 있는 요청(PREPARE·RELEASE·START·STOP)
    fn pcm_cmd(&mut self, code: u32, timeout_us: u64) -> u32 {
        let mut r = [0u8; 8];
        r[0..4].copy_from_slice(&code.to_le_bytes());
        r[4..8].copy_from_slice(&self.stream.to_le_bytes());
        let c = self.ctl(&r, 4, timeout_us);
        dlog!("vsnd pcm cmd {code:04X} -> {c:04X}");
        c
    }

    // ------------------------------------------------------------ 시작·멈춤
    /// 스트림 시작(준비됨·멈춤에서). 준비됨이면 먼저 [`VirtioSnd::lead`] 만큼 미리 채운다(p187 3). 성공하면 true.
    pub fn start(&mut self) -> bool {
        if self.dead || self.broken {
            return false;
        }
        match self.state {
            PcmState::Started => return true,
            PcmState::Prepared => self.submit(),
            PcmState::Stopped => {}
            PcmState::Idle | PcmState::Released => return false,
        }
        let c = self.pcm_cmd(R_PCM_START, CTL_TIMEOUT_US);
        if c != S_OK {
            self.stats.ctl_fail += 1;
            return false;
        }
        self.state = PcmState::Started;
        true
    }

    /// 스트림 멈춤(PCM_STOP). 맡긴 버퍼는 장치에 남는다(다시 시작하면 이어서). 성공하면 true.
    pub fn stop(&mut self) -> bool {
        if self.dead || self.state != PcmState::Started {
            return self.state != PcmState::Started;
        }
        let c = self.pcm_cmd(R_PCM_STOP, CTL_TIMEOUT_US);
        if c != S_OK {
            self.stats.ctl_fail += 1;
            return false;
        }
        self.state = PcmState::Stopped;
        true
    }

    /// 음 끄기: 켜 두면 링 대신 0 을 넘긴다(스트림은 그대로 — 바로 조용해지는 것은 미리 넘긴 ≈27 ms 뒤).
    pub fn set_mute(&mut self, on: bool) {
        self.muted = on;
    }
    pub fn muted(&self) -> bool {
        self.muted
    }

    /// 끄기 전: 링을 비우고 스트림을 멈춘다(HDA `silence` 와 같은 뜻).
    pub fn silence(&mut self) {
        self.ring.as_mut().fill(0);
        let _ = self.stop();
    }

    /// 정상 끝내기: 멈춤 → RELEASE(장치가 남은 버퍼를 모두 돌려준 뒤 답함, p190) → 남은 완료 거두기 → 장치 리셋. 그 뒤로는 아무것도 안 한다.
    pub fn shutdown(&mut self) {
        if self.dead {
            return;
        }
        if !self.broken {
            let _ = self.stop();
            if matches!(self.state, PcmState::Prepared | PcmState::Stopped) {
                let c = self.pcm_cmd(R_PCM_RELEASE, RELEASE_TIMEOUT_US);
                if c == S_OK {
                    self.state = PcmState::Released;
                } else {
                    self.stats.ctl_fail += 1;
                }
            }
            self.reap_tx();
        }
        let _ = self.reset_device();
        self.dead = true;
    }

    /// 처음부터 다시 켠다(위치가 멈췄을 때 — 셸 `AudioOut::reopen`). 위치는 0 부터 다시.
    pub fn reopen(&mut self) -> bool {
        if self.dead {
            return false;
        }
        self.stats.reopens += 1;
        match self.bring_up() {
            Ok(()) => true,
            Err(e) => {
                dlog!("vsnd reopen failed {e:?}");
                let _ = self.reset_device();
                self.broken = true;
                false
            }
        }
    }

    /// 메모리를 돌려주려고 꺼낸다([`VirtioSnd::shutdown`] 뒤에만)
    pub fn into_parts(self) -> (R, D, B) {
        (self.common, self.mem, self.ring)
    }

    // ------------------------------------------------------------ 셸 `AudioOut` 과 같은 뜻의 함수
    /// 재생 위치 날값(바이트, 링 안) — 완료된 주기 수 × [`PERIOD_BYTES`]. 아직 거두지 않은 완료도 센다(읽기만).
    pub fn raw_pos(&self) -> u32 {
        if self.dead || self.slots == 0 {
            return 0;
        }
        let pending = u64::from(self.used_idx(TXQ).wrapping_sub(self.q[TXQ].last_used)).min(self.submitted - self.consumed);
        let p = (self.consumed + pending) % RING_PERIODS as u64;
        (p as usize * PERIOD_BYTES) as u32
    }

    /// 스트림이 돌고 장치가 멀쩡한가
    pub fn running(&self) -> bool {
        !self.dead && !self.broken && self.state == PcmState::Started
    }

    /// 디지털 출력(앰프 없음 → 2 배)? virtio-snd 는 호스트 소리로 나가므로 아니다.
    pub fn digital(&self) -> bool {
        false
    }

    /// 링(스테레오 16비트 × [`RING_FRAMES`])
    pub fn ring(&mut self) -> &mut [i16] {
        self.ring.as_mut()
    }

    /// 링 프레임 [first, first+count) 를 썼다 — 새로 쓴 소리를 곧바로 넘길 수 있게 [`VirtioSnd::service`] 를 부른다.
    pub fn flush(&mut self, _first: usize, _count: usize) {
        self.service();
    }

    /// 셸이 쓰기마다 부르는 주기 일 — [`VirtioSnd::service`].
    pub fn poll(&mut self) {
        self.service();
    }

    /// 완료된 tx·사건을 거두고, 시작 상태면 위치 + lead 까지 링 내용을 넘긴다. 0.25 초마다 장치 상태를 살핀다. 기다리지 않는다.
    pub fn service(&mut self) {
        if self.dead || self.broken {
            return;
        }
        let now = self.common.now_us();
        if now.saturating_sub(self.status_us) >= STATUS_POLL_US {
            self.status_us = now;
            let st = self.status();
            if st == 0xFF || st & (ST_NEEDS_RESET | ST_FAILED) != 0 || st & ST_DRIVER_OK == 0 {
                dlog!("vsnd device status {st:02X} -> broken");
                self.broken = true;
                return;
            }
        }
        self.reap_tx();
        self.reap_events();
        if self.state == PcmState::Started {
            self.submit();
        }
    }

    /// 장치가 돌려준 tx 슬롯을 거둔다
    fn reap_tx(&mut self) {
        let q = self.q[TXQ];
        if q.size == 0 {
            return;
        }
        for _ in 0..q.size {
            if self.used_idx(TXQ) == self.q[TXQ].last_used {
                break;
            }
            let slot = usize::from(self.q[TXQ].last_used) % q.size;
            let id = self.mem.r32(q.used_elem(slot)) as usize;
            self.q[TXQ].last_used = self.q[TXQ].last_used.wrapping_add(1);
            let s = id / 2;
            if !id.is_multiple_of(2) || s >= self.slots || self.nfree >= self.slots || self.submitted == self.consumed || self.free[..self.nfree].contains(&(s as u8)) {
                self.stats.tx_bad += 1;
                continue;
            }
            let st = self.mem.r32(TX_OFF + s * TX_STRIDE + TX_STATUS_AT);
            self.stats.latency_bytes = self.mem.r32(TX_OFF + s * TX_STRIDE + TX_STATUS_AT + 4);
            if st == S_OK {
                self.stats.tx_ok += 1;
            } else {
                self.stats.tx_err += 1;
            }
            self.free[self.nfree] = s as u8;
            self.nfree += 1;
            self.consumed += 1;
        }
    }

    /// 사건을 읽고 버퍼를 돌려준다
    fn reap_events(&mut self) {
        let q = self.q[EVTQ];
        if q.size == 0 {
            return;
        }
        let mut n = 0;
        for _ in 0..q.size {
            if self.used_idx(EVTQ) == self.q[EVTQ].last_used {
                break;
            }
            let slot = usize::from(self.q[EVTQ].last_used) % q.size;
            let id = self.mem.r32(q.used_elem(slot)) as usize;
            self.q[EVTQ].last_used = self.q[EVTQ].last_used.wrapping_add(1);
            if id >= q.size.min(EVT_BUFS) {
                continue;
            }
            let code = self.mem.r32(EVT_OFF + id * EVT_SIZE);
            let data = self.mem.r32(EVT_OFF + id * EVT_SIZE + 4);
            match code {
                EVT_PCM_XRUN => self.stats.xruns += 1,
                EVT_PCM_PERIOD_ELAPSED => self.stats.period_events += 1,
                EVT_JACK_CONNECTED | EVT_JACK_DISCONNECTED => self.stats.jack_events += 1,
                _ => {}
            }
            dlog!("vsnd event {code:04X} data={data}");
            let _ = data;
            self.mem.w32(EVT_OFF + id * EVT_SIZE, 0);
            self.push_avail(EVTQ, id as u16);
            n += 1;
        }
        if n > 0 {
            self.kick(EVTQ);
        }
    }

    /// 위치 + lead 까지 다음 주기들을 링에서 복사해 넘긴다(알림은 한 번)
    fn submit(&mut self) {
        let mut n = 0;
        let mut buf = [0u8; 4 + PERIOD_BYTES];
        buf[0..4].copy_from_slice(&self.stream.to_le_bytes());
        while self.in_flight() < self.lead && self.nfree > 0 {
            self.nfree -= 1;
            let s = usize::from(self.free[self.nfree]);
            let p = (self.submitted % RING_PERIODS as u64) as usize;
            if self.muted {
                buf[4..].fill(0);
            } else {
                let src = &self.ring.as_ref()[p * PERIOD_FRAMES * 2..(p + 1) * PERIOD_FRAMES * 2];
                for (d, v) in buf[4..].as_chunks_mut::<2>().0.iter_mut().zip(src) {
                    d.copy_from_slice(&v.to_le_bytes());
                }
            }
            let b = TX_OFF + s * TX_STRIDE;
            self.mem.write(b, &buf);
            self.mem.w32(b + TX_STATUS_AT, 0);
            self.mem.w32(b + TX_STATUS_AT + 4, 0);
            self.push_avail(TXQ, (2 * s) as u16);
            self.submitted += 1;
            n += 1;
        }
        if n > 0 {
            self.kick(TXQ);
        }
    }
}
