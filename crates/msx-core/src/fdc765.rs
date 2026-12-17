// made in Kim.T.W. 수정일 : 2026-11-25
//! TC8566AF (NEC uPD765 호환) 디스크 컨트롤러 — 9.0.23 `src/fdc765.c` 의 이식 (파나소닉 디스크 ROM 57, turbo R 143).
//!
//! 드라이브와 이미지는 [`crate::fdc::Fdc`] 의 것(`drv[]`·`motor`·`drive`·`last_access`)을 같이 쓴다.
//! 레지스터(디스크 ROM 영역): 0x7FF2 DOR(쓰기: 비트 0~1 드라이브, 비트 2 리셋 해제, 비트 4~7 모터),
//! 0x7FF4 MSR(읽기), 0x7FF5 데이터(읽기·쓰기). DMA 없이 CPU 가 바이트마다 주고받는다.
//!
//! 9.0.23 C 구현과 **같은 입력에 같은 출력**이어야 한다 — `testdata/fdc765_ref_expected.txt` 와 무작위 입력 시험으로 비교한다.
//! 한 가지 다른 점: C 는 FORMAT TRACK 의 섹터 수 `sc` 가 128 을 넘으면 512 바이트 버퍼를 넘겨 쓴다(정의되지 않은 동작).
//! 여기서는 넘치는 바이트를 버린다(C 와 같은 결과를 내는 입력 범위에서는 차이가 없다).

use crate::fdc::{Fdc, FdcDrive};

const PH_CMD: i32 = 0;
const PH_EXEC_READ: i32 = 1;
const PH_EXEC_WRITE: i32 = 2;
const PH_EXEC_FORMAT: i32 = 3;
const PH_RESULT: i32 = 4;

fn cmd_len(c: u8) -> i32 {
    match c & 0x1F {
        0x03 => 3,                      // SPECIFY
        0x04 => 2,                      // SENSE DRIVE STATUS
        0x05 | 0x06 | 0x09 | 0x0C => 9, // WRITE / READ DATA
        0x07 => 2,                      // RECALIBRATE
        0x08 => 1,                      // SENSE INTERRUPT STATUS
        0x0A => 2,                      // READ ID
        0x0D => 6,                      // FORMAT TRACK
        0x0F => 3,                      // SEEK
        _ => 1,
    }
}

#[derive(Debug, Clone)]
pub struct Fdc765 {
    pub phase: i32,
    pub cmd: [u8; 9],
    pub cmd_pos: i32,
    pub res: [u8; 7],
    pub res_len: i32,
    pub res_pos: i32,
    pub buf: [u8; 512],
    pub pos: i32,
    pub us: i32,
    pub hd: i32,
    pub mt: bool,
    pub sc: i32,
    pub c: u8,
    pub h: u8,
    pub r: u8,
    pub n: u8,
    pub eot: u8,
    pub fill: u8,
    pub pcn: [u8; 2],
    pub int_pending: bool,
    pub int_st0: u8,
    /// 디스크 시간 흉내: 이때까지 실행 단계 RQM 없음
    pub ready_at: u64,
}

impl Default for Fdc765 {
    fn default() -> Self {
        Self {
            phase: 0,
            cmd: [0; 9],
            cmd_pos: 0,
            res: [0; 7],
            res_len: 0,
            res_pos: 0,
            buf: [0; 512],
            pos: 0,
            us: 0,
            hd: 0,
            mt: false,
            sc: 0,
            c: 0,
            h: 0,
            r: 0,
            n: 0,
            eot: 0,
            fill: 0,
            pcn: [0; 2],
            int_pending: false,
            int_st0: 0,
            ready_at: 0,
        }
    }
}

/// 드라이브 `d` 의 칸. 드라이브가 1대면 B = 없는 드라이브(2).
fn drv_idx(f: &Fdc<'_>, d: i32) -> usize {
    if (d & 1) != 0 && f.ndrives == 1 { 2 } else { (d & 1) as usize }
}

