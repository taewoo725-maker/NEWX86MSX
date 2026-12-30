// made in Kim.T.W. 수정일 : 2026-12-30
//! WD2793 / MB8877A 계열 디스크 컨트롤러와 드라이브 2대 — 9.0.23 `src/fdc.c`·`fdc.h` 의 이식 (단계 4 첫 조각).
//!
//! 디스크 이미지는 메모리에 있는 `.dsk`(섹터 연속 배열)다. 크기로 형식을 정한다:
//! 360 KiB = 80트랙 1면 9섹터, 720 KiB = 80트랙 2면 9섹터, 1.44 MiB = 80트랙 2면 18섹터, 180 KiB = 40트랙 1면 9섹터, 320/640 KiB = 8섹터.
//! 부트 섹터의 BPB 가 맞으면 그것을 따른다(같은 크기의 5.25" 40트랙 2면과 3.5" 80트랙 1면을 나눔).
//! 명령은 즉시 처리하고, 데이터는 데이터 레지스터로 한 바이트씩 오간다(DRQ). 회전은 300 rpm(200 ms)으로 보고 처음 4 ms 동안 INDEX 비트를 켠다.
//!
//! 이 이식은 9.0.23 C 구현과 **같은 입력에 같은 출력**이어야 한다 — `testdata/fdc_ref_expected.txt`(C 가 낸 기준값)와 무작위 입력 시험으로 비교한다.

/// 3.579545 MHz × 0.2 s
const T_PER_REV: u64 = 715_909;
/// 4 ms
const T_INDEX: u64 = 14_318;

/// 드라이브 하나. 이미지는 빌려 온 메모리다(없으면 빈 드라이브).
#[derive(Debug, Default)]
pub struct FdcDrive<'a> {
    pub data: Option<&'a mut [u8]>,
    pub size: u32,
    /// 쓰기 보호
    pub wp: bool,
    /// 바뀜(프런트엔드가 저장 후 지움)
    pub dirty: bool,
    pub sides: i32,
    pub spt: i32,
    pub tracks: i32,
    /// 헤드가 있는 물리 트랙
    pub head: i32,
    /// 바뀐 바이트 범위 [dlo, dhi) (`dirty` 일 때만 뜻이 있음)
    pub dlo: u32,
    pub dhi: u32,
}

impl FdcDrive<'_> {
    /// 섹터를 썼음: dirty 와 바뀐 범위
    pub fn mark_changed(&mut self, off: u32, len: u32) {
        self.mark(off, len);
    }

    fn mark(&mut self, off: u32, len: u32) {
        if !self.dirty {
            self.dlo = off;
            self.dhi = off + len;
        } else {
            self.dlo = self.dlo.min(off);
            self.dhi = self.dhi.max(off + len);
        }
        self.dirty = true;
    }
}

#[derive(Debug)]
pub struct Fdc<'a> {
    pub status: u8,
    pub track: u8,
    pub sector: u8,
    pub data: u8,
    pub cmd: u8,
    pub drive: i32,
    pub side: i32,
    pub motor: bool,
    pub irq: bool,
    pub drq: bool,
    /// 마지막 명령 종류 1~4
    pub busy_type: i32,
    pub step_dir: i32,
    /// 0 없음, 1 읽기, 2 쓰기, 3 주소 읽기, 4 트랙 쓰기
    pub xfer: i32,
    pub buf: [u8; 6400],
    pub pos: i32,
    pub len: i32,
    pub multi: bool,
    /// 마지막으로 알려 준 시간 (T-state)
    pub now: u64,
    /// 드라이브별 마지막 데이터 접근 시간 (LED 깜박임)
    pub last_access: [u64; 2],
    /// 0 = A, 1 = B, 2 = 선택 없음 (항상 비어 있음)
    pub drv: [FdcDrive<'a>; 3],
    /// 연결된 드라이브 수 (1 이면 B 는 없음 → 디스크 롬이 가상 B 드라이브로). 0 = 2대
    pub ndrives: i32,
    /// 이 시간(T-state)에 섹터 준비(DRQ). 0 = 기다림 없음
    pub ready_at: u64,
}

