// made in Kim.T.W. 수정일 : 2026-12-10
//! Hitachi H8/500 계열 CPU 와 온칩 주변장치 — gearmulator `cpu/h8500` 이식 (Roland SC-88 의 메인 CPU).
//!
//! 원본: gearmulator (GPL-3.0) `source/cpu/h8500/` 의 cpu · exec · decode · timing · intc · frt · tmr · wdt · sci · adc · dtc ·
//! ports · pwm · h8532_regs · h8570_regs · isp_regs 와 `common/` 의 slice·sched·iomux.
//! 같은 동작(상태 수·인터럽트 차례·타이머 시각)을 그대로 지키되, 아래 점이 다르다.
//!
//! - `no_std`, 힙 없음. 모두 고정 배열이다. 객체가 크므로(약 1.7 MiB) 호출하는 쪽이 한 번만 잡아 두고,
//!   [`H8500::new`] 는 `const fn` 이며 이미 잡은 자리에서는 [`H8500::init`] 으로 되돌린다.
//! - 칩 바깥 메모리(ROM·RAM·장치)는 [`Host`] 가 맡는다. 이 객체는 메모리를 갖지 않는다.
//!   128바이트 칸마다 "버스 종류·대기 상태·종류(메모리/장치/없음)"만 적어 두고, 시간 계산에 쓴다.
//! - 원본의 스레디드 코드(함수 포인터 칸) 대신, 주소별로 해독 결과를 담은 칸(`Cell`)을 값으로 둔다(직접 대응 캐시).
//! - 원본의 스케줄러·콜백(`std::function`) 대신 작은 고정 사건 표를 두고 [`H8500::run`] 이 시각이 되면 직접 처리한다.
//!   보드가 쓰는 사건은 [`H8500::schedule_host_event`] 로 올리고 [`Host::on_event`] 로 받는다.
//! - 직렬 송신·포트·A/D 표본은 콜백 대신 [`Host`] 메서드다. 장치가 버스 접근 중에 바꾼 핀은 [`Host::take_pins`] 로 돌려준다.
//! - 해독기는 원본과 같다. JIT 같은 호스트 전용 꾀는 없다(원본에도 순수 인터프리터 길만 있다).
//!
//! 시간은 "상태"(발진 2주기) 단위다. SC-88 은 H8/510 최대 모드 4 (16비트 바깥 버스, 24비트 주소).

pub mod adc;
pub mod cpu;
pub mod decode;
pub mod dtc;
pub mod exec;
pub mod frt;
pub mod intc;
pub mod isp;
pub mod p570;
pub mod p532;
pub mod ports;
pub mod pwm;
pub mod regs;
pub mod sci;
pub mod timing;
pub mod tmr;
pub mod wdt;

pub use adc::Adc;
pub use cpu::{CpuState, Regs};
pub use exec::Cell;
pub use frt::Frt;
pub use intc::{irq, Intc, IntcLayout, IrqSrcInfo};
pub use isp::IspRegs;
pub use p532::{Pwm532, SysRegs532};
pub use p570::{Ports570, SysRegs570};
pub use ports::{Ports, SysRegs};
pub use pwm::Pwm;
pub use sci::Sci;
pub use timing::BusClass;
pub use tmr::Tmr;
pub use wdt::Wdt;

use cpu::{Events, EV_HOST0, HOST_SLOTS};

/// 칩 종류.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChipModel {
    /// H8/510 (SC-88 이 쓴다)
    H8_510,
    /// H8/570
    H8_570,
    /// H8/532
    H8_532,
}

