// made in Kim.T.W. 수정일 : 2026-12-25
//! Z80 / R800 CPU 코어 (단계 1).
//!
//! **정답지**: 9.0.23 `src/z80.c`. 동작(레지스터·플래그·MEMPTR·Q·T-state·버스 접근 순서·R800 시간)은
//! 그 코어와 비트 단위로 같아야 한다 — `rust\eval\diff-fuzz`(C 코어를 링크해 명령마다 비교)와 ZEXDOC/ZEXALL 로 확인.
//! **구조는 새로**: 메모리·I/O 는 제네릭 [`Bus`] 하나로 받는다. C 의 "8 KiB 칸 빠른 길"(rdp/wrp)은
//! 코어 밖, 기계 쪽 `Bus` 구현이 맡는다(제네릭이라 호출이 인라인되어 같은 효과).
//!
//! 담은 것: 문서화·비문서화 명령 전부, X/Y 플래그, MEMPTR(WZ), Q(SCF/CCF), EI 지연, HALT,
//! IM 0/1/2(데이터 버스 값 `int_vec`), MSX M1 대기(`m1_wait`), `halt_ei`(인터럽트를 끈 채 HALT 하면 켬 —
//! MSX1 한글 롬 훅 뒤 Nextor 드라이버), R800(MULUB/MULUW + 접근마다 R800 클럭 `r8c`, openMSX 모형).

use msx_types::Cycles;

/// CPU 가 메모리·I/O 와 주고받는 길. 기계(슬롯·장치)가 구현한다.
/// 장치가 CPU 를 바꾸라고 요청한 것 (turbo R S1990: Z80 ↔ R800 전환·슬롯별 R800 대기)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuSwitch {
    /// `Some` 이면 Z80/R800 을 바꾼다, `None` 이면 접근 대기만 갱신
    pub r800: Option<bool>,
    pub delay: [u8; 4],
}

pub trait Bus {
    /// 메모리 읽기
    fn read(&mut self, addr: u16) -> u8;
    /// 메모리 쓰기
    fn write(&mut self, addr: u16, value: u8);
    /// I/O 읽기 (포트 16비트: `IN A,(n)`은 A 가 위 8비트, `IN r,(C)`는 BC)
    fn input(&mut self, port: u16) -> u8;
    /// I/O 쓰기
    fn output(&mut self, port: u16, value: u8);

    /// 명령(또는 인터럽트 수락·HALT 1사이클)을 시작할 때 부른다: 지금 시각(`cycles`, 이 명령 시작 시각 —
    /// 9.0.23 장치가 보는 `m->cpu.cycles` 와 같은 값)과 SP 를 알리고, 장치가 바꾼 (/INT 선, 인터럽트 벡터)를 돌려받는다.
    /// `None` = 그대로. 기본: 아무것도 안 함.
    #[inline(always)]
    fn begin(&mut self, _cycles: Cycles, _sp: u16) -> Option<(bool, u8)> {
        None
    }

    /// 메모리 쓰기 + 그 순간의 SP (확장 슬롯 레지스터를 바꿀 때 스택 그림자 판단 — 9.0.23 은 `m->cpu.sp` 를 실시간으로 봄).
    /// 기본: `write`.
    #[inline(always)]
    fn write_sp(&mut self, addr: u16, value: u8, _sp: u16) {
        self.write(addr, value);
    }

    /// 장치가 이번 명령에서 CPU 전환을 요청했는가(있으면 한 번 돌려주고 비움). 명령이 끝난 뒤에 적용한다. 기본: 없음.
    #[inline(always)]
    fn cpu_switch(&mut self) -> Option<CpuSwitch> {
        None
    }

    /// [`Z80::run`]이 멈출 다음 사건 시각(시간표 `next`, 명령마다 다시 읽음 — 9.0.23 `z80_run` 의 `*next`). 기본: 없음.
    #[inline(always)]
    fn deadline(&self) -> Cycles {
        Cycles::MAX
    }
}

pub const FC: u8 = 0x01;
pub const FN: u8 = 0x02;
pub const FP: u8 = 0x04;
pub const FX: u8 = 0x08;
pub const FH: u8 = 0x10;
pub const FY: u8 = 0x20;
pub const FZ: u8 = 0x40;
pub const FS: u8 = 0x80;

const fn make_tables() -> ([u8; 256], [u8; 256]) {
    let mut sz53 = [0u8; 256];
    let mut sz53p = [0u8; 256];
    let mut i = 0usize;
    while i < 256 {
        let f = (i as u8 & (FS | FX | FY)) | if i == 0 { FZ } else { 0 };
        let mut p = i;
        p ^= p >> 4;
        p ^= p >> 2;
        p ^= p >> 1;
        sz53[i] = f;
        sz53p[i] = f | if p & 1 != 0 { 0 } else { FP };
        i += 1;
    }
    (sz53, sz53p)
}
const TABLES: ([u8; 256], [u8; 256]) = make_tables();
/// S, Z, X, Y
static SZ53: [u8; 256] = TABLES.0;
/// S, Z, X, Y, P
static SZ53P: [u8; 256] = TABLES.1;

/// 메인 명령 기본 T-state (조건 성립 추가분은 코드에서 더함). C `cyc_main`과 같음.
#[rustfmt::skip]
static CYC_MAIN: [u8; 256] = [
/*        0  1  2  3  4  5  6  7  8  9  A  B  C  D  E  F */
/* 0 */   4,10, 7, 6, 4, 4, 7, 4, 4,11, 7, 6, 4, 4, 7, 4,
/* 1 */   8,10, 7, 6, 4, 4, 7, 4,12,11, 7, 6, 4, 4, 7, 4,
/* 2 */   7,10,16, 6, 4, 4, 7, 4, 7,11,16, 6, 4, 4, 7, 4,
/* 3 */   7,10,13, 6,11,11,10, 4, 7,11,13, 6, 4, 4, 7, 4,
/* 4 */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* 5 */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* 6 */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* 7 */   7, 7, 7, 7, 7, 7, 4, 7, 4, 4, 4, 4, 4, 4, 7, 4,
/* 8 */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* 9 */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* A */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* B */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* C */   5,10,10,10,10,11, 7,11, 5,10,10, 0,10,17, 7,11,
/* D */   5,10,10,11,10,11, 7,11, 5, 4,10,11,10, 0, 7,11,
/* E */   5,10,10,19,10,11, 7,11, 5, 4,10, 4,10, 0, 7,11,
/* F */   5,10,10, 4,10,11, 7,11, 5, 6,10, 4,10, 0, 7,11,
];

