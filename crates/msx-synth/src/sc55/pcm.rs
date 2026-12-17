// made in Kim.T.W. 수정일 : 2026-12-12
//! PCM 칩 (Roland TC170C140 계열) — 원본 `pcm.c` 를 줄 단위로 옮김. 고정소수점 계산·표·정수 폭은 C 와 같다
//! (C 의 `int` = `i32`; 부호 있는 넘침은 C 에서 실제로 감기는 쪽으로 `wrapping_*`).
//! 2026-12-12: `ac`·`multi` 의 넘침 처리는 Nuked-SC55-P256 `pcm.cpp` 와 같게. 보간표는 실제 칩 값(옛 Nuked·gearmulator 와 같은 `[0][10]`=3535, `[1][65]`=2071)을 그대로 둔다 —
//! P256 은 3534·2069 인데 옮겨 적다 틀린 것으로 보고 마스터님이 칩 값을 고름 (2026-12-12).

use super::{Sc55, INTERRUPT_SOURCE_IRQ0};

static INTERP_LUT: [[i32; 128]; 3] = [
    [
        3385, 3401, 3417, 3432, 3448, 3463, 3478, 3492, 3506, 3521, 3535, 3548, 3562, 3575, 3588, 3601, //
        3614, 3626, 3638, 3650, 3662, 3673, 3685, 3696, 3707, 3718, 3728, 3739, 3749, 3759, 3768, 3778, //
        3787, 3796, 3805, 3814, 3823, 3831, 3839, 3847, 3855, 3863, 3870, 3878, 3885, 3892, 3899, 3905, //
        3912, 3918, 3924, 3930, 3936, 3942, 3948, 3953, 3958, 3963, 3968, 3973, 3978, 3983, 3987, 3991, //
        3995, 4000, 4004, 4007, 4011, 4015, 4018, 4022, 4025, 4028, 4031, 4034, 4037, 4040, 4042, 4045, //
        4047, 4050, 4052, 4054, 4057, 4059, 4061, 4063, 4064, 4066, 4068, 4070, 4071, 4073, 4074, 4076, //
        4077, 4078, 4079, 4081, 4082, 4083, 4084, 4085, 4086, 4086, 4087, 4088, 4089, 4089, 4090, 4091, //
        4091, 4092, 4092, 4093, 4093, 4094, 4094, 4094, 4094, 4095, 4095, 4095, 4095, 4095, 4095, 4095,
    ],
    [
        710, 726, 742, 758, 775, 792, 809, 826, 844, 861, 879, 897, 915, 933, 952, 971, //
        990, 1009, 1028, 1047, 1067, 1087, 1106, 1126, 1147, 1167, 1188, 1208, 1229, 1250, 1271, 1292, //
        1314, 1335, 1357, 1379, 1400, 1423, 1445, 1467, 1489, 1512, 1534, 1557, 1580, 1602, 1625, 1648, //
        1671, 1695, 1718, 1741, 1764, 1788, 1811, 1835, 1858, 1882, 1906, 1929, 1953, 1977, 2000, 2024, //
        2048, 2071, 2095, 2119, 2143, 2166, 2190, 2214, 2237, 2261, 2284, 2308, 2331, 2355, 2378, 2401, //
        2425, 2448, 2471, 2494, 2517, 2539, 2562, 2585, 2607, 2630, 2652, 2674, 2696, 2718, 2740, 2762, //
        2783, 2805, 2826, 2847, 2868, 2889, 2910, 2931, 2951, 2971, 2991, 3011, 3031, 3051, 3070, 3089, //
        3108, 3127, 3146, 3164, 3182, 3200, 3218, 3236, 3253, 3271, 3288, 3304, 3321, 3338, 3354, 3370,
    ],
    [
        0, 0, 0, 1, 1, 1, 2, 2, 3, 3, 3, 4, 4, 5, 5, 6, //
        6, 7, 8, 8, 9, 10, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, //
        20, 22, 23, 24, 26, 27, 29, 30, 32, 34, 36, 38, 40, 42, 44, 46, //
        49, 51, 53, 56, 59, 62, 65, 68, 71, 74, 77, 81, 84, 88, 92, 96, //
        100, 104, 109, 113, 118, 122, 127, 132, 137, 143, 148, 154, 160, 165, 171, 178, //
        184, 191, 197, 204, 211, 219, 226, 234, 241, 249, 257, 266, 274, 283, 292, 301, //
        310, 319, 329, 339, 349, 359, 369, 380, 391, 402, 413, 424, 436, 448, 460, 472, //
        484, 497, 510, 523, 536, 549, 563, 577, 591, 605, 619, 634, 648, 663, 679, 694,
    ],
];

/// 20 비트 부호값을 32 비트로 늘림 (Nuked-SC55-P256 `pcm.cpp` `sx20`)
#[inline]
const fn sx20(v: i32) -> i32 {
    (v << 12) >> 12
}

/// 20 비트 덧셈 (P256 `addclip20`): 두 값을 20 비트 부호값으로 늘려 더하기만 한다 — 자르지(포화) 않는다.
/// 옛 Nuked(9.0.23)는 0x7ffff·0x80000 에서 잘랐는데 P256 은 받는 쪽이 다시 `sx20` 으로 읽어 넘치면 감긴다 (2026-12-12 P256 에 맞춤).
#[inline]
fn ac(a: i32, b: i32, c: i32) -> i32 {
    sx20(a).wrapping_add(sx20(b)).wrapping_add(c)
}

/// 20 비트 값 × 부호 8 비트 (P256 `multi`): 곱을 26 비트로 감지 않는다 (옛 Nuked 는 감았음, 2026-12-12 P256 에 맞춤)
#[inline]
fn multi(val1: i32, val2: i32) -> i32 {
    sx20(val1).wrapping_mul(i32::from(val2 as i8))
}

