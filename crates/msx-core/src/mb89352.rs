// made in Kim.T.W. 수정일 : 2026-12-07
//! MB89352 SCSI 프로토콜 제어기 + SCSI 하드 디스크 (ID 0) — 9.0.23 `src/mb89352.c`·`mb89352.h` 이식 (MEGA-SCSI·WAVE-SCSI 카트리지).
//!
//! 레지스터 0x0~0xE (BDID·SCTL·SCMD·INTS·PSNS·SSTS·SERR·PCTL·MBC·DREG·TEMP·TCH·TCM·TCL), 이니시에이터 전용.
//! 고르기(Select), 명령·자료·상태·메시지 단계, 하드웨어 전송(Transfer), ACK/REQ 직접 조작, ATN, 버스 리셋.
//! 섹터는 9.0.23 처럼 IDE 장치의 콜백·크기를 그대로 쓴다: 여기서는 [`ScsiMedia`] (시험은 메모리 디스크, 기계는 [`IdeMedia`] =
//! `Ide.dev[0]` 의 있음·섹터 수 + `ide_io[0]` 저장소).
//!
//! 정지(stall) 가능성: 9.0.23 구조는 명령 실행(`dev_execute`)·다음 덩이(`dev_data_in/out`)에서 섹터를 **그 자리에서** 읽고 쓴다
//! (`read_sectors` 가 한 번에 32 섹터). 그래서 `try_read` 가 `None`(아직 안 옴)일 때 REQ 를 쥐고 기다리는 길은 이 이식에 없다 —
//! 비동기 블록 경로에서는 [`SectorIo::read`] 가 동기로 답하는 저장소(메모리·즉시 읽기)에서만 정확하다. 셸 연결 방법은 보고서 참고.

use crate::ide::SectorIo;
use crate::state::{Field, Visit};

const R_BDID: usize = 0;
const R_SCTL: usize = 1;
const R_SCMD: usize = 2;
const R_INTS: usize = 4;
const R_PSNS: usize = 5;
const R_SDGC: usize = 5;
const R_SSTS: usize = 6;
const R_SERR: usize = 7;
const R_PCTL: usize = 8;
const R_MBC: usize = 9;
const R_DREG: usize = 10;
const R_TEMP: usize = 11;
const R_TCH: usize = 12;
const R_TCM: usize = 13;
const R_TCL: usize = 14;
const R_TEMPWR: usize = 13;
const R_FIXPCTL: usize = 14;

const P_IO: u8 = 0x01;
const P_CD: u8 = 0x02;
const P_MSG: u8 = 0x04;
const P_BSY: u8 = 0x08;
const P_ATN: u8 = 0x20;
const P_ACK: u8 = 0x40;
const P_REQ: u8 = 0x80;
const P_DATAIN: u8 = P_IO;
const P_DATAOUT: u8 = 0;
const P_COMMAND: u8 = P_CD;
const P_STATUS: u8 = P_CD | P_IO;
const P_MSGIN: u8 = P_MSG | P_CD | P_IO;
const P_MSGOUT: u8 = P_MSG | P_CD;

const I_RESET: u8 = 0x01;
const I_TIMEOUT: u8 = 0x04;
const I_SERVICE: u8 = 0x08;
const I_COMPLETE: u8 = 0x10;
const I_DISCONN: u8 = 0x20;

const C_BUSREL: u8 = 0x00;
const C_SELECT: u8 = 0x20;
const C_RSTATN: u8 = 0x40;
const C_SETATN: u8 = 0x60;
const C_XFER: u8 = 0x80;
const C_RSTACK: u8 = 0xC0;
const C_SETACK: u8 = 0xE0;
const C_MASK: u8 = 0xE0;

const PH_UNDEF: u8 = 0;
const PH_FREE: u8 = 1;
const PH_COMMAND: u8 = 2;
const PH_EXEC: u8 = 3;
const PH_DATAIN: u8 = 4;
const PH_DATAOUT: u8 = 5;
const PH_STATUS: u8 = 6;
const PH_MSGOUT: u8 = 7;
const PH_MSGIN: u8 = 8;

const SENSE_NOMEDIUM: u32 = 0x02_3A00;
const SENSE_READERR: u32 = 0x03_1100;
const SENSE_WRFAULT: u32 = 0x04_0300;
const SENSE_BADCMD: u32 = 0x05_2000;
const SENSE_BADLBA: u32 = 0x05_2100;
const SENSE_BADLUN: u32 = 0x05_2500;
const SENSE_WRPROT: u32 = 0x07_2700;
const SENSE_INITERR: u32 = 0x0B_4800;

