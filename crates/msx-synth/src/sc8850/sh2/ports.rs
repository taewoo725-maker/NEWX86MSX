// made in Kim.T.W. 수정일 : 2026-12-10
//! 핀 기능 컨트롤러와 입출력 포트 (원본 `ports.cpp`; SH7016 설명서 16·17장).
//!
//! 포트 A-F 가 한 덩어리다. 레지스터는 모두 16비트(바이트 접근은 반쪽). 포트마다 DR(출력 래치), IOR(1 = 출력), CR(핀 기능)이 있다.
//! DR 읽기는 IOR = 1 인 핀은 래치, 0 인 핀은 호스트가 알려 준 핀 수준이다. CR 은 저장만 하고 [`Ports::function`] 이 풀어 준다.
//! 포트 F 는 8비트 입력 전용(A/D 입력과 같은 핀)이라 PFDR 은 핀 수준을 읽고 쓰기를 무시한다.
//! 호스트: [`Machine::set_port_pins`] 로 핀 수준을 주고, DR·IOR 을 쓸 때마다 [`Host::port_write`] 가 새 값을 받는다.
//! ROM 이 꺼진 모드 0/1 에서는 PA14-PA10 이 버스 제어선, PB1-PB0 이 A17-A16, 포트 C 가 A15-A0, 포트 D 가 D15-D0 이다.

use super::{Host, Machine};

/// 포트 이름.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Port {
    A,
    B,
    C,
    D,
    E,
    F,
}

pub const PORT_COUNT: usize = 6;

impl Port {
    pub const ALL: [Port; PORT_COUNT] = [Port::A, Port::B, Port::C, Port::D, Port::E, Port::F];
    const fn idx(self) -> usize {
        self as usize
    }
}

/// 다중화된 핀이 나르는 신호 (표 16.1-16.3). 주소·데이터선은 하나로 뭉뚱그려 알린다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinFunction {
    None,
    Gpio,
    Reserved,
    Ck,
    Rd,
    Wrh,
    Wrl,
    Cs0,
    Cs1,
    Cs2,
    Cs3,
    Address,
    Data,
    Rdwr,
    Ras,
    Cash,
    Casl,
    Wait,
    Ah,
    Irq0,
    Irq1,
    Irq2,
    Irq3,
    Irq6,
    Irq7,
    Tclka,
    Tclkb,
    Tclkc,
    Tclkd,
    Tioc0a,
    Tioc0b,
    Tioc0c,
    Tioc0d,
    Tioc1a,
    Tioc1b,
    Tioc2a,
    Tioc2b,
    Sck0,
    Txd0,
    Rxd0,
    Sck1,
    Txd1,
    Rxd1,
    Dreq0,
    Dreq1,
    Dack0,
    Dack1,
    Drak0,
    Drak1,
}

use PinFunction as F;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Dr,
    Ior,
    Cr1,
    Cr2,
    Pfdr,
}

/// (주소, 포트, 종류): 부록 A 의 16비트 레지스터.
const REGS: [(u32, Port, Kind); 19] = [
    (0xFFFF_8382, Port::A, Kind::Dr),
    (0xFFFF_8386, Port::A, Kind::Ior),
    (0xFFFF_838C, Port::A, Kind::Cr1),
    (0xFFFF_838E, Port::A, Kind::Cr2),
    (0xFFFF_8390, Port::B, Kind::Dr),
    (0xFFFF_8392, Port::C, Kind::Dr),
    (0xFFFF_8394, Port::B, Kind::Ior),
    (0xFFFF_8396, Port::C, Kind::Ior),
    (0xFFFF_8398, Port::B, Kind::Cr1),
    (0xFFFF_839A, Port::B, Kind::Cr2),
    (0xFFFF_839C, Port::C, Kind::Cr2),
    (0xFFFF_83A2, Port::D, Kind::Dr),
    (0xFFFF_83A6, Port::D, Kind::Ior),
    (0xFFFF_83AC, Port::D, Kind::Cr2),
    (0xFFFF_83B0, Port::E, Kind::Dr),
    (0xFFFF_83B2, Port::F, Kind::Pfdr),
    (0xFFFF_83B4, Port::E, Kind::Ior),
    (0xFFFF_83B8, Port::E, Kind::Cr1),
    (0xFFFF_83BA, Port::E, Kind::Cr2),
];

