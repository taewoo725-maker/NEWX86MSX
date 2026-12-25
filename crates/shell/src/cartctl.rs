// made in Kim.T.W. 수정일 : 2026-12-25
//! 실행 중 카트리지 넣기·빼기 (빠진 기능 M-6, 9.0.23 `fe.c` `cart_insert_file`·`special_apply`·`cart_remove`·`fe_extdev.inc` 의 기계 쪽).
//! 메뉴(파일 고르기·특수 카트리지 목록 `msx_core::spcat`)는 UI 가 그리고, 여기 `pub fn` 들을 부른다. 파일 읽기(롬·zip·DB)는 부르는 쪽 몫:
//! 롬 파일을 읽어 `insert_rom` 에 주거나(zip 이면 `msx_core::zipx::extract` 로 먼저 풀 것), 특수 카트리지는 `insert_special` 에 (롬이 필요한 종류는 `rom_candidates` 의 경로를 읽어) 준다.
//!
//! 영역 여유: 기계를 만들 때 `Spec::arena_bytes(카트리지 바이트 + msx::RUNTIME_CART_SPARE)` 로 잡아 둬야 실행 중에 꽂을 자리가 있다 (`msx::cart_space` 로 확인).
//! 8 슬롯: 슬롯 1·2 를 서브슬롯 넷으로 나누려면 부팅 때 `msx::expand_prof` 로 (`Expand` 설정) — 그러면 `msx::CART_SLOTS` 칸(1-0~1-3 + 2-0~2-3)이 모두 쓰인다.
//!
//! 외부장치(9.0.23 `fe_extdev.inc` 표): MSX-AUDIO(12)·Music Module(25·26)·FS-CA1(46)·Joyrex(14)·Dual PSG(75)·Makoto(76)·MSX-MIDI(66·67)·MoonSound(34) 는
//! 꽂을 때 장치를 켜고 [`Specials::eject`] 가 뺄 때 끈다. 칩 메모리가 필요한 것(Y8950 = [`Need::Opl`], MoonSound 웨이브 롬·램 = [`Need::Moon`])은
//! 부르는 쪽이 `m.dev` 에 먼저 끼워 둔다([`dev_need`] — 없으면 `InsertError::NeedMem`). Makoto 의 샘플 램은 꽂은 뒤 부르는 쪽이 켠다([`Dev::Makoto`]).
//! X86 Multimedia(70)는 장치 메모리([`Need::Mm`])를 부르는 쪽이 먼저 달면 실행 중에 꽂힌다.
//! 그 밖 SFG-01/05(47·48)·Gouda SCSI(45)·디스크 인터페이스 9종(0·1·27~33)·네트워크(59·68)도 여기서.
//!
//! 아직 실행 중에 못 꽂는 종류(`InsertError::Unsupported`): 외장 매퍼 RAM(MAPRAM 5~9)·V9990(58)·
//! Nowind(표에 자리만) — 시작 때 설정(`Cart1Special=` 등)으로 되는 것은 `main.rs` 의 시작 길이 맡는다.
//! Gfx9000(58)은 실행 중에 슬롯에 빈 16 KiB 카트리지를 꽂아 보이게 하고, 장치(V9990 칩)는 껍데기 `extdev` 가 켠다 (빼면 원래대로).
//! V9968 롬팩(71)은 2026-12-20 없앴다 — 본체 VDP 종류는 옵션>화면>VDP 종류 설정(`VdpKind`)이 부팅 때 정한다.

use crate::cartdb::{self, Choice};
use msx_core::cart::Mapper;
use msx_core::machine::Machine;
use msx_core::msx::{self, IoObserver, Msx};
use msx_core::romdb::Dbs;
use msx_core::spcat::{self, SpCart};

/// 넣기 실패 이유
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertError {
    /// 그 슬롯이 없다 (기종에 카트리지 연결부가 없거나 슬롯이 확장되지 않음)
    NoSlot,
    /// 이 판이 아직 못 다루는 매퍼·장치 (이름)
    Unsupported(&'static str),
    /// 이 종류는 롬이 필요하다 (`rom_candidates` 를 읽어 `rom` 으로 줄 것)
    NeedRom,
    /// 영역에 자리가 모자람 (`msx::RUNTIME_CART_SPARE`)
    NoSpace,
    /// 크기·구성이 맞지 않아 꽂지 못함 (9.0.23 `S_LOAD_ERROR`)
    Rejected,
    /// IDE·SCSI 카트리지는 MSX2 이상에만 (9.0.23 8.5.5)
    NeedMsx2,
    /// 장치 메모리를 `m.dev` 에 먼저 끼워 둘 것 ([`dev_need`])
    NeedMem(Need),
    /// 같은 특수 카트리지가 이미 그 슬롯에 있음 (9.0.23 `S_SAME_CART` — 그대로 두고 리셋 안 함)
    Same,
    /// 포트가 고정인 장치를 실기 한도보다 더 꽂으려 함 (2026-11-28: MSX-AUDIO 두 대, MoonSound·X86 Multimedia 한 대, X86 Network 는 유선·무선 각 한 대) — 아무것도 안 바꿈
    Limit,
}

/// 꽂기 전에 부르는 쪽이 `m.dev` 에 끼워 둘 장치 메모리
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// MSX-AUDIO(Y8950) 칩 — 그 카트리지가 받을 자리(`msx::audio_seat_for`)의 `m.dev.ext.msx_audio[k].opl`
    Opl,
    /// X86 Multimedia 의 소리·영상·USB 장치 (`msx::enable_mmedia` — 부팅 때와 같은 껍데기 길로 먼저 단다)
    Mm,
    /// MoonSound 웨이브 롬(`m.dev.ext.moon.moon_rom`, 1 MiB 이상 — `Machines\Shared Roms\MOONSOUND.rom`·`yrw801.rom`)·웨이브 램(`m.dev.ext.moon.moon_ram`)
    Moon,
    /// X86MSX 가상 하드 카트리지(49·73)의 볼륨 묶음(`m.dev.media.vhd_vols`) — 폴더 여섯 개의 FAT·덮개·작업 자리 (`vhdboot::make_vols`)
    Vhd,
    /// HRA! Y8960 카트리지의 칩 메모리(`m.dev.ext.y8960`) — `msx::enable_y8960`
    Y8960,
}

