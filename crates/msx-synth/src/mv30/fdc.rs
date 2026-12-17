// made in Kim.T.W. 수정일 : 2026-12-13
//! 플로피 제어기 — NEC uPD765 / uPD72068 (MV-30 의 시스템 디스크 읽기). gearmulator `framework/hardwareLib/upd765.cpp`·`floppyImage.cpp` 이식 (GPL-3.0).
//!
//! 펌웨어가 보는 높이만 흉내 낸다: FIFO 의 명령·결과 주고받기, 주 상태 레지스터, 인터럽트·DMA 요청 선, TC, 드라이브 READY.
//! MFM·회전은 없다. 섹터는 바이트로 건네되 선 속도(2DD 250 kbit/s = 바이트당 32 µs)에 맞춰 DRQ 를 올린다.
//! 되는 명령: SPECIFY · SENSE DRIVE STATUS · RECALIBRATE · SEEK · SENSE INTERRUPT STATUS · READ ID · READ DATA (여러 섹터·양면, TC 로 끝),
//! uPD7206x 보조 명령(상태 포트 쓰기). 나머지는 잘못된 명령(ST0 0x80). 드라이브 하나, 읽기만.
//!
//! 디스크 이미지(720 KiB, 실린더 × 2 면 × 9 섹터 × 512)는 들고 있지 않고 부를 때 빌린다 (`disk`).
//! 원본의 콜백 대신: IRQ 는 [`Fdc::irq`] 와 "내려간 적 있음"([`Fdc::take_irq_fell`]), DMA 는 [`Fdc::advance`] 의 받는 함수.

/// 면 수
pub const HEADS: u32 = 2;
/// 섹터 크기
pub const SECTOR_SIZE: usize = 512;
/// 2DD 트랙당 섹터
pub const SECTORS_DD: u32 = 9;
/// MV-30 시스템 디스크 크기 (80 실린더 2DD)
pub const DISK_SIZE: usize = 80 * 2 * 9 * 512;

const MAX_SECTOR: usize = 4096;
const MSR_DRIVE_BUSY0: u8 = 0x01;
const MSR_COMMAND_BUSY: u8 = 0x10;
const MSR_EXEC_MODE: u8 = 0x20;
const MSR_DATA_INPUT: u8 = 0x40;
const MSR_REQUEST: u8 = 0x80;

const ST0_NOT_READY: u8 = 0x08;
const ST0_SEEK_END: u8 = 0x20;
const ST0_FAIL: u8 = 0x40;
const ST0_INVALID: u8 = 0x80;
const ST1_NO_DATA: u8 = 0x04;
const ST1_END_OF_CYLINDER: u8 = 0x80;
const ST2_WRONG_CYLINDER: u8 = 0x10;
const ST3_TWO_SIDE: u8 = 0x08;
const ST3_TRACK0: u8 = 0x10;
const ST3_READY: u8 = 0x20;
const ST3_WRITE_PROTECTED: u8 = 0x40;

/// 한 걸음과 안정 시간 (넉넉히 — 펌웨어는 인터럽트를 기다린다)
const SEEK_MICROSECONDS: u64 = 2000;

/// 디스크 이미지 실린더 수 (40~84 가 아니면 0 = 못 씀)
pub fn cylinders(disk: &[u8]) -> u32 {
    let cyl = HEADS as usize * SECTORS_DD as usize * SECTOR_SIZE;
    if disk.is_empty() || !disk.len().is_multiple_of(cyl) {
        return 0;
    }
    let c = (disk.len() / cyl) as u32;
    if (40..=84).contains(&c) { c } else { 0 }
}

/// 디스크 머리의 이름 (0x20 부터, 예: "MV-30 System Disk Ver.1.0")
pub fn label(disk: &[u8], out: &mut [u8; 32]) -> usize {
    out.fill(b' ');
    if disk.len() < 0x40 {
        return 0;
    }
    let mut n = 0;
    for &b in &disk[0x20..0x40] {
        if b == 0 {
            break;
        }
        out[n] = if (0x20..0x7f).contains(&b) { b } else { b' ' };
        n += 1;
    }
    while n > 0 && out[n - 1] == b' ' {
        n -= 1;
    }
    n
}

fn read_sector(disk: &[u8], c: u8, h: u8, r: u8, out: &mut [u8], size: usize) -> bool {
    let cyl = cylinders(disk);
    if cyl == 0 || u32::from(c) >= cyl || u32::from(h) >= HEADS || r < 1 || u32::from(r) > SECTORS_DD || size != SECTOR_SIZE {
        return false;
    }
    let off = ((usize::from(c) * HEADS as usize + usize::from(h)) * SECTORS_DD as usize + usize::from(r - 1)) * SECTOR_SIZE;
    out[..SECTOR_SIZE].copy_from_slice(&disk[off..off + SECTOR_SIZE]);
    true
}

