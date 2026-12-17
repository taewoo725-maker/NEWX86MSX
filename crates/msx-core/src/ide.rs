// made in Kim.T.W. 수정일 : 2026-12-09
//! ATA 하드 디스크 (PIO, LBA28·CHS, 512바이트 섹터) — 9.0.23 `src/ide.c` 이식.
//!
//! 섹터 읽기·쓰기는 [`SectorIo`] 로 (이미지 전체를 메모리에 올리지 않고 USB 파일을 섹터 단위로 다룰 수 있게).
//! 명령: IDENTIFY DEVICE(EC), READ SECTORS(20/21), WRITE SECTORS(30/31), READ VERIFY(40/41), SET FEATURES(EF),
//! INITIALIZE DEVICE PARAMETERS(91), RECALIBRATE(1x), SEEK(7x), DIAGNOSTICS(90), SET MULTIPLE(C6), IDLE·STANDBY 계열(E0~E5, 성공만).
//! 마스터·슬레이브: 공용 레지스터는 둘 다에 쓰고, 읽기·명령·자료는 DEV 비트(헤드 레지스터 비트 4)로 고른 장치.

const ST_BSY: u8 = 0x80;
const ST_DRDY: u8 = 0x40;
const ST_DSC: u8 = 0x10;
const ST_DRQ: u8 = 0x08;
const ST_ERR: u8 = 0x01;

/// 섹터 저장소. 성공하면 `true`.
pub trait SectorIo {
    fn read(&mut self, lba: u32, buf: &mut [u8; 512]) -> bool;
    fn write(&mut self, lba: u32, buf: &[u8; 512]) -> bool;
    /// 기다리지 않고 바로 답할 수 있으면 `Some(성공 여부)`, 못 하면 `None`(비동기 요청으로 맡긴다).
    fn try_read(&mut self, _lba: u32, _buf: &mut [u8; 512]) -> Option<bool> {
        None
    }
    /// 동기 모드([`Ide::pump`])의 읽기: 기본은 기다리는 `read`. `None` 이면 아직 — 맡긴 일을 그대로 두고(BSY) 다음 레지스터 접근 때 다시 부른다 (가상 하드 볼륨)
    fn read_nb(&mut self, lba: u32, buf: &mut [u8; 512]) -> Option<bool> {
        Some(self.read(lba, buf))
    }
    /// `try_read` 의 쓰기판
    fn try_write(&mut self, _lba: u32, _buf: &[u8; 512]) -> Option<bool> {
        None
    }
    /// 쓰기를 받는가 — SCSI 하드 디스크가 WRITE PROTECTED 를 알릴 때 본다 (기본 참)
    fn writable(&self) -> bool {
        true
    }
    /// 손질([`patch_old_image`]) 없이 이미지 그대로 읽기 — 메모리 이미지를 USB 파일에 되돌려 쓸 때 (기본 = `read`)
    fn read_raw(&mut self, lba: u32, buf: &mut [u8; 512]) -> bool {
        self.read(lba, buf)
    }
}

/// 9.0.23 `hd_rd_cb`(fe.c:4566): 하드 이미지 섹터를 읽을 때만 옛 이미지 두 가지를 고쳐 준다 (파일은 그대로).
/// (1) 3.0.2~3.4.3 의 'MSX-DOS2 FAT12' PC 모양 부트 섹터(LBA 1~63, EB 3C·MSXDOS20·26h=29h·FAT12·1Eh/1Fh=0·3Eh=C9) → MSX-DOS2 모양
/// (DOS2 커널이 C01Eh 를 부를 때 멈춤). (2) 4.x~5.0.3 이 고친 MSXDOS.SYS 의 `LD SP,C800h` → `C200h` (커널이 C300h~ 에 놓이는 기종에서 스택이 덮임).
pub fn patch_old_image(lba: u32, b: &mut [u8; 512]) {
    if lba != 0
        && lba < 64
        && b[0] == 0xEB
        && b[1] == 0x3C
        && &b[3..11] == b"MSXDOS20"
        && b[0x26] == 0x29
        && &b[0x36..0x3E] == b"FAT12   "
        && b[0x1E] == 0
        && b[0x1F] == 0
        && b[0x3E] == 0xC9
    {
        b[1] = 0xFE;
        b[0x1E] = 0x18;
        b[0x1F] = 0x1E;
        b[0x20..0x26].copy_from_slice(b"VOL_ID");
        b[0x26] = 0x00;
    }
    if b[0] == 0xC3 && b[0x138] == 0x31 && b[0x139] == 0x00 && b[0x13A] == 0xC8 && b[0x13B] == 0x21 && b[0x13C] == 0xC9 && b[0x13D] == 0xF1 {
        b[0x13A] = 0xC2;
    }
}

