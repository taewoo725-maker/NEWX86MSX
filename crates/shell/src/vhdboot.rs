// made in Kim.T.W. 수정일 : 2026-12-15
//! X86MSX 가상 하드(VHD) 카트리지의 부팅 쪽 일: Nextor 롬 읽기·만들기, 볼륨 묶음 메모리 잡기, 설정의 폴더(`VhdDir1`~`6`)를 USB 에서 마운트.
//! 판단·규칙은 모두 `msx_core::{vhd, vhdvol, vfat}` 에 있고(시험함), 여기는 펌웨어 메모리를 잡고 이어 주는 껍데기다 (9.0.23 `fe_vhd.inc` 의 `vhd_mount_all` 자리).
#![allow(unsafe_code)] // `zeroed`: 0 으로 채운 페이지를 msx-core 구조체(VfFile·VfDir·NewEnt …, 0 바이트가 유효) 조각으로 봄 — hal 봉인 트레이트로 표시 못 하는 바깥 타입

use core::fmt::Arguments;
use hal::BspToken;
use msx_core::mmusb::UsbEnt;
use msx_core::vfat::{
    NE_MAX, NE_POOL, NewEnt, VF_ENTS, VF_MAX_DIRS, VF_MAX_FILES, VF_STR_CAP, Vf, VfArena, VfDir,
    VfFile, VfHostEnt, VfPool, VfWork,
};
use msx_core::vhd::VHD_N;
use msx_core::vhdvol::VhdVols;
use shell::settings::Settings;

/// 가상 하드 알림 글. 시험판(`diag`)과 시험에서만 낸다 — 제품판은 받는 쪽이 빈 함수라, 부르지 않아야 글자가 EFI 에 남지 않는다
macro_rules! vsay {
    ($say:expr, $($a:tt)*) => {
        if false {
            $say(format_args!($($a)*));
        }
    };
}

/// 롬 버퍼 크기: 커널 뱅크 최대 30 + 드라이버 뱅크 1 (16 KiB 씩) = 512 KiB 까지
pub const ROM_MAX: usize = 32 * 16384;
/// 덮개(MSX 가 쓴 자료 섹터) 크기 (9.0.23 `vhd_mem` 에서 볼륨 여섯 몫을 뺀 4 MiB 의 두 배)
const POOL_BYTES: usize = 8 << 20;
/// 되쓰기에서 파일 하나를 모으는 자리
const TMP_BYTES: usize = 8 << 20;
/// 가상 하드 폴더가 있는 곳 (9.0.23 `FE_VMF`)
pub const VMF_ROOT: &str = "0:\\Storage Device\\VMFolder";

/// 0 으로 채운 새 메모리에서 `n` 칸짜리 조각을 잡는다. `T` 는 0 바이트가 유효한 정수·bool·배열 꼴만.
fn zeroed<T>(t: &BspToken, n: usize) -> Option<&'static mut [T]> {
    let b = hal::uefi::alloc_pages(t, (n * core::mem::size_of::<T>()).max(1), false)?;
    let p = b.as_mut_ptr().cast::<T>();
    if !p.is_aligned() {
        return None;
    }
    // SAFETY: `alloc_pages` 는 4 KiB 정렬·0 으로 채운 새 영역을 주고 이 호출만 빌려 간다. `T` 는 호출하는 쪽이 0 바이트가 유효한 꼴로만 고르고, 정렬은 위에서 확인했고 크기는 위에서 맞췄다.
    Some(unsafe { core::slice::from_raw_parts_mut(p, n) })
}