/// 자료 버퍼 바이트 수 (9.0.23 `SPC_BUF`)
pub const SPC_BUF: usize = 0x4000;
const BUF_BLOCKS: u32 = (SPC_BUF / 512) as u32;

/// SCSI 하드 디스크가 보는 저장소 (9.0.23 `IDE *d` 의 `present`·`sectors`·`rd`·`wr`)
pub trait ScsiMedia {
    /// 9.0.23 `present(d)`: 장치 있음 + 섹터 수 0 아님 + 읽기 콜백 있음
    fn present(&self) -> bool;
    fn sectors(&self) -> u32;
    /// 섹터 하나 읽기 (`true` = 성공, 9.0.23 콜백 반환 0)
    fn read(&mut self, lba: u32, buf: &mut [u8]) -> bool;
    /// 쓰기 콜백이 있는가 (9.0.23 `d->wr` — 없으면 읽기 전용: WRITE PROTECTED)
    fn writable(&self) -> bool;
    /// 섹터 하나 쓰기 (`true` = 성공)
    fn write(&mut self, lba: u32, buf: &[u8]) -> bool;
}

/// 기계의 IDE 마스터 장치 + 저장소를 [`ScsiMedia`] 로 (9.0.23 은 같은 `IDE` 구조체를 그대로 넘김)
pub struct IdeMedia<'a> {
    pub present: bool,
    pub sectors: u32,
    pub io: &'a mut dyn SectorIo,
    /// 쓰기가 있었다 (`Ide.dev[0].dirty` 로 되돌려 줌)
    pub dirty: bool,
}

impl ScsiMedia for IdeMedia<'_> {
    fn present(&self) -> bool {
        self.present && self.sectors != 0
    }
    fn sectors(&self) -> u32 {
        self.sectors
    }
    fn read(&mut self, lba: u32, buf: &mut [u8]) -> bool {
        <&mut [u8; 512]>::try_from(buf).is_ok_and(|b| self.io.read(lba, b))
    }
    fn writable(&self) -> bool {
        self.io.writable()
    }
    fn write(&mut self, lba: u32, buf: &[u8]) -> bool {
        let ok = <&[u8; 512]>::try_from(buf).is_ok_and(|b| self.io.write(lba, b));
        if ok {
            self.dirty = true;
        }
        ok
    }
}

/// MB89352 (9.0.23 `MB89352`)
#[derive(Clone, Debug)]
pub struct Mb89352 {
    pub regs: [u8; 16],
    pub buf: [u8; SPC_BUF],
    pub cdb: [u8; 12],
    pub phase: u8,
    pub next_phase: u8,
    pub my_id: u8,
    pub target_id: u8,
    pub rst: u8,
    pub atn: u8,
    pub enabled: u8,
    pub busy: u8,
    pub xfer: u8,
    pub msgin: i32,
    pub counter: i32,
    pub cdb_idx: u32,
    pub buf_idx: u32,
    pub block_counter: u32,
    pub tc: u32,
    /// 하드 디스크(목표 장치)
    pub cur_sector: u32,
    pub cur_len: u32,
    pub keycode: u32,
    pub message: u8,
    pub lun: u8,
}

impl Default for Mb89352 {
    fn default() -> Self {
        Self::new()
    }
}

impl Mb89352 {
    /// 0 으로 채우고 `spc_reset(.., 1)`
    pub fn new() -> Self {
        let mut s = Self {
            regs: [0; 16],
            buf: [0; SPC_BUF],
            cdb: [0; 12],
            phase: 0,
            next_phase: 0,
            my_id: 0,
            target_id: 0,
            rst: 0,
            atn: 0,
            enabled: 0,
            busy: 0,
            xfer: 0,
            msgin: 0,
            counter: 0,
            cdb_idx: 0,
            buf_idx: 0,
            block_counter: 0,
            tc: 0,
            cur_sector: 0,
            cur_len: 0,
            keycode: 0,
            message: 0,
            lun: 0,
        };
        s.reset(true);
        s
    }

    // ---------------- SCSI 하드 디스크 (ID 0) ----------------
    fn dev_bus_reset(&mut self) {
        self.keycode = 0;
    }

    fn check_addr(&mut self, d: &mut dyn ScsiMedia) -> bool {
        if !d.present() {
            self.keycode = SENSE_NOMEDIUM;
            return false;
        }
        if self.cur_len > 0 && self.cur_sector.wrapping_add(self.cur_len) <= d.sectors() {
            return true;
        }
        self.keycode = SENSE_BADLBA;
        false
    }