/// 저장소에 맡긴 일 (섹터 번호) — 끝나면 `complete_*` 로 알린다. 그동안 장치 상태 = BSY
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Req {
    Read(u32),
    Write(u32),
}

/// 전송 방향
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Xfer {
    None,
    Read,
    Write,
    Identify,
}

/// 장치 하나
#[derive(Debug)]
pub struct Dev {
    present: bool,
    sectors: u32,
    cyls: u32,
    heads: u32,
    spt: u32,
    cur_heads: u32,
    cur_spt: u32,
    error: u8,
    status: u8,
    count: u8,
    lba: [u8; 3],
    head: u8,
    features: u8,
    devctl: u8,
    xfer: Xfer,
    req: Option<Req>,
    pos: usize,
    left: u32,
    buf: [u8; 512],
    half: bool,
    latch: u8,
    /// 쓰기가 있었다
    pub dirty: bool,
    /// 저장소에 맡긴 섹터 수 (껍데기가 "하드를 읽고 쓰는 중" 을 아는 데 — 9.0.23 `hd_last_ms`). 되돌아감(wrap)
    acc: u32,
}

impl Dev {
    const fn empty() -> Self {
        Self {
            present: false,
            sectors: 0,
            cyls: 1,
            heads: 16,
            spt: 63,
            cur_heads: 16,
            cur_spt: 63,
            error: 1,
            status: 0,
            count: 1,
            lba: [1, 0, 0],
            head: 0,
            features: 0,
            devctl: 0,
            xfer: Xfer::None,
            req: None,
            pos: 0,
            left: 0,
            buf: [0; 512],
            half: false,
            latch: 0,
            dirty: false,
            acc: 0,
        }
    }

    fn reset(&mut self) {
        self.error = 0x01; // 진단 결과: 이상 없음
        self.count = 1;
        self.lba = [1, 0, 0];
        self.head = 0;
        self.status = if self.present { ST_DRDY | ST_DSC } else { 0 };
        self.xfer = Xfer::None;
        self.req = None;
        self.pos = 0;
        self.half = false;
    }

    /// 섹터 수 `sectors`(0 이면 장치 없음)로 붙인다. CHS 모양은 16 헤드·63 섹터.
    pub fn attach(&mut self, sectors: u32) {
        self.present = sectors != 0;
        self.sectors = sectors;
        self.heads = 16;
        self.spt = 63;
        self.cyls = (sectors / (16 * 63)).clamp(1, 16383);
        self.cur_heads = self.heads;
        self.cur_spt = self.spt;
        self.reset();
    }

    /// 장치가 붙어 있는가 (SCSI 하드 디스크가 같은 저장소를 쓸 때 봄)
    pub fn present(&self) -> bool {
        self.present
    }

    /// 섹터 수
    pub fn sectors(&self) -> u32 {
        self.sectors
    }

    fn cur_lba(&self) -> u32 {
        if self.head & 0x40 != 0 {
            return (u32::from(self.head & 0x0F) << 24) | (u32::from(self.lba[2]) << 16) | (u32::from(self.lba[1]) << 8) | u32::from(self.lba[0]);
        }
        let cyl = (u32::from(self.lba[2]) << 8) | u32::from(self.lba[1]);
        let (h, s) = (u32::from(self.head & 0x0F), u32::from(self.lba[0]));
        if s == 0 {
            return 0xFFFF_FFFF;
        }
        (cyl.wrapping_mul(self.cur_heads).wrapping_add(h)).wrapping_mul(self.cur_spt).wrapping_add(s - 1)
    }

    fn set_lba(&mut self, lba: u32) {
        if self.head & 0x40 != 0 {
            self.lba = [lba as u8, (lba >> 8) as u8, (lba >> 16) as u8];
            self.head = (self.head & 0xF0) | ((lba >> 24) & 0x0F) as u8;
        } else {
            let s = lba % self.cur_spt + 1;
            let t = lba / self.cur_spt;
            let (h, c) = (t % self.cur_heads, t / self.cur_heads);
            self.lba = [s as u8, c as u8, (c >> 8) as u8];
            self.head = (self.head & 0xF0) | (h & 0x0F) as u8;
        }
    }