/// 볼륨 여섯 개와 작업 자리·덮개를 잡아 묶음을 만든다. 메모리가 모자라면 `None`
pub fn make_vols(t: &BspToken) -> Option<&'static mut VhdVols<'static>> {
    let mut fat = zeroed::<u8>(t, VHD_N * 256 * 512)?.chunks_mut(256 * 512);
    let mut rootd = zeroed::<u8>(t, VHD_N * 512 * 32)?.chunks_mut(512 * 32);
    let mut own = zeroed::<u16>(t, VHD_N * 65536)?.chunks_mut(65536);
    let mut cidx = zeroed::<u16>(t, VHD_N * 65536)?.chunks_mut(65536);
    let mut files = zeroed::<VfFile>(t, VHD_N * VF_MAX_FILES)?.chunks_mut(VF_MAX_FILES);
    let mut dirs = zeroed::<VfDir>(t, VHD_N * VF_MAX_DIRS)?.chunks_mut(VF_MAX_DIRS);
    let mut strs = zeroed::<u8>(t, VHD_N * VF_STR_CAP)?.chunks_mut(VF_STR_CAP);
    let vf: [Vf<'static>; VHD_N] = core::array::from_fn(|_| {
        Vf::new(VfArena {
            fat: fat.next().unwrap_or_default(),
            rootd: rootd.next().unwrap_or_default(),
            own: own.next().unwrap_or_default(),
            cidx: cidx.next().unwrap_or_default(),
            files: files.next().unwrap_or_default(),
            dirs: dirs.next().unwrap_or_default(),
            strs: strs.next().unwrap_or_default(),
        })
    });
    let pool = VfPool::new(
        zeroed::<u8>(t, POOL_BYTES)?,
        zeroed::<u32>(t, POOL_BYTES / 512 * 2)?,
        zeroed::<i32>(t, (POOL_BYTES / 512 * 2).next_power_of_two() * 2)?,
    );
    let work = VfWork {
        ents: zeroed::<VfHostEnt>(t, VF_ENTS)?,
        dcnt: zeroed::<u32>(t, VF_MAX_DIRS)?,
        dfirst: zeroed::<u16>(t, VF_MAX_DIRS)?,
        ffirst: zeroed::<u16>(t, VF_MAX_FILES)?,
        ne: zeroed::<NewEnt>(t, NE_MAX)?,
        ne_pool: zeroed::<u8>(t, NE_POOL)?,
        ne_host: zeroed::<i16>(t, NE_MAX)?,
    };
    let ue = zeroed::<UsbEnt>(t, VF_ENTS)?;
    let tmp = zeroed::<u8>(t, TMP_BYTES)?;
    let v = VhdVols::new(vf, pool, work, ue, tmp);
    let b = hal::uefi::alloc_pages(t, core::mem::size_of::<VhdVols<'static>>().max(1), false)?;
    // 방금 받은 새 영역(크기 충분·부팅 동안 살아 있음)에 정렬을 확인하고 한 번만 놓아 그 하나만 빌려 준다
    hal::place::place(b, v).ok()
}

/// 가상 하드 카트리지의 Nextor 롬 후보 파일 (9.0.23 `spcat.c` 49·73: `Machines\Shared Roms` 에서 앞에서부터 찾음 — 배포하지 않는 파일)
fn candidates(ver: u8) -> &'static [&'static str] {
    if ver == 3 {
        // 3.0.1 (2026-12-15) 을 먼저, 없으면 3.0.0
        &[
            "\\Machines\\Shared Roms\\Nextor-3.0.1.base.dat",
            "\\Machines\\Shared Roms\\Nextor-3.0.1.StandaloneASCII16.ROM",
            "\\Machines\\Shared Roms\\Nextor-3.0.0.base.dat",
            "\\Machines\\Shared Roms\\Nextor-3.0.0.StandaloneASCII16.ROM",
            "\\Machines\\Shared Roms\\X86-VHD-Nextor3.rom",
        ]
    } else {
        &[
            "\\Machines\\Shared Roms\\Nextor-2.1.4.base.dat",
            "\\Machines\\Shared Roms\\Nextor-2.0.1.SunriseIDE.rom",
            "\\Machines\\Shared Roms\\X86-VHD-Nextor.rom",
        ]
    }
}