/// 칩 설정 (원본 `ChipConfig`).
#[derive(Clone, Copy, Debug)]
pub struct ChipConfig {
    pub model: ChipModel,
    /// MD2-MD0 핀이 정하는 동작 방식.
    pub mode: u8,
    /// 온칩 ROM (크기 0 이면 없음). 내용은 호스트가 둔다.
    pub rom_base: u32,
    pub rom_size: u32,
    /// 온칩 RAM (크기 0 이면 없음). 내용은 호스트가 둔다.
    pub ram_base: u32,
    pub ram_size: u32,
    /// 온칩 레지스터 영역 (0 쪽 페이지). 여기서 명령을 가져오면 주소 오류.
    pub regfield_base: u32,
    pub regfield_size: u32,
    pub noexec_base: u32,
    pub noexec_size: u32,
    /// 이 방식에서 바깥 버스가 16비트인가.
    pub external_bus_16bit: bool,
    /// 최대 모드 주소선 수 (H8/510 24, H8/570·H8/532 20).
    pub max_mode_addr_bits: u8,
}

impl ChipConfig {
    /// 최대 모드(페이지 레지스터가 있는 24/20비트 주소)인가.
    pub const fn max_mode(&self) -> bool {
        match self.model {
            ChipModel::H8_510 => self.mode == 3 || self.mode == 4,
            ChipModel::H8_570 => self.mode == 3 || self.mode == 5 || self.mode == 6,
            ChipModel::H8_532 => self.mode == 3 || self.mode == 4,
        }
    }
    /// 쓰는 주소선 수.
    pub const fn address_bits(&self) -> u32 {
        if self.max_mode() {
            self.max_mode_addr_bits as u32
        } else {
            16
        }
    }
    /// 주소 마스크.
    pub const fn addr_mask(&self) -> u32 {
        (1u32 << self.address_bits()) - 1
    }
}

/// 칩 설정을 만든다.
pub const fn make_chip_config(model: ChipModel, mode: u8) -> ChipConfig {
    let mut c = ChipConfig {
        model,
        mode,
        rom_base: 0,
        rom_size: 0,
        ram_base: 0,
        ram_size: 0,
        regfield_base: 0xFE80,
        regfield_size: 0x180,
        noexec_base: 0xFE80,
        noexec_size: 0x180,
        external_bus_16bit: true,
        max_mode_addr_bits: 24,
    };
    match model {
        ChipModel::H8_510 => {
            c.external_bus_16bit = mode == 2 || mode == 4;
        }
        ChipModel::H8_570 => {
            c.ram_base = 0xF680;
            c.ram_size = 0x0800;
            c.regfield_size = 0x100;
            c.noexec_size = 0x100;
            c.external_bus_16bit = mode == 1 || mode == 3 || mode == 5;
            c.max_mode_addr_bits = 20;
        }
        ChipModel::H8_532 => {
            c.rom_size = 0x8000;
            c.ram_base = 0xFB80;
            c.ram_size = 0x0400;
            c.regfield_base = 0xFF80;
            c.regfield_size = 0x80;
            c.noexec_base = 0xFF80;
            c.noexec_size = 0x80;
            c.external_bus_16bit = false;
            c.max_mode_addr_bits = 20;
        }
    }
    c
}

/// 장치가 CPU 쪽 핀·상태를 바꾼 것 ([`Host::take_pins`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pins {
    /// 바깥 인터럽트 핀 IRQ0-3: `Some((먼저 놓음, 눌림))`. 먼저 놓음이 참이면 놓았다가 `눌림` 값으로 만든다 (모서리 다시 만들기).
    /// `눌림` 참 = 핀이 낮음(요청).
    pub irq: [Option<(bool, bool)>; 4],
    /// NMI 핀 수준 (참 = 높음).
    pub nmi: Option<bool>,
    /// 인터럽트 컨트롤러를 거치지 않고 CPU 에 직접 주는 요청 `(수준, 벡터)` (시험·특수 보드용).
    pub cpu_irq: Option<(u8, u8)>,
    /// `[주소, 길이)` 의 해독 캐시를 버린다 (코드가 담긴 메모리를 장치가 바꿨을 때).
    pub invalidate: Option<(u32, u32)>,
    /// 해독 캐시 전체를 버린다.
    pub invalidate_all: bool,
}

impl Pins {
    /// 바뀐 것 없음.
    pub const NONE: Self = Self { irq: [None; 4], nmi: None, cpu_irq: None, invalidate: None, invalidate_all: false };
}

