// made in Kim.T.W. 수정일 : 2026-12-04
//! xHCI TRB (Transfer Request Block, 16바이트) — xHCI 규격 1.2 §6.4.
//!
//! 공통 칸: `param`(64비트, 주소나 값) · `status`(32비트, 길이·완료 코드) · `control`(32비트, 사이클 비트·종류·플래그).

/// TRB 하나. 링 메모리에 그대로 놓이는 모양(16바이트, 16바이트 정렬).
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Trb {
    pub param: u64,
    pub status: u32,
    pub control: u32,
}

/// control 칸 비트.
pub mod ctl {
    /// 사이클 비트 — 이 TRB 가 "지금 차례"인지(주인 쪽이 돌 때마다 뒤집힘)
    pub const CYCLE: u32 = 1 << 0;
    /// 링크 TRB: 따라가면서 사이클 비트를 뒤집음(Toggle Cycle)
    pub const TOGGLE_CYCLE: u32 = 1 << 1;
    /// 짧은 패킷이면 알림(Interrupt on Short Packet)
    pub const ISP: u32 = 1 << 2;
    /// 다음 TRB 와 묶음(Chain)
    pub const CHAIN: u32 = 1 << 4;
    /// 끝나면 알림(Interrupt On Completion)
    pub const IOC: u32 = 1 << 5;
    /// param 칸에 데이터를 바로 담음(Immediate Data)
    pub const IDT: u32 = 1 << 6;
    /// 데이터 단계 방향: 장치 → 호스트
    pub const DIR_IN: u32 = 1 << 16;
    /// Isoch TRB: IOC 로 생긴 이벤트가 인터럽트를 올리지 않게(Block Event Interrupt, xHCI 1.2 표 6-34 비트 9)
    pub const BEI: u32 = 1 << 9;
    /// Isoch TRB: Frame ID 를 무시하고 되도록 빨리 일정에 넣음(Start Isoch ASAP, 표 6-34 비트 31)
    pub const SIA: u32 = 1 << 31;
}

/// TRB 종류 (control 비트 10..15).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TrbType {
    Normal = 1,
    SetupStage = 2,
    DataStage = 3,
    StatusStage = 4,
    /// 등시성 전송 TD 의 첫 TRB (xHCI 1.2 §6.4.1.3)
    Isoch = 5,
    Link = 6,
    NoOp = 8,
    EnableSlot = 9,
    DisableSlot = 10,
    AddressDevice = 11,
    ConfigureEndpoint = 12,
    EvaluateContext = 13,
    ResetEndpoint = 14,
    StopEndpoint = 15,
    SetTrDequeue = 16,
    NoOpCommand = 23,
    TransferEvent = 32,
    CommandCompletion = 33,
    PortStatusChange = 34,
}

/// 완료 코드 (status 비트 24..31, 이벤트 TRB).
pub mod code {
    pub const SUCCESS: u8 = 1;
    pub const DATA_BUFFER: u8 = 2;
    pub const BABBLE: u8 = 3;
    pub const USB_TRANSACTION: u8 = 4;
    pub const TRB_ERROR: u8 = 5;
    pub const STALL: u8 = 6;
    pub const SHORT_PACKET: u8 = 13;
    /// 등시성 OUT: 링이 비어 보낼 TD 가 없음(끝점은 Running 그대로, 도어벨을 다시 울리면 일정에 돌아옴 — xHCI 1.2 §4.10.3.1).
    /// 이벤트의 TRB 주소는 "다음에 쓸 칸"(1.0 이전 컨트롤러는 0)이라 완료된 TD 를 가리키지 않는다.
    pub const RING_UNDERRUN: u8 = 14;
    /// 등시성 IN: 링이 비어 받을 TD 가 없음(위와 같은 규칙)
    pub const RING_OVERRUN: u8 = 15;
    /// 등시성 TD 가 끝점에 잡힌 대역폭을 넘음
    pub const BANDWIDTH_OVERRUN: u8 = 18;
    /// 등시성 TD 를 제 ESIT 안에 못 보냄 — 그 TD 의 데이터는 버려지고 다음 TD 로 넘어간다(§4.10.3.2). TRB 주소 = 놓친 TD.
    pub const MISSED_SERVICE: u8 = 23;
    /// 등시성 IN TD 버퍼보다 많은 데이터가 옴
    pub const ISOCH_BUFFER_OVERRUN: u8 = 31;
    /// 명령: 슬롯·끝점 상태가 이 명령에 안 맞음(예: Halted 아닌 끝점에 Reset Endpoint)
    pub const CONTEXT_STATE: u8 = 19;
    /// 명령 링 중단 알림(Command Ring Stopped)
    pub const COMMAND_RING_STOPPED: u8 = 24;
    /// 중단된 명령의 완료(Command Aborted)
    pub const COMMAND_ABORTED: u8 = 25;
    /// Stop Endpoint 로 멈춘 전송 이벤트(26 정상, 27 길이 무효, 28 짧은 패킷)
    pub const STOPPED: u8 = 26;
    pub const STOPPED_LENGTH_INVALID: u8 = 27;
    pub const STOPPED_SHORT_PACKET: u8 = 28;

