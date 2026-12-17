// made in Kim.T.W. 수정일 : 2026-12-07
//! MIDI UART 두 가지 (9.0.23 `msx.c` 5.2.56 — `uart_cart`·`uart_rx_tick`·`sfgm_*`·`ior_mmmidi`·`iow_mmmidi`·`msx_midi_in_to`).
//!
//! - [`Ym2148`]: Yamaha SFG-01/05 의 YM2148. SFG 롬 3FF3h = IRQ 벡터, 3FF5h = 자료(쓰기 보내기·읽기 받기), 3FF6h = 명령(쓰기)/상태(읽기).
//!   명령 비트 0 TxEN 1 TxIE 2 RxEN 3 RxIE 4 오류 지움 7 내부 리셋. 상태 비트 0 TxRDY(= TxEN 을 되돌려 줌, 9.0.23 그대로) 1 RxRDY 4 넘침.
//! - [`Mc6850`]: Philips NMS-1205 Music Module 의 MC6850. 쓰기 00h 제어·01h 보내기(04h·05h 도 같음), 읽기 04h 상태·05h 받기.
//!   제어 비트 0·1 = 3 이면 마스터 리셋, 5·6 = 01 이면 보내기 IRQ, 7 받기 IRQ. 상태 비트 0 RDRF 1 TDRE 5 넘침 7 IRQ.
//!
//! 두 UART 모두: 보내기 바이트는 (바이트, 프레임 시작부터 CPU 사이클) 로 자기 큐에 쌓이고 (9.0.23 은 한 큐에 출처 꼬리표 `MIDI_T_SFG`·`MIDI_T_MM` 를
//! 시각 상위 비트에 달아 섞음 — 여기는 출처별 큐라 꼬리표가 없음) 프런트엔드가 [`Ym2148::take`]·[`Mc6850::take`] 로 가져간다. 받기는 `rx_in` 으로 넣으면
//! 1145 사이클(31250 baud 10비트) 간격으로 한 바이트씩 들어온다. 큐 크기는 9.0.23 과 같다 (보내기 1024, 받기 512 — 한 칸은 비워 둠).
//! 9.0.23 의 `msx_cart_set_uart(UART_MC6850)`·SFG 매퍼 판별은 `present` 깃발로 옮겼다 (SFG 는 카트리지 꽂힘, Music Module 은 프런트엔드가 켬).

/// 보내기 큐 크기 (9.0.23 `midi_q[1024]`)
pub const TX_Q: usize = 1024;
/// 받기 큐 크기 (9.0.23 `rx_q[512]`)
pub const RX_Q: usize = 512;
/// 받기 바이트 간격 = 보내기 한 바이트 시간 (CPU 사이클)
const BYTE_GAP: u64 = 1145;

/// 받기 큐 (원형) + 8251류 받기 자료·RxRDY·다음 바이트 시각
#[derive(Debug, Clone)]
struct Rx {
    q: [u8; RX_Q],
    r: u16,
    w: u16,
    data: u8,
    rdy: bool,
    next: u64,
}

impl Rx {
    const fn new() -> Self {
        Self { q: [0; RX_Q], r: 0, w: 0, data: 0, rdy: false, next: 0 }
    }

    /// 9.0.23 `uart_rx_tick`
    fn tick(&mut self, now: u64, en: bool) {
        if !self.rdy && en && self.r != self.w && now >= self.next {
            self.data = self.q[usize::from(self.r)];
            self.r = (self.r + 1) % RX_Q as u16;
            self.rdy = true;
            self.next = now + BYTE_GAP;
        }
    }

    fn pending(&self) -> bool {
        self.r != self.w
    }

    /// 9.0.23 `msx_midi_in_to`: 큐가 차면 거기까지
    fn push(&mut self, b: &[u8]) -> usize {
        let mut k = 0;
        while k < b.len() {
            let w = (self.w + 1) % RX_Q as u16;
            if w == self.r {
                break;
            }
            self.q[usize::from(self.w)] = b[k];
            k += 1;
            self.w = w;
        }
        k
    }

    fn clear(&mut self) {
        self.r = 0;
        self.w = 0;
        self.rdy = false;
    }
}

impl crate::state::Field for Rx {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; q, r, w, data, rdy, next);
        v.leave();
        if v.loading() {
            self.r %= RX_Q as u16;
            self.w %= RX_Q as u16;
        }
    }
}

