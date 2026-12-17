// made in Kim.T.W. 수정일 : 2026-12-08
//! xHCI 문맥(Context) — 슬롯·끝점·입력 제어 (xHCI 규격 §6.2). 32비트 칸 8개(32바이트) 단위.
//! 컨트롤러가 64바이트 문맥을 쓰면(HCCPARAMS1.CSZ) 각 문맥 뒤 32바이트는 0으로 둔다.

/// 포트 속도(PORTSC 비트 10..13 값 = 슬롯 문맥의 속도 값).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Speed {
    Full = 1,
    Low = 2,
    High = 3,
    Super = 4,
    SuperPlus = 5,
    /// PSIV 6: SuperSpeedPlus Gen1 x2 (5 Gbps x 2 레인, USB 3.2)
    SuperPlusG1x2 = 6,
    /// PSIV 7: SuperSpeedPlus Gen2 x2 (10 Gbps x 2 레인, USB 3.2)
    SuperPlusG2x2 = 7,
}

impl Speed {
    /// PORTSC 의 속도 값(PSIV)만으로(기본 표 1~7).
    pub fn from_portsc(v: u32) -> Option<Self> {
        Self::from_portsc_for(v, false)
    }

    /// 포트가 USB3 용(Supported Protocol 이 알려 줌)이면 표에 없는 값(≥ 4)도 SuperSpeed 로 본다(Haiku 와 같은 보수적 처리, 장치를 버리지 않기 위해).
    pub fn from_portsc_for(v: u32, usb3_port: bool) -> Option<Self> {
        let psiv = (v >> 10) & 0xf;
        Some(match psiv {
            1 => Self::Full,
            2 => Self::Low,
            3 => Self::High,
            4 => Self::Super,
            5 => Self::SuperPlus,
            6 => Self::SuperPlusG1x2,
            7 => Self::SuperPlusG2x2,
            n if usb3_port && n >= 4 => Self::Super,
            _ => return None,
        })
    }

    /// USB3 계열(SuperSpeed 이상)인가.
    pub fn is_super(self) -> bool {
        (self as u8) >= 4
    }

    /// 제어 끝점(EP0) 처음 최대 패킷 크기. 전속(Full)은 8·16·32·64 중 하나라 장치 서술자 앞 8바이트를 읽고 고친다.
    pub fn ep0_max_packet(self) -> u16 {
        match self {
            Self::Low | Self::Full => 8,
            Self::High => 64,
            Self::Super | Self::SuperPlus | Self::SuperPlusG1x2 | Self::SuperPlusG2x2 => 512,
        }
    }
}

/// 끝점 종류(끝점 문맥 EP Type).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum EpType {
    IsochOut = 1,
    BulkOut = 2,
    InterruptOut = 3,
    Control = 4,
    IsochIn = 5,
    BulkIn = 6,
    InterruptIn = 7,
}

/// 장치 문맥 번호(DCI): EP0 = 1, 끝점 주소 n(OUT) = 2n, n(IN) = 2n+1.
pub fn dci(ep_addr: u8) -> usize {
    let n = usize::from(ep_addr & 0x0f);
    if n == 0 {
        1
    } else {
        2 * n + usize::from(ep_addr >> 7)
    }
}

/// 입력 문맥 안에서 `index`번 문맥의 바이트 위치. 0 = 입력 제어, 1 = 슬롯, 1+DCI = 끝점.
pub fn input_offset(index: usize, ctx64: bool) -> usize {
    index * if ctx64 { 64 } else { 32 }
}

/// 장치(출력) 문맥 안에서의 위치: 0 = 슬롯, DCI = 끝점.
pub fn output_offset(dci: usize, ctx64: bool) -> usize {
    dci * if ctx64 { 64 } else { 32 }
}

/// 인터럽트 끝점의 폴링 간격 값(끝점 문맥 Interval = 125 µs × 2^값). 고속·초고속은 서술자 값 − 1,
/// 저속·전속은 서술자가 ms 단위라 8배(125 µs 단위)로 바꿔 2의 거듭제곱으로 맞춘다(3..=10).
pub fn xhci_interval(speed: Speed, b_interval: u8) -> u8 {
    let b = b_interval.max(1);
    match speed {
        Speed::High | Speed::Super | Speed::SuperPlus | Speed::SuperPlusG1x2 | Speed::SuperPlusG2x2 => (b - 1).min(15),
        Speed::Full | Speed::Low => {
            let v = u32::from(b) * 8;
            let exp = 31 - v.leading_zeros(); // floor(log2)
            (exp as u8).clamp(3, 10)
        }
    }
}

/// 등시성 끝점의 Interval 값(xHCI 1.2 §6.2.3.6 표 6-12, p.456). 전속(FS) 등시성은 2^(bInterval−1) ms 라 µ프레임으로 3 을 더해
/// (bInterval 1..=16 → 3..=18), 고속·초고속은 2^(bInterval−1) × 125 µs 라 bInterval − 1(0..=15). 저속에는 등시성이 없다(전속처럼 셈).
pub fn isoch_interval(speed: Speed, b_interval: u8) -> u8 {
    let b = b_interval.clamp(1, 16);
    match speed {
        Speed::Full | Speed::Low => b - 1 + 3,
        _ => b - 1,
    }
}

