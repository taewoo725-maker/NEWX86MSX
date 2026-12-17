// made in Kim.T.W. 수정일 : 2026-12-04
//! xHCI 링 — 사이클 비트 규약 (xHCI 규격 §4.9).
//!
//! - **보내는 링**([`ProducerRing`], 명령 링·전송 링): 우리가 채우고 컨트롤러가 읽는다. 마지막 칸은 처음으로 돌아가는
//!   링크 TRB(사이클 뒤집기). TRB 를 쓸 때 **사이클 비트를 맨 마지막에** 써야 컨트롤러가 반쯤 쓴 TRB 를 읽지 않는다
//!   (실제 메모리에서는 HAL 이 "나머지 칸 쓰기 → 쓰기 장벽 → control 칸 쓰기" 순서로 한다. 여기서는 [`ProducerRing::push`]가
//!   돌려주는 칸 번호와 값으로 그 순서를 지키게 한다).
//! - **받는 링**([`EventRing`]): 컨트롤러가 채우고 우리가 읽는다. 사이클 비트가 "지금 차례 값"과 같으면 새 이벤트.
//! - 링이 가득 찼는지는 컨트롤러가 어디까지 읽었는지(완료 이벤트로 알게 됨)로 판단한다([`ProducerRing::retire_to`]).

use crate::trb::{Trb, ctl};
use core::sync::atomic::{Ordering, compiler_fence};

/// 링 메모리 읽기. PC 시험에서는 보통 조각(`&[Trb]`), 실제로는 HAL 의 DMA 메모리(volatile 읽기)가 구현한다.
///
/// 장치가 DMA 로 바꾸는 메모리를 보통 참조로 읽으면 컴파일러가 값을 한 번만 읽고 재사용할 수 있다(폴링이 영원히
/// 안 끝남, 그리고 Rust 규칙상 정의되지 않은 동작). 그래서 링은 이 특성으로만 메모리를 만진다.
pub trait TrbRead {
    fn len(&self) -> usize;
    fn read(&self, i: usize) -> Trb;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// 링 메모리 쓰기. **control 칸(사이클 비트)은 늘 따로, 나머지 칸 뒤에** 쓴다 — 컨트롤러가 사이클 비트만 새것이고
/// 주소는 옛것인 반쯤 쓴 TRB 를 읽지 않게(구현은 두 쓰기 사이의 순서를 지켜야 한다: x86 는 저장 순서가 유지되므로
/// 컴파일러 울타리면 충분).
pub trait TrbWrite: TrbRead {
    fn write_param_status(&mut self, i: usize, param: u64, status: u32);
    fn write_control(&mut self, i: usize, control: u32);
}

impl TrbRead for &[Trb] {
    fn len(&self) -> usize {
        <[Trb]>::len(self)
    }
    fn read(&self, i: usize) -> Trb {
        self[i]
    }
}

impl TrbRead for &mut [Trb] {
    fn len(&self) -> usize {
        <[Trb]>::len(self)
    }
    fn read(&self, i: usize) -> Trb {
        self[i]
    }
}

impl TrbWrite for &mut [Trb] {
    fn write_param_status(&mut self, i: usize, param: u64, status: u32) {
        self[i].param = param;
        self[i].status = status;
    }
    fn write_control(&mut self, i: usize, control: u32) {
        self[i].control = control;
    }
}

/// TRB 하나를 "나머지 칸 → 울타리 → control" 순서로 쓴다.
fn write_trb<M: TrbWrite>(m: &mut M, i: usize, t: Trb) {
    m.write_param_status(i, t.param, t.status);
    compiler_fence(Ordering::SeqCst);
    m.write_control(i, t.control);
}

/// 링 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingError {
    /// 빈 칸이 없다(컨트롤러가 아직 못 읽음) — 기다렸다 다시
    Full,
    /// 링이 너무 작다(링크 칸 포함 최소 2칸)
    TooSmall,
    /// 이 링에 속하지 않는 주소
    BadAddress,
}

/// 우리가 채우는 링. `mem`은 링 메모리(마지막 칸은 링크 TRB 자리), `base`는 그 메모리의 장치 주소(DMA 주소).
pub struct ProducerRing<M: TrbWrite> {
    mem: M,
    base: u64,
    /// 다음에 쓸 칸
    enqueue: usize,
    /// 지금 차례 사이클 값
    cycle: bool,
    /// 컨트롤러가 아직 안 읽은(끝나지 않은) 칸 수
    in_flight: usize,
}

impl<M: TrbWrite> ProducerRing<M> {
    /// 링을 비우고 시작한다: 모든 칸을 0(사이클 0)으로, 마지막 칸은 처음으로 가는 링크(뒤집기). 처음 사이클 값은 1.
    pub fn new(mut mem: M, base: u64) -> Result<Self, RingError> {
        let n = mem.len();
        if n < 2 {
            return Err(RingError::TooSmall);
        }
        for i in 0..n - 1 {
            write_trb(&mut mem, i, Trb::default());
        }
        write_trb(&mut mem, n - 1, Trb::link(base, true)); // 사이클 0 = 아직 컨트롤러 차례 아님
        Ok(Self { mem, base, enqueue: 0, cycle: true, in_flight: 0 })
    }

    /// 링을 통째로 처음 상태로 되돌린다(`new` 와 같음). 컨트롤러가 이 링을 읽고 있지 않을 때만 — 명령 링을 Command Abort 로 세운 뒤
    /// 새 CRCR(`start()`)을 써 주기 전에 부른다.
    pub fn reset(&mut self) {
        let n = self.mem.len();
        for i in 0..n - 1 {
            write_trb(&mut self.mem, i, Trb::default());
        }
        write_trb(&mut self.mem, n - 1, Trb::link(self.base, true));
        self.enqueue = 0;
        self.cycle = true;
        self.in_flight = 0;
    }