/// 칩 바깥(메모리·장치)과 보드를 부르는 쪽. 보드가 구현한다.
///
/// 주소는 페이지 포함 24비트(최대 모드) 또는 16비트(최소 모드). 16비트 접근은 짝수 주소, 큰 쪽(big-endian) 먼저.
pub trait Host {
    /// 바깥 버스 읽기.
    fn read8(&mut self, addr: u32) -> u8;
    /// 바깥 버스 쓰기.
    fn write8(&mut self, addr: u32, v: u8);
    /// 16비트 읽기 (기본은 바이트 둘).
    fn read16(&mut self, addr: u32) -> u16 {
        let hi = self.read8(addr) as u16;
        let lo = self.read8(addr.wrapping_add(1)) as u16;
        (hi << 8) | lo
    }
    /// 16비트 쓰기 (기본은 바이트 둘).
    fn write16(&mut self, addr: u32, v: u16) {
        self.write8(addr, (v >> 8) as u8);
        self.write8(addr.wrapping_add(1), v as u8);
    }
    /// 온칩 레지스터 영역에서 어떤 주변장치도 맡지 않은 주소 읽기 (보드의 RAM 꼬리 등). 기본은 0xFF.
    fn reg_read8(&mut self, _addr: u16) -> u8 {
        0xFF
    }
    /// 위의 쓰기. 기본은 무시.
    fn reg_write8(&mut self, _addr: u16, _v: u8) {}
    /// 직렬 송신기(`ch` 0/1)가 한 바이트를 다 내보냈다. `at` 은 그 프레임이 끝난 상태 시각.
    fn serial_tx(&mut self, _ch: u8, _byte: u8, _at: u64) {}
    /// 직렬 수신기에 프레임이 하나 들어왔다 (H8/570 의 ISP 가 RXD 를 본다).
    fn serial_rx_done(&mut self, _ch: u8) {}
    /// 포트 데이터 레지스터(`port` 1..=9) 읽기: 포트 모델이 계산한 값 `value` 를 보드가 바꿀 수 있다.
    fn port_read(&mut self, _port: u8, value: u8) -> u8 {
        value
    }
    /// 포트 쓰기가 끝났다. `Some(수준)` 을 돌려주면 그 포트의 핀 수준을 바꾼다 (래치를 핀에 되비추기).
    fn port_write(&mut self, _port: u8, _dr: u8, _ddr: u8) -> Option<u8> {
        None
    }
    /// A/D 변환이 끝날 때 채널의 아날로그 값(10비트). `None` 이면 `set_adc_input` 으로 둔 값을 쓴다.
    fn adc_sample(&mut self, _ch: u8) -> Option<u16> {
        None
    }
    /// 장치 칸에 닿기 직전, 지금의 상태 시각을 알려 준다 (장치가 시간을 잴 때). 기본은 무시.
    fn device_time(&mut self, _now: u64) {}
    /// [`H8500::schedule_host_event`] 로 올린 사건의 시각이 되었다. `when` 은 올린 시각, `now` 는 실제 처리 시각.
    fn on_event(&mut self, _slot: u8, _when: u64, _now: u64) {}
    /// TRAPA 를 실행하기 직전. `false` 를 돌려주면 그 명령은 없던 일이 된다.
    fn trapa(&mut self, _vector: u8) -> bool {
        true
    }
    /// 바깥 접근·사건 직후, 장치가 바꾼 핀이 있으면 돌려준다 (한 번 가져가면 비운다).
    fn take_pins(&mut self) -> Pins {
        Pins::NONE
    }
    /// (H8/570) PWM 의 OCR0/OCR2 일치가 ISP 연결 깃발을 세운다.
    fn pwm_route(&mut self, _n: u8) {}
    /// (H8/570) CPU 가 ISP 인터럽트 깃발 `n` 을 0 으로 썼다.
    fn isp_isf_clear(&mut self, _n: u8) {}
    /// (H8/570) ICSR.IRST 가 바뀌었다 (참 = ISP 가 리셋에 잡혀 있음).
    fn isp_reset(&mut self, _held: bool) {}
}