    /// 전송 이벤트가 "이 TD 는 끝났다(성공)"인가.
    pub fn is_ok(c: u8) -> bool {
        c == SUCCESS || c == SHORT_PACKET
    }

    /// Stop Endpoint 로 걷어낸 전송이 내는 완료 코드인가(오류가 아님).
    pub fn is_stopped(c: u8) -> bool {
        matches!(c, STOPPED | STOPPED_LENGTH_INVALID | STOPPED_SHORT_PACKET)
    }
}

impl Trb {
    /// 종류 값 (control 비트 10..15).
    pub fn trb_type(&self) -> u8 {
        ((self.control >> 10) & 0x3f) as u8
    }

    /// 사이클 비트.
    pub fn cycle(&self) -> bool {
        self.control & ctl::CYCLE != 0
    }

    /// 이벤트 TRB 의 완료 코드.
    pub fn completion_code(&self) -> u8 {
        (self.status >> 24) as u8
    }

    /// 전송 이벤트: 못 보낸(남은) 바이트 수 (status 비트 0..23).
    pub fn residual(&self) -> u32 {
        self.status & 0x00ff_ffff
    }

    /// 이벤트 TRB 의 슬롯 번호 (control 비트 24..31).
    pub fn slot_id(&self) -> u8 {
        (self.control >> 24) as u8
    }

    /// 전송 이벤트의 끝점 번호(Endpoint ID, control 비트 16..20).
    pub fn endpoint_id(&self) -> u8 {
        ((self.control >> 16) & 0x1f) as u8
    }

    fn with_type(t: TrbType, flags: u32) -> u32 {
        (u32::from(t as u8) << 10) | flags
    }

    /// TD Size(상태 칸 비트 21:17)를 넣는다 ([`td_size`])
    pub fn with_td_size(mut self, n: u32) -> Self {
        self.status = (self.status & !(0x1f << 17)) | ((n & 0x1f) << 17);
        self
    }

    /// 보통 전송(대용량 저장의 bulk 읽기·쓰기): 버퍼 `addr`, 길이 `len`(64 KiB 미만).
    pub fn normal(addr: u64, len: u32, flags: u32) -> Self {
        debug_assert!(len <= 0x1_ffff);
        Self { param: addr, status: len & 0x1_ffff, control: Self::with_type(TrbType::Normal, flags) }
    }

    /// 등시성 TD 하나(TRB 하나짜리): 버퍼 `addr`, 길이 `len`(64 KiB 경계를 넘지 않게 — §6.4.1), 버스트 수 `tbc`·마지막 버스트 패킷 수 `tlbpc`
    /// (§4.11.2.3, [`crate::isoch::tbc_tlbpc`]), `frame` = 시작할 1 ms 프레임 번호(0..2047) 또는 `None` = SIA(되도록 빨리).
    /// TD Size(비트 21:17)는 TRB 가 하나뿐이라 남는 패킷이 없어 0(§4.11.2.4). 표 6-32~6-34.
    pub fn isoch(addr: u64, len: u32, tbc: u8, tlbpc: u8, frame: Option<u16>, flags: u32) -> Self {
        debug_assert!(len <= 0x1_ffff);
        let sched = match frame {
            Some(f) => u32::from(f & 0x7ff) << 20,
            None => ctl::SIA,
        };
        Self {
            param: addr,
            status: len & 0x1_ffff,
            control: Self::with_type(TrbType::Isoch, flags) | (u32::from(tbc & 3) << 7) | (u32::from(tlbpc & 0xf) << 16) | sched,
        }
    }

    /// 링크: 링 끝에서 `addr`(보통 링 처음)로. `toggle`이면 사이클 비트를 뒤집는다.
    pub fn link(addr: u64, toggle: bool) -> Self {
        Self { param: addr, status: 0, control: Self::with_type(TrbType::Link, if toggle { ctl::TOGGLE_CYCLE } else { 0 }) }
    }

    /// 명령: 빈 명령(컨트롤러가 명령 링을 읽는지 확인용).
    pub fn noop_command() -> Self {
        Self { param: 0, status: 0, control: Self::with_type(TrbType::NoOpCommand, 0) }
    }

    /// 명령: 장치 칸(슬롯) 하나 받기.
    pub fn enable_slot() -> Self {
        Self { param: 0, status: 0, control: Self::with_type(TrbType::EnableSlot, 0) }
    }

