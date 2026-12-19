// made in Kim.T.W. 수정일 : 2026-12-19
//! I2C-HID 터치패드 엔진 — `hal/src/uefi_i2ctp.rs`(붙박이)의 DesignWare I2C 마스터 + HID-over-I2C 읽기를 **하드웨어 길만 바꿔** 옮긴 것.
//!
//! - 바이트가 오가는 부분(`Dw::xfer`·`depth`·`rd_step`)은 붙박이와 글자까지 같다 (시험 `guard_same_as_builtin` 이 붙박이 원본과 대조한다).
//! - `init` 의 장치 쪽(설명자 읽기·전원·리셋·ELAN 퀴크)은 [`Tp::probe`] 로 같은 순서 그대로 (펌웨어 `Stall` 대신 `delay_us`).
//! - **다른 점은 하나**: 붙박이는 읽기 오류 뒤 `Dw::setup` 이 최대 약 100 ms 기다렸다. 블록의 걸음(`step`)은 기다리지 않으므로,
//!   오류 뒤 컨트롤러 다시 맞추기를 작은 단계([`Rec`])로 나눠 걸음마다 조금씩 한다 (CLAUDE.md 1번).
//! - 걸음은 시간 한도 안에서만 돈다: 한 번의 작은 일(레지스터 몇 개)을 하고, 읽기가 이어질 때만 한도의 절반까지 되풀이한다.

use drvabi::touch::*;

use crate::tpcore::{Filter, Stat, parse_rdesc};

/// DesignWare I2C 마스터 (레지스터는 [`TouchHw`] 로). 기다림은 `probe` 때만 쓰는 [`Dw::delay`] 하나뿐
pub struct Dw<H: TouchHw> {
    pub hw: H,
    /// 400 kHz (인텔 120 MHz 클럭일 때만)
    pub fast: bool,
    /// TSC 틱 / 마이크로초
    pub tpu: u64,
}