/// 칸 속성: 아래 2비트가 버스 종류, 다음 2비트가 칸 종류, 비트4 실행 금지, 비트5 해독된 코드가 있는 칸, 위 2비트 대기 상태.
pub(crate) const A_KIND_SHIFT: u8 = 2;
pub(crate) const A_NOEXEC: u8 = 0x10;
pub(crate) const A_CODE: u8 = 0x20;
pub(crate) const A_WAIT_SHIFT: u8 = 6;
/// 칸 종류.
pub(crate) const K_UNMAPPED: u8 = 0;
/// 메모리 (ROM/RAM): 호스트를 바로 부른다.
pub(crate) const K_MEM: u8 = 1;
/// 장치: 호스트를 부르기 전 시각을 알리고 부른 뒤 핀을 가져온다.
pub(crate) const K_DEV: u8 = 2;
/// 온칩 레지스터 영역.
pub(crate) const K_REG: u8 = 3;

const LINE_SHIFT: u32 = 7;
const LINES: usize = 1 << 17;
/// 해독 캐시 칸 수 (직접 대응).
const CACHE: usize = 1 << 16;

/// 아무것도 배치하지 않은 칸의 처음 속성: 바깥 버스 폭에 맞는 3상태 접근.
const fn initial_attr(cfg: &ChipConfig) -> u8 {
    (if cfg.external_bus_16bit { BusClass::W16S3 as u8 } else { BusClass::W8S3 as u8 }) | (K_UNMAPPED << A_KIND_SHIFT)
}

#[inline]
pub(crate) const fn cache_index(a: u32) -> usize {
    ((a ^ (a >> 16)) & (CACHE as u32 - 1)) as usize
}

/// H8/500 한 대: CPU + 칸 속성 + 온칩 주변장치. 메모리는 [`Host`] 에 있다.
pub struct H8500 {
    pub cfg: ChipConfig,
    attr: [u8; LINES],
    tags: [u32; CACHE],
    cells: [Cell; CACHE],
    page_used: [bool; 256],
    pub cpu: CpuState,
    pub(crate) ev: Events,
    owners: [u8; regs::OWNER_SIZE],
    pub intc: Intc,
    pub frt: [Frt; 3],
    pub tmr: Tmr,
    pub wdt: Wdt,
    pub sci: [Sci; 2],
    pub adc: Adc,
    pub ports: Ports,
    pub sys510: SysRegs,
    pub pwm570: Pwm,
    pub isp: IspRegs,
    pub ports570: Ports570,
    pub sys570: SysRegs570,
    pub pwm532: Pwm532,
    pub sys532: SysRegs532,
    pub(crate) dtc: dtc::Dtc,
    resets: u64,
}

impl H8500 {
    /// 새로 만든다. 곧이어 [`H8500::reset`] 을 부른다.
    pub const fn new(model: ChipModel, mode: u8) -> Self {
        let cfg = make_chip_config(model, mode);
        let lay = regs::layout(model);
        let mut h = H8500 {
            cfg,
            attr: [initial_attr(&cfg); LINES],
            tags: [0; CACHE],
            cells: [Cell::ZERO; CACHE],
            page_used: [false; 256],
            cpu: CpuState::new(),
            ev: Events::new(),
            owners: regs::build_owners(model, &lay),
            intc: Intc::new(model),
            frt: [Frt::new(&lay, 0), Frt::new(&lay, 1), Frt::new(&lay, 2)],
            tmr: Tmr::new(&lay),
            wdt: Wdt::new(&lay),
            sci: [Sci::new(&lay, 0), Sci::new(&lay, 1)],
            adc: Adc::new(&lay, model),
            ports: Ports::new(lay.ports_base, if matches!(model, ChipModel::H8_532) { 0xFFFE } else { 0 }, model, mode, cfg.max_mode()),
            sys510: SysRegs::new(mode),
            pwm570: Pwm::new(&lay),
            isp: IspRegs::new(),
            ports570: Ports570::new(),
            sys570: SysRegs570::new(mode),
            pwm532: Pwm532::new(),
            sys532: SysRegs532::new(mode),
            dtc: dtc::Dtc::new(),
            resets: 0,
        };
        h.configure_bus();
        h.cpu.max_mode = cfg.max_mode();
        h
    }

