// made in Kim.T.W. 수정일 : 2026-11-26
//! MSX 표준 RS-232C 카트리지 (Philips NMS1210; 9.0.23 `msx.c` 5.2.48 의 `rs232_tick`·`rs232_irq`·`msx_rs232_in`·`rs232_read`·`rs232_write`, `cart.h` `Rs232Dev`).
//!
//! 8251 USART(80h 자료·81h 모드/명령/상태) + 상태·인터럽트 마스크(82h) + 8253 PIT(84h~87h, [`crate::pit`]). 롬 없음(BIOS 는 디스크에서 RAM 으로).
//! 상태는 그 카트리지(`Cart::rs`)가 가진다 — 9.0.23 도 카트 칸 안의 `Rs232Dev`.
//!
//! - 상대는 아직 없음(빈 단자): 보낸 바이트는 세기만 한다 (`tx_count`). 셸이 내용을 보고 싶으면 [`Rs232::take_tx`] 로 가져간다 (9.0.23 에 없는 덧붙임, 저장 안 함).
//! - 받기: [`Rs232::rx_in`] 으로 넣으면 한 바이트씩 3730 사이클(≈1.04 ms, 10비트 ÷ 9600 baud) 간격으로 8251 에 올라온다 (명령 비트 2 RxEN 일 때).
//! - 82h 읽기(낮으면 켜짐): 비트 0 CD, 1 RI, 6 타이머 2 출력, 7 CTS — 상대가 없으니 CD·RI·CTS 모두 1(꺼짐). DSR(81h 비트 7) = 0.
//! - IRQ: (마스크 비트 0 = 0 & RxRDY) 또는 (마스크 비트 3 = 0 & 타이머 깃발). 마스크 1 = 막음.
//! - 리셋(`msx_reset`)은 이 상태를 건드리지 않는다 (9.0.23 `cart_reset` 은 RS-232C 칸을 안 지움) — 꽂을 때만 0.

use crate::pit::{PitCounter, pit_edge, pit_read, pit_write};

/// 받기 큐 크기 (9.0.23 `rx_q[256]`, 한 칸은 비워 둠 → 255 바이트)
pub const RX_Q: usize = 256;
/// 보내기 바이트 모으기 크기 (셸용 덧붙임 — 가득 차면 버리되 `tx_count` 는 계속 셈)
pub const TX_Q: usize = 256;
/// 받기 바이트 간격 (CPU 사이클)
const RX_GAP: u64 = 3730;

/// RS-232C 카트리지 상태 (9.0.23 `Rs232Dev`, MIDI UART 표시 `uart` 는 SFG·Music Module 용이라 뺌)
#[derive(Debug, Clone)]
pub struct Rs232 {
    /// 8251 명령 바이트, 다음 쓰기가 명령인가(리셋 뒤 첫 바이트는 모드), 모드 바이트
    cmd: u8,
    mode_next: bool,
    mode: u8,
    /// 82h 인터럽트 마스크 (1 = 막음: 비트 0 RxRDY, 비트 3 타이머 OUT2)
    intmask: u8,
    rxrdy: bool,
    rx_data: u8,
    tflag: bool,
    /// 8253 카운터 (0·1 = 보내기·받기 시계, 2 = 타이머)
    pub pit: [PitCounter; 3],
    /// 다음 받은 바이트를 8251 에 넣을 수 있는 CPU 시각
    rx_next: u64,
    /// 보낸·받은 바이트 수 (진단)
    pub tx_count: u32,
    pub rx_count: u32,
    /// 프런트엔드가 넣는 받을 바이트 (원형 큐)
    rx_q: [u8; RX_Q],
    rx_r: u16,
    rx_w: u16,
    /// 셸용: 보낸 바이트 (저장 안 함)
    tx_q: [u8; TX_Q],
    tx_n: u16,
}

impl Rs232 {
    pub const fn new() -> Self {
        Self {
            cmd: 0,
            mode_next: false,
            mode: 0,
            intmask: 0,
            rxrdy: false,
            rx_data: 0,
            tflag: false,
            pit: [PitCounter { reload: 0, latch: 0, mode: 0, rw: 0, wlow: false, rlow: false, latched: false, armed: false, start: 0, edge: 0 }; 3],
            rx_next: 0,
            tx_count: 0,
            rx_count: 0,
            rx_q: [0; RX_Q],
            rx_r: 0,
            rx_w: 0,
            tx_q: [0; TX_Q],
            tx_n: 0,
        }
    }

    /// 줄마다·포트 접근 때: 타이머 올라감, 받은 바이트 (9.0.23 `rs232_tick`)
    pub fn tick(&mut self, now: u64) {
        if pit_edge(now, &mut self.pit[2]) {
            self.tflag = true;
        }
        if !self.rxrdy && self.rx_r != self.rx_w && self.cmd & 4 != 0 && now >= self.rx_next {
            self.rx_data = self.rx_q[usize::from(self.rx_r)];
            self.rx_r = (self.rx_r + 1) % RX_Q as u16;
            self.rxrdy = true;
            self.rx_count = self.rx_count.wrapping_add(1);
            self.rx_next = now + RX_GAP; // 10비트 ÷ 9600 baud ≈ 1.04 ms
        }
    }