impl Default for Fdc<'_> {
    fn default() -> Self {
        let mut f = Self {
            status: 0,
            track: 0,
            sector: 0,
            data: 0,
            cmd: 0,
            drive: 0,
            side: 0,
            motor: false,
            irq: false,
            drq: false,
            busy_type: 0,
            step_dir: 0,
            xfer: 0,
            buf: [0; 6400],
            pos: 0,
            len: 0,
            multi: false,
            now: 0,
            last_access: [0; 2],
            drv: [FdcDrive::default(), FdcDrive::default(), FdcDrive::default()],
            ndrives: 0,
            ready_at: 0,
        };
        f.reset();
        f
    }
}

impl<'a> Fdc<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    /// 지금 고른 드라이브의 칸(없는 드라이브 = 2).
    fn cur(&self) -> usize {
        if self.drive == 0 || (self.drive == 1 && self.ndrives != 1) { self.drive as usize } else { 2 }
    }

    /// 드라이브·이미지는 그대로 두고 컨트롤러만 처음 상태로.
    pub fn reset(&mut self) {
        self.status = 0;
        self.track = 0;
        self.data = 0;
        self.cmd = 0;
        self.drive = 0;
        self.side = 0;
        self.motor = false;
        self.irq = false;
        self.drq = false;
        self.busy_type = 0;
        self.xfer = 0;
        self.buf = [0; 6400];
        self.pos = 0;
        self.len = 0;
        self.multi = false;
        self.now = 0;
        self.last_access = [0; 2];
        self.ready_at = 0;
        self.drv[0].head = 0;
        self.drv[1].head = 0;
        self.step_dir = 1;
        self.sector = 1;
    }

    /// 드라이브 `d`(0·1)에 이미지를 넣는다. 형식은 크기와 부트 섹터 BPB 로 정한다.
    pub fn insert(&mut self, d: usize, data: &'a mut [u8], wp: bool) {
        let size = data.len() as u32;
        let (mut tracks, mut sides, mut spt);
        match size {
            184_320 => (tracks, sides, spt) = (40, 1, 9),
            163_840 => (tracks, sides, spt) = (40, 1, 8),
            327_680 => (tracks, sides, spt) = (80, 1, 8),
            368_640 => (tracks, sides, spt) = (80, 1, 9),
            655_360 => (tracks, sides, spt) = (80, 2, 8),
            1_474_560 => (tracks, sides, spt) = (80, 2, 18),
            _ => (tracks, sides, spt) = (((size / (512 * 2 * 9)) as i32).max(1), 2, 9),
        }
        // 부트 섹터의 BPB 가 맞으면 그것을 따름
        if data.len() >= 512 {
            let rd = |o: usize| u32::from(data[o]) | (u32::from(data[o + 1]) << 8);
            let (bps, bspt, heads, tot) = (rd(11), rd(24), rd(26), rd(19));
            if bps == 512 && (8..=18).contains(&bspt) && (1..=2).contains(&heads) && tot * 512 == size && tot % (bspt * heads) == 0 && data[21] >= 0xF0 {
                spt = bspt as i32;
                sides = heads as i32;
                tracks = (tot / (bspt * heads)) as i32;
            }
        }
        let v = &mut self.drv[d & 1];
        v.data = Some(data);
        v.size = size;
        v.wp = wp;
        v.dirty = false;
        v.tracks = tracks;
        v.sides = sides;
        v.spt = spt;
    }

    /// 이미지를 빼서 돌려준다(없으면 `None`).
    pub fn eject(&mut self, d: usize) -> Option<&'a mut [u8]> {
        let v = &mut self.drv[d & 1];
        v.size = 0;
        v.data.take()
    }

    fn index_on(&self) -> bool {
        self.drv[self.cur()].data.is_some() && self.motor && (self.now % T_PER_REV) < T_INDEX
    }

    /// 섹터 위치 (바이트). 없으면 -1
    fn sector_off(&self, sec: i32) -> i64 {
        let v = &self.drv[self.cur()];
        if v.data.is_none() || sec < 1 || sec > v.spt || v.head >= v.tracks {
            return -1;
        }
        if self.side >= v.sides {
            return -1;
        }
        let lba = (i64::from(v.head) * i64::from(v.sides) + i64::from(self.side)) * i64::from(v.spt) + i64::from(sec - 1);
        let off = lba * 512;
        if off + 512 <= i64::from(v.size) { off } else { -1 }
    }

    fn end_cmd(&mut self) {
        self.status &= !0x03; // BUSY, DRQ 해제
        self.drq = false;
        self.irq = true;
        self.xfer = 0;
    }

    fn type1_status(&self) -> u8 {
        let ci = self.cur();
        let v = &self.drv[ci];
        let mut s = self.status & 0x18; // 탐색 오류, CRC
        if v.data.is_none() {
            s |= 0x80;
        }
        if v.data.is_some() && v.wp {
            s |= 0x40;
        }
        s |= 0x20; // 헤드 내려옴
        if v.head == 0 && ci != 2 {
            s |= 0x04; // 없는 드라이브는 트랙 0 신호가 오지 않음
        }
        if self.index_on() {
            s |= 0x02;
        }
        s
    }

    fn touch(&mut self) {
        if (0..=1).contains(&self.drive) {
            self.last_access[self.drive as usize] = self.now;
        }
    }

    fn sector_wait(&mut self) {
        // 섹터 바로 준비 (디스크 시간 흉내 없앰)
        self.drq = true;
        self.status |= 0x02;
    }

    /// 시간 흉내: `ready_at` 이 되면 DRQ.
    pub fn poll(&mut self, now: u64) {
        if self.ready_at != 0 && now >= self.ready_at && self.xfer != 0 {
            self.ready_at = 0;
            self.drq = true;
            self.status |= 0x02;
        }
        if self.xfer == 0 {
            self.ready_at = 0;
        }
    }

    fn load_sector(&mut self) -> bool {
        self.touch();
        let off = self.sector_off(i32::from(self.sector));
        if off < 0 {
            self.status = (self.status & !0x01) | 0x10; // RNF
            self.end_cmd();
            return false;
        }
        let ci = self.cur();
        let off = off as usize;
        if let Some(d) = self.drv[ci].data.as_deref() {
            self.buf[..512].copy_from_slice(&d[off..off + 512]);
        }
        self.pos = 0;
        self.len = 512;
        self.sector_wait();
        true
    }

    fn track_write_commit(&mut self) {
        // 포맷: 바이트 흐름에서 ID 표시(FE) 뒤 C H R N, 데이터 표시(FB) 뒤 512바이트를 찾아 섹터에 쓴다
        let ci = self.cur();
        let len = self.len;
        let mut i = 0i32;
        while i + 5 < len {
            if self.buf[i as usize] != 0xFE {
                i += 1;
                continue;
            }
            let r = i32::from(self.buf[(i + 3) as usize]);
            let mut j = i + 5;
            while j < i + 60 && j + 512 < len {
                if self.buf[j as usize] != 0xFB {
                    j += 1;
                    continue;
                }
                let off = self.sector_off(r);
                if off >= 0 {
                    let off = off as usize;
                    let (a, b) = (j as usize + 1, j as usize + 513);
                    if let Some(d) = self.drv[ci].data.as_deref_mut() {
                        d[off..off + 512].copy_from_slice(&self.buf[a..b]);
                    }
                    self.drv[ci].mark(off as u32, 512);
                }
                i = j + 512;
                break;
            }
            i += 1;
        }
    }

    fn command(&mut self, c: u8) {
        let ci = self.cur();
        self.cmd = c;
        self.irq = false;
        if (c & 0xF0) == 0xD0 {
            // 강제 인터럽트
            self.xfer = 0;
            self.drq = false;
            self.status = self.type1_status();
            self.busy_type = 1;
            if c & 0x08 != 0 {
                self.irq = true;
            }
            return;
        }
        if c & 0x80 == 0 {
            // 종류 I
            self.busy_type = 1;
            self.status = 0;
            let op = c >> 4;
            if op == 0 {
                self.drv[ci].head = 0;
                self.track = 0;
            } else if op == 1 {
                let delta = i32::from(self.data) - i32::from(self.track);
                let v = &mut self.drv[ci];
                v.head += delta;
                v.head = v.head.clamp(0, 85);
                self.track = self.data;
            } else {
                if (4..=5).contains(&op) {
                    self.step_dir = 1;
                }
                if op >= 6 {
                    self.step_dir = -1;
                }
                let v = &mut self.drv[ci];
                v.head += self.step_dir;
                v.head = v.head.clamp(0, 85);
                if c & 0x10 != 0 {
                    self.track = self.track.wrapping_add(self.step_dir as u8);
                }
            }
            let v = &self.drv[ci];
            if (c & 0x04) != 0 && v.data.is_some() && v.head != i32::from(self.track) {
                self.status |= 0x10; // 확인 실패 = 탐색 오류
            }
            if op == 0 && ci == 2 {
                self.status |= 0x10; // 없는 드라이브는 트랙 0을 못 찾음
            }
            self.status = self.type1_status() | (self.status & 0x10);
            self.irq = true;
            return;
        }
        self.busy_type = if c & 0x40 != 0 { 3 } else { 2 };
        self.status = 0x01; // BUSY
        if self.drv[ci].data.is_none() {
            self.status = 0x80;
            self.irq = true;
            return;
        }
        match c & 0xF0 {
            0x80 | 0x90 => {
                // 섹터 읽기
                self.multi = c & 0x10 != 0;
                self.xfer = 1;
                self.load_sector();
            }
            0xA0 | 0xB0 => {
                // 섹터 쓰기
                if self.drv[ci].wp {
                    self.status = 0x40;
                    self.irq = true;
                    return;
                }
                if self.sector_off(i32::from(self.sector)) < 0 {
                    self.status = 0x10;
                    self.irq = true;
                    return;
                }
                self.multi = c & 0x10 != 0;
                self.xfer = 2;
                self.pos = 0;
                self.len = 512;
                self.sector_wait();
            }
            0xC0 => {
                // 주소 읽기
                let head = self.drv[ci].head;
                self.buf[0] = head as u8;
                self.buf[1] = self.side as u8;
                self.buf[2] = 1;
                self.buf[3] = 2;
                self.buf[4] = 0;
                self.buf[5] = 0;
                self.sector = head as u8;
                self.xfer = 3;
                self.pos = 0;
                self.len = 6;
                self.drq = true;
                self.status |= 0x02;
            }
            0xE0 => {
                // 트랙 읽기: 지원 안 함 (빈 완료)
                self.end_cmd();
            }
            0xF0 => {
                // 트랙 쓰기 (포맷)
                if self.drv[ci].wp {
                    self.status = 0x40;
                    self.irq = true;
                    return;
                }
                self.xfer = 4;
                self.pos = 0;
                self.len = 0;
                self.drq = true;
                self.status |= 0x02;
            }
            _ => {}
        }
    }

    /// 레지스터 읽기: `reg` 0 상태, 1 트랙, 2 섹터, 3 데이터. `now` = T-state.
    pub fn read(&mut self, reg: u8, now: u64) -> u8 {
        self.now = now;
        self.poll(now);
        match reg & 3 {
            0 => {
                self.irq = false;
                if self.busy_type == 1 {
                    return self.type1_status() | (self.status & 0x10);
                }
                let mut s = self.status;
                if self.drv[self.cur()].data.is_none() {
                    s |= 0x80;
                }
                if self.drq {
                    s |= 0x02;
                }
                s
            }
            1 => self.track,
            2 => self.sector,
            _ => {
                if (self.xfer == 1 || self.xfer == 3) && self.ready_at != 0 {
                    return self.data; // 아직 준비 안 됨
                }
                if self.xfer == 1 || self.xfer == 3 {
                    self.data = self.buf[self.pos as usize];
                    self.pos += 1;
                    if self.pos >= self.len {
                        if self.xfer == 1 && self.multi {
                            self.sector = self.sector.wrapping_add(1);
                            if self.sector_off(i32::from(self.sector)) >= 0 {
                                self.load_sector();
                                return self.data;
                            }
                        }
                        self.status &= !0x10;
                        self.end_cmd();
                    }
                }
                self.data
            }
        }
    }

    /// 레지스터 쓰기.
    pub fn write(&mut self, reg: u8, v: u8, now: u64) {
        self.now = now;
        self.poll(now);
        match reg & 3 {
            0 => self.command(v),
            1 => {
                if self.status & 0x01 == 0 || self.busy_type == 1 {
                    self.track = v;
                }
            }
            2 => {
                if self.status & 0x01 == 0 || self.busy_type == 1 {
                    self.sector = v;
                }
            }
            _ => {
                self.data = v;
                if self.xfer != 0 {
                    self.touch();
                }
                if self.xfer == 2 && self.ready_at != 0 {
                    return; // 아직 준비 안 됨
                }
                if self.xfer == 2 {
                    self.buf[self.pos as usize] = v;
                    self.pos += 1;
                    if self.pos >= 512 {
                        let off = self.sector_off(i32::from(self.sector));
                        if off >= 0 {
                            let (ci, off) = (self.cur(), off as usize);
                            if let Some(d) = self.drv[ci].data.as_deref_mut() {
                                d[off..off + 512].copy_from_slice(&self.buf[..512]);
                            }
                            self.drv[ci].mark(off as u32, 512);
                        }
                        if self.multi && self.sector_off(i32::from(self.sector) + 1) >= 0 {
                            self.sector = self.sector.wrapping_add(1);
                            self.pos = 0;
                            self.sector_wait();
                        } else {
                            self.end_cmd();
                        }
                    }
                } else if self.xfer == 4 {
                    if (self.len as usize) < self.buf.len() {
                        self.buf[self.len as usize] = v;
                        self.len += 1;
                    }
                    if self.len >= 6250 {
                        self.track_write_commit();
                        self.end_cmd();
                    }
                }
            }
        }
    }
}

impl<'a> crate::state::Field for FdcDrive<'a> {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        // 이미지 내용(`data`)은 저장하지 않는다. 불러올 때는 헤드 자리만 받고, 크기·보호·모양·아직 저장 안 한 자리는 지금 꽂힌 이미지 것을 지킨다
        // (다른 크기의 디스크를 꽂은 채 불러오면 없는 자리를 읽다 멈췄고, 저장 안 한 표시가 지워져 바뀐 내용을 잃었다)
        let now = (self.size, self.wp, self.dirty, self.sides, self.spt, self.tracks, self.dlo, self.dhi);
        crate::st_fields!(v, self; size, wp, dirty, sides, spt, tracks, head, dlo, dhi);
        if v.loading() {
            (self.size, self.wp, self.dirty, self.sides, self.spt, self.tracks, self.dlo, self.dhi) = now;
        }
        v.leave();
    }
}

impl<'a> crate::state::Field for Fdc<'a> {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; status, track, sector, data, cmd, drive, side, motor, irq, drq, busy_type, step_dir, xfer, buf, pos, len, multi, now, last_access);
        crate::state::each(&mut self.drv, v, "drv");
        crate::st_fields!(v, self; ndrives, ready_at);
        v.leave();
    }
}

