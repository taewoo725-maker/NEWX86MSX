// made in Kim.T.W. 수정일 : 2026-12-14
//! 기본 폴더(9.0.23 `vhd_make_dirs`)를 **MSX 를 돌리면서 뒤에서** 만드는 차례 (호스트에서 시험).
//!
//! - 넘겨받은 USB: 폴더 하나씩 IO 코어에 요청만 걸고(기다리지 않음), 완료는 [`crate::doneroute`] 가 [`DIRS_TAG`](crate::doneroute::DIRS_TAG) 로 받아 적는다.
//!   파일 일은 모두 IO 코어 한 줄기가 차례로 하므로 같은 FAT 를 두 곳에서 쓰는 일이 없다.
//! - 펌웨어 길(맡길 코어 없음): 펌웨어는 메인 코어에서만 부를 수 있어 프레임마다 한 조각([`SLICE_MS`])만 만든다. 폴더 하나는 더 못 쪼개므로
//!   오래 걸린 조각([`SLOW_MS`] 넘김) 뒤에는 그 4 배(최대 0.5 초)를 쉬어 소리 링이 다시 차게 한다.
//! - 저장·창처럼 폴더가 필요한 일 앞에서는 껍데기가 남은 것을 마저 만든다.

use crate::doneroute::{dirs_begin, dirs_busy, dirs_done};
use io_svc::PostError;

/// 만들 폴더 (위 폴더가 먼저)
pub const DIRS: &[&str] = &[
    "Storage Device",
    "Storage Device/DISK",
    "Storage Device/DISK/TEMP",
    "Storage Device/VMFolder",
    "Storage Device/VMFolder/MSXDOSA",
    "Storage Device/VMFolder/MSXDOS2A",
    "Storage Device/VMFolder/NEXTORA",
    "Storage Device/CAS",
    "Storage Device/HARDDISK",
    "Storage Device/BASIC",
    "Storage Device/ROMS",
    "States",
    "SRAM",
    "Screenshots",
    "Audio",
    "Video",
    "Printer",
    "MidiSound",
    "MidiSound/SoundFont",
    "MidiSound/MT32",
    "MidiSound/SC55",
    "Databases",
    "Icons",
    "Keyboard Config",
    "Machines",
    "Machines/Shared Roms",
];

/// 펌웨어 길의 한 조각에서 다음 폴더를 더 시작해도 되는 시간(ms)
pub const SLICE_MS: u64 = 2;
/// 이보다 오래 걸린 조각 뒤에는 쉰다(ms)
pub const SLOW_MS: u64 = 8;

/// 어디까지 했는가
#[derive(Default)]
pub struct DefDirs {
    next: usize,
    rest_until: u64,
    /// 진단: 조각(요청) 수와 가장 긴 조각(TSC)
    pub slices: u32,
    pub longest: u64,
}

impl DefDirs {
    /// 다 만들었고 걸어 둔 요청도 없다
    pub fn done(&self) -> bool {
        self.next >= DIRS.len() && !dirs_busy()
    }

    /// 남은 것을 그만둔다 (USB 가 빠짐 — 다음에 켤 때 다시)
    pub fn abandon(&mut self) {
        self.next = DIRS.len();
        dirs_done();
    }

    /// IO 코어에 맡기는 길의 한 걸음: 걸린 것이 없으면 다음 폴더 하나를 건다. 대기열이 차 있으면 다음에
    pub fn step_posted(&mut self, post: impl FnOnce(&str) -> Result<(), PostError>) {
        if dirs_busy() {
            return;
        }
        let Some(&d) = DIRS.get(self.next) else {
            return;
        };
        match post(d) {
            Ok(()) => {
                dirs_begin();
                self.slices += 1;
                self.next += 1;
            }
            Err(PostError::Busy) => {}
            Err(PostError::TooBig) => self.next += 1,
        }
    }

    /// 메인 코어에서 직접 만드는 길의 한 조각. `now` = TSC 읽기
    pub fn step_sliced(&mut self, tsc_hz: u64, now: impl Fn() -> u64, mut mkdir: impl FnMut(&str)) {
        let t0 = now();
        if self.next >= DIRS.len() || t0 < self.rest_until {
            return;
        }
        let ms = (tsc_hz / 1000).max(1);
        let mut t = t0;
        while let Some(&d) = DIRS.get(self.next) {
            mkdir(d);
            self.next += 1;
            t = now();
            if t - t0 >= SLICE_MS * ms {
                break;
            }
        }
        let took = t - t0;
        self.slices += 1;
        self.longest = self.longest.max(took);
        if took > SLOW_MS * ms {
            self.rest_until = t + (took * 4).min(tsc_hz / 2);
        }
    }

    /// 남은 것을 쉬지 않고 모두 (메인 코어에서 직접 만드는 길)
    pub fn finish_sliced(&mut self, mut mkdir: impl FnMut(&str)) {
        while let Some(&d) = DIRS.get(self.next) {
            mkdir(d);
            self.next += 1;
        }
    }
}

