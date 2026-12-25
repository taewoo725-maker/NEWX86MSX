// made in Kim.T.W. 수정일 : 2026-12-25
//! 특수 카트리지(외부장치) 목록 표 — "카트리지 슬롯 n ▶ 특수 카트리지 삽입" 메뉴에 나오는 RAM·MegaRAM·FM-PAC·PAC·SCC·IDE·SCSI·MFR·플래시 … 고르는 길
//! (9.0.23 `src/spcat.c`·`spcat.h` — 표 원문은 `tools\spcat_ref\make_spcat_ref.sh` 가 C 에서 뽑아 낸다).
//!
//! `kind` 번호는 설정 파일(`Cart1Special=` 등)에 저장되는 값(0 → 64, 1 → 65, 나머지 100 + kind)의 바탕이라 바꾸지 않는다.
//! 메뉴 묶음(`GROUPS`)·줄 차례(`pos`)·구분선은 blueMSX+ "Insert Special" 차례. 이 표는 순수 데이터라 메뉴(UI)가 읽어 그리고,
//! 꽂는 일(`how` 에 따른 매퍼·롬·크기)은 `shell::cartctl` 이 한다.

/// 메뉴 묶음 (▶ 하위 메뉴)
#[derive(Clone, Copy, Debug)]
pub struct SpGroup {
    pub id: u8,
    /// 부모 묶음 (`SPG_HIDDEN` = 메뉴에 안 나옴)
    pub parent: u8,
    /// 영어 이름
    pub name: &'static str,
    /// 부모 안 차례 (줄·묶음이 같은 번호 공간)
    pub pos: u8,
    /// 뒤에 구분선
    pub sep_after: bool,
}

/// 외부장치 한 줄
#[derive(Clone, Copy, Debug)]
pub struct SpCart {
    /// 설정 번호 바탕 (-1 = 메뉴 자리만, `SPK_NOT_YET`)
    pub kind: i16,
    pub group: u8,
    /// 묶음 안 차례
    pub pos: u8,
    pub sep_after: bool,
    /// 영어 이름
    pub name: &'static str,
    /// 만드는 법 (`SPK_*`)
    pub how: u8,
    /// 크기 KB, 디스크 롬 형식, 매퍼 번호 …
    pub arg: i32,
    /// `Machines` 아래 롬 후보 (`|` 로 나눔, 빈 글 = 롬 없음)
    pub files: &'static str,
    /// 롬 DB 종류 (SHA-1 로 찾을 때, `|` 로 나눔, 빈 글 = 이름으로만)
    pub romtypes: &'static str,
}

