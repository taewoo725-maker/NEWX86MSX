// made in Kim.T.W. 수정일 : 2026-12-16
//! MSX-MIDI 인터페이스 (9.0.23 `msx.c` 의 `ior_midi`·`iow_midi`·`midi_tick`·`midi_irq`·`msx_midi_in`·`midi_reset`): 8251 USART(E8h 자료·E9h 명령/상태) +
//! 8253 PIT(ECh~EFh, [`crate::pit`]) + 타이머 깃발(EAh 쓰기로 지움) + MIDI IRQ.
//!
//! - 보내기: 8251 TxEN 일 때 E8h 쓰기 바이트가 (바이트, 프레임 시작부터 CPU 사이클) 로 보내기 큐에 쌓인다 (`midiq_push`). 프런트엔드가 프레임마다 [`Midi::take`] 로 가져간다.
//!   TxRDY·TxE 는 31250 baud 한 바이트(1146 클록)를 `FAST_DIV` 로 줄여(항상 8배 빠름) 셈 — 큐가 `FAST_QUEUE_LIMIT` 이상 차면 실제 속도로.
//! - 받기: [`Midi::rx_in`] 으로 넣으면 한 바이트씩 1145 사이클 간격으로 8251 에 들어온다 (RxRDY, 명령 비트 2 RxEN 일 때).
//! - IRQ: (명령 비트 1 & 타이머 깃발) 또는 (명령 비트 5 & RxRDY).
//! - 아직 없는 것: 소프트 음원·USB MIDI 장치(`real_speed` 로 대신 알림). SFG YM2148·Music Module MC6850 UART 는 [`crate::midiuart`].

use crate::pit::{PitCounter, pit_edge, pit_read, pit_write};

/// 보내기 큐 크기 (9.0.23 `midi_q[1024]`)
pub const TX_Q: usize = 1024;
/// 받기 큐 크기 (9.0.23 `midi_rx_q[512]`, 한 칸은 비워 둠)
pub const RX_Q: usize = 512;
/// 31250 baud 10비트 = 320 µs (9.0.23 `MIDI_BYTE_CLOCKS_REAL`)
const BYTE_CLOCKS_REAL: u32 = 1146;
/// 항상 8배 빠름 (9.0.23 `MIDI_FAST_DIV`)
const FAST_DIV: u32 = 8;
/// 큐가 이만큼 차면 실기 속도로 되돌려 바이트가 버려지지 않게 함 (9.0.23 `MIDI_FAST_QUEUE_LIMIT`)
const FAST_QUEUE_LIMIT: usize = 768;
/// 받기 바이트 간격 (CPU 사이클)
const RX_GAP: u64 = 1145;
/// 실기가 한 프레임에 못 보낼 바이트 수 (진단용 `msx_midi_burst_frames`)
const BURST_BYTES: usize = 52;