/// 꽂은 뒤 부르는 쪽이 마저 할 장치 일
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dev {
    None,
    /// Makoto(YM2608): 샘플 램 256 KiB + 리듬 롬(있으면)으로 `msx::enable_makoto` (9.0.23 `makoto_insert`)
    Makoto,
    /// 네트워크 카트리지: 호스트(USB 랜)가 있으면 `set_net_host`
    Net,
    /// X86MSX 가상 하드: 설정의 폴더를 마운트 (`vhdboot::mount_all`, 9.0.23 `special_apply` 의 `vhd_mount_all`)
    Vhd,
    /// Gfx9000(V9990): VRAM·출력 버퍼를 잡아 `msx::enable_v9990` (9.0.23 `v9_cart_insert`)
    V9990,
}

/// 슬롯 `n` 이 쓸 수 있는가 (기종 배치에 있음)
pub fn slot_available<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, n: usize) -> bool {
    m.dev.slots.cart_at.get(n).is_some_and(Option::is_some)
}

/// 슬롯 `n` 의 카트리지를 뺀다 (장치 정리 없이 메모리 카트리지만 — 특수 카트리지를 쓰는 껍데기는 [`Specials::eject`]). 있었으면 `true`
pub fn eject<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize) -> bool {
    msx::eject_cart(m, n)
}

/// 롬 파일 내용 `rom`(경로 `path`, zip 안의 롬이면 zip 경로)을 슬롯 `n` 에 꽂는다. 종류는 서명·롬 DB(`dbs`)·사용자 DB(`usr`)로 정하고,
/// `forced` 가 있으면(사용자가 종류를 직접 고름) 그것으로 (DB 는 건너뜀). 판정 결과(DB 에 없으면 `known == false` — UI 가 종류를 물어 `forced` 로 다시 부를 수 있음)를 돌려준다
pub fn insert_rom<O: IoObserver>(
    m: &mut Machine<'_, Msx<'_, O>>,
    n: usize,
    dbs: &Dbs<'_>,
    usr: &[u8],
    path: &str,
    rom: &[u8],
    forced: Option<Mapper>,
) -> Result<Choice, InsertError> {
    if !slot_available(m, n) {
        return Err(InsertError::NoSlot);
    }
    insert_choice(
        m,
        n,
        cartdb::choose(dbs, usr, path, rom, forced.is_some()),
        rom,
        forced,
    )
}

/// 판정한 `ch` 대로 롬을 슬롯 `n` 에 꽂는다 ([`insert_rom`] 의 뒤쪽)
fn insert_choice<O: IoObserver>(
    m: &mut Machine<'_, Msx<'_, O>>,
    n: usize,
    mut ch: Choice,
    rom: &[u8],
    forced: Option<Mapper>,
) -> Result<Choice, InsertError> {
    if let Some(f) = forced {
        ch.mapper = Ok(f);
    }
    let mp = ch.mapper.map_err(InsertError::Unsupported)?;
    if !mp.supported() {
        return Err(InsertError::Unsupported(mp.name()));
    }
    // 같은 슬롯에 이미 있던 카트리지가 영역 끝이면 돌려받으므로 먼저 뺀다 (`insert_cart` 도 하지만 여기서 해야 자리 계산이 맞음)
    msx::eject_cart(m, n);
    if msx::cart_space(m) < msx::cart_bytes(mp, rom.len()) {
        return Err(InsertError::NoSpace);
    }
    if !msx::insert_cart(m, n, rom, mp) {
        return Err(InsertError::Rejected);
    }
    if matches!(mp, Mapper::Plain | Mapper::Mirrored) && ch.start >= 0 {
        msx::cart_set_base(m, n, (ch.start / 0x2000) as u8); // 롬 DB 의 시작 주소
    }
    if mp == Mapper::Ascii8Sram && ch.sram_kb != 0 {
        msx::cart_set_sram(m, n, ch.sram_kb); // 롬 DB 의 SRAM 크기
    }
    Ok(ch)
}

/// 이 종류가 읽어야 하는 롬 후보 경로들 (`Machines\Shared Roms\…` 꼴 — USB 루트 기준, 앞에서부터 찾음). 롬이 필요 없는 종류는 빈 반복자
pub fn rom_candidates(sp: &SpCart) -> impl Iterator<Item = &'static str> {
    sp.files.split('|').filter(|s| !s.is_empty())
}

/// 롬이 필요한 종류인가 (9.0.23 `special_apply`: 후보 파일이 없으면 `S_LOAD_ERROR` + 첫 후보 이름)
pub fn needs_rom(sp: &SpCart) -> bool {
    !sp.files.is_empty()
        && matches!(
            sp.how,
            spcat::SPK_FMPAC
                | spcat::SPK_DOS2
                | spcat::SPK_IDE
                | spcat::SPK_BEER
                | spcat::SPK_CA1
                | spcat::SPK_AUDIOROM
                | spcat::SPK_SFG
                | spcat::SPK_GOUDA
                | spcat::SPK_DISK
                | spcat::SPK_NET
                | spcat::SPK_VHD
                | spcat::SPK_VHD3
                | spcat::SPK_MSXMIDI
        )
}

/// 롬 파일을 찾아 읽어 볼 종류인가: 꼭 필요한 것([`needs_rom`]) + 있으면 쓰는 것(Y8960 의 확장 BASIC 롬)
pub fn reads_rom(sp: &SpCart) -> bool {
    needs_rom(sp) || sp.how == spcat::SPK_Y8960
}

/// 메뉴에서 롬 파일이 있는지 재서 없으면 흐리게 할 종류인가 (9.0.23 `sp_has_rom`: 후보 파일이 있는 종류, X86 Multimedia 는 빼고)
pub fn rom_listed(sp: &SpCart) -> bool {
    !sp.files.is_empty() && !matches!(sp.how, spcat::SPK_MMEDIA | spcat::SPK_Y8960)
}

/// 9.0.23 `sp_missing_toast` 의 자세한 글: 후보 둘까지 `Machines\a  /  Machines\b` — `out` 에 쓰고 길이
pub fn missing_detail(sp: &SpCart, out: &mut [u8]) -> usize {
    let mut n = 0usize;
    let mut put = |s: &str, n: &mut usize| {
        for &c in s.as_bytes() {
            if *n < out.len() {
                out[*n] = c;
                *n += 1;
            }
        }
    };
    for (i, c) in rom_candidates(sp).take(2).enumerate() {
        if i > 0 {
            put("  /  ", &mut n);
        }
        put("Machines\\", &mut n);
        put(c, &mut n);
    }
    n
}

