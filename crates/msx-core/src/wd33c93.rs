// made in Kim.T.W. 수정일 : 2026-11-26
//! WD33C93 SCSI 제어기 + SCSI 하드 디스크 (ID 0) — 9.0.23 `src/wd33c93.c`·`wd33c93.h` 이식 (Gouda SCSI 카트리지, Novaxis BIOS).
//!
//! 포트 34h 쓰기 = 레지스터 번호, 읽기 = 보조 상태 / 35h = 레지스터 읽기·쓰기(번호 자동 증가) / 36h 쓰기 = 리셋.
//! 지원 명령: 소프트 리셋(00h), 끊기(04h), 고르기(06·07h), 고르고 전송(08·09h).
//! 섹터는 9.0.23 처럼 IDE 장치의 콜백·크기를 그대로 쓴다: [`ScsiMedia`] (MB89352 와 같은 저장소 연결 — 시험은 메모리 디스크,
//! 기계는 [`crate::mb89352::IdeMedia`]).
//!
//! 이 칩은 MB89352 와 달리 명령(`execute`)이 끝날 때까지 CDB 를 레지스터에서 한 번에 가져가고, 자료는 섹터 하나씩(512 바이트 버퍼)
//! 읽고 쓴다. 읽기는 `load_sector` 가 그 자리에서 `ScsiMedia::read` 를 부른다 — 비동기 저장소에서는 MB89352 와 같은 제약
//! (동기로 답하는 저장소에서만 정확)이 있다.

use crate::mb89352::ScsiMedia;
use crate::state::{Field, Visit};

const R_OWN_ID: usize = 0x00;
const R_CDB1: usize = 0x03;
const R_TLUN: usize = 0x0F;
const R_TCH: usize = 0x12;
const R_TCM: usize = 0x13;
const R_TCL: usize = 0x14;
const R_DST_ID: usize = 0x15;
const R_SRC_ID: usize = 0x16;
const R_STATUS: usize = 0x17;
const R_CMD: usize = 0x18;
const R_DATA: usize = 0x19;
const R_AUX: usize = 0x1F;

const AS_DBR: u8 = 0x01;
const AS_CIP: u8 = 0x10;
const AS_BSY: u8 = 0x20;
const AS_INT: u8 = 0x80;

const SS_RESET: u8 = 0x00;
const SS_RESET_ADV: u8 = 0x01;
const SS_XFER_END: u8 = 0x16;
const SS_SEL_TIMEOUT: u8 = 0x42;
const SS_DISCONNECT: u8 = 0x85;

const PH_FREE: u8 = 0;
const PH_IN: u8 = 1;
const PH_OUT: u8 = 2;

const SENSE_POWER_ON: u32 = 0x06_2900;
const SENSE_NO_MEDIUM: u32 = 0x02_3A00;
const SENSE_BAD_CMD: u32 = 0x05_2000;
const SENSE_BAD_LBA: u32 = 0x05_2100;
const SENSE_BAD_LUN: u32 = 0x05_2500;
const SENSE_READ_ERR: u32 = 0x03_1100;
const SENSE_WRITE_FAULT: u32 = 0x04_0300;
const SENSE_WRITE_PROT: u32 = 0x07_2700;

/// 9.0.23 `WD33C93`
#[derive(Clone, Debug)]
pub struct Wd33c93 {
    pub regs: [u8; 32],
    pub latch: u8,
    pub target: u8,
    /// 0 버스 비움, 1 자료 들어옴(장치→CPU), 2 자료 나감(CPU→장치)
    pub phase: u8,
    /// 리셋 뒤 첫 명령에 UNIT ATTENTION
    pub unit_att: u8,
    pub lun: u8,
    pub cdb: [u8; 12],
    /// 전송 카운터
    pub tc: u32,
    /// 감지 키·코드·한정자 (0 = 이상 없음)
    pub sense: u32,
    /// 다음 섹터, 남은 섹터 (지금 버퍼 다음부터)
    pub lba: u32,
    pub left: u32,
    /// 버퍼에 남은 바이트, 위치
    pub count: i32,
    pub pos: i32,
    pub buf: [u8; 512],
}

impl Default for Wd33c93 {
    fn default() -> Self {
        Self::new()
    }
}

impl Wd33c93 {
    /// 0 으로 채우고 `wd_reset`
    pub fn new() -> Self {
        let mut s = Self {
            regs: [0; 32],
            latch: 0,
            target: 0,
            phase: 0,
            unit_att: 0,
            lun: 0,
            cdb: [0; 12],
            tc: 0,
            sense: 0,
            lba: 0,
            left: 0,
            count: 0,
            pos: 0,
            buf: [0; 512],
        };
        s.reset();
        s
    }

