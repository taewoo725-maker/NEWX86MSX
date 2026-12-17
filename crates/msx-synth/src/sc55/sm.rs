// made in Kim.T.W. 수정일 : 2026-12-07
//! 서브 MCU (MELPS 740 계열, SC-55mkII 의 MIDI 입력·공유 RAM 담당) — 원본 `submcu.c` 를 줄 단위로 옮김.
//! 명령 분배표는 `smtab.rs`(스크립트로 만든 것). 원본의 버그(`SM_Read16` 이 같은 주소를 두 번 읽음)도 그대로.

use super::{Sc55, UART_BUFFER_SIZE};

const SM_STATUS_C: u8 = 1;
const SM_STATUS_Z: u8 = 2;
const SM_STATUS_I: u8 = 4;
const SM_STATUS_T: u8 = 32;
const SM_STATUS_N: u8 = 128;
#[allow(dead_code)]
const SM_STATUS_D: u8 = 8;

const SM_VECTOR_UART3_TX: u32 = 0;
const SM_VECTOR_UART2_TX: u32 = 1;
const SM_VECTOR_UART1_TX: u32 = 2;
const SM_VECTOR_COLLISION: u32 = 3;
const SM_VECTOR_TIMER_X: u32 = 4;
const SM_VECTOR_IPCM0: u32 = 5;
const SM_VECTOR_UART3_RX: u32 = 6;
const SM_VECTOR_UART2_RX: u32 = 7;
const SM_VECTOR_UART1_RX: u32 = 8;
const SM_VECTOR_RESET: u32 = 9;

const SM_DEV_P1_DATA: usize = 0x00;
const SM_DEV_P1_DIR: usize = 0x01;
const SM_DEV_RAM_DIR: usize = 0x02;
const SM_DEV_UART1_MODE_STATUS: usize = 0x05;
const SM_DEV_UART1_CTRL: usize = 0x06;
const SM_DEV_UART2_DATA: usize = 0x08;
const SM_DEV_UART2_MODE_STATUS: usize = 0x09;
const SM_DEV_UART2_CTRL: usize = 0x0a;
const SM_DEV_UART3_MODE_STATUS: usize = 0x0d;
const SM_DEV_UART3_CTRL: usize = 0x0e;
const SM_DEV_IPCM0: usize = 0x10;
const SM_DEV_IPCM1: usize = 0x11;
const SM_DEV_IPCM2: usize = 0x12;
const SM_DEV_IPCM3: usize = 0x13;
const SM_DEV_IPCE0: usize = 0x14;
const SM_DEV_IPCE1: usize = 0x15;
const SM_DEV_IPCE2: usize = 0x16;
const SM_DEV_IPCE3: usize = 0x17;
const SM_DEV_SEMAPHORE: usize = 0x19;
const SM_DEV_COLLISION: usize = 0x1a;
const SM_DEV_INT_ENABLE: usize = 0x1b;
const SM_DEV_INT_REQUEST: usize = 0x1c;
const SM_DEV_PRESCALER: usize = 0x1d;
const SM_DEV_TIMER: usize = 0x1e;
const SM_DEV_TIMER_CTRL: usize = 0x1f;

impl Sc55 {
    pub(super) fn sm_read(&mut self, address: u16) -> u8 {
        let mut address = address & 0x1fff;
        if address & 0x1000 != 0 {
            self.sm_rom[usize::from(address & 0xfff)]
        } else if address < 0x80 {
            self.sm_ram[usize::from(address)]
        } else if (0xc0..0xd8).contains(&address) {
            self.sm_access[usize::from(address & 0x1f)]
        } else if (0xe0..0x100).contains(&address) {
            address &= 0x1f;
            match usize::from(address) {
                SM_DEV_UART2_DATA => {
                    self.sm_uart_rx_gotbyte = 0;
                    return self.sm_uart_rx_byte;
                }
                SM_DEV_UART1_MODE_STATUS => {
                    let mut ret: u8 = 0;
                    ret |= 5;
                    return ret;
                }
                SM_DEV_UART2_MODE_STATUS => {
                    let mut ret: u8 = self.sm_uart_rx_gotbyte << 1;
                    ret |= 5;
                    return ret;
                }
                SM_DEV_UART3_MODE_STATUS => {
                    let mut ret: u8 = 0;
                    ret |= 5;
                    return ret;
                }
                SM_DEV_P1_DATA => return self.mcu_read_p1(),
                SM_DEV_P1_DIR => return self.sm_p1_dir,
                SM_DEV_PRESCALER => return self.sm_timer_prescaler,
                SM_DEV_TIMER => return self.sm_timer_counter,
                _ => {}
            }
            self.sm_device_mode[usize::from(address)]
        } else if (0x200..0x2c0).contains(&address) {
            address &= 0xff;
            if self.sm_device_mode[SM_DEV_RAM_DIR] & (1 << (address >> 5)) != 0 {
                self.sm_access[usize::from(address >> 3)] &= !(1 << (address & 7));
            }
            self.sm_shared_ram[usize::from(address)]
        } else {
            0
        }
    }