/// 꽂기 전에 `m.dev` 에 있어야 하는 장치 메모리 (없으면 `None`)
pub fn dev_need(sp: &SpCart) -> Option<Need> {
    match sp.how {
        spcat::SPK_AUDIO | spcat::SPK_AUDIOROM | spcat::SPK_CA1 => Some(Need::Opl),
        spcat::SPK_MOON => Some(Need::Moon),
        spcat::SPK_VHD | spcat::SPK_VHD3 => Some(Need::Vhd),
        spcat::SPK_MMEDIA => Some(Need::Mm),
        spcat::SPK_Y8960 => Some(Need::Y8960),
        _ => None,
    }
}

/// 이 판이 실행 중에 꽂을 수 있는 종류인가 (아니면 메뉴에서 고를 때 알림 — [`InsertError::Unsupported`])
pub fn runtime_ok(sp: &SpCart) -> bool {
    sp.kind >= 0
        && !matches!(
            sp.how,
            spcat::SPK_MAPRAM | spcat::SPK_NOT_YET
        )
}

/// 이 메모리 길이가 [`Need`] 를 채우는가 (슬롯 `n` 에 꽂을 때 — MSX-AUDIO 는 그 카트리지가 받을 자리의 칩)
fn has_mem<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, n: usize, need: Need) -> bool {
    match need {
        Need::Opl => {
            msx::audio_seat_for(&m.dev, n).is_some_and(|k| m.dev.ext.msx_audio[k].opl.is_some())
        }
        Need::Moon => m.dev.ext.moon.moon_rom.len() >= 1 << 20 && m.dev.ext.moon.moon_ram.is_some(),
        Need::Vhd => m.dev.media.vhd_vols.is_some(),
        Need::Mm => m.dev.ext.mm.mvs.is_some(),
        Need::Y8960 => m.dev.ext.y8960.is_some(),
    }
}

/// 실기 한도(포트가 고정)를 넘는가: MSX-AUDIO 자리가 다 찼다, MoonSound 가 이미 켜져 있다 (슬롯 `n` 의 옛것은 빠지므로 셈에서 뺌).
/// 네트워크(유선 59·무선 68)는 종류마다 한 대 — 같은 종류가 다른 슬롯에 있으면 [`x86_in_other_slot`] 이 [`Specials::insert`] 맨 앞에서 막으므로 여기서는 안 봄
fn over_limit<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, n: usize, sp: &SpCart) -> bool {
    match sp.how {
        spcat::SPK_MOON => msx::moonsound_busy(&m.dev, n),
        spcat::SPK_MMEDIA => msx::one_only_busy(&m.dev, n, Mapper::Mmedia),
        spcat::SPK_Y8960 => msx::one_only_busy(&m.dev, n, Mapper::Y8960),
        _ => dev_need(sp) == Some(Need::Opl) && msx::audio_seat_for(&m.dev, n).is_none(),
    }
}

/// 9.0.23 8.5.5: IDE·SCSI 카트리지는 MSX1(V9938 없음)에 못 꽂음 (X86MSX VHD 는 됨)
fn needs_msx2<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, sp: &SpCart) -> bool {
    !m.dev.video.vdp.v9938
        && matches!(
            sp.how,
            spcat::SPK_IDE
                | spcat::SPK_BEER
                | spcat::SPK_GIDE
                | spcat::SPK_GOUDA
                | spcat::SPK_MEGASCSI
                | spcat::SPK_WAVESCSI
        )
}

const FF16: [u8; 16384] = [0xFF; 16384];

/// X86 MIDI(67)의 롬 = 파일 `Shared Roms\X86-MIDI.rom` (에뮬 안에는 넣지 않음, 마스터님 2026-12-14). 4000h 에 보이는 16 KiB 로 맞추고(모자라면 FFh),
/// C-BIOS 기종이면 "AB" 머리를 지운다 (9.0.23 `x86_rom_mute_for_cbios`)
pub fn x86_midi_rom(file: &[u8], cbios: bool) -> [u8; 16384] {
    let mut r = [0xFFu8; 16384];
    let n = file.len().min(r.len());
    r[..n].copy_from_slice(&file[..n]);
    if cbios {
        r[0] = 0xFF;
        r[1] = 0xFF;
    }
    r
}

/// 꽂기가 끝난 뒤 껍데기가 마무리할 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inserted {
    pub mapper: Mapper,
    /// 꽂은 카트리지의 영속 데이터(SRAM·플래시)를 `SRAM\` 에서 불러와야 하는가 (9.0.23 `sram_load(n)` — FM-PAC·PAC·Ese-RAM·MFR·Ese-SCC·FS-CA1·플래시·HBI-55)
    pub load_sram: bool,
    /// 껍데기가 마저 켤 장치
    pub dev: Dev,
    /// Makoto 를 켰는데 리듬 롬(`ym2608_adpcm_rom.bin`·`.rom`)이 없었음 — 실행 중 꽂기면 알림 (9.0.23 `makoto_load_rom`, 시작 때는 조용히)
    pub no_rhythm: bool,
}