/// 기다리지 않는 읽기 하나 (걸음마다 조금씩 진행)
pub struct RdOp {
    pub n: usize,
    pub sent: usize,
    pub got: usize,
    pub buf: [u8; 32],
    /// 시작한 TSC
    pub t0: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RdStep {
    Busy,
    Done,
    Fail,
}

impl<H: TouchHw> Dw<H> {
    fn rg(&self, off: usize) -> u32 {
        self.hw.r32(off as u32)
    }
    fn wg(&self, off: usize, v: u32) {
        self.hw.w32(off as u32, v)
    }
    /// 마이크로초 기다림 — **`probe` 안에서만** (걸음은 부르지 않는다)
    fn delay(&self, us: u64) {
        self.hw.delay_us(us.min(u64::from(u32::MAX)) as u32)
    }
    fn wait_en(&self, want: u32) -> bool {
        for _ in 0..2000 {
            if self.rg(0x9C) & 1 == want {
                return true;
            }
            self.delay(50);
        }
        false
    }
    /// 컨트롤러 끄기 시작 (끝은 `wait_en(0)` 또는 [`Rec`] 의 걸음)
    fn setup_begin(&self) {
        self.wg(0x6C, 0);
    }
    /// 꺼진 컨트롤러에 레지스터를 맞추고 켠다 (기다리지 않음)
    fn setup_program(&self, addr: u16) {
        self.wg(0x00, if self.fast { 0x65 } else { 0x63 }); // 마스터, 표준(1)·빠른(2) 속도, 재시작 허용, 슬레이브 끔
        self.wg(0x30, 0); // 인터럽트 마스크
        self.wg(0x04, u32::from(addr) & 0x3FF);
        self.wg(0x14, 0x3A0);
        self.wg(0x18, 0x400); // 표준 속도 SCL 높음·낮음 (입력 클럭 100~150MHz 에서 50~80kHz)
        if self.fast {
            // 120 MHz 에서 400 kHz — 리눅스 i2c_dw_scl_hcnt/lcnt 그대로: (0.6+0.3 us)×120 - 3 = 105, (1.3+0.3 us)×120 - 1 = 191
            self.wg(0x1C, 105);
            self.wg(0x20, 191);
            if self.rg(0x7C) & 0xFFFF <= 1 {
                self.wg(0x7C, 28); // SDA 붙잡기 230 ns (리눅스 spt_i2c_info)
            }
        }
        self.wg(0x38, 0);
        self.wg(0x3C, 0); // RX/TX 문턱
        let _ = self.rg(0x40);
        let _ = self.rg(0x54); // 인터럽트·중단 지우기
        self.wg(0x6C, 1);
    }
    /// 막고 맞추기 (`probe` 때만 — 붙박이 `Dw::setup` 과 같은 순서)
    fn setup(&self, addr: u16) -> bool {
        self.setup_begin();
        if !self.wait_en(0) {
            return false;
        }
        self.setup_program(addr);
        self.wait_en(1)
    }
    /// 쓰기 `w`, 이어서 (재시작) 읽기 `r.len()`. 성공하면 `true` (부팅 때 찾기용 — 끝날 때까지 돈다)
    fn xfer(&self, w: &[u8], r: &mut [u8]) -> bool {
        let (nw, nr) = (w.len(), r.len());
        let total = nw + nr;
        let (mut sent, mut got, mut spin) = (0usize, 0usize, 0u32);
        while got < nr || sent < total {
            if self.rg(0x34) & 0x40 != 0 {
                let _ = (self.rg(0x80), self.rg(0x54), self.rg(0x40));
                return false;
            }
            while sent < total && self.rg(0x74) < 6 {
                let mut cmd;
                if sent < nw {
                    cmd = u32::from(w[sent]);
                } else {
                    cmd = 0x100;
                    if sent == nw && nw > 0 {
                        cmd |= 0x400;
                    }
                    if sent == total - 1 {
                        cmd |= 0x200;
                    }
                }
                if sent == total - 1 && nr == 0 {
                    cmd |= 0x200;
                }
                self.wg(0x10, cmd);
                sent += 1;
            }
            while got < nr && self.rg(0x78) > 0 {
                r[got] = (self.rg(0x10) & 0xFF) as u8;
                got += 1;
            }
            if got >= nr && sent >= total {
                break;
            }
            self.delay(20);
            spin += 1;
            if spin > 20_000 {
                return false;
            }
        }
        for _ in 0..500 {
            if self.rg(0x70) & 1 == 0 {
                break; // 끝날 때까지
            }
            self.delay(20);
        }
        if self.rg(0x34) & 0x40 != 0 {
            let _ = (self.rg(0x80), self.rg(0x54), self.rg(0x40));
            return false;
        }
        true
    }
    /// 한 번에 걸어 둘 수 있는 읽기 바이트 수 (FIFO 깊이 — 리눅스 `i2c_dw_set_fifo_size`, 레지스터 0xF4). 모르면 6 (전과 같음)
    fn depth(&self) -> usize {
        let p = self.rg(0xF4);
        if p == 0 || p == u32::MAX {
            return 6;
        }
        let (tx, rx) = (((p >> 16) & 0xFF) + 1, ((p >> 8) & 0xFF) + 1);
        tx.min(rx).clamp(2, 32) as usize
    }
    /// 기다리지 않는 읽기 한 걸음: 받은 바이트를 꺼내고, 빈 FIFO 만큼 읽기 명령을 더 건다 (걸어 둔 것 ≤ `depth` — 걸음 사이가 길어도 RX 가 넘치지 않음)
    fn rd_step(&self, op: &mut RdOp, depth: usize, now: u64) -> RdStep {
        if self.rg(0x34) & 0x40 != 0 {
            let _ = (self.rg(0x80), self.rg(0x54), self.rg(0x40));
            return RdStep::Fail;
        }
        while op.got < op.n && self.rg(0x78) > 0 {
            op.buf[op.got] = (self.rg(0x10) & 0xFF) as u8;
            op.got += 1;
        }
        while op.sent < op.n && op.sent - op.got < depth && (self.rg(0x74) as usize) < depth {
            self.wg(0x10, if op.sent == op.n - 1 { 0x300 } else { 0x100 });
            op.sent += 1;
        }
        if op.got >= op.n && self.rg(0x70) & 1 == 0 {
            if self.rg(0x34) & 0x40 != 0 {
                let _ = (self.rg(0x80), self.rg(0x54), self.rg(0x40));
                return RdStep::Fail;
            }
            return RdStep::Done;
        }
        // 200 ms 넘게 안 끝나면 버림 (표준 속도 32 바이트도 6 ms 안팎)
        if now.wrapping_sub(op.t0) > self.tpu.saturating_mul(200_000) {
            return RdStep::Fail;
        }
        RdStep::Busy
    }
}

/// 걸음 사이 쉬는 주기·오류 뒤 쉬는 시간 (마이크로초) — 붙박이 IO 코어 길과 같은 값
const IO_INT_US: u32 = 1000;
const IO_POLL_US: u32 = 4000;
const IO_IDLE_US: u32 = 8000;
const ERR_US: u64 = 1_000_000;
/// 컨트롤러 다시 맞추기: 끄기·켜기를 이만큼 못 기다리면 그 시도는 접는다 (마이크로초)
const REC_MAX_US: u64 = 20_000;
/// 켜기(`probe`) 전체 시간 한도 (마이크로초)
const PROBE_MAX_US: u64 = 2_000_000;
/// DesignWare I2C 마스터의 ID 레지스터(0xFC) 값
const DW_ID: u32 = 0x4457_0140;

/// 오류 뒤 컨트롤러 다시 맞추기 (기다리지 않는 단계)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rec {
    Idle,
    /// 끔을 걸었다 — 꺼지기를 기다림 (걸음마다 한 번 봄)
    Off(u64),
    /// 켬을 걸었다 — 켜지기를 기다림
    On(u64),
}