fn absent(f: &Fdc<'_>, d: i32) -> bool {
    (d & 1) != 0 && f.ndrives == 1
}

fn sec_off(v: &FdcDrive<'_>, track: i32, side: i32, sec: i32) -> i64 {
    if v.data.is_none() || sec < 1 || sec > v.spt || track >= v.tracks || side >= v.sides {
        return -1;
    }
    let off = ((i64::from(track) * i64::from(v.sides) + i64::from(side)) * i64::from(v.spt) + i64::from(sec - 1)) * 512;
    if off + 512 <= i64::from(v.size) { off } else { -1 }
}

impl Fdc765 {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn result7(&mut self, st0: u8, st1: u8, st2: u8) {
        self.res = [st0, st1, st2, self.c, self.h, self.r, self.n];
        self.res_len = 7;
        self.res_pos = 0;
        self.phase = PH_RESULT;
    }

    /// 지금 섹터를 버퍼로 (읽기). 실패하면 결과 단계.
    fn load(&mut self, f: &mut Fdc<'_>) -> bool {
        let di = drv_idx(f, self.us);
        let off = sec_off(&f.drv[di], f.drv[di].head, self.hd, i32::from(self.r));
        if off < 0 {
            let st1 = if f.drv[di].data.is_some() { 0x04 } else { 0x05 };
            self.result7((0x40 | (self.hd << 2) | self.us) as u8, st1, 0); // 섹터 없음
            return false;
        }
        let off = off as usize;
        if let Some(d) = f.drv[di].data.as_deref() {
            self.buf.copy_from_slice(&d[off..off + 512]);
        }
        self.pos = 0;
        f.last_access[(self.us & 1) as usize] = f.now;
        true
    }