/// 특수 카트리지 `sp`(표의 한 줄)를 슬롯 `n` 에 꽂는다 (9.0.23 `special_apply` + `fe_extdev.inc` 의 `*_insert`). 롬이 필요한 종류(`needs_rom`)는 `rom` 에 읽은 내용을 줄 것.
/// 칩 메모리가 필요한 종류([`dev_need`])는 그 메모리가 `m.dev` 에 있어야 한다. 같은 슬롯의 옛 카트리지는 뺀다 (장치 정리는 [`Specials::insert`] 가 먼저 함).
pub fn insert_special<'a, O: IoObserver>(
    m: &mut Machine<'a, Msx<'a, O>>,
    n: usize,
    sp: &SpCart,
    rom: Option<&[u8]>,
) -> Result<Inserted, InsertError> {
    if !slot_available(m, n) {
        return Err(InsertError::NoSlot);
    }
    if needs_msx2(m, sp) {
        return Err(InsertError::NeedMsx2);
    }
    if over_limit(m, n, sp) {
        return Err(InsertError::Limit);
    }
    if let Some(need) = dev_need(sp)
        && !has_mem(m, n, need)
    {
        return Err(InsertError::NeedMem(need));
    }
    let kb = sp.arg.max(0) as usize;
    // 만들 매퍼·내용 (C 와 같은 채움: SCC·SCC-I·Ese·MegaRAM·MFR·플래시 = FFh/0, RAM = 0)
    enum Fill<'r> {
        Slice(&'r [u8]),
        Byte(u8, usize),
        /// Y8960: 카트리지 SRAM 256 KiB, 앞 128 KiB 에 확장 BASIC 롬(없으면 빈 채)
        Y8960(&'r [u8]),
    }
    let need_rom = || rom.ok_or(InsertError::NeedRom);
    let mut gouda_buf;
    let (mapper, fill, load_sram) = match sp.how {
        spcat::SPK_SCC => (Mapper::KonamiScc, Fill::Byte(0xFF, 131072), false),
        spcat::SPK_SCCI => (Mapper::SccPlus, Fill::Byte(0, 131072), false),
        spcat::SPK_FMPAC => (Mapper::FmPac, Fill::Slice(need_rom()?), true),
        spcat::SPK_PAC => (Mapper::Pac, Fill::Slice(&FF16), true),
        spcat::SPK_DOS2 => (Mapper::Dos2, Fill::Slice(need_rom()?), false),
        spcat::SPK_IDE => (Mapper::Sunrise, Fill::Slice(need_rom()?), false),
        spcat::SPK_BEER => (Mapper::BeerIde, Fill::Slice(need_rom()?), false),
        spcat::SPK_GIDE => (Mapper::Gide, Fill::Byte(0xFF, 16384), false),
        spcat::SPK_CA1 => {
            let r = need_rom()?;
            if r.len() != 131072 {
                return Err(InsertError::Rejected); // 9.0.23 ca1_insert: 128 KiB 만
            }
            (Mapper::FsCa1, Fill::Slice(r), true)
        }
        spcat::SPK_ESESCC => (Mapper::EseScc, Fill::Byte(0xFF, kb * 1024), true),
        spcat::SPK_MEGASCSI => (Mapper::MegaScsi, Fill::Byte(0xFF, kb * 1024), true),
        spcat::SPK_WAVESCSI => (Mapper::WaveScsi, Fill::Byte(0xFF, kb * 1024), true),
        spcat::SPK_ESERAM => (Mapper::EseRam, Fill::Byte(0xFF, kb * 1024), true),
        spcat::SPK_RAM => (Mapper::Ram, Fill::Byte(0, kb * 1024), false),
        spcat::SPK_MEGARAM => (Mapper::MegaRam, Fill::Byte(0xFF, kb * 1024), false),
        spcat::SPK_MFR => (Mapper::MfrScc, Fill::Byte(0xFF, 512 * 1024), true),
        spcat::SPK_MFRP => (Mapper::MfrSccP, Fill::Byte(0xFF, 1024 * 1024), true),
        spcat::SPK_FLASH => {
            let mp = Mapper::from_number(sp.arg as u32).ok_or(InsertError::Rejected)?;
            (
                mp,
                Fill::Byte(0xFF, msx_core::cart::buffer_size(mp, 0)),
                true,
            )
        }
        spcat::SPK_HBI55 => (Mapper::Hbi55, Fill::Slice(&FF16), true),
        spcat::SPK_RS232 => (Mapper::Rs232, Fill::Slice(&FF16), false),
        // ---- 외부장치 (9.0.23 fe_extdev.inc): 롬 없는 것은 FFh 16 KiB 일반 롬으로 슬롯만 채움
        // 9.0.23 msxmidi_insert: X86 MIDI(67)는 부팅 때 화면에 글을 찍는 롬이 보임 (외장 MSX-MIDI Interface(66)는 빈 창). C-BIOS 용 "AB" 지우기는 `Specials::insert`
        spcat::SPK_MSXMIDI if sp.kind == 67 => (Mapper::Plain, Fill::Slice(need_rom()?), false),
        spcat::SPK_AUDIO
        | spcat::SPK_V9990
        | spcat::SPK_JOYREX
        | spcat::SPK_DUALPSG
        | spcat::SPK_MAKOTO
        | spcat::SPK_MSXMIDI
        | spcat::SPK_MOON => (Mapper::Plain, Fill::Slice(&FF16), false),
        spcat::SPK_AUDIOROM | spcat::SPK_DISK => (Mapper::Plain, Fill::Slice(need_rom()?), false),
        spcat::SPK_SFG => {
            let r = need_rom()?;
            if r.len() != 16384 && r.len() != 32768 {
                return Err(InsertError::Rejected); // 9.0.23: SFG 롬은 16·32 KiB 만
            }
            (Mapper::Sfg, Fill::Slice(r), false)
        }
        spcat::SPK_GOUDA => {
            let r = need_rom()?;
            if r.len() != 16384 {
                return Err(InsertError::Rejected); // 9.0.23 SPK_GOUDA: 16 KiB 만
            }
            gouda_buf = FF16;
            gouda_buf.copy_from_slice(r);
            crate::scsihd::patch_novaxis(&mut gouda_buf); // Novaxis BIOS 고침 (blueMSX 와 같은 두 곳)
            (Mapper::Gouda, Fill::Slice(&gouda_buf), false)
        }
        spcat::SPK_NET => (Mapper::Net, Fill::Slice(net_rom_of(need_rom()?)), false),
        // 롬 = 파일(`Shared Roms\X86-Multimedia.rom`) 또는 부르는 쪽의 내장 16 KiB
        spcat::SPK_MMEDIA => (Mapper::Mmedia, Fill::Slice(need_rom()?), false),
        // 9.0.23 special_apply SPK_VHD·SPK_VHD3: Nextor 롬에 X86MSX 드라이버 뱅크를 붙인 것(`msx_core::vhd::build_rom`, 부르는 쪽이 만들어 줌)을 `Mapper::Vhd` 로
        spcat::SPK_VHD | spcat::SPK_VHD3 => (Mapper::Vhd, Fill::Slice(need_rom()?), false),
        spcat::SPK_Y8960 => (Mapper::Y8960, Fill::Y8960(rom.unwrap_or(&[])), false),
        spcat::SPK_NOT_YET => return Err(InsertError::Unsupported("not yet in X86MSX")),
        _ => return Err(InsertError::Unsupported(sp.name)),
    };
    let size = match &fill {
        Fill::Slice(s) => s.len(),
        Fill::Byte(_, k) => *k,
        Fill::Y8960(_) => msx_core::y8960::SRAM_SIZE,
    };
    if !mapper.supported() {
        return Err(InsertError::Unsupported(mapper.name()));
    }
    msx::eject_cart(m, n);
    if msx::cart_space(m) < msx::cart_bytes(mapper, size) {
        return Err(InsertError::NoSpace);
    }
    let ok = match fill {
        Fill::Slice(s) if sp.how == spcat::SPK_DISK => msx::insert_disk_interface(m, n, s, sp.arg),
        Fill::Slice(s) => msx::insert_cart(m, n, s, mapper),
        Fill::Byte(b, k) => msx::insert_cart_fill(m, n, b, k, mapper),
        Fill::Y8960(bios) => msx::insert_y8960(m, n, bios),
    };
    if !ok {
        return Err(InsertError::Rejected);
    }
    // 장치 켜기 (9.0.23 audio_insert·audiorom_insert·ca1_insert·joyrex_insert·dualpsg_insert·msxmidi_insert·moon_insert)
    let mut dev = Dev::None;
    match sp.how {
        // MSX-AUDIO: 그 카트리지의 자리(첫째 = C0h·C1h, 둘째 = C2h·C3h, FS-CA1 은 7FFFh 가 고름)에 칩을 잇는다 — 뽑으면 `eject_cart` 가 자리를 끔
        spcat::SPK_AUDIO | spcat::SPK_CA1 => {
            msx::attach_audio(m, n, false);
        }
        spcat::SPK_AUDIOROM => {
            msx::cart_set_base(m, n, 2); // NMS-1205·HX-MU900: 롬은 4000h 부터 (blueMSX DB 와 같음)
            msx::attach_audio(m, n, sp.kind == 25); // Philips NMS-1205 = MIDI IN/OUT (MC6850), FS-CA1·HX-MU900 은 MIDI 없음
        }
        // 9.0.23 joyrex_insert·dualpsg_insert: 꽂을 때마다 칩을 켜서 리셋 (같은 것이 다른 슬롯에 있어도 — 마지막에 꽂은 슬롯은 [`Specials`] 가 기억)
        spcat::SPK_JOYREX => msx::enable_joyrex(m, true),
        spcat::SPK_DUALPSG => msx::enable_dual_psg(m, true),
        spcat::SPK_MSXMIDI => {
            msx::set_midi(m, true);
            m.dev.io.midi.pack = true;
        }
        // MoonSound: 그 카트리지에 칩을 잇는다 (뽑으면 `eject_cart` 가 끔 — 34 는 위 `over_limit` 이 한 대로 막음)
        spcat::SPK_MOON => {
            msx::attach_moonsound(m, n);
        }
        spcat::SPK_MAKOTO => dev = Dev::Makoto,
        spcat::SPK_V9990 => dev = Dev::V9990,
        spcat::SPK_NET => dev = Dev::Net,
        spcat::SPK_VHD | spcat::SPK_VHD3 => {
            m.dev.media.vhd.v3 = sp.how == spcat::SPK_VHD3; // 2.x 판과 3.0 판은 드라이버가 다름 (하이퍼콜 규격)
            dev = Dev::Vhd;
        }
        _ => {}
    }
    Ok(Inserted {
        mapper,
        load_sram,
        dev,
        no_rhythm: false,
    })
}

/// 9.0.23 `free_cart_slot`(3.9.3): 자동으로 꽂을 빈 카트리지 슬롯 — 기종의 마지막 슬롯부터 거꾸로 첫 빈 슬롯(슬롯이 둘이면 슬롯 2, 거기 뭐가 있으면 그 앞). 없으면 `None`
pub fn free_cart_slot<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>) -> Option<usize> {
    (0..msx::CART_SLOTS)
        .rev()
        .find(|&k| slot_available(m, k) && m.dev.slots.carts[k].is_none())
}