/// 찾아서 켠 터치패드 하나
pub struct Tp<H: TouchHw> {
    pub dw: Dw<H>,
    addr: u16,
    gpin: i32,
    gpol: i32,
    has_gpio: bool,
    depth: usize,
    filt: Filter,
    stat: Stat,
    op: Option<RdOp>,
    op_gpio: bool,
    seen_total: u32,
    next_t: u64,
    act_t: u64,
    rec: Rec,
    over: u32,
    recover: u32,
}

impl<H: TouchHw> Tp<H> {
    fn gpio_raw(&self) -> u32 {
        self.dw.hw.r32(GPIO_REGION | (self.gpin as u32).wrapping_mul(4))
    }
    fn use_gpio(&self) -> bool {
        self.has_gpio && self.gpin >= 0 && self.gpio_raw() != 0xFFFF_FFFF
    }

    /// 지금까지의 통계 (INT 선 상태는 지금 값)
    pub fn stat_now(&self) -> TouchStat {
        let s = &self.stat;
        let reg = self.use_gpio().then(|| self.gpio_raw());
        TouchStat {
            polls: s.polls,
            idle: s.idle,
            reports: s.reports,
            errors: s.errors,
            short: s.short,
            same: s.same,
            other: s.other,
            moved: s.moved,
            last: s.last,
            max_kt: s.max_kt,
            max_step_kt: s.max_step_kt,
            pin: self.gpin,
            pol: self.gpol,
            reg: reg.unwrap_or(0),
            reg_valid: u32::from(reg.is_some()),
            io: u32::from(s.io),
            period_us: s.period_us,
            over_budget: self.over,
            recover: self.recover,
            reserved: [0; 4],
        }
    }

    /// 다시 맞추기 단계 (시험용)
    pub fn rec_state(&self) -> Rec {
        self.rec
    }

    /// 읽기를 시작해도 되나 (INT 선이 있으면 "보고 있음"일 때만). 시작하면 `op` 를 만든다.
    fn begin(&mut self, now: u64) -> bool {
        if self.filt.maxin == 0 {
            return false;
        }
        self.stat.polls = self.stat.polls.wrapping_add(1);
        let gpio = self.use_gpio();
        if gpio {
            let lv = ((self.gpio_raw() >> 16) & 1) as i32;
            let act = if self.gpol == 0 { 1 } else { 0 }; // 활성 낮음(1)이면 0일 때 보고 있음
            if lv != act {
                self.stat.idle = self.stat.idle.wrapping_add(1);
                return false;
            }
        }
        self.op = Some(RdOp { n: self.filt.maxin, sent: 0, got: 0, buf: [0; 32], t0: now });
        self.op_gpio = gpio;
        true
    }

    /// 오류 뒤 다시 맞추기를 시작한다 (기다리지 않음)
    fn rec_begin(&mut self, now: u64) {
        self.dw.setup_begin();
        self.rec = Rec::Off(now);
        self.recover = self.recover.wrapping_add(1);
    }