    /// 9.0.23 `wd_reset` (36h 쓰기, 기계 리셋)
    pub fn reset(&mut self) {
        *self = Self {
            regs: [0; 32],
            latch: 0,
            target: 0,
            phase: 0,
            unit_att: 0,
            lun: 0,
            cdb: [0; 12],
            tc: 0,
            sense: 0,
            lba: 0,
            left: 0,
            count: 0,
            pos: 0,
            buf: [0; 512],
        };
        self.regs[0x1B..0x1F].fill(0xFF);
        self.regs[R_AUX] = AS_INT;
        self.unit_att = 1;
    }

    fn bus_free(&mut self) {
        if self.phase != PH_FREE {
            if self.regs[R_STATUS] != SS_XFER_END {
                self.regs[R_STATUS] = SS_DISCONNECT;
            }
            self.regs[R_AUX] = AS_INT;
        }
        self.phase = PH_FREE;
        self.tc = 0;
    }

    /// 상태 단계 → 끝 (상태 코드는 TLUN 레지스터에)
    fn finish(&mut self) {
        self.regs[R_TLUN] = if self.sense != 0 { 0x02 } else { 0x00 };
        self.regs[R_STATUS] = SS_XFER_END;
        self.phase = PH_FREE;
        self.tc = 0;
        self.regs[R_AUX] = AS_INT;
    }

    /// 다음 섹터를 버퍼로
    fn load_sector(&mut self, d: &mut dyn ScsiMedia) -> bool {
        if !d.read(self.lba, &mut self.buf) {
            self.sense = SENSE_READ_ERR;
            return false;
        }
        self.lba = self.lba.wrapping_add(1);
        self.left = self.left.wrapping_sub(1);
        self.count = 512;
        self.pos = 0;
        true
    }

    fn check_range(&mut self, d: &dyn ScsiMedia) -> bool {
        if !d.present() {
            self.sense = SENSE_NO_MEDIUM;
            return false;
        }
        // 9.0.23: u32 덧셈 — lba 가 끝 가까이면 넘쳐서 검사를 빠져나간다 (그대로. 뒤의 읽기 콜백이 거른다)
        if self.left == 0 || self.lba.wrapping_add(self.left) > d.sectors() {
            self.sense = SENSE_BAD_LBA;
            return false;
        }
        true
    }

    /// 버퍼 n바이트를 내보냄
    fn data_in(&mut self, n: i32) {
        self.count = n;
        self.pos = 0;
        self.left = 0;
        self.phase = PH_IN;
    }

