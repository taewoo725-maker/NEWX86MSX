// made in Kim.T.W. 수정일 : 2026-11-28
//! RTC (RP5C01, 포트 B4h·B5h) — D2. 정답지: 9.0.23 `msx.c` 의 `msx_rtc_secs`·`msx_rtc_set`·`rtc_time`·`rtc_fields`·
//! `rtc_read`·`rtc_write`·`ior_rtc`·`iow_rtc`.
//!
//! 시각 = PC 시계(`set`, 없으면 2026-10-01 0시) + 에뮬레이션 시간(Z80 3579545 Hz 기준) + MSX 가 바꾼 만큼(`delta`).
//! 블록 0 = 시계(읽을 때마다 계산), 블록 1~3 = RAM 4비트 × 13 (블록 1 의 11번 = 윤년 카운터 = 연도 % 4).
//! 기종에 RTC 가 없으면(`on = false`) 읽기 FFh, 쓰기는 레지스터 고르기(B4h)만.

const MDAYS: [u8; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
/// 2026-10-01 0시 (1980-01-01 부터 초)
const BASE: u32 = 1_475_280_000;

use msx_types::Cycles;

fn leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// 9.0.23 `msx_rtc_secs`: 날짜·시각 → 1980-01-01 0시부터 초 (범위 밖은 끝값으로)
pub fn secs(y: i32, mo: i32, d: i32, h: i32, mi: i32, s: i32) -> u32 {
    let y = y.max(1980);
    let mo = mo.clamp(1, 12);
    let d = d.max(1);
    let mut days: u32 = 0;
    for yy in 1980..y {
        days += if leap(yy) { 366 } else { 365 };
    }
    for m in 1..mo {
        days += u32::from(MDAYS[(m - 1) as usize]) + u32::from(m == 2 && leap(y));
    }
    days += (d - 1) as u32;
    days.wrapping_mul(86400)
        .wrapping_add((h as u32).wrapping_mul(3600))
        .wrapping_add((mi as u32).wrapping_mul(60))
        .wrapping_add(s as u32)
}

/// 9.0.23 `rtc_fields`: 초 → 13 칸 (초 1·10, 분 1·10, 시 1·10, 요일, 일 1·10, 월 1·10, 연 1·10)
fn fields(t: u32) -> [u8; 13] {
    let sec = t % 60;
    let min = t / 60 % 60;
    let hour = t / 3600 % 24;
    let mut days = t / 86400;
    let wd = (2 + days) % 7; // 1980-01-01 = 화요일 (일요일 = 0)
    let mut y = 1980;
    while days >= if leap(y) { 366 } else { 365 } {
        days -= if leap(y) { 366 } else { 365 };
        y += 1;
    }
    let mut mo = 0usize;
    while days >= u32::from(MDAYS[mo]) + u32::from(mo == 1 && leap(y)) {
        days -= u32::from(MDAYS[mo]) + u32::from(mo == 1 && leap(y));
        mo += 1;
    }
    let day = days + 1;
    let yr = ((y - 1980) % 100) as u32;
    let mo = mo as u32 + 1;
    [sec % 10, sec / 10, min % 10, min / 10, hour % 10, hour / 10, wd, day % 10, day / 10, mo % 10, mo / 10, yr % 10, yr / 10].map(|v| v as u8)
}

/// RTC 상태 (9.0.23 `MSX` 의 `rtc_*` 칸)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rtc {
    /// 기종에 있음 (9.0.23 `rtc_on = V99x8 || [CMOS] Enable CMOS`)
    pub on: bool,
    pub sel: u8,
    pub mode: u8,
    /// [블록][레지스터] (블록 0 = 쓰는 중인 시계 값)
    pub regs: [[u8; 13]; 4],
    /// PC 시계 (0 = 없음)
    pub now: u32,
    /// `now` 를 정한 CPU 시각 (상태 파일 기록은 u64 와 같은 바이트)
    pub reference: Cycles,
    /// MSX 가 바꾼 만큼 (초)
    pub delta: i32,
    /// 마지막으로 시계 칸에 쓴 CPU 시각 (0 = 아직 안 씀)
    pub wlast: Cycles,
}

