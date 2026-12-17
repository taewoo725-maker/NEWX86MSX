// made in Kim.T.W. 수정일 : 2026-12-07
//! VGM 서비스 = 곡 파일 버퍼 (9.0.23 `src/msx.c` 의 `IOD_VGMSVC` + `fmtd_stream_*`, 포트 1Eh·1Fh, **늘 있음**). MSX 쪽 X86VGM 플레이어가 곡(`.vgm` 또는 `.vgz`)을 올리면 본체가
//! 풀어 두고(Z80 에 압축 해제를 넣지 않으려고) 곡의 바이트를 차례로 돌려준다. FM Towns 장치가 켜져 있으면 RF5C68 샘플 뱅크를 칩 RAM 으로 옮겨 주기도 한다.
//!
//! 쓰기 1Fh = 명령: 0 확인 글자 처음으로 · 1 올리기 시작(버퍼 비움) · 2 올리기 끝(`.vgz` 면 [`crate::gunzip`] 으로 풂) · 3 정보 읽기(1Eh 를 네 번 읽으면 결과·길이 낮은·가운데·높은) ·
//! 4 위치 지정(1Eh 로 3바이트, 낮은 쪽부터) · 5 건너뛰기(1Eh 로 3바이트 길이) · 6 칩 처음 상태(FM Towns 켜짐일 때만 칩 리셋, 샘플 뱅크는 늘 비움) · 7 FM Towns 켜짐 플래그(다음 1Eh 읽기: 1/0) ·
//! 8 뱅크 더하기(1Eh 로 3바이트 길이 → 지금 위치부터 그만큼을 RF5C68 샘플 뱅크에 모으고 건너뜀) · 9 뱅크 복사(1Eh 로 9바이트: 읽기 번지 3·쓰기 번지 3·길이 3(0 = 뱅크 전체) → 칩 RAM).
//! 읽기 1Fh = 확인 글자 `X` `V` `G` `1` (되풀이), 1Eh = 곡의 다음 바이트(끝을 넘으면 VGM 끝 명령 `66h`). 쓰기 1Eh = 올리는 중이면 곡 바이트, 위치·길이·뱅크 인자 받는 중이면 그 인자.
//! 결과 코드: 0 좋음 · 1 너무 큼 · 2 gzip 인데 풀이가 없음(우리는 늘 있어 안 나옴) · 3 gzip 이 깨졌거나 풀면 너무 큼.
//!
//! 큰 버퍼(올림 8 MiB·푼 곡 16 MiB·RF5C68 뱅크 1 MiB)는 호출 쪽이 0 으로 채운 메모리를 빌려 준다(크기 = 한도). 상태 저장에는 안 들어간다(9.0.23 도 안 넣음).

use crate::fmtchip::{FmtDev, RF_CLOCK, YM_CLOCK};
use crate::gunzip::gunzip;

/// 올림(.vgz 로 올릴 수 있는 크기)·푼 곡·RF5C68 뱅크의 9.0.23 크기
pub const IN_CAP: usize = 8 << 20;
pub const OUT_CAP: usize = 16 << 20;
pub const RFD_CAP: usize = 1 << 20;

#[derive(Debug)]
pub struct VgmBuf {
    id_pos: u8,
    s_mode: u8,
    s_cnt: u8,
    s_info: u8,
    s_status: u8,
    s_raw: bool,
    s_val: u32,
    s_in_n: u32,
    s_len: u32,
    s_rd: u32,
    s_rfd_n: u32,
    s_buf: [u8; 9],
    inb: &'static mut [u8],
    out: &'static mut [u8],
    rfd: &'static mut [u8],
}

impl VgmBuf {
    /// 버퍼 셋(크기 = 한도)을 빌려 만든다. 9.0.23 크기는 [`IN_CAP`]·[`OUT_CAP`]·[`RFD_CAP`]
    pub fn new(inb: &'static mut [u8], out: &'static mut [u8], rfd: &'static mut [u8]) -> Self {
        Self { id_pos: 0, s_mode: 0, s_cnt: 0, s_info: 0, s_status: 0, s_raw: false, s_val: 0, s_in_n: 0, s_len: 0, s_rd: 0, s_rfd_n: 0, s_buf: [0; 9], inb, out, rfd }
    }

    /// 기계 리셋·FM Towns 켜거나 끌 때: 상태를 0 으로 (버퍼 내용은 그대로)
    pub fn reset(&mut self) {
        (self.id_pos, self.s_mode, self.s_cnt, self.s_info, self.s_status, self.s_raw) = (0, 0, 0, 0, 0, false);
        (self.s_val, self.s_in_n, self.s_len, self.s_rd, self.s_rfd_n) = (0, 0, 0, 0, 0);
        self.s_buf = [0; 9];
    }

    /// 올리기 끝: 곡은 늘 `out` 에 있게(.vgm 은 처음부터 거기에 쌓였고 .vgz 는 여기서 풂)
    fn finish(&mut self) {
        if self.s_status != 0 {
            self.s_len = 0;
            return;
        }
        if self.s_raw {
            self.s_len = self.s_in_n;
            return;
        }
        let n = self.s_in_n as usize;
        if n >= 2 && self.inb[0] == 0x1F && self.inb[1] == 0x8B {
            self.s_len = 0;
            match gunzip(&self.inb[..n], self.out) {
                Ok(l) => self.s_len = l as u32,
                Err(_) => self.s_status = 3,
            }
        } else {
            self.out[..n].copy_from_slice(&self.inb[..n]); // 두 바이트도 안 되는 파일
            self.s_len = self.s_in_n;
        }
    }