/// 엔벨로프 계산 (`calc_tv`). `volmul` 은 e == 2 일 때 안 쓴다 (원본은 NULL).
#[allow(clippy::too_many_arguments)]
fn calc_tv(e: i32, adjust: i32, levelcur: &mut u16, active: i32, volmul: &mut i32, nfs: u32, tv_counter: u32) {
    *levelcur &= 0x7fff;
    let speed = adjust & 0xff;
    let target = (adjust >> 8) & 0xff;

    let w1 = i32::from((speed & 0xf0) == 0);
    let w2 = i32::from(w1 != 0 || (speed & 0x10) != 0);
    let w3 = i32::from(nfs != 0 && ((speed & 0x80) == 0 || ((speed & 0x40) == 0 && (w2 == 0 || (speed & 0x20) == 0))));

    let mut ty = w2 | (w3 << 3);
    if speed & 0x20 != 0 {
        ty |= 2;
    }
    if (speed & 0x80) == 0 || (speed & 0x40) == 0 {
        ty |= 4;
    }

    let mut write = i32::from(active == 0);
    let mut addlow = 0;
    let tc = tv_counter;
    if ty & 4 != 0 {
        if tc & 8 != 0 {
            addlow |= 1;
        }
        if tc & 4 != 0 {
            addlow |= 2;
        }
        if tc & 2 != 0 {
            addlow |= 4;
        }
        if tc & 1 != 0 {
            addlow |= 8;
        }
        write |= 1;
    } else {
        match ty & 3 {
            0 => {
                if tc & 0x20 != 0 {
                    addlow |= 1;
                }
                if tc & 0x10 != 0 {
                    addlow |= 2;
                }
                if tc & 8 != 0 {
                    addlow |= 4;
                }
                if tc & 4 != 0 {
                    addlow |= 8;
                }
                write |= i32::from((tc & 3) == 0);
            }
            1 => {
                if tc & 0x80 != 0 {
                    addlow |= 1;
                }
                if tc & 0x40 != 0 {
                    addlow |= 2;
                }
                if tc & 0x20 != 0 {
                    addlow |= 4;
                }
                if tc & 0x10 != 0 {
                    addlow |= 8;
                }
                write |= i32::from((tc & 15) == 0);
            }
            2 => {
                if tc & 0x200 != 0 {
                    addlow |= 1;
                }
                if tc & 0x100 != 0 {
                    addlow |= 2;
                }
                if tc & 0x80 != 0 {
                    addlow |= 4;
                }
                if tc & 0x40 != 0 {
                    addlow |= 8;
                }
                write |= i32::from((tc & 63) == 0);
            }
            _ => {
                if tc & 0x800 != 0 {
                    addlow |= 1;
                }
                if tc & 0x400 != 0 {
                    addlow |= 2;
                }
                if tc & 0x200 != 0 {
                    addlow |= 4;
                }
                if tc & 0x100 != 0 {
                    addlow |= 8;
                }
                write |= i32::from((tc & 127) == 0);
            }
        }
    }

    if (ty & 8) == 0 {
        let mut shift = speed & 15;
        shift = (10 - shift) & 15;

        let mut sum1 = target << 11; // 5
        if e != 2 || active != 0 {
            sum1 -= i32::from(*levelcur) << 4; // 6
        }

        let preshift = sum1;

        let mut shifted = preshift >> shift;
        shifted -= sum1;

        let sum2 = (target << 11) + addlow + shifted;
        if write != 0 && nfs != 0 {
            *levelcur = ((sum2 >> 4) & 0x7fff) as u16;
        }

        if e == 0 || e == 1 {
            *volmul = (sum2 >> 4) & 0x7ffe;
        }
    } else {
        let mut shift = (speed >> 4) & 14;
        shift |= w2;
        shift = (10 - shift) & 15;

        let mut sum1 = target << 11; // 5
        if e != 2 || active != 0 {
            sum1 -= i32::from(*levelcur) << 4; // 6
        }
        let neg = (sum1 & 0x80000) != 0;
        let mut preshift = (speed & 15) << 9;
        if w1 == 0 {
            preshift |= 0x2000;
        }
        if neg {
            preshift ^= !0x3f;
        }

        let shifted = preshift >> shift;
        let mut sum2 = shifted;
        if e != 2 || active != 0 {
            sum2 += (i32::from(*levelcur) << 4) | addlow;
        }

        let sum2_l = sum2 >> 4;

        let sum3 = (target << 11) - (sum2_l << 4);

        let neg2 = (sum3 & 0x80000) != 0;
        let xnor = neg2 == neg; // !(neg2 ^ neg)

        if write != 0 && nfs != 0 {
            if xnor {
                *levelcur = (sum2_l & 0x7fff) as u16;
            } else {
                *levelcur = (target << 7) as u16;
            }
        }

        if e == 0 {
            *volmul = sum2_l & 0x7ffe;
        } else if e == 1 {
            if xnor {
                *volmul = sum2_l & 0x7ffe;
            } else {
                *volmul = target << 7;
            }
        }
    }
}

impl Sc55 {
    fn pcm_read_rom(&self, address: u32) -> u8 {
        let bank = if self.pcm.config_reg_3d & 0x20 != 0 { (address >> 21) & 7 } else { (address >> 19) & 7 };
        match bank {
            0 => {
                if self.mk1 {
                    self.waverom1[(address & 0xfffff) as usize]
                } else {
                    self.waverom1[(address & 0x1fffff) as usize]
                }
            }
            1 => self.waverom2[(address & 0xfffff) as usize],
            2 => self.waverom3[(address & 0xfffff) as usize],
            _ => 0,
        }
    }

    pub(super) fn pcm_write(&mut self, address: u32, data: u8) {
        let address = address & 0x3f;
        let d = u32::from(data);
        if address < 0x4 {
            // voice enable
            match address & 3 {
                0 => {
                    self.pcm.voice_mask_pending &= !0xf000000;
                    self.pcm.voice_mask_pending |= (d & 0xf) << 24;
                }
                1 => {
                    self.pcm.voice_mask_pending &= !0xff0000;
                    self.pcm.voice_mask_pending |= (d & 0xff) << 16;
                }
                2 => {
                    self.pcm.voice_mask_pending &= !0xff00;
                    self.pcm.voice_mask_pending |= (d & 0xff) << 8;
                }
                _ => {
                    self.pcm.voice_mask_pending &= !0xff;
                    self.pcm.voice_mask_pending |= d & 0xff;
                }
            }
            self.pcm.voice_mask_updating = 1;
        } else if (0x20..0x24).contains(&address) {
            // wave rom
            match address & 3 {
                1 => {
                    self.pcm.wave_read_address &= !0xff0000;
                    self.pcm.wave_read_address |= (d & 0xff) << 16;
                }
                2 => {
                    self.pcm.wave_read_address &= !0xff00;
                    self.pcm.wave_read_address |= (d & 0xff) << 8;
                }
                3 => {
                    self.pcm.wave_read_address &= !0xff;
                    self.pcm.wave_read_address |= d & 0xff;
                    self.pcm.wave_byte_latch = self.pcm_read_rom(self.pcm.wave_read_address);
                }
                _ => {}
            }
        } else if address == 0x3c {
            self.pcm.config_reg_3c = data;
        } else if address == 0x3d {
            self.pcm.config_reg_3d = data;
        } else if address == 0x3e {
            self.pcm.select_channel = d & 0x1f;
        } else if (0x4..0x10).contains(&address) || (0x24..0x30).contains(&address) {
            match address & 3 {
                1 => {
                    self.pcm.write_latch &= !0xf0000;
                    self.pcm.write_latch |= (d & 0xf) << 16;
                }
                2 => {
                    self.pcm.write_latch &= !0xff00;
                    self.pcm.write_latch |= (d & 0xff) << 8;
                }
                3 => {
                    self.pcm.write_latch &= !0xff;
                    self.pcm.write_latch |= d & 0xff;
                }
                _ => {}
            }
            if (address & 3) == 3 {
                let mut ix = 0usize;
                if address & 32 != 0 {
                    ix |= 1;
                }
                if (address & 8) == 0 {
                    ix |= 4;
                }
                if (address & 4) == 0 {
                    ix |= 2;
                }

                self.pcm.ram1[self.pcm.select_channel as usize][ix] = self.pcm.write_latch;
            }
        } else if (0x10..0x20).contains(&address) || (0x30..0x38).contains(&address) {
            match address & 1 {
                0 => {
                    self.pcm.write_latch &= !0xff00;
                    self.pcm.write_latch |= (d & 0xff) << 8;
                }
                _ => {
                    self.pcm.write_latch &= !0xff;
                    self.pcm.write_latch |= d & 0xff;
                }
            }
            if (address & 1) == 1 {
                let mut ix = ((address >> 1) & 7) as usize;
                if address & 32 != 0 {
                    ix |= 8;
                }

                self.pcm.ram2[self.pcm.select_channel as usize][ix] = self.pcm.write_latch as u16;
            }
        }
    }