    /// 명령: 슬롯 `slot` 반납(Disable Slot). 주소 주기에 실패한 슬롯은 Default 상태로 남아 새 슬롯을 막으므로 이걸로 돌려준다.
    pub fn disable_slot(slot: u8) -> Self {
        Self { param: 0, status: 0, control: Self::with_type(TrbType::DisableSlot, 0) | (u32::from(slot) << 24) }
    }

    /// 명령: 슬롯 `slot`에 주소 주기 — 입력 문맥 `input_ctx` 주소.
    pub fn address_device(input_ctx: u64, slot: u8) -> Self {
        Self { param: input_ctx, status: 0, control: Self::with_type(TrbType::AddressDevice, 0) | (u32::from(slot) << 24) }
    }

    /// 명령: 끝점 설정 — 입력 문맥 `input_ctx`, 슬롯 `slot`.
    pub fn configure_endpoint(input_ctx: u64, slot: u8) -> Self {
        Self { param: input_ctx, status: 0, control: Self::with_type(TrbType::ConfigureEndpoint, 0) | (u32::from(slot) << 24) }
    }

    /// 명령: 멈춘(Halted) 끝점 `dci` 되살리기. 데이터 토글도 0으로 돌아간다(TSP=0).
    pub fn reset_endpoint(slot: u8, dci: u8) -> Self {
        Self { param: 0, status: 0, control: Self::with_type(TrbType::ResetEndpoint, 0) | (u32::from(dci & 0x1f) << 16) | (u32::from(slot) << 24) }
    }

    /// 명령: Reset Endpoint 의 Soft Retry 형(TSP=1) — 데이터 토글·순서를 보존한 채 Halted → Stopped. 도어벨을 다시 울리면 걸린 TD 를 다시 시도한다(xHCI §4.6.8.1).
    pub fn reset_endpoint_tsp(slot: u8, dci: u8) -> Self {
        let mut t = Self::reset_endpoint(slot, dci);
        t.control |= 1 << 9;
        t
    }

    /// 명령: 돌고 있는(Running) 끝점 `dci` 를 세운다(걸려 있는 전송을 버리기 전에). 이미 멈춘 끝점이면 컨트롤러가 오류를 돌려준다.
    pub fn stop_endpoint(slot: u8, dci: u8) -> Self {
        Self { param: 0, status: 0, control: Self::with_type(TrbType::StopEndpoint, 0) | (u32::from(dci & 0x1f) << 16) | (u32::from(slot) << 24) }
    }

    /// 명령: 끝점 `dci` 의 전송 링 읽을 자리를 `ptr`(16바이트 정렬), 사이클 `cycle` 로 옮긴다(끝점이 Stopped 일 때).
    pub fn set_tr_dequeue(ptr: u64, cycle: bool, slot: u8, dci: u8) -> Self {
        Self {
            param: (ptr & !0xF) | u64::from(cycle),
            status: 0,
            control: Self::with_type(TrbType::SetTrDequeue, 0) | (u32::from(dci & 0x1f) << 16) | (u32::from(slot) << 24),
        }
    }

    /// 제어 전송 준비 단계: 8바이트 요청을 param 에 바로 담는다(IDT). `trt`: 0 데이터 없음, 2 OUT, 3 IN.
    pub fn setup_stage(request: [u8; 8], trt: u8) -> Self {
        Self {
            param: u64::from_le_bytes(request),
            status: 8,
            control: Self::with_type(TrbType::SetupStage, ctl::IDT) | (u32::from(trt & 3) << 16),
        }
    }

    /// 제어 전송 데이터 단계.
    pub fn data_stage(addr: u64, len: u32, dir_in: bool) -> Self {
        Self { param: addr, status: len & 0x1_ffff, control: Self::with_type(TrbType::DataStage, if dir_in { ctl::DIR_IN } else { 0 }) }
    }

    /// 제어 전송 상태 단계 (방향은 데이터 단계의 반대, 데이터가 없으면 IN).
    pub fn status_stage(dir_in: bool) -> Self {
        Self { param: 0, status: 0, control: Self::with_type(TrbType::StatusStage, ctl::IOC | if dir_in { ctl::DIR_IN } else { 0 }) }
    }
}

/// TD Size (xHCI 1.0 이상, §4.11.2.4): 이 TRB 까지 보낸 뒤 묶음(TD)에 남은 패킷 수. 31 에서 멈추고, 묶음의 마지막 TRB 는 0.
/// `total` = 묶음 전체 바이트, `done` = 이 TRB 까지의 바이트, `mps` = 끝점의 최대 패킷 크기
pub fn td_size(total: u32, done: u32, mps: u16, last: bool) -> u32 {
    if last || mps == 0 {
        return 0;
    }
    let m = u32::from(mps);
    total.div_ceil(m).saturating_sub(done / m).min(31)
}