    fn cmd(&mut self, v: u8, fmd: Option<&mut FmtDev>) {
        match v {
            0 => self.id_pos = 0,
            1 => {
                (self.s_in_n, self.s_len, self.s_status, self.s_raw, self.s_rd, self.s_mode) = (0, 0, 0, false, 0, 1);
            }
            2 => {
                self.finish();
                self.s_mode = 0;
                self.s_rd = 0;
            }
            3 => {
                self.s_mode = 4;
                self.s_info = 0;
            }
            4 => {
                self.s_mode = 2;
                self.s_cnt = 0;
                self.s_val = 0;
            }
            5 => {
                self.s_mode = 3;
                self.s_cnt = 0;
                self.s_val = 0;
            }
            6 => {
                self.s_rfd_n = 0;
                if let Some(d) = fmd {
                    d.c.reset(YM_CLOCK, RF_CLOCK);
                    d.ym_addr = [0; 2];
                    d.rf_idx = 0;
                    d.ram_ptr = 0;
                }
            }
            8 => {
                self.s_mode = 6;
                self.s_cnt = 0;
            }
            9 => {
                self.s_mode = 7;
                self.s_cnt = 0;
            }
            7 => self.s_mode = 5, // 다음 1Eh 읽기 = 플래그 (비트 0 = FM Towns 칩이 켜져 있음)
            _ => {}
        }
    }

    fn put(&mut self, v: u8, fmd: Option<&mut FmtDev>) {
        match self.s_mode {
            1 => {
                if self.s_raw {
                    // 압축이 아닌 곡은 바로 푼 곡 쪽에
                    if (self.s_in_n as usize) < self.out.len() {
                        self.out[self.s_in_n as usize] = v;
                        self.s_in_n += 1;
                    } else {
                        self.s_status = 1;
                    }
                    return;
                }
                if (self.s_in_n as usize) < self.inb.len() {
                    self.inb[self.s_in_n as usize] = v;
                    self.s_in_n += 1;
                } else {
                    self.s_status = 1;
                    return;
                }
                if self.s_in_n == 2 && !(self.inb[0] == 0x1F && self.inb[1] == 0x8B) {
                    // 앞 두 바이트가 gzip 표시가 아니면 .vgm
                    self.out[0] = self.inb[0];
                    self.out[1] = self.inb[1];
                    self.s_raw = true;
                }
            }
            2 | 3 => {
                self.s_val |= u32::from(v) << (8 * u32::from(self.s_cnt));
                self.s_cnt += 1;
                if self.s_cnt >= 3 {
                    if self.s_mode == 2 {
                        self.s_rd = self.s_val;
                    } else {
                        self.s_rd = self.s_rd.wrapping_add(self.s_val);
                    }
                    self.s_mode = 0;
                }
            }
            6 | 7 => {
                self.s_buf[usize::from(self.s_cnt)] = v;
                self.s_cnt += 1;
                let b = |i: usize| u32::from(self.s_buf[i]);
                if self.s_mode == 6 && self.s_cnt >= 3 {
                    // 뱅크 더하기: 지금 위치부터 n 바이트를 뱅크에 모으고 건너뜀
                    let n = b(0) | (b(1) << 8) | (b(2) << 16);
                    let mut k = 0;
                    while k < n && self.s_rd < self.s_len {
                        if (self.s_rfd_n as usize) < self.rfd.len() {
                            self.rfd[self.s_rfd_n as usize] = self.out[self.s_rd as usize];
                            self.s_rfd_n += 1;
                        }
                        k += 1;
                        self.s_rd += 1;
                    }
                    self.s_mode = 0;
                } else if self.s_mode == 7 && self.s_cnt >= 9 {
                    // 뱅크 복사: 읽기 번지, 쓰기 번지, 길이(0 = 뱅크 전체)
                    let ro = b(0) | (b(1) << 8) | (b(2) << 16);
                    let wo = b(3) | (b(4) << 8) | (b(5) << 16);
                    let mut n = b(6) | (b(7) << 8) | (b(8) << 16);
                    if n == 0 {
                        n = self.s_rfd_n;
                    }
                    if let Some(d) = fmd {
                        let mut k = 0u32;
                        while k < n && ro + k < self.s_rfd_n {
                            d.c.ram[((wo + k) & 0xFFFF) as usize] = self.rfd[(ro + k) as usize];
                            k += 1;
                        }
                    }
                    self.s_mode = 0;
                }
            }
            _ => {}
        }
    }

    fn get(&mut self, on: bool) -> u8 {
        if self.s_mode == 5 {
            self.s_mode = 0;
            return u8::from(on);
        }
        if self.s_mode == 4 {
            let r = if self.s_info == 0 { self.s_status } else { (self.s_len >> (8 * (u32::from(self.s_info) - 1))) as u8 };
            self.s_info += 1;
            if self.s_info >= 4 {
                self.s_mode = 0;
            }
            return r;
        }
        if self.s_rd < self.s_len {
            let v = self.out[self.s_rd as usize];
            self.s_rd += 1;
            v
        } else {
            0x66
        }
    }

    /// 포트 읽기 (`port` = 1Eh 또는 1Fh). `fmd_on` = FM Towns 장치가 켜져 있는가
    pub fn read(&mut self, port: u8, fmd_on: bool) -> u8 {
        if port == 0x1F {
            let v = b"XVG1"[usize::from(self.id_pos & 3)];
            self.id_pos = self.id_pos.wrapping_add(1);
            v
        } else {
            self.get(fmd_on)
        }
    }

    /// 포트 쓰기 (1Eh 데이터 / 1Fh 명령). `fmd` = 켜져 있는 FM Towns 장치(없으면 `None`)
    pub fn write(&mut self, port: u8, v: u8, fmd: Option<&mut FmtDev>) {
        if port == 0x1F {
            self.cmd(v, fmd);
        } else {
            self.put(v, fmd);
        }
    }
}