    pub(super) fn pcm_read(&mut self, address: u32) -> u8 {
        let address = address & 0x3f;

        if address < 0x4 {
            if self.pcm.voice_mask_updating != 0 {
                self.pcm.voice_mask = self.pcm.voice_mask_pending;
            }
            self.pcm.voice_mask_updating = 0;
        } else if address == 0x3c || address == 0x3e {
            // status
            let mut status: u8 = 0;
            if address == 0x3e && self.pcm.irq_assert != 0 {
                self.pcm.irq_assert = 0;
                self.interrupt_set_request(INTERRUPT_SOURCE_IRQ0, 0);
            }

            status |= self.pcm.irq_channel as u8;
            if self.pcm.voice_mask_updating != 0 {
                status |= 32;
            }

            return status;
        } else if address == 0x3f {
            return self.pcm.wave_byte_latch;
        } else if (0x4..0x10).contains(&address) || (0x24..0x30).contains(&address) {
            if (address & 3) == 1 {
                let mut ix = 0usize;
                if address & 32 != 0 {
                    ix |= 1;
                }
                if (address & 8) == 0 {
                    ix |= 4;
                }
                if (address & 4) == 0 {
                    ix |= 2;
                }

                self.pcm.read_latch = self.pcm.ram1[self.pcm.select_channel as usize][ix];
            }
        } else if (0x10..0x20).contains(&address) || (0x30..0x38).contains(&address) {
            if (address & 1) == 0 {
                let mut ix = ((address >> 1) & 7) as usize;
                if address & 32 != 0 {
                    ix |= 8;
                }

                self.pcm.read_latch = u32::from(self.pcm.ram2[self.pcm.select_channel as usize][ix]);
            }
        } else if (0x39..=0x3b).contains(&address) {
            match address & 3 {
                1 => return ((self.pcm.read_latch >> 16) & 0xf) as u8,
                2 => return ((self.pcm.read_latch >> 8) & 0xff) as u8,
                3 => return (self.pcm.read_latch & 0xff) as u8,
                _ => {}
            }
        }

        0
    }

    // ------------------------------------------------------------------ 반향(eram) 도우미
    #[inline]
    fn eram_unpack(&self, addr: i32, ty: i32) -> i32 {
        let addr = (addr & 0x3fff) as usize;
        let data = i32::from(self.pcm.eram[addr]);
        let val = data & 0x3fff;
        let sh = (data >> 14) & 3;

        let val = val << 18;
        val >> (18 - sh * 2 + ty)
    }

    #[inline]
    fn eram_pack(&mut self, addr: i32, val: i32) {
        let addr = (addr & 0x3fff) as usize;
        let mut top = (val >> 13) & 0x7f;
        if top & 0x40 != 0 {
            top ^= 0x7f;
        }
        let sh = if top >= 16 {
            3
        } else if top >= 4 {
            2
        } else if top >= 1 {
            1
        } else {
            0
        };

        let mut data = (val >> (sh * 2)) & 0x3fff;
        data |= sh << 14;
        self.pcm.eram[addr] = data as u16;
    }

    /// `ram2[a][b] + tv_counter + off` 을 int 주소로.
    #[inline]
    fn eidx(&self, a: usize, b: usize, off: u32) -> i32 {
        u32::from(self.pcm.ram2[a][b]).wrapping_add(self.pcm.tv_counter).wrapping_add(off) as i32
    }

    #[inline]
    fn eu(&self, a: usize, b: usize, ty: i32) -> i32 {
        self.eram_unpack(self.eidx(a, b, 0), ty)
    }

    #[inline]
    fn ep(&mut self, a: usize, b: usize, val: i32) {
        let ix = self.eidx(a, b, 0);
        self.eram_pack(ix, val);
    }

    #[inline]
    fn r1(&self, a: usize, b: usize) -> i32 {
        self.pcm.ram1[a][b] as i32
    }

    #[inline]
    fn w1(&mut self, a: usize, b: usize, v: i32) {
        self.pcm.ram1[a][b] = v as u32;
    }

    #[inline]
    fn r2(&self, a: usize, b: usize) -> i32 {
        i32::from(self.pcm.ram2[a][b])
    }