/// 9.0.23 `x86_cart_in_other_slot`(8.0.187): X86MSX 묶음(`SPG_X86`) 카트리지는 한 종류가 한 슬롯에만 — 다른 슬롯에 같은 종류가 꽂혀 있으면 `true`
/// (메뉴의 그 줄은 흐리게, 꽂기는 거절). `kinds[i]` = 슬롯 i 에 꽂힌 특수 카트리지 종류(없으면 −1, [`Specials::present_kinds`])
pub fn x86_in_other_slot(kinds: &[i16], slot: usize, kind: i32) -> bool {
    // 합친 네트워크 카트리지(2026-12-20): 59 와 68 은 같은 카트리지라 서로 다른 슬롯에 있어도 "같은 종류"
    let net = |k: i32| k == NET_WIRED || k == NET_WIFI;
    spcat::by_kind(kind).is_some_and(|sd| sd.group == spcat::SPG_X86 || net(kind))
        && kinds.iter().enumerate().any(|(n, &k)| {
            let k = i32::from(k);
            n != slot && (k == kind || (net(kind) && net(k)))
        })
}

/// 유선 X86Ethernet 의 종류 번호 (설정 값 159)
pub const NET_WIRED: i32 = 59;

/// 네트워크 카트리지 롬 16 KiB (소스 `rust/tools/net/unapi/unapi.asm` = 9.0.23 UNAPI 롬 + F2 글자 화면 설정)
pub static NET_ROM: &[u8] = include_bytes!("../data/x86net_rom.bin");

/// USB 의 롬 파일이 **예전 내장 롬 그대로**면(9.0.23 `unapi.rom` 을 복사해 둔 것) 새 내장 롬을 쓴다 — 그대로 두면 F2 글자 설정이 안 나옴. 다른 롬은 그대로
pub fn net_rom_of(file: &[u8]) -> &[u8] {
    const OLD_FNV: u64 = 0x29e3_f833_7820_c57c;
    let old = file.len() == 16384
        && file.iter().fold(0xCBF2_9CE4_8422_2325u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3)
        }) == OLD_FNV;
    if old { NET_ROM } else { file }
}
/// 무선 x86wifi 의 종류 번호 (설정 값 168)
pub const NET_WIFI: i32 = 68;

/// 시작 때 선 네트워크 드라이버 (유선·무선은 함께 돌 수 있음 — 마스터님 2026-12-08)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetDrv {
    /// 유선 (USB 랜·PCI 랜)
    pub wired: bool,
    /// 무선랜
    pub wifi: bool,
}

pub use msx_core::netboot::NetBootMode;