/// 레지스터 주소 목록 (레지스터 영역 소유자 표를 만들 때 쓴다).
pub(crate) const fn reg_addr(i: usize) -> u32 {
    REGS[i].0
}

pub(crate) const REG_COUNT: usize = REGS.len();

fn find_reg(addr: u32) -> Option<(Port, Kind)> {
    let a = addr & !1;
    for r in REGS.iter() {
        if r.0 == a {
            return Some((r.1, r.2));
        }
    }
    None
}

const fn bus_function(f: PinFunction) -> bool {
    matches!(
        f,
        F::Rd
            | F::Wrh
            | F::Wrl
            | F::Cs0
            | F::Cs1
            | F::Cs2
            | F::Cs3
            | F::Address
            | F::Data
            | F::Rdwr
            | F::Ras
            | F::Cash
            | F::Casl
            | F::Wait
            | F::Ah
            | F::Dreq0
            | F::Dreq1
            | F::Dack0
            | F::Dack1
            | F::Drak0
            | F::Drak1
    )
}

fn pick2(reg: u16, shift: u32, f1: PinFunction, f2: PinFunction, f3: PinFunction) -> PinFunction {
    match (reg >> shift) & 3 {
        1 => f1,
        2 => f2,
        3 => f3,
        _ => F::Gpio,
    }
}

fn pick1(reg: u16, bit: u32, f: PinFunction) -> PinFunction {
    if (reg >> bit) & 1 != 0 {
        f
    } else {
        F::Gpio
    }
}

#[derive(Clone, Copy, Debug)]
struct P {
    dr: u16,
    ior: u16,
    cr1: u16,
    cr2: u16,
    pins: u16,
    pin_mask: u16,
    cr1_mask: u16,
    cr2_mask: u16,
}

impl P {
    const fn new(pin_mask: u16, cr1_mask: u16, cr2_mask: u16) -> Self {
        P { dr: 0, ior: 0, cr1: 0, cr2: 0, pins: 0xFFFF, pin_mask, cr1_mask, cr2_mask }
    }
}

/// 입출력 포트 상태 (SH7016: 포트 A-F 모두 있다).
#[derive(Clone, Copy, Debug)]
pub struct Ports {
    mode: u8,
    p: [P; PORT_COUNT],
}

impl Ports {
    pub const fn new(mode: u8) -> Self {
        let mut s = Ports {
            mode,
            p: [
                P::new(0xFFFF, 0x555F, 0xFD75), // A: PACRL1 / PACRL2
                P::new(0x03FF, 0x000F, 0xFFF5), // B: PBCR1 / PBCR2
                P::new(0xFFFF, 0, 0xFFFF),      // C: PCCR
                P::new(0xFFFF, 0, 0xFFFF),      // D: PDCRL
                P::new(0xFFFF, 0xF000, 0x55FF), // E: PECR1 / PECR2
                P::new(0x00FF, 0, 0),           // F: 입력 8핀
            ],
        };
        s.reset();
        s
    }

    /// 바깥 전원 리셋 (워치독 리셋은 건드리지 않는다).
    pub const fn reset(&mut self) {
        let mut i = 0;
        while i < PORT_COUNT {
            self.p[i].dr = 0;
            self.p[i].ior = 0;
            self.p[i].cr1 = 0;
            self.p[i].cr2 = 0;
            i += 1;
        }
        // PACRL1: PA15MD = 1 (CK 출력) 확장 모드, 단일 칩 모드는 0 (표 16.4 주 1).
        if self.mode != 3 {
            self.p[0].cr1 = 0x4000;
        }
    }

    pub const fn dr(&self, port: Port) -> u16 {
        self.p[port.idx()].dr
    }

    pub const fn ior(&self, port: Port) -> u16 {
        self.p[port.idx()].ior
    }

    pub const fn cr1(&self, port: Port) -> u16 {
        self.p[port.idx()].cr1
    }

    pub const fn cr2(&self, port: Port) -> u16 {
        self.p[port.idx()].cr2
    }

    /// 칩에 있는 핀 (비트 n = 핀 n).
    pub const fn pin_mask(&self, port: Port) -> u16 {
        self.p[port.idx()].pin_mask
    }

    /// 호스트가 주는 핀 수준.
    pub fn set_pins(&mut self, port: Port, levels: u16) {
        self.p[port.idx()].pins = levels;
    }