    fn fail(&mut self, err: u8) {
        self.error = err;
        self.status = ST_DRDY | ST_DSC | ST_ERR;
        self.xfer = Xfer::None;
        self.req = None;
    }

    fn identify(&mut self) {
        let b = &mut self.buf;
        b.fill(0);
        let mut w = |n: usize, v: u32| {
            b[n * 2] = v as u8;
            b[n * 2 + 1] = (v >> 8) as u8;
        };
        w(0, 0x0040); // 고정 디스크
        w(1, self.cyls);
        w(3, self.heads);
        w(6, self.spt);
        w(47, 0x8001); // 다중 섹터 1
        w(49, 0x0200); // LBA 지원
        w(53, 0x0001);
        w(54, self.cyls);
        w(55, self.heads);
        w(56, self.spt);
        let chs = self.cyls * self.heads * self.spt;
        w(57, chs & 0xFFFF);
        w(58, chs >> 16);
        w(60, self.sectors & 0xFFFF);
        w(61, self.sectors >> 16);
        // ATA 문자열: 단어마다 바이트 순서 바꿈
        let mut put = |word: usize, words: usize, s: &str| {
            let s = s.as_bytes();
            for i in 0..words * 2 {
                b[word * 2 + (i ^ 1)] = s.get(i).copied().unwrap_or(b' ');
            }
        };
        put(10, 10, "X86MSX0001"); // 일련번호
        put(23, 4, "1.0"); // 펌웨어
        put(27, 20, "X86MSX IDE HARD DISK"); // 모델
        self.pos = 0;
        self.xfer = Xfer::Identify;
        self.left = 0;
        self.status = ST_DRDY | ST_DSC | ST_DRQ;
    }

    /// 지금 섹터를 읽어 달라고 맡긴다(범위 밖이면 IDNF)
    fn load(&mut self) {
        let lba = self.cur_lba();
        if lba >= self.sectors {
            self.fail(0x10); // IDNF
            return;
        }
        self.pos = 0;
        self.req = Some(Req::Read(lba));
        self.acc = self.acc.wrapping_add(1);
        self.status = ST_BSY | ST_DRDY;
    }

    fn complete_read(&mut self, data: &[u8; 512]) {
        if matches!(self.req, Some(Req::Read(_))) {
            self.req = None;
            self.buf = *data;
            self.pos = 0;
            self.status = ST_DRDY | ST_DSC | ST_DRQ;
        }
    }

    /// 맡긴 쓰기가 끝났다 — 다음 주소·남은 개수를 고르고 상태를 되돌린다
    fn complete_write(&mut self) {
        let Some(Req::Write(lba)) = self.req.take() else { return };
        self.dirty = true;
        self.pos = 0;
        self.set_lba(lba.wrapping_add(1));
        if self.left > 1 {
            self.left -= 1;
            self.count = self.left as u8;
            self.status = ST_DRDY | ST_DSC | ST_DRQ;
        } else {
            self.left = 0;
            self.xfer = Xfer::None;
            self.count = 0;
            self.status = ST_DRDY | ST_DSC;
        }
    }

    fn command(&mut self, c: u8) {
        self.error = 0;
        self.half = false;
        if !self.present {
            self.status = 0; // 장치 없음
            return;
        }
        let n = if self.count == 0 { 256 } else { u32::from(self.count) };
        match c {
            0xEC => self.identify(),
            0x20 | 0x21 => {
                self.left = n;
                self.xfer = Xfer::Read;
                self.load();
            }
            0x30 | 0x31 => {
                self.left = n;
                if self.cur_lba() >= self.sectors {
                    self.fail(0x10);
                } else {
                    self.xfer = Xfer::Write;
                    self.pos = 0;
                    self.status = ST_DRDY | ST_DSC | ST_DRQ;
                }
            }
            0x40 | 0x41 => {
                if self.cur_lba().wrapping_add(n) > self.sectors {
                    self.fail(0x10);
                } else {
                    self.status = ST_DRDY | ST_DSC;
                }
            }
            0x91 => {
                self.cur_heads = u32::from(self.head & 0x0F) + 1;
                self.cur_spt = if self.count == 0 { 1 } else { u32::from(self.count) };
                self.status = ST_DRDY | ST_DSC;
            }
            0x90 => {
                self.error = 0x01;
                self.status = ST_DRDY | ST_DSC;
            }
            0xEF | 0xC6 | 0xE0 | 0xE1 | 0xE2 | 0xE3 | 0xE5 | 0xE7 => self.status = ST_DRDY | ST_DSC,
            _ if (c & 0xF0) == 0x10 || (c & 0xF0) == 0x70 => self.status = ST_DRDY | ST_DSC, // RECALIBRATE, SEEK
            _ => self.fail(0x04),                                                           // ABRT
        }
    }