    /// 다시 맞추기 한 걸음. 끝났거나 포기했으면 `Idle`
    fn rec_step(&mut self, now: u64) {
        let lim = self.dw.tpu.saturating_mul(REC_MAX_US);
        match self.rec {
            Rec::Idle => {}
            Rec::Off(t0) => {
                if self.dw.rg(0x9C) & 1 == 0 {
                    self.dw.setup_program(self.addr);
                    self.rec = Rec::On(now);
                } else if now.wrapping_sub(t0) > lim {
                    self.rec = Rec::Idle; // 못 껐다 — 쉬었다 다시 (읽기 오류로 다시 올 것)
                }
            }
            Rec::On(t0) => {
                // 켜졌거나, 20 ms 안에 안 켜지면 접는다 (읽기 오류로 다시 올 것)
                if self.dw.rg(0x9C) & 1 == 1 || now.wrapping_sub(t0) > lim {
                    self.rec = Rec::Idle;
                }
            }
        }
    }

    /// 읽기가 끝났다 (`Done`·`Fail`): 거르고 풀어 `out` 에 담는다. 새 보고가 있으면 `true`. 오류면 다시 맞추기를 건다
    fn finish(&mut self, r: RdStep, now: u64, out: &mut TouchMove) -> (bool, bool) {
        let Some(op) = self.op.take() else { return (false, false) };
        let kt = (now.wrapping_sub(op.t0) / 1000) as u32;
        self.stat.max_kt = self.stat.max_kt.max(kt);
        if r != RdStep::Done {
            self.stat.errors = self.stat.errors.wrapping_add(1);
            self.rec_begin(now);
            return (false, true);
        }
        if let Some((dx, dy, dz, b)) = self.filt.take(&op.buf, self.op_gpio, &mut self.stat) {
            *out = TouchMove { dx, dy, dz, btn: b.unwrap_or(0), has_btn: u8::from(b.is_some()), _p: [0; 2] };
            return (true, false);
        }
        (false, false)
    }

    /// 작은 일 하나 (기다리지 않음). `STEP_*` 비트
    fn one(&mut self, now: u64, out: &mut TouchMove) -> u32 {
        let tpu = self.dw.tpu;
        let us = move |n: u64| n.saturating_mul(tpu);
        if self.rec != Rec::Idle {
            self.rec_step(now);
            return 0; // 하드웨어가 끄고 켜지기를 기다리는 중 — 붙잡고 돌지 않고 돌아간다
        }
        if let Some(op) = self.op.as_mut() {
            let r = self.dw.rd_step(op, self.depth, now);
            if r == RdStep::Busy {
                return STEP_BUSY;
            }
            let (mv, err) = self.finish(r, now, out);
            if err {
                self.next_t = now.wrapping_add(us(ERR_US));
                return STEP_ERR;
            }
            if self.stat.reports != self.seen_total {
                self.seen_total = self.stat.reports;
                self.act_t = now;
            }
            return if mv { STEP_MOVE } else { 0 };
        }
        if (now.wrapping_sub(self.next_t) as i64) < 0 {
            return 0;
        }
        let gpio = self.use_gpio();
        let period = if gpio {
            IO_INT_US
        } else if now.wrapping_sub(self.act_t) > us(2_000_000) {
            IO_IDLE_US
        } else {
            IO_POLL_US
        };
        self.stat.period_us = period;
        self.next_t = now.wrapping_add(us(u64::from(period)));
        if self.begin(now)
            && let Some(op) = self.op.as_mut()
        {
            let _ = self.dw.rd_step(op, self.depth, now); // 첫 명령들을 건다 (끝은 다음 걸음들에서)
            return STEP_BUSY;
        }
        0
    }

    /// 한 걸음: 시간 한도 `budget_us` 안에서, 기다리지 않고. 새 움직임이 생기면 `STEP_MOVE` (바로 돌아간다 — 호스트가 받아 가고 다시 부름)
    pub fn step(&mut self, budget_us: u32, out: &mut TouchMove) -> u32 {
        let tpu = self.dw.tpu;
        let t0 = self.dw.hw.tsc();
        let lim = u64::from(budget_us).saturating_mul(tpu);
        let mut now = t0;
        let mut fl;
        loop {
            fl = self.one(now, out);
            if fl & STEP_MOVE != 0 || fl & STEP_BUSY == 0 {
                break;
            }
            now = self.dw.hw.tsc();
            // 한도의 절반을 넘기면 멈춘다 (다음 작은 일이 이만큼 걸릴 수 있다)
            if now.wrapping_sub(t0) >= lim / 2 {
                break;
            }
        }
        let end = self.dw.hw.tsc();
        let el = end.wrapping_sub(t0);
        self.stat.max_step_kt = self.stat.max_step_kt.max((el / 1000) as u32);
        if el > lim {
            self.over = self.over.wrapping_add(1);
        }
        fl
    }