    fn execute(&mut self, f: &mut Fdc<'_>) {
        let op = self.cmd[0] & 0x1F;
        self.us = i32::from(self.cmd[1] & 3);
        self.hd = i32::from((self.cmd[1] >> 2) & 1);
        let di = drv_idx(f, self.us);
        f.drive = self.us & 1;
        f.side = self.hd;
        match op {
            0x03 => self.phase = PH_CMD, // SPECIFY
            0x04 => {
                // SENSE DRIVE STATUS → ST3
                let mut st3 = (self.us | (self.hd << 2)) as u8;
                if f.drv[di].data.is_some() {
                    st3 |= 0x20 | if f.drv[di].sides > 1 { 0x08 } else { 0 };
                }
                if f.drv[di].head == 0 && !absent(f, self.us) {
                    st3 |= 0x10; // 없는 드라이브는 트랙 0 신호가 없음
                }
                if f.drv[di].data.is_some() && f.drv[di].wp {
                    st3 |= 0x40;
                }
                self.res[0] = st3;
                self.res_len = 1;
                self.res_pos = 0;
                self.phase = PH_RESULT;
            }
            0x07 => {
                // RECALIBRATE
                f.drv[di].head = 0;
                self.pcn[(self.us & 1) as usize] = 0;
                self.int_pending = true;
                self.int_st0 = if absent(f, self.us) { 0x70 | self.us as u8 } else { 0x20 | self.us as u8 }; // 없는 드라이브: 비정상 + 장치 확인
                self.phase = PH_CMD;
            }
            0x0F => {
                // SEEK
                f.drv[di].head = i32::from(self.cmd[2]);
                self.pcn[(self.us & 1) as usize] = self.cmd[2];
                self.int_pending = true;
                self.int_st0 = (0x20 | self.us | (self.hd << 2)) as u8;
                self.phase = PH_CMD;
            }
            0x08 => {
                // SENSE INTERRUPT STATUS
                if self.int_pending {
                    self.res[0] = self.int_st0;
                    self.res[1] = self.pcn[usize::from(self.int_st0 & 1)];
                    self.res_len = 2;
                    self.int_pending = false;
                } else {
                    self.res[0] = 0x80;
                    self.res_len = 1;
                }
                self.res_pos = 0;
                self.phase = PH_RESULT;
            }
            0x0A => {
                // READ ID
                self.c = f.drv[di].head as u8;
                self.h = self.hd as u8;
                self.r = 1;
                self.n = 2;
                let has = f.drv[di].data.is_some();
                let st0 = if has { (self.us | (self.hd << 2)) as u8 } else { (0x40 | self.us) as u8 };
                self.result7(st0, if has { 0 } else { 0x01 }, 0);
            }
            0x06 | 0x0C => {
                // READ DATA
                self.c = self.cmd[2];
                self.h = self.cmd[3];
                self.r = self.cmd[4];
                self.n = self.cmd[5];
                self.eot = self.cmd[6];
                self.mt = self.cmd[0] & 0x80 != 0;
                if f.drv[di].data.is_none() {
                    self.result7((0x48 | self.us) as u8, 0, 0); // 준비 안 됨
                    return;
                }
                if self.load(f) {
                    self.phase = PH_EXEC_READ;
                }
            }
            0x05 | 0x09 => {
                // WRITE DATA
                self.c = self.cmd[2];
                self.h = self.cmd[3];
                self.r = self.cmd[4];
                self.n = self.cmd[5];
                self.eot = self.cmd[6];
                self.mt = self.cmd[0] & 0x80 != 0;
                if f.drv[di].data.is_none() {
                    self.result7((0x48 | self.us) as u8, 0, 0);
                    return;
                }
                if f.drv[di].wp {
                    self.result7((0x40 | self.us) as u8, 0x02, 0); // 쓰기 보호
                    return;
                }
                if sec_off(&f.drv[di], f.drv[di].head, self.hd, i32::from(self.r)) < 0 {
                    self.result7((0x40 | self.us) as u8, 0x04, 0);
                    return;
                }
                self.pos = 0;
                self.phase = PH_EXEC_WRITE;
            }
            0x0D => {
                // FORMAT TRACK: 섹터마다 C H R N 4바이트
                if f.drv[di].data.is_none() || f.drv[di].wp {
                    self.result7((0x40 | self.us) as u8, if f.drv[di].wp { 0x02 } else { 0 }, 0);
                    return;
                }
                self.n = self.cmd[2];
                self.sc = i32::from(self.cmd[3]);
                self.fill = self.cmd[5];
                self.pos = 0;
                self.phase = PH_EXEC_FORMAT;
            }
            _ => {
                // 지원 안 함 → ST0 = 0x80
                self.res[0] = 0x80;
                self.res_len = 1;
                self.res_pos = 0;
                self.phase = PH_RESULT;
            }
        }
    }

    /// 섹터 하나가 끝났을 때: MSX 기종(파나소닉 MSX2·2+·turbo R)은 섹터마다 TC 가 들어와 정상 종료한다.
    /// 결과의 R 은 다음 섹터 (EOT 였으면 다음 실린더의 1번).
    fn next_sector(&mut self) {
        if self.r >= self.eot {
            self.r = 1;
            if self.mt && self.hd == 0 {
                self.h = 1;
            } else {
                self.c = self.c.wrapping_add(1);
            }
        } else {
            self.r += 1;
        }
        self.result7((self.us | (self.hd << 2)) as u8, 0, 0);
    }

    pub fn poll(&mut self, now: u64) {
        if self.ready_at != 0 && (now >= self.ready_at || (self.phase != PH_EXEC_READ && self.phase != PH_EXEC_WRITE)) {
            self.ready_at = 0;
        }
    }