    /// 이미 잡은 자리에서 `new` 와 똑같은 처음 상태로 되돌린다 (큰 임시 값 없이).
    pub fn init(&mut self, model: ChipModel, mode: u8) {
        self.cfg = make_chip_config(model, mode);
        let lay = regs::layout(model);
        self.attr.fill(initial_attr(&self.cfg));
        self.tags.fill(0);
        self.cells.fill(Cell::ZERO);
        self.page_used.fill(false);
        self.cpu = CpuState::new();
        self.cpu.max_mode = self.cfg.max_mode();
        self.ev = Events::new();
        self.owners = regs::build_owners(model, &lay);
        self.intc = Intc::new(model);
        self.frt = [Frt::new(&lay, 0), Frt::new(&lay, 1), Frt::new(&lay, 2)];
        self.tmr = Tmr::new(&lay);
        self.wdt = Wdt::new(&lay);
        self.sci = [Sci::new(&lay, 0), Sci::new(&lay, 1)];
        self.adc = Adc::new(&lay, model);
        self.ports = Ports::new(lay.ports_base, if matches!(model, ChipModel::H8_532) { 0xFFFE } else { 0 }, model, mode, self.cfg.max_mode());
        self.sys510 = SysRegs::new(mode);
        self.pwm570 = Pwm::new(&lay);
        self.isp = IspRegs::new();
        self.ports570 = Ports570::new();
        self.sys570 = SysRegs570::new(mode);
        self.pwm532 = Pwm532::new();
        self.sys532 = SysRegs532::new(mode);
        self.dtc = dtc::Dtc::new();
        self.resets = 0;
        self.configure_bus();
    }

    /// 칩이 정한 고정 배치: 바깥 영역 기본 종류, 온칩 ROM/RAM(16비트 2상태), 레지스터 영역(8비트 3상태, 실행 금지).
    const fn configure_bus(&mut self) {
        if self.cfg.rom_size != 0 {
            self.map_kind(self.cfg.rom_base, self.cfg.rom_size, BusClass::W16S2, 0, K_MEM);
        }
        if self.cfg.ram_size != 0 {
            self.map_kind(self.cfg.ram_base, self.cfg.ram_size, BusClass::W16S2, 0, K_MEM);
        }
        self.set_noexec(self.cfg.noexec_base, self.cfg.noexec_size, true);
        self.map_kind(self.cfg.regfield_base, self.cfg.regfield_size, BusClass::W8S3, 0, K_REG);
        self.set_noexec(self.cfg.noexec_base, self.cfg.noexec_size, true);
        // H8/570 은 최대 모드에서 레지스터 영역이 1 MiB 공간의 맨 위 페이지에도 보인다.
        if matches!(self.cfg.model, ChipModel::H8_570) && self.cfg.max_mode() {
            self.map_kind(0xFFE80, self.cfg.regfield_size, BusClass::W8S3, 0, K_REG);
        }
    }

    // --- 칸 배치 (128바이트 단위) -------------------------------------------------

    const fn map_kind(&mut self, base: u32, size: u32, cls: BusClass, wait: u8, kind: u8) {
        let at = cls as u8 | (kind << A_KIND_SHIFT) | ((wait & 3) << A_WAIT_SHIFT);
        let mut l = (base >> LINE_SHIFT) as usize;
        let end = ((base + size) >> LINE_SHIFT) as usize;
        while l < end && l < LINES {
            self.attr[l] = at | (self.attr[l] & A_NOEXEC);
            l += 1;
        }
    }