/// 등시성 끝점 문맥(§6.2.3, 표 6-8~6-11 p.450~452). `mult` = 초고속 등시성의 한 Interval 안 버스트 수 − 1(나머지 속도는 0),
/// `max_esit` = 한 ESIT 에 옮길 최대 바이트(Max ESIT Payload, §6.2.3.8 — 64 KiB 미만만: LEC 의 Hi 칸은 쓰지 않음).
/// CErr 는 등시성이라 0(재시도 없음).
pub fn endpoint_isoch(e: IsochEpCtx, dequeue: u64, avg_trb_len: u16) -> [u32; 8] {
    let mut c = endpoint(e.ty, e.max_packet, e.max_burst, e.interval, dequeue, avg_trb_len);
    c[0] |= u32::from(e.mult & 3) << 8;
    c[4] |= u32::from(e.max_esit) << 16;
    c
}

/// 등시성 끝점 문맥에 넣을 값 묶음([`endpoint_isoch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IsochEpCtx {
    pub ty: EpType,
    /// 패킷 하나의 최대 바이트(wMaxPacketSize 비트 10..0)
    pub max_packet: u16,
    /// 버스트 수 − 1 (고속은 wMaxPacketSize 비트 12..11, 초고속은 동반 서술자 bMaxBurst)
    pub max_burst: u8,
    /// 초고속 등시성의 Mult(동반 서술자 bmAttributes 비트 1..0), 나머지 0
    pub mult: u8,
    /// 끝점 문맥 Interval([`isoch_interval`])
    pub interval: u8,
    /// Max ESIT Payload = max_packet × (max_burst+1) × (mult+1)
    pub max_esit: u16,
}

/// 입력 제어 문맥: 더할 문맥(비트 0 = 슬롯, 비트 DCI = 끝점), 뺄 문맥.
pub fn input_control(add: u32, drop: u32) -> [u32; 8] {
    let mut c = [0u32; 8];
    c[0] = drop;
    c[1] = add;
    c
}

/// 슬롯 문맥. `root_port`는 1부터, `last_dci`는 이 장치에서 쓰는 가장 큰 DCI(문맥 수), `route`는 허브 경로(직결이면 0).
pub fn slot(speed: Speed, root_port: u8, last_dci: u8, route: u32) -> [u32; 8] {
    let mut c = [0u32; 8];
    c[0] = (route & 0xf_ffff) | (u32::from(speed as u8) << 20) | (u32::from(last_dci & 0x1f) << 27);
    c[1] = u32::from(root_port) << 16;
    c
}

/// 슬롯 문맥(허브·부모 정보 포함). 허브 뒤 장치는 `route`(경로 문자열)와 `parent`(부모 허브 슬롯, 부모 포트)를 넣는다 —
/// 저속·전속 장치가 **고속 허브** 뒤에 있으면 그 허브가 번역기(TT) 역할을 하므로 `parent`가 필요하다.
/// `hub`는 이 장치가 허브일 때 (포트 수, 포트마다 번역기 여부).
pub fn slot_ext(speed: Speed, root_port: u8, last_dci: u8, route: u32, parent: Option<(u8, u8)>, hub: Option<(u8, bool)>) -> [u32; 8] {
    let mut c = slot(speed, root_port, last_dci, route);
    if let Some((ports, mtt)) = hub {
        c[0] |= (1 << 26) | (u32::from(mtt) << 25);
        c[1] |= u32::from(ports) << 24;
    }
    if let Some((hub_slot, port)) = parent {
        c[2] |= u32::from(hub_slot) | (u32::from(port) << 8);
    }
    c
}

/// 끝점 문맥. `dequeue`는 그 끝점 전송 링의 시작 주소(16바이트 정렬), 처음 사이클 1.
pub fn endpoint(ty: EpType, max_packet: u16, max_burst: u8, interval: u8, dequeue: u64, avg_trb_len: u16) -> [u32; 8] {
    debug_assert_eq!(dequeue & 0xf, 0);
    let mut c = [0u32; 8];
    c[0] = u32::from(interval) << 16;
    // CErr = 3 (오류 나면 3번까지 다시), 등시성 끝점만 0
    let cerr = if matches!(ty, EpType::IsochIn | EpType::IsochOut) { 0 } else { 3 };
    c[1] = (cerr << 1) | (u32::from(ty as u8) << 3) | (u32::from(max_burst) << 8) | (u32::from(max_packet) << 16);
    let dq = dequeue | 1; // DCS(Dequeue Cycle State) = 1
    c[2] = dq as u32;
    c[3] = (dq >> 32) as u32;
    c[4] = u32::from(avg_trb_len);
    // 인터럽트 끝점은 한 간격에 받을 최대 바이트(Max ESIT Payload)를 반드시 적는다(§6.2.3.8). 0 이면 허브 뒤 전속 장치의 긴 보고가 전송 오류로 끝날 수 있다.
    if matches!(ty, EpType::InterruptIn | EpType::InterruptOut) {
        c[4] |= (u32::from(max_packet) * (u32::from(max_burst) + 1)).min(0xFFFF) << 16;
    }
    c
}

/// 출력 슬롯 문맥에서 장치 주소(USB 주소)와 슬롯 상태.
pub fn slot_address_state(dw3: u32) -> (u8, u8) {
    (dw3 as u8, (dw3 >> 27) as u8)
}