    /// 주 상태 레지스터.
    pub fn msr(&self) -> u8 {
        if self.ready_at != 0 {
            return 0x30; // 섹터를 기다리는 중 (EXM CB, RQM 없음)
        }
        match self.phase {
            PH_CMD => 0x80 | if self.cmd_pos != 0 { 0x10 } else { 0 }, // RQM, (명령 받는 중이면 CB)
            PH_EXEC_READ => 0xF0,                                       // RQM DIO EXM CB
            PH_EXEC_WRITE | PH_EXEC_FORMAT => 0xB0,                     // RQM EXM CB
            _ => 0xD0,                                                  // RQM DIO CB (결과)
        }
    }

    pub fn read_data(&mut self, f: &mut Fdc<'_>) -> u8 {
        if self.ready_at != 0 && self.phase == PH_EXEC_READ {
            return 0xFF;
        }
        if self.phase == PH_EXEC_READ {
            let v = self.buf[self.pos as usize];
            self.pos += 1;
            if self.pos >= 512 {
                let _ = f;
                self.next_sector();
            }
            return v;
        }
        if self.phase == PH_RESULT {
            let v = self.res[self.res_pos as usize];
            self.res_pos += 1;
            if self.res_pos >= self.res_len {
                self.phase = PH_CMD;
            }
            return v;
        }
        0xFF
    }

    pub fn write_data(&mut self, f: &mut Fdc<'_>, v: u8) {
        let di = drv_idx(f, self.us);
        match self.phase {
            PH_CMD => {
                self.cmd[self.cmd_pos as usize] = v;
                self.cmd_pos += 1;
                if self.cmd_pos >= cmd_len(self.cmd[0]) {
                    self.cmd_pos = 0;
                    self.execute(f);
                }
            }
            PH_EXEC_WRITE => {
                if self.ready_at != 0 {
                    return;
                }
                self.buf[self.pos as usize] = v;
                self.pos += 1;
                if self.pos >= 512 {
                    let off = sec_off(&f.drv[di], f.drv[di].head, self.hd, i32::from(self.r));
                    if off >= 0 {
                        let off = off as usize;
                        if let Some(d) = f.drv[di].data.as_deref_mut() {
                            d[off..off + 512].copy_from_slice(&self.buf);
                        }
                        mark(&mut f.drv[di], off as u32);
                    }
                    f.last_access[(self.us & 1) as usize] = f.now;
                    self.next_sector();
                }
            }
            PH_EXEC_FORMAT => {
                if (self.pos as usize) < self.buf.len() {
                    self.buf[self.pos as usize] = v; // C 는 여기서 넘쳐 쓸 수 있다(sc > 128) — 넘치는 바이트는 버린다
                }
                self.pos += 1;
                if self.pos >= self.sc * 4 {
                    // C H R N 목록을 다 받음: 섹터를 채움
                    for i in 0..self.sc {
                        let r = self.buf.get((i * 4 + 2) as usize).copied().unwrap_or(0);
                        let off = sec_off(&f.drv[di], f.drv[di].head, self.hd, i32::from(r));
                        if off >= 0 {
                            let off = off as usize;
                            if let Some(d) = f.drv[di].data.as_deref_mut() {
                                d[off..off + 512].fill(self.fill);
                            }
                            mark(&mut f.drv[di], off as u32);
                        }
                    }
                    self.c = f.drv[di].head as u8;
                    self.h = self.hd as u8;
                    self.r = 1;
                    self.result7((self.us | (self.hd << 2)) as u8, 0, 0);
                }
            }
            _ => {}
        }
    }
}

/// 섹터를 썼음을 드라이브에 알린다(`dirty` 와 바뀐 범위).
fn mark(v: &mut FdcDrive<'_>, off: u32) {
    v.mark_changed(off, 512);
}

impl crate::state::Field for Fdc765 {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; phase, cmd, cmd_pos, res, res_len, res_pos, buf, pos, us, hd, mt, sc, c, h, r, n, eot, fill, pcn, int_pending, int_st0, ready_at);
        v.leave();
    }
}