/// MSX-MIDI 상태. `on` = 9.0.23 `dev_on(MDEV_MIDI)`, `hw` = `MDEV_MIDI_HW`.
#[derive(Debug, Clone)]
pub struct Midi {
    /// MSX-MIDI 가 켜져 있는가 (기종에 있거나 프런트엔드 "내장 MIDI" 설정) — 꺼져 있으면 포트가 안 보인다
    pub on: bool,
    /// 기종 파일에 MSX-MIDI 가 있음 (GT) — 리셋 때 BIOS 002Eh 비트 0 을 `on` 에 맞춤
    pub hw: bool,
    /// X86 MIDI·MSX-MIDI 인터페이스팩 카트리지가 꽂혀 있음 (MIDI 창의 단자 이름용 — 소리·포트 동작에는 안 씀). 저장 안 함
    pub pack: bool,
    /// 진짜 USB MIDI 장치가 꽂혀 있으면 true — 보내기를 실제 선로 속도로 (9.0.23 `midibus_find(MDK_USB)`). 저장 안 함
    pub real_speed: bool,
    /// 8251: 명령 바이트, 다음 쓰기가 모드 바이트인가 (리셋 뒤 첫 바이트)
    cmd: u8,
    mode_next: bool,
    /// 보내기 큐 (바이트, 프레임 시작부터 T-state) 와 개수
    n: u16,
    q: [u8; TX_Q],
    t: [u32; TX_Q],
    /// 받기 큐 (원형) 와 읽기·쓰기 위치, 8251 받기 자료·RxRDY, 타이머 깃발 (DSR)
    rx_q: [u8; RX_Q],
    rx_r: u16,
    rx_w: u16,
    rx_data: u8,
    rxrdy: bool,
    tflag: bool,
    /// 8251 보내기 시간: 버퍼가 빌 때·다 내보낸 때 (CPU 사이클)
    tx_done: u64,
    tx_rdy: u64,
    /// 다음 바이트가 8251 에 들어올 수 있는 CPU 시각
    rx_next: u64,
    /// 8253 카운터 (2 = 타이머)
    pub pit: [PitCounter; 3],
    /// 진단: 가득 차서 버린 바이트, "보내기 준비 안 됨" 읽은 횟수, 한 프레임 최대 바이트, 실기 한도를 넘은 프레임 수
    pub drop: u32,
    pub busy_polls: u32,
    pub frame_max: u32,
    pub burst_frames: u32,
    /// 진단(앱 기록): 보낸 바이트, 타이머 깃발이 선 수, 깃발이 이미 서 있는데 또 올라가 놓친 틱 수, 프로그램이 깃발을 지운 수 (계속 셈, 되풀이 감김)
    pub tx_bytes: u32,
    pub t_ticks: u32,
    pub t_missed: u32,
    pub t_clears: u32,
    /// 진단(시험판 로그): 보낸 바이트의 마지막 [`TX_RING`] 개 — 자리는 `tx_bytes % TX_RING` (폭주가 시작될 때 앞뒤 바이트를 16진수로 남기려고)
    pub tx_ring: [u8; TX_RING],
}

/// 진단용 보낸 바이트 고리 크기
pub const TX_RING: usize = 1024;

impl Midi {
    pub const fn new() -> Self {
        Self {
            on: false,
            hw: false,
            pack: false,
            real_speed: false,
            cmd: 0,
            mode_next: false,
            n: 0,
            q: [0; TX_Q],
            t: [0; TX_Q],
            rx_q: [0; RX_Q],
            rx_r: 0,
            rx_w: 0,
            rx_data: 0,
            rxrdy: false,
            tflag: false,
            tx_done: 0,
            tx_rdy: 0,
            rx_next: 0,
            pit: [PitCounter { reload: 0, latch: 0, mode: 0, rw: 0, wlow: false, rlow: false, latched: false, armed: false, start: 0, edge: 0 }; 3],
            drop: 0,
            busy_polls: 0,
            frame_max: 0,
            burst_frames: 0,
            tx_bytes: 0,
            tx_ring: [0; TX_RING],
            t_ticks: 0,
            t_missed: 0,
            t_clears: 0,
        }
    }

    /// 9.0.23 `midi_reset` (보내기 큐는 그대로 — 프런트엔드가 읽는다)
    pub fn reset(&mut self) {
        self.cmd = 0;
        self.mode_next = false;
        self.rx_r = 0;
        self.rx_w = 0;
        self.rxrdy = false;
        self.tflag = false;
        self.rx_next = 0;
        self.tx_done = 0;
        self.tx_rdy = 0;
        self.pit = [PitCounter::default(); 3];
    }