    fn read_reg(&self, r: u8) -> u8 {
        match r & 7 {
            1 => self.error,
            2 => self.count,
            3 => self.lba[0],
            4 => self.lba[1],
            5 => self.lba[2],
            6 => self.head,
            7 => self.status,
            _ => 0xFF,
        }
    }

    fn write_reg(&mut self, r: u8, v: u8) {
        match r & 7 {
            1 => self.features = v,
            2 => self.count = v,
            3 => self.lba[0] = v,
            4 => self.lba[1] = v,
            5 => self.lba[2] = v,
            6 => self.head = v,
            7 => self.command(v),
            _ => {}
        }
    }

    fn write_control(&mut self, v: u8) {
        if v & 0x04 != 0 && self.devctl & 0x04 == 0 {
            self.reset(); // 비트 2 소프트 리셋
        }
        self.devctl = v;
    }

    fn read_data(&mut self) -> u16 {
        if !matches!(self.xfer, Xfer::Read | Xfer::Identify) || self.status & ST_DRQ == 0 {
            return 0xFFFF;
        }
        let v = u16::from(self.buf[self.pos]) | (u16::from(self.buf[self.pos + 1]) << 8);
        self.pos += 2;
        if self.pos >= 512 && self.xfer == Xfer::Identify {
            self.xfer = Xfer::None;
            self.status = ST_DRDY | ST_DSC;
            return v;
        }
        if self.pos >= 512 {
            self.status = ST_DRDY | ST_DSC;
            if self.left > 1 {
                // 다음 섹터
                self.left -= 1;
                let next = self.cur_lba().wrapping_add(1);
                self.set_lba(next);
                self.count = self.left as u8;
                self.load();
            } else {
                self.left = 0;
                self.xfer = Xfer::None;
                self.count = 0;
                let next = self.cur_lba().wrapping_add(1);
                self.set_lba(next);
            }
        }
        v
    }

    fn write_data(&mut self, v: u16) {
        if self.xfer != Xfer::Write || self.status & ST_DRQ == 0 {
            return;
        }
        self.buf[self.pos] = v as u8;
        self.buf[self.pos + 1] = (v >> 8) as u8;
        self.pos += 2;
        if self.pos >= 512 {
            // 한 섹터가 찼다 — 저장소에 쓰기를 맡기고 BSY
            let lba = self.cur_lba();
            self.req = Some(Req::Write(lba));
            self.acc = self.acc.wrapping_add(1);
            self.status = ST_BSY | ST_DRDY;
        }
    }
}

/// 마스터 + 슬레이브 (`ide_*` 함수들)
#[derive(Debug)]
pub struct Ide {
    pub dev: [Dev; 2],
    /// `true` 면 저장소 일을 바로 처리하지 않고 `pending`·`complete_*` 로 바깥(프레임 고리)이 처리한다(BSY 가 보인다).
    /// `false`(기본) 면 접근 직후 `io` 로 바로 처리한다.
    pub async_mode: bool,
}

impl Default for Ide {
    fn default() -> Self {
        Self::new()
    }
}

impl Ide {
    pub const fn new() -> Self {
        Self { dev: [Dev::empty(), Dev::empty()], async_mode: false }
    }

    /// 고른 장치 번호. 슬레이브를 골랐는데 없으면 `None`.
    fn sel(&self) -> Option<usize> {
        if self.dev[0].head & 0x10 == 0 {
            Some(0)
        } else if self.dev[1].present {
            Some(1)
        } else {
            None
        }
    }

    /// 마스터의 헤드 레지스터 (GIDE 드라이브 주소 읽기용)
    pub fn head(&self) -> u8 {
        self.dev[0].head
    }