    fn sm_write(&mut self, address: u16, data: u8) {
        let mut address = address & 0x1fff;
        if address < 0x80 {
            self.sm_ram[usize::from(address)] = data;
        } else if (0xe0..0x100).contains(&address) {
            address &= 0x1f;
            match usize::from(address) {
                SM_DEV_P1_DATA => self.mcu_write_p1(data),
                SM_DEV_P1_DIR => self.sm_p1_dir = data,
                SM_DEV_IPCM0 | SM_DEV_IPCM1 | SM_DEV_IPCM2 | SM_DEV_IPCM3 => self.sm_device_mode[usize::from(address)] = data,
                SM_DEV_IPCE0 | SM_DEV_IPCE1 | SM_DEV_IPCE2 | SM_DEV_IPCE3 => self.sm_device_mode[usize::from(address)] = data,
                SM_DEV_INT_REQUEST => self.sm_device_mode[SM_DEV_INT_REQUEST] &= data,
                SM_DEV_COLLISION => {
                    self.sm_device_mode[SM_DEV_COLLISION] &= !0x7f;
                    self.sm_device_mode[SM_DEV_COLLISION] |= data & 0x7f;
                    if data & 0x80 == 0 {
                        self.sm_device_mode[SM_DEV_COLLISION] &= !0x80;
                    }
                }
                _ => self.sm_device_mode[usize::from(address)] = data,
            }
            if usize::from(address) == SM_DEV_UART3_MODE_STATUS || usize::from(address) == SM_DEV_UART3_CTRL {
                let v = (self.sm_device_mode[SM_DEV_UART3_MODE_STATUS] & 0x80) != 0
                    && (self.sm_device_mode[SM_DEV_UART3_CTRL] & 0x20) == 0;
                self.mcu_ga_set_ga_int(5, i32::from(v));
            }
        } else if (0x200..0x2c0).contains(&address) {
            address &= 0xff;
            self.sm_access[usize::from(address >> 3)] |= 1 << (address & 7);
            self.sm_shared_ram[usize::from(address)] = data;
        }
    }

    pub(super) fn sm_sys_write(&mut self, address: u32, data: u8) {
        let address = address & 0xff;
        if address < 0xc0 {
            self.sm_access[(address >> 3) as usize] |= 1 << (address & 7);
            self.sm_shared_ram[address as usize] = data;
        } else if (0xf8..0xfc).contains(&address) {
            self.sm_device_mode[SM_DEV_IPCM0 + (address & 3) as usize] = data;
            if (address & 3) == 0 {
                self.sm_device_mode[SM_DEV_INT_REQUEST] |= 0x10;
                self.sm_device_mode[SM_DEV_SEMAPHORE] &= !0x80;
            }
        } else if address == 0xff {
            self.sm_device_mode[SM_DEV_SEMAPHORE] &= !0x1f;
            self.sm_device_mode[SM_DEV_SEMAPHORE] |= data & 0x1f;
        } else if address == 0xf5 {
            self.mcu_write_p1(data);
        } else if address == 0xf6 {
            self.mcu_write_p0(data);
        } else if address == 0xf7 {
            self.sm_p0_dir = data;
        }
    }

    pub(super) fn sm_sys_read(&mut self, address: u32) -> u8 {
        let address = address & 0xff;
        if address < 0xc0 {
            if (self.sm_device_mode[SM_DEV_RAM_DIR] & (1 << (address >> 5))) == 0 {
                self.sm_access[(address >> 3) as usize] &= !(1 << (address & 7));
            }
            self.sm_shared_ram[address as usize]
        } else if (0xf8..0xfc).contains(&address) {
            if (address & 3) == 0 {
                self.sm_device_mode[SM_DEV_INT_REQUEST] |= 0x10;
            }
            let val = self.sm_device_mode[SM_DEV_IPCE0 + (address & 3) as usize];
            self.sm_device_mode[SM_DEV_IPCE0 + (address & 3) as usize] = 0; // FIXME
            val
        } else if address == 0xff {
            self.sm_device_mode[SM_DEV_SEMAPHORE]
        } else if address == 0xf5 {
            self.mcu_read_p1()
        } else if address == 0xf6 {
            self.mcu_read_p0()
        } else if address == 0xf7 {
            self.sm_p0_dir
        } else {
            0
        }
    }