/// 후보 파일을 읽는 한도 (9.0.23 `special_apply` 가 `cart_buf` 에 읽는 `MSX_ROM_MAX` = 2 MiB)
const READ_MAX: usize = 2 << 20;

/// Nextor 롬(또는 base.dat)을 읽는다. 돌려주는 버퍼는 [`READ_MAX`](≥ [`ROM_MAX`]) 바이트이고 앞 `n` 바이트가 파일 (가상 디스크 롬 만들기가 뒤에 드라이버 뱅크를 붙임).
/// 9.0.23 `special_apply`(fe.c:9058): 후보를 앞에서부터 읽어 **처음 읽힌 파일**(0 < 크기 ≤ 2 MiB)에서 멈춘다 — 내용(Nextor 뱅크 머리)은 보지 않고,
/// 맞지 않으면 롬 만들기(`vhd_build_rom`)가 실패해 '롬 없음'으로 끝난다. 이 종류는 롬 DB 종류(`romtypes`)가 없어 SHA-1 로 찾기(`sp_sha_path`)도 하지 않는다.
pub fn read_nextor_rom(
    t: &BspToken,
    rd: &mut dyn FnMut(&str, &mut [u8]) -> Option<usize>,
    ver: u8,
) -> Option<(&'static mut [u8], usize)> {
    let buf = hal::uefi::alloc_pages(t, READ_MAX, false)?;
    let n = read_nextor_rom_into(rd, ver, buf)?;
    Some((buf, n))
}

/// [`read_nextor_rom`] 와 같되 이미 있는 버퍼(`READ_MAX` 이상)에 읽는다 — 실행 중 꽂기가 같은 버퍼를 되풀이해 쓴다. 읽은 바이트 수
pub fn read_nextor_rom_into(
    rd: &mut dyn FnMut(&str, &mut [u8]) -> Option<usize>,
    ver: u8,
    buf: &mut [u8],
) -> Option<usize> {
    let cap = buf.len().min(READ_MAX);
    for p in candidates(ver).iter().copied() {
        if let Some(n) = rd(p, &mut buf[..cap])
            && n > 0
        {
            return Some(n);
        }
    }
    None
}

/// 읽은 Nextor 롬(`buf` 앞 `n` 바이트)에 X86MSX 드라이버 뱅크를 붙여 가상 하드 카트리지 롬으로 만든다 (9.0.23 `vhd_build_rom`·`vhd_build_rom3`, 같은 버퍼 안에서). 만든 롬 크기. 맞지 않으면 `None`
pub fn build_in_place(buf: &mut [u8], n: usize, ver: u8, patch: u8) -> Option<usize> {
    msx_core::vhd::build_rom(buf, n, ver == 3, patch).map(|bi| bi.size)
}

/// 설정의 가상 하드 폴더 경로 `0:\Storage Device\VMFolder\이름` (다른 USB 의 `1:\…` 전체 경로는 그대로). 못 만들면 `None`
pub fn root_of<'b>(dir: &str, out: &'b mut [u8; 192]) -> Option<&'b [u8]> {
    let mut n = 0;
    let mut put = |s: &[u8], out: &mut [u8; 192]| {
        for &c in s {
            if n >= out.len() {
                return false;
            }
            out[n] = c;
            n += 1;
        }
        true
    };
    let abs = dir.as_bytes().get(1) == Some(&b':');
    if !abs && !(put(VMF_ROOT.as_bytes(), out) && put(b"\\", out)) {
        return None;
    }
    if !put(dir.as_bytes(), out) {
        return None;
    }
    Some(&out[..n])
}

