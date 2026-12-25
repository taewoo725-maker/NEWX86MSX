// made in Kim.T.W. 수정일 : 2026-12-25
//! 특수 카트리지 외부장치의 펌웨어 쪽 준비 (3차 B2, 9.0.23 `fe_extdev.inc` 의 `*_insert` 가 하던 메모리·롬 일) —
//! 칩·웨이브 메모리를 펌웨어 페이지로 잡아 `m.dev` 에 끼우고(처음 한 번, 뒤로는 다시 씀) `shell::cartctl::Specials` 로 꽂는다.
//! 시작 때(`Cart1Special=`)와 실행 중(특수 카트리지 메뉴)이 같은 길을 쓴다.
//!
//! - MSX-AUDIO(12·25·26·46): Y8950 칩(ADPCM 512 KiB) — 그 카트리지가 받을 자리(두 대까지)의 `m.dev.ext.msx_audio[k].opl`
//! - MoonSound(34): 웨이브 롬 `Machines\Shared Roms\MOONSOUND.rom`·`yrw801.rom`(1 MiB 이상, 2 MiB 까지) + 웨이브 램 2 MiB (9.0.23 `moon_load_rom`)
//! - Makoto(76): 샘플 램 256 KiB + 리듬 롬 `ym2608_adpcm_rom.bin`·`.rom`(8 KiB, 없으면 리듬만 무음 — 9.0.23 `makoto_load_rom`)

use crate::pickio::{self, Ans, Ask};
use crate::usbmenu::{self, Vol};
use hal::BspToken;
use msx_core::machine::Machine;
use msx_core::msx::{self, IoObserver, Msx};
use msx_core::spcat::SpCart;
use shell::cartctl::{self, Dev, InsertError, Inserted, Need, Specials};
use shell::romload::{Rom, Spec};

pub(crate) const MOON_ROMS: [&str; 2] = [
    "\\Machines\\Shared Roms\\MOONSOUND.rom",
    "\\Machines\\Shared Roms\\yrw801.rom",
];
const MAKOTO_ROMS: [&str; 2] = [
    "\\Machines\\Shared Roms\\ym2608_adpcm_rom.bin",
    "\\Machines\\Shared Roms\\ym2608_adpcm_rom.rom",
];

/// 뒤에서 읽을 때의 조건 (아래의 기다려 읽는 길과 같은 후보·크기)
pub fn rom_spec(r: Rom) -> Spec {
    match r {
        Rom::Moon => Spec {
            names: &MOON_ROMS,
            cap: msx_core::opl4::RAM_SIZE,
            min: 1 << 20,
        },
        Rom::Makoto => Spec {
            names: &MAKOTO_ROMS,
            cap: 0x2000,
            min: 0x2000,
        },
    }
}

/// 이 카트리지를 꽂으려면 MoonSound 웨이브 롬을 아직 읽어야 하는가
pub fn moon_missing<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, sp: &SpCart) -> bool {
    cartctl::dev_need(sp) == Some(Need::Moon)
        && (m.dev.ext.moon.moon_rom.len() < 1 << 20 || m.dev.ext.moon.moon_ram.is_none())
}

/// 웨이브 롬 읽기 (기계를 안 건드리므로 MSX 를 돌리면서 부를 수 있음)
pub fn read_moon(t: &BspToken, v: &mut dyn Vol, tsc_hz: u64) -> Option<&'static [u8]> {
    read_first(t, v, tsc_hz, &MOON_ROMS, msx_core::opl4::RAM_SIZE, 1 << 20)
}

/// 읽어 둔 웨이브 롬과 새 웨이브 램을 끼운다 (램을 못 잡으면 그대로 — [`prepare`] 가 알림)
pub fn set_moon<'a, O: IoObserver>(
    t: &BspToken,
    m: &mut Machine<'a, Msx<'a, O>>,
    rom: &'static [u8],
) {
    if let Some(ram) = hal::uefi::alloc_pages(t, msx_core::opl4::RAM_SIZE, false) {
        m.dev.ext.moon.moon_rom = rom;
        m.dev.ext.moon.moon_ram = Some(ram);
    }
}

/// 파일 하나를 새 메모리(`cap` 바이트)에 읽는다 (후보를 앞에서부터). 읽은 조각
fn read_first(
    t: &BspToken,
    v: &mut dyn Vol,
    tsc_hz: u64,
    names: &[&str],
    cap: usize,
    min: usize,
) -> Option<&'static [u8]> {
    let scr = hal::uefi::alloc_pages(t, io_boot::CH, false)?;
    let buf = hal::uefi::alloc_pages(t, cap, false)?;
    for p in names {
        if let Some(n) = usbmenu::read_path(v, tsc_hz, scr, p, buf)
            && n >= min
        {
            return Some(&buf[..n]);
        }
    }
    None
}