    fn sm_get_vector_address(&mut self, vector: u32) -> u16 {
        let mut pc = u16::from(self.sm_read((0x1fec + vector * 2) as u16));
        pc |= u16::from(self.sm_read((0x1fec + vector * 2 + 1) as u16)) << 8;
        pc
    }

    #[inline]
    fn sm_set_status(&mut self, condition: bool, mask: u8) {
        if condition {
            self.sm.sr |= mask;
        } else {
            self.sm.sr &= !mask;
        }
    }

    pub(super) fn sm_reset(&mut self) {
        self.sm = super::SubMcu::new();
        self.sm.pc = self.sm_get_vector_address(SM_VECTOR_RESET);
    }

    pub(super) fn sm_read_advance(&mut self) -> u8 {
        // 거의 늘 롬 (0x1000 비트) — `sm_read` 의 롬 갈래를 먼저 (P6, 값 같음)
        if self.sm.pc & 0x1000 != 0 {
            let byte = self.sm_rom[usize::from(self.sm.pc & 0xfff)];
            self.sm.pc = self.sm.pc.wrapping_add(1);
            return byte;
        }
        let byte = self.sm_read(self.sm.pc);
        self.sm.pc = self.sm.pc.wrapping_add(1);
        byte
    }

    fn sm_read_advance16(&mut self) -> u16 {
        let mut word = u16::from(self.sm_read_advance());
        word |= u16::from(self.sm_read_advance()) << 8;
        word
    }

    /// 원본 `SM_Read16`: (버그) 같은 주소를 두 번 읽는다.
    fn sm_read16(&mut self, address: u16) -> u16 {
        let mut word = u16::from(self.sm_read(address));
        word |= u16::from(self.sm_read(address)) << 8;
        word
    }

    fn sm_update_nz(&mut self, val: u8) {
        self.sm_set_status(val == 0, SM_STATUS_Z);
        self.sm_set_status(val & 0x80 != 0, SM_STATUS_N);
    }

    fn sm_push_stack(&mut self, data: u8) {
        self.sm_write(u16::from(self.sm.s), data);
        self.sm.s = self.sm.s.wrapping_sub(1);
    }

    fn sm_pop_stack(&mut self) -> u8 {
        self.sm.s = self.sm.s.wrapping_add(1);
        self.sm_read(u16::from(self.sm.s))
    }

    // ------------------------------------------------------------------ 주소 방식 도우미 (원본에선 식마다 풀어 씀 — 계산 순서·잘림 같음)
    /// `SM_Read(SM_ReadAdvance())` — 영 페이지
    fn sm_zp(&mut self) -> u8 {
        let a = u16::from(self.sm_read_advance());
        self.sm_read(a)
    }
    /// `SM_Read((SM_ReadAdvance() + idx) & 0xff)`
    fn sm_zpi(&mut self, idx: u8) -> u8 {
        let a = ((u32::from(self.sm_read_advance()) + u32::from(idx)) & 0xff) as u16;
        self.sm_read(a)
    }
    /// `SM_Read(SM_ReadAdvance16())`
    fn sm_abs(&mut self) -> u8 {
        let a = self.sm_read_advance16();
        self.sm_read(a)
    }
    /// `SM_Read(SM_ReadAdvance16() + idx)`
    fn sm_absi(&mut self, idx: u8) -> u8 {
        let a = self.sm_read_advance16().wrapping_add(u16::from(idx));
        self.sm_read(a)
    }
    /// `SM_Read(SM_Read16((SM_ReadAdvance() + x) & 0xff))`
    fn sm_indx(&mut self) -> u8 {
        let zp = ((u32::from(self.sm_read_advance()) + u32::from(self.sm.x)) & 0xff) as u16;
        let a = self.sm_read16(zp);
        self.sm_read(a)
    }
    /// `SM_Read(SM_Read16(SM_ReadAdvance()) + y)`
    fn sm_indy(&mut self) -> u8 {
        let zp = u16::from(self.sm_read_advance());
        let a = self.sm_read16(zp).wrapping_add(u16::from(self.sm.y));
        self.sm_read(a)
    }