/// 보내기 큐 (바이트, 프레임 시작부터 CPU 사이클)
#[derive(Debug, Clone)]
struct Tx {
    n: u16,
    q: [u8; TX_Q],
    t: [u32; TX_Q],
}

impl Tx {
    const fn new() -> Self {
        Self { n: 0, q: [0; TX_Q], t: [0; TX_Q] }
    }

    /// 9.0.23 `midiq_push` (가득 차면 버림 — 버린 수를 `drop` 에 셈)
    fn push(&mut self, now: u64, frame_start: u64, v: u8, drop: &mut u32) {
        let i = usize::from(self.n);
        if i < TX_Q {
            self.t[i] = now.wrapping_sub(frame_start) as u32;
            self.q[i] = v;
            self.n += 1;
        } else {
            *drop = drop.wrapping_add(1);
        }
    }

    fn take(&mut self, out: &mut [(u8, u32)]) -> usize {
        let n = usize::from(self.n);
        let k = out.len().min(n);
        for (i, o) in out[..k].iter_mut().enumerate() {
            *o = (self.q[i], self.t[i]);
        }
        self.q.copy_within(k..n, 0);
        self.t.copy_within(k..n, 0);
        self.n -= k as u16;
        k
    }
}

impl crate::state::Field for Tx {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; n, q, t);
        v.leave();
        if v.loading() {
            self.n = self.n.min(TX_Q as u16);
        }
    }
}

/// Yamaha SFG-01/05 의 YM2148 MIDI UART
#[derive(Debug, Clone)]
pub struct Ym2148 {
    /// SFG 카트리지가 꽂혀 있는가 (9.0.23 `uart_cart(UART_YM2148) >= 0`) — 아니면 `rx_in` 은 0. 저장 안 함
    pub present: bool,
    /// 진단: 가득 차서 버린 보내기 바이트, 보낸·받은 바이트 수 (9.0.23 `tx_count`·`rx_count`). 저장 안 함
    pub drop: u32,
    pub tx_count: u32,
    pub rx_count: u32,
    cmd: u8,
    /// 3FF3h 에 쓴 IRQ 벡터 (9.0.23 `intmask`). 리셋해도 그대로
    vec: u8,
    /// 넘침 오류 깃발 (9.0.23 `tflag`)
    err: bool,
    rx: Rx,
    tx: Tx,
}

impl Ym2148 {
    pub const fn new() -> Self {
        Self { present: false, drop: 0, tx_count: 0, rx_count: 0, cmd: 0, vec: 0, err: false, rx: Rx::new(), tx: Tx::new() }
    }

    /// 9.0.23 카트 리셋(`table.inc`): 명령·받기 깃발·넘침·받기 큐를 지움. 벡터와 보내기 큐는 그대로
    pub fn reset(&mut self) {
        self.cmd = 0;
        self.err = false;
        self.rx.clear();
    }

    /// 받은 바이트를 UART 로 (줄마다·포트 읽기 때)
    pub fn tick(&mut self, now: u64) {
        let was = self.rx.rdy;
        self.rx.tick(now, self.cmd & 0x04 != 0);
        if self.rx.rdy && !was {
            self.rx_count = self.rx_count.wrapping_add(1);
        }
    }

    /// 줄마다 [`Ym2148::tick`] 을 불러야 하는가 (9.0.23: 받을 바이트가 있고 RxRDY 가 비어 있음)
    pub fn needs_tick(&self) -> bool {
        self.present && self.rx.pending() && !self.rx.rdy
    }

    /// IRQ 선 (9.0.23 `sfgm_irq`): (RxIE & RxRDY) 또는 (TxIE & TxEN — 보내기는 늘 준비)
    pub fn irq(&self) -> bool {
        self.present && ((self.cmd & 0x08 != 0 && self.rx.rdy) || (self.cmd & 0x02 != 0 && self.cmd & 0x01 != 0))
    }

    /// IRQ 때 데이터 버스에 올릴 벡터 (3FF3h)
    pub fn vector(&self) -> u8 {
        self.vec
    }