    /// PCM 칩을 `cycles` 까지 돌린다 (`PCM_Update`): 한 바퀴(= 표본 하나 또는 둘)마다 (슬롯 수 + 1) x 25 사이클.
    pub(super) fn pcm_update(&mut self, cycles: u64) {
        let reg_slots = i32::from((self.pcm.config_reg_3d & 31) + 1);
        let voice_active = self.pcm.voice_mask & self.pcm.voice_mask_pending;
        while self.pcm.cycles < cycles {
            {
                // final mixing
                let mut noise_mask: i32 = 0;
                let mut orval: i32 = 0;
                let mut write_mask: i32;
                let c3c = self.pcm.config_reg_3c;
                if (c3c & 0x30) != 0 {
                    match (c3c >> 2) & 3 {
                        1 => noise_mask = 3,
                        2 => noise_mask = 7,
                        3 => noise_mask = 15,
                        _ => {}
                    }
                    match c3c & 3 {
                        1 => orval |= 1 << 8,
                        2 => orval |= 1 << 10,
                        _ => {}
                    }
                    write_mask = 15;
                } else {
                    match (c3c >> 2) & 3 {
                        2 => noise_mask = 1,
                        3 => noise_mask = 3,
                        _ => {}
                    }
                    match c3c & 3 {
                        1 => orval |= 1 << 6,
                        2 => orval |= 1 << 8,
                        _ => {}
                    }
                    write_mask = 3;
                }
                if (c3c & 0x80) == 0 {
                    write_mask = 0;
                }
                if (c3c & 0x30) == 0x30 {
                    orval |= 1 << 12;
                }

                let mut shifter = self.r2(30, 10);
                let mut xr = ((shifter) ^ (shifter >> 1) ^ (shifter >> 7) ^ (shifter >> 12)) & 1;
                shifter = (shifter >> 1) | (xr << 15);
                self.pcm.ram2[30][10] = shifter as u16;

                self.pcm.accum_l = ac(self.pcm.accum_l, self.r1(30, 0), 0);
                self.pcm.accum_r = ac(self.pcm.accum_r, self.r1(30, 1), 0);

                let v = ac(self.pcm.accum_l, orval | (shifter & noise_mask), 0);
                self.w1(30, 2, v);

                let v = ac(self.pcm.accum_r, orval | (shifter & noise_mask), 0);
                self.w1(30, 4, v);

                self.w1(30, 0, self.pcm.accum_l & write_mask);
                self.w1(30, 1, self.pcm.accum_r & write_mask);

                let nwm = !write_mask as u32;
                let mut tt = [0i32; 2];
                tt[0] = ((self.pcm.ram1[30][2] & nwm) << 12) as i32;
                tt[1] = ((self.pcm.ram1[30][4] & nwm) << 12) as i32;

                self.mcu_post_sample(tt);

                xr = ((shifter) ^ (shifter >> 1) ^ (shifter >> 7) ^ (shifter >> 12)) & 1;
                shifter = (shifter >> 1) | (xr << 15);

                self.pcm.accum_l = ac(self.pcm.accum_l, self.r1(30, 0), 0);
                self.pcm.accum_r = ac(self.pcm.accum_r, self.r1(30, 1), 0);

                let v = ac(self.pcm.accum_l, orval | (shifter & noise_mask), 0);
                self.w1(30, 3, v);

                let v = ac(self.pcm.accum_r, orval | (shifter & noise_mask), 0);
                self.w1(30, 5, v);

                if self.pcm.config_reg_3c & 0x40 != 0 {
                    // oversampling
                    self.pcm.ram2[30][10] = shifter as u16;

                    self.w1(30, 0, self.pcm.accum_l & write_mask);
                    self.w1(30, 1, self.pcm.accum_r & write_mask);

                    tt[0] = ((self.pcm.ram1[30][3] & nwm) << 12) as i32;
                    tt[1] = ((self.pcm.ram1[30][5] & nwm) << 12) as i32;

                    self.mcu_post_sample(tt);
                }
            }

            {
                // global counter for envelopes
                if self.pcm.nfs == 0 {
                    self.pcm.tv_counter = u32::from(self.pcm.ram2[31][8]); // fixme
                }

                self.pcm.tv_counter = self.pcm.tv_counter.wrapping_sub(1);

                self.pcm.tv_counter &= 0x3fff;
            }

            // chorus/reverb

            {
                // fixme
                if self.pcm.ram2[31][8] & 0x8000 != 0 {
                    self.pcm.ram2[31][9] = self.pcm.ram2[31][8] & 0x7fff;
                } else {
                    self.pcm.ram2[31][10] = self.pcm.ram2[31][8] & 0x7fff;
                }

                let v = 0x4000i32 - self.r2(31, 8);
                if v & 0x8000 != 0 {
                    self.pcm.ram2[31][10] = (v & 0x7fff) as u16;
                } else {
                    self.pcm.ram2[31][9] = (v & 0x7fff) as u16;
                }
            }

            {
                let v1 = self.r2(31, 1);

                let m1 = multi(self.r1(29, 1), v1 >> 8) >> 5; // 14
                let m2 = multi(self.pcm.rcsum[1], v1 & 255) >> 5; // 15

                self.w1(29, 1, ac(m1 >> 1, m2 >> 1, (m1 | m2) & 1)); // 16
            }

            {
                let okey = (self.pcm.ram2[31][7] & 0x20) != 0;
                let key = true;
                let active = i32::from(okey && key);
                let mut u = 0;
                let (nfs, tvc) = (self.pcm.nfs, self.pcm.tv_counter);
                let adj = self.r2(30, 0);
                calc_tv(1, adj, &mut self.pcm.ram2[30][9], active, &mut u, nfs, tvc);
            }

            {
                let v1 = self.r2(30, 1);
                let m1 = multi(self.r1(29, 0), v1 >> 8) >> 5; // 17
                let m2 = multi(self.pcm.rcsum[0], v1 & 255) >> 5; // 18

                self.w1(29, 0, ac(m1 >> 1, m2 >> 1, (m1 | m2) & 1)); // 19
            }

            let mut rcadd = [0i32; 6];
            let mut rcadd2 = [0i32; 6];

            {
                {
                    // 1
                    let v1 = self.r2(30, 4);
                    let m1 = multi(self.r1(29, 0), v1 >> 8) >> 6;
                    let mut v2 = 0;
                    let s1 = self.eu(28, 1, 1);
                    let s2 = self.eu(28, 1, 0);
                    if (v1 & 0x30) != 0 {
                        v2 = s1;
                    }
                    let v3 = ac(m1, v2 ^ 0xfffff, 1);
                    self.w1(29, 4, v3);
                    let m2 = multi(v3, v1 & 255) >> 5;
                    self.w1(29, 5, ac(m2 >> 1, s2, m2 & 1));
                }
                {
                    // 2
                    let v1 = self.r2(30, 4);
                    let mut v2 = 0;
                    let s1 = self.eu(28, 2, 1);
                    let s2 = self.eu(28, 2, 0);
                    if (v1 & 0x30) != 0 {
                        v2 = s1;
                    }
                    let v3 = ac(self.r1(29, 5), v2 ^ 0xfffff, 1);
                    self.w1(29, 5, v3);
                    let m2 = multi(v3, v1 & 255) >> 5;
                    self.w1(28, 0, ac(m2 >> 1, s2, m2 & 1));
                }
                {
                    // 3
                    let v1 = self.r2(30, 4);
                    let mut v2 = 0;
                    let s1 = self.eu(28, 3, 1);
                    let s2 = self.eu(28, 3, 0);
                    if (v1 & 0x30) != 0 {
                        v2 = s1;
                    }
                    let v3 = ac(self.r1(28, 0), v2 ^ 0xfffff, 1);
                    self.w1(28, 0, v3);
                    let m2 = multi(v3, v1 & 255) >> 5;
                    self.w1(28, 1, ac(m2 >> 1, s2, m2 & 1));

                    let t = self.eu(28, 5, 0);
                    self.w1(28, 2, t);
                }
                {
                    // 4
                    let v1 = self.r2(30, 5);
                    let mut v2 = 0;
                    let s1 = self.eu(28, 4, 1);
                    let s2 = self.eu(28, 4, 0);
                    if (v1 & 0x30) != 0 {
                        v2 = s1;
                    }
                    let v3 = ac(self.r1(28, 1), v2 ^ 0xfffff, 1);
                    self.w1(28, 1, v3);
                    let m2 = multi(v3, v1 & 255) >> 5;
                    self.w1(28, 3, ac(m2 >> 1, s2, m2 & 1));

                    let t = self.eu(29, 1, 0);
                    self.w1(28, 4, t);
                }
                {
                    // 5
                    let v1 = self.r2(30, 7);
                    let m1 = multi(self.r1(29, 2), v1 >> 8) >> 5;
                    let s1 = self.eu(29, 0, 0);
                    let m2 = multi(s1, v1 & 255) >> 5;
                    self.w1(29, 2, ac(m1 >> 1, m2 >> 1, (m1 | m2) & 1));

                    let v = self.r1(29, 4);
                    self.ep(28, 0, v);
                }
                {
                    // 6
                    let v1 = self.r2(30, 8);
                    let m1 = multi(self.r1(29, 3), v1 >> 8) >> 5;
                    let s1 = self.eu(29, 8, 0);
                    let m2 = multi(s1, v1 & 255) >> 5;
                    self.w1(29, 3, ac(m1 >> 1, m2 >> 1, (m1 | m2) & 1));

                    let v = self.r1(29, 5);
                    self.ep(28, 1, v);

                    let v = self.r1(28, 0);
                    self.ep(28, 2, v);
                }
                {
                    // 7
                    let v1 = self.r2(30, 9);
                    let v2 = self.r1(28, 3);
                    let m1 = multi(self.r1(29, 2), v1 >> 8) >> 5;
                    let m2 = multi(self.r1(29, 3), v1 >> 8) >> 5;
                    self.w1(28, 3, ac(v2, m1 >> 1, m1 & 1));
                    self.w1(28, 5, ac(v2, m2 >> 1, m2 & 1));

                    let v = self.r1(28, 1);
                    self.ep(28, 3, v);
                }
                {
                    // 8
                    let v1 = self.r2(30, 6);
                    let m1 = multi(self.r1(28, 2), v1 >> 8) >> 5;

                    let v2 = ac(self.r1(28, 3), m1 >> 1, m1 & 1);
                    self.w1(28, 3, v2);
                    let m2 = multi(v2, v1 & 255) >> 5;
                    self.w1(28, 2, ac(self.r1(28, 2), m2 >> 1, m2 & 1));

                    let t = self.eu(28, 9, 0);
                    self.w1(28, 1, t);
                }
                {
                    // 9
                    let v1 = self.r2(30, 6);
                    let m1 = multi(self.r1(28, 4), v1 >> 8) >> 5;

                    let v2 = ac(self.r1(28, 5), m1 >> 1, m1 & 1);
                    self.w1(28, 5, v2);
                    let m2 = multi(v2, v1 & 255) >> 5;
                    self.w1(28, 4, ac(self.r1(28, 4), m2 >> 1, m2 & 1));

                    let t = self.eu(29, 5, 0);
                    self.w1(29, 4, t);
                }
                {
                    // 10
                    let v1 = self.r2(30, 6);
                    let v2 = self.r1(28, 1);
                    let m1 = multi(v2, v1 >> 8) >> 5;
                    let s1 = self.eu(28, 8, 0);
                    let v3 = ac(m1 >> 1, s1, m1 & 1);
                    self.w1(28, 1, v3);
                    let m2 = multi(v3, v1 & 255) >> 5;
                    self.w1(29, 5, ac(m2 >> 1, v2, m2 & 1));

                    let v = self.r1(28, 3);
                    self.ep(28, 4, v);
                }
                {
                    // 11
                    let v1 = self.r2(30, 6);
                    let v2 = self.r1(29, 4);
                    let m1 = multi(v2, v1 >> 8) >> 5;
                    let s1 = self.eu(29, 4, 0);
                    let v3 = ac(m1 >> 1, s1, m1 & 1);
                    self.w1(29, 4, v3);
                    let m2 = multi(v3, v1 & 255) >> 5;
                    self.w1(28, 0, ac(m2 >> 1, v2, m2 & 1));

                    let v = self.r1(28, 2);
                    self.ep(28, 5, v);

                    let v = self.r1(28, 5);
                    self.ep(29, 0, v);
                }
                {
                    // 12
                    let t = self.eu(28, 6, 0);
                    self.w1(28, 5, t);
                }
                {
                    // 13
                    let s1 = self.eu(28, 10, 0);
                    self.w1(28, 5, ac(self.r1(28, 5), s1, 0));

                    let t = self.eu(29, 2, 0);
                    self.w1(28, 2, t);
                }
                {
                    // 14
                    let s1 = self.eu(29, 6, 0);
                    let t1 = ac(s1, self.r1(28, 2), 0); // 6

                    self.w1(28, 5, ac(t1, self.r1(28, 5), 0));

                    let t = self.eu(28, 7, 0);
                    self.w1(28, 2, t);
                }
                {
                    // 15
                    let s1 = self.eu(28, 11, 0);
                    self.w1(28, 2, ac(self.r1(28, 2), s1, 0));

                    let t = self.eu(29, 3, 0);
                    self.w1(28, 3, t);
                }
                {
                    // 16
                    let s1 = self.eu(29, 7, 0);
                    let t1 = ac(s1, self.r1(28, 2), 0);
                    self.w1(28, 2, ac(t1, self.r1(28, 3), 0));

                    let v = self.r1(28, 4);
                    self.ep(29, 1, v);

                    let v = self.r1(28, 1);
                    self.ep(28, 8, v);
                }
                {
                    // 17
                    let v1 = self.r2(30, 2);
                    let v2 = self.r1(28, 5);

                    let m1 = multi(v2, v1 >> 8) >> 5;

                    rcadd[0] = m1;

                    rcadd2[0] = multi(v2, v1 & 255) >> 5;

                    let ix = self.eidx(29, 10, 1);
                    let t1 = self.eram_unpack(ix, 0); //? 3a6e
                    let v = self.r1(29, 5);
                    self.ep(28, 9, v);
                    self.w1(29, 5, t1);
                }
                {
                    // 18
                    let v1 = self.r2(30, 3);
                    let v2 = self.r1(28, 2);

                    let m1 = multi(v2, v1 >> 8) >> 5;

                    rcadd[1] = m1;

                    rcadd2[1] = multi(v2, v1 & 255) >> 5;

                    let ix = self.eidx(29, 11, 1);
                    let t = self.eram_unpack(ix, 0); //? 3a1e
                    self.w1(28, 1, t);
                }
                {
                    // 19
                    let v1 = self.r2(31, 9);

                    let s1 = self.eu(29, 10, 0); //? 3a6d

                    let v = self.r1(29, 4);
                    self.ep(29, 4, v);

                    let m1 = multi(s1, v1 >> 8) >> 5;
                    let m2 = multi(self.r1(29, 5), v1 >> 8) >> 5;

                    let t2 = ac(s1, (m1 >> 1) ^ 0xfffff, 1);

                    self.w1(29, 5, ac(t2, m2 >> 1, m2 & 1));
                }
                {
                    // 20
                    let v1 = self.r2(31, 10);

                    let s1 = self.eu(29, 11, 0); //? 3a1d

                    let v = self.r1(28, 0);
                    self.ep(29, 5, v);

                    let m1 = multi(s1, v1 >> 8) >> 5;
                    let m2 = multi(self.r1(28, 1), v1 >> 8) >> 5;

                    let t2 = ac(s1, (m1 >> 1) ^ 0xfffff, 1);

                    self.w1(28, 1, ac(t2, m2 >> 1, m2 & 1));

                    let v = self.r1(29, 1);
                    self.ep(29, 9, v);
                }
                {
                    // 21
                    let v1 = self.r2(31, 2);
                    let v2 = self.r1(29, 5);

                    let m1 = multi(v2, v1 >> 8) >> 5;
                    let m2 = multi(v2, v1 & 255) >> 5;

                    rcadd[2] = m1;
                    rcadd2[2] = m2;
                }
                {
                    // 22
                    let v1 = self.r2(31, 3);
                    let v2 = self.r1(29, 5);

                    let m1 = multi(v2, v1 >> 8) >> 5;
                    let m2 = multi(v2, v1 & 255) >> 5;

                    rcadd[3] = m1;
                    rcadd2[3] = m2;
                }
                {
                    // 23
                    let v1 = self.r2(31, 4);
                    let v2 = self.r1(28, 1);

                    let m1 = multi(v2, v1 >> 8) >> 5;
                    let m2 = multi(v2, v1 & 255) >> 5;

                    rcadd[4] = m1;
                    rcadd2[4] = m2;
                }
                {
                    // 31
                    let v1 = self.r2(31, 5);
                    let v2 = self.r1(28, 1);

                    let m1 = multi(v2, v1 >> 8) >> 5;
                    let m2 = multi(v2, v1 & 255) >> 5;

                    rcadd[5] = m1;
                    rcadd2[5] = m2;

                    {
                        // address generator
                        let key = true;
                        let okey = (self.pcm.ram2[31][7] & 0x20) != 0;
                        let active = key && okey;
                        let kon = key && !okey;

                        let mut b15 = (self.pcm.ram2[31][8] & 0x8000) != 0; // 0
                        let b6 = (self.pcm.ram2[31][7] & 0x40) != 0; // 1
                        let b7 = (self.pcm.ram2[31][7] & 0x80) != 0; // 1

                        let address = self.r1(31, 4); // 0
                        let address_end = self.r1(31, 0); // 1 or 2
                        let address_loop = self.r1(31, 2); // 2 or 1

                        let mut sub_phase = i32::from(self.pcm.ram2[31][8] & 0x3fff); // 1
                        sub_phase += i32::from(self.pcm.ram2[usize::from(self.pcm.ram2[31][7] & 31)][0]); // 5
                        let sub_phase_of = (sub_phase >> 14) & 7;
                        if self.pcm.nfs != 0 {
                            self.pcm.ram2[31][8] &= 0xc000;
                            self.pcm.ram2[31][8] |= (sub_phase & 0x3fff) as u16;
                        }

                        // address 0
                        let mut address_cnt = address;

                        let mut cmp1 = if b15 { address_loop } else { address_end };
                        let mut cmp2 = address_cnt;
                        let mut address_cmp = (cmp1 & 0xfffff) == (cmp2 & 0xfffff); // 9
                        let mut next_b15 = b15;

                        let mut next_address = address_cnt; // 11

                        cmp1 = if !b6 && address_cmp { address_loop } else { address_cnt };
                        cmp2 = address_cnt;
                        let mut address_cnt2 = if kon || (!b6 && address_cmp) { cmp1 } else { cmp2 };

                        let address_add = i32::from((!address_cmp && b6 && !b15) || (!address_cmp && !b6));
                        let address_sub = i32::from(!address_cmp && b6 && b15);
                        if b7 {
                            address_cnt2 -= address_add - address_sub;
                        } else {
                            address_cnt2 += address_add - address_sub;
                        }
                        address_cnt = address_cnt2 & 0xfffff; // 11
                        b15 = b6 && (b15 != address_cmp); // 11

                        cmp1 = if b15 { address_loop } else { address_end };
                        cmp2 = address_cnt;
                        address_cmp = (cmp1 & 0xfffff) == (cmp2 & 0xfffff); // 13
                        let _ = address_cmp;

                        if sub_phase_of >= 1 {
                            next_address = address_cnt; // 13
                            next_b15 = b15;
                        }

                        if active && self.pcm.nfs != 0 {
                            self.w1(31, 4, next_address);
                        }

                        if self.pcm.nfs != 0 {
                            self.pcm.ram2[31][8] &= !0x8000;
                            self.pcm.ram2[31][8] |= u16::from(next_b15) << 15;
                        }

                        let t1 = address_loop; // 18
                        let t2 = self.r1(31, 4).wrapping_sub(t1); // 19
                        let t3 = address_end.wrapping_sub(t2); // 20
                        let t4 = self.r1(31, 4); // 23

                        self.pcm.ram2[29][10] = t3 as u16;
                        self.pcm.ram2[29][11] = t4 as u16;
                    }
                }
            }

            self.pcm.ram1[31][1] = 0;
            self.pcm.ram1[31][3] = 0;
            self.pcm.rcsum[0] = 0;
            self.pcm.rcsum[1] = 0;

            for slot in 0..reg_slots as usize {
                let okey = (self.pcm.ram2[slot][7] & 0x20) != 0;
                let key = ((voice_active >> slot) & 1) != 0;

                let active = okey && key;
                let kon = key && !okey;

                // address generator

                let mut b15 = (self.pcm.ram2[slot][8] & 0x8000) != 0; // 0
                let b6 = (self.pcm.ram2[slot][7] & 0x40) != 0; // 1
                let b7 = (self.pcm.ram2[slot][7] & 0x80) != 0; // 1
                let hiaddr = u32::from((self.pcm.ram2[slot][7] >> 8) & 15); // 1
                let old_nibble = i32::from((self.pcm.ram2[slot][7] >> 12) & 15); // 1

                let address = self.r1(slot, 4); // 0
                let address_end = self.r1(slot, 0); // 1 or 2
                let address_loop = self.r1(slot, 2); // 2 or 1

                let mut cmp1 = if b15 { address_loop } else { address_end };
                let mut cmp2 = address;
                let nibble_cmp1 = (cmp1 & 0xffff0) == (cmp2 & 0xffff0); // 2
                let mut irq_flag;

                // fixme:
                if kon {
                    irq_flag = (cmp1.wrapping_add(address_loop) & 0x100000) != 0;
                } else {
                    irq_flag = (address.wrapping_add(address_loop.wrapping_neg() & 0xfffff) & 0x100000) != 0;
                }
                irq_flag ^= b7;

                let nibble_address = if !b6 && nibble_cmp1 { address_loop } else { address }; // 3
                let address_b4 = (nibble_address & 0x10) != 0;
                let mut wave_address = nibble_address >> 5;
                let xor2 = address_b4 != b7;
                let check1 = xor2 && active;
                let xor1 = b15 != !nibble_cmp1;
                let nibble_add = i32::from(if b6 { check1 && xor1 } else { !nibble_cmp1 && check1 });
                let nibble_subtract = i32::from(b6 && !xor1 && active && !xor2);
                if b7 {
                    wave_address -= nibble_add - nibble_subtract;
                } else {
                    wave_address += nibble_add - nibble_subtract;
                }
                wave_address &= 0xfffff;

                let mut newnibble = i32::from(self.pcm_read_rom((hiaddr << 20) | wave_address as u32));
                let newnibble_sel = address_b4 != ((b6 || !nibble_cmp1) && okey);
                if newnibble_sel {
                    newnibble = (newnibble >> 4) & 15;
                } else {
                    newnibble &= 15;
                }

                let mut sub_phase = i32::from(self.pcm.ram2[slot][8] & 0x3fff); // 1
                let interp_ratio = ((sub_phase >> 7) & 127) as usize;
                sub_phase += i32::from(self.pcm.ram2[usize::from(self.pcm.ram2[slot][7] & 31)][0]); // 5
                let sub_phase_of = (sub_phase >> 14) & 7;
                if self.pcm.nfs != 0 {
                    self.pcm.ram2[slot][8] &= 0xc000;
                    self.pcm.ram2[slot][8] |= (sub_phase & 0x3fff) as u16;
                }

                // address 0
                let mut address_cnt = address;
                let samp0 = i32::from(self.pcm_read_rom((hiaddr << 20) | address_cnt as u32) as i8); // 18

                cmp1 = address;
                cmp2 = address_cnt;
                let nibble_cmp2 = (cmp1 & 0xffff0) == (cmp2 & 0xffff0); // 8
                cmp1 = if b15 { address_loop } else { address_end };
                cmp2 = address_cnt;
                let mut address_cmp = (cmp1 & 0xfffff) == (cmp2 & 0xfffff); // 9

                let mut next_address = address_cnt; // 11
                let mut usenew = !nibble_cmp2;
                let mut next_b15 = b15;

                cmp1 = if !b6 && address_cmp { address_loop } else { address_cnt };
                cmp2 = address_cnt;
                let mut address_cnt2 = if kon || (!b6 && address_cmp) { cmp1 } else { cmp2 };

                let mut address_add = i32::from((!address_cmp && b6 && !b15) || (!address_cmp && !b6));
                let mut address_sub = i32::from(!address_cmp && b6 && b15);
                if b7 {
                    address_cnt2 -= address_add - address_sub;
                } else {
                    address_cnt2 += address_add - address_sub;
                }
                address_cnt = address_cnt2 & 0xfffff; // 11
                b15 = b6 && (b15 != address_cmp); // 11

                let samp1 = i32::from(self.pcm_read_rom((hiaddr << 20) | address_cnt as u32) as i8); // 20

                cmp1 = address;
                cmp2 = address_cnt;
                let nibble_cmp3 = (cmp1 & 0xffff0) == (cmp2 & 0xffff0); // 12
                cmp1 = if b15 { address_loop } else { address_end };
                cmp2 = address_cnt;
                address_cmp = (cmp1 & 0xfffff) == (cmp2 & 0xfffff); // 13

                if sub_phase_of >= 1 {
                    next_address = address_cnt; // 13
                    usenew = !nibble_cmp3;
                    next_b15 = b15;
                }

                cmp1 = if !b6 && address_cmp { address_loop } else { address_cnt };
                cmp2 = address_cnt;
                address_cnt2 = if kon || (!b6 && address_cmp) { cmp1 } else { cmp2 };

                address_add = i32::from((!address_cmp && b6 && !b15) || (!address_cmp && !b6));
                address_sub = i32::from(!address_cmp && b6 && b15);
                if b7 {
                    address_cnt2 -= address_add - address_sub;
                } else {
                    address_cnt2 += address_add - address_sub;
                }
                address_cnt = address_cnt2 & 0xfffff; // 15
                b15 = b6 && (b15 != address_cmp); // 15

                let samp2 = i32::from(self.pcm_read_rom((hiaddr << 20) | address_cnt as u32) as i8); // 1

                cmp1 = address;
                cmp2 = address_cnt;
                let nibble_cmp4 = (cmp1 & 0xffff0) == (cmp2 & 0xffff0); // 16
                cmp1 = if b15 { address_loop } else { address_end };
                cmp2 = address_cnt;
                address_cmp = (cmp1 & 0xfffff) == (cmp2 & 0xfffff); // 17

                if sub_phase_of >= 2 {
                    next_address = address_cnt; // 17
                    usenew = !nibble_cmp4;
                    next_b15 = b15;
                }

                cmp1 = if !b6 && address_cmp { address_loop } else { address_cnt };
                cmp2 = address_cnt;
                address_cnt2 = if kon || (!b6 && address_cmp) { cmp1 } else { cmp2 };

                address_add = i32::from((!address_cmp && b6 && !b15) || (!address_cmp && !b6));
                address_sub = i32::from(!address_cmp && b6 && b15);
                if b7 {
                    address_cnt2 -= address_add - address_sub;
                } else {
                    address_cnt2 += address_add - address_sub;
                }
                address_cnt = address_cnt2 & 0xfffff; // 19
                b15 = b6 && (b15 != address_cmp); // 19

                let samp3 = i32::from(self.pcm_read_rom((hiaddr << 20) | address_cnt as u32) as i8); // 5

                cmp1 = address;
                cmp2 = address_cnt;
                let nibble_cmp5 = (cmp1 & 0xffff0) == (cmp2 & 0xffff0); // 20
                cmp1 = if b15 { address_loop } else { address_end };
                cmp2 = address_cnt;
                address_cmp = (cmp1 & 0xfffff) == (cmp2 & 0xfffff); // 21

                if sub_phase_of >= 3 {
                    next_address = address_cnt; // 21
                    usenew = !nibble_cmp5;
                    next_b15 = b15;
                }

                cmp1 = if !b6 && address_cmp { address_loop } else { address_cnt };
                cmp2 = address_cnt;
                address_cnt2 = if kon || (!b6 && address_cmp) { cmp1 } else { cmp2 };

                address_add = i32::from((!address_cmp && b6 && !b15) || (!address_cmp && !b6));
                address_sub = i32::from(!address_cmp && b6 && b15);
                if b7 {
                    address_cnt2 -= address_add - address_sub;
                } else {
                    address_cnt2 += address_add - address_sub;
                }
                address_cnt = address_cnt2 & 0xfffff; // 23
                // b15 = b6 && (b15 ^ address_cmp); // 23

                cmp1 = address;
                cmp2 = address_cnt;
                let nibble_cmp6 = (cmp1 & 0xffff0) == (cmp2 & 0xffff0); // 24

                if sub_phase_of >= 4 {
                    next_address = address_cnt; // 1
                    usenew = !nibble_cmp6;
                    // b15 is not updated?
                }

                if active && self.pcm.nfs != 0 {
                    self.w1(slot, 4, next_address);
                }

                if self.pcm.nfs != 0 {
                    self.pcm.ram2[slot][8] &= !0x8000;
                    self.pcm.ram2[slot][8] |= u16::from(next_b15) << 15;
                }

                // dpcm

                // 18
                let mut reference = self.r1(slot, 5);

                // 19
                let mut preshift = samp0 << 10;
                let mut select_nibble = if nibble_cmp2 { old_nibble } else { newnibble };
                let mut shift = (10 - select_nibble) & 15;

                let mut shifted = (preshift << 1) >> shift;

                if sub_phase_of >= 1 {
                    reference = ac(reference, shifted >> 1, shifted & 1);
                }

                preshift = samp1 << 10;
                select_nibble = if nibble_cmp3 { old_nibble } else { newnibble };
                shift = (10 - select_nibble) & 15;

                shifted = (preshift << 1) >> shift;

                if sub_phase_of >= 2 {
                    reference = ac(reference, shifted >> 1, shifted & 1);
                }

                preshift = samp2 << 10;
                select_nibble = if nibble_cmp4 { old_nibble } else { newnibble };
                shift = (10 - select_nibble) & 15;

                shifted = (preshift << 1) >> shift;

                if sub_phase_of >= 3 {
                    reference = ac(reference, shifted >> 1, shifted & 1);
                }

                preshift = samp3 << 10;
                select_nibble = if nibble_cmp5 { old_nibble } else { newnibble };
                shift = (10 - select_nibble) & 15;

                shifted = (preshift << 1) >> shift;

                if sub_phase_of >= 4 {
                    reference = ac(reference, shifted >> 1, shifted & 1);
                }

                // interpolation

                let mut test = self.r1(slot, 5);

                let mut step0 = multi(INTERP_LUT[0][interp_ratio] << 6, samp0) >> 8;
                select_nibble = if nibble_cmp2 { old_nibble } else { newnibble };
                shift = (10 - select_nibble) & 15;
                step0 = (step0 << 1) >> shift;

                test = ac(test, step0 >> 1, step0 & 1);

                let mut step1 = multi(INTERP_LUT[1][interp_ratio] << 6, samp1) >> 8;
                select_nibble = if nibble_cmp3 { old_nibble } else { newnibble };
                shift = (10 - select_nibble) & 15;
                step1 = (step1 << 1) >> shift;

                test = ac(test, step1 >> 1, step1 & 1);

                let mut step2 = multi(INTERP_LUT[2][interp_ratio] << 6, samp2) >> 8;
                select_nibble = if nibble_cmp4 { old_nibble } else { newnibble };
                shift = (10 - select_nibble) & 15;
                step2 = (step2 << 1) >> shift;

                let reg1 = self.r1(slot, 1);
                let reg3 = self.r1(slot, 3);
                let reg2_6 = (self.r2(slot, 6) >> 8) & 127;

                test = ac(test, step2 >> 1, step2 & 1);

                let filter = self.r2(slot, 11);
                let v3: i32;

                if self.mk1 {
                    let mult1 = multi(reg1, filter >> 8); // 8
                    let mult2 = multi(reg1, (filter >> 1) & 127); // 9
                    let mult3 = multi(reg1, reg2_6); // 10

                    let v2 = ac(reg3, mult1 >> 6, (mult1 >> 5) & 1); // 9
                    let v1 = ac(v2, mult2 >> 13, (mult2 >> 12) & 1); // 10
                    let subvar = ac(v1, mult3 >> 6, (mult3 >> 5) & 1); // 11

                    self.w1(slot, 3, v1);

                    v3 = ac(test, subvar ^ 0xfffff, 1); // 12

                    let mult4 = multi(v3, filter >> 8);
                    let mult5 = multi(v3, (filter >> 1) & 127);
                    let v4 = ac(reg1, mult4 >> 6, (mult4 >> 5) & 1); // 14
                    let v5 = ac(v4, mult5 >> 13, (mult5 >> 12) & 1); // 15

                    self.w1(slot, 1, v5);
                } else {
                    // hack: use 32-bit math to avoid overflow
                    let mult1 = reg1.wrapping_mul(i32::from((filter >> 8) as i8)); // 8
                    let mult2 = reg1.wrapping_mul(i32::from(((filter >> 1) & 127) as i8)); // 9
                    let mult3 = reg1.wrapping_mul(i32::from(reg2_6 as i8)); // 10

                    let v2 = reg3.wrapping_add(mult1 >> 6).wrapping_add((mult1 >> 5) & 1); // 9
                    let v1 = v2.wrapping_add(mult2 >> 13).wrapping_add((mult2 >> 12) & 1); // 10
                    let subvar = v1.wrapping_add(mult3 >> 6).wrapping_add((mult3 >> 5) & 1); // 11

                    self.w1(slot, 3, v1);

                    let mut tests = test;
                    tests <<= 12;
                    tests >>= 12;

                    v3 = tests.wrapping_sub(subvar); // 12

                    let mult4 = v3.wrapping_mul(i32::from((filter >> 8) as i8));
                    let mult5 = v3.wrapping_mul(i32::from(((filter >> 1) & 127) as i8));
                    let v4 = reg1.wrapping_add(mult4 >> 6).wrapping_add((mult4 >> 5) & 1); // 14
                    let v5 = v4.wrapping_add(mult5 >> 13).wrapping_add((mult5 >> 12) & 1); // 15

                    self.w1(slot, 1, v5);
                }

                self.w1(slot, 5, reference);

                if active
                    && (self.pcm.ram2[slot][6] & 1) != 0
                    && (self.pcm.ram2[slot][8] & 0x4000) == 0
                    && self.pcm.irq_assert == 0
                    && irq_flag
                {
                    if self.pcm.nfs != 0 {
                        self.pcm.ram2[slot][8] |= 0x4000;
                    }
                    self.pcm.irq_assert = 1;
                    self.pcm.irq_channel = slot as u32;
                    self.interrupt_set_request(INTERRUPT_SOURCE_IRQ0, 1);
                }

                let mut volmul1 = 0;
                let mut volmul2 = 0;
                let mut volmul3 = 0;

                let (nfs, tvc) = (self.pcm.nfs, self.pcm.tv_counter);
                let act = i32::from(active);
                let adj = self.r2(slot, 3);
                calc_tv(0, adj, &mut self.pcm.ram2[slot][9], act, &mut volmul1, nfs, tvc);
                let adj = self.r2(slot, 4);
                calc_tv(1, adj, &mut self.pcm.ram2[slot][10], act, &mut volmul2, nfs, tvc);
                let adj = self.r2(slot, 5);
                calc_tv(2, adj, &mut self.pcm.ram2[slot][11], act, &mut volmul3, nfs, tvc);

                let sample = if (self.pcm.ram2[slot][6] & 2) == 0 { self.r1(slot, 3) } else { v3 };

                let multiv1 = multi(sample, volmul1 >> 8);
                let multiv2 = multi(sample, (volmul1 >> 1) & 127);

                let sample2 = ac(multiv1 >> 6, multiv2 >> 13, ((multiv2 >> 12) | (multiv1 >> 5)) & 1);

                let multiv3 = multi(sample2, volmul2 >> 8);
                let multiv4 = multi(sample2, (volmul2 >> 1) & 127);

                let sample3 = ac(multiv3 >> 6, multiv4 >> 13, ((multiv4 >> 12) | (multiv3 >> 5)) & 1);

                let pan = if active { self.r2(slot, 1) } else { 0 };
                let rc = if active { self.r2(slot, 2) } else { 0 };

                let sampl = multi(sample3, (pan >> 8) & 255);
                let sampr = multi(sample3, pan & 255);

                let rc0 = multi(sample3, (rc >> 8) & 255) >> 5; // reverb
                let rc1 = multi(sample3, rc & 255) >> 5; // chorus

                // mix reverb/chorus?
                let slot2 = if slot as i32 == reg_slots - 1 { 31 } else { slot + 1 };
                match slot2 {
                    // 17, 18 - reverb
                    17 => {
                        let v = ac(self.r1(31, 1), rcadd[0] >> 1, rcadd[0] & 1);
                        self.w1(31, 1, v);
                    }
                    18 => {
                        let v = ac(self.r1(31, 3), rcadd[1] >> 1, rcadd[1] & 1);
                        self.w1(31, 3, v);
                    }
                    21 => {
                        let v = ac(self.r1(31, 1), rcadd[2] >> 1, rcadd[2] & 1);
                        self.w1(31, 1, v);
                    }
                    22 => {
                        let v = ac(self.r1(31, 3), rcadd[3] >> 1, rcadd[3] & 1);
                        self.w1(31, 3, v);
                    }
                    23 => {
                        let v = ac(self.r1(31, 1), rcadd[4] >> 1, rcadd[4] & 1);
                        self.w1(31, 1, v);
                    }
                    31 => {
                        let v = ac(self.r1(31, 3), rcadd[5] >> 1, rcadd[5] & 1);
                        self.w1(31, 3, v);
                    }
                    _ => {}
                }

                let suml = ac(self.r1(31, 1), sampl >> 6, (sampl >> 5) & 1);
                let sumr = ac(self.r1(31, 3), sampr >> 6, (sampr >> 5) & 1);

                match slot2 {
                    17 => self.pcm.rcsum[1] = ac(self.pcm.rcsum[1], rcadd2[0] >> 1, rcadd2[0] & 1),
                    18 => self.pcm.rcsum[1] = ac(self.pcm.rcsum[1], rcadd2[1] >> 1, rcadd2[1] & 1),
                    21 => self.pcm.rcsum[0] = ac(self.pcm.rcsum[0], rcadd2[2] >> 1, rcadd2[2] & 1),
                    22 => self.pcm.rcsum[1] = ac(self.pcm.rcsum[1], rcadd2[3] >> 1, rcadd2[3] & 1),
                    23 => self.pcm.rcsum[0] = ac(self.pcm.rcsum[0], rcadd2[4] >> 1, rcadd2[4] & 1),
                    31 => self.pcm.rcsum[1] = ac(self.pcm.rcsum[1], rcadd2[5] >> 1, rcadd2[5] & 1),
                    _ => {}
                }

                self.pcm.rcsum[0] = ac(self.pcm.rcsum[0], rc0 >> 1, rc0 & 1);
                self.pcm.rcsum[1] = ac(self.pcm.rcsum[1], rc1 >> 1, rc1 & 1);

                if slot as i32 != reg_slots - 1 {
                    self.w1(31, 1, suml);
                    self.w1(31, 3, sumr);
                } else {
                    self.pcm.accum_l = suml;
                    self.pcm.accum_r = sumr;
                }

                if key && self.pcm.nfs != 0 {
                    self.pcm.ram2[slot][7] &= !0xf020;
                    let nn = if usenew || kon { newnibble } else { old_nibble };
                    self.pcm.ram2[slot][7] |= (nn << 12) as u16;

                    // update key
                    self.pcm.ram2[slot][7] |= 1 << 5;
                }

                if !active {
                    if self.pcm.nfs != 0 {
                        self.pcm.ram1[slot][1] = 0;
                        self.pcm.ram1[slot][3] = 0;
                        self.pcm.ram1[slot][5] = 0;
                    }

                    self.pcm.ram2[slot][8] = 0;
                    self.pcm.ram2[slot][9] = 0;
                    self.pcm.ram2[slot][10] = 0;
                }
            }

            if self.pcm.nfs != 0 {
                self.pcm.ram2[31][7] |= 0x20;
            }

            self.pcm.nfs = 1;

            let cycles = (reg_slots + 1) * 25;

            self.pcm.cycles += cycles as u64;
        }
    }
}