    /// 읽기: 반환 = 바이트 수. 9.0.23 은 `counter = cur_len * 512` (남은 전부)를 돌려주는데, 버퍼가 32 섹터(`SPC_BUF`)라
    /// 33 섹터 이상이면 버퍼 밖을 읽게 된다 — 여기서는 이번에 채운 덩이(`n * 512`)만 돌려준다 (32 섹터 이하는 9.0.23 과 같음).
    fn read_sectors(&mut self, d: &mut dyn ScsiMedia, blocks: &mut u32) -> u32 {
        let n = self.cur_len.min(BUF_BLOCKS);
        let counter = n * 512;
        for i in 0..n as usize {
            if !d.read(self.cur_sector, &mut self.buf[i * 512..i * 512 + 512]) {
                *blocks = 0;
                self.keycode = SENSE_READERR;
                return 0;
            }
            self.cur_sector = self.cur_sector.wrapping_add(1);
            self.cur_len -= 1;
        }
        *blocks = self.cur_len;
        counter
    }

    fn write_sectors(&mut self, d: &mut dyn ScsiMedia, blocks: &mut u32) -> u32 {
        let n = self.cur_len.min(BUF_BLOCKS);
        for i in 0..n as usize {
            if !d.writable() || !d.write(self.cur_sector, &self.buf[i * 512..i * 512 + 512]) {
                self.keycode = SENSE_WRFAULT;
                *blocks = 0;
                return 0;
            }
            self.cur_sector = self.cur_sector.wrapping_add(1);
            self.cur_len -= 1;
        }
        let tmp = self.cur_len.min(BUF_BLOCKS);
        *blocks = self.cur_len - tmp;
        tmp * 512
    }

    fn dev_data_in(&mut self, d: &mut dyn ScsiMedia, blocks: &mut u32) -> u32 {
        if self.cdb[0] == 0x28 {
            let c = self.read_sectors(d, blocks);
            if c != 0 {
                return c;
            }
        }
        *blocks = 0;
        0
    }

    fn dev_data_out(&mut self, d: &mut dyn ScsiMedia, blocks: &mut u32) -> u32 {
        if self.cdb[0] == 0x2A {
            return self.write_sectors(d, blocks);
        }
        *blocks = 0;
        0
    }

    fn inquiry(&mut self) -> u32 {
        let len = self.cur_len;
        if len == 0 {
            return 0;
        }
        // 제조사 8 + 제품 16 + 판 4 — 9.0.23 은 C 문자열(끝 NUL 포함 28 바이트)을 그대로 복사
        const ID: [u8; 28] = *b"X86MSX  SCSI Harddisk  010a\0";
        self.buf[..56].fill(0);
        self.buf[2] = 2;
        self.buf[3] = 2;
        self.buf[4] = 51;
        self.buf[8..36].copy_from_slice(&ID);
        self.buf[36..56].fill(b' ');
        len.min(56)
    }

    fn mode_sense(&mut self, d: &mut dyn ScsiMedia) -> u32 {
        if self.cur_len > 0 && self.cdb[2] == 3 {
            let total = if d.present() { d.sectors() } else { 0 };
            let mut size: u32 = 4 + 24;
            self.buf[2..36].fill(0);
            self.buf[1] = if total != 0 { 0x00 } else { 0x70 };
            self.buf[3] = 8;
            let mut b = 4;
            if self.cdb[1] & 0x08 == 0 {
                self.buf[b + 1] = (total >> 16) as u8;
                self.buf[b + 2] = (total >> 8) as u8;
                self.buf[b + 3] = total as u8;
                self.buf[b + 6] = 2;
                b += 8;
                size += 8;
            }
            self.buf[b] = 3;
            self.buf[b + 1] = 0x16;
            self.buf[b + 3] = 8;
            self.buf[b + 11] = 64;
            self.buf[b + 12] = 2;
            self.buf[b + 20] = 0x80;
            self.buf[0] = (size - 1) as u8;
            return self.cur_len.min(size);
        }
        self.keycode = SENSE_BADCMD;
        0
    }

    fn request_sense(&mut self) -> u32 {
        let len = self.cur_len;
        let k = self.keycode;
        self.keycode = 0;
        self.buf[1..18].fill(0);
        if len == 0 {
            return 0; // SCSI-2: 길이 0이면 보낼 것 없음
        }
        self.buf[0] = 0x70;
        self.buf[2] = (k >> 16) as u8;
        self.buf[7] = 10;
        self.buf[12] = (k >> 8) as u8;
        self.buf[13] = k as u8;
        len.min(18)
    }