    /// SFG 레지스터 읽기 (9.0.23 `sfgm_read`, 레지스터 5 = 받은 자료·6 = 상태). 호출 쪽이 읽은 뒤 IRQ 선을 맞춘다.
    pub fn read(&mut self, now: u64, reg: u8) -> u8 {
        self.tick(now);
        if reg == 5 {
            self.rx.rdy = false;
            return self.rx.data;
        }
        (self.cmd & 0x01) | if self.rx.rdy { 0x02 } else { 0 } | if self.err { 0x10 } else { 0 }
    }

    /// SFG 레지스터 쓰기 (9.0.23 `sfgm_write`, 레지스터 3 = 벡터·5 = 보내기·6 = 명령). `frame_start` = 이번 프레임 시작 시각.
    pub fn write(&mut self, now: u64, frame_start: u64, reg: u8, v: u8) {
        match reg {
            3 => self.vec = v,
            5 => {
                if self.cmd & 0x01 != 0 {
                    self.tx.push(now, frame_start, v, &mut self.drop);
                    self.tx_count = self.tx_count.wrapping_add(1);
                }
            }
            _ => {
                if v & 0x80 != 0 {
                    // 내부 리셋
                    self.cmd = 0;
                    self.rx.rdy = false;
                    self.err = false;
                } else if v & 0x10 != 0 {
                    self.err = false; // 오류 지움 (명령은 그대로)
                } else {
                    if v & 0x04 == 0 {
                        self.rx.rdy = false; // 받기 끔
                    }
                    self.cmd = v;
                }
            }
        }
    }

    /// MIDI IN 으로 바이트 넣기 — 넣은 수 (SFG 가 없으면 0, 큐가 차면 거기까지)
    pub fn rx_in(&mut self, b: &[u8]) -> usize {
        if !self.present {
            return 0;
        }
        self.rx.push(b)
    }

    /// 이번 프레임에 쌓인 보내기 바이트 수
    pub fn pending(&self) -> usize {
        usize::from(self.tx.n)
    }

    /// 보내기 큐를 `out` 에 (바이트, 프레임 시작부터 CPU 사이클) 로 옮기고 넘긴 수를 돌려 준다 — 못 넘긴 나머지는 큐에 남는다.
    pub fn take(&mut self, out: &mut [(u8, u32)]) -> usize {
        self.tx.take(out)
    }

    /// 프레임 시작: 지난 프레임 보내기 큐를 비움
    pub fn frame_start(&mut self) {
        self.tx.n = 0;
    }
}

impl Default for Ym2148 {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::state::Field for Ym2148 {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; cmd, vec, err, rx, tx);
        v.leave();
    }
}

/// Philips NMS-1205 Music Module 의 MC6850 MIDI UART
#[derive(Debug, Clone)]
pub struct Mc6850 {
    /// Music Module 이 꽂혀 있는가 (9.0.23 `rs.uart == UART_MC6850`) — 꺼져 있으면 포트가 안 보인다. [`Mc6850::set_present`] 로 바꾼다. 저장 안 함
    pub present: bool,
    /// 진단 (저장 안 함)
    pub drop: u32,
    pub tx_count: u32,
    pub rx_count: u32,
    /// 제어 레지스터 (비트 0·1 = 3 이면 마스터 리셋 상태)
    cmd: u8,
    err: bool,
    /// 보내기가 끝나는 CPU 시각 (TDRE) (9.0.23 `pit[0].edge`)
    tx_edge: u64,
    /// 마지막으로 본 CPU 시각 — `sync_irq` 가 시각을 모르므로 (저장 안 함)
    clk: u64,
    rx: Rx,
    tx: Tx,
}

impl Mc6850 {
    pub const fn new() -> Self {
        Self { present: false, drop: 0, tx_count: 0, rx_count: 0, cmd: 3, err: false, tx_edge: 0, clk: 0, rx: Rx::new(), tx: Tx::new() }
    }

    /// 9.0.23 `msx_cart_set_uart`: 켜면 마스터 리셋 상태(제어 = 3)로 시작
    pub fn set_present(&mut self, on: bool) {
        self.present = on;
        if on {
            self.cmd = 3;
        }
    }

    /// 9.0.23 카트 리셋(`table.inc`): 마스터 리셋 상태 (제어 = 3, 깃발·받기 큐 지움). 보내기 큐는 그대로
    pub fn reset(&mut self) {
        if self.present {
            self.cmd = 3;
        }
        self.err = false;
        self.rx.clear();
    }