    /// 메모리 창 (ROM/RAM): 호스트의 `read8/write8` 를 바로 부른다. 주소·크기는 128 의 배수.
    /// 레지스터 영역 위에 겹쳐 두면 그 칸은 호스트가 맡는다 (원본의 `map_ram/map_rom`).
    pub fn map_memory(&mut self, base: u32, size: u32, cls: BusClass, wait: u8) {
        self.map_kind(base, size, cls, wait, K_MEM);
        self.invalidate_range(base, size);
    }

    /// 장치 창: 호스트를 부르기 전 `device_time`, 부른 뒤 `take_pins` 를 부른다 (원본의 `map_device`).
    pub fn map_device(&mut self, base: u32, size: u32, cls: BusClass, wait: u8) {
        self.map_kind(base, size, cls, wait, K_DEV);
        self.invalidate_range(base, size);
    }

    /// 아직 아무것도 맞춰 두지 않은 칸의 버스 종류와 대기 상태 (읽기는 호스트가 답하고, 쓰기는 버린다).
    pub const fn set_unmapped_class(&mut self, cls: BusClass, wait: u8) {
        let at = cls as u8 | (K_UNMAPPED << A_KIND_SHIFT) | ((wait & 3) << A_WAIT_SHIFT);
        let mut l = 0;
        while l < LINES {
            if (self.attr[l] >> A_KIND_SHIFT) & 3 == K_UNMAPPED {
                self.attr[l] = at | (self.attr[l] & A_NOEXEC);
            }
            l += 1;
        }
    }

    /// 이 범위에서 명령을 가져오면 주소 오류가 나게 한다 (또는 해제).
    pub const fn set_noexec(&mut self, base: u32, size: u32, noexec: bool) {
        let mut l = (base >> LINE_SHIFT) as usize;
        let end = ((base + size) >> LINE_SHIFT) as usize;
        while l < end && l < LINES {
            if noexec {
                self.attr[l] |= A_NOEXEC;
            } else {
                self.attr[l] &= !A_NOEXEC;
            }
            l += 1;
        }
    }

    /// `addr` 칸의 버스 종류.
    pub fn bus_class(&self, addr: u32) -> BusClass {
        BusClass::from_u8(self.attr[((addr & self.cfg.addr_mask()) >> LINE_SHIFT) as usize])
    }

    /// 칩이 리셋한 횟수.
    pub fn resets(&self) -> u64 {
        self.resets
    }

    pub(crate) fn count_reset(&mut self) {
        self.resets += 1;
    }

    // --- 해독 캐시 -----------------------------------------------------------------

    /// 해독 캐시를 모두 버린다.
    pub fn invalidate_all(&mut self) {
        self.tags.fill(0);
    }

    /// `[addr, addr+len)` 를 덮을 수 있는 해독 칸을 버린다. 앞쪽 5바이트에서 시작한 명령도 겹칠 수 있고,
    /// 페이지 끝을 넘는 명령은 같은 페이지 앞쪽 바이트를 읽으므로 페이지 끝 쪽도 본다.
    pub fn invalidate_range(&mut self, addr: u32, len: u32) {
        let page = if self.cfg.max_mode() { (addr >> 16) & 0xFF } else { 0 };
        let first = addr & 0xFFFF;
        let back = first.min(5);
        self.reset_cells(page, first - back, len + back);
        if back < 5 {
            self.reset_cells(page, 0x10000 - (5 - back), 5 - back);
        }
    }

    fn reset_cells(&mut self, page: u32, first: u32, count: u32) {
        let mask = self.cfg.addr_mask();
        let end = (first + count).min(0x10000);
        let mut o = first;
        while o < end {
            let fa = ((page << 16) | o) & mask;
            let i = cache_index(fa);
            if self.tags[i] == fa.wrapping_add(1) {
                self.tags[i] = 0;
            }
            o += 1;
        }
    }