    /// 명령 실행: 반환 = 보낼·받을 바이트 수, `phase` = 다음 단계
    fn dev_execute(&mut self, d: &mut dyn ScsiMedia, phase: &mut u8, blocks: &mut u32) -> u32 {
        let c = self.cdb;
        self.message = 0;
        *phase = PH_STATUS;
        *blocks = 0;
        if ((c[1] & 0xE0) != 0 || self.lun != 0) && c[0] != 0x03 && c[0] != 0x12 {
            self.keycode = SENSE_BADLUN;
            return 0;
        }
        if c[0] != 0x03 {
            self.keycode = 0;
        }
        if c[0] < 0x20 {
            self.cur_sector = u32::from(c[1] & 0x1F) << 16 | u32::from(c[2]) << 8 | u32::from(c[3]);
            self.cur_len = u32::from(c[4]);
            match c[0] {
                0x00 => return 0, // TEST UNIT READY
                0x12 => {
                    let n = self.inquiry();
                    if n != 0 {
                        *phase = PH_DATAIN;
                    }
                    return n;
                }
                0x03 => {
                    let n = self.request_sense();
                    if n != 0 {
                        *phase = PH_DATAIN;
                    }
                    return n;
                }
                0x08 => {
                    // READ(6)
                    if self.cur_len == 0 {
                        self.cur_len = 256;
                    }
                    if self.check_addr(d) {
                        let n = self.read_sectors(d, blocks);
                        if n != 0 {
                            self.cdb[0] = 0x28;
                            *phase = PH_DATAIN;
                            return n;
                        }
                    }
                    return 0;
                }
                0x0A => {
                    // WRITE(6)
                    if self.cur_len == 0 {
                        self.cur_len = 256;
                    }
                    if self.check_addr(d) {
                        if !d.writable() {
                            self.keycode = SENSE_WRPROT;
                            return 0;
                        }
                        let tmp = self.cur_len.min(BUF_BLOCKS);
                        *blocks = self.cur_len - tmp;
                        self.cdb[0] = 0x2A;
                        *phase = PH_DATAOUT;
                        return tmp * 512;
                    }
                    return 0;
                }
                0x0B => {
                    // SEEK(6)
                    self.cur_len = 1;
                    self.check_addr(d);
                    return 0;
                }
                0x1A => {
                    let n = self.mode_sense(d);
                    if n != 0 {
                        *phase = PH_DATAIN;
                    }
                    return n;
                }
                0x04 => {
                    // FORMAT UNIT: 첫 섹터만 지움
                    if !d.present() {
                        self.keycode = SENSE_NOMEDIUM;
                        return 0;
                    }
                    if !d.writable() {
                        self.keycode = SENSE_WRPROT;
                        return 0;
                    }
                    self.buf[..512].fill(0);
                    if !d.write(0, &self.buf[..512]) {
                        self.keycode = SENSE_WRFAULT;
                    }
                    return 0;
                }
                0x01 | 0x07 | 0x16 | 0x17 | 0x1B | 0x1D => return 0,
                _ => {}
            }
        } else {
            self.cur_sector = u32::from(c[2]) << 24 | u32::from(c[3]) << 16 | u32::from(c[4]) << 8 | u32::from(c[5]);
            self.cur_len = u32::from(c[7]) << 8 | u32::from(c[8]);
            match c[0] {
                0x28 => {
                    // READ(10)
                    if self.check_addr(d) {
                        let n = self.read_sectors(d, blocks);
                        if n != 0 {
                            *phase = PH_DATAIN;
                            return n;
                        }
                    }
                    return 0;
                }
                0x2A => {
                    // WRITE(10)
                    if self.check_addr(d) {
                        if !d.writable() {
                            self.keycode = SENSE_WRPROT;
                            return 0;
                        }
                        let tmp = self.cur_len.min(BUF_BLOCKS);
                        *blocks = self.cur_len - tmp;
                        *phase = PH_DATAOUT;
                        return tmp * 512;
                    }
                    return 0;
                }
                0x25 => {
                    // READ CAPACITY
                    if !d.present() {
                        self.keycode = SENSE_NOMEDIUM;
                        return 0;
                    }
                    let last = d.sectors() - 1;
                    self.buf[0] = (last >> 24) as u8;
                    self.buf[1] = (last >> 16) as u8;
                    self.buf[2] = (last >> 8) as u8;
                    self.buf[3] = last as u8;
                    self.buf[4] = 0;
                    self.buf[5] = 0;
                    self.buf[6] = 2;
                    self.buf[7] = 0;
                    *phase = PH_DATAIN;
                    return 8;
                }
                0x2B => {
                    // SEEK(10)
                    self.cur_len = 1;
                    self.check_addr(d);
                    return 0;
                }
                _ => {}
            }
        }
        self.keycode = SENSE_BADCMD;
        0
    }