    /// 링 시작 주소와 처음 사이클 값 — 컨트롤러에 알려 줄 값(명령 링 CRCR, 끝점 문맥의 TR Dequeue Pointer).
    pub fn start(&self) -> (u64, bool) {
        (self.base, true)
    }

    /// 쓸 수 있는 칸 수(링크 칸 제외).
    pub fn free(&self) -> usize {
        self.mem.len() - 1 - self.in_flight
    }

    fn addr_of(&self, i: usize) -> u64 {
        self.base + (i as u64) * 16
    }

    /// TRB 하나를 넣는다. 사이클 비트는 여기서 정한다(넘겨준 값의 비트 0은 무시).
    /// 돌려주는 값: 그 TRB 의 장치 주소(완료 이벤트가 이 주소를 가리킨다).
    pub fn push(&mut self, mut t: Trb) -> Result<u64, RingError> {
        if self.free() == 0 {
            return Err(RingError::Full);
        }
        t.control = (t.control & !ctl::CYCLE) | u32::from(self.cycle);
        let i = self.enqueue;
        write_trb(&mut self.mem, i, t);
        self.in_flight += 1;
        let addr = self.addr_of(i);
        self.enqueue += 1;
        let last = self.mem.len() - 1;
        if self.enqueue == last {
            // 링크 칸을 "지금 차례"로 넘겨 컨트롤러가 처음으로 돌아가게 하고, 사이클을 뒤집는다.
            let link = self.mem.read(last);
            compiler_fence(Ordering::SeqCst);
            // 묶음(TD)이 링 끝에 걸치면(방금 넣은 TRB 에 Chain) 링크 TRB 에도 Chain 이 있어야 한다(xHCI §4.11.5.1·§6.4.4.1).
            // 없으면 컨트롤러는 TD 가 링크에서 끝난 것으로 보고, 나머지를 다른 TD 로 다뤄 전송이 어긋난다. 걸치지 않으면 지운다
            let chain = t.control & ctl::CHAIN;
            self.mem.write_control(last, (link.control & !(ctl::CYCLE | ctl::CHAIN)) | chain | u32::from(self.cycle));
            self.enqueue = 0;
            self.cycle = !self.cycle;
        }
        Ok(addr)
    }

    /// 컨트롤러가 주소 `addr`의 TRB 까지 끝냈다(완료 이벤트로 앎) → 그 칸까지를 다시 쓸 수 있게 한다.
    /// 끝난 칸 수를 돌려준다.
    pub fn retire_to(&mut self, addr: u64) -> Result<usize, RingError> {
        let last = self.mem.len() - 1;
        if addr < self.base || addr >= self.addr_of(last) || !(addr - self.base).is_multiple_of(16) {
            return Err(RingError::BadAddress);
        }
        let done_idx = ((addr - self.base) / 16) as usize;
        // 아직 안 끝난 칸들 중 가장 오래된 칸 = enqueue 에서 in_flight 만큼 뒤 (링크 칸은 세지 않음)
        let oldest = (self.enqueue + last - self.in_flight) % last;
        let n = (done_idx + last - oldest) % last + 1;
        if n > self.in_flight {
            return Err(RingError::BadAddress);
        }
        self.in_flight -= n;
        Ok(n)
    }

    /// 다음에 쓸 칸의 장치 주소와 그 사이클 값 — 끝점 복구 때 컨트롤러가 읽을 자리로 다시 지정해 준다.
    pub fn enqueue_state(&self) -> (u64, bool) {
        (self.addr_of(self.enqueue), self.cycle)
    }

    /// 걸려 있던 요청을 전부 버린 것으로 한다(컨트롤러 읽을 자리를 `enqueue_state` 로 옮긴 뒤에 부른다).
    pub fn discard_in_flight(&mut self) {
        self.in_flight = 0;
    }

    /// 아직 컨트롤러가 끝내지 않은 칸 수.
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// 링 메모리(시험·진단).
    pub fn mem(&self) -> &M {
        &self.mem
    }
    /// 링을 끝내고 메모리를 돌려받는다(버퍼를 풀 때).
    pub fn into_mem(self) -> M {
        self.mem
    }
}

/// 컨트롤러가 채우는 이벤트 링(조각 하나짜리). `base`는 장치 주소.
pub struct EventRing<M: TrbRead> {
    mem: M,
    base: u64,
    dequeue: usize,
    cycle: bool,
}

impl<M: TrbRead> EventRing<M> {
    /// 처음 사이클 값은 1(컨트롤러가 처음 채울 때 1로 씀). 링 메모리는 미리 0으로 비워 두어야 한다.
    pub fn new(mem: M, base: u64) -> Self {
        Self { mem, base, dequeue: 0, cycle: true }
    }

    /// 새 이벤트가 있으면 하나 꺼낸다. (사이클 비트를 먼저 보고, 맞으면 TRB 전체를 다시 읽는다.)
    pub fn pop(&mut self) -> Option<Trb> {
        if self.mem.read(self.dequeue).cycle() != self.cycle {
            return None;
        }
        compiler_fence(Ordering::SeqCst);
        let t = self.mem.read(self.dequeue);
        self.dequeue += 1;
        if self.dequeue == self.mem.len() {
            self.dequeue = 0;
            self.cycle = !self.cycle;
        }
        Some(t)
    }

    /// 다음에 읽을 자리의 장치 주소 — 다 읽은 뒤 컨트롤러에 알려 줄 값(ERDP).
    pub fn dequeue_addr(&self) -> u64 {
        self.base + (self.dequeue as u64) * 16
    }
    /// 링을 끝내고 메모리를 돌려받는다.
    pub fn into_mem(self) -> M {
        self.mem
    }
}