fn command_length(op: u8) -> usize {
    match op & 0x1f {
        0x03 => 3,
        0x04 => 2,
        0x07 => 2,
        0x08 => 1,
        0x0f => 3,
        0x0a => 2,
        0x06 | 0x0c => 9,
        _ => 1,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Command,
    Execute,
    Result,
}

/// DMA 쪽이 바이트를 받았나 ([`Fdc::advance`])
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Taken {
    /// 안 받음 (DRQ 가 선 채로 남는다)
    No,
    /// 받음
    Yes,
    /// 받았고 DMA 수가 끝남 (TC 펄스)
    Last,
}

/// 제어기 한 개 (드라이브 하나)
#[derive(Clone)]
pub struct Fdc {
    states_per_us: u32,
    phase: Phase,
    command: [u8; 9],
    command_length: usize,
    result: [u8; 7],
    result_length: usize,
    result_pos: usize,
    irq: bool,
    irq_fell: bool,
    drq: bool,
    tc: bool,
    ready: bool,
    non_dma: bool,
    pcn: u8,
    st0: u8,
    st1: u8,
    st2: u8,
    st0_filled: bool,
    drive_busy: bool,
    seek_pending: bool,
    pending_at: u64,
    seek_target: u8,
    now: u64,
    sector: [u8; MAX_SECTOR],
    sector_size: usize,
    sector_pos: usize,
    byte_states: u32,
    byte_acc: u32,
    data_byte: u8,
    sectors_read: u32,
}

impl Fdc {
    /// `states_per_us` = CPU 상태 수 / µs, `bits_per_second` = 처음 선 속도
    pub const fn new(states_per_us: u32, bits_per_second: u32) -> Self {
        Self {
            states_per_us,
            phase: Phase::Command,
            command: [0; 9],
            command_length: 0,
            result: [0; 7],
            result_length: 0,
            result_pos: 0,
            irq: false,
            irq_fell: false,
            drq: false,
            tc: false,
            ready: false,
            non_dma: false,
            pcn: 0,
            st0: 0,
            st1: 0,
            st2: 0,
            st0_filled: false,
            drive_busy: false,
            seek_pending: false,
            pending_at: 0,
            seek_target: 0,
            now: 0,
            sector: [0; MAX_SECTOR],
            sector_size: 0,
            sector_pos: 0,
            byte_states: (states_per_us as u64 * 8_000_000 / bits_per_second as u64) as u32,
            byte_acc: 0,
            data_byte: 0,
            sectors_read: 0,
        }
    }

    /// 선 속도 (바이트 한 개 = 비트 칸 8 개)
    pub fn set_data_rate(&mut self, bits_per_second: u32) {
        self.byte_states = (u64::from(self.states_per_us) * 8_000_000 / u64::from(bits_per_second)) as u32;
    }

    /// RESET 핀
    pub fn reset(&mut self) {
        self.phase = Phase::Command;
        self.command_length = 0;
        self.result_length = 0;
        self.result_pos = 0;
        self.tc = false;
        self.non_dma = false;
        self.pcn = 0;
        self.st0 = 0;
        self.st1 = 0;
        self.st2 = 0;
        self.st0_filled = false;
        self.drive_busy = false;
        self.seek_pending = false;
        self.sector_size = 0;
        self.sector_pos = 0;
        self.byte_acc = 0;
        self.set_irq(false);
        self.drq = false;
    }

    /// 드라이브 READY 입력
    pub fn set_ready(&mut self, ready: bool) {
        self.ready = ready;
    }

    pub fn irq(&self) -> bool {
        self.irq
    }

    /// IRQ 가 높았다가 내려간 적이 있으면 `true` (가져가며 지움)
    pub fn take_irq_fell(&mut self) -> bool {
        core::mem::take(&mut self.irq_fell)
    }

    /// 지금까지 읽은 섹터 수
    pub fn sectors_read(&self) -> u32 {
        self.sectors_read
    }

    /// 지금 헤드 실린더
    pub fn present_cylinder(&self) -> u8 {
        self.pcn
    }

    fn set_irq(&mut self, v: bool) {
        if self.irq && !v {
            self.irq_fell = true;
        }
        self.irq = v;
    }

    /// 주 상태 레지스터
    pub fn read_status(&self) -> u8 {
        let mut msr = if self.drive_busy { MSR_DRIVE_BUSY0 } else { 0 };
        match self.phase {
            Phase::Command => {
                msr |= MSR_REQUEST;
                if self.command_length != 0 {
                    msr |= MSR_COMMAND_BUSY;
                }
            }
            Phase::Execute => {
                msr |= MSR_COMMAND_BUSY;
                if self.non_dma {
                    msr |= MSR_EXEC_MODE;
                }
                if self.drq && self.non_dma {
                    msr |= MSR_REQUEST | MSR_DATA_INPUT;
                }
            }
            Phase::Result => msr |= MSR_REQUEST | MSR_DATA_INPUT | MSR_COMMAND_BUSY,
        }
        msr
    }

    /// uPD7206x 보조 명령 (상태 포트 쓰기)
    pub fn write_aux_command(&mut self, v: u8) {
        match v {
            0x36 => {
                self.reset();
                return;
            }
            0x34 | 0x35 => return,
            _ => {}
        }
        match v & 0x0f {
            0x03 | 0x07 | 0x0b => {
                const RATES: [u32; 4] = [250_000, 500_000, 600_000, 300_000];
                self.set_data_rate(RATES[usize::from(v >> 6)]);
                self.result_bytes(&[ST0_INVALID]);
            }
            0x0e | 0x0f => self.result_bytes(&[ST0_INVALID]),
            _ => {}
        }
    }

    /// FIFO 읽기
    pub fn read_fifo(&mut self) -> u8 {
        self.set_irq(false);
        match self.phase {
            Phase::Result => {
                let v = self.result[self.result_pos];
                self.result_pos += 1;
                if self.result_pos >= self.result_length {
                    self.phase = Phase::Command;
                    self.result_length = 0;
                    self.result_pos = 0;
                }
                v
            }
            Phase::Execute if self.drq && self.non_dma => self.dma_read(),
            _ => 0xff,
        }
    }

    /// FIFO 쓰기 (`disk` = 디스크 이미지, 읽기 명령이 첫 섹터를 꺼낸다)
    pub fn write_fifo(&mut self, disk: &[u8], v: u8) {
        self.set_irq(false);
        if self.phase != Phase::Command {
            return;
        }
        self.command[self.command_length] = v;
        self.command_length += 1;
        if self.command_length < command_length(self.command[0]) {
            return;
        }
        self.execute(disk);
        self.command_length = 0;
    }

    fn result_bytes(&mut self, bytes: &[u8]) {
        self.result_length = bytes.len();
        self.result[..bytes.len()].copy_from_slice(bytes);
        self.result_pos = 0;
        self.phase = Phase::Result;
    }

    fn execute(&mut self, disk: &[u8]) {
        let unit = self.command[1] & 0x07;
        match self.command[0] & 0x1f {
            0x03 => {
                self.non_dma = self.command[2] & 1 != 0;
                self.phase = Phase::Command;
                self.result_length = 0;
            }
            0x04 => {
                let mut st3 = unit | ST3_TWO_SIDE | ST3_WRITE_PROTECTED;
                if self.ready {
                    st3 |= ST3_READY;
                }
                if self.pcn == 0 {
                    st3 |= ST3_TRACK0;
                }
                self.result_bytes(&[st3]);
            }
            0x07 | 0x0f => {
                self.st0 = unit;
                if !self.ready {
                    self.st0 |= ST0_NOT_READY | ST0_FAIL | ST0_SEEK_END;
                    self.st0_filled = true;
                    self.phase = Phase::Command;
                    self.set_irq(true);
                    return;
                }
                self.seek_target = if self.command[0] & 0x1f == 0x07 { 0 } else { self.command[2] };
                self.drive_busy = true;
                self.seek_pending = true;
                self.pending_at = self.now + SEEK_MICROSECONDS * u64::from(self.states_per_us);
                self.phase = Phase::Command;
                self.result_length = 0;
            }
            0x08 => {
                if self.st0_filled {
                    self.st0_filled = false;
                    self.drive_busy = false;
                    let (a, b) = (self.st0, self.pcn);
                    self.result_bytes(&[a, b]);
                } else {
                    self.result_bytes(&[ST0_INVALID]);
                }
            }
            0x0a => {
                self.st0 = unit;
                if !self.ready {
                    self.st0 |= ST0_NOT_READY | ST0_FAIL;
                }
                let r = [self.st0, 0, 0, self.pcn, (unit >> 2) & 1, 1, 2];
                self.result_bytes(&r);
                self.set_irq(true);
            }
            0x06 | 0x0c => self.begin_read(disk),
            _ => self.result_bytes(&[ST0_INVALID]),
        }
    }

    fn begin_read(&mut self, disk: &[u8]) {
        self.st0 = self.command[1] & 0x07;
        self.st1 = 0;
        self.st2 = 0;
        self.tc = false;
        if !self.ready || cylinders(disk) == 0 {
            self.st0 |= ST0_NOT_READY | ST0_FAIL;
            self.finish_read(false);
            return;
        }
        if self.command[2] != self.pcn {
            // 헤드가 ID 가 말하는 자리에 없다
            self.st0 |= ST0_FAIL;
            self.st1 |= ST1_NO_DATA;
            self.st2 |= ST2_WRONG_CYLINDER;
            self.finish_read(false);
            return;
        }
        self.sector_size = (128usize << (self.command[5] & 7)).min(MAX_SECTOR);
        if !self.load_sector(disk) {
            self.st0 |= ST0_FAIL;
            self.st1 |= ST1_NO_DATA;
            self.finish_read(false);
            return;
        }
        self.phase = Phase::Execute;
        self.byte_acc = 0;
    }

    fn multi_track(&self) -> bool {
        self.command[0] & 0x80 != 0
    }

    fn next_sector_id(&mut self) {
        if self.command[4] != self.command[6] {
            self.command[4] = self.command[4].wrapping_add(1);
            return;
        }
        self.command[4] = 1;
        if self.multi_track() && self.command[3] & 1 == 0 {
            self.command[3] |= 1;
            self.command[1] |= 0x04;
            return;
        }
        if self.multi_track() {
            self.command[3] &= !1;
            self.command[1] &= !0x04;
        }
        self.command[2] = self.command[2].wrapping_add(1);
    }

    fn load_sector(&mut self, disk: &[u8]) -> bool {
        self.sector_pos = 0;
        let head = self.command[3] & 1;
        if !read_sector(disk, self.command[2], head, self.command[4], &mut self.sector, self.sector_size) {
            return false;
        }
        self.sectors_read += 1;
        true
    }

    fn finish_read(&mut self, by_tc: bool) {
        // 호스트가 끝내지 않고 EOT 에 닿으면 실린더 끝으로 알린다 (실물과 같이)
        if !by_tc && self.st0 & ST0_FAIL == 0 && self.command[4] == self.command[6] {
            self.st0 |= ST0_FAIL;
            self.st1 |= ST1_END_OF_CYLINDER;
        }
        self.drq = false;
        let r = [self.st0, self.st1, self.st2, self.command[2], self.command[3], self.command[4], self.command[5]];
        self.result_bytes(&r);
        self.set_irq(true);
    }

    /// DMA 받음: DRQ 가 알린 바이트를 건넨다
    pub fn dma_read(&mut self) -> u8 {
        if !self.drq {
            return 0xff;
        }
        self.drq = false;
        self.data_byte
    }

    /// TC 핀 (높음 = 켬)
    pub fn set_terminal_count(&mut self, tc: bool) {
        let rising = !self.tc && tc;
        self.tc = tc;
        if rising && self.phase == Phase::Execute {
            // 호스트가 끝냄. 지금 섹터를 다 읽었으면 다음 ID 를 알린다
            if self.sector_pos >= self.sector_size {
                self.next_sector_id();
            }
            self.finish_read(true);
        }
    }

    /// 시간이 `states` 만큼 지났다. 선 시간이 된 바이트마다 DRQ 를 올리고 `dma` 에 준다 (`tc_line` = 펌웨어 TC 선의 지금 값).
    pub fn advance(&mut self, disk: &[u8], states: u32, tc_line: bool, dma: &mut dyn FnMut(u8) -> Taken) {
        self.now += u64::from(states);
        if self.seek_pending && self.now >= self.pending_at {
            self.seek_pending = false;
            self.pcn = self.seek_target;
            self.st0 |= ST0_SEEK_END;
            self.st0_filled = true;
            self.set_irq(true);
        }
        if self.phase != Phase::Execute {
            return;
        }
        self.byte_acc += states;
        while self.byte_acc >= self.byte_states && !self.drq && self.phase == Phase::Execute {
            self.byte_acc -= self.byte_states;
            if self.sector_pos >= self.sector_size {
                // 섹터 끝: EOT 까지 다음 섹터 (양면이면 0 면 EOT 다음은 1 면 1 섹터)
                if self.command[4] == self.command[6] && !(self.multi_track() && self.command[3] & 1 == 0) {
                    self.finish_read(false);
                    return;
                }
                self.next_sector_id();
                if !self.load_sector(disk) {
                    self.st0 |= ST0_FAIL;
                    self.st1 |= ST1_NO_DATA;
                    self.finish_read(false);
                    return;
                }
            }
            self.data_byte = self.sector[self.sector_pos];
            self.sector_pos += 1;
            self.drq = true;
            match dma(self.data_byte) {
                Taken::No => {}
                Taken::Yes => self.drq = false,
                Taken::Last => {
                    self.drq = false;
                    // DMA 제어기가 EOP 를 주듯 TC 펄스
                    self.set_terminal_count(true);
                    self.set_terminal_count(tc_line);
                }
            }
        }
    }
}