    /// 메시지 아웃 → 비트: 0 메시지 인 있음, 1 ATN이 안 풀렸으면 버스 비움, 2 상태 단계로 (오류), -1 버스 비움
    fn dev_msg_out(&mut self, v: u8) -> i32 {
        if v & 0x80 != 0 {
            self.lun = v & 7;
            return 0;
        }
        match v {
            0x05 => {
                self.keycode = SENSE_INITERR;
                return 6; // INITIATOR DETECTED ERROR
            }
            0x0C => {
                self.dev_bus_reset();
                return -1; // BUS DEVICE RESET
            }
            0x06 => return -1,                // ABORT
            0x07..=0x09 => return 2,          // REJECT, NO OPERATION, PARITY ERROR
            _ => {}
        }
        self.message = 0x07;
        if (0x04..=0x11).contains(&v) { 3 } else { 1 }
    }

    // ---------------- SPC ----------------
    fn disconnect(&mut self) {
        if self.phase != PH_FREE {
            self.regs[R_INTS] |= I_DISCONN;
            self.phase = PH_FREE;
            self.next_phase = PH_UNDEF;
        }
        self.regs[R_PSNS] = 0;
        self.busy = 0;
        self.xfer = 0;
        self.counter = 0;
        self.tc = 0;
        self.atn = 0;
    }

    fn soft_reset(&mut self) {
        self.enabled = 0;
        self.regs[2..15].fill(0);
        self.regs[15] = 0xFF;
        self.cdb = [0; 12];
        self.cdb_idx = 0;
        self.buf_idx = 0;
        self.phase = PH_FREE;
        self.disconnect();
    }

    /// 9.0.23 `spc_reset` (`scsi_reset` = 기계 리셋에서 1)
    pub fn reset(&mut self, scsi_reset: bool) {
        self.regs[R_BDID] = 0x80;
        self.regs[R_SCTL] = 0x80;
        self.rst = 0;
        self.atn = 0;
        self.my_id = 7;
        self.msgin = 0;
        self.block_counter = 0;
        self.target_id = 0;
        self.next_phase = PH_UNDEF;
        self.soft_reset();
        if scsi_reset {
            self.cur_sector = 0;
            self.cur_len = 0;
            self.lun = 0;
            self.dev_bus_reset();
        }
    }

    fn set_ackreq(&mut self, value: &mut u8) {
        if self.regs[R_PSNS] & (P_REQ | P_BSY) != (P_REQ | P_BSY) {
            if self.regs[R_PSNS] & P_IO != 0 {
                *value = 0xFF;
            }
            return;
        }
        if self.regs[R_FIXPCTL] != self.regs[R_PSNS] & 7 {
            if self.regs[R_PSNS] & P_IO != 0 {
                *value = 0xFF;
            }
            if self.xfer != 0 {
                self.regs[R_INTS] |= I_SERVICE;
            }
            return;
        }
        match self.phase {
            PH_DATAIN => {
                *value = self.buf.get(self.buf_idx as usize).copied().unwrap_or(0xFF);
                self.buf_idx = self.buf_idx.wrapping_add(1);
                self.regs[R_PSNS] = P_ACK | P_BSY | P_DATAIN;
            }
            PH_DATAOUT => {
                if let Some(b) = self.buf.get_mut(self.buf_idx as usize) {
                    *b = *value;
                }
                self.buf_idx = self.buf_idx.wrapping_add(1);
                self.regs[R_PSNS] = P_ACK | P_BSY | P_DATAOUT;
            }
            PH_COMMAND => {
                if self.counter < 0 {
                    self.cdb_idx = 0;
                    self.counter = if *value < 0x20 {
                        6
                    } else if *value < 0xA0 {
                        10
                    } else {
                        12
                    };
                }
                if self.cdb_idx < 12 {
                    self.cdb[self.cdb_idx as usize] = *value;
                }
                self.cdb_idx += 1;
                self.regs[R_PSNS] = P_ACK | P_BSY | P_COMMAND;
            }
            PH_STATUS => {
                *value = if self.keycode != 0 { 2 } else { 0 };
                self.regs[R_PSNS] = P_ACK | P_BSY | P_STATUS;
            }
            PH_MSGIN => {
                *value = self.message;
                self.message = 0;
                self.regs[R_PSNS] = P_ACK | P_BSY | P_MSGIN;
            }
            PH_MSGOUT => {
                self.msgin |= self.dev_msg_out(*value);
                self.regs[R_PSNS] = P_ACK | P_BSY | P_MSGOUT;
            }
            _ => {}
        }
    }