/// 접두 상태: HL 을 그대로 / IX 로 / IY 로.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Idx {
    Hl,
    Ix,
    Iy,
}

/// Z80/R800 CPU 상태. 칸은 9.0.23 `Z80` 구조체와 같은 뜻(상태 저장·C 비교용으로 공개).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Z80 {
    pub af: u16,
    pub bc: u16,
    pub de: u16,
    pub hl: u16,
    pub ix: u16,
    pub iy: u16,
    pub sp: u16,
    /// MEMPTR
    pub wz: u16,
    pub af_: u16,
    pub bc_: u16,
    pub de_: u16,
    pub hl_: u16,
    pub pc: u16,
    pub i: u8,
    /// 증가는 아래 7비트만, 비트 7 보존
    pub r: u8,
    pub iff1: bool,
    pub iff2: bool,
    pub im: u8,
    pub halted: bool,
    /// 인터럽트를 끈 채 HALT 하면 켠 것으로 (실제 CPU 는 영원히 멈춤 — MSX1 한글 롬 훅 대응)
    pub halt_ei: bool,
    /// EI 직후 1명령 동안 인터럽트 수락 금지
    pub ei_delay: bool,
    /// 직전 명령이 쓴 플래그 (SCF/CCF 의 X/Y)
    pub q: u8,
    pub q_prev: u8,
    /// R800 (turbo R): MULUB/MULUW, R800 클럭 계산
    pub r800: bool,
    /// 레벨 방식 /INT 입력
    pub int_line: bool,
    /// 인터럽트 응답 때 데이터 버스 값 (보통 0xFF)
    pub int_vec: u8,
    /// M1 마다 추가 대기 T-state (MSX = 1)
    pub m1_wait: u8,
    /// turbo R 의 Z80 모드: VDP 포트(98h~9Bh) 접근마다 더 기다리는 T (openMSX `VDPIODelay`). 기종이 정하므로 상태 저장에 안 넣음
    pub vdp_wait: u8,
    /// R800 클럭 누적 (기계가 Z80 시간으로 바꿈)
    pub r8c: u32,
    /// 마지막 접근의 위 8비트 (-1 = 강제 페이지 넘김)
    pub r8_page: i32,
    /// 16 KiB 페이지마다 접근 대기: 내장 RAM 0, 내장 롬 1, 바깥 슬롯 2
    pub r8_delay: [u8; 4],
    /// 지금까지 지난 R800 클럭 (I/O 와 갱신의 짝수 클럭 맞춤에 아래 1 비트만 씀, 상태 저장에는 안 넣음)
    pub r8_total: u32,
    extra: i32,
    /// 누적 T-state
    pub cycles: Cycles,
}

impl Default for Z80 {
    fn default() -> Self {
        Self::new()
    }
}

#[inline(always)]
fn hi(v: u16) -> u8 {
    (v >> 8) as u8
}
#[inline(always)]
fn lo(v: u16) -> u8 {
    v as u8
}
#[inline(always)]
fn with_hi(v: u16, h: u8) -> u16 {
    (v & 0x00FF) | (u16::from(h) << 8)
}
#[inline(always)]
fn with_lo(v: u16, l: u8) -> u16 {
    (v & 0xFF00) | u16::from(l)
}

impl Z80 {
    /// 0으로 만든 뒤 전원 투입 상태 (C `z80_init`).
    pub fn new() -> Self {
        let mut z = Self {
            af: 0,
            bc: 0,
            de: 0,
            hl: 0,
            ix: 0,
            iy: 0,
            sp: 0,
            wz: 0,
            af_: 0,
            bc_: 0,
            de_: 0,
            hl_: 0,
            pc: 0,
            i: 0,
            r: 0,
            iff1: false,
            iff2: false,
            im: 0,
            halted: false,
            halt_ei: false,
            ei_delay: false,
            q: 0,
            q_prev: 0,
            r800: false,
            int_line: false,
            int_vec: 0,
            m1_wait: 0,
            vdp_wait: 0,
            r8c: 0,
            r8_page: 0,
            r8_delay: [0; 4],
            r8_total: 0,
            extra: 0,
            cycles: Cycles::ZERO,
        };
        z.reset();
        z
    }

    /// 리셋 (C `z80_reset`): 레지스터·인터럽트 상태만. `m1_wait`·`r800`·`halt_ei`·`r8_delay`·`cycles`는 그대로.
    pub fn reset(&mut self) {
        self.af = 0xFFFF;
        self.bc = 0xFFFF;
        self.de = 0xFFFF;
        self.hl = 0xFFFF;
        self.af_ = 0xFFFF;
        self.bc_ = 0xFFFF;
        self.de_ = 0xFFFF;
        self.hl_ = 0xFFFF;
        self.ix = 0xFFFF;
        self.iy = 0xFFFF;
        self.sp = 0xFFFF;
        self.wz = 0;
        self.pc = 0;
        self.i = 0;
        self.r = 0;
        self.iff1 = false;
        self.iff2 = false;
        self.im = 0;
        self.halted = false;
        self.ei_delay = false;
        self.q = 0;
        self.q_prev = 0;
        self.int_line = false;
        self.int_vec = 0xFF;
        self.r8c = 0;
        self.r8_page = -1;
    }

    // ------------------------------------------------ 레지스터 조각
    #[inline(always)]
    pub fn a(&self) -> u8 {
        hi(self.af)
    }
    #[inline(always)]
    pub fn f(&self) -> u8 {
        lo(self.af)
    }
    #[inline(always)]
    fn set_a(&mut self, v: u8) {
        self.af = with_hi(self.af, v);
    }
    /// 플래그를 쓰는 명령은 모두 여기로 (Q 추적).
    #[inline(always)]
    fn setf(&mut self, v: u8) {
        self.af = with_lo(self.af, v);
        self.q = v;
    }
    #[inline(always)]
    fn b(&self) -> u8 {
        hi(self.bc)
    }
    #[inline(always)]
    fn c(&self) -> u8 {
        lo(self.bc)
    }
    #[inline(always)]
    fn l(&self) -> u8 {
        lo(self.hl)
    }