    /// 코드가 담긴 칸에 쓰기가 왔다: 그 칸의 해독 결과를 버리고 표시를 지운다.
    fn code_line_written(&mut self, a: u32) {
        self.invalidate_range(a & !((1 << LINE_SHIFT) - 1), 1 << LINE_SHIFT);
        self.attr[(a >> LINE_SHIFT) as usize] &= !A_CODE;
    }

    /// 지금까지 해독한 적이 있는 코드 페이지 수 (원본의 `cache_pages_allocated`).
    pub fn cache_pages_allocated(&self) -> usize {
        self.page_used.iter().filter(|&&u| u).count()
    }

    pub(crate) fn mark_page_used(&mut self, page: u8) {
        self.page_used[page as usize] = true;
    }

    /// 해독한 칸을 표시해 두었다가, 쓰기가 오면 그 칸을 비운다 (메모리 칸만).
    pub(crate) fn mark_code(&mut self, a: u32) {
        let l = (a >> LINE_SHIFT) as usize;
        if (self.attr[l] >> A_KIND_SHIFT) & 3 == K_MEM {
            self.attr[l] |= A_CODE;
        }
    }

    #[inline]
    pub(crate) fn line_attr(&self, a: u32) -> u8 {
        self.attr[(a >> LINE_SHIFT) as usize]
    }

    #[inline]
    pub(crate) fn tag_at(&self, i: usize) -> u32 {
        self.tags[i]
    }

    #[inline]
    pub(crate) fn cell_at(&self, i: usize) -> Cell {
        self.cells[i]
    }

    pub(crate) fn store_cell(&mut self, i: usize, tag: u32, cell: Cell) {
        self.tags[i] = tag;
        self.cells[i] = cell;
    }

    // --- 버스 읽기·쓰기 (온칩 레지스터 영역은 안에서, 나머지는 호스트) ---------------------

    /// 장치가 바꾼 핀을 CPU 에 넣는다.
    pub(crate) fn apply_pins(&mut self, host: &mut dyn Host) {
        let p = host.take_pins();
        if p == Pins::NONE {
            return;
        }
        for (n, req) in p.irq.iter().enumerate() {
            if let Some((first, asserted)) = *req {
                if first {
                    self.set_irq_pin(n as u8, false);
                }
                self.set_irq_pin(n as u8, asserted);
            }
        }
        if let Some(h) = p.nmi {
            self.set_nmi_pin(h);
        }
        if let Some((lvl, vec)) = p.cpu_irq {
            self.cpu_set_irq(lvl, vec);
        }
        if p.invalidate_all {
            self.invalidate_all();
        }
        if let Some((a, l)) = p.invalidate {
            self.invalidate_range(a, l);
        }
    }

    fn read8_at(&mut self, host: &mut dyn Host, a: u32, at: u8) -> u8 {
        match (at >> A_KIND_SHIFT) & 3 {
            K_MEM | K_UNMAPPED => host.read8(a),
            K_DEV => {
                host.device_time(self.cpu.cycles);
                let v = host.read8(a);
                self.apply_pins(host);
                v
            }
            _ => self.reg_read8(host, a),
        }
    }

    fn read16_at(&mut self, host: &mut dyn Host, a: u32, at: u8) -> u16 {
        match (at >> A_KIND_SHIFT) & 3 {
            K_MEM | K_UNMAPPED => host.read16(a),
            K_DEV => {
                host.device_time(self.cpu.cycles);
                let v = host.read16(a);
                self.apply_pins(host);
                v
            }
            _ => self.reg_read16(host, a),
        }
    }

    fn write8_at(&mut self, host: &mut dyn Host, a: u32, v: u8, at: u8) {
        match (at >> A_KIND_SHIFT) & 3 {
            K_MEM => {
                host.write8(a, v);
                if at & A_CODE != 0 {
                    self.code_line_written(a);
                }
            }
            K_DEV => {
                host.device_time(self.cpu.cycles);
                host.write8(a, v);
                self.apply_pins(host);
            }
            K_REG => self.reg_write8(host, a, v),
            _ => {}
        }
    }