    fn set_psns_phase(&mut self) {
        match self.phase {
            PH_COMMAND => self.regs[R_PSNS] = P_REQ | P_BSY | P_COMMAND,
            PH_DATAIN => self.regs[R_PSNS] = P_REQ | P_BSY | P_DATAIN,
            PH_DATAOUT => self.regs[R_PSNS] = P_REQ | P_BSY | P_DATAOUT,
            PH_STATUS => self.regs[R_PSNS] = P_REQ | P_BSY | P_STATUS,
            PH_MSGIN => self.regs[R_PSNS] = P_REQ | P_BSY | P_MSGIN,
            _ => {}
        }
    }

    /// 메시지 단계 뒷부분 (9.0.23 `reset_ackreq` 의 `PH_MSGIN`/`PH_MSGOUT` 가지 — 모두 `return`)
    fn msg_tail(&mut self) {
        if self.msgin == -1 {
            self.disconnect();
            return;
        }
        if self.atn != 0 {
            if self.msgin & 2 != 0 {
                self.disconnect();
                return;
            }
            self.regs[R_PSNS] = P_REQ | P_BSY | P_MSGOUT;
            return;
        }
        if self.msgin & 1 != 0 {
            self.phase = PH_MSGIN;
        } else if self.msgin & 4 != 0 {
            self.phase = PH_STATUS;
            self.next_phase = PH_UNDEF;
        } else {
            self.phase = self.next_phase;
            self.next_phase = PH_UNDEF;
        }
        self.msgin = 0;
        self.set_psns_phase();
    }

    fn reset_ackreq(&mut self, d: &mut dyn ScsiMedia) {
        if self.regs[R_PSNS] & (P_ACK | P_BSY) != (P_ACK | P_BSY) {
            return;
        }
        if self.regs[R_FIXPCTL] != self.regs[R_PSNS] & 7 {
            if self.xfer != 0 {
                self.regs[R_INTS] |= I_SERVICE;
            }
            return;
        }
        match self.phase {
            PH_DATAIN => {
                self.counter -= 1;
                if self.counter > 0 {
                    self.regs[R_PSNS] = P_REQ | P_BSY | P_DATAIN;
                } else {
                    let mut more = false;
                    if self.block_counter > 0 {
                        let mut bl = self.block_counter;
                        self.counter = self.dev_data_in(d, &mut bl) as i32;
                        self.block_counter = bl;
                        if self.counter != 0 {
                            self.regs[R_PSNS] = P_REQ | P_BSY | P_DATAIN;
                            self.buf_idx = 0;
                            more = true;
                        }
                    }
                    if !more {
                        self.regs[R_PSNS] = P_REQ | P_BSY | P_STATUS;
                        self.phase = PH_STATUS;
                    }
                }
            }
            PH_DATAOUT => {
                self.counter -= 1;
                if self.counter > 0 {
                    self.regs[R_PSNS] = P_REQ | P_BSY | P_DATAOUT;
                } else {
                    let mut bl = self.block_counter;
                    self.counter = self.dev_data_out(d, &mut bl) as i32;
                    self.block_counter = bl;
                    if self.counter != 0 {
                        self.regs[R_PSNS] = P_REQ | P_BSY | P_DATAOUT;
                        self.buf_idx = 0;
                    } else {
                        self.regs[R_PSNS] = P_REQ | P_BSY | P_STATUS;
                        self.phase = PH_STATUS;
                    }
                }
            }
            PH_COMMAND => {
                self.counter -= 1;
                if self.counter > 0 {
                    self.regs[R_PSNS] = P_REQ | P_BSY | P_COMMAND;
                } else {
                    let mut ph = 0;
                    let mut bl = 0;
                    self.buf_idx = 0;
                    self.counter = self.dev_execute(d, &mut ph, &mut bl) as i32;
                    self.block_counter = bl;
                    self.phase = ph;
                    match ph {
                        PH_DATAIN => self.regs[R_PSNS] = P_REQ | P_BSY | P_DATAIN,
                        PH_DATAOUT => self.regs[R_PSNS] = P_REQ | P_BSY | P_DATAOUT,
                        PH_STATUS => self.regs[R_PSNS] = P_REQ | P_BSY | P_STATUS,
                        _ => {}
                    }
                }
            }
            PH_STATUS => {
                self.regs[R_PSNS] = P_REQ | P_BSY | P_MSGIN;
                self.phase = PH_MSGIN;
            }
            PH_MSGIN | PH_MSGOUT => {
                if self.phase == PH_MSGIN {
                    if self.msgin <= 0 {
                        self.disconnect();
                        // switch 를 빠져나가 아래 ATN 검사로
                    } else {
                        self.msgin = 0;
                        self.msg_tail();
                        return;
                    }
                } else {
                    self.msg_tail();
                    return;
                }
            }
            _ => {}
        }
        if self.atn != 0 {
            self.next_phase = self.phase;
            self.phase = PH_MSGOUT;
            self.regs[R_PSNS] = P_REQ | P_BSY | P_MSGOUT;
        }
    }