    /// 읽는 코어가 바뀐다: 하던 읽기는 버리고 컨트롤러를 (걸음 안에서) 다시 맞춘다
    pub fn handover(&mut self, to_io: bool) {
        let now = self.dw.hw.tsc();
        if self.stat.io == to_io {
            return;
        }
        self.stat.io = to_io;
        if !to_io {
            self.stat.period_us = 0;
        }
        if self.op.take().is_some() && self.rec == Rec::Idle {
            self.rec_begin(now);
        }
        (self.next_t, self.act_t) = (now, now);
    }

    /// 멈춤: `abort` 이면 컨트롤러를 그대로 (붙박이 길이 이어받음), 아니면 끈다
    pub fn power_off(&mut self, abort: bool) {
        self.op = None;
        self.rec = Rec::Idle;
        if !abort {
            self.dw.setup_begin(); // 끔만 건다 (기다리지 않음)
        }
    }

    /// 찾기·켜기 (부팅 때 메인 코어, `delay_us` 사용 가능). 붙박이 `init` 의 (컨트롤러, 장치) 하나에 대한 부분과 같은 순서
    pub fn probe(hw: H, d: &TouchDesc, info: &mut TouchInfo) -> Result<Self, i32> {
        let intel = d.kind != KIND_AMD;
        let tpu = d.tpu.max(1);
        let t_start = hw.tsc();
        let timed_out = |hw: &H| hw.tsc().wrapping_sub(t_start) > PROBE_MAX_US.saturating_mul(tpu);
        *info = TouchInfo::EMPTY;
        if d.kind == KIND_INTEL_PCI && d.flags & FLAG_WAKE_DONE == 0 && !lpss_wake(&hw) {
            return Err(PROBE_NOT_DW);
        }
        let mut dw = Dw { hw, fast: false, tpu };
        if dw.rg(0xFC) != DW_ID {
            return Err(PROBE_NOT_DW); // 3.9.2: DesignWare I2C 로 확인되기 전에는 쓰지 않음
        }
        dw.fast = intel && d.speed_hz >= 400_000;
        if !dw.setup(d.i2c_addr) {
            return Err(PROBE_SETUP);
        }
        let mut hid = [0u8; 30];
        let mut bad = !dw.xfer(&[0x01, 0x00], &mut hid); // HID 설명자 레지스터 (ACPI _DSM 이 다른 값을 줄 수도 있음)
        if bad {
            // 일부 장치는 설명자 레지스터가 0x0020
            if dw.setup(d.i2c_addr) {
                bad = !dw.xfer(&[0x20, 0x00], &mut hid);
            }
            if bad {
                return Err(PROBE_HID_READ);
            }
        }
        let len = u16::from(hid[0]) | (u16::from(hid[1]) << 8);
        let ver = u16::from(hid[2]) | (u16::from(hid[3]) << 8);
        if len != 30 || ver != 0x0100 {
            return Err(PROBE_HID_BAD);
        }
        let h_rdlen = usize::from(hid[4]) | (usize::from(hid[5]) << 8);
        let h_rdreg = u16::from(hid[6]) | (u16::from(hid[7]) << 8);
        let h_maxin = usize::from(hid[10]) | (usize::from(hid[11]) << 8);
        let h_cmdreg = u16::from(hid[16]) | (u16::from(hid[17]) << 8);
        let h_vid = u16::from(hid[20]) | (u16::from(hid[21]) << 8);
        let h_pid = u16::from(hid[22]) | (u16::from(hid[23]) << 8);
        (info.vid, info.pid) = (h_vid, h_pid);
        // 리눅스 i2c-hid 퀴크: ELAN(04F3) 은 리셋 뒤 다시 켜기를 보내면 망가진다 (I2C_HID_QUIRK_NO_WAKEUP_AFTER_RESET)
        let no_wake_after_reset = h_vid == 0x04F3;
        // 보고서 설명자
        let mut rdesc = [0u8; 1024];
        let mut rdesc_len = 0;
        if h_rdlen != 0 && h_rdlen <= rdesc.len() && dw.xfer(&h_rdreg.to_le_bytes(), &mut rdesc[..h_rdlen]) {
            rdesc_len = h_rdlen;
        }
        // 전원 켜기 (SET_POWER ON): 명령 레지스터, 명령 0x0800
        let pw = [h_cmdreg as u8, (h_cmdreg >> 8) as u8, 0x00, 0x08];
        dw.xfer(&pw, &mut []);
        if intel {
            dw.delay(60_000); // 리눅스 i2c_hid_set_power: 켠 뒤 60 ms
        }
        // 4.0.1: 리셋 (RESET 0x0100) 뒤 장치가 보내는 2바이트 0을 읽음. 찬 부팅에서 터치패드가 리셋 전엔 조용한 경우가 있어
        dw.delay(5000);
        let rs = [h_cmdreg as u8, (h_cmdreg >> 8) as u8, 0x00, 0x01];
        if dw.xfer(&rs, &mut []) {
            for _ in 0..60 {
                // 최대 약 0.6 초
                let mut sb = [0xFFu8; 2];
                dw.delay(10_000);
                if !dw.xfer(&[], &mut sb) {
                    dw.setup(d.i2c_addr);
                    continue;
                }
                info.reset_wait += 1;
                if sb == [0, 0] {
                    break;
                }
            }
        }
        if timed_out(&dw.hw) {
            return Err(PROBE_TIMEOUT);
        }
        if !no_wake_after_reset {
            dw.xfer(&pw, &mut []); // 리셋 뒤 다시 전원 켜기
        }
        dw.delay(if intel { 60_000 } else { 5000 });
        let map = parse_rdesc(&rdesc[..rdesc_len]);
        info.rdesc_len = h_rdlen as u32;
        info.rdesc_got = rdesc_len as u32;
        info.maxin = h_maxin as u32;
        info.mouse_ok = u32::from(map.ok);
        info.rid = u32::from(map.rid);
        info.fast = u32::from(dw.fast);
        info.hid_raw = hid;
        if !map.ok {
            return Err(PROBE_NOT_MOUSE); // 터치스크린 등 (상대 마우스가 아님)
        }
        let depth = dw.depth();
        let has_gpio = d.flags & FLAG_HAS_GPIO != 0;
        Ok(Tp {
            dw,
            addr: d.i2c_addr,
            gpin: d.gpio_pin,
            gpol: d.gpio_pol,
            has_gpio,
            depth,
            filt: Filter::new(map, h_maxin),
            stat: Stat { pin: d.gpio_pin, pol: d.gpio_pol, ..Stat::default() },
            op: None,
            op_gpio: false,
            seen_total: 0,
            next_t: 0,
            act_t: 0,
            rec: Rec::Idle,
            over: 0,
            recover: 0,
        })
    }
}