/// 합친 네트워크 카트리지("X86 네트워크")의 동작 — 칩 있음·스위치만으로 정함 (설계 3-2, 순수 함수는 `msx_core::netboot::net_boot_mode`)
pub fn net_boot_mode(drv: NetDrv, wired_on: bool, wifi_on: bool) -> NetBootMode {
    msx_core::netboot::net_boot_mode(drv.wired, drv.wifi, wired_on, wifi_on)
}

/// 합친 네트워크 카트리지("X86 네트워크")가 꽂힌 슬롯 — 종류 59·68 어느 쪽이든 같은 카트리지이고, 둘이 있으면 먼저 나온 슬롯 하나
pub fn net_cart_slot(kinds: &[i16]) -> Option<usize> {
    kinds
        .iter()
        .position(|&x| i32::from(x) == NET_WIRED || i32::from(x) == NET_WIFI)
}

/// 켜질 네트워크 카트리지의 슬롯 (2026-12-20 합침): 카트리지 하나가 **칩 있음·스위치**로 정해지는 동작([`net_boot_mode`])이 `Wired`·`WifiGuide` 일 때만 켜진다.
/// 스위치는 사용자가 켠 것(`wired_on`·`wifi_on` — 유선 창 맨 위 줄·무선 창 F2, 설정 `NetWiredOn`·`NetWifiOn`).
/// 인터넷이 어느 랜카드로 나가는지는 카트리지와 상관없이 IO 코어가 정한다 (유선 먼저 — `net::use_wifi`).
/// `kinds[i]` = 슬롯 i 에 꽂힌 특수 카트리지 종류 ([`Specials::present_kinds`])
pub fn net_on_slot(kinds: &[i16], drv: NetDrv, wired_on: bool, wifi_on: bool) -> Option<usize> {
    match net_boot_mode(drv, wired_on, wifi_on) {
        NetBootMode::Wired | NetBootMode::WifiGuide => net_cart_slot(kinds),
        NetBootMode::OfflineGuide | NetBootMode::Off => None,
    }
}

/// 슬롯에 보일 네트워크 카트리지: 켜질 것([`net_on_slot`])이 없어도 `OfflineGuide`(무선 칩만 있고 꺼짐)면 롬이 부팅 안내 화면을 그린다
/// (마스터님 2026-12-08). `Off`(칩이 둘 다 없음 등)는 숨김 (설계 결정 5). 돌려줌 = (슬롯, 꺼진 무선 안내인가)
pub fn net_shown_slot(kinds: &[i16], drv: NetDrv, wired_on: bool, wifi_on: bool) -> (Option<usize>, bool) {
    match net_boot_mode(drv, wired_on, wifi_on) {
        NetBootMode::Wired | NetBootMode::WifiGuide => (net_cart_slot(kinds), false),
        NetBootMode::OfflineGuide => {
            let s = net_cart_slot(kinds);
            (s, s.is_some())
        }
        NetBootMode::Off => (None, false),
    }
}

/// 켜짐 규칙대로 기계의 네트워크 카트리지를 맞춘다 (이미 맞으면 아무 일 없음 — 프레임마다 불러도 됨). 꽂고 빼고 상태를 불러온 뒤에도 이것으로 다시 정한다.
/// 켜진 것이 바뀌면 `true`
pub fn net_resolve<'a, O: IoObserver>(
    m: &mut Machine<'a, Msx<'a, O>>,
    kinds: &[i16],
    drv: NetDrv,
    wired_on: bool,
    wifi_on: bool,
) -> bool {
    let has_net = m
        .dev
        .slots
        .carts
        .iter()
        .flatten()
        .any(|c| c.mapper == Mapper::Net);
    if !has_net {
        m.dev.set_net_offline(None);
        return false;
    }
    let (want, offline) = net_shown_slot(kinds, drv, wired_on, wifi_on);
    m.dev.set_net_offline(offline.then_some(wifi_on));
    let cur = msx::net_on_slot(&m.dev);
    if want == cur && msx::net_applied(&m.dev) {
        return false;
    }
    msx::net_select(m, want);
    want != cur
}

/// 슬롯마다 꽂은 특수 카트리지 (9.0.23 `cart_special[n]`) — 뺄 때 그 장치를 끄는 데 쓴다 (`fe_extdev.inc` `ext_eject_all`).
/// 기계를 만든 바로 뒤에 [`Specials::new`] 로 만들어 기종 내장 장치(Y8950·MoonSound·MSX-MIDI)를 기억해 둔다 (그것은 빼도 끄지 않음).
#[derive(Debug)]
pub struct Specials<'a> {
    kind: [i16; msx::CART_SLOTS],
    builtin_midi: bool,
    /// 기종이 C-BIOS 인가 (9.0.23 `x86_rom_mute_for_cbios`: X86 MIDI 롬의 "AB" 머리를 지움 — [`x86_midi_rom`])
    cbios: bool,
    /// 뺀 Makoto 의 샘플 램 (다시 꽂을 때 씀 — 펌웨어 메모리는 돌려주지 않으므로)
    mk_spare: Option<&'a mut [u8]>,
    /// 뗀 FM Towns 장치 메모리 (소리 탭에서 다시 켤 때 씀)
    pub fm_spare: Option<&'a mut msx_core::fmtchip::FmtDev>,
    /// 같은 종류(Joyrex·Dual PSG·Makoto·MSX-MIDI)를 마지막에 꽂은 슬롯 (9.0.23 `sp_joyrex_slot`·`sp_dualpsg_slot`·`sp_makoto_slot`·`sp_msxmidi_slot`, −1 = 없음) —
    /// 뺄 때 그 슬롯일 때만 장치를 끈다 ([`last_group`] 순서)
    last: [i8; 4],
    /// 슬롯마다 파일에서 꽂은 롬의 SHA-1 (게임 DB 를 찾는 열쇠, `crate::gamedb`)
    game: [Option<msx_core::romdb::Hex>; msx::CART_SLOTS],
}

/// "마지막에 꽂은 슬롯"을 기억하는 종류의 번호 (Joyrex 14 → 0, Dual PSG 75 → 1, Makoto 76 → 2, MSX-MIDI 66·X86 MIDI 67 → 3)
fn last_group(kind: i32) -> Option<usize> {
    match kind {
        14 => Some(0),
        75 => Some(1),
        76 => Some(2),
        66 | 67 => Some(3),
        _ => None,
    }
}