    pub fn read_dreg(&mut self, d: &mut dyn ScsiMedia) -> u8 {
        if self.xfer != 0 && self.tc > 0 {
            let mut v = self.regs[R_DREG];
            self.set_ackreq(&mut v);
            self.regs[R_DREG] = v;
            self.reset_ackreq(d);
            self.tc = self.tc.wrapping_sub(1); // 9.0.23: 전송 끝 메시지에서 disconnect 가 tc 를 0 으로 만들었으면 0xFFFFFFFF
            if self.tc == 0 {
                self.xfer = 0;
                self.regs[R_INTS] |= I_COMPLETE;
            }
            self.regs[R_MBC] = self.regs[R_MBC].wrapping_sub(1) & 0x0F;
            return self.regs[R_DREG];
        }
        0xFF
    }

    pub fn write_dreg(&mut self, d: &mut dyn ScsiMedia, v: u8) {
        if self.xfer != 0 && self.tc > 0 {
            let mut v = v;
            self.set_ackreq(&mut v);
            self.reset_ackreq(d);
            self.tc = self.tc.wrapping_sub(1); // 9.0.23: 전송 끝 메시지에서 disconnect 가 tc 를 0 으로 만들었으면 0xFFFFFFFF
            if self.tc == 0 {
                self.xfer = 0;
                self.regs[R_INTS] |= I_COMPLETE;
            }
            self.regs[R_MBC] = self.regs[R_MBC].wrapping_sub(1) & 0x0F;
        }
    }

    fn get_ssts(&self) -> u8 {
        let mut r: u8 = 1; // FIFO 빔
        if self.xfer != 0 && self.regs[R_PSNS] & P_IO != 0 {
            if self.tc >= 8 {
                r = 2;
            } else if self.tc != 0 {
                r = 0;
            }
        }
        if self.phase != PH_FREE {
            r |= 0x80;
        }
        if self.busy != 0 {
            r |= 0x20;
        }
        if self.phase >= PH_COMMAND || self.xfer != 0 {
            r |= 0x10;
        }
        if self.rst != 0 {
            r |= 0x08;
        }
        if self.tc == 0 {
            r |= 0x04;
        }
        r
    }

    /// ACK 올리기 (SCMD SETACK): 받는 자리는 TEMP(자료 들어오는 단계) 또는 TEMPWR
    fn cmd_setack(&mut self) {
        let idx = if self.phase == PH_DATAIN || self.phase == PH_STATUS || self.phase == PH_MSGIN { R_TEMP } else { R_TEMPWR };
        let mut v = self.regs[idx];
        self.set_ackreq(&mut v);
        self.regs[idx] = v;
    }