    // ------------------------------------------------ 버스 접근
    #[inline(always)]
    fn r8_mem(&mut self, a: u16) {
        let pg = i32::from(a >> 8);
        let d = u32::from(self.r8_delay[usize::from(a >> 14)]);
        self.r8c = self.r8c.wrapping_add(1 + u32::from(pg != self.r8_page || d != 0));
        // 바깥 슬롯(대기 2 이상)은 3.5MHz 버스의 짝수 클럭에 맞춘 뒤 기다림 (openMSX 2026-12 — 카트리지 NOP 6)
        if d >= 2 {
            self.r8c = self.r8c.wrapping_add(self.r8_total.wrapping_add(self.r8c) & 1);
        }
        self.r8c = self.r8c.wrapping_add(d);
        self.r8_page = pg;
    }
    /// R800: 메모리·I/O 접근이 아닌 안쪽 클럭 (openMSX `R800.hh` 의 명령별 클럭에서)
    #[inline(always)]
    fn r8_in(&mut self, n: u32) {
        if self.r800 {
            self.r8c = self.r8c.wrapping_add(n);
        }
    }
    /// R800 I/O: 1 클럭 기다리고 짝수 클럭에 맞춘 뒤 6 클럭 (openMSX `CC_IN_*`·`CC_OUT_*`). 페이지 넘김은 안 생김
    #[inline(always)]
    fn r8_io(&mut self) {
        if self.r800 {
            let odd = self.r8_total.wrapping_add(self.r8c).wrapping_add(1) & 1;
            self.r8c = self.r8c.wrapping_add(7 + odd);
        }
    }
    #[inline(always)]
    fn z80_vdp_wait(&mut self, p: u16) {
        if !self.r800 && p & 0xFC == 0x98 {
            self.extra += i32::from(self.vdp_wait);
        }
    }
    /// R800 `JP` (조건이 맞음)·`JP (HL)`: 1 클럭 더 쓰고 다음 가져오기는 페이지 넘김
    #[inline(always)]
    fn r8_jp(&mut self) {
        if self.r800 {
            self.r8c = self.r8c.wrapping_add(1);
            self.r8_page = -1;
        }
    }
    /// R800 `JR` (조건이 맞음)·`DJNZ` (뜀): 1 클럭. 페이지 넘김은 명령이 256 바이트 끝 2 칸에 있을 때만. `next` = 명령 뒤 주소
    #[inline(always)]
    fn r8_jr(&mut self, next: u16) {
        if self.r800 {
            self.r8c = self.r8c.wrapping_add(1);
            if next & 0xFF == 0 {
                self.r8_page = -1;
            }
        }
    }
    #[inline(always)]
    fn rd<B: Bus>(&mut self, bus: &mut B, a: u16) -> u8 {
        if self.r800 {
            self.r8_mem(a);
        }
        bus.read(a)
    }
    #[inline(always)]
    fn wr<B: Bus>(&mut self, bus: &mut B, a: u16, v: u8) {
        if self.r800 {
            self.r8_mem(a);
        }
        bus.write_sp(a, v, self.sp);
    }
    #[inline(always)]
    fn io_in<B: Bus>(&mut self, bus: &mut B, p: u16) -> u8 {
        self.r8_io();
        self.z80_vdp_wait(p);
        bus.input(p)
    }
    #[inline(always)]
    fn io_out<B: Bus>(&mut self, bus: &mut B, p: u16, v: u8) {
        self.r8_io();
        self.z80_vdp_wait(p);
        bus.output(p, v);
    }
    #[inline(always)]
    fn imm8<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let v = self.rd(bus, self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }
    #[inline(always)]
    fn imm16<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let l = self.imm8(bus);
        let h = self.imm8(bus);
        u16::from_le_bytes([l, h])
    }
    #[inline(always)]
    fn rd16<B: Bus>(&mut self, bus: &mut B, a: u16) -> u16 {
        let l = self.rd(bus, a);
        let h = self.rd(bus, a.wrapping_add(1));
        u16::from_le_bytes([l, h])
    }
    #[inline(always)]
    fn wr16<B: Bus>(&mut self, bus: &mut B, a: u16, v: u16) {
        self.wr(bus, a, v as u8);
        self.wr(bus, a.wrapping_add(1), (v >> 8) as u8);
    }
    #[inline(always)]
    fn push<B: Bus>(&mut self, bus: &mut B, v: u16) {
        self.sp = self.sp.wrapping_sub(1);
        self.wr(bus, self.sp, (v >> 8) as u8);
        self.sp = self.sp.wrapping_sub(1);
        self.wr(bus, self.sp, v as u8);
    }
    #[inline(always)]
    fn pop<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let l = self.rd(bus, self.sp);
        self.sp = self.sp.wrapping_add(1);
        let h = self.rd(bus, self.sp);
        self.sp = self.sp.wrapping_add(1);
        u16::from_le_bytes([l, h])
    }
    #[inline(always)]
    fn inc_r(&mut self) {
        self.r = (self.r & 0x80) | (self.r.wrapping_add(1) & 0x7F);
    }
    #[inline(always)]
    fn fetch_m1<B: Bus>(&mut self, bus: &mut B) -> u8 {
        self.inc_r();
        self.extra += i32::from(self.m1_wait);
        self.imm8(bus)
    }

    // ------------------------------------------------ 레지스터 선택
    #[inline(always)]
    fn hlp(&self, idx: Idx) -> u16 {
        match idx {
            Idx::Hl => self.hl,
            Idx::Ix => self.ix,
            Idx::Iy => self.iy,
        }
    }
    #[inline(always)]
    fn set_hlp(&mut self, idx: Idx, v: u16) {
        match idx {
            Idx::Hl => self.hl = v,
            Idx::Ix => self.ix = v,
            Idx::Iy => self.iy = v,
        }
    }
    /// r: 0 B, 1 C, 2 D, 3 E, 4 H(IXH/IYH), 5 L(IXL/IYL), 그 밖 A (C `getr`와 같이 6도 A)
    #[inline(always)]
    fn getr(&self, r: u8, idx: Idx) -> u8 {
        match r {
            0 => hi(self.bc),
            1 => lo(self.bc),
            2 => hi(self.de),
            3 => lo(self.de),
            4 => hi(self.hlp(idx)),
            5 => lo(self.hlp(idx)),
            _ => hi(self.af),
        }
    }
    #[inline(always)]
    fn setr(&mut self, r: u8, idx: Idx, v: u8) {
        match r {
            0 => self.bc = with_hi(self.bc, v),
            1 => self.bc = with_lo(self.bc, v),
            2 => self.de = with_hi(self.de, v),
            3 => self.de = with_lo(self.de, v),
            4 => {
                let x = self.hlp(idx);
                self.set_hlp(idx, with_hi(x, v));
            }
            5 => {
                let x = self.hlp(idx);
                self.set_hlp(idx, with_lo(x, v));
            }
            _ => self.af = with_hi(self.af, v),
        }
    }
    #[inline(always)]
    fn rp(&self, p: u8, idx: Idx) -> u16 {
        match p & 3 {
            0 => self.bc,
            1 => self.de,
            2 => self.hlp(idx),
            _ => self.sp,
        }
    }
    #[inline(always)]
    fn set_rp(&mut self, p: u8, idx: Idx, v: u16) {
        match p & 3 {
            0 => self.bc = v,
            1 => self.de = v,
            2 => self.set_hlp(idx, v),
            _ => self.sp = v,
        }
    }
    /// (HL) 또는 (IX+d)의 주소. 색인이면 변위를 읽고 WZ = 주소, 8 T 추가.
    #[inline(always)]
    fn maddr<B: Bus>(&mut self, bus: &mut B, idx: Idx) -> u16 {
        if idx == Idx::Hl {
            return self.hl;
        }
        let d = self.imm8(bus) as i8;
        let a = self.hlp(idx).wrapping_add(d as u16);
        self.wz = a;
        self.extra += 8;
        self.r8_in(1);
        a
    }
    #[inline(always)]
    fn cond(&self, cc: u8) -> bool {
        let f = self.f();
        match cc & 7 {
            0 => f & FZ == 0,
            1 => f & FZ != 0,
            2 => f & FC == 0,
            3 => f & FC != 0,
            4 => f & FP == 0,
            5 => f & FP != 0,
            6 => f & FS == 0,
            _ => f & FS != 0,
        }
    }

    // ------------------------------------------------ 연산
    fn alu(&mut self, op: u8, v: u8) {
        let a = self.a();
        let (a32, v32) = (u32::from(a), u32::from(v));
        let cf = u32::from(self.f() & FC);
        match op {
            0 | 1 => {
                let res = a32 + v32 + if op == 1 { cf } else { 0 };
                let f = SZ53[(res & 0xFF) as usize]
                    | ((res >> 8) as u8 & FC)
                    | ((a32 ^ v32 ^ res) as u8 & FH)
                    | ((((a32 ^ !v32) & (a32 ^ res)) & 0x80) >> 5) as u8;
                self.setf(f);
                self.set_a(res as u8);
            }
            2 | 3 => {
                let res = a32.wrapping_sub(v32).wrapping_sub(if op == 3 { cf } else { 0 });
                let f = SZ53[(res & 0xFF) as usize]
                    | ((res >> 8) as u8 & FC)
                    | FN
                    | ((a32 ^ v32 ^ res) as u8 & FH)
                    | ((((a32 ^ v32) & (a32 ^ res)) & 0x80) >> 5) as u8;
                self.setf(f);
                self.set_a(res as u8);
            }
            4 => {
                let r = a & v;
                self.set_a(r);
                self.setf(SZ53P[usize::from(r)] | FH);
            }
            5 => {
                let r = a ^ v;
                self.set_a(r);
                self.setf(SZ53P[usize::from(r)]);
            }
            6 => {
                let r = a | v;
                self.set_a(r);
                self.setf(SZ53P[usize::from(r)]);
            }
            _ => {
                // CP: X/Y 는 피연산자에서
                let res = a32.wrapping_sub(v32);
                let f = (SZ53[(res & 0xFF) as usize] & (FS | FZ))
                    | (v & (FX | FY))
                    | ((res >> 8) as u8 & FC)
                    | FN
                    | ((a32 ^ v32 ^ res) as u8 & FH)
                    | ((((a32 ^ v32) & (a32 ^ res)) & 0x80) >> 5) as u8;
                self.setf(f);
            }
        }
    }
    fn inc8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        let f = (self.f() & FC) | SZ53[usize::from(r)] | if v & 0x0F == 0x0F { FH } else { 0 } | if v == 0x7F { FP } else { 0 };
        self.setf(f);
        r
    }
    fn dec8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        let f = (self.f() & FC) | FN | SZ53[usize::from(r)] | if v & 0x0F == 0 { FH } else { 0 } | if v == 0x80 { FP } else { 0 };
        self.setf(f);
        r
    }
    fn add16(&mut self, a: u16, b: u16) -> u16 {
        let r = u32::from(a) + u32::from(b);
        self.wz = a.wrapping_add(1);
        let f = (self.f() & (FS | FZ | FP))
            | ((r >> 16) as u8 & FC)
            | ((r >> 8) as u8 & (FX | FY))
            | (((u32::from(a) ^ u32::from(b) ^ r) >> 8) as u8 & FH);
        self.setf(f);
        r as u16
    }
    fn adc16(&mut self, v: u16) {
        let a = self.hl;
        let (a32, v32) = (u32::from(a), u32::from(v));
        let r = a32 + v32 + u32::from(self.f() & FC);
        self.wz = a.wrapping_add(1);
        let f = ((r >> 16) as u8 & FC)
            | ((r >> 8) as u8 & (FS | FX | FY))
            | if r & 0xFFFF != 0 { 0 } else { FZ }
            | (((a32 ^ v32 ^ r) >> 8) as u8 & FH)
            | (((!(a32 ^ v32)) & (a32 ^ r) & 0x8000) >> 13) as u8;
        self.setf(f);
        self.hl = r as u16;
    }
    fn sbc16(&mut self, v: u16) {
        let a = self.hl;
        let (a32, v32) = (u32::from(a), u32::from(v));
        let r = a32.wrapping_sub(v32).wrapping_sub(u32::from(self.f() & FC));
        self.wz = a.wrapping_add(1);
        let f = FN
            | ((r >> 16) as u8 & FC)
            | ((r >> 8) as u8 & (FS | FX | FY))
            | if r & 0xFFFF != 0 { 0 } else { FZ }
            | (((a32 ^ v32 ^ r) >> 8) as u8 & FH)
            | (((a32 ^ v32) & (a32 ^ r) & 0x8000) >> 13) as u8;
        self.setf(f);
        self.hl = r as u16;
    }
    /// CB 회전·이동: 0 RLC 1 RRC 2 RL 3 RR 4 SLA 5 SRA 6 SLL(비문서) 7 SRL
    fn rot(&mut self, op: u8, v: u8) -> u8 {
        let fc = self.f() & FC;
        let (r, cf) = match op {
            0 => (v.rotate_left(1), v >> 7),
            1 => (v.rotate_right(1), v & 1),
            2 => ((v << 1) | fc, v >> 7),
            3 => ((v >> 1) | (fc << 7), v & 1),
            4 => (v << 1, v >> 7),
            5 => ((v >> 1) | (v & 0x80), v & 1),
            6 => ((v << 1) | 1, v >> 7),
            _ => (v >> 1, v & 1),
        };
        self.setf(SZ53P[usize::from(r)] | cf);
        r
    }
    /// BIT: `xy`는 X/Y 출처(레지스터 값, 메모리 형식이면 MEMPTR 위 8비트)
    fn bit(&mut self, b: u8, v: u8, xy: u8) {
        let mut f = (self.f() & FC) | FH | (xy & (FX | FY));
        if v & (1 << b) == 0 {
            f |= FZ | FP;
        } else if b == 7 {
            f |= FS;
        }
        self.setf(f);
    }
    fn daa(&mut self) {
        let (a, f) = (self.a(), self.f());
        let mut add = 0u8;
        let mut cf = 0u8;
        if f & FH != 0 || a & 0x0F > 9 {
            add = 0x06;
        }
        if f & FC != 0 || a > 0x99 {
            add |= 0x60;
            cf = FC;
        }
        let (res, h) = if f & FN != 0 {
            (a.wrapping_sub(add), if f & FH != 0 && a & 0x0F < 6 { FH } else { 0 })
        } else {
            (a.wrapping_add(add), if a & 0x0F > 9 { FH } else { 0 })
        };
        self.setf((f & FN) | cf | h | SZ53P[usize::from(res)]);
        self.set_a(res);
    }

    // ------------------------------------------------ CB 접두
    fn exec_cb<B: Bus>(&mut self, bus: &mut B) -> i32 {
        let op = self.fetch_m1(bus);
        let (x, y, r) = (op >> 6, (op >> 3) & 7, op & 7);
        if r == 6 {
            let hl = self.hl;
            let v = self.rd(bus, hl);
            if x == 1 {
                let w = hi(self.wz);
                self.bit(y, v, w);
                return 12;
            }
            let res = match x {
                0 => self.rot(y, v),
                2 => v & !(1 << y),
                _ => v | (1 << y),
            };
            self.r8_in(2);
            self.wr(bus, hl, res);
            return 15;
        }
        let v = self.getr(r, Idx::Hl);
        if x == 1 {
            self.bit(y, v, v);
            return 8;
        }
        let v = match x {
            0 => self.rot(y, v),
            2 => v & !(1 << y),
            _ => v | (1 << y),
        };
        self.setr(r, Idx::Hl, v);
        8
    }

    /// DD CB d op / FD CB d op: d·op 는 M1 이 아닌 일반 읽기. 반환값은 DD 접두 4 제외.
    fn exec_idx_cb<B: Bus>(&mut self, bus: &mut B, idx: Idx) -> i32 {
        let d = self.imm8(bus) as i8;
        let op = self.imm8(bus);
        let a = self.hlp(idx).wrapping_add(d as u16);
        let (x, y, r) = (op >> 6, (op >> 3) & 7, op & 7);
        let v = self.rd(bus, a);
        self.wz = a;
        if x == 1 {
            self.bit(y, v, hi(a));
            return 16;
        }
        let res = match x {
            0 => self.rot(y, v),
            2 => v & !(1 << y),
            _ => v | (1 << y),
        };
        self.r8_in(2);
        self.wr(bus, a, res);
        if r != 6 {
            self.setr(r, Idx::Hl, res); // 비문서: 결과를 레지스터에도
        }
        19
    }

    // ------------------------------------------------ ED 접두
    fn block_op<B: Bus>(&mut self, bus: &mut B, op: u8) -> i32 {
        let y = (op >> 3) & 7;
        let dec = y & 1 != 0;
        let rep = y >= 6;
        let step: u16 = if dec { 0xFFFF } else { 1 };
        match op & 7 {
            0 => {
                // LDI LDD LDIR LDDR
                let v = self.rd(bus, self.hl);
                self.wr(bus, self.de, v);
                self.hl = self.hl.wrapping_add(step);
                self.de = self.de.wrapping_add(step);
                self.bc = self.bc.wrapping_sub(1);
                let n = v.wrapping_add(self.a());
                let mut f = (self.f() & (FS | FZ | FC)) | if self.bc != 0 { FP } else { 0 } | (n & FX) | ((n & 0x02) << 4);
                if rep && self.bc != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    self.wz = self.pc.wrapping_add(1);
                    f = (f & !(FX | FY)) | (hi(self.pc) & (FX | FY));
                    self.setf(f);
                    return 21;
                }
                self.setf(f);
                16
            }
            1 => {
                // CPI CPD CPIR CPDR
                let v = self.rd(bus, self.hl);
                self.r8_in(1);
                let a = self.a();
                let res = a.wrapping_sub(v);
                let h = (a ^ v ^ res) & FH;
                let n = res.wrapping_sub(u8::from(h != 0));
                self.hl = self.hl.wrapping_add(step);
                self.bc = self.bc.wrapping_sub(1);
                self.wz = self.wz.wrapping_add(step);
                let mut f = (self.f() & FC)
                    | FN
                    | (SZ53[usize::from(res)] & (FS | FZ))
                    | h
                    | if self.bc != 0 { FP } else { 0 }
                    | (n & FX)
                    | ((n & 0x02) << 4);
                if rep && self.bc != 0 && res != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    self.wz = self.pc.wrapping_add(1);
                    f = (f & !(FX | FY)) | (hi(self.pc) & (FX | FY));
                    self.setf(f);
                    self.r8_in(1);
                    return 21;
                }
                self.setf(f);
                16
            }
            2 => {
                // INI IND INIR INDR
                let v = self.io_in(bus, self.bc);
                self.wz = self.bc.wrapping_add(step);
                self.wr(bus, self.hl, v);
                let b = self.b().wrapping_sub(1);
                self.bc = with_hi(self.bc, b);
                self.hl = self.hl.wrapping_add(step);
                let c1 = if dec { self.c().wrapping_sub(1) } else { self.c().wrapping_add(1) };
                let k = u32::from(v) + u32::from(c1);
                self.setf(
                    SZ53[usize::from(b)]
                        | if v & 0x80 != 0 { FN } else { 0 }
                        | if k > 0xFF { FH | FC } else { 0 }
                        | (SZ53P[usize::from((k & 7) as u8 ^ b)] & FP),
                );
                if rep && b != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    return 21;
                }
                16
            }
            3 => {
                // OUTI OUTD OTIR OTDR
                let v = self.rd(bus, self.hl);
                let b = self.b().wrapping_sub(1);
                self.bc = with_hi(self.bc, b);
                self.wz = self.bc.wrapping_add(step);
                self.io_out(bus, self.bc, v);
                self.hl = self.hl.wrapping_add(step);
                let k = u32::from(v) + u32::from(self.l());
                self.setf(
                    SZ53[usize::from(b)]
                        | if v & 0x80 != 0 { FN } else { 0 }
                        | if k > 0xFF { FH | FC } else { 0 }
                        | (SZ53P[usize::from((k & 7) as u8 ^ b)] & FP),
                );
                if rep && b != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    return 21;
                }
                16
            }
            _ => 8,
        }
    }

    fn exec_ed<B: Bus>(&mut self, bus: &mut B) -> i32 {
        let op = self.fetch_m1(bus);
        if (0xA0..=0xBF).contains(&op) && op & 7 < 4 {
            return self.block_op(bus, op);
        }
        if self.r800 && matches!(op, 0xC1 | 0xC9 | 0xD1 | 0xD9) {
            // MULUB A,r: HL = A * r (플래그는 Q 를 거치지 않고 바로)
            let r = match op {
                0xC1 => hi(self.bc),
                0xC9 => lo(self.bc),
                0xD1 => hi(self.de),
                _ => lo(self.de),
            };
            let v = u16::from(self.a()) * u16::from(r);
            self.hl = v;
            let f = (self.f() & 0x28) | if v != 0 { 0 } else { 0x40 } | u8::from(v & 0xFF00 != 0);
            self.af = with_lo(self.af, f);
            self.r8c = self.r8c.wrapping_add(12); // MULUB 14클럭 (가져오기 2 + 곱 12)
            return 14;
        }
        if self.r800 && matches!(op, 0xC3 | 0xF3) {
            // MULUW HL,rr: DE:HL = HL * rr
            let v = u32::from(self.hl) * u32::from(if op == 0xC3 { self.bc } else { self.sp });
            self.hl = v as u16;
            self.de = (v >> 16) as u16;
            let f = (self.f() & 0x28) | if v != 0 { 0 } else { 0x40 } | u8::from(v >> 16 != 0);
            self.af = with_lo(self.af, f);
            self.r8c = self.r8c.wrapping_add(34); // MULUW 36클럭
            return 36;
        }
        if !(0x40..0x80).contains(&op) {
            return 8; // 정의되지 않은 ED: NOP 2개
        }
        let y = (op >> 3) & 7;
        let (p, q) = (y >> 1, y & 1);
        match op & 7 {
            0 => {
                // IN r,(C) / IN (C)
                let v = self.io_in(bus, self.bc);
                self.wz = self.bc.wrapping_add(1);
                self.setf((self.f() & FC) | SZ53P[usize::from(v)]);
                if y != 6 {
                    self.setr(y, Idx::Hl, v);
                }
                12
            }
            1 => {
                // OUT (C),r / OUT (C),0
                let v = if y == 6 { 0 } else { self.getr(y, Idx::Hl) };
                self.io_out(bus, self.bc, v);
                self.wz = self.bc.wrapping_add(1);
                12
            }
            2 => {
                let v = self.rp(p, Idx::Hl);
                if q != 0 {
                    self.adc16(v);
                } else {
                    self.sbc16(v);
                }
                15
            }
            3 => {
                let a = self.imm16(bus);
                if q != 0 {
                    let v = self.rd16(bus, a);
                    self.set_rp(p, Idx::Hl, v);
                } else {
                    let v = self.rp(p, Idx::Hl);
                    self.wr16(bus, a, v);
                }
                self.wz = a.wrapping_add(1);
                20
            }
            4 => {
                // NEG
                let v = self.a();
                self.set_a(0);
                self.alu(2, v);
                8
            }
            5 => {
                // RETN / RETI
                self.iff1 = self.iff2;
                self.pc = self.pop(bus);
                self.wz = self.pc;
                14
            }
            6 => {
                // IM
                self.im = [0, 0, 1, 2][usize::from(y & 3)];
                self.r8_in(1);
                8
            }
            _ => match y {
                0 => {
                    self.i = self.a();
                    9
                }
                1 => {
                    self.r = self.a();
                    9
                }
                2 | 3 => {
                    let v = if y == 2 { self.i } else { self.r };
                    self.set_a(v);
                    self.setf((self.f() & FC) | SZ53[usize::from(v)] | if self.iff2 { FP } else { 0 });
                    9
                }
                4 => {
                    // RRD
                    let hl = self.hl;
                    let v = self.rd(bus, hl);
                    let a = self.a();
                    self.r8_in(2);
                    self.wr(bus, hl, (a << 4) | (v >> 4));
                    let na = (a & 0xF0) | (v & 0x0F);
                    self.set_a(na);
                    self.wz = hl.wrapping_add(1);
                    self.setf((self.f() & FC) | SZ53P[usize::from(na)]);
                    18
                }
                5 => {
                    // RLD
                    let hl = self.hl;
                    let v = self.rd(bus, hl);
                    let a = self.a();
                    self.r8_in(2);
                    self.wr(bus, hl, (v << 4) | (a & 0x0F));
                    let na = (a & 0xF0) | (v >> 4);
                    self.set_a(na);
                    self.wz = hl.wrapping_add(1);
                    self.setf((self.f() & FC) | SZ53P[usize::from(na)]);
                    18
                }
                _ => 8,
            },
        }
    }

    // ------------------------------------------------ 메인 명령
    fn exec_main<B: Bus>(&mut self, bus: &mut B, op: u8, idx: Idx) -> i32 {
        let mut cyc = i32::from(CYC_MAIN[usize::from(op)]);

        // LD r,r' / LD r,(HL) / LD (HL),r / HALT
        if (0x40..0x80).contains(&op) {
            let (d, s) = ((op >> 3) & 7, op & 7);
            if op == 0x76 {
                self.halted = true;
                if self.halt_ei && !self.iff1 {
                    self.iff1 = true;
                    self.iff2 = true;
                }
                return cyc;
            }
            if s == 6 {
                let a = self.maddr(bus, idx);
                let v = self.rd(bus, a);
                self.setr(d, Idx::Hl, v); // (IX+d)일 때 H/L 은 원래 H/L
            } else if d == 6 {
                let a = self.maddr(bus, idx);
                let v = self.getr(s, Idx::Hl);
                self.wr(bus, a, v);
            } else {
                let v = self.getr(s, idx);
                self.setr(d, idx, v);
            }
            return cyc;
        }
        // ALU A,r
        if (0x80..0xC0).contains(&op) {
            let s = op & 7;
            let v = if s == 6 {
                let a = self.maddr(bus, idx);
                self.rd(bus, a)
            } else {
                self.getr(s, idx)
            };
            self.alu((op >> 3) & 7, v);
            return cyc;
        }
        // 0x00-0x3F 의 INC r / DEC r / LD r,n
        if op < 0x40 {
            let y = (op >> 3) & 7;
            match op & 7 {
                4 => {
                    if y == 6 {
                        let a = self.maddr(bus, idx);
                        let v = self.rd(bus, a);
                        let r = self.inc8(v);
                        self.r8_in(2);
                        self.wr(bus, a, r);
                    } else {
                        let v = self.getr(y, idx);
                        let r = self.inc8(v);
                        self.setr(y, idx, r);
                    }
                    return cyc;
                }
                5 => {
                    if y == 6 {
                        let a = self.maddr(bus, idx);
                        let v = self.rd(bus, a);
                        let r = self.dec8(v);
                        self.r8_in(2);
                        self.wr(bus, a, r);
                    } else {
                        let v = self.getr(y, idx);
                        let r = self.dec8(v);
                        self.setr(y, idx, r);
                    }
                    return cyc;
                }
                6 => {
                    if y == 6 {
                        let a = self.maddr(bus, idx);
                        if idx != Idx::Hl {
                            self.extra -= 3; // LD (IX+d),n = 19
                            if self.r800 {
                                self.r8c = self.r8c.wrapping_sub(1); // R800 은 더 안 씀
                            }
                        }
                        let n = self.imm8(bus);
                        self.wr(bus, a, n);
                    } else {
                        let n = self.imm8(bus);
                        self.setr(y, idx, n);
                    }
                    return cyc;
                }
                _ => {}
            }
        }

        match op {
            0x00 => {}
            0x01 | 0x11 | 0x21 | 0x31 => {
                let v = self.imm16(bus);
                self.set_rp(op >> 4, idx, v);
            }
            0x02 | 0x12 => {
                let ptr = if op == 0x02 { self.bc } else { self.de };
                let a = self.a();
                self.wr(bus, ptr, a);
                self.wz = (ptr.wrapping_add(1) & 0xFF) | (u16::from(a) << 8);
            }
            0x0A | 0x1A => {
                let ptr = if op == 0x0A { self.bc } else { self.de };
                let v = self.rd(bus, ptr);
                self.set_a(v);
                self.wz = ptr.wrapping_add(1);
            }
            0x03 | 0x13 | 0x23 | 0x33 => {
                let v = self.rp(op >> 4, idx).wrapping_add(1);
                self.set_rp(op >> 4, idx, v);
            }
            0x0B | 0x1B | 0x2B | 0x3B => {
                let v = self.rp(op >> 4, idx).wrapping_sub(1);
                self.set_rp(op >> 4, idx, v);
            }
            0x09 | 0x19 | 0x29 | 0x39 => {
                let (h, v) = (self.hlp(idx), self.rp(op >> 4, idx));
                let r = self.add16(h, v);
                self.set_hlp(idx, r);
            }
            0x07 => {
                let a = self.a().rotate_left(1);
                self.set_a(a);
                self.setf((self.f() & (FS | FZ | FP)) | (a & (FX | FY | FC)));
            }
            0x0F => {
                let a0 = self.a();
                let cf = a0 & 1;
                let a = a0.rotate_right(1);
                self.set_a(a);
                self.setf((self.f() & (FS | FZ | FP)) | (a & (FX | FY)) | cf);
            }
            0x17 => {
                let a0 = self.a();
                let cf = a0 >> 7;
                let a = (a0 << 1) | (self.f() & FC);
                self.set_a(a);
                self.setf((self.f() & (FS | FZ | FP)) | (a & (FX | FY)) | cf);
            }
            0x1F => {
                let a0 = self.a();
                let cf = a0 & 1;
                let a = (a0 >> 1) | ((self.f() & FC) << 7);
                self.set_a(a);
                self.setf((self.f() & (FS | FZ | FP)) | (a & (FX | FY)) | cf);
            }
            0x08 => core::mem::swap(&mut self.af, &mut self.af_),
            0x10 => {
                let d = self.imm8(bus) as i8;
                let b = self.b().wrapping_sub(1);
                self.bc = with_hi(self.bc, b);
                if b != 0 {
                    self.r8_jr(self.pc);
                    self.pc = self.pc.wrapping_add(d as u16);
                    self.wz = self.pc;
                    cyc += 5;
                }
            }
            0x18 => {
                let d = self.imm8(bus) as i8;
                self.r8_jr(self.pc);
                self.pc = self.pc.wrapping_add(d as u16);
                self.wz = self.pc;
            }
            0x20 | 0x28 | 0x30 | 0x38 => {
                let d = self.imm8(bus) as i8;
                if self.cond((op >> 3) & 3) {
                    self.r8_jr(self.pc);
                    self.pc = self.pc.wrapping_add(d as u16);
                    self.wz = self.pc;
                    cyc += 5;
                }
            }
            0x22 => {
                let a = self.imm16(bus);
                let v = self.hlp(idx);
                self.wr16(bus, a, v);
                self.wz = a.wrapping_add(1);
            }
            0x2A => {
                let a = self.imm16(bus);
                let v = self.rd16(bus, a);
                self.set_hlp(idx, v);
                self.wz = a.wrapping_add(1);
            }
            0x32 => {
                let a = self.imm16(bus);
                let av = self.a();
                self.wr(bus, a, av);
                self.wz = (a.wrapping_add(1) & 0xFF) | (u16::from(av) << 8);
            }
            0x3A => {
                let a = self.imm16(bus);
                let v = self.rd(bus, a);
                self.set_a(v);
                self.wz = a.wrapping_add(1);
            }
            0x27 => self.daa(),
            0x2F => {
                let a = !self.a();
                self.set_a(a);
                self.setf((self.f() & (FS | FZ | FP | FC)) | FH | FN | (a & (FX | FY)));
            }
            0x37 => {
                let f = self.f();
                self.setf((f & (FS | FZ | FP)) | FC | (((self.q_prev ^ f) | self.a()) & (FX | FY)));
            }
            0x3F => {
                let f = self.f();
                self.setf(((f & (FS | FZ | FP | FC)) | ((f & FC) << 4) | (((self.q_prev ^ f) | self.a()) & (FX | FY))) ^ FC);
            }
            0xC0 | 0xC8 | 0xD0 | 0xD8 | 0xE0 | 0xE8 | 0xF0 | 0xF8 => {
                if self.cond((op >> 3) & 7) {
                    self.pc = self.pop(bus);
                    self.wz = self.pc;
                    cyc += 6;
                }
            }
            0xC1 | 0xD1 | 0xE1 => {
                let v = self.pop(bus);
                self.set_rp((op >> 4) & 3, idx, v);
            }
            0xF1 => self.af = self.pop(bus),
            0xC5 | 0xD5 | 0xE5 => {
                let v = self.rp((op >> 4) & 3, idx);
                self.r8_in(1);
                self.push(bus, v);
            }
            0xF5 => {
                let v = self.af;
                self.r8_in(1);
                self.push(bus, v);
            }
            0xC2 | 0xCA | 0xD2 | 0xDA | 0xE2 | 0xEA | 0xF2 | 0xFA => {
                let a = self.imm16(bus);
                self.wz = a;
                if self.cond((op >> 3) & 7) {
                    self.pc = a;
                    self.r8_jp();
                }
            }
            0xC3 => {
                self.pc = self.imm16(bus);
                self.wz = self.pc;
                self.r8_jp();
            }
            0xC4 | 0xCC | 0xD4 | 0xDC | 0xE4 | 0xEC | 0xF4 | 0xFC => {
                let a = self.imm16(bus);
                self.wz = a;
                if self.cond((op >> 3) & 7) {
                    let pc = self.pc;
                    self.push(bus, pc);
                    self.pc = a;
                    cyc += 7;
                }
            }
            0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                let n = self.imm8(bus);
                self.alu((op >> 3) & 7, n);
            }
            0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => {
                let pc = self.pc;
                self.r8_in(1);
                self.push(bus, pc);
                self.pc = u16::from(op & 0x38);
                self.wz = self.pc;
            }
            0xC9 => {
                self.pc = self.pop(bus);
                self.wz = self.pc;
            }
            0xCB => {
                return if idx == Idx::Hl { self.exec_cb(bus) } else { self.exec_idx_cb(bus, idx) };
            }
            0xCD => {
                let a = self.imm16(bus);
                let pc = self.pc;
                self.push(bus, pc);
                self.pc = a;
                self.wz = a;
            }
            0xD3 => {
                let n = self.imm8(bus);
                let a = self.a();
                self.io_out(bus, (u16::from(a) << 8) | u16::from(n), a);
                self.wz = u16::from(n.wrapping_add(1)) | (u16::from(a) << 8);
            }
            0xDB => {
                let n = self.imm8(bus);
                let port = (u16::from(self.a()) << 8) | u16::from(n);
                let v = self.io_in(bus, port);
                self.set_a(v);
                self.wz = port.wrapping_add(1);
            }
            0xD9 => {
                core::mem::swap(&mut self.bc, &mut self.bc_);
                core::mem::swap(&mut self.de, &mut self.de_);
                core::mem::swap(&mut self.hl, &mut self.hl_);
            }
            0xE3 => {
                let sp = self.sp;
                let t = self.rd16(bus, sp);
                let v = self.hlp(idx);
                self.wr16(bus, sp, v);
                self.set_hlp(idx, t);
                self.wz = t;
            }
            0xE9 => {
                self.pc = self.hlp(idx);
                self.r8_jp();
            }
            0xEB => core::mem::swap(&mut self.de, &mut self.hl), // DD/FD 영향 없음
            0xF3 => {
                self.r8_in(1);
                self.iff1 = false;
                self.iff2 = false;
            }
            0xFB => {
                self.iff1 = true;
                self.iff2 = true;
                self.ei_delay = true;
            }
            0xF9 => self.sp = self.hlp(idx),
            _ => {}
        }
        cyc
    }

    fn accept_int<B: Bus>(&mut self, bus: &mut B) -> i32 {
        self.halted = false;
        self.iff1 = false;
        self.iff2 = false;
        self.inc_r();
        self.extra += i32::from(self.m1_wait);
        let pc = self.pc;
        self.r8_in(if self.im == 2 { 10 } else { 4 });
        self.push(bus, pc);
        if self.im == 2 {
            let v = (u16::from(self.i) << 8) | u16::from(self.int_vec);
            self.pc = self.rd16(bus, v);
            self.wz = self.pc;
            return 19;
        }
        // IM 1, 그리고 0xFF(RST 38h)를 받은 IM 0
        self.pc = 0x0038;
        self.wz = self.pc;
        13
    }

    /// 명령 1개(또는 인터럽트 수락, HALT 중 1사이클)를 실행하고 소비 T-state 를 돌려준다.
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> u32 {
        if let Some((line, vec)) = bus.begin(self.cycles, self.sp) {
            self.int_line = line;
            self.int_vec = vec;
        }
        self.extra = 0;
        self.q_prev = self.q;
        self.q = 0;
        let cyc = if self.int_line && self.iff1 && !self.ei_delay {
            self.accept_int(bus)
        } else {
            self.ei_delay = false;
            if self.halted {
                self.inc_r();
                self.extra += i32::from(self.m1_wait);
                4
            } else {
                let mut op = self.fetch_m1(bus);
                let mut idx = Idx::Hl;
                let mut cyc = 0;
                while op == 0xDD || op == 0xFD {
                    idx = if op == 0xDD { Idx::Ix } else { Idx::Iy };
                    cyc += 4;
                    op = self.fetch_m1(bus);
                }
                cyc + if op == 0xED { self.exec_ed(bus) } else { self.exec_main(bus, op, idx) }
            }
        };
        let cyc = (cyc + self.extra) as u32;
        self.cycles += Cycles::new(u64::from(cyc));
        if let Some(sw) = bus.cpu_switch() {
            if let Some(r) = sw.r800 {
                self.r800 = r;
                self.r8c = 0;
                self.r8_page = -1;
            }
            self.r8_delay = sw.delay;
        }
        cyc
    }

    /// 명령을 이어 실행: 적어도 1개, `cycles`가 `end` 이상이거나 [`Bus::deadline`](명령마다 다시 읽음) 이상이 되면 돌아온다.
    /// 도중에 R800 전환이 일어나면 바로 돌아온다(기계가 시간 환산을 바꾸게). 반환: 마지막 명령의 클럭 수.
    /// 9.0.23 `z80_run(z, end, &sched.next)` 와 같음.
    pub fn run<B: Bus>(&mut self, bus: &mut B, end: Cycles) -> u32 {
        let r = self.r800;
        loop {
            let t = self.step(bus);
            if !(self.cycles < end && self.cycles < bus.deadline() && self.r800 == r) {
                return t;
            }
        }
    }
}

impl crate::state::Field for Z80 {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; af, bc, de, hl, ix, iy, sp, wz, af_, bc_, de_, hl_, pc, i, r, iff1, iff2, im, halted, halt_ei, ei_delay, q, q_prev, r800, int_line, int_vec, m1_wait, r8c, r8_page, r8_delay, extra, cycles);
        v.leave();
    }
}