    /// SCSI 명령 실행: 자료 단계면 phase 를 바꾸고, 아니면 끝
    fn execute(&mut self, d: &mut dyn ScsiMedia) {
        let c = self.cdb;
        let sense_now = self.sense;
        if self.unit_att != 0 && c[0] != 0x12 && c[0] != 0x03 {
            // 리셋 뒤 첫 명령: UNIT ATTENTION
            self.unit_att = 0;
            self.sense = SENSE_POWER_ON;
            self.finish();
            return;
        }
        if ((c[1] & 0xE0) != 0 || self.lun != 0) && c[0] != 0x03 {
            self.sense = SENSE_BAD_LUN;
            self.finish();
            return;
        }
        if c[0] != 0x03 {
            self.sense = 0;
        }
        self.buf.fill(0);
        let group0 = c[0] < 0x20;
        self.lba = if group0 {
            (u32::from(c[1] & 0x1F) << 16) | (u32::from(c[2]) << 8) | u32::from(c[3])
        } else {
            (u32::from(c[2]) << 24) | (u32::from(c[3]) << 16) | (u32::from(c[4]) << 8) | u32::from(c[5])
        };
        self.left = if group0 { u32::from(c[4]) } else { (u32::from(c[7]) << 8) | u32::from(c[8]) };
        match c[0] {
            0x00 => {} // TEST UNIT READY
            0x03 => {
                // REQUEST SENSE
                let k = if self.unit_att != 0 { SENSE_POWER_ON } else { sense_now };
                let n = i32::from(c[4]);
                self.unit_att = 0;
                self.sense = 0;
                if n == 0 {
                    self.buf[0] = (k >> 8) as u8;
                    self.data_in(4);
                    return;
                }
                self.buf[0] = 0x70;
                self.buf[2] = (k >> 16) as u8;
                self.buf[7] = 10;
                self.buf[12] = (k >> 8) as u8;
                self.buf[13] = k as u8;
                self.data_in(n.min(18));
                return;
            }
            0x12 => {
                // INQUIRY
                const ID: &[u8; 28] = b"X86MSX  SCSI HARD DISK  0341";
                let n = i32::from(c[4]).min(56);
                if n != 0 {
                    self.buf[0] = 0x00;
                    self.buf[1] = 0x80; // 직접 접근, 떼어낼 수 있음 (Novaxis 가 그렇게 다룸)
                    self.buf[2] = 1;
                    self.buf[3] = 1;
                    self.buf[4] = 51; // SCSI-1, CCS
                    self.buf[8..36].copy_from_slice(ID);
                    self.buf[36..56].fill(b' ');
                    self.data_in(n);
                    return;
                }
            }
            0x1A => {
                // MODE SENSE (페이지 3)
                if c[2] == 3 && c[4] != 0 {
                    let total = if d.present() { d.sectors() } else { 0 };
                    let mut size = 4 + 24;
                    let n = i32::from(c[4]);
                    let b = &mut self.buf;
                    b[1] = if total != 0 { 0x00 } else { 0x70 };
                    b[3] = 8;
                    let mut o = 4;
                    if c[1] & 0x08 == 0 {
                        b[o + 1] = (total >> 16) as u8;
                        b[o + 2] = (total >> 8) as u8;
                        b[o + 3] = total as u8;
                        b[o + 6] = 2;
                        o += 8;
                        size += 8;
                    }
                    b[o] = 3;
                    b[o + 1] = 0x16;
                    b[o + 3] = 8;
                    b[o + 11] = 64;
                    b[o + 12] = 2;
                    b[o + 20] = 0xA0;
                    b[0] = (size - 1) as u8;
                    self.data_in(n.min(size));
                    return;
                }
                self.sense = SENSE_BAD_CMD;
            }
            0x25 => {
                // READ CAPACITY
                if !d.present() {
                    self.sense = SENSE_NO_MEDIUM;
                } else {
                    let last = d.sectors().wrapping_sub(1);
                    self.buf[0] = (last >> 24) as u8;
                    self.buf[1] = (last >> 16) as u8;
                    self.buf[2] = (last >> 8) as u8;
                    self.buf[3] = last as u8;
                    self.buf[6] = 2;
                    self.data_in(8);
                    return;
                }
            }
            0x08 | 0x28 => {
                // READ
                if c[0] == 0x08 && self.left == 0 {
                    self.left = 256;
                }
                if self.check_range(d) && self.load_sector(d) {
                    self.phase = PH_IN;
                    return;
                }
            }
            0x0A | 0x2A => {
                // WRITE
                if c[0] == 0x0A && self.left == 0 {
                    self.left = 256;
                }
                if self.check_range(d) {
                    if !d.writable() {
                        self.sense = SENSE_WRITE_PROT; // 쓰기 금지
                    } else {
                        self.count = 512;
                        self.pos = 0;
                        self.phase = PH_OUT;
                        return;
                    }
                }
            }
            0x0B | 0x2B => {
                // SEEK
                self.left = 1;
                self.check_range(d);
            }
            0x04 => {
                // FORMAT UNIT: 첫 섹터만 지움
                if !d.present() {
                    self.sense = SENSE_NO_MEDIUM;
                } else if !d.writable() || !d.write(0, &self.buf) {
                    self.sense = SENSE_WRITE_FAULT;
                }
            }
            // REZERO, REASSIGN, RESERVE, RELEASE, START/STOP, DIAG, 꺼냄 막기
            0x01 | 0x07 | 0x16 | 0x17 | 0x1B | 0x1D | 0x1E => {}
            _ => self.sense = SENSE_BAD_CMD,
        }
        self.finish();
    }