    pub fn write_reg(&mut self, d: &mut dyn ScsiMedia, reg: usize, v: u8) {
        let reg = reg & 0x0F;
        match reg {
            R_DREG => self.write_dreg(d, v),
            R_SCMD => {
                if self.enabled == 0 {
                    return;
                }
                if v & 0x10 != 0 {
                    if self.regs[R_SCMD] & 0x10 == 0 && self.regs[R_SCTL] == 0 {
                        self.rst = 1;
                        self.regs[R_INTS] |= I_RESET;
                        self.dev_bus_reset();
                        self.disconnect();
                    }
                } else {
                    self.rst = 0;
                }
                self.regs[R_SCMD] = v;
                match v & C_MASK {
                    C_SETACK => self.cmd_setack(),
                    C_RSTACK => self.reset_ackreq(d),
                    C_SELECT => {
                        if self.rst != 0 {
                            self.regs[R_INTS] |= I_TIMEOUT;
                            return;
                        }
                        if self.regs[R_PCTL] & 1 != 0 {
                            self.regs[R_INTS] |= I_TIMEOUT;
                            self.disconnect();
                            return;
                        }
                        let mut err = true;
                        let mut x = u32::from(self.regs[R_BDID] & self.regs[R_TEMPWR]);
                        if self.phase == PH_FREE && x != 0 && x != u32::from(self.regs[R_TEMPWR]) {
                            x = u32::from(self.regs[R_TEMPWR]) & !u32::from(self.regs[R_BDID]);
                            self.target_id = 0;
                            loop {
                                x >>= 1;
                                if x == 0 {
                                    break;
                                }
                                self.target_id += 1; // 번호가 큰 쪽 우선
                            }
                            if self.target_id == 0 && d.present() {
                                // 목표 장치는 ID 0 하나
                                self.regs[R_INTS] |= I_COMPLETE;
                                self.busy = 1;
                                self.msgin = 0;
                                self.counter = -1;
                                self.lun = 0;
                                err = false;
                                if self.atn != 0 {
                                    self.phase = PH_MSGOUT;
                                    self.next_phase = PH_COMMAND;
                                    self.regs[R_PSNS] = P_REQ | P_BSY | P_MSGOUT;
                                } else {
                                    self.phase = PH_COMMAND;
                                    self.next_phase = PH_UNDEF;
                                    self.regs[R_PSNS] = P_REQ | P_BSY | P_COMMAND;
                                }
                            }
                        }
                        if err {
                            self.regs[R_INTS] |= I_TIMEOUT;
                            self.disconnect();
                        }
                    }
                    C_XFER => {
                        if self.regs[R_FIXPCTL] == self.regs[R_PSNS] & 7 && self.regs[R_PSNS] & (P_REQ | P_BSY) != 0 {
                            self.xfer = 1;
                        } else {
                            self.regs[R_INTS] |= I_SERVICE;
                        }
                    }
                    C_BUSREL => self.disconnect(),
                    C_SETATN => self.atn = P_ATN,
                    C_RSTATN => self.atn = 0,
                    _ => {}
                }
            }
            R_INTS => {
                self.regs[R_INTS] &= !v;
                if self.rst != 0 {
                    self.regs[R_INTS] |= I_RESET;
                }
            }
            R_TEMP => self.regs[R_TEMPWR] = v,
            R_TCL => self.tc = (self.tc & 0xFF_FF00) + u32::from(v),
            R_TCM => self.tc = (self.tc & 0xFF_00FF) + (u32::from(v) << 8),
            R_TCH => self.tc = (self.tc & 0x00_FFFF) + (u32::from(v) << 16),
            R_PCTL => {
                self.regs[R_PCTL] = v;
                self.regs[R_FIXPCTL] = v & 7;
            }
            R_BDID => {
                let v = v & 7;
                self.my_id = v;
                self.regs[R_BDID] = 1u8 << v;
            }
            R_SDGC | R_SSTS | R_SERR | R_MBC | 15 => {}
            R_SCTL => {
                let flag = u8::from(v & 0xE0 == 0);
                if flag != self.enabled {
                    self.enabled = flag;
                    if flag == 0 {
                        self.soft_reset();
                    }
                }
                self.regs[reg] = v;
            }
            _ => self.regs[reg] = v,
        }
    }

    pub fn read_reg(&mut self, d: &mut dyn ScsiMedia, reg: usize) -> u8 {
        let reg = reg & 0x0F;
        match reg {
            R_DREG => self.read_dreg(d),
            R_PSNS => {
                if self.phase == PH_EXEC {
                    // 하드 디스크는 바로 끝나므로 닿지 않지만 원본과 같게
                    self.phase = PH_STATUS;
                    self.regs[R_PSNS] = P_REQ | P_BSY | P_STATUS;
                }
                self.regs[R_PSNS] | self.atn
            }
            R_SSTS => self.get_ssts(),
            R_TCH => (self.tc >> 16) as u8,
            R_TCM => (self.tc >> 8) as u8,
            R_TCL => self.tc as u8,
            _ => self.regs[reg],
        }
    }

    /// 카트리지 메모리 창 읽기 (9.0.23 `mr_spc`: 창 안 오프셋 < 0x1000 = 자료 포트, 그 위 = 레지스터 `a & 0x0F`)
    pub fn mem_read(&mut self, d: &mut dyn ScsiMedia, a: u16) -> u8 {
        if a & 0x1FFF < 0x1000 { self.read_dreg(d) } else { self.read_reg(d, usize::from(a & 0x0F)) }
    }

    /// 카트리지 메모리 창 쓰기 (9.0.23 `spc_mem_write`)
    pub fn mem_write(&mut self, d: &mut dyn ScsiMedia, a: u16, v: u8) {
        if a & 0x1FFF < 0x1000 {
            self.write_dreg(d, v);
        } else {
            self.write_reg(d, usize::from(a & 0x0F), v);
        }
    }
}

impl Field for Mb89352 {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; regs, buf, cdb, phase, next_phase, my_id, target_id, rst, atn, enabled, busy, xfer, msgin, counter, cdb_idx, buf_idx, block_counter, tc, cur_sector, cur_len, keycode, message, lun);
        v.leave();
    }
}