    // ------------------------------------------------------------------ 명령
    pub(super) fn sm_op_sei(&mut self, _op: u8) {
        self.sm_set_status(true, SM_STATUS_I);
    }
    pub(super) fn sm_op_cld(&mut self, _op: u8) {
        self.sm_set_status(false, SM_STATUS_D);
    }
    pub(super) fn sm_op_clt(&mut self, _op: u8) {
        self.sm_set_status(false, SM_STATUS_T);
    }

    pub(super) fn sm_op_ldx(&mut self, op: u8) {
        let mut val: u8 = 0;
        match op {
            0xa2 => val = self.sm_read_advance(),
            0xa6 => val = self.sm_zp(),
            0xb6 => val = self.sm_zpi(self.sm.y),
            0xae => val = self.sm_abs(),
            0xbe => val = self.sm_absi(self.sm.y),
            _ => {}
        }
        self.sm.x = val;
        self.sm_update_nz(self.sm.x);
    }

    pub(super) fn sm_op_ldy(&mut self, op: u8) {
        let mut val: u8 = 0;
        match op {
            0xa0 => val = self.sm_read_advance(),
            0xa4 => val = self.sm_zp(),
            0xac => val = self.sm_abs(),
            0xb4 => val = self.sm_zpi(self.sm.x),
            0xbc => val = self.sm_absi(self.sm.x),
            _ => {}
        }
        self.sm.y = val;
        self.sm_update_nz(self.sm.y);
    }

    pub(super) fn sm_op_txs(&mut self, _op: u8) {
        self.sm.s = self.sm.x;
    }

    pub(super) fn sm_op_txa(&mut self, _op: u8) {
        self.sm.a = self.sm.x;
        self.sm_update_nz(self.sm.a);
    }

    pub(super) fn sm_op_sta(&mut self, op: u8) {
        let mut dest: u16 = 0;
        match op {
            0x85 => dest = u16::from(self.sm_read_advance()),
            0x95 => dest = u16::from(self.sm_read_advance()).wrapping_add(u16::from(self.sm.x)),
            0x8d => dest = self.sm_read_advance16(),
            0x9d => dest = self.sm_read_advance16().wrapping_add(u16::from(self.sm.x)),
            0x99 => dest = self.sm_read_advance16().wrapping_add(u16::from(self.sm.y)),
            0x81 => {
                let zp = ((u32::from(self.sm_read_advance()) + u32::from(self.sm.x)) & 0xff) as u16;
                dest = self.sm_read16(zp);
            }
            0x91 => {
                let zp = u16::from(self.sm_read_advance());
                dest = self.sm_read16(zp).wrapping_add(u16::from(self.sm.y));
            }
            _ => {}
        }

        self.sm_write(dest, self.sm.a);
    }

    pub(super) fn sm_op_inx(&mut self, _op: u8) {
        self.sm.x = self.sm.x.wrapping_add(1);
        self.sm_update_nz(self.sm.x);
    }

    pub(super) fn sm_op_iny(&mut self, _op: u8) {
        self.sm.y = self.sm.y.wrapping_add(1);
        self.sm_update_nz(self.sm.y);
    }

    pub(super) fn sm_op_bbc_bbs(&mut self, op: u8) {
        let zp = (op & 4) != 0;
        let bit = (op >> 5) & 7;
        let ty = i32::from((op >> 4) & 1);
        let val: u8;

        if !zp {
            val = self.sm.a;
        } else {
            val = self.sm_zp();
        }

        let diff = self.sm_read_advance() as i8;
        let set = i32::from((val >> bit) & 1);

        if set != ty {
            self.sm.pc = self.sm.pc.wrapping_add(diff as u16);
        }
    }

    pub(super) fn sm_op_cpx(&mut self, op: u8) {
        let mut operand: u8 = 0;
        match op {
            0xe0 => operand = self.sm_read_advance(),
            0xe4 => operand = self.sm_zp(),
            0xec => operand = self.sm_abs(),
            _ => {}
        }
        let diff = i32::from(self.sm.x) - i32::from(operand);
        self.sm_set_status((diff & 0x100) == 0, SM_STATUS_C);
        self.sm_update_nz((diff & 0xff) as u8);
    }

    pub(super) fn sm_op_cpy(&mut self, op: u8) {
        let mut operand: u8 = 0;
        match op {
            0xc0 => operand = self.sm_read_advance(),
            0xc4 => operand = self.sm_zp(),
            0xcc => operand = self.sm_abs(),
            _ => {}
        }
        let diff = i32::from(self.sm.y) - i32::from(operand);
        self.sm_set_status((diff & 0x100) == 0, SM_STATUS_C);
        self.sm_update_nz((diff & 0xff) as u8);
    }