/// 메뉴 흐림용: 특수 카트리지 종류의 롬 후보 파일이 USB 의 `Machines\` 아래에 하나라도 있는가를 **기다리지 않고** 잰다
/// (9.0.23 `sp_has_rom` — 크기만 재고 읽지 않음. 이 판의 꽂기에도 없는 SHA-1 로 찾기는 안 봄).
/// 넘겨받은 USB 는 후보 하나를 걸고 다음에 답을 받고, 펌웨어 길은 한 번에 후보 하나만 잰다.
#[derive(Default)]
pub struct SpProbe {
    kind: u8,
    cand: usize,
    ticket: Option<u32>,
}

impl SpProbe {
    /// 한 걸음. `Some(있는가)` = 다 쟀음, `None` = 아직. 롬이 필요 없는 종류는 늘 `true`
    pub fn step(&mut self, kind: u8, sp: &SpCart, v: &mut dyn Vol, tsc_hz: u64) -> Option<bool> {
        if !cartctl::rom_listed(sp) {
            return Some(true);
        }
        if self.kind != kind {
            *self = Self {
                kind,
                cand: 0,
                ticket: None,
            };
        }
        let Some(cand) = cartctl::rom_candidates(sp).nth(self.cand) else {
            *self = Self::default();
            return Some(false);
        };
        let mut pb = [0u8; 160];
        let mut n = 0usize;
        for &c in b"Machines/".iter().chain(cand.as_bytes()) {
            if n < pb.len() {
                pb[n] = if c == b'\\' { b'/' } else { c };
                n += 1;
            }
        }
        let path = core::str::from_utf8(&pb[..n]).unwrap_or("");
        let size = match v.storage() {
            None => Some(v.size(tsc_hz, path, &mut [])),
            Some(u) if !u.stick_present() => Some(None),
            Some(u) => match self.ticket {
                None => {
                    self.ticket = pickio::post(u, Ask::Size(path)).ok();
                    None
                }
                Some(t) => match pickio::poll(t, tsc_hz) {
                    Ans::Wait => None,
                    Ans::Gone => {
                        self.ticket = None;
                        None
                    }
                    Ans::Done { status, value } => {
                        Some((status == io_svc::status::OK).then_some(value))
                    }
                },
            },
        }?;
        self.ticket = None;
        if size.is_some_and(|s| s > 0) {
            *self = Self::default();
            return Some(true);
        }
        self.cand += 1;
        None
    }
}

/// Y8960 의 칩 메모리를 잡아 끼운다 (특수 카트리지·기종 내장)
pub fn enable_y8960<'a, O: IoObserver>(t: &BspToken, m: &mut Machine<'a, Msx<'a, O>>) -> Result<(), Need> {
    use msx_core::y8960::{Y8960, Y8960Core};
    let a = hal::uefi::alloc_pages(t, core::mem::size_of::<Y8960Core>(), false).ok_or(Need::Y8960)?;
    let core = hal::place::place(a, Y8960Core::new()).map_err(|_| Need::Y8960)?;
    let b = hal::uefi::alloc_pages(t, core::mem::size_of::<msx_core::opl::Opl>(), false).ok_or(Need::Y8960)?;
    let opl = hal::place::place(b, msx_core::opl::Opl::new(3_579_545, 3_579_545 / 72)).map_err(|_| Need::Y8960)?;
    msx::enable_y8960(m, Y8960 { core, opl });
    Ok(())
}