    pub fn reset(&mut self) {
        self.dev[0].reset();
        self.dev[1].reset();
    }

    /// 지금까지 맡긴 섹터 수 (마스터 + 슬레이브)
    pub fn accesses(&self) -> u32 {
        self.dev[0].acc.wrapping_add(self.dev[1].acc)
    }

    /// 저장소에 맡겨 둔 일이 있는 장치와 그 일
    pub fn pending(&self) -> Option<(usize, Req)> {
        self.dev.iter().enumerate().find_map(|(i, d)| d.req.map(|r| (i, r)))
    }

    /// 쓰기를 맡긴 섹터의 내용 (`pending` 이 `Write` 일 때)
    pub fn write_buf(&self, dev: usize) -> &[u8; 512] {
        &self.dev[dev].buf
    }

    /// 맡긴 읽기가 끝났다
    pub fn complete_read(&mut self, dev: usize, data: &[u8; 512]) {
        self.dev[dev].complete_read(data);
    }

    /// 맡긴 쓰기가 끝났다
    pub fn complete_write(&mut self, dev: usize) {
        self.dev[dev].complete_write();
    }

    /// 맡긴 일이 실패했다 (IDNF)
    pub fn fail_request(&mut self, dev: usize) {
        self.dev[dev].fail(0x10);
    }

    /// 맡긴 일을 `io` 로 바로 처리한다 (`async_mode` 가 꺼져 있을 때 접근마다 자동으로 부름)
    pub fn pump(&mut self, io: &mut [&mut dyn SectorIo; 2]) {
        while let Some((i, req)) = self.pending() {
            match req {
                Req::Read(lba) => {
                    let mut b = [0u8; 512];
                    match io[i].read_nb(lba, &mut b) {
                        Some(true) => self.complete_read(i, &b),
                        Some(false) => self.fail_request(i),
                        None => break, // 아직 — BSY 로 두고 다음 레지스터 접근 때 다시 ([`Ide::poll_sync`])
                    }
                }
                Req::Write(lba) => {
                    let b = *self.write_buf(i);
                    if io[i].write(lba, &b) {
                        self.complete_write(i);
                    } else {
                        self.fail_request(i);
                    }
                }
            }
        }
    }

    /// 비동기 모드에서 맡긴 일을 저장소가 지금 바로 답할 수 있으면(`try_*` 가 `Some`) 그 자리에서 끝낸다.
    /// 못 답하면(`None`) 맡긴 일을 그대로 둔다(바깥이 처리).
    fn try_now(&mut self, io: &mut [&mut dyn SectorIo; 2]) {
        while let Some((i, req)) = self.pending() {
            match req {
                Req::Read(lba) => {
                    let mut b = [0u8; 512];
                    match io[i].try_read(lba, &mut b) {
                        Some(true) => self.complete_read(i, &b),
                        Some(false) => self.fail_request(i),
                        None => break,
                    }
                }
                Req::Write(lba) => {
                    let b = *self.write_buf(i);
                    match io[i].try_write(lba, &b) {
                        Some(true) => self.complete_write(i),
                        Some(false) => self.fail_request(i),
                        None => break,
                    }
                }
            }
        }
    }

    /// 동기 모드에서 아직 못 끝낸 일([`SectorIo::read_nb`] 가 `None`)이 있으면 다시 해 본다 — 상태 레지스터를 읽기 전에 부름
    pub fn poll_sync(&mut self, io: &mut [&mut dyn SectorIo; 2]) {
        if !self.async_mode && self.pending().is_some() {
            self.pump(io);
        }
    }

    fn settle(&mut self, io: &mut [&mut dyn SectorIo; 2]) {
        if self.async_mode {
            self.try_now(io);
        } else {
            self.pump(io);
        }
    }

    pub fn read_reg(&self, r: u8) -> u8 {
        match self.sel() {
            // 슬레이브 없음: 모든 레지스터 7Fh (BSY 꺼짐, openMSX 와 같음)
            None => {
                if r & 7 == 6 {
                    self.dev[0].head
                } else {
                    0x7F
                }
            }
            Some(i) => self.dev[i].read_reg(r),
        }
    }

    /// `io` = [마스터, 슬레이브] 저장소
    pub fn write_reg(&mut self, r: u8, v: u8, io: &mut [&mut dyn SectorIo; 2]) {
        if r & 7 == 7 {
            if let Some(i) = self.sel() {
                self.dev[i].write_reg(r, v);
            }
        } else {
            self.dev[0].write_reg(r, v);
            self.dev[1].write_reg(r, v);
        }
        self.settle(io);
    }