    pub(super) fn sm_op_beq(&mut self, _op: u8) {
        let diff = self.sm_read_advance() as i8;
        if (self.sm.sr & SM_STATUS_Z) != 0 {
            self.sm.pc = self.sm.pc.wrapping_add(diff as u16);
        }
    }

    pub(super) fn sm_op_bcc(&mut self, _op: u8) {
        let diff = self.sm_read_advance() as i8;
        if (self.sm.sr & SM_STATUS_C) == 0 {
            self.sm.pc = self.sm.pc.wrapping_add(diff as u16);
        }
    }

    pub(super) fn sm_op_bcs(&mut self, _op: u8) {
        let diff = self.sm_read_advance() as i8;
        if (self.sm.sr & SM_STATUS_C) != 0 {
            self.sm.pc = self.sm.pc.wrapping_add(diff as u16);
        }
    }

    pub(super) fn sm_op_ldm(&mut self, _op: u8) {
        let val = self.sm_read_advance();
        let a = u16::from(self.sm_read_advance());
        self.sm_write(a, val);
    }

    pub(super) fn sm_op_lda(&mut self, op: u8) {
        let mut val: u8 = 0;
        match op {
            0xa9 => val = self.sm_read_advance(),
            0xa5 => val = self.sm_zp(),
            0xb5 => val = self.sm_zpi(self.sm.x),
            0xad => val = self.sm_abs(),
            0xbd => val = self.sm_absi(self.sm.x),
            0xb9 => val = self.sm_absi(self.sm.y),
            0xa1 => val = self.sm_indx(),
            0xb1 => val = self.sm_indy(),
            _ => {}
        }

        if (self.sm.sr & SM_STATUS_T) == 0 {
            self.sm.a = val;
            self.sm_update_nz(val);
        } else {
            // FIXME
            self.sm_write(u16::from(self.sm.x), val);
        }
    }

    pub(super) fn sm_op_cli(&mut self, _op: u8) {
        self.sm_set_status(false, SM_STATUS_I);
    }

    pub(super) fn sm_op_stp(&mut self, _op: u8) {
        self.sm.sleep = 1;
    }

    pub(super) fn sm_op_pha(&mut self, _op: u8) {
        self.sm_push_stack(self.sm.a);
    }

    pub(super) fn sm_op_seb_clb(&mut self, op: u8) {
        let zp = (op & 4) != 0;
        let bit = (op >> 5) & 7;
        let ty = (op >> 4) & 1;
        let mut val: u8;
        let mut dest: u16 = 0;

        if !zp {
            val = self.sm.a;
        } else {
            dest = u16::from(self.sm_read_advance());
            val = self.sm_read(dest);
        }

        if ty != 0 {
            val &= !(1 << bit);
        } else {
            val |= 1 << bit;
        }

        if !zp {
            self.sm.a = val;
        } else {
            self.sm_write(dest, val);
        }
    }

    pub(super) fn sm_op_rti(&mut self, _op: u8) {
        self.sm.sr = self.sm_pop_stack();
        self.sm.pc = u16::from(self.sm_pop_stack());
        self.sm.pc |= u16::from(self.sm_pop_stack()) << 8;
    }

    pub(super) fn sm_op_pla(&mut self, _op: u8) {
        self.sm.a = self.sm_pop_stack();
        self.sm_update_nz(self.sm.a);
    }

    pub(super) fn sm_op_bra(&mut self, _op: u8) {
        let disp = self.sm_read_advance() as i8;
        self.sm.pc = self.sm.pc.wrapping_add(disp as u16);
    }

    pub(super) fn sm_op_jsr(&mut self, op: u8) {
        let mut newpc: u16 = 0;
        match op {
            0x20 => newpc = self.sm_read_advance16(),
            0x02 => {
                let zp = u16::from(self.sm_read_advance());
                newpc = self.sm_read16(zp);
            }
            0x22 => newpc = 0xff00 | u16::from(self.sm_read_advance()),
            _ => {}
        }

        self.sm_push_stack((self.sm.pc >> 8) as u8);
        self.sm_push_stack((self.sm.pc & 0xff) as u8);
        self.sm.pc = newpc;
    }

    pub(super) fn sm_op_cmp(&mut self, op: u8) {
        let mut operand: u8 = 0;
        match op {
            0xc9 => operand = self.sm_read_advance(),
            0xc5 => operand = self.sm_zp(),
            0xd5 => operand = self.sm_zpi(self.sm.x),
            0xcd => operand = self.sm_abs(),
            0xdd => operand = self.sm_absi(self.sm.x),
            0xd9 => operand = self.sm_absi(self.sm.y),
            0xc1 => operand = self.sm_indx(),
            0xd1 => operand = self.sm_indy(),
            _ => {}
        }
        let diff = i32::from(self.sm.a) - i32::from(operand);
        self.sm_set_status((diff & 0x100) == 0, SM_STATUS_C);
        self.sm_update_nz((diff & 0xff) as u8);
    }

