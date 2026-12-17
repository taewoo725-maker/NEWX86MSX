// made in Kim.T.W. 수정일 : 2026-11-29
//! 하드 디스크 이미지 안을 읽어 어떤 DOS 인지 판정 — 9.0.23 `kernel/fe.c` 의 `hd_img_probe`(8.7.13)와 그 아래 `hd_has_nextor`·`hdv_has_nextor`·`nextor_ver_scan`.
//! 이미지를 고르고 IDE 카트리지가 없을 때 어떤 카트리지를 꽂을지 정하는 데 쓴다(`hd_auto_cart`: MSX-DOS2 이미지 = Sunrise IDE, MSX-DOS1 = X86MSX VHD NEXTOR2.X,
//! 모르면 고르기 창). 이 모듈은 **판정만** 한다 — 섹터는 부르는 쪽이 [`Sectors`] 로 준다(USB 의 이미지 파일에서 읽기 등). 대조 점검 78번.
//!
//! 판정(9.0.23 `hd_img_probe` 반환값): 1 = 루트에 MSXDOS2.SYS 만 있음(MSX-DOS2, MSX2 용) 또는 파일 없이 FAT12 로 포맷만 된 것 → IDE(Sunrise),
//! 2 = MSXDOS.SYS 만 있음(MSX-DOS1, MSX1 용) → X86MSX VHD (NEXTOR2.X), 0 = 모름(NEXTOR.SYS 가 있거나 FAT16·빈 디스크 …) → 고르기 창.
//! NEXTOR.SYS 가 있으면 그 안의 "version N" 글자에서 큰 버전을 [`ImgProbe::nx_ver`] 로(3 이면 고르기 창이 NEXTOR3.X 에 포인트).

/// 이미지 섹터 읽기 (9.0.23 `hd_raw_read` 의 틀): 512 바이트 한 섹터. 읽을 수 없으면(이미지 끝을 넘음·읽기 실패) `false`
pub trait Sectors {
    fn read(&mut self, lba: u32, out: &mut [u8; 512]) -> bool;
}

/// 판정 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ImgProbe {
    /// 0 모름(고르기 창) · 1 MSX-DOS2 이미지 (IDE Sunrise) · 2 MSX-DOS1 이미지 (X86MSX VHD NEXTOR2.X)
    pub kind: u8,
    /// 이미지 루트의 NEXTOR.SYS 가 말하는 큰 버전 (2~9, 없거나 모르면 0) — 9.0.23 `hdq_ver`
    pub nx_ver: u8,
}

/// 읽는 동안 쌓이는 값 (9.0.23 전역 `hd_dos1_seen`·`hd_nx_ver` — 파티션 볼륨마다 이어서 쌓임)
#[derive(Default)]
struct Seen {
    dos1: bool,
    nx_ver: u8,
}

/// NEXTOR.SYS 안의 "version N" 글자에서 큰 버전 (9.0.23 `nextor_ver_scan`): 처음 나온 "version " 뒤가 2~9 인 것
pub fn nextor_ver_scan(b: &[u8]) -> u8 {
    let n = b.len();
    let mut i = 0usize;
    while i + 9 < n {
        if &b[i..i + 8] == b"version " && (b'2'..=b'9').contains(&b[i + 8]) {
            return b[i + 8] - b'0';
        }
        i += 1;
    }
    0
}

/// FAT 볼륨(부트 섹터 = `base`) 맨 위 폴더에 NEXTOR.SYS 가 있나 (9.0.23 `hdv_has_nextor`, FAT12/16): 1 NEXTOR.SYS, 2 MSXDOS2.SYS 만, 0 없음·FAT 모양 아님.
/// MSXDOS.SYS 를 보면 `seen.dos1`, NEXTOR.SYS 를 보면 앞쪽(최대 10 섹터, 이어져 있다고 봄)에서 버전을 `seen.nx_ver` 에
fn volume_has_nextor<S: Sectors>(s: &mut S, base: u32, seen: &mut Seen) -> u8 {
    let mut b = [0u8; 512];
    if !s.read(base, &mut b) {
        return 0;
    }
    let bps = u32::from(b[11]) | u32::from(b[12]) << 8;
    let spc = u32::from(b[13]);
    let rsv = u32::from(b[14]) | u32::from(b[15]) << 8;
    let nf = u32::from(b[16]);
    let rent = u32::from(b[17]) | u32::from(b[18]) << 8;
    let fsz = u32::from(b[22]) | u32::from(b[23]) << 8;
    if bps != 512
        || spc == 0
        || spc & (spc - 1) != 0
        || rsv == 0
        || nf == 0
        || nf > 2
        || rent == 0
        || fsz == 0
    {
        return 0;
    }
    let root = base.wrapping_add(rsv).wrapping_add(nf.wrapping_mul(fsz));
    let ns = (rent * 32).div_ceil(512);
    let mut r = 0u8;
    for sec in 0..ns.min(64) {
        if !s.read(root.wrapping_add(sec), &mut b) {
            return r;
        }
        for i in 0..16 {
            let e = &b[i * 32..i * 32 + 32];
            if e[0] == 0 {
                return r;
            }
            if e[0] == 0xE5 || e[11] & 0x18 != 0 {
                continue;
            }
            if &e[..11] == b"NEXTOR  SYS" {
                let cl = u32::from(e[26]) | u32::from(e[27]) << 8;
                let dl = root.wrapping_add(ns).wrapping_add(if cl >= 2 {
                    (cl - 2).wrapping_mul(spc)
                } else {
                    0
                });
                let mut fb = [0u8; 512 * 10];
                let mut got = 0usize;
                seen.nx_ver = 0;
                let mut k = 0u32;
                while k < 10 && cl >= 2 {
                    let mut one = [0u8; 512];
                    if !s.read(dl.wrapping_add(k), &mut one) {
                        break;
                    }
                    fb[k as usize * 512..k as usize * 512 + 512].copy_from_slice(&one);
                    got = (k as usize + 1) * 512;
                    k += 1;
                }
                if got > 0 {
                    seen.nx_ver = nextor_ver_scan(&fb[..got]);
                }
                return 1;
            }
            if &e[..11] == b"MSXDOS  SYS" {
                seen.dos1 = true;
            }
            if &e[..11] == b"MSXDOS2 SYS" {
                r = 2; // MSXDOS2.SYS 만 있어도 MSX-DOS2 (Nextor 2.1 이상 커널이 부팅, MSXDOS2.ROM 없이)
            }
        }
    }
    r
}