    /// 줄마다·포트 접근 때: 타이머 올라감, 받은 바이트 (9.0.23 `midi_tick`)
    pub fn tick(&mut self, now: u64) {
        if pit_edge(now, &mut self.pit[2]) {
            if self.tflag {
                self.t_missed = self.t_missed.wrapping_add(1); // 지난 틱을 프로그램이 아직 안 지움 = 틱 하나 놓침
            }
            self.tflag = true;
            self.t_ticks = self.t_ticks.wrapping_add(1);
        }
        if !self.rxrdy && self.rx_r != self.rx_w && self.cmd & 4 != 0 && now >= self.rx_next {
            self.rx_data = self.rx_q[usize::from(self.rx_r)];
            self.rx_r = (self.rx_r + 1) % RX_Q as u16;
            self.rxrdy = true;
            self.rx_next = now + RX_GAP; // 10비트 ÷ 31250 baud = 320 µs
        }
    }

    /// 줄마다 [`Midi::tick`] 을 불러야 하는가 (타이머가 돌거나 받을 바이트가 있음)
    pub fn needs_tick(&self) -> bool {
        self.on && (self.pit[2].edge != 0 || self.rx_r != self.rx_w)
    }

    /// MIDI IRQ 선 (9.0.23 `midi_irq`)
    pub fn irq(&self) -> bool {
        self.on && ((self.cmd & 0x02 != 0 && self.tflag) || (self.cmd & 0x20 != 0 && self.rxrdy))
    }