    pub(super) fn sm_op_bne(&mut self, _op: u8) {
        let diff = self.sm_read_advance() as i8;
        if (self.sm.sr & SM_STATUS_Z) == 0 {
            self.sm.pc = self.sm.pc.wrapping_add(diff as u16);
        }
    }

    pub(super) fn sm_op_rts(&mut self, _op: u8) {
        self.sm.pc = u16::from(self.sm_pop_stack());
        self.sm.pc |= u16::from(self.sm_pop_stack()) << 8;
    }

    pub(super) fn sm_op_jmp(&mut self, op: u8) {
        match op {
            0x4c => self.sm.pc = self.sm_read_advance16(),
            0x6c => {
                let a = self.sm_read_advance16();
                self.sm.pc = self.sm_read16(a);
            }
            0xb2 => {
                let a = u16::from(self.sm_read_advance());
                self.sm.pc = self.sm_read16(a);
            }
            _ => {}
        }
    }

    pub(super) fn sm_op_ora(&mut self, op: u8) {
        let mut val: u8;
        let mut val2: u8 = 0;

        if (self.sm.sr & SM_STATUS_T) == 0 {
            val = self.sm.a;
        } else {
            // FIXME
            val = self.sm_read(u16::from(self.sm.x));
        }

        match op {
            0x09 => val2 = self.sm_read_advance(),
            0x05 => val2 = self.sm_zp(),
            0x15 => val2 = self.sm_zpi(self.sm.x),
            0x0d => val2 = self.sm_abs(),
            0x1d => val2 = self.sm_absi(self.sm.x),
            0x19 => val2 = self.sm_absi(self.sm.y),
            0x01 => val2 = self.sm_indx(),
            0x11 => val2 = self.sm_indy(),
            _ => {}
        }

        val |= val2;

        if (self.sm.sr & SM_STATUS_T) == 0 {
            self.sm.a = val;

            self.sm_update_nz(val);
        } else {
            // FIXME
            self.sm_write(u16::from(self.sm.x), val);
        }
    }

    pub(super) fn sm_op_dec(&mut self, op: u8) {
        let mut dest: u16 = 0;
        match op {
            0x1a => {
                self.sm.a = self.sm.a.wrapping_sub(1);
                self.sm_update_nz(self.sm.a);
                return;
            }
            0xc6 => dest = u16::from(self.sm_read_advance()),
            0xd6 => dest = ((u32::from(self.sm_read_advance()) + u32::from(self.sm.x)) & 0xff) as u16,
            0xce => dest = self.sm_read_advance16(),
            0xde => dest = self.sm_read_advance16().wrapping_add(u16::from(self.sm.x)),
            _ => {}
        }
        let mut val = self.sm_read(dest);
        val = val.wrapping_sub(1);
        self.sm_write(dest, val);
        self.sm_update_nz(val);
    }

    pub(super) fn sm_op_tax(&mut self, _op: u8) {
        self.sm.x = self.sm.a;
        self.sm_update_nz(self.sm.x);
    }

    pub(super) fn sm_op_stx(&mut self, op: u8) {
        let mut dest: u16 = 0;
        match op {
            0x86 => dest = u16::from(self.sm_read_advance()),
            0x96 => dest = u16::from(self.sm_read_advance()).wrapping_add(u16::from(self.sm.x)),
            0x8e => dest = self.sm_read_advance16(),
            _ => {}
        }

        self.sm_write(dest, self.sm.x);
    }

    pub(super) fn sm_op_sty(&mut self, op: u8) {
        let mut dest: u16 = 0;
        match op {
            0x84 => dest = u16::from(self.sm_read_advance()),
            0x94 => dest = ((u32::from(self.sm_read_advance()) + u32::from(self.sm.x)) & 0xff) as u16,
            0x8c => dest = self.sm_read_advance16(),
            _ => {}
        }

        self.sm_write(dest, self.sm.y);
    }

    pub(super) fn sm_op_sec(&mut self, _op: u8) {
        self.sm_set_status(true, SM_STATUS_C);
    }

    pub(super) fn sm_op_nop(&mut self, _op: u8) {}