impl<'a> Specials<'a> {
    pub fn new<O: IoObserver>(m: &Machine<'a, Msx<'a, O>>) -> Self {
        // 기종 내장 MSX-AUDIO·MoonSound 는 슬롯 없는 자리라 카트리지를 빼도 그대로 (`eject_cart` 는 그 카트리지의 자리만 끔)
        Self {
            kind: [-1; msx::CART_SLOTS],
            builtin_midi: m.dev.io.midi.on,
            cbios: false,
            mk_spare: None,
            fm_spare: None,
            last: [-1; 4],
            game: [None; msx::CART_SLOTS],
        }
    }

    /// 슬롯 `n` 에 파일에서 꽂은 롬의 SHA-1
    pub fn game(&self, n: usize) -> Option<msx_core::romdb::Hex> {
        self.game.get(n).copied().flatten()
    }

    /// 기종 이름·id 에 "C-BIOS" 가 들었으면 켠다 (9.0.23 `strstr_ci(machine_name, "C-BIOS")`) — X86 MIDI 롬을 꽂을 때 "AB" 머리를 지운다
    pub fn set_cbios(&mut self, on: bool) {
        self.cbios = on;
    }

    /// 슬롯 `n` 의 특수 카트리지 종류 (`spcat` kind, 없으면 `None`)
    pub fn kind(&self, n: usize) -> Option<i32> {
        self.kind.get(n).copied().filter(|&k| k >= 0).map(i32::from)
    }

    /// 슬롯마다 꽂혀 있는 특수 카트리지 종류 (카트리지가 빠진 칸·특수 카트리지가 아닌 칸은 −1) — [`x86_in_other_slot`] 에 줄 것
    pub fn present_kinds<O: IoObserver>(
        &self,
        m: &Machine<'a, Msx<'a, O>>,
    ) -> [i16; msx::CART_SLOTS] {
        core::array::from_fn(|n| {
            if m.dev.slots.carts[n].is_some() {
                self.kind[n]
            } else {
                -1
            }
        })
    }

    /// 시작 때 껍데기가 따로 꽂은 X86MSX 가상 하드 카트리지의 종류를 **꽂힌 슬롯마다** 적어 둔다 (뒤쪽 슬롯도).
    /// 안 적으면 기종 기록이 그 칸을 빈 칸으로 써서, 다음에 켤 때 폴더만 남고 카트리지가 사라진다
    pub fn note_vhd_carts<O: IoObserver>(&mut self, m: &Machine<'a, Msx<'a, O>>) {
        let kind = if m.dev.media.vhd.v3 {
            crate::settings::VHD3_KIND
        } else {
            crate::settings::VHD2_KIND
        };
        for (n, c) in m.dev.slots.carts.iter().enumerate() {
            let vhd = c.as_ref().is_some_and(|c| c.mapper == Mapper::Vhd);
            if vhd && self.kind(n).is_none() {
                self.set(n, Some(kind));
            }
        }
    }

    /// 가상 하드 폴더를 받을 카트리지(X86MSX VHD 또는 IDE (Sunrise))가 꽂혀 있는가. 없으면 폴더는 마운트된 것이 아니다
    pub fn hard_cart_in<O: IoObserver>(&self, m: &Machine<'a, Msx<'a, O>>) -> bool {
        m.dev.vhd_on()
            || (0..msx::CART_SLOTS).any(|n| {
                self.kind(n) == Some(crate::settings::SUNRISE_KIND) && m.dev.slots.carts[n].is_some()
            })
    }

    /// 시작 때 껍데기가 따로 꽂은 특수 카트리지를 적어 둔다 (Music Module 등)
    pub fn set(&mut self, n: usize, kind: Option<i32>) {
        if let Some(k) = self.kind.get_mut(n) {
            *k = kind.map_or(-1, |v| v as i16);
        }
        if let Some(g) = kind.and_then(last_group) {
            self.last[g] = n as i8; // 9.0.23 *_insert: sp_*_slot = n
        }
    }