impl Rtc {
    /// 9.0.23 `msx_rtc_set`: PC 시계를 `secs` 로 (지금 CPU 시각 `cycles` 기준)
    pub fn set(&mut self, secs: u32, cycles: Cycles) {
        self.now = secs;
        self.reference = cycles;
    }

    /// 9.0.23 `fe.c rtc_sync`: PC 시계 `pc`(초, [`secs`])를 MSX RTC 에. `force` 가 아니면 PC 시계 밖의 시계 값(MSX 에서 바꾼 만큼은 뺀)이 1초 넘게 어긋났을 때만 맞춤(멈춤·속도 조절 뒤)
    pub fn sync_pc(&mut self, pc: u32, cycles: Cycles, force: bool) {
        let el = if cycles >= self.reference { (cycles - self.reference).whole_secs() as u32 } else { 0 };
        let cur = self.now.wrapping_add(el);
        let d = pc.wrapping_sub(cur) as i32;
        if force || self.now == 0 || !(-1..=1).contains(&d) {
            self.set(pc, cycles);
        }
    }

    /// 9.0.23 `rtc_time`
    pub fn time(&self, cycles: Cycles) -> u32 {
        let base = if self.now != 0 { self.now } else { BASE };
        let el = if cycles >= self.reference { (cycles - self.reference).whole_secs() } else { 0 };
        base.wrapping_add(el as u32).wrapping_add(self.delta as u32)
    }

    fn read(&self, cycles: Cycles) -> u8 {
        let blk = usize::from(self.mode & 3);
        let r = usize::from(self.sel);
        if r >= 13 {
            return 0xF0 | if r == 13 { self.mode } else { 0x0F };
        }
        if blk == 1 && r == 11 {
            let v = fields(self.time(cycles));
            return 0xF0 | ((v[12] * 10 + v[11]) & 3);
        }
        if blk != 0 {
            return 0xF0 | (self.regs[blk][r] & 0x0F);
        }
        0xF0 | fields(self.time(cycles))[r]
    }

    fn write(&mut self, v: u8, cycles: Cycles) {
        let r = usize::from(self.sel);
        if r == 13 {
            self.mode = v & 0x0F;
        } else if r < 13 && self.mode & 3 != 0 {
            self.regs[usize::from(self.mode & 3)][r] = v & 0x0F;
        } else if r < 13 && r != 6 {
            // 블록 0: MSX 가 시각·날짜를 바꿈 → 그만큼 어긋남으로 기억
            let t = self.time(cycles);
            if self.wlast == Cycles::ZERO || cycles - self.wlast > Cycles::from_secs(1) {
                self.regs[0] = fields(t); // 새로 쓰기 시작: 지금 값부터
            }
            self.wlast = cycles;
            self.regs[0][r] = v & 0x0F;
            let f = self.regs[0].map(i32::from);
            let (sec, min, hour) = (f[1] * 10 + f[0], f[3] * 10 + f[2], f[5] * 10 + f[4]);
            let (day, mon, yr) = (f[8] * 10 + f[7], f[10] * 10 + f[9], f[12] * 10 + f[11]);
            if sec > 59 || min > 59 || hour > 23 || !(1..=31).contains(&day) || !(1..=12).contains(&mon) {
                return; // 쓰는 중간의 값
            }
            let nt = secs(1980 + yr, mon, day, hour, min, sec);
            self.delta = self.delta.wrapping_add(nt.wrapping_sub(t) as i32);
        }
    }

    /// 9.0.23 `ior_rtc`: B5h 만 (B4h 읽기는 사슬에 안 걸림)
    pub fn io_read(&self, port: u8, cycles: Cycles) -> Option<u8> {
        (port == 0xB5).then(|| if self.on { self.read(cycles) } else { 0xFF })
    }

    /// 9.0.23 `iow_rtc` (늘 처리함)
    pub fn io_write(&mut self, port: u8, v: u8, cycles: Cycles) {
        if port == 0xB4 {
            self.sel = v & 0x0F;
        } else if self.on {
            self.write(v, cycles);
        }
    }
}

impl crate::state::Field for Rtc {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; on, sel, mode, regs, now, reference, delta, wlast);
        v.leave();
    }
}