    fn decode(&self, port: Port, pin: u32) -> PinFunction {
        let p = &self.p[port.idx()];
        match port {
            Port::A => match pin {
                15 => pick1(p.cr1, 14, F::Ck),
                14 => pick1(p.cr1, 12, F::Rd),
                13 => pick1(p.cr1, 10, F::Wrh),
                12 => pick1(p.cr1, 8, F::Wrl),
                11 => pick1(p.cr1, 6, F::Cs1),
                10 => pick1(p.cr1, 4, F::Cs0),
                9 => pick2(p.cr1, 2, F::Tclkd, F::Irq3, F::Reserved),
                8 => pick2(p.cr1, 0, F::Tclkc, F::Irq2, F::Reserved),
                7 => pick2(p.cr2, 14, F::Tclkb, F::Cs3, F::Reserved),
                6 => pick2(p.cr2, 12, F::Tclka, F::Cs2, F::Reserved),
                5 => pick2(p.cr2, 10, F::Sck1, F::Dreq1, F::Irq1),
                4 => pick1(p.cr2, 8, F::Txd1),
                3 => pick1(p.cr2, 6, F::Rxd1),
                2 => pick2(p.cr2, 4, F::Sck0, F::Dreq0, F::Irq0),
                1 => pick1(p.cr2, 2, F::Txd0),
                _ => pick1(p.cr2, 0, F::Rxd0),
            },
            Port::B => match pin {
                9 => pick2(p.cr1, 2, F::Irq7, F::Address, F::Reserved),
                8 => pick2(p.cr1, 0, F::Irq6, F::Address, F::Wait),
                7 => pick2(p.cr2, 14, F::Reserved, F::Address, F::Reserved),
                6 => pick2(p.cr2, 12, F::Reserved, F::Address, F::Reserved),
                5 => pick2(p.cr2, 10, F::Irq3, F::Reserved, F::Rdwr),
                4 => pick2(p.cr2, 8, F::Irq2, F::Reserved, F::Cash),
                3 => pick2(p.cr2, 6, F::Irq1, F::Reserved, F::Casl),
                2 => pick2(p.cr2, 4, F::Irq0, F::Reserved, F::Ras),
                1 => pick1(p.cr2, 2, F::Address),
                _ => pick1(p.cr2, 0, F::Address),
            },
            Port::C => pick1(p.cr2, pin, F::Address),
            Port::D => pick1(p.cr2, pin, F::Data),
            Port::E => match pin {
                15 => pick2(p.cr1, 14, F::Reserved, F::Dack1, F::Reserved),
                14 => pick2(p.cr1, 12, F::Reserved, F::Dack0, F::Ah),
                7 => pick1(p.cr2, 14, F::Tioc2b),
                6 => pick1(p.cr2, 12, F::Tioc2a),
                5 => pick1(p.cr2, 10, F::Tioc1b),
                4 => pick1(p.cr2, 8, F::Tioc1a),
                3 => pick2(p.cr2, 6, F::Tioc0d, F::Drak1, F::Reserved),
                2 => pick2(p.cr2, 4, F::Tioc0c, F::Dreq1, F::Reserved),
                1 => pick2(p.cr2, 2, F::Tioc0b, F::Drak0, F::Reserved),
                0 => pick2(p.cr2, 0, F::Tioc0a, F::Dreq0, F::Reserved),
                _ => F::Gpio,
            },
            Port::F => F::Gpio,
        }
    }

    /// 핀 `pin`(0-15) 이 지금 나르는 신호 (운영 모드의 고정 배치를 반영한다).
    pub fn function(&self, port: Port, pin: u32) -> PinFunction {
        let pin = pin & 15;
        if (self.p[port.idx()].pin_mask >> pin) & 1 == 0 {
            return F::None;
        }
        // ROM 이 꺼진 확장 모드(0, 1): PFC 설정과 상관없이 바깥 버스선이 고정이다.
        if self.mode <= 1 {
            match port {
                Port::A => match pin {
                    14 => return F::Rd,
                    13 => return F::Wrh,
                    12 => return F::Wrl,
                    11 => return F::Cs1,
                    10 => return F::Cs0,
                    _ => {}
                },
                Port::B => {
                    if pin <= 1 {
                        return F::Address;
                    }
                }
                Port::C => return F::Address,
                Port::D => return F::Data,
                _ => {}
            }
        }
        let f = self.decode(port, pin);
        if self.mode == 3 && bus_function(f) {
            return F::Gpio;
        }
        f
    }