/// 인텔 LPSS 컨트롤러 깨우기 (리눅스 `intel-lpss`): D0, 메모리 켜기, 개인 레지스터(0x200) 리셋 풀기. `probe` 때만 (설정 공간·기다림 사용)
fn lpss_wake<H: TouchHw>(hw: &H) -> bool {
    let lo = hw.cfg_r(0x10);
    if lo & 1 != 0 {
        return false; // 입출력 주소 — LPSS 가 아님
    }
    let hi = if lo & 6 == 4 { hw.cfg_r(0x14) } else { 0 };
    if hi != 0 || lo & !0xFFF == 0 {
        return false; // 4 GiB 위는 안 씀
    }
    // 전원 관리 능력 찾기 → D0
    if hw.cfg_r(4) & (1 << 20) != 0 {
        let mut c = hw.cfg_r(0x34) & 0xFC;
        for _ in 0..16 {
            if c < 0x40 {
                break;
            }
            let v = hw.cfg_r(c);
            if v & 0xFF == 1 {
                let pm = hw.cfg_r(c + 4);
                if pm & 3 != 0 {
                    hw.cfg_w(c + 4, pm & !3);
                    hw.delay_us(10_000);
                }
                break;
            }
            c = (v >> 8) & 0xFC;
        }
    }
    let cmd = hw.cfg_r(4);
    if cmd & 2 == 0 {
        hw.cfg_w(4, (cmd & 0xFFFF) | 2);
    }
    // 리눅스 intel_lpss_init_dev 와 같게: RESETS(0x204) 0 → 7, REMAP_ADDR(0x240) = 자기 주소
    hw.w32(0x204, 0);
    hw.w32(0x204, 7);
    hw.w32(0x240, lo & !0xFFF);
    hw.w32(0x244, 0);
    hw.delay_us(1000);
    true
}