    /// 줄마다 [`Rs232::tick`] 을 불러야 하는가 (타이머가 돌거나 받을 바이트가 있음)
    pub fn needs_tick(&self) -> bool {
        self.pit[2].edge != 0 || self.rx_r != self.rx_w
    }

    /// RS-232C IRQ 선 (9.0.23 `rs232_irq`)
    pub fn irq(&self) -> bool {
        (self.intmask & 1 == 0 && self.rxrdy) || (self.intmask & 8 == 0 && self.tflag)
    }

    /// 받을 바이트 넣기 — 넣은 수 (9.0.23 `msx_rs232_in`, 큐가 차면 거기까지)
    pub fn rx_in(&mut self, b: &[u8]) -> usize {
        let mut k = 0;
        while k < b.len() {
            let w = (self.rx_w + 1) % RX_Q as u16;
            if w == self.rx_r {
                break; // 가득 참
            }
            self.rx_q[usize::from(self.rx_w)] = b[k];
            k += 1;
            self.rx_w = w;
        }
        k
    }

    /// 보낸 바이트를 `out` 에 옮기고 넘긴 수를 돌려 준다 (못 넘긴 나머지는 남음)
    pub fn take_tx(&mut self, out: &mut [u8]) -> usize {
        let n = usize::from(self.tx_n);
        let k = out.len().min(n);
        out[..k].copy_from_slice(&self.tx_q[..k]);
        self.tx_q.copy_within(k..n, 0);
        self.tx_n -= k as u16;
        k
    }

    /// 아직 안 가져간 보낸 바이트 수
    pub fn tx_pending(&self) -> usize {
        usize::from(self.tx_n)
    }

    /// 받기 큐에 남은 (아직 8251 에 안 올라온) 바이트 수
    pub fn rx_pending(&self) -> usize {
        (usize::from(self.rx_w) + RX_Q - usize::from(self.rx_r)) % RX_Q
    }

    /// 포트 읽기 (9.0.23 `rs232_read`, 포트 80h~87h 의 하위 3비트). 호출 쪽이 읽은 뒤 IRQ 선을 맞춘다.
    pub fn read(&mut self, now: u64, p: u8) -> u8 {
        self.tick(now);
        match p & 7 {
            0 => {
                self.rxrdy = false;
                self.rx_data
            }
            1 => 0x05 | if self.rxrdy { 0x02 } else { 0 }, // TxRDY·TxE, RxRDY; DSR(비트 7) = 상대 없음 = 0
            2 => {
                // CD·RI·CTS 꺼짐(1), 비트 6 = 타이머 2 출력(높으면 0)
                let t = &self.pit[2];
                let out = if t.mode == 0 || t.mode == 4 { !t.armed || t.edge == 0 } else { true }; // 모드 0·4: 다 세면 높음, 모드 2·3: 거의 늘 높음
                0xBF | if out { 0 } else { 0x40 }
            }
            3 | 7 => 0xFF,
            q => pit_read(now, &mut self.pit[usize::from(q - 4)]),
        }
    }

    /// 포트 쓰기 (9.0.23 `rs232_write`). 호출 쪽이 쓴 뒤 IRQ 선을 맞춘다.
    pub fn write(&mut self, now: u64, p: u8, v: u8) {
        self.tick(now);
        match p & 7 {
            0 => {
                if self.cmd & 1 != 0 {
                    // TxEN 이면 보냄 (상대 없음)
                    self.tx_count = self.tx_count.wrapping_add(1);
                    if usize::from(self.tx_n) < TX_Q {
                        self.tx_q[usize::from(self.tx_n)] = v;
                        self.tx_n += 1;
                    }
                }
            }
            1 => {
                // 8251: 리셋 뒤 첫 바이트는 모드, 다음은 명령 (비트 6 = 내부 리셋)
                if !self.mode_next {
                    self.mode = v;
                    self.mode_next = true;
                } else if v & 0x40 != 0 {
                    self.mode_next = false;
                    self.cmd = 0;
                    self.rxrdy = false;
                } else {
                    self.cmd = v;
                    if v & 4 == 0 {
                        self.rxrdy = false;
                    }
                }
            }
            2 => {
                self.intmask = v;
                if v & 8 != 0 {
                    self.tflag = false;
                }
            }
            3 => {}
            q @ 4..=7 => pit_write(now, &mut self.pit, usize::from(q - 4), v),
            _ => {}
        }
    }
}

impl Default for Rs232 {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::state::Field for Rs232 {
    /// 상태 저장 (9.0.23 `Rs232Dev` 칸). 셸용 보내기 바이트(`tx_q`)는 저장하지 않는다.
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; cmd, mode_next, mode, intmask, rxrdy, rx_data, tflag, rx_next, tx_count, rx_count, rx_q, rx_r, rx_w);
        v.enter("pit");
        for (i, p) in self.pit.iter_mut().enumerate() {
            let mut b = [0u8; 8];
            p.st(v, crate::state::idx(i, &mut b));
        }
        v.leave();
        v.leave();
        if v.loading() {
            // 망가진 상태 파일이 큐 위치로 범위 밖을 가리키지 않게
            self.rx_r %= RX_Q as u16;
            self.rx_w %= RX_Q as u16;
            self.tx_n = 0;
        }
    }
}