    /// 뺀 Makoto 샘플 램 (있으면 다시 씀)
    pub fn take_makoto_ram(&mut self) -> Option<&'a mut [u8]> {
        self.mk_spare.take()
    }

    /// 슬롯 `n` 의 카트리지를 뺀다: 그 슬롯의 특수 카트리지 장치를 먼저 끈다 (9.0.23 `cart_remove` → `ext_eject_all` → `msx_eject_cart`). 있었으면 `true`
    pub fn eject<O: IoObserver>(&mut self, m: &mut Machine<'a, Msx<'a, O>>, n: usize) -> bool {
        let k = self.kind(n).unwrap_or(-1);
        // MSX-AUDIO(12·25·26·46): 칩·MIDI UART 는 그 카트리지 자리라 아래 `eject_cart` 가 함께 끔 (기종 내장 자리는 그대로 — 9.0.23 audio_eject)
        // Joyrex·Dual MSX PSG·Makoto·MSX-MIDI 는 9.0.23 처럼(fe_extdev.inc 51-106, 마스터님 결정 2026-11-28 2-6): 꽂을 때마다 장치를 켜서 리셋하고 그 슬롯을
        // 기억하며, 뺄 때는 **마지막에 꽂은 슬롯일 때만** 끈다 (같은 종류를 두 슬롯에 꽂은 뒤 먼저 꽂은 것을 빼도 안 끄고, 마지막에 꽂은 것을 빼면 다른 슬롯에 남아도 끔).
        // 칩은 이 판에서 본체 자리 하나라(마스터님 결정: 같은 것을 둘 꽂아도 칩 하나) 끄는 규칙만 9.0.23 과 같다
        let g = last_group(k);
        let is_last = g.is_some_and(|g| self.last[g] == n as i8);
        if is_last {
            match k {
                14 => msx::enable_joyrex(m, false),
                75 => msx::enable_dual_psg(m, false),
                76 => {
                    if let Some(r) = m.dev.ext.makoto.ram.take() {
                        self.mk_spare = Some(r);
                    }
                    msx::enable_makoto(m, None, &[]);
                }
                _ => {
                    m.dev.io.midi.pack = false;
                    msx::set_midi(m, self.builtin_midi)
                } // msxmidi_eject: 기종 설정으로 돌아감 (9.0.23 은 다음 프레임에 prof.midi 를 다시 정함)
            }
            if let Some(g) = g {
                self.last[g] = -1;
            }
        }
        if k == 58 || k == i32::from(spcat::VIDEO9000_KIND) {
            msx::enable_v9990(m, None); // Gfx9000·Video9000 빼기: 칩을 끄고 포트 60h~6Fh 를 I/O 사슬에서 뺌
        }
        self.set(n, None);
        if let Some(g) = self.game.get_mut(n) {
            *g = None;
        }
        msx::eject_cart(m, n)
    }

    /// 합친 네트워크 카트리지는 한 슬롯뿐 (2026-12-20): 네트워크 카트리지(`Mapper::Net`)가 둘 이상이면 첫 번째만 두고 뒤의 것을 뺀다.
    /// 옛 상태 파일·옛 설정이 두 슬롯에 꽂았던 것을 불러왔을 때를 위한 정리. 뺀 개수. 프레임마다 불러도 되게 슬롯 몇 칸만 본다
    pub fn net_dedupe<O: IoObserver>(&mut self, m: &mut Machine<'a, Msx<'a, O>>) -> usize {
        let is_net = |m: &Machine<'a, Msx<'a, O>>, s: usize| {
            m.dev.slots.carts[s].as_ref().is_some_and(|c| c.mapper == Mapper::Net)
        };
        let Some(first) = (0..msx::CART_SLOTS).find(|&s| is_net(m, s)) else {
            return 0;
        };
        let mut n = 0;
        for s in first + 1..msx::CART_SLOTS {
            if is_net(m, s) && self.eject(m, s) {
                n += 1;
            }
        }
        n
    }

    /// 특수 카트리지를 꽂는다 (9.0.23 `special_apply`): 같은 것이 이미 있으면 [`InsertError::Same`], 아니면 옛 카트리지를 빼고(장치 정리 포함) [`insert_special`]
    pub fn insert<O: IoObserver>(
        &mut self,
        m: &mut Machine<'a, Msx<'a, O>>,
        n: usize,
        sp: &SpCart,
        rom: Option<&[u8]>,
    ) -> Result<Inserted, InsertError> {
        if !slot_available(m, n) {
            return Err(InsertError::NoSlot);
        }
        if x86_in_other_slot(&self.present_kinds(m), n, i32::from(sp.kind)) {
            return Err(InsertError::Limit); // 9.0.23 insert_special: 다른 슬롯에 같은 X86MSX 묶음 카트리지가 있으면 꽂지 않음 (special_apply 앞)
        }
        if needs_msx2(m, sp) {
            return Err(InsertError::NeedMsx2); // 9.0.23 special_apply 8.5.5: 같은 카트리지 검사·옛 카트리지 빼기보다 앞 — 거절해도 슬롯은 그대로
        }
        if self.kind(n) == Some(i32::from(sp.kind)) && m.dev.slots.carts[n].is_some() {
            return Err(InsertError::Same);
        }
        if !runtime_ok(sp) {
            return Err(InsertError::Unsupported(sp.name));
        }
        if needs_rom(sp) && rom.is_none() {
            return Err(InsertError::NeedRom);
        }
        if over_limit(m, n, sp) {
            return Err(InsertError::Limit);
        }
        if let Some(need) = dev_need(sp)
            && !has_mem(m, n, need)
        {
            return Err(InsertError::NeedMem(need));
        }
        if m.dev.slots.carts[n].is_some() {
            self.eject(m, n);
        }
        if matches!(sp.how, spcat::SPK_VHD | spcat::SPK_VHD3) {
            // 9.0.23 special_apply: 2.x 판과 3.0 판은 하나만 — 다른 슬롯의 가상 하드 카트리지는 뺀다
            for k in 0..msx::CART_SLOTS {
                if k != n
                    && m.dev.slots.carts[k]
                        .as_ref()
                        .is_some_and(|c| c.mapper == Mapper::Vhd)
                {
                    self.eject(m, k);
                }
            }
        }
        let midi_rom;
        let rom = if sp.kind == 67 {
            midi_rom = rom.map(|r| x86_midi_rom(r, self.cbios));
            midi_rom.as_ref().map(|r| &r[..])
        } else {
            rom
        };
        let r = insert_special(m, n, sp, rom)?;
        self.set(n, Some(i32::from(sp.kind)));
        Ok(r)
    }

    /// 롬 파일을 꽂는다 ([`insert_rom`] 앞에 옛 특수 카트리지 장치를 끔)
    /// 9.0.23 cart_insert_file(fe.c:4996-5009): 기종 롬 DB(msxsysromdb)가 디스크 롬(MB8877A·WD2793)이라고 한 롬은 디스크 인터페이스 특수 카트리지
    /// (설정 값 64 = 내셔널·65 = 필립스 — spcat 종류 0·1)로 꽂는다. 그때 돌려주는 `Choice::disk_if` 가 `Some` (못 꽂으면 `None` 으로 바꿔 일반 롬으로 꽂음)
    #[allow(clippy::too_many_arguments)]
    pub fn insert_rom<O: IoObserver>(
        &mut self,
        m: &mut Machine<'a, Msx<'a, O>>,
        n: usize,
        dbs: &Dbs<'_>,
        usr: &[u8],
        path: &str,
        rom: &[u8],
        forced: Option<Mapper>,
    ) -> Result<Choice, InsertError> {
        if self.kind(n).is_some() {
            self.eject(m, n);
        }
        if !slot_available(m, n) {
            return Err(InsertError::NoSlot);
        }
        let mut ch = cartdb::choose(dbs, usr, path, rom, forced.is_some());
        if let Some(k) = ch.disk_if {
            msx::eject_cart(m, n); // 9.0.23 cart_remove(n)
            if msx::insert_disk_interface(m, n, rom, i32::from(k)) {
                self.set(n, Some(spcat::kind_from_setting(i32::from(k))));
                ch.mapper = Ok(Mapper::Plain);
                return Ok(ch);
            }
            ch.disk_if = None;
        }
        let r = insert_choice(m, n, ch, rom, forced);
        if let Some(g) = self.game.get_mut(n) {
            *g = r.is_ok().then(|| msx_core::romdb::sha1_hex(rom));
        }
        r
    }
}

/// 9.0.23 `cart_insert_file`(fe.c:4966) 의 '같은 롬' 경로 비교: 묶음 파일(zip 등)이 아니고 그 슬롯에 기억한 롬 경로(`cart_path[n]`)와 글자까지 같은가.
/// 부르는 쪽이 '그 슬롯에 특수 카트리지가 아닌 롬이 꽂혀 있음'을 함께 본다
pub fn same_rom_path(old: &[u8], new: &[u8]) -> bool {
    !old.is_empty() && old == new && !core::str::from_utf8(new).is_ok_and(crate::menu::is_zip)
}

