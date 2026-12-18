// made in Kim.T.W. 수정일 : 2026-12-19
//! 유선랜 블록(`DRV\LAN\<칩>\<칩>_v<N>.DRV`)을 `net::Nic` 으로 잇는 연결부 + "블록을 먼저 묻고, 없거나 안 되면 내장 드라이버" 고르개.
//!
//! - [`BlockNic`]: 올려 둔 블록의 함수 표([`LanApi`])를 `net::Nic` 로 — `tx`·`rx`·`link` 는 기다리지 않는다(IO 코어 걸음마다 불림).
//!   `link` 는 블록이 칩에 50 ms 마다만 묻지만 여기서도 250 ms 에 한 번만 부르도록 모아 둔다(USB 랜의 제어 전송에도 같은 규칙).
//! - [`choose`]: 같은 부팅 안에서 "블록 먼저 → 안 되면 내장" 으로 넘어가는 순서. 블록이 안 맞거나(없음)·열기·켜기에 실패하면
//!   내장 드라이버를 시작한다. 블록이 실기에서 검증될 때까지 내장 드라이버가 늘 뒤를 받친다.
//!
//! 호스트(껍데기)가 할 일 — 블록 앞뒤의 PCI 일은 코어 몫이다(`docs\드라이버 설계방안\유선랜 드라이버 블록_설계방안.md` 2장):
//! 펌웨어 드라이버 떼기·버스 마스터·인터럽트 끄기·ASPM 끄기·DMA 잡기 → [`BlockNic::start`] → 실패하면 DMA 풀기·`give_back` → 내장 드라이버.

use drvabi::lan::{LAN_BUS_PCI, LanApi, LanStats, link_unpack};
use drvabi::{CLASS_LAN, DEV_READY, DRV_MAGIC, DrvFiles, HostApi, unpack};
use net::Nic;

/// 블록을 못 쓴 까닭
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockErr {
    /// 표 머리가 맞지 않음 (표지·종류·버스·크기)
    Header,
    /// `open` 이 거절 (돌려준 번호)
    Open(i32),
    /// `start` 가 실패 (`drvabi::lan::LAN_ERR_*` 번호)
    Start(i32),
}

/// 링크 확인 간격 (ms) — IO 코어가 걸음마다 부르는 `net::Nic::link` 를 이만큼 모은다
pub const LINK_GAP_MS: u32 = 250;

/// 올린 유선랜 블록 하나를 `net::Nic` 로
pub struct BlockNic {
    api: &'static LanApi,
    mac: [u8; 6],
    now_ms: fn() -> u32,
    link_at: u32,
    link_known: bool,
    link_up: bool,
    stopped: bool,
}

/// 표 머리가 이 연결부가 아는 PCI 유선랜 v1 표인가
pub fn header_ok(api: &LanApi) -> bool {
    api.magic == DRV_MAGIC && api.class == CLASS_LAN && api.bus == LAN_BUS_PCI && api.size as usize >= core::mem::size_of::<LanApi>()
}

impl BlockNic {
    /// 블록을 열고 켠다 (부팅 때 메인 코어). 실패하면 `stop` 까지 부르고 까닭을 돌려준다(그 뒤 DMA 를 풀어도 칩이 건드리지 않음).
    /// `host`·`files` 는 프로그램 끝까지 살아 있어야 한다. `now_ms` 는 단조 증가 ms 시계.
    pub fn start(api: &'static LanApi, host: *const HostApi, files: *const DrvFiles, now_ms: fn() -> u32) -> Result<Self, BlockErr> {
        if !header_ok(api) {
            return Err(BlockErr::Header);
        }
        let r = (api.open)(host, core::ptr::null(), files);
        if r != 0 {
            return Err(BlockErr::Open(r));
        }
        let (kind, code) = unpack((api.start)());
        if kind != DEV_READY {
            (api.stop)();
            return Err(BlockErr::Start(code));
        }
        let mut mac = [0u8; 6];
        (api.mac)(mac.as_mut_ptr());
        Ok(Self { api, mac, now_ms, link_at: 0, link_known: false, link_up: false, stopped: false })
    }