/// 이 특수 카트리지가 쓸 장치 메모리를 `m.dev` 에 끼운다 (이미 있으면 그대로). 못 하면 그 [`Need`]
pub fn prepare<'a, 'v, O: IoObserver>(
    t: &BspToken,
    m: &mut Machine<'a, Msx<'a, O>>,
    n: usize,
    sp: &SpCart,
    vol: Option<&mut (dyn Vol + 'v)>,
    tsc_hz: u64,
) -> Result<(), Need> {
    // MSX-AUDIO 는 슬롯 `n` 의 카트리지가 받을 자리의 칩 (자리가 다 찼으면 꽂기가 `Limit` 으로 알림)
    let seat = msx::audio_seat_for(&m.dev, n);
    match cartctl::dev_need(sp) {
        Some(Need::Opl) if seat.is_some_and(|k| m.dev.ext.msx_audio[k].opl.is_none()) => {
            let mem = hal::uefi::alloc_pages(t, core::mem::size_of::<msx_core::opl::Opl>(), false)
                .ok_or(Need::Opl)?;
            // mem 은 방금 받은 우리 전용 메모리(크기 충분, 끝까지 살아 있음) — 정렬을 확인하고 한 번만 놓는다 (`main.rs` 의 Y8950 칩과 같은 방식)
            let opl = hal::place::place(mem, msx_core::opl::Opl::new(3_579_545, 3_579_545 / 72))
                .map_err(|_| Need::Opl)?;
            if let Some(k) = seat {
                m.dev.ext.msx_audio[k].opl = Some(opl);
            }
            Ok(())
        }
        Some(Need::Moon)
            if m.dev.ext.moon.moon_rom.len() < 1 << 20 || m.dev.ext.moon.moon_ram.is_none() =>
        {
            let v = vol.ok_or(Need::Moon)?;
            let rom = read_first(t, v, tsc_hz, &MOON_ROMS, msx_core::opl4::RAM_SIZE, 1 << 20)
                .ok_or(Need::Moon)?;
            let ram =
                hal::uefi::alloc_pages(t, msx_core::opl4::RAM_SIZE, false).ok_or(Need::Moon)?;
            m.dev.ext.moon.moon_rom = rom;
            m.dev.ext.moon.moon_ram = Some(ram);
            Ok(())
        }
        Some(Need::Vhd) if m.dev.media.vhd_vols.is_none() => {
            // 가상 하드 볼륨 묶음 (큰 메모리 — 한 번 잡아 두고 카트리지를 빼고 다시 꽂아도 그대로 씀)
            m.dev.media.vhd_vols = Some(crate::vhdboot::make_vols(t).ok_or(Need::Vhd)?);
            Ok(())
        }
        Some(Need::Y8960) if m.dev.ext.y8960.is_none() => {
            // Y8960 의 칩 바깥과 OPL2+ADPCM 칩 (한 번 잡아 두고 카트리지를 빼고 다시 꽂아도 그대로 씀)
            enable_y8960(t, m)
        }
        _ => Ok(()),
    }
}

/// 소리 탭 스위치([`shell::sndsw`])가 쓰는 메모리·롬: 처음 켤 때 한 번 잡고 뒤로는 다시 씀
pub struct SwHost<'s, 'v, 'x, 'a> {
    pub t: &'s BspToken,
    /// MoonSound·Makoto 롬을 읽을 볼륨
    pub vol: Option<&'x mut (dyn Vol + 'v)>,
    pub tsc_hz: u64,
    pub sx: &'s mut Specials<'a>,
    /// 뒤에서 이미 읽어 둔 Makoto 리듬 롬 (빈 것 = 없었음). `None` 이면 여기서 읽는다
    pub makoto_rom: Option<&'static [u8]>,
}

impl<'a, O: IoObserver> shell::sndsw::Host<'a, O> for SwHost<'_, '_, '_, 'a> {
    fn prepare(&mut self, m: &mut Machine<'a, Msx<'a, O>>, d: msx::SndDev) -> bool {
        match d {
            msx::SndDev::Moon => {
                if m.dev.ext.moon.moon_rom.len() < 1 << 20 || m.dev.ext.moon.moon_ram.is_none() {
                    let Some(v) = self.vol.as_deref_mut() else {
                        return false;
                    };
                    let Some(rom) = read_first(
                        self.t,
                        v,
                        self.tsc_hz,
                        &MOON_ROMS,
                        msx_core::opl4::RAM_SIZE,
                        1 << 20,
                    ) else {
                        return false;
                    };
                    let Some(ram) = hal::uefi::alloc_pages(self.t, msx_core::opl4::RAM_SIZE, false)
                    else {
                        return false;
                    };
                    m.dev.ext.moon.moon_rom = rom;
                    m.dev.ext.moon.moon_ram = Some(ram);
                }
                true
            }
            msx::SndDev::MsxAudio => {
                if m.dev.ext.msx_audio[0].opl.is_none() {
                    let Some(mem) = hal::uefi::alloc_pages(
                        self.t,
                        core::mem::size_of::<msx_core::opl::Opl>(),
                        false,
                    ) else {
                        return false;
                    };
                    // [`prepare`] 의 Y8950 칩과 같은 방식 (받은 전용 메모리에 한 번만 놓음)
                    let Ok(opl) =
                        hal::place::place(mem, msx_core::opl::Opl::new(3_579_545, 3_579_545 / 72))
                    else {
                        return false;
                    };
                    m.dev.ext.msx_audio[0].opl = Some(opl);
                }
                true
            }
            msx::SndDev::Makoto => {
                if !m.dev.ext.makoto.present() {
                    let Some(ram) = self
                        .sx
                        .take_makoto_ram()
                        .or_else(|| m.dev.ext.makoto.ram.take())
                        .or_else(|| hal::uefi::alloc_pages(self.t, msx::MAKOTO_RAM_SIZE, false))
                    else {
                        return false;
                    };
                    ram.fill(0);
                    let (t, tsc_hz) = (self.t, self.tsc_hz);
                    let rom: &'static [u8] = self.makoto_rom.unwrap_or_else(|| {
                        self.vol
                            .as_deref_mut()
                            .and_then(|v| read_first(t, v, tsc_hz, &MAKOTO_ROMS, 0x2000, 0x2000))
                            .unwrap_or(&[])
                    });
                    msx::enable_makoto(m, Some(ram), rom);
                }
                true
            }
            _ => true,
        }
    }

    fn fm_towns(&mut self, m: &mut Machine<'a, Msx<'a, O>>, on: bool) {
        if on {
            let d = self.sx.fm_spare.take().or_else(|| {
                let mem = hal::uefi::alloc_pages(
                    self.t,
                    core::mem::size_of::<msx_core::fmtchip::FmtDev>(),
                    false,
                )?;
                // 받은 전용 메모리에 한 번만 놓는다 (부팅의 `boot_dev_video` 와 같음)
                hal::place::place(mem, msx_core::fmtchip::FmtDev::new()).ok()
            });
            msx::enable_fmtown(m, d);
        } else if let Some(d) = msx::disable_fmtown(m) {
            self.sx.fm_spare = Some(d);
        }
    }
}