    fn live(&self) -> bool {
        self.cmd & 3 != 3
    }

    /// 받은 바이트를 UART 로 (줄마다·포트 읽기 때)
    pub fn tick(&mut self, now: u64) {
        self.clk = now;
        let was = self.rx.rdy;
        let live = self.live();
        self.rx.tick(now, live);
        if self.rx.rdy && !was {
            self.rx_count = self.rx_count.wrapping_add(1);
        }
    }

    /// IRQ 선 (9.0.23 `mmm_irq`): (제어 비트 7 & RDRF) 또는 (제어 5·6 = 01 & TDRE). 마스터 리셋 중엔 없음. `now` = 지금 CPU 시각
    pub fn irq(&self, now: u64) -> bool {
        if !self.present || !self.live() {
            return false;
        }
        (self.cmd & 0x80 != 0 && self.rx.rdy) || (self.cmd & 0x60 == 0x20 && now >= self.tx_edge)
    }

    /// 마지막으로 본 시각의 IRQ 선 (`sync_irq` 용)
    pub fn irq_now(&self) -> bool {
        self.irq(self.clk)
    }

    /// 포트가 내 것인가 (9.0.23 `ip_mmmidi`): 00h·01h·04h·05h — 꽂혀 있을 때만
    pub fn owns(&self, p: u8) -> bool {
        self.present && (p <= 0x01 || p == 0x04 || p == 0x05)
    }

    /// 포트 읽기 (9.0.23 `ior_mmmidi`): 04h 상태·05h 받기, 00h~01h 는 내 것이 아님(`None`). 호출 쪽이 읽은 뒤 IRQ 선을 맞춘다.
    pub fn read(&mut self, now: u64, p: u8) -> Option<u8> {
        if !self.present || p < 4 {
            return None;
        }
        self.tick(now);
        if p == 5 {
            self.rx.rdy = false;
            return Some(self.rx.data);
        }
        let mut st = u8::from(self.rx.rdy) | if self.live() && now >= self.tx_edge { 0x02 } else { 0 } | if self.err { 0x20 } else { 0 };
        if self.irq(now) {
            st |= 0x80;
        }
        Some(st)
    }

    /// 포트 쓰기 (9.0.23 `iow_mmmidi`): 짝수 = 제어, 홀수 = 보내기. 처리했으면 true. `frame_start` = 이번 프레임 시작 시각.
    pub fn write(&mut self, now: u64, frame_start: u64, p: u8, v: u8) -> bool {
        if !self.present {
            return false;
        }
        self.clk = now;
        if p & 1 == 0 {
            if v & 3 == 3 {
                // 마스터 리셋
                self.rx.rdy = false;
                self.err = false;
                self.tx_edge = 0;
            } else if !self.live() {
                self.tx_edge = now; // 리셋에서 나옴: 보내기 비어 있음
            }
            self.cmd = v;
        } else if self.live() {
            // 보내기: 10비트 동안 TDRE 0 (Synthesix 검사)
            self.tx.push(now, frame_start, v, &mut self.drop);
            self.tx_count = self.tx_count.wrapping_add(1);
            self.tx_edge = now + BYTE_GAP;
        }
        true
    }

    /// MIDI IN 으로 바이트 넣기 — 넣은 수 (Music Module 이 없으면 0, 큐가 차면 거기까지)
    pub fn rx_in(&mut self, b: &[u8]) -> usize {
        if !self.present {
            return 0;
        }
        self.rx.push(b)
    }

    /// 이번 프레임에 쌓인 보내기 바이트 수
    pub fn pending(&self) -> usize {
        usize::from(self.tx.n)
    }

    /// 보내기 큐를 `out` 에 (바이트, 프레임 시작부터 CPU 사이클) 로 옮기고 넘긴 수를 돌려 준다 — 못 넘긴 나머지는 큐에 남는다.
    pub fn take(&mut self, out: &mut [(u8, u32)]) -> usize {
        self.tx.take(out)
    }

    /// 프레임 시작: 지난 프레임 보내기 큐를 비움
    pub fn frame_start(&mut self) {
        self.tx.n = 0;
    }
}

impl Default for Mc6850 {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::state::Field for Mc6850 {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; cmd, err, tx_edge, rx, tx);
        v.leave();
    }
}