    /// 블록 통계
    pub fn stats(&self) -> LanStats {
        let mut s = LanStats::default();
        (self.api.stats)(&mut s);
        s
    }

    /// 블록이 칩을 포기했나 (호스트가 내장 드라이버로 바꾸거나 끈다)
    pub fn is_dead(&self) -> bool {
        self.stats().dead != 0
    }

    /// 송수신 DMA 를 멈춘다 (끝낼 때 — 이 뒤에야 DMA 를 푼다). 두 번 불러도 된다.
    pub fn stop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            (self.api.stop)();
        }
    }
}

impl Nic for BlockNic {
    fn mac(&self) -> [u8; 6] {
        self.mac
    }

    fn link(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        let now = (self.now_ms)();
        if self.link_known && now.wrapping_sub(self.link_at) < LINK_GAP_MS {
            return self.link_up;
        }
        let (up, _, _) = link_unpack((self.api.link)());
        (self.link_at, self.link_known, self.link_up) = (now, true, up);
        up
    }

    fn tx(&mut self, frame: &[u8]) -> bool {
        !self.stopped && !frame.is_empty() && (self.api.tx)(frame.as_ptr(), frame.len()) != 0
    }

    fn rx(&mut self, buf: &mut [u8]) -> usize {
        if self.stopped || buf.is_empty() {
            return 0;
        }
        (self.api.rx)(buf.as_mut_ptr(), buf.len()).min(buf.len())
    }
}

/// 고른 쪽
pub enum Picked<N: Nic> {
    /// 유선랜 블록
    Block(BlockNic),
    /// 내장 드라이버 (블록이 없거나 안 됨)
    Builtin(N),
}

impl<N: Nic> Picked<N> {
    /// 블록을 쓰고 있나
    pub fn is_block(&self) -> bool {
        matches!(self, Picked::Block(_))
    }
}

impl<N: Nic> Nic for Picked<N> {
    fn mac(&self) -> [u8; 6] {
        match self {
            Picked::Block(b) => b.mac(),
            Picked::Builtin(n) => n.mac(),
        }
    }
    fn link(&mut self) -> bool {
        match self {
            Picked::Block(b) => b.link(),
            Picked::Builtin(n) => n.link(),
        }
    }
    fn tx(&mut self, frame: &[u8]) -> bool {
        match self {
            Picked::Block(b) => b.tx(frame),
            Picked::Builtin(n) => n.tx(frame),
        }
    }
    fn rx(&mut self, buf: &mut [u8]) -> usize {
        match self {
            Picked::Block(b) => b.rx(buf),
            Picked::Builtin(n) => n.rx(buf),
        }
    }
}

/// 블록 먼저, 안 되면 내장 드라이버.
///
/// - `ask_block`: 이 PC 의 랜카드에 맞는 블록이 올라와 있으면 `Some(켜기 결과)`, 없으면 `None`.
///   (`Some(Err(..))` 로 끝나면 호스트가 DMA 를 풀고 카드를 펌웨어에 돌려 놓은 상태여야 한다 — `ask_block` 안에서 처리)
/// - `builtin`: 내장 드라이버를 시작한다 (넘겨받기부터 다시). 못 하면 `None`.
///
/// 돌려주는 것: 고른 쪽(둘 다 안 되면 `None`)과 블록이 실패했다면 그 까닭(기록용).
pub fn choose<N: Nic>(ask_block: impl FnOnce() -> Option<Result<BlockNic, BlockErr>>, builtin: impl FnOnce() -> Option<N>) -> (Option<Picked<N>>, Option<BlockErr>) {
    match ask_block() {
        Some(Ok(b)) => (Some(Picked::Block(b)), None),
        Some(Err(e)) => (builtin().map(Picked::Builtin), Some(e)),
        None => (builtin().map(Picked::Builtin), None),
    }
}