    fn write16_at(&mut self, host: &mut dyn Host, a: u32, v: u16, at: u8) {
        match (at >> A_KIND_SHIFT) & 3 {
            K_MEM => {
                host.write16(a, v);
                if at & A_CODE != 0 {
                    self.code_line_written(a);
                }
            }
            K_DEV => {
                host.device_time(self.cpu.cycles);
                host.write16(a, v);
                self.apply_pins(host);
            }
            K_REG => self.reg_write16(host, a, v),
            _ => {}
        }
    }

    /// 버스 읽기 (명령 시간에는 영향 없음: 벡터·DMA·시험용).
    pub fn bus_read8(&mut self, host: &mut dyn Host, a: u32) -> u8 {
        let a = a & self.cfg.addr_mask();
        let at = self.line_attr(a);
        self.read8_at(host, a, at)
    }

    /// 16비트 버스 읽기 (주소는 짝수로 맞춘다).
    pub fn bus_read16(&mut self, host: &mut dyn Host, a: u32) -> u16 {
        let a = a & self.cfg.addr_mask() & !1;
        let at = self.line_attr(a);
        self.read16_at(host, a, at)
    }

    pub fn bus_write8(&mut self, host: &mut dyn Host, a: u32, v: u8) {
        let a = a & self.cfg.addr_mask();
        let at = self.line_attr(a);
        self.write8_at(host, a, v, at);
    }

    pub fn bus_write16(&mut self, host: &mut dyn Host, a: u32, v: u16) {
        let a = a & self.cfg.addr_mask() & !1;
        let at = self.line_attr(a);
        self.write16_at(host, a, v, at);
    }

    /// 피연산자 읽기: 접근한 칸 속성을 기억해 둔다(시간 보정에 쓴다). 홀수 주소 16비트는 주소 오류를 건다.
    pub(crate) fn mem_read8(&mut self, host: &mut dyn Host, a: u32) -> u32 {
        let a = a & self.cfg.addr_mask();
        let at = self.line_attr(a);
        self.cpu.last_attr = at;
        self.read8_at(host, a, at) as u32
    }

    pub(crate) fn mem_read16(&mut self, host: &mut dyn Host, a: u32) -> u32 {
        let mut a = a & self.cfg.addr_mask();
        if a & 1 != 0 {
            self.raise(cpu::PEND_ADDR_ERR);
            a &= !1;
        }
        let at = self.line_attr(a);
        self.cpu.last_attr = at;
        self.read16_at(host, a, at) as u32
    }

    pub(crate) fn mem_write8(&mut self, host: &mut dyn Host, a: u32, v: u32) {
        let a = a & self.cfg.addr_mask();
        let at = self.line_attr(a);
        self.cpu.last_attr = at;
        self.write8_at(host, a, v as u8, at);
    }

    pub(crate) fn mem_write16(&mut self, host: &mut dyn Host, a: u32, v: u32) {
        let mut a = a & self.cfg.addr_mask();
        if a & 1 != 0 {
            self.raise(cpu::PEND_ADDR_ERR);
            a &= !1;
        }
        let at = self.line_attr(a);
        self.cpu.last_attr = at;
        self.write16_at(host, a, v as u16, at);
    }

    // --- 보드용 사건 ---------------------------------------------------------------

    /// 보드의 사건을 절대 상태 시각 `when` 에 올린다 (`slot` 0..3). 같은 칸에 이미 있으면 덮어쓴다.
    /// 시각이 되면 [`Host::on_event`] 를 부른다.
    pub fn schedule_host_event(&mut self, slot: usize, when: u64) {
        if slot < HOST_SLOTS {
            self.cancel_event(EV_HOST0 + slot);
            self.schedule_event(EV_HOST0 + slot, when);
        }
    }

    /// 올려 둔 보드 사건을 취소한다.
    pub fn cancel_host_event(&mut self, slot: usize) {
        if slot < HOST_SLOTS {
            self.cancel_event(EV_HOST0 + slot);
        }
    }
}