pub const SPK_DISK: u8 = 0;
pub const SPK_SCC: u8 = 1;
pub const SPK_FMPAC: u8 = 2;
pub const SPK_DOS2: u8 = 3;
pub const SPK_MAPRAM: u8 = 4;
pub const SPK_SCCI: u8 = 5;
pub const SPK_IDE: u8 = 6;
pub const SPK_AUDIO: u8 = 7;
pub const SPK_AUDIOROM: u8 = 8;
pub const SPK_PAC: u8 = 9;
pub const SPK_MEGARAM: u8 = 10;
pub const SPK_RAM: u8 = 11;
pub const SPK_JOYREX: u8 = 12;
pub const SPK_MOON: u8 = 13;
pub const SPK_ESERAM: u8 = 14;
pub const SPK_MFR: u8 = 15;
pub const SPK_BEER: u8 = 16;
pub const SPK_GIDE: u8 = 17;
pub const SPK_ESESCC: u8 = 18;
pub const SPK_GOUDA: u8 = 19;
pub const SPK_CA1: u8 = 20;
pub const SPK_SFG: u8 = 21;
pub const SPK_VHD: u8 = 22;
pub const SPK_VHD3: u8 = 23;
pub const SPK_MEGASCSI: u8 = 24;
pub const SPK_WAVESCSI: u8 = 25;
pub const SPK_V9990: u8 = 26;
pub const SPK_NET: u8 = 27;
/// Video9000 카트리지의 종류 번호 (9.0.23 에 없던 것) — Gfx9000 과 같은 칩에 영상 고르기 포트 6Fh. 설정 값 177
pub const VIDEO9000_KIND: i16 = 77;
pub const SPK_FLASH: u8 = 28;
pub const SPK_HBI55: u8 = 29;
pub const SPK_MFRP: u8 = 30;
pub const SPK_RS232: u8 = 31;
pub const SPK_MSXMIDI: u8 = 32;
pub const SPK_MMEDIA: u8 = 33;
// 34 = 옛 V9968 롬팩(종류 71) — 2026-12-20 없앰. V9968 은 옵션>화면>VDP 종류 설정. 다른 번호는 그대로 둔다
pub const SPK_DUALPSG: u8 = 35;
pub const SPK_MAKOTO: u8 = 36;
pub const SPK_NOT_YET: u8 = 37;
/// HRA! Y8960 사운드 카트리지 (9.0.23 에 없던 것). 종류 78 = 설정 값 178
pub const SPK_Y8960: u8 = 38;
/// Y8960 의 종류 번호
pub const Y8960_KIND: i16 = 78;
pub const SPG_ROOT: u8 = 0;
pub const SPG_ESESCC: u8 = 1;
pub const SPG_IDE: u8 = 2;
pub const SPG_SCSI: u8 = 3;
pub const SPG_MEGASCSI: u8 = 4;
pub const SPG_WAVESCSI: u8 = 5;
pub const SPG_NOWIND: u8 = 6;
pub const SPG_EXTRAM: u8 = 7;
pub const SPG_MEGARAM: u8 = 8;
pub const SPG_ESERAM: u8 = 9;
pub const SPG_FLASHROM: u8 = 10;
pub const SPG_FLASHCART: u8 = 11;
pub const SPG_DISK: u8 = 12;
pub const SPG_AUDIO: u8 = 13;
pub const SPG_NET: u8 = 14;
pub const SPG_X86: u8 = 15;
pub const SPG_STORAGE: u8 = 16;
pub const SPG_MEMORY: u8 = 17;
pub const SPG_VIDEO: u8 = 18;
pub const SPG_IFACE: u8 = 19;
pub const SPG_N: u8 = 20;
pub const SPG_HIDDEN: u8 = SPG_N;
pub const GROUPS: [SpGroup; 20] = [
    SpGroup { id: SPG_ROOT, parent: SPG_ROOT, name: "Insert Special", pos: 0, sep_after: false },
    SpGroup { id: SPG_ESESCC, parent: SPG_AUDIO, name: "Ese-SCC", pos: 4, sep_after: false },
    SpGroup { id: SPG_IDE, parent: SPG_STORAGE, name: "IDE", pos: 1, sep_after: false },
    SpGroup { id: SPG_SCSI, parent: SPG_STORAGE, name: "SCSI", pos: 2, sep_after: false },
    SpGroup { id: SPG_MEGASCSI, parent: SPG_SCSI, name: "MEGA-SCSI", pos: 0, sep_after: false },
    SpGroup { id: SPG_WAVESCSI, parent: SPG_SCSI, name: "WAVE-SCSI", pos: 1, sep_after: false },
    SpGroup { id: SPG_NOWIND, parent: SPG_STORAGE, name: "Nowind USB Disk Controller", pos: 3, sep_after: false },
    SpGroup { id: SPG_EXTRAM, parent: SPG_MEMORY, name: "External RAM", pos: 0, sep_after: false },
    SpGroup { id: SPG_MEGARAM, parent: SPG_MEMORY, name: "MegaRAM", pos: 1, sep_after: false },
    SpGroup { id: SPG_ESERAM, parent: SPG_MEMORY, name: "Ese-RAM", pos: 2, sep_after: false },
    SpGroup { id: SPG_FLASHROM, parent: SPG_MEMORY, name: "Mega Flash ROM", pos: 3, sep_after: false },
    SpGroup { id: SPG_FLASHCART, parent: SPG_MEMORY, name: "Flash cartridge", pos: 4, sep_after: false },
    SpGroup { id: SPG_DISK, parent: SPG_STORAGE, name: "Disk Interface", pos: 0, sep_after: false },
    SpGroup { id: SPG_AUDIO, parent: SPG_ROOT, name: "Sound", pos: 9, sep_after: true },
    SpGroup { id: SPG_NET, parent: SPG_HIDDEN, name: "Network", pos: 71, sep_after: false },
    SpGroup { id: SPG_X86, parent: SPG_ROOT, name: "X86MSX", pos: 80, sep_after: false },
    SpGroup { id: SPG_STORAGE, parent: SPG_ROOT, name: "Storage", pos: 20, sep_after: false },
    SpGroup { id: SPG_MEMORY, parent: SPG_ROOT, name: "Memory", pos: 30, sep_after: false },
    SpGroup { id: SPG_VIDEO, parent: SPG_ROOT, name: "Video", pos: 40, sep_after: false },
    SpGroup { id: SPG_IFACE, parent: SPG_ROOT, name: "Interface", pos: 50, sep_after: true },
];
pub const CATALOG: [SpCart; 78] = [
    SpCart { kind: 75, group: SPG_AUDIO, pos: 0, sep_after: false, name: "Dual MSX PSG", how: SPK_DUALPSG, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 76, group: SPG_AUDIO, pos: 14, sep_after: false, name: "SuperSoniqs Makoto (YM2608)", how: SPK_MAKOTO, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 14, group: SPG_AUDIO, pos: 1, sep_after: true, name: "Joyrex PSG", how: SPK_JOYREX, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 2, group: SPG_AUDIO, pos: 2, sep_after: false, name: "SCC", how: SPK_SCC, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 10, group: SPG_AUDIO, pos: 3, sep_after: false, name: "SCC-I", how: SPK_SCCI, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 3, group: SPG_AUDIO, pos: 5, sep_after: false, name: "FM-PAC", how: SPK_FMPAC, arg: 0, files: "Shared Roms\\FMPAC.rom|Shared Roms\\PAC.rom|Shared Roms\\fmpac_en.rom", romtypes: "FMPAC|FMPAK" },
    SpCart { kind: 15, group: SPG_AUDIO, pos: 6, sep_after: true, name: "PAC (SRAM)", how: SPK_PAC, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 62, group: SPG_IFACE, pos: 0, sep_after: false, name: "Sony HBI-55", how: SPK_HBI55, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 65, group: SPG_IFACE, pos: 1, sep_after: false, name: "Philips NMS1210 Serial Interface", how: SPK_RS232, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 66, group: SPG_IFACE, pos: 2, sep_after: false, name: "MSX-MIDI Interface", how: SPK_MSXMIDI, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 67, group: SPG_X86, pos: 1, sep_after: false, name: "X86 MIDI", how: SPK_MSXMIDI, arg: 0, files: "Shared Roms\\X86-MIDI.rom", romtypes: "" },
    SpCart { kind: 70, group: SPG_X86, pos: 0, sep_after: false, name: "X86 Multimedia", how: SPK_MMEDIA, arg: 0, files: "Shared Roms\\X86-Multimedia.rom", romtypes: "" },
    SpCart { kind: 4, group: SPG_ROOT, pos: 61, sep_after: false, name: "MSX-DOS2", how: SPK_DOS2, arg: 0, files: "Shared Roms\\MSXDOS2.ROM|Shared Roms\\MSXDOS22.ROM|Shared Roms\\MSXDOS21.ROM|Shared Roms\\DOS22ASCII.ROM|Shared Roms\\ascii_msxdos22.rom|MSX2 - MSX-DOS2\\MSXDOS22.ROM|MSX2+ - MSX-DOS2\\MSXDOS22.ROM", romtypes: "MSXDOS2" },
    SpCart { kind: 58, group: SPG_VIDEO, pos: 1, sep_after: false, name: "Sunrise GFX9000 (V9990)", how: SPK_V9990, arg: 0, files: "", romtypes: "" },
    SpCart { kind: VIDEO9000_KIND, group: SPG_VIDEO, pos: 2, sep_after: false, name: "Sunrise Video9000 (V9990)", how: SPK_V9990, arg: 0, files: "", romtypes: "" },
    SpCart { kind: Y8960_KIND, group: SPG_AUDIO, pos: 15, sep_after: false, name: "HRA! Y8960", how: SPK_Y8960, arg: 0, files: "Shared Roms\\y8960bas.rom|Shared Roms\\Y8960BAS.ROM", romtypes: "" },
    SpCart { kind: 42, group: SPG_ESESCC, pos: 0, sep_after: false, name: "Ese-SCC 128 KB", how: SPK_ESESCC, arg: 128, files: "", romtypes: "" },
    SpCart { kind: 43, group: SPG_ESESCC, pos: 1, sep_after: false, name: "Ese-SCC 256 KB", how: SPK_ESESCC, arg: 256, files: "", romtypes: "" },
    SpCart { kind: 44, group: SPG_ESESCC, pos: 2, sep_after: false, name: "Ese-SCC 512 KB", how: SPK_ESESCC, arg: 512, files: "", romtypes: "" },
    SpCart { kind: 11, group: SPG_IDE, pos: 0, sep_after: false, name: "IDE (Sunrise)", how: SPK_IDE, arg: 0, files: "Shared Roms\\SUNRISEIDE.rom|Shared Roms\\ide240.dat", romtypes: "SunriseIDE" },
    SpCart { kind: 13, group: SPG_IDE, pos: 1, sep_after: false, name: "IDE (Sunrise2.X, Nextor)", how: SPK_IDE, arg: 0, files: "Shared Roms\\Nextor-2.1.4.SunriseIDE.ROM|Shared Roms\\Nextor-2.1.1.SunriseIDE.ROM|Shared Roms\\Nextor-2.1.0.SunriseIDE.ROM|Shared Roms\\Nextor-2.1.0.SunriseIDE.emulators.ROM|Shared Roms\\Nextor-2.0.1.SunriseIDE.rom|Shared Roms\\Nextor-2.0.SunriseIDE.rom", romtypes: "" },
    SpCart { kind: 74, group: SPG_IDE, pos: 2, sep_after: false, name: "IDE (Sunrise3.X, Nextor)", how: SPK_IDE, arg: 0, files: "Shared Roms\\Nextor-3.0.1.SunriseIDE.blueMSX.ROM|Shared Roms\\Nextor-3.0.0.SunriseIDE.blueMSX.ROM|Shared Roms\\Nextor-3.0.0.SunriseIDE.blueMSX.NO_UNDOC.ROM", romtypes: "" },
    SpCart { kind: 40, group: SPG_IDE, pos: 3, sep_after: false, name: "IDE (Beer)", how: SPK_BEER, arg: 0, files: "Shared Roms\\BEERIDE.ROM|Shared Roms\\beer-ide.rom", romtypes: "BeerIDE" },
    SpCart { kind: 41, group: SPG_IDE, pos: 4, sep_after: true, name: "IDE (GIDE)", how: SPK_GIDE, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 49, group: SPG_X86, pos: 2, sep_after: false, name: "X86MSX VHD (NEXTOR2.X)", how: SPK_VHD, arg: 0, files: "Shared Roms\\Nextor-2.1.4.base.dat|Shared Roms\\Nextor-2.0.1.SunriseIDE.rom|Shared Roms\\X86-VHD-Nextor.rom", romtypes: "" },
    SpCart { kind: 73, group: SPG_X86, pos: 3, sep_after: false, name: "X86MSX VHD (NEXTOR3.X)", how: SPK_VHD3, arg: 0, files: "Shared Roms\\Nextor-3.0.1.base.dat|Shared Roms\\Nextor-3.0.1.StandaloneASCII16.ROM|Shared Roms\\Nextor-3.0.0.base.dat|Shared Roms\\Nextor-3.0.0.StandaloneASCII16.ROM|Shared Roms\\X86-VHD-Nextor3.rom", romtypes: "" },
    SpCart { kind: 50, group: SPG_MEGASCSI, pos: 0, sep_after: false, name: "MEGA-SCSI 128 KB", how: SPK_MEGASCSI, arg: 128, files: "", romtypes: "" },
    SpCart { kind: 51, group: SPG_MEGASCSI, pos: 1, sep_after: false, name: "MEGA-SCSI 256 KB", how: SPK_MEGASCSI, arg: 256, files: "", romtypes: "" },
    SpCart { kind: 52, group: SPG_MEGASCSI, pos: 2, sep_after: false, name: "MEGA-SCSI 512 KB", how: SPK_MEGASCSI, arg: 512, files: "", romtypes: "" },
    SpCart { kind: 53, group: SPG_MEGASCSI, pos: 3, sep_after: false, name: "MEGA-SCSI 1 MB", how: SPK_MEGASCSI, arg: 1024, files: "", romtypes: "" },
    SpCart { kind: 54, group: SPG_WAVESCSI, pos: 0, sep_after: false, name: "WAVE-SCSI 128 KB", how: SPK_WAVESCSI, arg: 128, files: "", romtypes: "" },
    SpCart { kind: 55, group: SPG_WAVESCSI, pos: 1, sep_after: false, name: "WAVE-SCSI 256 KB", how: SPK_WAVESCSI, arg: 256, files: "", romtypes: "" },
    SpCart { kind: 56, group: SPG_WAVESCSI, pos: 2, sep_after: false, name: "WAVE-SCSI 512 KB", how: SPK_WAVESCSI, arg: 512, files: "", romtypes: "" },
    SpCart { kind: 57, group: SPG_WAVESCSI, pos: 3, sep_after: false, name: "WAVE-SCSI 1 MB", how: SPK_WAVESCSI, arg: 1024, files: "", romtypes: "" },
    SpCart { kind: 45, group: SPG_SCSI, pos: 2, sep_after: false, name: "SCSI (Gouda)", how: SPK_GOUDA, arg: 0, files: "Shared Roms\\NOVAXIS.rom|Shared Roms\\novaxis.rom", romtypes: "GoudaSCSI" },
    SpCart { kind: -1, group: SPG_NOWIND, pos: 0, sep_after: false, name: "Nowind MSXDOS1", how: SPK_NOT_YET, arg: 0, files: "", romtypes: "" },
    SpCart { kind: -1, group: SPG_NOWIND, pos: 1, sep_after: false, name: "Nowind MSXDOS2", how: SPK_NOT_YET, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 21, group: SPG_EXTRAM, pos: 0, sep_after: false, name: "RAM 16 KB", how: SPK_RAM, arg: 16, files: "", romtypes: "" },
    SpCart { kind: 22, group: SPG_EXTRAM, pos: 1, sep_after: false, name: "RAM 32 KB", how: SPK_RAM, arg: 32, files: "", romtypes: "" },
    SpCart { kind: 23, group: SPG_EXTRAM, pos: 2, sep_after: false, name: "RAM 48 KB", how: SPK_RAM, arg: 48, files: "", romtypes: "" },
    SpCart { kind: 24, group: SPG_EXTRAM, pos: 3, sep_after: true, name: "RAM 64 KB", how: SPK_RAM, arg: 64, files: "", romtypes: "" },
    SpCart { kind: 5, group: SPG_EXTRAM, pos: 4, sep_after: false, name: "RAM 256 KB", how: SPK_MAPRAM, arg: 256, files: "", romtypes: "" },
    SpCart { kind: 6, group: SPG_EXTRAM, pos: 5, sep_after: false, name: "RAM 512 KB", how: SPK_MAPRAM, arg: 512, files: "", romtypes: "" },
    SpCart { kind: 7, group: SPG_EXTRAM, pos: 6, sep_after: false, name: "RAM 1 MB", how: SPK_MAPRAM, arg: 1024, files: "", romtypes: "" },
    SpCart { kind: 8, group: SPG_EXTRAM, pos: 7, sep_after: false, name: "RAM 2 MB", how: SPK_MAPRAM, arg: 2048, files: "", romtypes: "" },
    SpCart { kind: 9, group: SPG_EXTRAM, pos: 8, sep_after: false, name: "RAM 4 MB", how: SPK_MAPRAM, arg: 4096, files: "", romtypes: "" },
    SpCart { kind: 16, group: SPG_MEGARAM, pos: 0, sep_after: false, name: "MegaRAM 128 KB", how: SPK_MEGARAM, arg: 128, files: "", romtypes: "" },
    SpCart { kind: 17, group: SPG_MEGARAM, pos: 1, sep_after: false, name: "MegaRAM 256 KB", how: SPK_MEGARAM, arg: 256, files: "", romtypes: "" },
    SpCart { kind: 18, group: SPG_MEGARAM, pos: 2, sep_after: false, name: "MegaRAM 512 KB", how: SPK_MEGARAM, arg: 512, files: "", romtypes: "" },
    SpCart { kind: 19, group: SPG_MEGARAM, pos: 3, sep_after: false, name: "MegaRAM 768 KB", how: SPK_MEGARAM, arg: 768, files: "", romtypes: "" },
    SpCart { kind: 20, group: SPG_MEGARAM, pos: 4, sep_after: false, name: "MegaRAM 2 MB", how: SPK_MEGARAM, arg: 2048, files: "", romtypes: "" },
    SpCart { kind: 35, group: SPG_ESERAM, pos: 0, sep_after: false, name: "Ese-RAM 128 KB", how: SPK_ESERAM, arg: 128, files: "", romtypes: "" },
    SpCart { kind: 36, group: SPG_ESERAM, pos: 1, sep_after: false, name: "Ese-RAM 256 KB", how: SPK_ESERAM, arg: 256, files: "", romtypes: "" },
    SpCart { kind: 37, group: SPG_ESERAM, pos: 2, sep_after: false, name: "Ese-RAM 512 KB", how: SPK_ESERAM, arg: 512, files: "", romtypes: "" },
    SpCart { kind: 38, group: SPG_ESERAM, pos: 3, sep_after: false, name: "Ese-RAM 1 MB", how: SPK_ESERAM, arg: 1024, files: "", romtypes: "" },
    SpCart { kind: 39, group: SPG_FLASHROM, pos: 0, sep_after: false, name: "Mega Flash ROM SCC", how: SPK_MFR, arg: 512, files: "", romtypes: "" },
    SpCart { kind: 63, group: SPG_FLASHROM, pos: 1, sep_after: false, name: "Mega Flash ROM SCC+", how: SPK_MFRP, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 60, group: SPG_FLASHCART, pos: 0, sep_after: false, name: "ASCII16-X", how: SPK_FLASH, arg: 35, files: "", romtypes: "" },
    SpCart { kind: 61, group: SPG_FLASHCART, pos: 1, sep_after: false, name: "Yamanooto", how: SPK_FLASH, arg: 36, files: "", romtypes: "" },
    SpCart { kind: 64, group: SPG_FLASHCART, pos: 2, sep_after: false, name: "Flash-ROM SCC", how: SPK_FLASH, arg: 42, files: "", romtypes: "" },
    SpCart { kind: 0, group: SPG_DISK, pos: 0, sep_after: false, name: "Disk (National)", how: SPK_DISK, arg: 64, files: "Shared Roms\\NATIONALDISK.rom|Shared Roms\\PANASONICDISK.rom", romtypes: "National" },
    SpCart { kind: 1, group: SPG_DISK, pos: 1, sep_after: true, name: "Disk (Philips)", how: SPK_DISK, arg: 65, files: "Shared Roms\\PHILIPSDISK.rom", romtypes: "WD2793" },
    SpCart { kind: 27, group: SPG_DISK, pos: 2, sep_after: false, name: "Disk (FS-FD1A)", how: SPK_DISK, arg: 57, files: "Shared Roms\\fs-fd1a.rom", romtypes: "TC8566AF" },
    SpCart { kind: 28, group: SPG_DISK, pos: 3, sep_after: false, name: "Disk (HBD-F1)", how: SPK_DISK, arg: 65, files: "Shared Roms\\hbd-f1.rom", romtypes: "WD2793" },
    SpCart { kind: 29, group: SPG_DISK, pos: 4, sep_after: false, name: "Disk (VY-0010)", how: SPK_DISK, arg: 65, files: "Shared Roms\\vy0010_marked_VG8245_v1.05.rom|Shared Roms\\vy0010_JVC.rom", romtypes: "WD2793" },
    SpCart { kind: 30, group: SPG_DISK, pos: 5, sep_after: false, name: "Disk (NMS-1200)", how: SPK_DISK, arg: 65, files: "Shared Roms\\nms1200_4.rom|Shared Roms\\nms1200_6.rom", romtypes: "WD2793" },
    SpCart { kind: 31, group: SPG_DISK, pos: 6, sep_after: false, name: "Disk (ML-30DC)", how: SPK_DISK, arg: 65, files: "Shared Roms\\ml-30dc.rom", romtypes: "WD2793" },
    SpCart { kind: 32, group: SPG_DISK, pos: 7, sep_after: false, name: "Disk (HB-3600)", how: SPK_DISK, arg: 65, files: "Shared Roms\\hb3600_disk.rom", romtypes: "WD2793" },
    SpCart { kind: 33, group: SPG_DISK, pos: 8, sep_after: false, name: "Disk (DPF-550)", how: SPK_DISK, arg: 64, files: "Shared Roms\\avt_dpf-550_disk.rom", romtypes: "MB8877A" },
    SpCart { kind: 12, group: SPG_AUDIO, pos: 7, sep_after: false, name: "MSX-AUDIO", how: SPK_AUDIO, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 25, group: SPG_AUDIO, pos: 8, sep_after: false, name: "MSX-AUDIO (Philips)", how: SPK_AUDIOROM, arg: 0, files: "Shared Roms\\nms1205.rom|Shared Roms\\MusicModulePH12.ROM|Shared Roms\\MusicModulePH11.ROM", romtypes: "MSX-AUDIO" },
    SpCart { kind: 26, group: SPG_AUDIO, pos: 9, sep_after: false, name: "MSX-AUDIO (Toshiba)", how: SPK_AUDIOROM, arg: 0, files: "Shared Roms\\hx-mu900.rom", romtypes: "MSX-AUDIO" },
    SpCart { kind: 46, group: SPG_AUDIO, pos: 10, sep_after: true, name: "MSX-AUDIO (FS-CA1)", how: SPK_CA1, arg: 0, files: "Shared Roms\\fs-ca1.rom|Shared Roms\\FS-CA1.rom|Shared Roms\\fs-ca1_CLEAN.rom|Shared Roms\\Panasonic FS-CA1 Jorito.rom", romtypes: "" },
    SpCart { kind: 34, group: SPG_AUDIO, pos: 11, sep_after: true, name: "MoonSound", how: SPK_MOON, arg: 0, files: "", romtypes: "" },
    SpCart { kind: 47, group: SPG_AUDIO, pos: 12, sep_after: false, name: "Yamaha SFG-01", how: SPK_SFG, arg: 0, files: "Shared Roms\\SFG01.ROM|Shared Roms\\sfg01.rom|Shared Roms\\yamaha_sfg-01.rom", romtypes: "" },
    SpCart { kind: 48, group: SPG_AUDIO, pos: 13, sep_after: false, name: "Yamaha SFG-05", how: SPK_SFG, arg: 0, files: "Shared Roms\\SFG05.rom|Shared Roms\\sfg05.rom|Shared Roms\\yamaha_sfg-05.rom", romtypes: "" },
    SpCart { kind: 59, group: SPG_X86, pos: 3, sep_after: false, name: "X86 Network", how: SPK_NET, arg: 0, files: "Shared Roms\\X86-Network.rom|Shared Roms\\UNAPI.ROM|Shared Roms\\unapi.rom|Shared Roms\\X86MSX_UNAPI.ROM", romtypes: "" },
    SpCart { kind: 68, group: SPG_NET, pos: 4, sep_after: false, name: "X86 Network", how: SPK_NET, arg: 0, files: "Shared Roms\\X86-Network.rom|Shared Roms\\UNAPI.ROM|Shared Roms\\unapi.rom|Shared Roms\\X86MSX_UNAPI.ROM", romtypes: "" },
];