    pub fn write_control(&mut self, v: u8) {
        self.dev[0].write_control(v);
        self.dev[1].write_control(v);
    }

    pub fn read_data(&mut self, io: &mut [&mut dyn SectorIo; 2]) -> u16 {
        let w = match self.sel() {
            Some(i) => self.dev[i].read_data(),
            None => 0x7F7F,
        };
        self.settle(io);
        w
    }

    pub fn write_data(&mut self, v: u16, io: &mut [&mut dyn SectorIo; 2]) {
        if let Some(i) = self.sel() {
            self.dev[i].write_data(v);
        }
        self.settle(io);
    }

    /// 8비트 자료 포트 — 두 번에 한 낱말 (읽기)
    pub fn read_data8(&mut self, io: &mut [&mut dyn SectorIo; 2]) -> u8 {
        let Some(i) = self.sel() else { return 0x7F };
        if self.dev[i].half {
            self.dev[i].half = false;
            return self.dev[i].latch;
        }
        let w = self.read_data(io);
        self.dev[i].latch = (w >> 8) as u8;
        self.dev[i].half = true;
        w as u8
    }

    /// 8비트 자료 포트 — 두 번에 한 낱말 (쓰기)
    pub fn write_data8(&mut self, v: u8, io: &mut [&mut dyn SectorIo; 2]) {
        let Some(i) = self.sel() else { return };
        if !self.dev[i].half {
            self.dev[i].latch = v;
            self.dev[i].half = true;
            return;
        }
        self.dev[i].half = false;
        let w = u16::from(self.dev[i].latch) | (u16::from(v) << 8);
        self.write_data(w, io);
    }

    /// PIO 즉시 처리 모드에서는 BSY 가 보이지 않는다 — 상태 레지스터 비트
    pub const BSY: u8 = ST_BSY;
}

/// 메모리 위의 이미지(시험·작은 이미지용)
pub struct MemDisk<'a>(pub &'a mut [u8]);

impl SectorIo for MemDisk<'_> {
    fn read(&mut self, lba: u32, buf: &mut [u8; 512]) -> bool {
        let o = lba as usize * 512;
        match self.0.get(o..o + 512) {
            Some(s) => {
                buf.copy_from_slice(s);
                true
            }
            None => false,
        }
    }
    fn write(&mut self, lba: u32, buf: &[u8; 512]) -> bool {
        let o = lba as usize * 512;
        match self.0.get_mut(o..o + 512) {
            Some(s) => {
                s.copy_from_slice(buf);
                true
            }
            None => false,
        }
    }
}

/// 장치 없음
pub struct NoDisk;

impl SectorIo for NoDisk {
    fn read(&mut self, _: u32, _: &mut [u8; 512]) -> bool {
        false
    }
    fn write(&mut self, _: u32, _: &[u8; 512]) -> bool {
        false
    }
}

impl core::fmt::Debug for dyn SectorIo + '_ {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SectorIo")
    }
}

impl crate::state::Field for Dev {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; present, sectors, cyls, heads, spt, cur_heads, cur_spt, error, status, count, lba, head, features, devctl);
        crate::state::en(v, "xfer", &mut self.xfer, |x| x as u8, |k| [Xfer::None, Xfer::Read, Xfer::Write, Xfer::Identify].into_iter().find(|x| *x as u8 == k));
        // 걸린 섹터 요청: 0 없음 · 1 읽기 · 2 쓰기 + LBA
        let (mut rk, mut rl) = match self.req {
            None => (0u8, 0u32),
            Some(Req::Read(l)) => (1, l),
            Some(Req::Write(l)) => (2, l),
        };
        rk.st(v, "req_kind");
        rl.st(v, "req_lba");
        if v.loading() {
            self.req = match rk {
                1 => Some(Req::Read(rl)),
                2 => Some(Req::Write(rl)),
                _ => None,
            };
        }
        crate::st_fields!(v, self; pos, left, buf, half, latch, dirty);
        v.leave();
    }
}

impl crate::state::Field for Ide {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::state::each(&mut self.dev, v, "dev");
        crate::st_fields!(v, self; async_mode);
        v.leave();
    }
}