/// 설정의 `VhdDir1`~`6` 을 USB 에서 마운트한다 (기계에 USB 호스트가 달린 뒤에 부를 것). 마운트한 수를 돌려줌. 실패는 `say` 로 알리고, 마운트 못 한 칸은 `fail(칸 0~5, 이유)` 로도 알린다
/// (이유 = "full"·"root"·그 밖 — 용량 부족은 안내 창(9.0.23 창 22)·한 줄 알림으로 띄움)
pub fn mount_all_with(
    m: &mut msx_core::machine::Machine<'_, msx_core::msx::Msx<'_>>,
    ini: &Settings,
    ide: bool,
    say: &mut dyn FnMut(Arguments<'_>),
    fail: &mut dyn FnMut(usize, &'static str),
) -> usize {
    let mut up = 0;
    // IDE (Sunrise) 판 (9.0.23 `vhd_dos_mode`): 첫째 폴더 = IDE 마스터(부팅, MSX-DOS2 2.20 이 읽는 FAT12·32 MB 이하), 둘째 = 슬레이브(FAT16 자료), 셋째부터는 안 올림
    let mut map = [None; 2];
    let mut slot = 0usize;
    for i in 0..VHD_N {
        let Some(dir) = ini.vhd_dir(i) else { continue };
        if ide && slot >= 2 {
            vsay!(say, 
                "VHD {}: {dir} left out (Sunrise IDE takes two folders)\n",
                i + 1
            );
            continue;
        }
        let ide_slot = slot;
        if ide {
            slot += 1;
        }
        let mut buf = [0u8; 192];
        let Some(root) = root_of(dir, &mut buf) else {
            vsay!(say, "VHD {}: folder name too long: {dir}\n", i + 1);
            fail(i, "long");
            continue;
        };
        let (mb, kind) = ini.vhd_size[i];
        let (mb, kind) = match (ide, ide_slot) {
            (false, _) => (u32::from(mb), i32::from(kind)),
            (true, 0) => (u32::from(mb).min(32), msx_core::vfat::VF_FAT12),
            (true, _) => (u32::from(mb).clamp(16, 2047), msx_core::vfat::VF_FAT16),
        };
        match m.dev.vhd_mount(i, root, mb, kind) {
            Ok(()) => {
                up += 1;
                if ide {
                    map[ide_slot] = Some(i as u8);
                }
                vsay!(say, 
                    "VHD {}: {dir} mounted ({mb} MB, format {kind}{})\n",
                    i + 1,
                    if !ide {
                        ""
                    } else if ide_slot == 0 {
                        ", Sunrise IDE master"
                    } else {
                        ", Sunrise IDE slave"
                    }
                );
            }
            Err("full") => {
                vsay!(say, 
                    "VHD {}: {dir} does not fit in {mb} MB (needs about {} MB)\n",
                    i + 1,
                    m.dev.vhd_need_mb(i)
                );
                fail(i, "full");
            }
            Err("root") => {
                vsay!(say, 
                    "VHD {}: {dir} has too many files in its root folder for this format\n",
                    i + 1
                );
                fail(i, "root");
            }
            Err(e) => {
                vsay!(say, "VHD {}: cannot mount {dir} ({e})\n", i + 1);
                fail(i, e);
            }
        }
    }
    if ide {
        m.dev.vhd_ide_attach(map); // 9.0.23 `vhd_dos_ide_attach`
    }
    up
}

/// IDE (Sunrise) 판으로 가상 하드를 올릴 때인가 (9.0.23 `vhd_dos_mode = vhd_cart() < 0 && vhd_dos_cart() >= 0`):
/// X86MSX VHD(Nextor) 카트리지가 없고 특수 카트리지 IDE (Sunrise, 종류 11) 가 꽂혀 있음
pub fn sunrise_mode(
    m: &msx_core::machine::Machine<'_, msx_core::msx::Msx<'_>>,
    sp: &shell::cartctl::Specials<'_>,
) -> bool {
    !m.dev.vhd_on()
        && (0..msx_core::msx::CART_SLOTS)
            .any(|n| sp.kind(n) == Some(SUNRISE_KIND) && m.dev.slots.carts[n].is_some())
}

/// 특수 카트리지 IDE (Sunrise) 의 종류 번호 (9.0.23 `cart_special == 100 + 11`)
pub const SUNRISE_KIND: i32 = shell::settings::SUNRISE_KIND;