/// i 번째 줄
pub fn at(i: usize) -> Option<&'static SpCart> {
    CATALOG.get(i)
}

/// 줄 수
pub fn count() -> usize {
    CATALOG.len()
}

/// `kind` 번호의 줄 (음수·없는 번호는 `None`)
pub fn by_kind(kind: i32) -> Option<&'static SpCart> {
    if kind < 0 {
        return None;
    }
    CATALOG.iter().find(|c| i32::from(c.kind) == kind)
}

/// 설정 값(`Cart1Special=`·9.0.23 `Env<n>`·상태 파일의 `cart_special`) → `kind` (9.0.23 `kernel\fe.c` `special_kind` 그대로):
/// 옛 172(없앤 X86MSX VHD (MSX-DOS)) 는 먼저 111(IDE (Sunrise)) 로 바꾸고, 64 → 0, 65 → 1, 102 이상이면서 표에 있는 것 → 값 − 100, 나머지는 −1(꽂지 않음)
pub fn kind_from_setting(v: i32) -> i32 {
    let v = if v == 172 { 111 } else { v };
    match v {
        64 => 0,
        65 => 1,
        102.. if by_kind(v - 100).is_some() => v - 100,
        _ => -1,
    }
}

/// `kind` → 설정 값 (9.0.23 `kernel\fe.c` `sp_code` 그대로: 0 → 64, 1 → 65, 그 밖은 100 + kind)
pub const fn setting_of_kind(kind: i32) -> i32 {
    match kind {
        0 => 64,
        1 => 65,
        k => 100 + k,
    }
}