    /// MIDI IN 으로 바이트 넣기 — 넣은 수 (9.0.23 `msx_midi_in`, 꺼져 있으면 0, 큐가 차면 거기까지)
    pub fn rx_in(&mut self, b: &[u8]) -> usize {
        if !self.on {
            return 0;
        }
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

    /// 이번 프레임에 쌓인 보내기 바이트 수
    pub fn pending(&self) -> usize {
        usize::from(self.n)
    }

    /// 보내기 큐를 `out` 에 (바이트, 프레임 시작부터 CPU 사이클) 로 옮기고 넘긴 수를 돌려 준다 — 못 넘긴 나머지는 큐에 남는다.
    /// 큐는 다음 프레임이 시작할 때 비워진다 (9.0.23 `msx_run_frame`: 지난 프레임 MIDI 는 프런트엔드가 이미 읽었음).
    pub fn take(&mut self, out: &mut [(u8, u32)]) -> usize {
        let k = out.len().min(usize::from(self.n));
        for (i, o) in out[..k].iter_mut().enumerate() {
            *o = (self.q[i], self.t[i]);
        }
        let n = usize::from(self.n);
        self.q.copy_within(k..n, 0);
        self.t.copy_within(k..n, 0);
        self.n -= k as u16;
        k
    }

    /// 프레임 시작: 지난 프레임 보내기 큐를 비움
    pub fn frame_start(&mut self) {
        self.n = 0;
    }

    /// 프레임 끝 직후 진단 (프런트엔드가 큐를 비우기 전)
    pub fn frame_end(&mut self) {
        let n = u32::from(self.n);
        if n > self.frame_max {
            self.frame_max = n;
        }
        if usize::from(self.n) > BURST_BYTES {
            self.burst_frames += 1;
        }
    }

    /// 한 바이트를 보내는 데 걸리는 클록 (9.0.23 `midi_byte_clocks`)
    fn byte_clocks(&self) -> u32 {
        if usize::from(self.n) >= FAST_QUEUE_LIMIT || self.real_speed {
            BYTE_CLOCKS_REAL
        } else {
            BYTE_CLOCKS_REAL / FAST_DIV
        }
    }

    /// 포트 읽기 (9.0.23 `ior_midi`): 내 것이 아니면 `None`. 호출 쪽이 읽은 뒤 IRQ 선을 맞춘다.
    pub fn read(&mut self, now: u64, p: u8) -> Option<u8> {
        match p {
            0xE8 => {
                self.tick(now); // 받은 자료
                self.rxrdy = false;
                Some(self.rx_data)
            }
            0xE9 => {
                self.tick(now);
                // TxRDY(비트 0) 는 버퍼가 비었을 때, TxE(비트 2) 는 다 내보냈을 때
                let rdy = now >= self.tx_rdy || self.tx_rdy > now + 4096;
                let emp = now >= self.tx_done || self.tx_done > now + 8192;
                if !rdy {
                    self.busy_polls = self.busy_polls.wrapping_add(1);
                }
                // TxRDY TxE, RxRDY, DSR = 타이머 깃발
                Some(u8::from(rdy) | if emp { 0x04 } else { 0 } | if self.rxrdy { 0x02 } else { 0 } | if self.tflag { 0x80 } else { 0 })
            }
            0xEC..=0xEE => Some(pit_read(now, &mut self.pit[usize::from(p - 0xEC)])), // 8253 카운터
            _ => None,
        }
    }

    /// 포트 쓰기 (9.0.23 `iow_midi`): 처리했으면 true. `frame_start` = 이번 프레임 시작 시각.
    pub fn write(&mut self, now: u64, frame_start: u64, p: u8, v: u8) -> bool {
        match p {
            0xE8 => {
                // MSX-MIDI 보내기 (TxEN 일 때)
                if self.cmd & 1 != 0 {
                    if usize::from(self.n) >= TX_Q {
                        self.drop = self.drop.wrapping_add(1);
                    } else {
                        // 한 바이트 = byte_clocks() 클록, 한 바이트는 버퍼에 쌓임
                        let sd = if self.tx_done > now + 8192 { now } else { self.tx_done };
                        let bc = u64::from(self.byte_clocks());
                        if now >= sd {
                            self.tx_rdy = now;
                            self.tx_done = now + bc;
                        } else {
                            self.tx_rdy = sd;
                            self.tx_done = sd + bc;
                        }
                        let i = usize::from(self.n);
                        self.t[i] = now.saturating_sub(frame_start) as u32;
                        self.q[i] = v;
                        self.n += 1;
                        self.tx_ring[self.tx_bytes as usize % TX_RING] = v;
                        self.tx_bytes = self.tx_bytes.wrapping_add(1);
                    }
                }
                true
            }
            0xE9 => {
                // 8251: 리셋 뒤 첫 바이트는 모드, 그다음은 명령 (비트 6 = 내부 리셋)
                if !self.mode_next {
                    self.mode_next = true;
                    return true;
                }
                if v & 0x40 != 0 {
                    self.mode_next = false;
                    self.cmd = 0;
                    self.rxrdy = false;
                    return true;
                }
                self.cmd = v;
                if v & 4 == 0 {
                    self.rxrdy = false; // 받기 끔
                }
                true
            }
            0xEA => {
                self.t_clears = self.t_clears.wrapping_add(1);
                self.tflag = false; // 타이머 IRQ 깃발 지움
                true
            }
            0xEC..=0xEF => {
                self.tick(now);
                pit_write(now, &mut self.pit, usize::from(p - 0xEC), v); // 8253
                true
            }
            _ => false,
        }
    }
}

impl Default for Midi {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::state::Field for Midi {
    /// 상태 저장 (9.0.23 `msxstate.c` 의 midi_* 칸 + pit). `on`·`hw`·`real_speed`·진단 수는 저장하지 않는다 (설정·바깥 사정).
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; cmd, mode_next, n, q, t, rx_q, rx_r, rx_w, rx_data, rxrdy, tflag, tx_done, tx_rdy, rx_next);
        v.enter("pit");
        for (i, p) in self.pit.iter_mut().enumerate() {
            let mut b = [0u8; 8];
            p.st(v, crate::state::idx(i, &mut b));
        }
        v.leave();
        v.leave();
        if v.loading() {
            // 망가진 상태 파일이 큐 위치로 범위 밖을 가리키지 않게
            self.n = self.n.min(TX_Q as u16);
            self.rx_r %= RX_Q as u16;
            self.rx_w %= RX_Q as u16;
        }
    }
}