    /// 일반 입출력으로 쓰이는 핀의 마스크.
    pub fn gpio_mask(&self, port: Port) -> u16 {
        let mut m = 0u16;
        for pin in 0..16 {
            if self.function(port, pin) == F::Gpio {
                m |= 1 << pin;
            }
        }
        m
    }

    /// 칩 밖에서 보이는 수준: 일반 출력 핀은 래치, 나머지는 호스트 수준.
    pub fn pin_levels(&self, port: Port) -> u16 {
        let p = &self.p[port.idx()];
        let out = p.ior & self.gpio_mask(port);
        ((p.dr & out) | (p.pins & !out)) & p.pin_mask
    }

    fn read_dr(&self, port: Port) -> u16 {
        // IOR = 1 이면 래치, 0 이면 핀 수준 (표 17.3 등).
        let p = &self.p[port.idx()];
        ((p.dr & p.ior) | (p.pins & !p.ior)) & p.pin_mask
    }

    fn has_port(&self, port: Port) -> bool {
        self.p[port.idx()].pin_mask != 0
    }
}

impl Machine {
    /// 포트 `port` 의 핀 수준을 호스트가 알려 준다.
    pub fn set_port_pins(&mut self, port: Port, levels: u16) {
        self.ports.set_pins(port, levels);
    }

    pub(crate) fn ports_read16(&mut self, addr: u32) -> u16 {
        let Some((port, kind)) = find_reg(addr) else {
            return 0xFFFF;
        };
        if !self.ports.has_port(port) {
            return 0xFFFF;
        }
        let p = &self.ports.p[port.idx()];
        match kind {
            Kind::Dr => self.ports.read_dr(port),
            Kind::Ior => p.ior,
            Kind::Cr1 => p.cr1,
            Kind::Cr2 => p.cr2,
            Kind::Pfdr => p.pins & p.pin_mask, // 위 바이트는 예약(0), PFDR 은 아래 바이트
        }
    }

    pub(crate) fn ports_write16(&mut self, host: &mut dyn Host, addr: u32, v: u16) {
        let Some((port, kind)) = find_reg(addr) else {
            return;
        };
        if !self.ports.has_port(port) {
            return;
        }
        let p = &mut self.ports.p[port.idx()];
        match kind {
            Kind::Dr => {
                p.dr = v & p.pin_mask; // 핀 없는 비트는 항상 0 으로 쓴다
                let (dr, ior) = (p.dr, p.ior);
                host.port_write(port, dr, ior);
                self.apply_pins(host);
            }
            Kind::Ior => {
                p.ior = v & p.pin_mask;
                let (dr, ior) = (p.dr, p.ior);
                host.port_write(port, dr, ior);
                self.apply_pins(host);
            }
            Kind::Cr1 => p.cr1 = v & p.cr1_mask,
            Kind::Cr2 => p.cr2 = v & p.cr2_mask,
            Kind::Pfdr => {}
        }
    }

    pub(crate) fn ports_read8(&mut self, addr: u32) -> u8 {
        let v = self.ports_read16(addr & !1);
        if addr & 1 != 0 {
            v as u8
        } else {
            (v >> 8) as u8
        }
    }

    pub(crate) fn ports_write8(&mut self, host: &mut dyn Host, addr: u32, v: u8) {
        // 바이트 쓰기는 읽은 값(핀 수준이 섞인)이 아니라 저장된 레지스터의 반쪽을 바꾼다.
        let Some((port, kind)) = find_reg(addr) else {
            return;
        };
        if !self.ports.has_port(port) {
            return;
        }
        let p = &self.ports.p[port.idx()];
        let cur = match kind {
            Kind::Dr => p.dr,
            Kind::Ior => p.ior,
            Kind::Cr1 => p.cr1,
            Kind::Cr2 => p.cr2,
            Kind::Pfdr => return,
        };
        let nv = if addr & 1 != 0 { (cur & 0xFF00) | v as u16 } else { (cur & 0x00FF) | ((v as u16) << 8) };
        self.ports_write16(host, addr & !1, nv);
    }
}