/// 꽂은 뒤 장치를 마저 켠다 ([`Dev`]): Makoto 샘플 램·리듬 롬(없으면 `ins.no_rhythm`). 못 하면 `false` (카트리지는 빼 둠)
fn finish<'a, 'v, O: IoObserver>(
    t: &BspToken,
    m: &mut Machine<'a, Msx<'a, O>>,
    sx: &mut Specials<'a>,
    n: usize,
    ins: &mut Inserted,
    vol: Option<&mut (dyn Vol + 'v)>,
    tsc_hz: u64,
) -> bool {
    match ins.dev {
        Dev::Makoto => {
            // 이미 다른 슬롯에서 켜져 있으면(같은 종류를 둘 꽂음) 그 샘플 램을 그대로 쓴다 — 9.0.23 makoto_insert 도 칩만 다시 켬(리셋)
            let Some(ram) = sx
                .take_makoto_ram()
                .or_else(|| m.dev.ext.makoto.ram.take())
                .or_else(|| hal::uefi::alloc_pages(t, msx::MAKOTO_RAM_SIZE, false))
            else {
                sx.eject(m, n);
                return false;
            };
            ram.fill(0);
            let rom: &'static [u8] = vol
                .and_then(|v| read_first(t, v, tsc_hz, &MAKOTO_ROMS, 0x2000, 0x2000))
                .unwrap_or(&[]);
            ins.no_rhythm = rom.is_empty();
            msx::enable_makoto(m, Some(ram), rom);
            true
        }
        Dev::V9990 => {
            // 이미 켜져 있으면(같은 종류를 둘 꽂음) 그대로 둠. VRAM·출력 버퍼는 한 덩어리, 화면 그림자는 부르는 쪽(main.rs)이 따로 줌
            if m.dev.video.v9.is_none() {
                let Some(mem) = hal::uefi::alloc_pages(t, msx_core::v9990::MEM_BYTES, false) else {
                    sx.eject(m, n);
                    return false;
                };
                msx::enable_v9990(m, Some(mem));
            }
            true
        }
        Dev::Net | Dev::Vhd | Dev::None => true,
    }
}

/// 특수 카트리지 `sp` 를 슬롯 `n` 에 꽂는다: 장치 메모리 준비 → [`Specials::insert`] → 장치 마무리 (9.0.23 `special_apply`)
#[allow(clippy::too_many_arguments)]
pub fn insert<'a, 'v, O: IoObserver>(
    t: &BspToken,
    m: &mut Machine<'a, Msx<'a, O>>,
    sx: &mut Specials<'a>,
    n: usize,
    sp: &SpCart,
    rom: Option<&[u8]>,
    mut vol: Option<&mut (dyn Vol + 'v)>,
    tsc_hz: u64,
) -> Result<Inserted, InsertError> {
    if cartctl::runtime_ok(sp) {
        prepare(t, m, n, sp, vol.as_deref_mut(), tsc_hz).map_err(InsertError::NeedMem)?;
    }
    let mut ins = sx.insert(m, n, sp, rom)?;
    if !finish(t, m, sx, n, &mut ins, vol, tsc_hz) {
        return Err(InsertError::NeedMem(Need::Opl));
    }
    // Video9000: Gfx9000 과 같은 칩에 영상 고르기 포트 6Fh 를 더함
    if sp.kind == msx_core::spcat::VIDEO9000_KIND
        && let Some(v9) = m.dev.video.v9.as_mut()
    {
        v9.set_video9000(true);
    }
    Ok(ins)
}

/// 다음 디스크 (9.0.23 `disk_next`): 지금 이미지 `cur_path`(`a/b.dsk` 꼴) 의 폴더를 읽어 다음 이미지를 고르고 새 메모리에 읽는다.
/// 묶음(zip 등)이면 안의 첫 디스크를 푼다 (상태 불러오기와 같은 길 `load`). 성공 = (새 경로 길이 — `out` 앞, 이미지).
/// `Err(true)` = 다음 디스크 없음, `Err(false)` = 읽기 실패·너무 큼
pub fn disk_next(
    t: &BspToken,
    v: &mut dyn Vol,
    tsc_hz: u64,
    cur_path: &str,
    out: &mut [u8; io_svc::PATH_MAX],
    load: impl FnOnce(&mut dyn Vol, &mut [u8], &str) -> Option<&'static mut [u8]>,
) -> Result<(usize, &'static mut [u8]), bool> {
    use shell::mediactl::{self, NextDisk};
    let (dir, cur) = mediactl::split_path(cur_path);
    let scr = hal::uefi::alloc_pages(t, io_boot::CH, false).ok_or(false)?;
    let list = hal::uefi::alloc_pages(t, io_boot::CH, false).ok_or(false)?;
    let used = v.list(tsc_hz, dir, list).ok_or(false)?;
    let (nm, size) = match mediactl::next_disk(&list[..used.min(list.len())], cur) {
        NextDisk::Name(nm, size) => (nm, size),
        NextDisk::NoNext | NextDisk::None => return Err(true),
    };
    if !shell::menu::is_zip(nm) && !(shell::menu::is_disk(nm) && shell::menu::disk_file_fits(size)) {
        return Err(false); // 디스크 이미지는 9.0.23 insert_disk_file 처럼 1.44 MB·512 배수
    }
    let n = shell::menu::join_max(dir, nm, out, v.path_max()).ok_or(false)?;
    let p = core::str::from_utf8(&out[..n]).map_err(|_| false)?;
    let buf = load(v, scr, p).ok_or(false)?;
    Ok((n, buf))
}

/// 넣기 실패 알림 글 (9.0.23 `special_apply` 의 toast 들) — `out` 에 쓰고 길이
pub fn fail_text(e: InsertError, sp: &SpCart, n: usize, out: &mut [u8]) -> usize {
    use core::fmt::Write;
    use shell::lang::{S, fill, tr};
    struct W<'b> {
        b: &'b mut [u8],
        n: usize,
    }
    impl core::fmt::Write for W<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for &c in s.as_bytes() {
                if self.n < self.b.len() {
                    self.b[self.n] = c;
                    self.n += 1;
                }
            }
            Ok(())
        }
    }
    let mut w = W { b: out, n: 0 };
    let first = cartctl::rom_candidates(sp).next().unwrap_or("");
    let _ = match e {
        // Limit(실기 한도 — MSX-AUDIO 두 대·MoonSound 등 한 대)도 "같은 카트리지" 글로 알림 (새 글 줄을 더하지 않음)
        InsertError::Same | InsertError::Limit => write!(w, "{}: {}", tr(S::MbSameCart), sp.name),
        InsertError::NeedRom => write!(w, "{}: Machines\\{first}", tr(S::MbLoadError)),
        InsertError::NeedMem(Need::Moon) => write!(
            w,
            "{}: Machines\\{}",
            tr(S::MbLoadError),
            &MOON_ROMS[0][10..]
        ),
        InsertError::NeedMem(Need::Opl | Need::Vhd | Need::Mm | Need::Y8960) => {
            fill(&mut w, tr(S::MbSpNomem), format_args!("{}", sp.name))
        }
        InsertError::NeedMsx2 => fill(&mut w, tr(S::MbSpMsx2), format_args!("{}", sp.name)),
        InsertError::Unsupported(nm) => fill(&mut w, tr(S::MbSpNotRun), format_args!("{nm}")),
        InsertError::NoSlot => fill(&mut w, tr(S::MbSlotNone), format_args!("{}", n + 1)),
        InsertError::NoSpace | InsertError::Rejected => {
            write!(w, "{}: {}", tr(S::MbLoadError), sp.name)
        }
    };
    w.n
}