    fn exec_cmd(&mut self, d: &mut dyn ScsiMedia, v: u8) {
        if self.regs[R_AUX] & AS_CIP != 0 {
            return;
        }
        self.regs[R_CMD] = v;
        match v {
            0x00 => {
                // 소프트 리셋
                self.regs[1..0x1B].fill(0);
                self.phase = PH_FREE;
                self.tc = 0;
                self.latch = 0;
                self.regs[R_AUX] = AS_INT;
                self.regs[R_STATUS] = if self.regs[R_OWN_ID] & 0x08 != 0 { SS_RESET_ADV } else { SS_RESET };
            }
            0x04 => self.bus_free(), // 끊기
            0x06 | 0x07 => {
                // 고르기만: 이 에뮬레이터는 시간 초과로
                self.target = self.regs[R_DST_ID] & 7;
                self.regs[R_STATUS] = SS_SEL_TIMEOUT;
                self.tc = 0;
                self.regs[R_AUX] = AS_INT;
            }
            0x08 | 0x09 => {
                // 고르고 전송
                self.target = self.regs[R_DST_ID] & 7;
                if self.target == 0 && d.present() {
                    self.lun = if v == 0x08 { self.regs[R_TLUN] & 7 } else { 0 };
                    self.cdb.copy_from_slice(&self.regs[R_CDB1..R_CDB1 + 12]);
                    self.execute(d);
                    if self.phase != PH_FREE {
                        self.regs[R_AUX] = AS_CIP | AS_BSY | AS_DBR;
                    }
                } else {
                    self.tc = 0;
                    self.regs[R_STATUS] = SS_SEL_TIMEOUT;
                    self.regs[R_AUX] = AS_INT;
                }
            }
            _ => {}
        }
    }

    /// 포트 34h 읽기 (보조 상태)
    pub fn read_aux(&self) -> u8 {
        self.regs[R_AUX]
    }

    /// 포트 34h 쓰기 (레지스터 번호)
    pub fn write_adr(&mut self, v: u8) {
        self.latch = v & 0x1F;
    }

    /// 포트 35h 쓰기
    pub fn write_ctrl(&mut self, d: &mut dyn ScsiMedia, v: u8) {
        let l = usize::from(self.latch);
        match l {
            R_OWN_ID => self.regs[R_OWN_ID] = v,
            R_TCH => self.tc = (self.tc & 0x00_FFFF) | (u32::from(v) << 16),
            R_TCM => self.tc = (self.tc & 0xFF_00FF) | (u32::from(v) << 8),
            R_TCL => self.tc = (self.tc & 0xFF_FF00) | u32::from(v),
            R_CMD => {
                // 번호 증가 없음
                self.exec_cmd(d, v);
                return;
            }
            R_DATA => {
                self.regs[R_DATA] = v;
                if self.phase == PH_OUT {
                    self.buf[(self.pos as usize) & 511] = v;
                    self.pos = self.pos.wrapping_add(1);
                    self.tc = self.tc.wrapping_sub(1);
                    self.count = self.count.wrapping_sub(1);
                    if self.count == 0 {
                        if !d.write(self.lba, &self.buf) {
                            self.sense = SENSE_WRITE_FAULT;
                            self.finish();
                            return;
                        }
                        self.lba = self.lba.wrapping_add(1);
                        self.left = self.left.wrapping_sub(1);
                        if self.left != 0 {
                            self.count = 512;
                            self.pos = 0;
                        } else {
                            self.finish();
                        }
                    }
                }
                return;
            }
            R_AUX => return,
            _ => {
                if l <= R_SRC_ID {
                    self.regs[l] = v;
                }
            }
        }
        self.latch = (self.latch + 1) & 0x1F;
    }

    /// 포트 35h 읽기
    pub fn read_ctrl(&mut self, d: &mut dyn ScsiMedia) -> u8 {
        let l = usize::from(self.latch);
        let r;
        match l {
            R_STATUS => {
                r = self.regs[R_STATUS];
                if r != SS_XFER_END {
                    self.regs[R_AUX] &= !AS_INT;
                } else {
                    // 끝 → 다음은 버스 비움 인터럽트
                    self.regs[R_STATUS] = SS_DISCONNECT;
                    self.regs[R_AUX] = AS_INT;
                }
            }
            R_DATA => {
                if self.phase != PH_IN {
                    return self.regs[R_DATA];
                }
                r = self.buf[(self.pos as usize) & 511];
                self.pos = self.pos.wrapping_add(1);
                self.regs[R_DATA] = r;
                self.tc = self.tc.wrapping_sub(1);
                self.count = self.count.wrapping_sub(1);
                if self.count == 0 {
                    if self.left != 0 {
                        if !self.load_sector(d) {
                            self.finish();
                        }
                    } else {
                        self.finish();
                    }
                }
                return r;
            }
            R_TCH => r = (self.tc >> 16) as u8,
            R_TCM => r = (self.tc >> 8) as u8,
            R_TCL => r = self.tc as u8,
            R_AUX => return self.read_aux(),
            _ => r = self.regs[l],
        }
        if l != R_CMD {
            self.latch = (self.latch + 1) & 0x1F;
        }
        r
    }
}

impl Field for Wd33c93 {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; regs, latch, target, phase, unit_att, lun, cdb, tc, sense, lba, left, count, pos, buf);
        v.leave();
    }
}