    pub(super) fn sm_op_bpl(&mut self, _op: u8) {
        let diff = self.sm_read_advance() as i8;
        if (self.sm.sr & SM_STATUS_N) == 0 {
            self.sm.pc = self.sm.pc.wrapping_add(diff as u16);
        }
    }

    pub(super) fn sm_op_clc(&mut self, _op: u8) {
        self.sm_set_status(false, SM_STATUS_C);
    }

    pub(super) fn sm_op_and(&mut self, op: u8) {
        let mut val: u8;
        let mut val2: u8 = 0;

        if (self.sm.sr & SM_STATUS_T) == 0 {
            val = self.sm.a;
        } else {
            // FIXME
            val = self.sm_read(u16::from(self.sm.x));
        }

        match op {
            0x29 => val2 = self.sm_read_advance(),
            0x25 => val2 = self.sm_zp(),
            0x35 => val2 = self.sm_zpi(self.sm.x),
            0x2d => val2 = self.sm_abs(),
            0x3d => val2 = self.sm_absi(self.sm.x),
            0x39 => val2 = self.sm_absi(self.sm.y),
            0x21 => val2 = self.sm_indx(),
            0x31 => val2 = self.sm_indy(),
            _ => {}
        }

        val &= val2;

        if (self.sm.sr & SM_STATUS_T) == 0 {
            self.sm.a = val;

            self.sm_update_nz(val);
        } else {
            // FIXME
            self.sm_write(u16::from(self.sm.x), val);
        }
    }

    pub(super) fn sm_op_inc(&mut self, op: u8) {
        let mut dest: u16 = 0;
        match op {
            0x3a => {
                self.sm.a = self.sm.a.wrapping_add(1);
                self.sm_update_nz(self.sm.a);
                return;
            }
            0xe6 => dest = u16::from(self.sm_read_advance()),
            0xf6 => dest = ((u32::from(self.sm_read_advance()) + u32::from(self.sm.x)) & 0xff) as u16,
            0xee => dest = self.sm_read_advance16(),
            0xfe => dest = self.sm_read_advance16().wrapping_add(u16::from(self.sm.x)),
            _ => {}
        }
        let mut val = self.sm_read(dest);
        val = val.wrapping_add(1);
        self.sm_write(dest, val);
        self.sm_update_nz(val);
    }

    // ------------------------------------------------------------------ 인터럽트·타이머·UART
    fn sm_start_vector(&mut self, vector: u32) {
        self.sm_push_stack((self.sm.pc >> 8) as u8);
        self.sm_push_stack((self.sm.pc & 0xff) as u8);
        self.sm_push_stack(self.sm.sr);

        self.sm.sr |= SM_STATUS_I;
        self.sm.sleep = 0;

        self.sm.pc = self.sm_get_vector_address(vector);
    }