/// 열어 둔 이미지(FAT 볼륨 하나이거나 파티션 표)에서 (9.0.23 `hd_has_nextor`): 볼륨 0 을 보고, 1 이 아니면 파티션 표 네 칸의 볼륨을 차례로 본다
fn image_has_nextor<S: Sectors>(s: &mut S, seen: &mut Seen) -> u8 {
    let mut r = volume_has_nextor(s, 0, seen);
    if r == 1 {
        return 1;
    }
    let mut m = [0u8; 512];
    if !s.read(0, &mut m) || m[510] != 0x55 || m[511] != 0xAA {
        return r;
    }
    for i in 0..4 {
        let p = &m[0x1BE + i * 16..0x1BE + i * 16 + 16];
        let st = u32::from_le_bytes([p[8], p[9], p[10], p[11]]);
        let q = if p[4] != 0 && st != 0 {
            volume_has_nextor(s, st, seen)
        } else {
            0
        };
        if q > r {
            r = q;
        }
        if q == 1 {
            return 1;
        }
    }
    r
}

/// 이미지 안 DOS 종류 판정 (9.0.23 `hd_img_probe`). `sectors` = 이미지의 섹터 수(0 이면 모름 = 0·0)
pub fn probe<S: Sectors>(s: &mut S, sectors: u32) -> ImgProbe {
    let mut out = ImgProbe::default();
    if sectors == 0 {
        return out;
    }
    let mut m = [0u8; 512];
    if !s.read(0, &mut m) {
        return out;
    }
    let mut seen = Seen::default();
    let nx = image_has_nextor(s, &mut seen);
    let mut fat12 = false;
    if m[510] == 0x55 && m[511] == 0xAA {
        if &m[0x36..0x3B] == b"FAT12" {
            fat12 = true; // 파티션 표 없이 바로 FAT12
        } else {
            for i in 0..4 {
                let p = &m[0x1BE + i * 16..0x1BE + i * 16 + 16];
                if p[4] != 0 && p[8] != 0 {
                    fat12 = p[4] == 0x01; // 첫 파티션 종류 01 = FAT12
                    break;
                }
            }
        }
    }
    if nx == 1 {
        out.nx_ver = seen.nx_ver;
    } else if nx == 2 || (nx == 0 && !seen.dos1 && fat12) {
        out.kind = 1;
    } else if nx == 0 && seen.dos1 {
        out.kind = 2;
    }
    out
}

/// IDE(Sunrise)의 특수 카트리지 종류 번호 (9.0.23 `spcat` 11)
pub const KIND_SUNRISE: i32 = 11;
/// X86MSX VHD (NEXTOR2.X) 의 특수 카트리지 종류 번호 (9.0.23 `spcat` 49)
pub const KIND_VHD2: i32 = 49;

/// 9.0.23 `hd_auto_cart` 의 앞 반: 판정(`ImgProbe::kind`)과 VDP 로 자동으로 꽂을 특수 카트리지 종류를 정한다.
/// 판정 1(MSX-DOS2 이미지)이고 MSX2 이상(V9938)이면 IDE(Sunrise, 11), 판정 2(MSX-DOS1 이미지)면 X86MSX VHD NEXTOR2.X(49),
/// 그 밖(모름·MSX1 의 MSX-DOS2 이미지 — Sunrise 는 MSX1 에 안 꽂힘)은 0 = 정하지 못함(9.0.23 은 고르기 창)
pub fn auto_kind(probe_kind: u8, v9938: bool) -> i32 {
    if probe_kind == 1 && v9938 {
        KIND_SUNRISE
    } else if probe_kind == 2 {
        KIND_VHD2
    } else {
        0
    }
}

/// X86MSX VHD (NEXTOR3.X) 의 특수 카트리지 종류 번호 (9.0.23 `spcat` 73)
pub const KIND_VHD3: i32 = 73;

/// [`auto_kind`] 에 더해 (마스터님과 정함 — 9.0.23 은 고르기 창): 이미지에 NEXTOR.SYS 가 있으면 그 버전으로 2 = NEXTOR2.X, 3 = NEXTOR3.X 를 묻지 않고 꽂는다.
/// 버전을 모르면 0 (고르기 창)
pub fn auto_kind_of(p: ImgProbe, v9938: bool) -> i32 {
    match (auto_kind(p.kind, v9938), p.nx_ver) {
        (0, 2) => KIND_VHD2,
        (0, 3) => KIND_VHD3,
        (k, _) => k,
    }
}