    fn sm_handle_interrupt(&mut self) {
        if self.sm.sr & SM_STATUS_I != 0 {
            return;
        }
        let dm = &mut self.sm_device_mode;

        if (dm[SM_DEV_UART1_CTRL] & 0x8) != 0 && (dm[SM_DEV_INT_ENABLE] & 0x80) != 0 && (dm[SM_DEV_INT_REQUEST] & 0x80) != 0 {
            dm[SM_DEV_INT_REQUEST] &= !0x80;
            self.sm_start_vector(SM_VECTOR_UART1_RX);
            return;
        }
        if (dm[SM_DEV_UART2_CTRL] & 0x8) != 0 && (dm[SM_DEV_INT_ENABLE] & 0x40) != 0 && (dm[SM_DEV_INT_REQUEST] & 0x40) != 0 {
            dm[SM_DEV_INT_REQUEST] &= !0x40;
            self.sm_start_vector(SM_VECTOR_UART2_RX);
            return;
        }
        if (dm[SM_DEV_UART3_CTRL] & 0x8) != 0 && (dm[SM_DEV_INT_ENABLE] & 0x20) != 0 && (dm[SM_DEV_INT_REQUEST] & 0x20) != 0 {
            dm[SM_DEV_INT_REQUEST] &= !0x20;
            self.sm_start_vector(SM_VECTOR_UART3_RX);
            return;
        }
        if (dm[SM_DEV_TIMER_CTRL] & 0x80) != 0 && (dm[SM_DEV_INT_ENABLE] & 0x10) != 0 && (dm[SM_DEV_INT_REQUEST] & 0x10) != 0 {
            dm[SM_DEV_INT_REQUEST] &= !0x10;
            self.sm_start_vector(SM_VECTOR_IPCM0);
            return;
        }
        if (dm[SM_DEV_TIMER_CTRL] & 0x40) != 0 && (dm[SM_DEV_INT_ENABLE] & 0x8) != 0 && (dm[SM_DEV_INT_REQUEST] & 0x8) != 0 {
            dm[SM_DEV_INT_REQUEST] &= !0x8;
            self.sm_start_vector(SM_VECTOR_TIMER_X);
            return;
        }
        if (dm[SM_DEV_COLLISION] & 0xc0) == 0xc0 {
            dm[SM_DEV_COLLISION] &= !0x80;
            self.sm_start_vector(SM_VECTOR_COLLISION);
            return;
        }
        let cts = self.sm_cts;
        if ((dm[SM_DEV_UART1_CTRL] & 0x10) == 0 || (cts & 1) != 0)
            && (dm[SM_DEV_INT_ENABLE] & 0x4) != 0
            && (dm[SM_DEV_INT_REQUEST] & 0x4) != 0
        {
            dm[SM_DEV_INT_REQUEST] &= !0x4;
            self.sm_start_vector(SM_VECTOR_UART1_TX);
            return;
        }
        if ((dm[SM_DEV_UART2_CTRL] & 0x10) == 0 || (cts & 2) != 0)
            && (dm[SM_DEV_INT_ENABLE] & 0x2) != 0
            && (dm[SM_DEV_INT_REQUEST] & 0x2) != 0
        {
            dm[SM_DEV_INT_REQUEST] &= !0x2;
            self.sm_start_vector(SM_VECTOR_UART2_TX);
            return;
        }
        if ((dm[SM_DEV_UART3_CTRL] & 0x10) == 0 || (cts & 4) != 0)
            && (dm[SM_DEV_INT_ENABLE] & 0x1) != 0
            && (dm[SM_DEV_INT_REQUEST] & 0x1) != 0
        {
            dm[SM_DEV_INT_REQUEST] &= !0x1;
            self.sm_start_vector(SM_VECTOR_UART3_TX);
        }
    }

    fn sm_update_timer(&mut self) {
        // 타이머가 멈춰 있으면(제어 비트 5 또는 잠듦) 고리는 사이클만 센다 — 한 번에 (P6, 결과 같음)
        if (self.sm_device_mode[SM_DEV_TIMER_CTRL] & 0x20) != 0 || self.sm.sleep != 0 {
            if self.sm_timer_cycles < self.sm.cycles {
                let n = (self.sm.cycles - self.sm_timer_cycles).div_ceil(16);
                self.sm_timer_cycles += 16 * n;
            }
            return;
        }
        while self.sm_timer_cycles < self.sm.cycles {
            if (self.sm_device_mode[SM_DEV_TIMER_CTRL] & 0x20) == 0 && self.sm.sleep == 0 {
                if self.sm_timer_prescaler == 0 {
                    self.sm_timer_prescaler = self.sm_device_mode[SM_DEV_PRESCALER];

                    if self.sm_timer_counter == 0 {
                        self.sm_timer_counter = self.sm_device_mode[SM_DEV_TIMER];
                        self.sm_device_mode[SM_DEV_INT_REQUEST] |= 0x8;
                    } else {
                        self.sm_timer_counter -= 1;
                    }
                } else {
                    self.sm_timer_prescaler -= 1;
                }
            }
            self.sm_timer_cycles += 16;
        }
    }

    fn sm_update_uart(&mut self) {
        if (self.sm_device_mode[SM_DEV_UART1_CTRL] & 4) == 0 {
            return; // RX disabled
        }
        if self.uart_write_ptr == self.uart_read_ptr {
            return; // no byte
        }

        if self.sm_uart_rx_gotbyte != 0 {
            return;
        }

        if self.sm.cycles < self.sm_uart_rx_delay {
            return;
        }

        self.sm_uart_rx_byte = self.uart_buffer[self.uart_read_ptr as usize];
        self.uart_read_ptr = (self.uart_read_ptr + 1) % UART_BUFFER_SIZE;
        self.sm_uart_rx_gotbyte = 1;
        self.sm_device_mode[SM_DEV_INT_REQUEST] |= 0x40;

        self.sm_uart_rx_delay = self.sm.cycles + 3000 * 4;
    }

    pub(super) fn sm_update(&mut self, cycles: u64) {
        while self.sm.cycles < cycles * 5 {
            self.sm_handle_interrupt();

            if self.sm.sleep == 0 {
                let opcode = self.sm_read_advance();

                self.sm_exec(opcode);
            }

            self.sm.cycles += 12 * 4; // FIXME

            self.sm_update_timer();
            self.sm_update_uart();
        }
    }
}

