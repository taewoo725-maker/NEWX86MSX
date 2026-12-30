// made in Kim.T.W. 수정일 : 2026-12-30
// 만든 파일 — rust/tools/lang/mklang.py 가 tools/lang/strings.txt 와 9.0.23 kernel/lang.h·lang2.h 로 만든다. 고치지 말 것.
// 칸 차례 = 9.0.23 언어 번호 (0 한국어 · 1 영어 · 2 일본어 · 3 독 · 4 프 · 5 스페인 · 6 스웨덴 · 7 러 · 8 포르투갈(브) · 9 에스토니아), 빈 칸 = 영어로.

pub const LANGS: usize = 10;
/// 설정 파일 `Language=` 값 (9.0.23 과 같음)
pub const CODES: [&str; LANGS] = ["ko", "en", "ja", "de", "fr", "es", "sv", "ru", "pt", "et"];
/// 언어 이름 (그 언어로)
pub const NAMES: [&str; LANGS] = ["한국어", "English", "日本語", "Deutsch", "Français", "Español", "Svenska", "Русский", "Português (Brasil)", "Eesti"];

/// 화면 문구 번호
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum S {
    MResume,
    MChangeDisk,
    Mixer,  // 9.0.23 S_MIXER
    MSaveState,
    MLoadState,
    KeyEditor,  // 9.0.23 S_KM_TITLE
    MSystem,
    MQuit,
    EmptyFolder,  // 9.0.23 S_EMPTY_FOLDER
    MachSelect,  // 9.0.23 S_MACHINE_SELECT
    MachKeys,  // 9.0.23 S_MACHINE_KEYS
    MachineFail,  // 9.0.23 S_MACHINE_FAIL
    BiosMissing,  // 9.0.23 S_BIOS_MISSING
    NextVer,  // 9.0.23 S_NEXT_VER
    CfgError,  // 9.0.23 S_CFG_ERROR
    ApplyNow,
    MousePort,  // 9.0.23 S_MOUSE_PORT
    Off,
    PortN,
    PrnText,
    MidiSynth,  // 9.0.23 S_MIDI_SYNTH
    MidiSynFm,  // 9.0.23 S_MIDI_SYN_FM
    MidiSynSf,  // 9.0.23 S_MIDI_SYN_SF
    MidiSynMt32,
    MidiSynSc55,
    FmTowns,
    SaveSettings,
    Back,
    Changed,
    Saved,
    SaveFail,
    SaveFailBusy,
    SaveFailNoFolder,
    SaveFailNoSpace,
    SaveFailTooBig,
    SaveFailUsb,
    SaveFailTimeout,
    SaveFailMemory,
    SaveFailNoUsb,
    SaveFailReadOnly,
    SaveFailFs,
    SaveFailVerify,
    SaveFailPath,
    WSram,
    WShot,
    WAudio,
    WVideo,
    WState,
    WSettings,
    WVhd,
    WPrint,
    WDisk,
    NoUsb,
    NoMemory,
    OkEnter,
    MixHelp,
    MixMaster,
    Close,
    KmHelp1,
    KmHelp2,
    KmAllDefault,
    KmChanged,
    KmPress,  // 9.0.23 S_KM_PRESS
    KmShift,
    KmNotSent,
    SysTitle,
    SysHelp,
    StLoaded,
    StLoadedPart,
    StEmpty,
    StFailRead,
    StFail9023,
    StFailNotR,
    StFailMedia,
    StFailMachine,
    St9Saved,  // 9.0.23 S_ST_SAVED
    St9SaveFail,  // 9.0.23 S_ST_SAVE_FAIL
    St9Loaded,  // 9.0.23 S_ST_LOADED
    St9LoadFail,  // 9.0.23 S_ST_LOAD_FAIL
    St9Partial,  // 9.0.23 S_ST_PARTIAL
    St9List,  // 9.0.23 S_ST_LIST
    St9None,
    St9Keys,  // 9.0.23 S_ST_KEYS
    HelpMenu,  // 9.0.23 S_HELP_MENU
    HelpTitle,  // 9.0.23 S_HELP_TITLE
    HelpKeys,
    InputSet,
    InputHelp,
    InHelpJoy,
    InNoteSens,
    InNoteUse,
    InNotePort,
    InNoteInvx,
    InNoteInvy,
    InTestMouse,
    InTestJoy,
    InMoving,
    InLeft,
    InRight,
    InWheel,
    InPadOn,
    InPadOff,
    InDevices,
    InSettings,
    InConnect,
    InMapDir,
    InTabMouse,
    InMsxRead,
    TabJoy,  // 9.0.23 S_TAB_JOY
    Port1,  // 9.0.23 S_PORT1
    Port2,  // 9.0.23 S_PORT2
    JoyNone,  // 9.0.23 S_JOY_NONE
    JoyKeys,  // 9.0.23 S_JOY_KEYS
    JoyPad1,  // 9.0.23 S_JOY_PAD1
    JoyPad2,  // 9.0.23 S_JOY_PAD2
    PadNone,  // 9.0.23 S_PAD_NONE
    JoyUp,  // 9.0.23 S_JOY_UP
    JoyDown,  // 9.0.23 S_JOY_DOWN
    JoyLeft,  // 9.0.23 S_JOY_LEFT
    JoyRight,  // 9.0.23 S_JOY_RIGHT
    JoyBa,  // 9.0.23 S_JOY_BA
    JoyBb,  // 9.0.23 S_JOY_BB
    JoyPress,  // 9.0.23 S_JOY_PRESS
    Port1Keys,  // 9.0.23 S_PORT1_KEYS
    Port2Keys,  // 9.0.23 S_PORT2_KEYS
    JoyNote,  // 9.0.23 S_JOY_NOTE
    TabMouse,  // 9.0.23 S_TAB_MOUSE
    MouseList,  // 9.0.23 S_MOUSE_LIST
    MouseDev,  // 9.0.23 S_MOUSE_DEV
    MouseUse,  // 9.0.23 S_MOUSE_USE
    MouseSens,  // 9.0.23 S_MOUSE_SENS
    MouseInvx,  // 9.0.23 S_MOUSE_INVX
    MouseInvy,  // 9.0.23 S_MOUSE_INVY
    MouseState,  // 9.0.23 S_MOUSE_STATE
    MouseConnected,  // 9.0.23 S_MOUSE_CONNECTED
    MouseMsxgrp,  // 9.0.23 S_MOUSE_MSXGRP
    MbMFile,  // 9.0.23 S_M_FILE
    MbMRun,  // 9.0.23 S_M_RUN
    MbMOptions,  // 9.0.23 S_M_OPTIONS
    MbMTools,  // 9.0.23 S_M_TOOLS
    MbMHelp,  // 9.0.23 S_M_HELP
    MbOvMedia,  // 9.0.23 S_OV_MEDIA
    MbQuickSave,  // 9.0.23 S_QUICK_SAVE
    MbQuickLoad,  // 9.0.23 S_QUICK_LOAD
    MbCpuSave,  // 9.0.23 S_CPU_SAVE
    MbCpuLoad,  // 9.0.23 S_CPU_LOAD
    MbScreenshot,  // 9.0.23 S_SCREENSHOT
    MbAudioCapture,  // 9.0.23 S_AUDIO_CAPTURE
    MbVidRec,  // 9.0.23 S_VID_REC
    MbPrinter,  // 9.0.23 S_PRINTER
    MbBasMenu,  // 9.0.23 S_BAS_MENU
    MbUsbEject,  // 9.0.23 S_USB_EJECT
    MbRebootPc,  // 9.0.23 S_REBOOT_PC
    MbExit,  // 9.0.23 S_EXIT
    MbCart1,  // 9.0.23 S_CART1
    MbCart2,  // 9.0.23 S_CART2
    MbCart3,  // 9.0.23 S_CART3
    MbCart4,  // 9.0.23 S_CART4
    MbCart5,  // 9.0.23 S_CART5
    MbCart6,  // 9.0.23 S_CART6
    MbCart7,  // 9.0.23 S_CART7
    MbCart8,  // 9.0.23 S_CART8
    MbDiskA,  // 9.0.23 S_DISK_A
    MbDiskB,  // 9.0.23 S_DISK_B
    MbHarddisk,  // 9.0.23 S_HARDDISK
    MbCassette,  // 9.0.23 S_CASSETTE
    MbEjectAll,  // 9.0.23 S_EJECT_ALL
    MbInsert,  // 9.0.23 S_INSERT
    MbRecent,  // 9.0.23 S_RECENT
    MbInsertSpecial,  // 9.0.23 S_INSERT_SPECIAL
    MbEject,  // 9.0.23 S_EJECT
    MbResetAfterInsert,  // 9.0.23 S_RESET_AFTER_INSERT
    MbHdResetIns,  // 9.0.23 S_HD_RESET_INS
    MbHdResetEj,  // 9.0.23 S_HD_RESET_EJECT
    MbCurRom,  // 9.0.23 S_CUR_ROM
    MbInsertDir,  // 9.0.23 S_INSERT_DIR
    MbDiskNext,  // 9.0.23 S_DISK_NEXT
    MbWriteProtect,  // 9.0.23 S_WRITE_PROTECT
    MbCurDisk,  // 9.0.23 S_CUR_DISK
    MbCurTape,  // 9.0.23 S_CUR_TAPE
    MbCurHd,  // 9.0.23 S_CUR_HD
    MbCurHd2,  // 9.0.23 S_CUR_HD2
    MbVhdMenu,  // 9.0.23 S_VHD_MENU
    MbVhdResetIns,  // 9.0.23 S_VHD_RESET_INS
    MbVhdExclHd,  // 9.0.23 S_VHD_EXCL_HD
    MbVhdLong,  // 9.0.23 S_VHD_LONG
    MbVhdTaken,  // 9.0.23 S_VHD_TAKEN
    MbVhdConn,  // 9.0.23 S_VHD_CONN
    MbVhdDisc,  // 9.0.23 S_VHD_DISC
    MbVhdFull,  // 9.0.23 S_VHD_FULL
    MbVhdRootfull,  // 9.0.23 S_VHD_ROOTFULL
    MbVhdMountFail,  // 9.0.23 S_VHD_MOUNT_FAIL
    MbDos2MapperT,
    MbDos2MapperD,
    MbTapeNew,  // 9.0.23 S_TAPE_NEW
    MbRewind,  // 9.0.23 S_REWIND
    MbOvMachsel,  // 9.0.23 S_OV_MACHSEL
    MbRunPause,  // 9.0.23 S_RUN_PAUSE
    MbHardReset,  // 9.0.23 S_HARD_RESET
    MbSoftReset,  // 9.0.23 S_SOFT_RESET
    MbFullReset,  // 9.0.23 S_FULL_RESET
    MbResetCtrl,  // 9.0.23 S_RESET_CTRL
    MbSpeedNormal,  // 9.0.23 S_SPEED_NORMAL
    MbOvX2,  // 9.0.23 S_OV_X2
    MbOvX4,  // 9.0.23 S_OV_X4
    MbSpeedMaxOn,  // 9.0.23 S_SPEED_MAX_ON
    MbSpeedUp,  // 9.0.23 S_SPEED_UP
    MbSpeedDown,  // 9.0.23 S_SPEED_DOWN
    MbOvSpeed,  // 9.0.23 S_OV_SPEED
    MbOvXmax,  // 9.0.23 S_OV_XMAX
    MbEmulation,  // 9.0.23 S_EMULATION
    MbMNetwork,  // 9.0.23 S_M_NETWORK
    MbNetWifi,  // 9.0.23 S_NET_WIFI
    MbNetWired,  // 9.0.23 S_NET_WIRED
    MbVideo,  // 9.0.23 S_VIDEO
    MbEffects,  // 9.0.23 S_EFFECTS
    MbSound,  // 9.0.23 S_SOUND
    MbSoundSet,  // 9.0.23 S_SOUND_SET
    MbMutedInfo,  // 9.0.23 S_MUTED
    MbOutput,  // 9.0.23 S_OUTPUT
    MbMidi,  // 9.0.23 S_MIDI
    MbVolUp,  // 9.0.23 S_VOL_UP
    MbVolDown,  // 9.0.23 S_VOL_DOWN
    MbMute,  // 9.0.23 S_MUTE
    MbLanguage,  // 9.0.23 S_LANGUAGE
    MbMachineEditor,  // 9.0.23 S_MACHINE_EDITOR
    MbShortcutEditor,  // 9.0.23 S_SHORTCUT_EDITOR
    MbKeymapEditor,  // 9.0.23 S_KEYMAP_EDITOR
    MbMixerMenu,  // 9.0.23 S_MIXER_MENU
    MbMidiMixerMenu,  // 9.0.23 S_MIDI_MIXER_MENU
    MmTitle,
    MmSub,
    MmEmptySlot,
    MmNoDev,
    MmHelp,
    MmGmModule,
    MmBuiltinFm,
    MmNoSf,
    MmUsbDev,
    MmNotFound,
    MmRecorder,
    MmJackSfg,
    MmJackMsx,
    MmNoRomFm,
    Vsrc,  // 9.0.23 S_VSRC
    VsrcAuto,  // 9.0.23 S_VSRC_AUTO
    VsrcBlend,  // 9.0.23 S_VSRC_BLEND
    VsrcSide,  // 9.0.23 S_VSRC_SIDE
    VdpKind,
    VdpMachine,
    VdpRestart,
    VdpFast,
    MbInputDev,  // 9.0.23 S_INPUT_DEV
    MbHelpMenu,  // 9.0.23 S_HELP_MENU
    MbMSystem,  // 9.0.23 S_M_SYSTEM
    MbAbout,  // 9.0.23 S_ABOUT
    MbInspect,
    AbMachine,  // 9.0.23 S_MSX_MACHINE
    AbSnd,  // 9.0.23 S_AB_SND
    AbMediaV,  // 9.0.23 S_AB_MEDIA_V
    AbPc,  // 9.0.23 S_AB_PC
    AbScreen,  // 9.0.23 S_AB_SCREEN
    AbTm,  // 9.0.23 S_AB_TM
    AbLicense,  // 9.0.23 S_AB_LICENSE
    AbVer,  // 9.0.23 S_AB_VER
    AboutText,  // 9.0.23 S_ABOUT_TEXT
    AbScroll,
    MbSysview,  // 9.0.23 S_SYSVIEW
    MbDiskCopy,  // 9.0.23 S_DISK_COPY
    MbImageMake,  // 9.0.23 S_IMAGE_MAKE
    MbUsbGrow,  // 9.0.23 S_USB_GROW
    MbDiag,  // 9.0.23 S_DIAG
    MbNotYet,  // 9.0.23 S_NOT_YET
    MbPrnView,  // 9.0.23 S_PRN_VIEW
    MbPrnTear,  // 9.0.23 S_PRN_TEAR
    MbPrnOff,  // 9.0.23 S_PRN_OFF
    MbPrnText,  // 9.0.23 S_PRN_TEXT
    MbPrnRaw,  // 9.0.23 S_PRN_RAW
    MbPrnEnd,  // 9.0.23 S_PRN_END
    MbPrnPopOff,  // 9.0.23 S_PRN_POP_OFF
    MbPrnPopPage,  // 9.0.23 S_PRN_POP_PAGE
    MbPrnPopIdle,  // 9.0.23 S_PRN_POP_IDLE
    MbTapePosg,  // 9.0.23 S_TAPE_POSG
    MbVhdNone,  // 9.0.23 S_VHD_NONE
    MbStereo,  // 9.0.23 S_STEREO
    MbSprShow,  // 9.0.23 S_SPR_SHOW
    MbIconsMenu,  // 9.0.23 S_ICONS_MENU
    ScMenu,  // 9.0.23 S_SC_MENU
    ScTurbo,  // 9.0.23 S_SC_TURBO
    ScPanaFront,  // 9.0.23 S_PANA_FRONT
    ScPanaPause,  // 9.0.23 S_PANA_PAUSE
    MbPaused,
    MbSpeedPct,
    MbSpeedMaxt,
    MbVolPct,
    MbMuted,
    MbSoftDone,
    MbHardDone,
    MbFullDone,
    MbSavedAs,
    MbAudioStart,
    MbVidStart,
    MbSlotEjected,
    MbSlotInserted,
    MbDbRegister,
    MbDbOnly,
    MbDbSound,
    MbDbSaved,
    MbDbFail,
    MbDbWin,
    WGamedb,
    DbAll,
    DbInfo,
    DbAdded,
    DbOrig,
    DbView,
    DbSearch,
    DbGame,
    DbSound,
    DbMachine,
    DbSrc,
    DbDate,
    DbAddNow,
    DbSave,
    DbDel,
    DbNone,
    DbSaved,
    DbDeleted,
    DbFull,
    DbNogame,
    DbKind,
    DbKRom,
    DbKUtil,
    DbKDsk,
    DbKHdd,
    DbClass,
    DbCancel,
    DbEdit,
    DbMoved,
    DbKTape,
    DbKColeco,
    DbKSega,
    DbKSvi,
    DbRuns,
    DbWritten,
    DbNofile,
    DbMarkOk,
    DbMarkNo,
    DbKeys,
    MbSlotNone,
    MbSlotFail,
    MbQuickDone,
    MbNoQuick,
    MbNoUsb,
    MbOff,
    MbOn,
    MbAskQuit,
    MbSavingBg,
    MbSameCart,  // 9.0.23 S_SAME_CART
    MbNoexpRom,  // 9.0.23 S_NOEXP_ROM
    MbLoadError,  // 9.0.23 S_LOAD_ERROR
    MbDiskNoNext,  // 9.0.23 S_DISK_NO_NEXT
    MbNoFdc,  // 9.0.23 S_NO_FDC
    MbSpMsx2,
    MbSpNotRun,
    MbSpNomem,
    MbMakotoNoRhythm,
    MbSpMissingRom,
    MbX86midiAuto,  // 9.0.23 S_X86MIDI_AUTO
    MbX86midiNoslot,  // 9.0.23 S_X86MIDI_NOSLOT
    MbMidiLoading,
    MbTapeIn,
    MbTapeOut,
    MbTapeRew,
    MbTapeBlank,
    MbNoTape,
    MbTapeNone,
    MbWpOn,
    MbWpOff,
    MbHdOut,
    MbHdIn,
    MbHdNoide,
    MbHdVhd,
    MbHdNoFreeSlot,  // 9.0.23 S_NO_FREE_SLOT
    MbHdFail,  // 9.0.23 S_HD_FAIL
    MbVhdNorom,
    PqReboot,  // 9.0.23 S_PQ_REBOOT
    PqExit,  // 9.0.23 S_PQ_EXIT
    PqNote,  // 9.0.23 S_PQ_NOTE
    PqYes,  // 9.0.23 S_PQ_YES
    PqNo,  // 9.0.23 S_PQ_NO
    PqKeys,  // 9.0.23 S_PQ_KEYS
    PqHdTitle,
    PqHdAsk,
    PqHdNote,
    PqHdKeys,
    TpTitle,
    TpCatMapper,
    TpCatPlain,
    TpCatRam,
    TpCatSound,
    TpCatDisk,
    TpKeys,
    TpAsk,
    PqExpTitle,
    PqExpAsk,
    PqExpNote,
    ExpandFail,  // 9.0.23 S_EXPAND_FAIL
    ExpandLocked,
    ExpandLost,
    DiskCopy,  // 9.0.23 S_DISK_COPY
    DcTitle,  // 9.0.23 S_DC_TITLE
    DcSub,  // 9.0.23 S_DC_SUB
    DcImage,  // 9.0.23 S_DC_IMAGE
    DcKeys,  // 9.0.23 S_DC_KEYS
    DcCopied,  // 9.0.23 S_DC_COPIED
    DcFiles,  // 9.0.23 S_DC_FILES
    DcReadfail,  // 9.0.23 S_DC_READFAIL
    DcWritefail,  // 9.0.23 S_DC_WRITEFAIL
    DcToobig,  // 9.0.23 S_DC_TOOBIG
    DcNospace,  // 9.0.23 S_DC_NOSPACE
    DcDirfull,  // 9.0.23 S_DC_DIRFULL
    DcBadimg,  // 9.0.23 S_DC_BADIMG
    DcDelAsk,  // 9.0.23 S_DC_DEL_ASK
    DcDeleted,  // 9.0.23 S_DC_DELETED
    DcDelFail,  // 9.0.23 S_DC_DEL_FAIL
    DcSavefail,  // 9.0.23 S_DC_SAVEFAIL
    DcRenamed,  // 9.0.23 S_DC_RENAMED
    DcRenOk,  // 9.0.23 S_DC_REN_OK
    DcRenFail,  // 9.0.23 S_DC_REN_FAIL
    DcRenTitle,  // 9.0.23 S_DC_REN_TITLE
    DcExists,  // 9.0.23 S_DC_EXISTS
    DcInside,  // 9.0.23 S_DC_INSIDE
    DcSamedir,  // 9.0.23 S_DC_SAMEDIR
    DcNofolder,  // 9.0.23 S_DC_NOFOLDER
    DirMade,  // 9.0.23 S_DIR_MADE
    DirMkfail,  // 9.0.23 S_DIR_MKFAIL
    DirNewdir,  // 9.0.23 S_DIR_NEWDIR
    FmReadonly,
    ImageMake,  // 9.0.23 S_IMAGE_MAKE
    ImgTitle,  // 9.0.23 S_IMG_TITLE
    ImgSub,  // 9.0.23 S_IMG_SUB
    ImgKind,  // 9.0.23 S_IMG_KIND
    ImgDisk,  // 9.0.23 S_IMG_DISK
    ImgHd,  // 9.0.23 S_IMG_HD
    ImgFmt,  // 9.0.23 S_IMG_FMT
    ImgSize,  // 9.0.23 S_IMG_SIZE
    ImgName,  // 9.0.23 S_IMG_NAME
    ImgDir,  // 9.0.23 S_IMG_DIR
    ImgMake,  // 9.0.23 S_IMG_MAKE
    ImgHdkNextor,  // 9.0.23 S_IMG_HDK_NEXTOR
    ImgHdkDos2,  // 9.0.23 S_IMG_HDK_DOS2
    ImgHdkBlank,  // 9.0.23 S_IMG_HDK_BLANK
    ImgExists,  // 9.0.23 S_IMG_EXISTS
    ImgDone,  // 9.0.23 S_IMG_DONE
    ImgFail,  // 9.0.23 S_IMG_FAIL
    ImgNospace,  // 9.0.23 S_IMG_NOSPACE
    ImgNote,  // 9.0.23 S_IMG_NOTE
    ImgKeys,  // 9.0.23 S_IMG_KEYS
    ImgParts,
    ImgTooBig,
    ImgHere,
    UsbEject,  // 9.0.23 S_USB_EJECT
    UsbGrow,  // 9.0.23 S_USB_GROW
    GrowExplain,  // 9.0.23 S_GROW_EXPLAIN
    GrowWarn,  // 9.0.23 S_GROW_WARN
    GrowFail,  // 9.0.23 S_GROW_FAIL
    GrowNoBlock,
    UeNote,
    UeBoot,
    UeInUse,
    UeOk,
    UeFail,
    UeRescan,
    UeNoRescan,
    UeRemovable,
    UeUsing,
    UeKeys,
    ImgPickKeys,
    UeMedia,
    FxTitle,  // 9.0.23 S_EFFECTS
    FxMonitor,  // 9.0.23 S_MONITOR
    FxMonColor,  // 9.0.23 S_MON_COLOR
    FxMonBw,  // 9.0.23 S_MON_BW
    FxMonGreen,  // 9.0.23 S_MON_GREEN
    FxMonAmber,  // 9.0.23 S_MON_AMBER
    FxMonEmu,  // 9.0.23 S_MON_EMU
    FxScanlines,  // 9.0.23 S_SCANLINES
    FxBlur,  // 9.0.23 S_FX_BLUR
    FxGlow,  // 9.0.23 S_FX_GLOW
    FxNoise,  // 9.0.23 S_FX_NOISE
    FxAspect,  // 9.0.23 S_ASPECT
    FxAspectSq,  // 9.0.23 S_ASPECT_SQ
    FxAspectTv,  // 9.0.23 S_ASPECT_TV
    FxAspectFull,  // 9.0.23 S_ASPECT_FULL
    FxBright,  // 9.0.23 S_BRIGHT
    FxContrast,  // 9.0.23 S_CONTRAST
    FxSatur,  // 9.0.23 S_SATUR
    FxGamma,  // 9.0.23 S_GAMMA
    FxVideoReset,  // 9.0.23 S_VIDEO_RESET
    FxIconsMenu,  // 9.0.23 S_ICONS_MENU
    FxIconsOn,  // 9.0.23 S_ICONS_ON
    FxIconsAlways,  // 9.0.23 S_ICONS_ALWAYS
    FxIconsOff,  // 9.0.23 S_ICONS_OFF
    FxMemuNone,  // 9.0.23 S_MEMU_NONE
    FxMemuMon,  // 9.0.23 S_MEMU_MON
    FxMemuYc,  // 9.0.23 S_MEMU_YC
    FxMemuYcn,  // 9.0.23 S_MEMU_YCN
    FxMemuComp,  // 9.0.23 S_MEMU_COMP
    FxMemuCompn,  // 9.0.23 S_MEMU_COMPN
    FxHelp1,
    FxHelp2,
    PrnOff,  // 9.0.23 S_PRN_OFF
    PrnSaved,  // 9.0.23 S_PRN_SAVED
    PrnFail,  // 9.0.23 S_PRN_FAIL
    PrnNone,  // 9.0.23 S_PRN_NONE
    PrnTorn,  // 9.0.23 S_PRN_TORN
    PrnRawOn,  // 9.0.23 S_PRN_RAW_ON
    PrnRawEnd,  // 9.0.23 S_PRN_RAW_END
    PvTitle,
    PvKeys2,
    PvSheets,
    PvCur,
    PvPrinting,
    PvModel,
    PvLine,
    PvGroupView,
    PvGroupSet,
    PvGroupPaper,
    PvAnim,
    PvStep,
    PvNow,
    PvSound,
    PvPaperKind,
    PvWhite,
    PvStripe,
    PvRibbon,
    PvColor,
    PvBlack,
    PvChars,
    PvCharsKo,
    PvCharsMsx,
    PvHangul,
    PvLength,
    PvIn11,
    PvIn12,
    PvHoles,
    PvPause,
    PvFeed,
    PvHex,
    PvReset,
    PvOn,
    PvOff,
    PvBPdf,
    PvBPng,
    PvBTxt,
    PvDel,
    PvDelAgain,
    PvPage,  // 9.0.23 S_PV_PAGE
    PvLive,  // 9.0.23 S_PV_LIVE
    BasSaved,  // 9.0.23 S_BAS_SAVED
    BasNoprog,  // 9.0.23 S_BAS_NOPROG
    BasSavefail,  // 9.0.23 S_BAS_SAVEFAIL
    MeTitle,  // 9.0.23 S_ME_TITLE
    MePickMachine,  // 9.0.23 S_ME_PICK_MACHINE
    MeBrowse,  // 9.0.23 S_ME_BROWSE
    MeProblems,  // 9.0.23 S_ME_PROBLEMS
    MeDirty,  // 9.0.23 S_ME_DIRTY
    MeRow,  // 9.0.23 S_ME_ROW
    MeEName,  // 9.0.23 S_ME_E_NAME
    MeENamechar,  // 9.0.23 S_ME_E_NAMECHAR
    MeENamemsx,  // 9.0.23 S_ME_E_NAMEMSX
    MeEExists,  // 9.0.23 S_ME_E_EXISTS
    MeENofile,  // 9.0.23 S_ME_E_NOFILE
    MeERange,  // 9.0.23 S_ME_E_RANGE
    MeENotsub,  // 9.0.23 S_ME_E_NOTSUB
    MeEOverlap,  // 9.0.23 S_ME_E_OVERLAP
    MeEMissing,  // 9.0.23 S_ME_E_MISSING
    MeENoram,  // 9.0.23 S_ME_E_NORAM
    MeEVdp,  // 9.0.23 S_ME_E_VDP
    MeEExt,  // 9.0.23 S_ME_E_EXT
    MeMaker,  // 9.0.23 S_ME_MAKER
    MeModel,  // 9.0.23 S_ME_MODEL
    MeKeylayout,  // 9.0.23 S_ME_KEYLAYOUT
    MeVdp,  // 9.0.23 S_ME_VDP
    MeVram,  // 9.0.23 S_ME_VRAM
    MeZ80,  // 9.0.23 S_ME_Z80
    MeFdc,  // 9.0.23 S_ME_FDC
    MeBattery,  // 9.0.23 S_ME_BATTERY
    MeExpanded,  // 9.0.23 S_ME_EXPANDED
    MeSlotn,  // 9.0.23 S_ME_SLOTN
    MeCarta,  // 9.0.23 S_ME_CARTA
    MeCartb,  // 9.0.23 S_ME_CARTB
    MeTypeUnk,  // 9.0.23 S_ME_TYPE_UNK
    MeOpenFail,  // 9.0.23 S_ME_OPEN_FAIL
    MeSaved,  // 9.0.23 S_ME_SAVED
    MeSaveFail,  // 9.0.23 S_ME_SAVE_FAIL
    MePslot,  // 9.0.23 S_ME_PSLOT
    MeSub,  // 9.0.23 S_ME_SUB
    MeStart,  // 9.0.23 S_ME_START
    MeSize,  // 9.0.23 S_ME_SIZE
    MeColType,  // 9.0.23 S_ME_COL_TYPE
    MeColFile,  // 9.0.23 S_ME_COL_FILE
    MeNameq,  // 9.0.23 S_ME_NAMEQ
    MeKeysText,  // 9.0.23 S_ME_KEYS_TEXT
    MeKeysBrowse,  // 9.0.23 S_ME_KEYS_BROWSE
    MeKeysRow,  // 9.0.23 S_ME_KEYS_ROW
    MeKeysR,
    MeKeysPick,
    PrTitle,  // 9.0.23 S_PROPS
    PrMachine,  // 9.0.23 S_MSX_MACHINE
    PrSlotExpander,  // 9.0.23 S_SLOT_EXPANDER
    PrNone,  // 9.0.23 S_NONE
    PrCart1,  // 9.0.23 S_CART1
    PrCart2,  // 9.0.23 S_CART2
    PrSlotBoth,  // 9.0.23 S_SLOT_BOTH
    PrEmuCore,  // 9.0.23 S_EMU_CORE
    PrSpeedMax,  // 9.0.23 S_SPEED_MAX
    PrFrontSw,  // 9.0.23 S_FRONT_SW
    PrVidAdjust,  // 9.0.23 S_VID_ADJUST
    PrVdpTiming,  // 9.0.23 S_VDP_TIMING
    PrSprShow,  // 9.0.23 S_SPR_SHOW
    PrSprNolimit,  // 9.0.23 S_SPR_NOLIMIT
    PrVidOut,  // 9.0.23 S_VID_OUT
    PrAudioAuto,  // 9.0.23 S_AUDIO_AUTO
    PrSndSpk,  // 9.0.23 S_SND_SPK
    PrSndHdmi,  // 9.0.23 S_SND_HDMI
    PrSndUsb,
    PrVolume,  // 9.0.23 S_VOLUME
    PrStereoOn,  // 9.0.23 S_STEREO_ON
    PrMono,  // 9.0.23 S_MONO
    PrRecent,  // 9.0.23 S_RECENT
    PrTab,
    PrAudioOut,
    PrOpen,
    PrOn,
    PrRestart,
    PrResume1,  // 9.0.23 S_RESUME
    PrResume2,  // 9.0.23 S_RESUME2
    PrMidiInt,  // 9.0.23 S_MIDI_INT
    PrMidiDev,
    PrMidiEmpty,
    PrMidiPlugKind,
    PrKindMt32,
    PrKindGm,
    PrKindSc55,
    PrKindUsb,
    PrKindFile,
    PrUnplug,
    PrMidiRom,
    PrMidiCh,
    PrMidiJack,
    PrMidiTest,
    PrMidiChAll,
    PrMidiChNone,
    PrMidiJackAll,
    PrMidiTestGo,
    PrMidiSub,
    PrMidiSubDev,
    PrMidiSubBad,
    PrMidiSubFx,
    PrFxOn,
    PrFxOnHelp,
    PrFxRev,
    PrFxLen,
    PrFxCho,
    PrFxDefault,
    PrFxDefaultGo,
    PrFxTest,
    PrFxDefaultWord,
    PrFxMtReal,
    PrFxMtRev,
    PrFxMtRev0,
    PrFxMtRev1,
    PrFxMtRev2,
    PrFxMtRev3,
    PrFxMtRev4,
    PrFxChanged,
    PrMidiIn,
    PrMidiInOff,
    PrMidiInUsb,
    PrMidiInUsbTo,
    PrMidiInNodev,
    PrMidiInFound,
    PrMidiInChanged,
    PrDdJack,
    PrDdChAll,
    PrDdChDef,
    MtStOk,
    MtStMuted,
    MtStRomOk,
    MtStLoading,
    MtStNoRom,
    MtStUsbBad,
    MtStEngMt,
    MtStEngSc,
    MtStFm,
    MtStConnected,
    MtStSearching,
    MtStStandby,
    MtStRecording,
    PrRomTitle,
    PrRomHelp,
    PrRomAuto,
    PrRomFm,
    PrRomSfNone,
    PrRomScAuto,
    PrRomScMk2,
    PrRomAutoShort,
    PrRomSfNoneShort,
    PrRomScMk1,
    PrRomGsSame,
    PrRomMtNone,
    PrRomSame,
    PrRomUnknown,
    PrRomWhyUnknown,
    PrRomWhyNopcm,
    PrRomWhyNofiles,
    PrRomHeavy,
    PrRomWhyMissing,
    MidiTestNone,
    MidiTestNoch,
    MidiRomChanged,
    MidiRomBad,
    MidiMoved,
    MidiPlugged,
    MidiUnplugged,
    MidiFull,
    MidiNeed1,
    MidiNeed2,
    MidiNeed3,
    MidiNeed4,
    MidiSynthSet,
    PrHelp1,
    PrHelp2,
    RecEmpty,
    RecGone,
    NwTitle,
    NwWired,
    NwWiredOn,
    NwWiredOff,
    NwBootWait,
    NwNoWait,
    NwSec,
    NwNtp,
    NwServer,
    NwKriss,
    NwTz,
    NwKorea,
    NwAddr,
    NwManual,
    NwAuto,
    NwMask,
    NwGw,
    NwReconnect,
    NwPing,
    NwRun,
    NwStatus,
    NwDiag,
    NwClock,
    NwStOff,
    NwStConn,
    NwStNolan,
    NwStNot,
    NwStCable,
    NwStDhcp,
    NwNoHost,
    NwWifiNote,
    NwKeys,
    NwEditKeys,
    NwBadAddr,
    NwPingWait,
    NwPingOk,
    NwPingNone,
    NwPingNoip,
    NwRenewed,
    NwApplied,
    NwNextBoot,
    NwWifiNotYet,
    NwClkNone,
    NwClkBusy,
    NwClkOff,
    NwOn,
    NwSaved,
    NwWiredHint,
    NwSwNow,
    NwNeedCart,
    NwNetDup,
    NwWifiTitle,
    NwWifiSearching,
    NwWifiSearchingShort,
    NwWifiList,
    NwWifiNone,
    NwWifiPassword,
    NwWifiConnecting,
    NwWifiChoose,
    NwWifiGettingIp,
    NwWifiNotFound,
    NwWifiFailed,
    NwWifiWrongPass,
    NwWifiRefused,
    NwWifiUnsupported,
    NwWifiPassLen,
    NwWifiSaved,
    NwWifiKeysList,
    NwWifiKeysSaved,
    NwWifiSavedTitle,
    NwWifiSavedNone,
    NwWifiRemoved,
    NwWifiToastUp,
    NwWifiAlready,
    NwWifiTag,
    NwWifiSw,
    NwWifiPassRow,
    NwWifiEnter,
    NwWifiHint,
    NwWifiKeysPass,
    NwWifiCaseLower,
    NwWifiCaseUpper,
    NwWifiKeysBusy,
    NwWifiOffNotEnabled,
    NwWifiOffNoFiles,
    NwWifiOffNoDevice,
    NwCard,
    NwCardInt,
    NwCardBlock,
    NwCardNative,
    NwCardInuse,
    NwCardWait,
    NwCardNext,
    NwCardOff,
    NwCardPick,
    NwCardFound,
    NwCardNote1,
    NwCardNote2,
    NwCardPopKeys,
    NwCardKeys,
    NwCardSet,
    NwCardNow,
    NwCardInstead,
    NwCardFailed,
    VbMakeAsk,
    VbAskKeys,  // 9.0.23 S_VHD_ASK_KEYS
    VbBtnThis,  // 9.0.23 S_VHD_BTN_THIS
    VbBtnNew,  // 9.0.23 S_VHD_BTN_NEW
    VbName,  // 9.0.23 S_VHD_NAME
    VbSize,  // 9.0.23 S_VHD_SIZE
    VbFmt,  // 9.0.23 S_VHD_FMT
    VbSave,  // 9.0.23 S_VHD_SAVE
    VbCancel,  // 9.0.23 S_VHD_CANCEL
    VbFormKeys,  // 9.0.23 S_VHD_FORM_KEYS
    VbExists,  // 9.0.23 S_VHD_EXISTS
    VbTNew,
    VbTSet,
    VbUsed,
    VbOverLock,
    VbOverRaise,
    VbFree,
    VbEff,
    VbAutoShort,
    VbNote1,
    VbNote2,
    VbRaised,
    VnTitle,
    VnSet,
    VnNeeded,
    VnT0,
    VnT1,
    VnT2,
    VnSug,
    VnMbMore,
    VnNogrow,
    VnToobig,
    VnExpl1,
    VnExpl2,
    VnB0a,
    VnB0b,
    VnB1,
    VnB2,
    VnKeys,
    VnRaised,
    VnToastNeeds,
    VnToastSet,
    OvScan,  // 9.0.23 S_OV_SCAN
    OvSave,  // 9.0.23 S_OV_SAVE
    OvLoad,  // 9.0.23 S_OV_LOAD
    OvPause,  // 9.0.23 S_OV_PAUSE
    OvCont,  // 9.0.23 S_OV_CONT
    OvShot,  // 9.0.23 S_OV_SHOT
    OvMenu,  // 9.0.23 S_OV_MENU
    OvReset,  // 9.0.23 S_OV_RESET
    OvPower,  // 9.0.23 S_OV_POWER
    OvVol,  // 9.0.23 S_OV_VOL
    OvMute,  // 9.0.23 S_OV_MUTE
    OvX1,  // 9.0.23 S_OV_X1
    OvXmax,  // 9.0.23 S_OV_XMAX
    OvGrpCart,  // 9.0.23 S_OV_GRP_CART
    OvGrpMedia,  // 9.0.23 S_OV_GRP_MEDIA
    OvEmpty,  // 9.0.23 S_OV_EMPTY
    OvEmptyS,  // 9.0.23 S_OV_EMPTY_S
    OvHint1,  // 9.0.23 S_OV_HINT1
    OvHint2,  // 9.0.23 S_OV_HINT2
    OvDrive,  // 9.0.23 S_OV_DRIVE
    OvSlot,  // 9.0.23 S_OV_SLOT
    OvWp,  // 9.0.23 S_OV_WP
    KmSub,  // 9.0.23 S_KM_SUB
    KmDefkeys,  // 9.0.23 S_KM_DEFKEYS
    KmMykeys,  // 9.0.23 S_KM_MYKEYS
    KmNokey,  // 9.0.23 S_KM_NOKEY
    KmLegNone,  // 9.0.23 S_KM_LEG_NONE
    KmLegChg,  // 9.0.23 S_KM_LEG_CHG
    KmNoneRow,  // 9.0.23 S_KM_NONE_ROW
    KmKeys,  // 9.0.23 S_KM_KEYS
    KmViewDef,  // 9.0.23 S_KM_VIEW_DEF
    KmViewMach,  // 9.0.23 S_KM_VIEW_MACH
    AskUsed,  // 9.0.23 S_ASK_USED
    AskYesno,  // 9.0.23 S_ASK_YESNO
    SlotMap,  // 9.0.23 S_SLOT_MAP
    MtTabDev,
    MtTabDevBad,
    MtTabFx,
    MtHead,
    MtHint,
    MtEmpty,
    MtNameGm,
    MtNameUsb,
    MtNameFile,
    MtSubCm32,
    MtSubReal,
    MtSubFm,
    MtSubSf,
    MtSubGssf,
    MtSubExt,
    MtSubRec,
    MtCapMt32,
    MtCapEngine,
    MtCapSf,
    MtCapGssf,
    MtCapSc55,
    MtCapDevice,
    MtCapSave,
    MtChCap,
    MtChAll,
    MtVolCap,
    MtPanCap,
    MtVolVal,
    MtPanCenter,
    MtBtnTest,
    MtBtnDel,
    MtUsbName,
    GrpSpeed,  // 9.0.23 S_GRP_SPEED
    GrpState,  // 9.0.23 S_GRP_STATE
    GrpFunc,  // 9.0.23 S_GRP_FUNC
    Resume1Info,  // 9.0.23 S_RESUME1_INFO
    Resume2Info,  // 9.0.23 S_RESUME2_INFO
    SelectRom,  // 9.0.23 S_SELECT_ROM
    SelectDisk,  // 9.0.23 S_SELECT_DISK
    SelectTape,  // 9.0.23 S_SELECT_TAPE
    SelectHd,  // 9.0.23 S_SELECT_HD
    RomFilter,  // 9.0.23 S_ROM_FILTER
    DiskFilter,  // 9.0.23 S_DISK_FILTER
    TapeFilter,  // 9.0.23 S_TAPE_FILTER
    HdFilter,  // 9.0.23 S_HD_FILTER
    BrowseKeys,  // 9.0.23 S_BROWSE_KEYS
    BrowseKeysNm,  // 9.0.23 S_BROWSE_KEYS_NM
    BrowseKeysRom,
    BrowseKeysZip,  // 9.0.23 S_BROWSE_KEYS_ZIP
    BrowseKeysZiprom,
    Drives,  // 9.0.23 S_DRIVES
    ColName,  // 9.0.23 S_COL_NAME
    ColType,  // 9.0.23 S_COL_TYPE
    ColMapper,  // 9.0.23 S_COL_MAPPER
    ColSize,  // 9.0.23 S_COL_SIZE
    FileName,  // 9.0.23 S_FILE_NAME
    CannotRead,  // 9.0.23 S_CANNOT_READ
    EmptyDisk,  // 9.0.23 S_EMPTY_DISK
    EmptyTape,  // 9.0.23 S_EMPTY_TAPE
    EmptyHd,  // 9.0.23 S_EMPTY_HD
    SelectMidi,
    MidiFilter,
    EmptyMidi,
    BrowseKeysMidi,
    EmptyZip,  // 9.0.23 S_EMPTY_ZIP
    DirNewKeys,  // 9.0.23 S_DIR_NEW_KEYS
    DelAsk,  // 9.0.23 S_DEL_ASK
    DelKeys,  // 9.0.23 S_DEL_KEYS
    DelInuse,  // 9.0.23 S_DEL_INUSE
    VhdTitle,  // 9.0.23 S_VHD_TITLE
    VhdSub,  // 9.0.23 S_VHD_SUB
    VhdBkeys,  // 9.0.23 S_VHD_BKEYS
    DirName,  // 9.0.23 S_DIR_NAME
    AutoCtrlToast,  // 9.0.23 S_AUTO_CTRL_T
    PrAutoCtrl,  // 9.0.23 S_AUTO_CTRL
    PrBootCtrl,  // 9.0.23 S_BOOT_CTRL
    PrDiskAccel,  // 9.0.23 S_DISK_ACCEL
    UsbPulled,
    UsbBack,
    MeMachine,
    MeSlotLayout,
    MeTabMemory,
    MeTabChips,
    MeTabBody,
    MeSecSystem,
    MeBoardType,
    MePrimaryR,
    MeExpand4,
    MeExtSlots,
    MeCart1,
    MeCart2,
    MeSecVideo,
    MeVideoChip,
    MeVideoRam,
    MeVramNote,
    MeSecCpu,
    MeZ80Freq,
    MeR800Freq,
    MeCpuNote,
    MeSecFdc,
    MeDriveCount,
    MeCmosUse,
    MeBattUse,
    MeCmosNote,
    MeSecInfo,
    MeSaveB,
    MeSaveAsB,
    MeRunB,
    MeCloseB,
    MeKeysMain,
    MeKeysDrop,
    MeDirtySwitch,
    MeDiscardB,
    MeKeepB,
    RlSound,
    RlSlot,
    RlDisk,
    RlTape,
    RlHard,
    RlEmpty,
    RlVhd,
    RlSndAll,
    SpkOff,
    SpkLow,
    SpkHigh,
    MidiPickBusy,
    MidiOneGs,
    MidiOneMt,
    MachineFallback,
    HtStart,  // 9.0.23 S_HT_START
    HtMenu,
    HtMedia,
    HtMachine,
    HtSound,
    HtVideo,
    HtInput,
    HtState,
    HtShortcuts,  // 9.0.23 S_HT_SHORTCUTS
    HtTrouble,  // 9.0.23 S_HT_TROUBLE
}

pub const N: usize = 1057;

pub static TAB: [[&str; LANGS]; N] = [
    ["계속", "Resume", "続ける", "", "", "", "", "", "", ""],
    ["디스크 바꾸기 (F9)", "Change disk (F9)", "ディスクの入れ替え (F9)", "", "", "", "", "", "", ""],
    ["믹서", "Mixer", "ミキサー", "", "", "", "", "", "", ""],
    ["상태 저장", "Save state", "状態の保存", "", "", "", "", "", "", ""],
    ["상태 불러오기", "Load state", "状態の読み込み", "", "", "", "", "", "", ""],
    ["키 편집기", "Key Editor", "キーエディタ", "", "", "", "", "", "", ""],
    ["시스템 보기", "System view", "システム表示", "", "", "", "", "", "", ""],
    ["끝내기", "Quit", "終了", "", "", "", "", "", "", ""],
    ["(폴더나 롬 파일이 없습니다)", "(no folders or ROM files here)", "(フォルダやROMファイルがありません)", "", "", "", "", "", "", ""],
    ["기종 선택...", "Select Machine...", "機種の選択...", "", "", "", "", "", "", ""],
    ["Enter 선택   ↑/↓ 이동   Tab·Shift+Tab 세대   ←/→ 세대   1~4 세대   A-Z 이동   Esc 취소", "Enter select   ↑/↓ move   Tab·Shift+Tab generation   1~4 generation   A-Z jump   Esc cancel", "Enter 選択   ↑/↓ 移動   Tab·Shift+Tab 世代   1~4 世代   A-Z 移動   Esc 取消", "", "", "", "", "", "", ""],
    ["이 기종을 켤 수 없습니다:", "Cannot start this machine:", "この機種は起動できません:", "", "", "", "", "", "", ""],
    ["BIOS 없음:", "BIOS missing:", "BIOSがありません:", "", "", "", "", "", "", ""],
    ["(지원 안 함)", "(not supported)", "(未対応)", "", "", "", "", "", "", ""],
    ["config.ini 오류", "config.ini error", "config.iniのエラー", "", "", "", "", "", "", ""],
    ["바꾼 값은 바로 쓰임 - 다음 부팅에도 쓰려면 '설정 저장'", "Changes apply now - choose 'Save settings' to keep them", "変更はすぐに使われます - 次回も使うには「設定の保存」", "", "", "", "", "", "", ""],
    ["MSX 마우스 포트", "MSX mouse port", "MSXマウスのポート", "", "", "", "", "", "", ""],
    ["끔", "Off", "オフ", "", "", "", "", "", "", ""],
    ["포트 {}", "Port {}", "ポート{}", "", "", "", "", "", "", ""],
    ["텍스트 (.TXT)", "Text (.TXT)", "テキスト (.TXT)", "", "", "", "", "", "", ""],
    ["Virtual Soft MIDI 음원", "Virtual Soft MIDI synth", "Virtual Soft MIDI音源", "", "", "", "", "", "", ""],
    ["FM (내장 음색)", "FM (built-in voices)", "FM (内蔵音色)", "", "", "", "", "", "", ""],
    ["SoundFont", "SoundFont", "SoundFont", "", "", "", "", "", "", ""],
    ["MT-32 / CM-32L (롬, MidiSound\\MT32)", "MT-32 / CM-32L (ROM, MidiSound\\MT32)", "MT-32 / CM-32L (ROM, MidiSound\\MT32)", "", "", "", "", "", "", ""],
    ["SC-55 (롬, MidiSound\\SC55)", "SC-55 (ROM, MidiSound\\SC55)", "SC-55 (ROM, MidiSound\\SC55)", "", "", "", "", "", "", ""],
    ["FM Towns (YM2612 + RF5C68) - 슬롯 안 씀, PCM 은 음소거", "FM Towns (YM2612 + RF5C68) - no slot, PCM muted", "FM Towns (YM2612 + RF5C68) - スロット不要、PCMはミュート", "", "", "", "", "", "", ""],
    ["설정 저장 (x86msx.ini)", "Save settings (x86msx.ini)", "設定の保存 (x86msx.ini)", "", "", "", "", "", "", ""],
    ["돌아가기", "Back", "戻る", "", "", "", "", "", "", ""],
    ["바뀜 - 저장 안 함", "Changed - not saved", "変更あり - 未保存", "", "", "", "", "", "", ""],
    ["저장함", "Saved", "保存しました", "", "", "", "", "", "", ""],
    ["저장 못 함", "Could not save", "保存できません", "", "", "", "", "", "", ""],
    ["저장 못 함 (바쁨)", "Could not save (busy)", "保存できません (ビジー)", "", "", "", "", "", "", ""],
    ["저장 못 함 (저장할 폴더가 없음)", "Could not save (no folder to save into)", "保存できません (保存先のフォルダがありません)", "", "", "", "", "", "", ""],
    ["저장 못 함 (자리 없음)", "Could not save (no space)", "保存できません (空きがありません)", "", "", "", "", "", "", ""],
    ["저장 못 함 (너무 큼)", "Could not save (too large)", "保存できません (大きすぎます)", "", "", "", "", "", "", ""],
    ["저장 못 함 (USB)", "Could not save (USB)", "保存できません (USB)", "", "", "", "", "", "", ""],
    ["저장 못 함 (시간 초과)", "Could not save (timeout)", "保存できません (タイムアウト)", "", "", "", "", "", "", ""],
    ["저장 못 함 (메모리)", "Could not save (memory)", "保存できません (メモリ)", "", "", "", "", "", "", ""],
    ["저장 못 함 (USB 를 넘겨받지 않음)", "Could not save (USB not taken over)", "保存できません (USBを使っていません)", "", "", "", "", "", "", ""],
    ["저장 못 함 (쓰기 보호)", "Could not save (write-protected)", "保存できません (書き込み禁止)", "", "", "", "", "", "", ""],
    ["저장 못 함 (이 USB 의 파일 시스템에는 쓸 수 없음)", "Could not save (cannot write to this USB's file system)", "保存できません (このUSBのファイルシステムには書けません)", "", "", "", "", "", "", ""],
    ["저장 못 함 (쓴 내용이 다시 읽으면 다름)", "Could not save (data read back differs)", "保存できません (読み戻すと内容がちがいます)", "", "", "", "", "", "", ""],
    ["저장 못 함 (경로가 너무 길거나 쓸 수 없는 이름)", "Could not save (path too long or invalid name)", "保存できません (パスが長すぎるか使えない名前)", "", "", "", "", "", "", ""],
    ["카트리지 SRAM", "Cartridge SRAM", "カートリッジSRAM", "", "", "", "", "", "", ""],
    ["스크린샷", "Screenshot", "スクリーンショット", "", "", "", "", "", "", ""],
    ["소리 저장", "Sound recording", "サウンド保存", "", "", "", "", "", "", ""],
    ["영상 저장", "Video recording", "ビデオ保存", "", "", "", "", "", "", ""],
    ["상태 저장", "Save state", "状態の保存", "", "", "", "", "", "", ""],
    ["설정 저장", "Save settings", "設定の保存", "", "", "", "", "", "", ""],
    ["가상 하드", "Virtual hard disk", "仮想ハードディスク", "", "", "", "", "", "", ""],
    ["프린터 출력", "Printer output", "プリンター出力", "", "", "", "", "", "", ""],
    ["디스크", "Disk", "ディスク", "", "", "", "", "", "", ""],
    ["USB 를 넘겨받지 않아 쓸 수 없음", "Not available: the USB was not taken over", "使えません: USBを使っていません", "", "", "", "", "", "", ""],
    ["메모리가 모자람", "Out of memory", "メモリが足りません", "", "", "", "", "", "", ""],
    ["확인 (Enter)", "OK (Enter)", "OK (Enter)", "", "", "", "", "", "", ""],
    ["Enter 켜기/끄기, Esc 닫기", "Enter on/off, Esc close", "Enter オン/オフ、Esc 閉じる", "", "", "", "", "", "", ""],
    ["마스터 (전체 음량)", "Master (overall volume)", "マスター (全体の音量)", "", "", "", "", "", "", ""],
    ["닫기", "Close", "閉じる", "", "", "", "", "", "", ""],
    ["Up/Down 줄, Enter = PC 키 정하기(그 키를 누름), Left = 이 MSX 키로 바꾼 것을 기본으로, Esc 닫기", "Up/Down row, Enter = set a PC key (press it), Left = reset keys mapped to this MSX key, Esc close", "Up/Down 行、Enter = PCキー設定 (そのキーを押す)、Left = このMSXキーへの変更を標準に戻す、Esc 閉じる", "", "", "", "", "", "", ""],
    ["오른쪽 = 지금 그 MSX 키를 누르는 PC 키 (* = 바꾼 것, Shift 는 못 바꿈). 다음 부팅에도 쓰려면 '설정 저장'", "Right = PC keys that press this MSX key now (* = remapped, Shift cannot be changed). Choose 'Save settings' to keep", "右 = このMSXキーを押すPCキー (* = 変更あり、Shiftは変更できません)。次回も使うには「設定の保存」", "", "", "", "", "", "", ""],
    ["모두 기본으로", "All defaults", "すべて標準に", "", "", "", "", "", "", ""],
    ["{} 개 바뀜", "{} changed", "{}個変更", "", "", "", "", "", "", ""],
    ["PC 키를 누르세요 (Esc 취소)", "Press a PC key (Esc cancels)", "PCキーを押してください (Escで取消)", "", "", "", "", "", "", ""],
    ["Shift 는 못 바꿈", "Shift cannot be changed", "Shiftは変更できません", "", "", "", "", "", "", ""],
    ["(안 보냄)", "(not sent)", "(送らない)", "", "", "", "", "", "", ""],
    ["시스템 보기 (진단)", "System view (diagnostics)", "システム表示 (診断)", "", "", "", "", "", "", ""],
    ["Up/Down 줄, Left/Right 쪽 넘기기, Esc 닫기", "Up/Down row, Left/Right page, Esc close", "Up/Down 行、Left/Right ページ、Esc 閉じる", "", "", "", "", "", "", ""],
    ["불러옴", "Loaded", "読み込みました", "", "", "", "", "", "", ""],
    ["불러옴 (일부 장치는 건너뜀)", "Loaded (some devices skipped)", "読み込みました (一部の装置はそのまま)", "", "", "", "", "", "", ""],
    ["빈 슬롯", "Empty slot", "空きスロット", "", "", "", "", "", "", ""],
    ["못 불러옴 (읽기 실패)", "Could not load (read error)", "読み込めません (読み込みエラー)", "", "", "", "", "", "", ""],
    ["못 불러옴 (9.0.23 상태 파일은 아직 못 읽음)", "Could not load (9.0.23 state files are not supported yet)", "読み込めません (9.0.23の状態ファイルはまだ未対応)", "", "", "", "", "", "", ""],
    ["못 불러옴 (R 상태 파일이 아님)", "Could not load (not an R state file)", "読み込めません (Rの状態ファイルではありません)", "", "", "", "", "", "", ""],
    ["못 불러옴 (저장 때와 기종·카트리지·디스크가 다름 - 같게 시작한 뒤 불러오기)", "Could not load (machine/cartridge/disks differ from when saved - start the same way, then load)", "読み込めません (保存時と機種・カートリッジ・ディスクがちがいます - 同じ状態で起動してから読み込む)", "", "", "", "", "", "", ""],
    ["못 불러옴 (기계가 맞지 않음)", "Could not load (machine does not match)", "読み込めません (マシンが合いません)", "", "", "", "", "", "", ""],
    ["상태를 저장했습니다:", "State saved:", "状態を保存しました:", "", "", "", "", "", "", ""],
    ["상태를 저장하지 못했습니다", "Could not save the state", "状態を保存できませんでした", "", "", "", "", "", "", ""],
    ["상태를 불러왔습니다:", "State loaded:", "状態を読み込みました:", "", "", "", "", "", "", ""],
    ["상태를 불러오지 못했습니다:", "Could not load the state:", "状態を読み込めませんでした:", "", "", "", "", "", "", ""],
    ["일부 장치는 저장 뒤 구조가 바뀌어 켠 상태로 둠", "Some devices changed since saving; left at power-on state", "保存後に変わった装置は起動時の状態のまま", "", "", "", "", "", "", ""],
    ["상태 불러오기 (USB\\States)", "Load state (USB\\States)", "状態の読み込み (USB\\States)", "", "", "", "", "", "", ""],
    ["저장된 상태가 없습니다 (LCtrl+F9 바로 저장, 저장은 파일 메뉴)", "No saved states (LCtrl+F9 quick save, save from File menu)", "保存された状態がありません (LCtrl+F9 クイック保存, 保存はファイルメニュー)", "", "", "", "", "", "", ""],
    ["Enter 불러오기   ↑/↓ 고르기   Esc 닫기", "Enter load   Up/Down select   Esc close", "Enter 読み込み   ↑/↓ 選択   Esc 閉じる", "", "", "", "", "", "", ""],
    ["도움말...", "Help...", "ヘルプ...", "", "", "", "", "", "", ""],
    ["도움말", "Help", "ヘルプ", "", "", "", "", "", "", ""],
    ["Up/Down 주제, Left/Right 넘기기, Esc 닫기", "Up/Down topic, Left/Right page, Esc close", "Up/Down 項目、Left/Right ページ、Esc 閉じる", "", "", "", "", "", "", ""],
    ["입력 장치", "Input devices", "入力デバイス", "", "", "", "", "", "", ""],
    ["Tab 탭, Up/Down 줄, Left/Right 값 바꾸기, Enter 켜기/끄기, Esc 닫기", "Tab tab, Up/Down row, Left/Right change, Enter on/off, Esc close", "Tab タブ、Up/Down 行、Left/Right 変更、Enter オン/オフ、Esc 閉じる", "", "", "", "", "", "", ""],
    ["Tab 탭, Up/Down 줄, Left/Right 연결 바꾸기, Enter 키 바꾸기, Esc 닫기", "Tab tab, Up/Down row, Left/Right connection, Enter change key, Esc close", "Tab タブ、Up/Down 行、Left/Right 接続、Enter キー変更、Esc 閉じる", "", "", "", "", "", "", ""],
    ["마우스가 움직이는 빠르기", "How fast the mouse moves", "マウスの動く速さ", "", "", "", "", "", "", ""],
    ["MSX 에 마우스를 연결", "Connect a mouse to the MSX", "MSX にマウスをつなぐ", "", "", "", "", "", "", ""],
    ["마우스를 꽂을 포트", "Port the mouse is plugged into", "マウスをつなぐポート", "", "", "", "", "", "", ""],
    ["좌우를 뒤집음", "Flip left and right", "左右をはんてん", "", "", "", "", "", "", ""],
    ["위아래를 뒤집음", "Flip up and down", "上下をはんてん", "", "", "", "", "", "", ""],
    ["시험 - 마우스나 터치패드를 움직여 보세요", "Test - move the mouse or touchpad", "テスト - マウスかタッチパッドを動かしてください", "", "", "", "", "", "", ""],
    ["시험 - 조이스틱의 방향과 단추를 눌러 보세요", "Test - press the joystick directions and buttons", "テスト - ジョイスティックのレバーとボタンを押してください", "", "", "", "", "", "", ""],
    ["지금 움직이는 것: {}", "Moving now: {}", "動いている機器: {}", "", "", "", "", "", "", ""],
    ["왼쪽", "Left", "左", "", "", "", "", "", "", ""],
    ["오른쪽", "Right", "右", "", "", "", "", "", "", ""],
    ["휠", "Wheel", "ホイール", "", "", "", "", "", "", ""],
    ["연결됨: {}", "Connected: {}", "接続中: {}", "", "", "", "", "", "", ""],
    ["게임패드가 연결되어 있지 않습니다", "No gamepad connected", "ゲームパッドが接続されていません", "", "", "", "", "", "", ""],
    ["장치", "Devices", "機器", "", "", "", "", "", "", ""],
    ["설정", "Settings", "設定", "", "", "", "", "", "", ""],
    ["연결", "Connection", "接続", "", "", "", "", "", "", ""],
    ["십자키, 왼쪽 스틱 = 방향", "D-pad, left stick = move", "クロスキー、左レバー = いどう", "", "", "", "", "", "", ""],
    ["마우스 · 터치패드", "Mouse and touchpad", "マウス · タッチパッド", "", "", "", "", "", "", ""],
    ["MSX 가 지금 읽는 값 (포트 {})", "What the MSX reads now (port {})", "MSX が今読んでいる値 (ポート{})", "", "", "", "", "", "", ""],
    ["조이스틱", "Joystick", "ジョイスティック", "Joystick", "Joystick", "Joystick", "Styrspak", "Джойстик", "Joystick", "Juhtkang"],
    ["포트 1", "Port 1", "ポート1", "", "", "", "", "", "", ""],
    ["포트 2", "Port 2", "ポート2", "", "", "", "", "", "", ""],
    ["없음", "None", "なし", "", "", "", "", "", "", ""],
    ["키보드", "Keyboard", "キーボード", "", "", "", "", "", "", ""],
    ["게임패드 1", "Gamepad 1", "ゲームパッド1", "", "", "", "", "", "", ""],
    ["게임패드 2", "Gamepad 2", "ゲームパッド2", "", "", "", "", "", "", ""],
    ["(연결 안 됨)", "(not connected)", "(未接続)", "", "", "", "", "", "", ""],
    ["위", "Up", "上", "", "", "", "", "", "", ""],
    ["아래", "Down", "下", "", "", "", "", "", "", ""],
    ["왼쪽", "Left", "左", "", "", "", "", "", "", ""],
    ["오른쪽", "Right", "右", "", "", "", "", "", "", ""],
    ["버튼 A", "Button A", "ボタン A", "", "", "", "", "", "", ""],
    ["버튼 B", "Button B", "ボタン B", "", "", "", "", "", "", ""],
    ["키를 누르세요...", "Press a key...", "キーを押してください...", "", "", "", "", "", "", ""],
    ["포트 1 키 (Enter로 바꾸기)", "Port 1 keys (Enter to change)", "ポート1のキー (Enter で変更)", "", "", "", "", "", "", ""],
    ["포트 2 키 (Enter로 바꾸기)", "Port 2 keys (Enter to change)", "ポート2のキー (Enter で変更)", "", "", "", "", "", "", ""],
    ["'키보드' = 버튼마다 키 지정, '게임패드' = USB 패드 (UEFI 부팅)", "Keyboard = choose a key per button, Gamepad = USB pad (UEFI boot)", "「キーボード」=ボタンごとにキー指定、「ゲームパッド」=USBパッド (UEFI起動)", "", "", "", "", "", "", ""],
    ["마우스", "Mouse", "マウス", "Maus", "Souris", "Ratón", "Mus", "Мышь", "Mouse", "Hiir"],
    ["마우스 목록", "Mouse list", "マウス一覧", "", "", "", "", "", "", ""],
    ["연결된 마우스", "Mouse", "接続中のマウス", "", "", "", "", "", "", ""],
    ["마우스 사용", "Use mouse", "マウスを使う", "", "", "", "", "", "", ""],
    ["감도", "Sensitivity", "感度", "", "", "", "", "", "", ""],
    ["X 반전 (MSX 마우스)", "Invert X (MSX mouse)", "X反転 (MSXマウス)", "", "", "", "", "", "", ""],
    ["Y 반전 (MSX 마우스)", "Invert Y (MSX mouse)", "Y反転 (MSXマウス)", "", "", "", "", "", "", ""],
    ["상태", "Status", "状態", "", "", "", "", "", "", ""],
    ["연결됨", "Connected", "接続", "", "", "", "", "", "", ""],
    ["MSX 마우스 · 기종별 저장: ", "MSX mouse · saved per machine: ", "MSXマウス・機種ごとに保存: ", "", "", "", "", "", "", ""],
    ["파일", "File", "ファイル", "Datei", "Fichier", "Archivo", "Arkiv", "Файл", "Arquivo", "Fail"],
    ["실행", "Run", "実行", "Ausführen", "Exécution", "Ejecutar", "Kör", "Запуск", "Executar", "Käivita"],
    ["옵션", "Options", "オプション", "Optionen", "Options", "Opciones", "Alternativ", "Параметры", "Opções", "Valikud"],
    ["도구", "Tools", "ツール", "Werkzeuge", "Outils", "Herramientas", "Verktyg", "Сервис", "Ferramentas", "Tööriistad"],
    ["도움말", "Help", "ヘルプ", "Hilfe", "Aide", "Ayuda", "Hjälp", "Справка", "Ajuda", "Abi"],
    ["미디어", "Media", "メディア", "", "", "", "", "", "", ""],
    ["상태 바로 저장", "Quick Save State", "クイックセーブ", "", "", "", "", "", "", ""],
    ["상태 바로 불러오기", "Quick Load State", "クイックロード", "", "", "", "", "", "", ""],
    ["CPU 상태 저장", "Save CPU State", "CPU状態の保存", "", "", "", "", "", "", ""],
    ["CPU 상태 불러오기", "Load CPU State", "CPU状態の読み込み", "", "", "", "", "", "", ""],
    ["화면 저장", "Save Screenshot", "画面を保存", "", "", "", "", "", "", ""],
    ["소리 저장", "Audio Capture", "音声キャプチャ", "", "", "", "", "", "", ""],
    ["영상 녹화 (시작/멈춤)", "Video Capture (start/stop)", "動画録画 (開始/停止)", "", "", "", "", "", "", ""],
    ["프린터", "Printer", "プリンタ", "", "", "", "", "", "", ""],
    ["BASIC TXT변환...", "BASIC TXT Convert...", "BASIC TXT変換...", "", "", "", "", "", "", ""],
    ["USB 안전 제거", "Safely remove USB", "Safely remove USB", "", "", "", "", "", "", ""],
    ["PC 재부팅", "Reboot PC", "PCを再起動", "PC neu starten", "Redémarrer le PC", "Reiniciar el PC", "Starta om datorn", "Перезагрузить ПК", "Reiniciar o PC", "Taaskäivita arvuti"],
    ["끝내기 (전원 끄기)", "Exit (power off)", "終了 (電源を切る)", "Beenden (ausschalten)", "Quitter (éteindre)", "Salir (apagar)", "Avsluta (stäng av)", "Выход (выключить)", "Sair (desligar)", "Välju (lülita välja)"],
    ["슬롯 1", "Slot1", "カートリッジスロット1", "Cartridge-Slot 1", "Port cartouche 1", "Ranura de cartucho 1", "Kassettplats 1", "Слот картриджа 1", "Slot de cartucho 1", "Kasseti pesa 1"],
    ["슬롯 2", "Slot2", "カートリッジスロット2", "Cartridge-Slot 2", "Port cartouche 2", "Ranura de cartucho 2", "Kassettplats 2", "Слот картриджа 2", "Slot de cartucho 2", "Kasseti pesa 2"],
    ["슬롯 3", "Slot3", "カートリッジスロット3", "", "", "", "", "", "", ""],
    ["슬롯 4", "Slot4", "カートリッジスロット4", "", "", "", "", "", "", ""],
    ["카트리지 슬롯 5", "Cartridge Slot 5", "カートリッジスロット5", "", "", "", "", "", "", ""],
    ["카트리지 6", "Cartridge 6", "カートリッジ 6", "", "", "", "", "", "", ""],
    ["카트리지 7", "Cartridge 7", "カートリッジ 7", "", "", "", "", "", "", ""],
    ["카트리지 8", "Cartridge 8", "カートリッジ 8", "", "", "", "", "", "", ""],
    ["디스크 A", "DISK A", "ディスクドライブA", "Diskettenlaufwerk A", "Lecteur de disquette A", "Unidad de disco A", "Diskettstation A", "Дисковод A", "Unidade de disquete A", "Disketiseade A"],
    ["디스크 B", "DISK B", "ディスクドライブB", "Diskettenlaufwerk B", "Lecteur de disquette B", "Unidad de disco B", "Diskettstation B", "Дисковод B", "Unidade de disquete B", "Disketiseade B"],
    ["하드 디스크", "HardDisk", "ハードディスク", "", "", "", "", "", "", ""],
    ["카셋트", "Cassette", "カセット", "", "", "", "", "", "", ""],
    ["전체해제", "Eject all", "すべて取り出す", "", "", "", "", "", "", ""],
    ["삽입", "Insert", "挿入", "Einlegen", "Insérer", "Insertar", "Sätt i", "Вставить", "Inserir", "Sisesta"],
    ["최근 파일", "Recent files", "最近のファイル", "", "", "", "", "", "", ""],
    ["특수 카트리지 삽입", "Insert Special Cartridge", "特殊カートリッジ挿入", "Spezial-Cartridge einlegen", "Insérer une cartouche spéciale", "Insertar cartucho especial", "Sätt i specialkassett", "Вставить спецкартридж", "Inserir cartucho especial", "Sisesta erikassett"],
    ["꺼내기", "Eject", "取り出し", "Auswerfen", "Éjecter", "Expulsar", "Mata ut", "Извлечь", "Ejetar", "Väljasta"],
    ["삽입 후 리셋", "Reset After Insert", "挿入後にリセット", "Reset nach dem Einlegen", "Reset après insertion", "Reiniciar al insertar", "Återställ efter isättning", "Сброс после вставки", "Reiniciar após inserir", "Lähtesta pärast sisestamist"],
    ["삽입 후 리셋", "Restart after insert", "挿入後に再起動", "", "", "", "", "", "", ""],
    ["꺼낸 뒤 다시 시작", "Restart after eject", "取り出し後に再起動", "", "", "", "", "", "", ""],
    ["꽂힌 롬", "Inserted ROM", "挿入中のROM", "", "", "", "", "", "", ""],
    ["디렉토리 삽입…", "Insert Directory…", "ディレクトリ挿入…", "", "", "", "", "", "", ""],
    ["다음 디스크", "Next disk", "次のディスク", "", "", "", "", "", "", ""],
    ["쓰기 보호", "Write protect", "書き込み禁止", "Schreibschutz", "Protection en écriture", "Protección contra escritura", "Skrivskydd", "Защита от записи", "Proteção contra gravação", "Kirjutuskaitse"],
    ["넣은 디스크", "Inserted disk", "挿入中のディスク", "", "", "", "", "", "", ""],
    ["넣은 테이프", "Inserted tape", "挿入中のテープ", "", "", "", "", "", "", ""],
    ["마스터", "Master", "マスター", "", "", "", "", "", "", ""],
    ["슬레이브", "Slave", "スレーブ", "", "", "", "", "", "", ""],
    ["가상 하드 디스크", "Virtual hard disk", "仮想ハードディスク", "", "", "", "", "", "", ""],
    ["연결, 연결 끊기 후 리셋", "Restart after connect/disconnect", "接続・切断後にリセット", "", "", "", "", "", "", ""],
    ["하드 이미지가 들어 있어 가상 하드를 쓸 수 없습니다. 이미지를 먼저 빼세요.", "A hard disk image is inserted, so a virtual hard disk cannot be used. Eject it first.", "ハードディスクイメージが挿入されているため、仮想ハードディスクは使えません。先に取り出してください。", "", "", "", "", "", "", ""],
    ["폴더 경로가 너무 깁니다:", "Folder path too long:", "フォルダのパスが長すぎます:", "", "", "", "", "", "", ""],
    ["이미 다른 드라이브에 연결된 폴더입니다:", "Folder is already connected to another drive:", "すでに別のドライブに接続されているフォルダです:", "", "", "", "", "", "", ""],
    ["가상 하드를 연결했습니다:", "Virtual disk connected:", "仮想ディスクを接続しました:", "", "", "", "", "", "", ""],
    ["가상 하드 연결을 끊었습니다:", "Virtual disk disconnected:", "仮想ディスクを切断しました:", "", "", "", "", "", "", ""],
    ["폴더 파일이 가상 하드 용량보다 큽니다:", "The folder is larger than the virtual disk:", "フォルダが仮想ディスクより大きいです:", "", "", "", "", "", "", ""],
    ["폴더 맨 위에 파일이 너무 많습니다:", "Too many files at the top of the folder:", "フォルダ直下のファイルが多すぎます:", "", "", "", "", "", "", ""],
    ["가상 하드를 연결하지 못했습니다:", "Could not connect the virtual disk:", "仮想ディスクを接続できません:", "", "", "", "", "", "", ""],
    ["MSX-DOS2에는 메모리 매퍼 RAM이 필요합니다", "MSX-DOS2 needs a memory mapper cartridge", "MSX-DOS2にはメモリマッパーRAMが必要です", "", "", "", "", "", "", ""],
    ["이 기종은 매퍼 RAM이 96 KB 미만입니다. 파일 → 미디어 → 슬롯 n → 특수 카트리지 삽입 → 외장 RAM(256 KB 이상)을 꽂아 주세요", "This machine has under 96 KB of mapper RAM. Insert External RAM (256 KB or more): File > Media > Slot n > Insert Special Cartridge", "この機種のマッパーRAMは96KBに足りません。ファイル → メディア → スロット n → 特殊カートリッジ挿入 → 外部RAM(256KB～)を挿してください", "", "", "", "", "", "", ""],
    ["새 테이프", "New Tape", "新しいテープ", "", "", "", "", "", "", ""],
    ["되감기", "Rewind", "巻き戻し", "", "", "", "", "", "", ""],
    ["기종...", "Machine...", "機種...", "", "", "", "", "", "", ""],
    ["실행 / 일시 정지", "Run / Pause", "実行 / 一時停止", "Start / Pause", "Exécuter / Pause", "Ejecutar / Pausa", "Kör / Paus", "Пуск / Пауза", "Executar / Pausar", "Käivita / Paus"],
    ["하드 리셋", "Hard Reset", "ハードリセット", "Hard-Reset", "Reset matériel", "Reinicio completo", "Hård återställning", "Аппаратный сброс", "Reset completo", "Riistvaraline lähtestus"],
    ["소프트 리셋", "Soft Reset", "ソフトリセット", "Soft-Reset", "Reset logiciel", "Reinicio suave", "Mjuk återställning", "Программный сброс", "Reset suave", "Tarkvaraline lähtestus"],
    ["전체 리셋", "Complete Reset", "完全リセット", "Vollständiger Reset", "Reset complet", "Reinicio total", "Fullständig återställning", "Полный сброс", "Reset total", "Täielik lähtestus"],
    ["리셋(CTRL 누른채)", "Reset (holding CTRL)", "リセット(CTRL押しながら)", "", "", "", "", "", "", ""],
    ["보통 속도 (100%)", "Normal speed (100%)", "通常速度 (100%)", "", "", "", "", "", "", ""],
    ["2배", "2x", "2倍", "", "", "", "", "", "", ""],
    ["4배", "4x", "4倍", "", "", "", "", "", "", ""],
    ["최대 속도", "Maximum speed", "最大速度", "", "", "", "", "", "", ""],
    ["5% 빠르게", "5% faster", "5%速く", "", "", "", "", "", "", ""],
    ["5% 느리게", "5% slower", "5%遅く", "", "", "", "", "", "", ""],
    ["속도", "Speed", "速度", "", "", "", "", "", "", ""],
    ["최대", "Max", "最大", "", "", "", "", "", "", ""],
    ["에뮬레이터", "Emulation", "エミュレーション", "Emulation", "Émulation", "Emulación", "Emulering", "Эмуляция", "Emulação", "Emuleerimine"],
    ["네트워크", "Network", "ネットワーク", "", "", "", "", "", "", ""],
    ["무선 네트워크", "Wireless network", "無線ネットワーク", "", "", "", "", "", "", ""],
    ["유선 네트워크", "Wired network", "有線ネットワーク", "", "", "", "", "", "", ""],
    ["화면", "Video", "ビデオ", "Video", "Vidéo", "Vídeo", "Video", "Видео", "Vídeo", "Video"],
    ["효과", "Effects", "エフェクト", "Effekte", "Effets", "Efectos", "Effekter", "Эффекты", "Efeitos", "Efektid"],
    ["사운드", "Sound", "サウンド", "Sound", "Son", "Sonido", "Ljud", "Звук", "Som", "Heli"],
    ["사운드 설정…", "Sound settings…", "サウンド設定…", "", "", "", "", "", "", ""],
    ["무음", "Muted", "ミュート", "Stumm", "Muet", "Silencio", "Tyst", "Без звука", "Mudo", "Vaigistatud"],
    ["출력장치", "Output device", "出力デバイス", "Ausgabegerät", "Périphérique de sortie", "Dispositivo de salida", "Utmatningsenhet", "Устройство вывода", "Dispositivo de saída", "Väljundseade"],
    ["미디", "MIDI", "MIDI", "", "", "", "", "", "", ""],
    ["음량 올리기", "Volume up", "音量を上げる", "", "", "", "", "", "", ""],
    ["음량 내리기", "Volume down", "音量を下げる", "", "", "", "", "", "", ""],
    ["무음", "Mute", "ミュート", "", "", "", "", "", "", ""],
    ["언어 · 글꼴", "Language", "言語", "Sprache", "Langue", "Idioma", "Språk", "Язык", "Idioma", "Keel"],
    ["머신 구성 편집기", "Machine Editor", "マシンエディタ", "", "", "", "", "", "", ""],
    ["단축키 편집기", "Shortcuts Editor", "ショートカットエディタ", "", "", "", "", "", "", ""],
    ["키 편집기...", "Key Editor...", "キーエディタ...", "", "", "", "", "", "", ""],
    ["믹서...", "Mixer...", "ミキサー...", "Mischpult...", "Mixeur...", "Mezclador...", "Mixer...", "Микшер...", "Mixer...", "Mikser..."],
    ["MIDI 믹서 (채널 라우팅)...", "MIDI Mixer (channel routing)...", "MIDIミキサー (チャンネル振分)...", "", "", "", "", "", "", ""],
    ["MIDI 믹서", "MIDI Mixer", "MIDIミキサー", "", "", "", "", "", "", ""],
    ["모든 음원 소리는 소리 믹서의 MIDI 채널로", "All device sound goes to the MIDI channel of the mixer", "全機器の音はミキサーのMIDIへ", "", "", "", "", "", "", ""],
    ["+ 음원 꽂기 (속성 > MIDI)", "+ Plug a device (Properties > MIDI)", "+ 機器を接続 (プロパティ > MIDI)", "", "", "", "", "", "", ""],
    ["꽂힌 음원이 없습니다", "No devices plugged", "接続機器なし", "", "", "", "", "", "", ""],
    ["←/→ 음원   ↑/↓ 줄   [ ] 값   \\\\ 처음 값   Enter 켜기/끄기   1~0 Q~Y 채널   A 모두  D 기본값   S 설정 저장   Esc 닫기", "Left/Right device   Up/Down row   [ ] value   \\\\ reset   Enter on/off   1-0 Q-Y channels 1-16   A all  D default   S save settings   Esc close", "←/→ 機器   ↑/↓ 行   [ ] 値   \\\\ 初期値   Enter オン/オフ   1~0 Q~Y ch1~16   A 全部  D 既定   S 設定の保存   Esc 閉じる", "", "", "", "", "", "", ""],
    ["GM 음원 · ", "GM module · ", "GM音源 · ", "", "", "", "", "", "", ""],
    ["내장 FM", "built-in FM", "内蔵FM", "", "", "", "", "", "", ""],
    ["SoundFont 없음 → FM", "no SoundFont → FM", "SoundFontなし → FM", "", "", "", "", "", "", ""],
    ["USB MIDI 장치", "USB MIDI device", "USB MIDI機器", "", "", "", "", "", "", ""],
    [" (없음)", " (not found)", " (なし)", "", "", "", "", "", "", ""],
    [".mid 녹음기 (Audio 폴더)", ".mid recorder (Audio folder)", ".mid録音 (Audioフォルダ)", "", "", "", "", "", "", ""],
    [" · SFG OUT 단자", " · SFG OUT jack", " · SFG OUT端子", "", "", "", "", "", "", ""],
    [" · MSX-MIDI OUT 단자", " · MSX-MIDI OUT jack", " · MSX-MIDI OUT端子", "", "", "", "", "", "", ""],
    ["롬 없음 → FM", "no ROM → FM", "ROMなし → FM", "", "", "", "", "", "", ""],
    ["화면 소스", "Video source", "映像ソース", "", "", "", "", "", "", ""],
    ["자동", "Auto", "自動", "", "", "", "", "", "", ""],
    ["겹치기 (V9990 위에 MSX)", "Overlay (V9990 over MSX)", "重ねる (MSXの上にV9990)", "", "", "", "", "", "", ""],
    ["나란히 (MSX · V9990)", "Side by side (MSX · V9990)", "並べる (MSX · V9990)", "", "", "", "", "", "", ""],
    ["VDP 종류", "VDP type", "VDPの種類", "", "", "", "", "", "", ""],
    ["기종 VDP", "Machine VDP", "機種のVDP", "", "", "", "", "", "", ""],
    ["VDP 종류를 바꿨습니다 - 기종을 다시 시작합니다", "VDP type changed - restarting the machine", "VDPの種類を変更しました - マシンを再起動します", "", "", "", "", "", "", ""],
    ["고속", "Fast", "高速", "", "", "", "", "", "", ""],
    ["입력장치", "Input Devices", "入力デバイス", "", "", "", "", "", "", ""],
    ["도움말...", "Help...", "ヘルプ...", "", "", "", "", "", "", ""],
    ["시스템", "System", "システム", "", "", "", "", "", "", ""],
    ["X86MSX에 대하여", "About X86MSX", "X86MSXについて", "Über X86MSX", "À propos de X86MSX", "Acerca de X86MSX", "Om X86MSX", "О программе X86MSX", "Sobre o X86MSX", "X86MSX teave"],
    ["들여다보기", "Inspector", "のぞき見", "", "", "", "", "", "", ""],
    ["MSX 기종", "MSX machine", "MSX機種", "MSX-Modell", "Machine MSX", "Máquina MSX", "MSX-maskin", "Модель MSX", "Máquina MSX", "MSX-masin"],
    ["음원", "Sound chips", "音源", "", "", "", "", "", "", ""],
    ["롬팩 · 디스크 · 테이프 · 하드 디스크(IDE) · 폴더를 디스크로", "ROM cartridges · disks · tapes · hard disks (IDE) · folders as disks", "ROMカートリッジ · ディスク · テープ · ハードディスク(IDE) · フォルダをディスクに", "", "", "", "", "", "", ""],
    ["이 PC", "This PC", "このPC", "", "", "", "", "", "", ""],
    ["화면", "Screen", "画面", "", "", "", "", "", "", ""],
    ["MSX는 MSX Licensing Corporation의 상표입니다.", "MSX is a trademark of MSX Licensing Corporation.", "MSXはMSX Licensing Corporationの商標です。", "", "", "", "", "", "", ""],
    ["라이선스", "License", "ライセンス", "", "", "", "", "", "", ""],
    ["버전", "Version", "バージョン", "", "", "", "", "", "", ""],
    ["MSX1 ~ MSX turbo R 에뮬레이터. 운영체제 없이 PC에서 바로 부팅합니다.", "MSX1 to MSX turbo R emulator. Boots directly on a PC without an operating system.", "MSX1〜MSX turboRエミュレータ。OSなしでPCから直接起動します。", "", "", "", "", "", "", ""],
    ["↑/↓ 스크롤  ←/→ 쪽  Esc 돌아가기", "Up/Down scroll  Left/Right page  Esc back", "↑/↓ スクロール  ←/→ ページ  Esc 戻る", "", "", "", "", "", "", ""],
    ["시스템 보기...", "System view...", "システム表示...", "", "", "", "", "", "", ""],
    ["파일 관리자...", "File Manager...", "ファイルマネージャー...", "", "", "", "", "", "", ""],
    ["이미지 만들기...", "Make Image...", "イメージ作成...", "", "", "", "", "", "", ""],
    ["USB 전체 용량 사용", "Use Full USB Capacity", "USBの全容量を使う", "Ganze USB-Kapazität nutzen", "Utiliser toute la clé USB", "Usar toda la capacidad USB", "Använd hela USB-minnet", "Использовать весь USB", "Usar toda a capacidade do USB", "Kasuta kogu USB mahtu"],
    ["진단정보", "Diagnostics (USB, keyboard, sound)", "診断情報 (USB、キーボード、サウンド)", "Diagnose", "Diagnostic", "Diagnóstico", "Diagnostik", "Диагностика", "Diagnóstico", "Diagnostika"],
    ["아직 만들지 않은 기능입니다", "Not implemented yet", "まだ実装されていない機能です", "", "", "", "", "", "", ""],
    ["인쇄한 용지 보기...", "View printed paper...", "印刷した用紙を見る...", "", "", "", "", "", "", ""],
    ["용지 찢기 (새 용지)", "Tear off paper (new paper)", "用紙を切り取る（新しい用紙）", "", "", "", "", "", "", ""],
    ["출력 안 함", "No output", "出力しない", "", "", "", "", "", "", ""],
    ["텍스트 파일로 (.txt)", "To text file (.txt)", "テキストファイルへ (.txt)", "", "", "", "", "", "", ""],
    ["원본 파일로 (.prn)", "To raw file (.prn)", "原本ファイルへ (.prn)", "", "", "", "", "", "", ""],
    ["인쇄 끝내기 (파일로 저장)", "End print job (save file)", "印刷終了 (ファイルに保存)", "", "", "", "", "", "", ""],
    ["미리보기 팝업 끔", "Preview popup off", "プレビューのポップアップなし", "", "", "", "", "", "", ""],
    ["쪽이 차거나 끝낼 때 팝업", "Popup when a page ends / on finish", "ページ終わり・終了時にポップアップ", "", "", "", "", "", "", ""],
    ["5초 쉬면 팝업", "Popup after 5 s idle", "5秒停止でポップアップ", "", "", "", "", "", "", ""],
    ["위치", "Position", "位置", "", "", "", "", "", "", ""],
    ["(연결 안 함)", "(not connected)", "(未接続)", "", "", "", "", "", "", ""],
    ["스테레오 출력 (끄면 모노)", "Stereo output (off = mono)", "ステレオ出力 (オフ = モノラル)", "", "", "", "", "", "", ""],
    ["스프라이트 보이기", "Show sprites", "スプライト表示", "", "", "", "", "", "", ""],
    ["상태 아이콘 보이기/계속 보이기/숨기기", "Status Icons: Show/Always/Hide", "状態アイコン 表示/常時表示/非表示", "", "", "", "", "", "", ""],
    ["메뉴 열기·닫기", "Open / close menu", "メニューを開く・閉じる", "", "", "", "", "", "", ""],
    ["누르는 동안 최대 속도", "Max speed while held", "押している間 最高速度", "", "", "", "", "", "", ""],
    ["파나소닉 프론트 스위치", "Panasonic front switch", "パナソニック フロントスイッチ", "", "", "", "", "", "", ""],
    ["파나소닉 일시 정지 스위치", "Panasonic pause switch", "パナソニック ポーズスイッチ", "", "", "", "", "", "", ""],
    ["일시 정지", "Paused", "一時停止", "", "", "", "", "", "", ""],
    ["속도 {}%", "Speed {}%", "速度 {}%", "", "", "", "", "", "", ""],
    ["최대 속도", "Maximum speed", "最大速度", "", "", "", "", "", "", ""],
    ["음량 {}%", "Volume {}%", "音量 {}%", "", "", "", "", "", "", ""],
    ["소리 끔", "Muted", "ミュート", "", "", "", "", "", "", ""],
    ["소프트 리셋", "Soft reset", "ソフトリセット", "", "", "", "", "", "", ""],
    ["하드 리셋", "Hard reset", "ハードリセット", "", "", "", "", "", "", ""],
    ["전체 리셋 (카트리지 모두 뺌)", "Full reset (all cartridges ejected)", "フルリセット (カートリッジをすべて外しました)", "", "", "", "", "", "", ""],
    ["{} 저장됨", "Saved {}", "{} を保存しました", "", "", "", "", "", "", ""],
    ["소리 저장 시작 (다시 누르면 끝)", "Audio capture started (press again to stop)", "音声の保存を開始 (もう一度押すと終了)", "", "", "", "", "", "", ""],
    ["영상 녹화 시작 (다시 누르면 끝)", "Video recording started (press again to stop)", "動画の録画を開始 (もう一度押すと終了)", "", "", "", "", "", "", ""],
    ["카트리지 {} 뺌", "Cartridge {} ejected", "カートリッジ{}を外しました", "", "", "", "", "", "", ""],
    ["카트리지 {} 넣음", "Cartridge {} inserted", "カートリッジ{}に挿入しました", "", "", "", "", "", "", ""],
    ["게임 DB 에 등록", "Add to game database", "ゲームDBに追加", "", "", "", "", "", "", ""],
    ["이 게임은 {} 에서만 실행됩니다", "This game runs only on {}", "このゲームは {} でのみ動きます", "", "", "", "", "", "", ""],
    ["이 게임은 {} 음원을 씁니다", "This game uses {} sound", "このゲームは {} 音源を使います", "", "", "", "", "", "", ""],
    ["게임 DB 에 등록함: {}", "Added to game database: {}", "ゲームDBに追加しました: {}", "", "", "", "", "", "", ""],
    ["게임 DB 에 저장하지 못함", "Could not save the game database", "ゲームDBを保存できません", "", "", "", "", "", "", ""],
    ["게임 데이터베이스", "Game database", "ゲームデータベース", "", "", "", "", "", "", ""],
    ["게임 DB", "Game database", "ゲームDB", "", "", "", "", "", "", ""],
    ["전체", "All", "すべて", "", "", "", "", "", "", ""],
    ["기종 정보", "With info", "機種情報", "", "", "", "", "", "", ""],
    ["추가", "Added", "追加", "", "", "", "", "", "", ""],
    ["원본", "Original", "原本", "", "", "", "", "", "", ""],
    ["보기", "View", "表示", "", "", "", "", "", "", ""],
    ["글자를 치면 제목으로 찾습니다", "Type to search by title", "文字を入力するとタイトルで検索", "", "", "", "", "", "", ""],
    ["게임", "Game", "ゲーム", "", "", "", "", "", "", ""],
    ["음원", "Sound", "音源", "", "", "", "", "", "", ""],
    ["기종", "Machine", "機種", "", "", "", "", "", "", ""],
    ["출처", "Source", "出所", "", "", "", "", "", "", ""],
    ["날짜", "Date", "日付", "", "", "", "", "", "", ""],
    ["지금 게임 추가", "Add current game", "今のゲームを追加", "", "", "", "", "", "", ""],
    ["저장", "Save", "保存", "", "", "", "", "", "", ""],
    ["정보 지우기", "Clear info", "情報を消す", "", "", "", "", "", "", ""],
    ["맞는 게임이 없습니다", "No matching game", "ゲームが見つかりません", "", "", "", "", "", "", ""],
    ["고쳤습니다 (창을 닫으면 USB 에 씁니다)", "Changed (written to USB on close)", "変更しました (閉じるとUSBに書きます)", "", "", "", "", "", "", ""],
    ["지웠습니다 (창을 닫으면 USB 에 씁니다)", "Cleared (written to USB on close)", "消しました (閉じるとUSBに書きます)", "", "", "", "", "", "", ""],
    ["자리가 없어 고치지 못했습니다", "No room, not changed", "空きがなく変更できません", "", "", "", "", "", "", ""],
    ["꽂힌 게임이 없습니다", "No game inserted", "ゲームが挿入されていません", "", "", "", "", "", "", ""],
    ["종류", "Kind", "種類", "", "", "", "", "", "", ""],
    ["게임 롬", "Game ROM", "ゲームROM", "", "", "", "", "", "", ""],
    ["유틸", "Utility", "ツール", "", "", "", "", "", "", ""],
    ["DSK", "DSK", "DSK", "", "", "", "", "", "", ""],
    ["하드", "Hard disk", "ハードディスク", "", "", "", "", "", "", ""],
    ["구분", "Class", "種類", "", "", "", "", "", "", ""],
    ["취소", "Cancel", "取消", "", "", "", "", "", "", ""],
    ["수정", "Edit", "編集", "", "", "", "", "", "", ""],
    ["옮겼습니다", "Moved", "移動しました", "", "", "", "", "", "", ""],
    ["테이프", "Tape", "テープ", "", "", "", "", "", "", ""],
    ["콜레코", "Coleco", "Coleco", "", "", "", "", "", "", ""],
    ["세가", "Sega", "Sega", "", "", "", "", "", "", ""],
    ["SVI", "SVI", "SVI", "", "", "", "", "", "", ""],
    ["실행", "Runs", "実行", "", "", "", "", "", "", ""],
    ["USB 에 저장했습니다", "Written to USB", "USBに保存しました", "", "", "", "", "", "", ""],
    ["이 USB 에 DB 파일이 없습니다", "The database file is not on this USB", "このUSBにDBファイルがありません", "", "", "", "", "", "", ""],
    ["○", "○", "○", "", "", "", "", "", "", ""],
    ["×", "×", "×", "", "", "", "", "", "", ""],
    ["↑/↓ 게임   Enter 수정   F2 보기   F3 정렬   F4 종류   Ins 지금 게임   Del 지우기   Esc 닫기", "Up/Down Game   Enter Edit   F2 View   F3 Sort   F4 Kind   Ins Current   Del Clear   Esc Close", "Up/Down ゲーム   Enter 編集   F2 表示   F3 並べ替え   F4 種類   Ins 今のゲーム   Del 消去   Esc 閉じる", "", "", "", "", "", "", ""],
    ["카트리지 {}: 이 기종에는 없는 슬롯", "Cartridge {}: no such slot on this machine", "カートリッジ{}: この機種にないスロット", "", "", "", "", "", "", ""],
    ["카트리지 {} 넣기 실패", "Cartridge {} insert failed", "カートリッジ{}の挿入に失敗", "", "", "", "", "", "", ""],
    ["빠른 저장됨", "Quick-saved", "クイックセーブしました", "", "", "", "", "", "", ""],
    ["빠른 저장 파일이 없음", "No quick-save file", "クイックセーブがありません", "", "", "", "", "", "", ""],
    ["저장할 USB 가 없음", "No USB to save to", "保存先のUSBがありません", "", "", "", "", "", "", ""],
    ["끔", "Off", "オフ", "", "", "", "", "", "", ""],
    ["켬", "On", "オン", "", "", "", "", "", "", ""],
    ["끝낼까요?", "Quit?", "終了しますか?", "", "", "", "", "", "", ""],
    ["저장 중...", "Saving...", "保存中...", "", "", "", "", "", "", ""],
    ["이미 꽂혀 있어 그대로 둡니다 (리셋 안 함)", "Already inserted - left as is (no reset)", "既に挿入済みのためそのままです (リセットなし)", "", "", "", "", "", "", ""],
    ["확장 슬롯에서는 안 도는 롬 - 설정에서 슬롯 확장을 없음으로", "This ROM may not run in an expanded slot - set Slot expander to None", "拡張スロットでは動かないROM - スロット拡張をなしに", "", "", "", "", "", "", ""],
    ["읽을 수 없습니다", "Cannot read", "読み込めません", "", "", "", "", "", "", ""],
    ["같은 폴더에 다른 디스크 이미지가 없습니다", "No other disk image in the same folder", "同じフォルダに他のディスクイメージがありません", "", "", "", "", "", "", ""],
    ["디스크 롬이 없습니다 (파일 → 미디어 → 슬롯 n → 특수 카트리지 삽입 → 디스크 인터페이스)", "No disk ROM (File > Media > Slot n > Insert Special Cartridge > Disk interface)", "ディスクROMがありません (ファイル → メディア → スロット n → 特殊カートリッジ挿入 → ディスクインターフェース)", "", "", "", "", "", "", ""],
    ["MSX2 이상에만 꽂을 수 있음: {}", "Only for MSX2 or later: {}", "MSX2 のみ: {}", "", "", "", "", "", "", ""],
    ["실행 중에는 아직 못 꽂음 (설정으로 시작할 때만): {}", "Cannot be inserted while running yet (only at start-up from the settings): {}", "実行中はまだ挿せません (設定で起動するときのみ): {}", "", "", "", "", "", "", ""],
    ["장치 메모리를 잡지 못함: {}", "Cannot allocate the device memory: {}", "デバイスのメモリを確保できません: {}", "", "", "", "", "", "", ""],
    ["리듬 롬(ym2608_adpcm_rom.bin)이 없어 리듬은 소리가 나지 않습니다", "Rhythm ROM (ym2608_adpcm_rom.bin) not found: the rhythm part will be silent", "リズム ROM (ym2608_adpcm_rom.bin) がないためリズムは無音です", "", "", "", "", "", "", ""],
    ["이 카트리지에 필요한 롬 파일이 USB 에 없습니다: {}", "The ROM file this cartridge needs is not on the USB drive: {}", "このカートリッジに必要なROMファイルがUSBにありません: {}", "", "", "", "", "", "", ""],
    ["X86 MIDI 카트리지를 꽂았습니다 (MIDI 단자용)", "X86 MIDI cartridge inserted (MIDI jack)", "X86 MIDIカートリッジを挿しました (MIDI端子用)", "", "", "", "", "", "", ""],
    ["MIDI 단자가 없고 빈 카트리지 슬롯도 없습니다", "No MIDI jack and no free cartridge slot", "MIDI端子も空きスロットもありません", "", "", "", "", "", "", ""],
    ["MIDI 읽는 중:", "Reading MIDI:", "MIDI を読み込み中:", "", "", "", "", "", "", ""],
    ["카세트 넣음: {}", "Cassette inserted: {}", "カセットを入れました: {}", "", "", "", "", "", "", ""],
    ["카세트 뺌", "Cassette ejected", "カセットを取り出しました", "", "", "", "", "", "", ""],
    ["카세트 되감음", "Cassette rewound", "カセットを巻き戻しました", "", "", "", "", "", "", ""],
    ["새 카세트 (빈 테이프, 녹음은 메모리에만)", "New cassette (blank tape, recording stays in memory)", "新しいカセット (空のテープ、録音はメモリのみ)", "", "", "", "", "", "", ""],
    ["카세트 단자가 없는 기종", "This machine has no cassette port", "カセット端子のない機種です", "", "", "", "", "", "", ""],
    ["넣은 카세트가 없습니다", "No cassette inserted", "カセットが入っていません", "", "", "", "", "", "", ""],
    ["드라이브 {}: 쓰기 보호 켬", "Drive {}: write protect on", "ドライブ{}: 書き込み禁止オン", "", "", "", "", "", "", ""],
    ["드라이브 {}: 쓰기 보호 끔", "Drive {}: write protect off", "ドライブ{}: 書き込み禁止オフ", "", "", "", "", "", "", ""],
    ["하드 디스크 뺌", "Hard disk ejected", "ハードディスクを取り出しました", "", "", "", "", "", "", ""],
    ["하드 디스크 넣음: {}", "Hard disk inserted: {}", "ハードディスクを入れました: {}", "", "", "", "", "", "", ""],
    ["IDE·SCSI 카트리지가 없음 (특수 카트리지로 먼저 꽂을 것)", "No IDE/SCSI cartridge (insert one from Insert Special first)", "IDE・SCSI カートリッジがありません (特殊カートリッジで先に挿してください)", "", "", "", "", "", "", ""],
    ["가상 하드가 연결되어 있어 하드 이미지를 넣을 수 없음", "A virtual hard disk is connected: a hard disk image cannot be inserted", "仮想ハードディスクが接続されているためイメージを入れられません", "", "", "", "", "", "", ""],
    ["빈 카트리지 슬롯이 없어 IDE 카트리지를 꽂을 수 없습니다", "No free cartridge slot for the IDE cartridge", "空きカートリッジスロットがないため、IDEカートリッジを挿せません", "", "", "", "", "", "", ""],
    ["하드 디스크를 열 수 없습니다", "Cannot open hard disk", "ハードディスクを開けません", "", "", "", "", "", "", ""],
    ["Nextor 롬을 쓸 수 없음:", "Nextor ROM not usable:", "Nextor ROM が使えません:", "", "", "", "", "", "", ""],
    ["PC를 다시 시작할까요?", "Restart the PC?", "PCを再起動しますか？", "", "", "", "", "", "", ""],
    ["X86MSX를 끝내고 전원을 끌까요?", "Quit X86MSX and power off?", "X86MSXを終了して電源を切りますか？", "", "", "", "", "", "", ""],
    ["쓰던 상태와 설정, 저장 내용을 먼저 USB에 저장합니다.", "Your state, settings and saved data are written to the USB first.", "状態・設定・保存内容を先にUSBへ保存します。", "", "", "", "", "", "", ""],
    ["예", "Yes", "はい", "", "", "", "", "", "", ""],
    ["아니오", "No", "いいえ", "", "", "", "", "", "", ""],
    ["←/→ 고르기   Enter 확인   Y 예   N 아니오   Esc 취소", "←/→ choose   Enter OK   Y Yes   N No   Esc Cancel", "←/→ 選択   Enter 決定   Y はい   N いいえ   Esc 取消", "", "", "", "", "", "", ""],
    ["하드용 카트리지 고르기", "Choose the hard disk cartridge", "ハードディスク用カートリッジの選択", "", "", "", "", "", "", ""],
    ["어떤 하드 카트리지를 꽂을까요?", "Which hard disk cartridge should be inserted?", "どのハードディスクカートリッジを挿しますか？", "", "", "", "", "", "", ""],
    ["고른 카트리지를 마지막 빈 슬롯에 꽂고 이어서 연결합니다", "The chosen cartridge goes into the last free slot, then the disk is connected", "選んだカートリッジを最後の空きスロットに挿して接続します", "", "", "", "", "", "", ""],
    ["←/→ 고르기   Enter 확인   Esc 취소", "←/→ choose   Enter OK   Esc Cancel", "←/→ 選択   Enter 決定   Esc 取消", "", "", "", "", "", "", ""],
    ["롬 종류 (매퍼)", "ROM type (mapper)", "ROMの種類 (マッパー)", "", "", "", "", "", "", ""],
    ["메모리 매퍼 (게임 카트리지)", "Memory mappers (game cartridges)", "メモリマッパー (ゲームカートリッジ)", "", "", "", "", "", "", ""],
    ["일반 ROM", "Plain ROM", "通常ROM", "", "", "", "", "", "", ""],
    ["RAM", "RAM", "RAM", "", "", "", "", "", "", ""],
    ["사운드 음원", "Sound", "サウンド音源", "", "", "", "", "", "", ""],
    ["디스크·저장 장치", "Disk / storage", "ディスク・記憶装置", "", "", "", "", "", "", ""],
    ["Up/Down 고르기   Enter 확인   Esc 취소", "Up/Down choose   Enter OK   Esc cancel", "Up/Down 選択   Enter 決定   Esc 取消", "", "", "", "", "", "", ""],
    ["DB 에 없는 롬입니다 - 종류를 고르세요 (기억해 둡니다, Esc = 취소)", "Not in the database - pick the ROM type (remembered, Esc = cancel)", "DBにないROMです - 種類を選んでください (記憶します, Esc = 取消)", "", "", "", "", "", "", ""],
    ["슬롯 구성 바뀜", "Slot layout changed", "スロット構成の変更", "", "", "", "", "", "", ""],
    ["에뮬레이터를 다시 시작할까요?", "Restart the emulator?", "エミュレータを再起動しますか？", "", "", "", "", "", "", ""],
    ["예 = 바꾼 슬롯의 카트리지를 빼고 확장을 바꿉니다.  아니오 = 그대로 둡니다.", "Yes = change the expander and pull the cartridges in that slot.  No = leave as is.", "はい = 変えるスロットのカートリッジを抜いて変更。いいえ = 元のまま。", "", "", "", "", "", "", ""],
    ["이 슬롯은 기종에서 이미 나뉘어 있어 확장할 수 없습니다", "This slot is already expanded in this machine", "このスロットは機種ですでに拡張されています", "", "", "", "", "", "", ""],
    ["이 슬롯에는 기종의 내장 장치가 있어 확장을 끌 수 없습니다", "This slot holds built-in devices of the machine, so its expansion cannot be turned off", "このスロットには機種の内蔵デバイスがあり拡張を切れません", "", "", "", "", "", "", ""],
    ["확장기 카트리지 {}개를 다시 꽂지 못했습니다", "Could not put back {} cartridge(s) from the expander", "拡張カートリッジ{}個を戻せませんでした", "", "", "", "", "", "", ""],
    ["파일 관리자...", "File Manager...", "ファイルマネージャー...", "", "", "", "", "", "", ""],
    ["파일 관리자", "File Manager", "ファイルマネージャー", "", "", "", "", "", "", ""],
    ["이미지 안 또는 USB 폴더 ↔ USB 폴더 (폴더째 복사)", "Image or USB folder ↔ USB folder (folders are copied too)", "イメージまたはUSBフォルダ ↔ USBフォルダ (フォルダごとコピー)", "", "", "", "", "", "", ""],
    ["이미지", "Image", "イメージ", "", "", "", "", "", "", ""],
    ["Tab 창   ↑/↓ 이동   Space 고르기   Enter 열기   Backspace 위로   F5 복사   F2 이름 바꾸기   Ins 새 폴더   Del 지우기   Esc 닫기", "Tab Pane   ↑/↓ Move   Space Mark   Enter Open   Backspace Up   F5 Copy   F2 Rename   Ins New folder   Del Delete   Esc Close", "Tab 窓   ↑/↓ 移動   Space 選択   Enter 開く   Backspace 上へ   F5 コピー   F2 名前変更   Ins 新規フォルダ   Del 削除   Esc 閉じる", "", "", "", "", "", "", ""],
    ["복사했습니다", "Copied", "コピーしました", "", "", "", "", "", "", ""],
    ["개 파일", " files", "個のファイル", "", "", "", "", "", "", ""],
    ["파일을 읽지 못했습니다", "Could not read the file", "ファイルを読めませんでした", "", "", "", "", "", "", ""],
    ["USB에 쓰지 못했습니다", "Could not write to the USB", "USBに書けませんでした", "", "", "", "", "", "", ""],
    ["파일이 너무 큽니다", "File is too large", "ファイルが大きすぎます", "", "", "", "", "", "", ""],
    ["디스크 이미지에 빈 자리가 모자랍니다", "Not enough free space in the disk image", "ディスクイメージの空きが足りません", "", "", "", "", "", "", ""],
    ["디스크의 파일 수가 가득 찼습니다", "The disk directory is full", "ディスクのファイル数がいっぱいです", "", "", "", "", "", "", ""],
    ["읽을 수 없는 이미지입니다 (FAT12·FAT16만)", "Cannot read this image (FAT12/FAT16 only)", "読めないイメージです (FAT12・FAT16のみ)", "", "", "", "", "", "", ""],
    ["Del을 한 번 더 누르면 지웁니다", "Press Del again to delete", "もう一度Delで削除します", "", "", "", "", "", "", ""],
    ["지웠습니다", "Deleted", "削除しました", "", "", "", "", "", "", ""],
    ["지우지 못했습니다", "Could not delete", "削除できませんでした", "", "", "", "", "", "", ""],
    ["디스크 이미지를 저장하지 못했습니다", "Could not save the disk image", "ディスクイメージを保存できませんでした", "", "", "", "", "", "", ""],
    ["MSX 이름(8+3)으로 바꿈", "renamed to MSX 8.3 name", "MSX名(8+3)に変更", "", "", "", "", "", "", ""],
    ["이름을 바꿨습니다", "Renamed", "名前を変更しました", "", "", "", "", "", "", ""],
    ["이름을 바꾸지 못했습니다", "Could not rename", "名前を変更できませんでした", "", "", "", "", "", "", ""],
    ["이름 바꾸기", "Rename", "名前変更", "", "", "", "", "", "", ""],
    ["같은 이름이 있습니다", "That name already exists", "同じ名前があります", "", "", "", "", "", "", ""],
    ["폴더를 그 안으로 복사할 수 없습니다", "Cannot copy a folder into itself", "フォルダを自身の中へコピーできません", "", "", "", "", "", "", ""],
    ["양쪽이 같은 폴더입니다", "Both panes show the same folder", "両側が同じフォルダです", "", "", "", "", "", "", ""],
    ["반대쪽에서 복사할 폴더를 여세요", "Open a folder on the other side to copy into", "反対側でコピー先フォルダを開いてください", "", "", "", "", "", "", ""],
    ["새 폴더를 만들었습니다:", "Folder created:", "フォルダを作成しました:", "", "", "", "", "", "", ""],
    ["폴더를 만들 수 없습니다:", "Cannot create folder:", "フォルダを作成できません:", "", "", "", "", "", "", ""],
    ["새 폴더 만들기", "Make New Folder", "新しいフォルダーの作成", "", "", "", "", "", "", ""],
    ["쓰기 불가: 이 USB(길)에는 아직 쓸 수 없습니다 (쓰기 보호이거나 이 길의 쓰기가 아직 없음)", "Cannot write: this USB (path) is read-only or writing is not available on this path yet", "書き込めません: このUSBは読み取りのみか、この経路の書き込みがまだありません", "", "", "", "", "", "", ""],
    ["이미지 만들기...", "Make Image...", "イメージ作成...", "", "", "", "", "", "", ""],
    ["이미지 만들기", "Make Image", "イメージ作成", "", "", "", "", "", "", ""],
    ["빈 디스크·하드 디스크 이미지", "Blank disk and hard disk images", "空のディスク・ハードディスクイメージ", "", "", "", "", "", "", ""],
    ["종류", "Kind", "種類", "", "", "", "", "", "", ""],
    ["디스크 이미지 (.dsk .di1 .di2 .360 .720)", "Disk image (.dsk .di1 .di2 .360 .720)", "ディスクイメージ (.dsk .di1 .di2 .360 .720)", "", "", "", "", "", "", ""],
    ["하드 디스크 이미지 (.hdd)", "Hard disk image (.hdd)", "ハードディスクイメージ (.hdd)", "", "", "", "", "", "", ""],
    ["형식", "Format", "形式", "", "", "", "", "", "", ""],
    ["크기", "Size", "サイズ", "", "", "", "", "", "", ""],
    ["파일 이름", "File name", "ファイル名", "", "", "", "", "", "", ""],
    ["저장 폴더", "Save folder", "保存フォルダ", "", "", "", "", "", "", ""],
    ["만들기", "Make", "作成", "", "", "", "", "", "", ""],
    ["Nextor FAT16 (파티션 1~4개, 포맷)", "Nextor FAT16 (1-4 partitions, formatted)", "Nextor FAT16 (パーティション1〜4つ、フォーマット済)", "", "", "", "", "", "", ""],
    ["MSX-DOS2 FAT12 + FAT16 (Sunrise IDE, 파티션 1~4개)", "MSX-DOS2 FAT12 + FAT16 (Sunrise IDE, 1-4 partitions)", "MSX-DOS2 FAT12 + FAT16 (Sunrise IDE、パーティション1〜4つ)", "", "", "", "", "", "", ""],
    ["빈 디스크 (MSX에서 FDISK, 6 GB까지)", "Blank disk (FDISK on the MSX, up to 6 GB)", "空のディスク (MSXでFDISK、6 GBまで)", "", "", "", "", "", "", ""],
    ["같은 이름의 파일이 이미 있습니다", "A file with this name already exists", "同じ名前のファイルがあります", "", "", "", "", "", "", ""],
    ["만들었습니다", "Made", "作成しました", "", "", "", "", "", "", ""],
    ["만들지 못했습니다", "Could not make the image", "作成できませんでした", "", "", "", "", "", "", ""],
    ["USB에 빈 자리가 모자랍니다", "Not enough free space on the USB", "USBの空き容量が足りません", "", "", "", "", "", "", ""],
    ["디스크는 MSX-DOS 1·2와 Disk BASIC 형식으로 포맷됩니다. 하드 디스크는 IDE 카트리지(Sunrise·Nextor)로 씁니다.", "Disks are formatted for MSX-DOS 1/2 and Disk BASIC. Hard disks are used with an IDE cartridge (Sunrise, Nextor).", "ディスクはMSX-DOS 1・2とDisk BASIC形式でフォーマットします。ハードディスクはIDEカートリッジ(Sunrise・Nextor)で使います。", "", "", "", "", "", "", ""],
    ["↑/↓ 항목   글자 이름   Backspace 지우기   Enter 값 고르기·만들기   Esc 닫기", "↑/↓ Item   Letters Name   Backspace Delete   Enter Choose value / Make   Esc Close", "↑/↓ 項目   文字 名前   Backspace 削除   Enter 値選択・作成   Esc 閉じる", "", "", "", "", "", "", ""],
    ["파티션 개수", "Partitions", "パーティション数", "", "", "", "", "", "", ""],
    ["이 크기는 아직 만들 수 없습니다 (이 USB 길은 큰 파일을 이어 쓰지 못함 — 더 작은 크기를 고르세요)", "This size cannot be made yet (this USB path cannot write very large files - pick a smaller size)", "このサイズはまだ作れません (このUSB経路は大きなファイルを書けません - 小さいサイズを選んでください)", "", "", "", "", "", "", ""],
    ["[이 폴더에 저장]", "[Save in this folder]", "[このフォルダに保存]", "", "", "", "", "", "", ""],
    ["USB 안전 제거", "Safely remove USB", "Safely remove USB", "", "", "", "", "", "", ""],
    ["USB 전체 용량 사용", "Use Full USB Capacity", "USBの全容量を使う", "Ganze USB-Kapazität nutzen", "Utiliser toute la clé USB", "Usar toda la capacidad USB", "Använd hela USB-minnet", "Использовать весь USB", "Usar toda a capacidade do USB", "Kasuta kogu USB mahtu"],
    ["남은 공간에 새 파티션을 만들어 파일을 복사한 뒤 바꿉니다. 중간에 실패해도 원래 USB는 그대로입니다.", "Creates a new partition in the free space, copies your files, then switches. If anything fails, the original USB stays as it was.", "空き領域に新しいパーティションを作ってファイルをコピーしてから切り替えます。途中で失敗しても元のUSBはそのままです。", "", "", "", "", "", "", ""],
    ["진행하는 동안 전원을 끄거나 USB를 뽑지 마세요.", "Do not turn off the PC or unplug the USB drive while this runs.", "処理中は電源を切ったりUSBを抜いたりしないでください。", "", "", "", "", "", "", ""],
    ["실패했습니다:", "Failed:", "失敗しました:", "", "", "", "", "", "", ""],
    ["이 셸에는 USB 블록 쓰기 길이 아직 없어 할 수 없습니다 (파티션 표를 고치는 일이라 실기 확인 전에는 하지 않음)", "This shell has no USB block-write path yet, so it cannot do this (it edits the partition table - not done before it is verified on hardware)", "このシェルにはUSBのブロック書き込み経路がまだないため実行できません (パーティション表を書き換えるため、実機での確認前は行いません)", "", "", "", "", "", "", ""],
    ["USB 를 쓰고 있는 것(하드 이미지·가상 하드·디스크·카세트)이 있으면 제거하지 않습니다. 부팅 USB 는 늘 쓰고 있어 뽑을 수 없습니다.", "A USB in use (hard disk image, virtual disk, disk, tape) is not removed. The boot USB is always in use and cannot be removed.", "使用中のUSB (ハードディスクイメージ・仮想ハード・ディスク・テープ) は取り外しません。起動USBは常に使用中で取り外せません。", "", "", "", "", "", "", ""],
    ["부팅 USB 는 늘 쓰고 있어 뽑을 수 없습니다", "The boot USB is always in use and cannot be removed", "起動USBは常に使用中のため取り外せません", "", "", "", "", "", "", ""],
    ["쓰고 있어서 제거하지 않았습니다:", "In use, not removed:", "使用中のため取り外しませんでした:", "", "", "", "", "", "", ""],
    ["뽑아도 됩니다 (다시 꽂으면 F5 로 다시 찾으세요)", "You can unplug it now (press F5 to rescan after plugging it back)", "取り外せます (つなぎ直したらF5で再検索)", "", "", "", "", "", "", ""],
    ["정리하지 못했습니다 (이 길에서는 안전 제거를 할 수 없음)", "Could not prepare it (safe removal is not available on this path)", "失敗しました (この経路では取り外せません)", "", "", "", "", "", "", ""],
    ["USB 를 다시 찾았습니다", "USB rescanned", "USBを再検索しました", "", "", "", "", "", "", ""],
    ["이 길에서는 USB 다시 찾기를 할 수 없습니다", "USB rescan is not available on this path", "この経路ではUSBの再検索はできません", "", "", "", "", "", "", ""],
    ["뽑아도 됨", "Safe to remove", "取り外せます", "", "", "", "", "", "", ""],
    ["사용 중", "In use", "使用中", "", "", "", "", "", "", ""],
    ["↑/↓ 이동   Enter 안전 제거   F5 USB 다시 찾기   Esc 닫기", "Up/Down Move   Enter Safely remove   F5 Rescan USB   Esc Close", "Up/Down 移動   Enter 取り外し   F5 USB再検索   Esc 閉じる", "", "", "", "", "", "", ""],
    ["↑/↓ 이동   Enter 폴더 열기(맨 위 줄 = 이 폴더에 저장)   Backspace 위 폴더   Esc 취소", "Up/Down Move   Enter Open folder (top row = save here)   Backspace Up   Esc Cancel", "Up/Down 移動   Enter フォルダを開く(最上行 = ここに保存)   Backspace 上へ   Esc 取消", "", "", "", "", "", "", ""],
    ["넣어 둔 디스크·하드 이미지가 있어 어느 USB 것인지 알 수 없습니다 (먼저 빼세요)", "A disk or hard disk image is inserted and its USB cannot be told (eject it first)", "挿入中のディスク・ハードイメージがあり、どのUSBか分かりません (先に取り出してください)", "", "", "", "", "", "", ""],
    ["효과", "Effects", "エフェクト", "Effekte", "Effets", "Efectos", "Effekter", "Эффекты", "Efeitos", "Efektid"],
    ["모니터 유형", "Monitor type", "モニタタイプ", "Monitortyp", "Type de moniteur", "Tipo de monitor", "Bildskärmstyp", "Тип монитора", "Tipo de monitor", "Monitori tüüp"],
    ["컬러", "Color", "カラー", "", "", "", "", "", "", ""],
    ["흑백", "Black and white", "白黒", "", "", "", "", "", "", ""],
    ["녹색", "Green", "グリーン", "", "", "", "", "", "", ""],
    ["호박색", "Amber", "アンバー", "", "", "", "", "", "", ""],
    ["모니터 에뮬레이션", "Monitor emulation", "モニタエミュレーション", "", "", "", "", "", "", ""],
    ["스캔라인", "Scanlines", "スキャンライン", "Scanlines", "Lignes de balayage", "Líneas de escaneo", "Sveplinjer", "Строки развёртки", "Linhas de varredura", "Skaneerimisjooned"],
    ["흐림", "Blur", "ぼかし", "", "", "", "", "", "", ""],
    ["잔상 (글로)", "Afterglow", "残光 (グロー)", "", "", "", "", "", "", ""],
    ["잡음", "Noise", "ノイズ", "", "", "", "", "", "", ""],
    ["가로 비율", "Aspect ratio", "横の比率", "", "", "", "", "", "", ""],
    ["4:3", "4:3", "4:3", "", "", "", "", "", "", ""],
    ["TV 비율 (점 1.14:1)", "TV (pixel 1.14:1)", "TV比率 (ドット 1.14:1)", "", "", "", "", "", "", ""],
    ["전체화면", "Full screen", "全画面", "", "", "", "", "", "", ""],
    ["밝기", "Brightness", "明るさ", "", "", "", "", "", "", ""],
    ["대비", "Contrast", "コントラスト", "", "", "", "", "", "", ""],
    ["채도", "Saturation", "彩度", "", "", "", "", "", "", ""],
    ["감마", "Gamma", "ガンマ", "", "", "", "", "", "", ""],
    ["화면 조정 기본값으로 (Enter)", "Reset picture adjustment (Enter)", "画質調整を初期値に (Enter)", "", "", "", "", "", "", ""],
    ["상태 아이콘 보이기/계속 보이기/숨기기", "Status Icons: Show/Always/Hide", "状態アイコン 表示/常時表示/非表示", "", "", "", "", "", "", ""],
    ["아이콘 보이기 (3초 뒤 숨김)", "Icons shown (hide after 3 s)", "アイコン表示 (3秒後に非表示)", "", "", "", "", "", "", ""],
    ["아이콘 계속 보이기 (3초 제한 없음)", "Icons always shown", "アイコン常時表示", "", "", "", "", "", "", ""],
    ["아이콘 숨김 (LCtrl+F11으로 다시 보이기)", "Icons hidden (LCtrl+F11 to show)", "アイコン非表示 (LCtrl+F11で再表示)", "", "", "", "", "", "", ""],
    ["LED모니터", "LED monitor", "LEDモニター", "", "", "", "", "", "", ""],
    ["모니터 (RGB)", "Monitor (RGB)", "モニタ (RGB)", "", "", "", "", "", "", ""],
    ["Yc (S-비디오)", "Yc (S-Video)", "Yc (S映像)", "", "", "", "", "", "", ""],
    ["Yc + 잡음", "Yc + Noise", "Yc + ノイズ", "", "", "", "", "", "", ""],
    ["컴포지트", "Composite", "コンポジット", "", "", "", "", "", "", ""],
    ["컴포지트 + 잡음", "Composite + Noise", "コンポジット + ノイズ", "", "", "", "", "", "", ""],
    ["Up/Down 이동, Left/Right 값 바꾸기, Enter 바꾸기/끄기, Esc 돌아가기", "Up/Down move, Left/Right change value, Enter change/off, Esc back", "Up/Down 移動、Left/Right 値の変更、Enter 変更/オフ、Esc 戻る", "", "", "", "", "", "", ""],
    ["바꾸면 바로 적용됩니다. 설정 저장을 고르면 다음 실행에도 씁니다", "Changes apply at once. Choose Save settings to keep them for the next run", "変更はすぐ反映されます。設定を保存すると次回も使います", "", "", "", "", "", "", ""],
    ["출력 안 함", "No output", "出力しない", "", "", "", "", "", "", ""],
    ["인쇄 내용을 저장했습니다:", "Print job saved:", "印刷内容を保存しました:", "", "", "", "", "", "", ""],
    ["인쇄 내용을 저장하지 못했습니다", "Could not save the print job", "印刷内容を保存できませんでした", "", "", "", "", "", "", ""],
    ["저장할 인쇄 내용이 없습니다", "Nothing printed", "保存する印刷内容がありません", "", "", "", "", "", "", ""],
    ["용지를 찢었습니다 (파일은 그대로)", "Paper torn off (file kept)", "用紙を切り取りました（ファイルはそのまま）", "", "", "", "", "", "", ""],
    ["인쇄(.prn) 저장을 켰습니다", "Print to .prn file is on", "Print to .prn file is on", "", "", "", "", "", "", ""],
    ["인쇄(.prn)가 끝났습니다", "Print to .prn file ended", "Print to .prn file ended", "", "", "", "", "", "", ""],
    ["프린터 용지", "Printer paper", "プリンター用紙", "", "", "", "", "", "", ""],
    ["PgUp/PgDn 쪽   +/- 확대   Tab 보관함   ↑↓·Enter 설정   Esc 닫기 (인쇄는 계속됩니다)", "PgUp/PgDn Page   +/- Zoom   Tab Sheets   Up/Down·Enter Settings   Esc Close (printing goes on)", "PgUp/PgDn ページ   +/- ズーム   Tab リスト   Up/Down·Enter 設定   Esc 閉じる", "", "", "", "", "", "", ""],
    ["뽑은 용지", "Sheets", "プリント済み", "", "", "", "", "", "", ""],
    ["지금 용지", "Current", "今の用紙", "", "", "", "", "", "", ""],
    ["찍는 중", "Printing", "印刷中", "", "", "", "", "", "", ""],
    ["엡손 FX-80 호환", "Epson FX-80 compatible", "エプソン FX-80", "", "", "", "", "", "", ""],
    ["번째 줄", " line", "行目", "", "", "", "", "", "", ""],
    ["보는 맛", "Look", "見え方", "", "", "", "", "", "", ""],
    ["프린터 설정", "Printer", "プリンター設定", "", "", "", "", "", "", ""],
    ["용지 다루기", "Paper", "用紙の操作", "", "", "", "", "", "", ""],
    ["인쇄 모습", "Printing", "印刷の見え方", "", "", "", "", "", "", ""],
    ["실물 속도", "Real speed", "実物の速さ", "", "", "", "", "", "", ""],
    ["바로", "At once", "すぐ", "", "", "", "", "", "", ""],
    ["인쇄 소리", "Printer sound", "印刷の音", "", "", "", "", "", "", ""],
    ["용지", "Paper", "用紙", "", "", "", "", "", "", ""],
    ["줄무늬 없음", "Plain", "しまなし", "", "", "", "", "", "", ""],
    ["줄무늬", "Striped", "しま", "", "", "", "", "", "", ""],
    ["리본", "Ribbon", "リボン", "", "", "", "", "", "", ""],
    ["컬러 리본", "Color ribbon", "カラーリボン", "", "", "", "", "", "", ""],
    ["검정 리본", "Black ribbon", "黒リボン", "", "", "", "", "", "", ""],
    ["글자", "Characters", "文字", "", "", "", "", "", "", ""],
    ["한글 MSX", "Korean MSX", "韓国 MSX", "", "", "", "", "", "", ""],
    ["MSX", "MSX", "MSX", "", "", "", "", "", "", ""],
    ["한글 모아쓰기", "Hangul join", "ハングル合成", "", "", "", "", "", "", ""],
    ["용지 길이", "Page length", "用紙の長さ", "", "", "", "", "", "", ""],
    ["11인치", "11 in", "11 インチ", "", "", "", "", "", "", ""],
    ["12인치", "12 in", "12 インチ", "", "", "", "", "", "", ""],
    ["구멍 띠 · 접는 선", "Holes and folds", "ミシン目", "", "", "", "", "", "", ""],
    ["멈춤 / 계속", "Pause / resume", "一時停止", "", "", "", "", "", "", ""],
    ["줄 · 쪽 넘기기", "Line / page feed", "ライン · ページ送り", "", "", "", "", "", "", ""],
    ["16진수로 보기", "Hex view", "16ビット表示", "", "", "", "", "", "", ""],
    ["프린터 초기화", "Reset printer", "プリンターリセット", "", "", "", "", "", "", ""],
    ["켬", "On", "オン", "", "", "", "", "", "", ""],
    ["끔", "Off", "オフ", "", "", "", "", "", "", ""],
    ["뜯어서 PDF 로 저장", "Tear off and save PDF", "PDF で保存", "", "", "", "", "", "", ""],
    ["그림(PNG)으로", "As picture (PNG)", "画像(PNG)で", "", "", "", "", "", "", ""],
    ["글자(.txt)로", "As text (.txt)", "テキスト(.txt)で", "", "", "", "", "", "", ""],
    ["버리기", "Discard", "削除", "", "", "", "", "", "", ""],
    ["버리려면 Del 을 한 번 더", "Press Del again to discard", "もう一度 Del で削除します", "", "", "", "", "", "", ""],
    ["쪽", " pages", "ページ", "", "", "", "", "", "", ""],
    ["인쇄 중 (아직 저장 전)", "Printing (not saved yet)", "印刷中 (未保存)", "", "", "", "", "", "", ""],
    ["저장했습니다:", "Saved:", "保存しました:", "", "", "", "", "", "", ""],
    ["BASIC 프로그램이 없습니다", "No BASIC program", "BASICプログラムがありません", "", "", "", "", "", "", ""],
    ["저장하지 못했습니다", "Could not save", "保存できませんでした", "", "", "", "", "", "", ""],
    ["머신 구성 편집기", "Machine Configuration Editor", "マシン構成エディタ", "", "", "", "", "", "", ""],
    ["편집할 기종 고르기 (Enter 편집, Esc 닫기)", "Pick a machine to edit (Enter edit, Esc close)", "編集する機種を選択 (Enter 編集, Esc 閉じる)", "", "", "", "", "", "", ""],
    ["롬 파일 고르기 (Enter 열기·고르기, Backspace 위로, Esc 취소)", "Pick a ROM file (Enter open/pick, Backspace up, Esc cancel)", "ROMファイルを選択 (Enter 開く・選択, Backspace 上へ, Esc キャンセル)", "", "", "", "", "", "", ""],
    ["저장할 수 없습니다. 고칠 곳 (Enter/Esc 닫기):", "Cannot save. Please fix (Enter/Esc close):", "保存できません。修正箇所 (Enter/Esc 閉じる):", "", "", "", "", "", "", ""],
    ["바뀐 내용을 저장하지 않았습니다. Enter = 버리고 닫기, Esc = 계속 편집", "Changes are not saved. Enter = discard and close, Esc = keep editing", "変更が保存されていません。Enter = 破棄して閉じる、Esc = 編集を続ける", "", "", "", "", "", "", ""],
    ["줄", "Row", "行", "", "", "", "", "", "", ""],
    ["이름이 비어 있습니다", "Name is empty", "名前が空です", "", "", "", "", "", "", ""],
    ["이름에 쓸 수 없는 글자가 있습니다 (\\ / : * ? \" < > |)", "Name has characters that cannot be used (\\ / : * ? \" < > |)", "名前に使えない文字があります (\\ / : * ? \" < > |)", "", "", "", "", "", "", ""],
    ["이름은 MSX로 시작해야 기종 목록에 나옵니다 (예: MSX2 - 내 기종)", "Name must start with MSX to appear in the machine list (e.g. MSX2 - My machine)", "名前は MSX で始まる必要があります (例: MSX2 - 自分の機種)", "", "", "", "", "", "", ""],
    ["같은 이름의 기종이 이미 있습니다. 다른 이름으로 저장하세요", "A built-in machine has this name. Save under another name", "同じ名前の標準機種があります。別の名前で保存してください", "", "", "", "", "", "", ""],
    [": 롬 파일을 고르지 않았습니다", ": no ROM file chosen", ": ROM ファイルが選ばれていません", "", "", "", "", "", "", ""],
    [": 슬롯·주소 범위가 맞지 않습니다", ": slot or address out of range", ": スロット・アドレスの範囲が正しくありません", "", "", "", "", "", "", ""],
    [": 확장하지 않은 슬롯의 서브슬롯입니다", ": subslot of a slot that is not expanded", ": 拡張していないスロットのサブスロットです", "", "", "", "", "", "", ""],
    [": 다른 줄과 주소가 겹칩니다", ": address overlaps another row", ": 他の行とアドレスが重なっています", "", "", "", "", "", "", ""],
    [": 롬 파일이 USB에 없습니다", ": ROM file not found on the USB", ": ROM ファイルが USB にありません", "", "", "", "", "", "", ""],
    ["RAM이 없습니다 (RAM 또는 메모리 매퍼 줄을 넣으세요)", "No RAM (add a RAM or Memory Mapper row)", "RAM がありません (RAM かメモリマッパーの行を追加)", "", "", "", "", "", "", ""],
    ["VDP 종류가 맞지 않습니다", "Unknown VDP type", "VDP の種類が正しくありません", "", "", "", "", "", "", ""],
    ["카트리지 슬롯 A/B 위치가 맞지 않습니다", "Cartridge slot A/B position is invalid", "カートリッジスロット A/B の位置が正しくありません", "", "", "", "", "", "", ""],
    ["제조사", "Manufacturer", "メーカー", "", "", "", "", "", "", ""],
    ["모델", "Model", "モデル", "", "", "", "", "", "", ""],
    ["키 배열", "Keyboard layout", "キー配列", "", "", "", "", "", "", ""],
    ["VDP (비디오 칩)", "VDP (video chip)", "VDP (ビデオチップ)", "", "", "", "", "", "", ""],
    ["VRAM", "VRAM", "VRAM", "", "", "", "", "", "", ""],
    ["Z80 클럭", "Z80 clock", "Z80 クロック", "", "", "", "", "", "", ""],
    ["디스크 드라이브 수", "Disk drives", "ディスクドライブ数", "", "", "", "", "", "", ""],
    ["배터리 백업", "Battery backed", "バッテリーバックアップ", "", "", "", "", "", "", ""],
    ["확장 (서브슬롯 4개)", "expanded (4 subslots)", "拡張 (サブスロット4つ)", "", "", "", "", "", "", ""],
    ["슬롯", "Slot", "スロット", "", "", "", "", "", "", ""],
    ["카트리지 슬롯 A", "Cartridge slot A", "カートリッジスロット A", "", "", "", "", "", "", ""],
    ["카트리지 슬롯 B", "Cartridge slot B", "カートリッジスロット B", "", "", "", "", "", "", ""],
    ["형식 (지원 안 함)", "type (not supported)", "種類 (未対応)", "", "", "", "", "", "", ""],
    ["이 기종의 config.ini를 읽을 수 없습니다", "Cannot read this machine's config.ini", "この機種の config.ini を読めません", "", "", "", "", "", "", ""],
    ["저장했습니다:", "Saved:", "保存しました:", "", "", "", "", "", "", ""],
    ["저장하지 못했습니다:", "Could not save:", "保存できませんでした:", "", "", "", "", "", "", ""],
    ["기본 슬롯", "Primary slot", "基本スロット", "", "", "", "", "", "", ""],
    ["서브슬롯", "Subslot", "サブスロット", "", "", "", "", "", "", ""],
    ["시작 주소", "Start address", "開始アドレス", "", "", "", "", "", "", ""],
    ["크기", "Size", "サイズ", "", "", "", "", "", "", ""],
    ["형식", "Type", "種類", "", "", "", "", "", "", ""],
    ["롬 파일", "ROM file", "ROM ファイル", "", "", "", "", "", "", ""],
    ["기종 이름 (USB\\Machines 아래 폴더 이름, MSX로 시작):", "Machine name (folder under USB\\Machines, starts with MSX):", "マシン名 (USB\\Machines のフォルダ名、MSXで始まる):", "", "", "", "", "", "", ""],
    ["글자를 입력하세요   Enter 확인   Esc 취소", "Type text   Enter OK   Esc cancel", "文字を入力   Enter 確定   Esc 取消", "", "", "", "", "", "", ""],
    ["Enter 열기·고르기   Backspace 위 폴더   Esc 취소", "Enter open/pick   Backspace parent folder   Esc cancel", "Enter 開く・選択   Backspace 上のフォルダ   Esc キャンセル", "", "", "", "", "", "", ""],
    ["↑/↓ 항목   ←/→ 값   Enter 파일 고르기   Esc 표로", "Up/Down item   Left/Right value   Enter choose file   Esc back to table", "↑/↓ 項目   ←/→ 値   Enter ファイル選択   Esc 表へ", "", "", "", "", "", "", ""],
    ["↑/↓ 항목   ←/→ 값   Enter 고치기·줄 열기   Ins 줄 추가   Del 줄 지우기   F2 저장   F4 다른 이름으로   F3 기종 고르기   Esc 닫기", "Up/Down Item   Left/Right Value   Enter Edit / open row   Ins Add row   Del Delete row   F2 Save   F4 Save as   F3 Pick machine   Esc Close", "Up/Down 項目   Left/Right 値   Enter 編集・行を開く   Ins 行を追加   Del 行を削除   F2 保存   F4 名前を付けて保存   F3 機種選択   Esc 閉じる", "", "", "", "", "", "", ""],
    ["↑/↓ 이동   Enter 열기   Esc 닫기", "Up/Down Move   Enter Open   Esc Close", "Up/Down 移動   Enter 開く   Esc 閉じる", "", "", "", "", "", "", ""],
    ["속성", "Properties", "プロパティ", "Eigenschaften", "Propriétés", "Propiedades", "Egenskaper", "Свойства", "Propriedades", "Atribuudid"],
    ["MSX 기종", "MSX machine", "MSX機種", "MSX-Modell", "Machine MSX", "Máquina MSX", "MSX-maskin", "Модель MSX", "Máquina MSX", "MSX-masin"],
    ["카트리지 슬롯 확장", "Cartridge slot expander", "カートリッジスロット拡張", "", "", "", "", "", "", ""],
    ["없음", "none", "なし", "keine", "aucune", "ninguno", "ingen", "нет", "nenhum", "puudub"],
    ["슬롯 1", "Slot1", "カートリッジスロット1", "Cartridge-Slot 1", "Port cartouche 1", "Ranura de cartucho 1", "Kassettplats 1", "Слот картриджа 1", "Slot de cartucho 1", "Kasseti pesa 1"],
    ["슬롯 2", "Slot2", "カートリッジスロット2", "Cartridge-Slot 2", "Port cartouche 2", "Ranura de cartucho 2", "Kassettplats 2", "Слот картриджа 2", "Slot de cartucho 2", "Kasseti pesa 2"],
    ["슬롯 1 + 2", "Slot 1 + 2", "スロット 1 + 2", "", "", "", "", "", "", ""],
    ["Z-80 속도", "Z-80 speed", "Z-80 速度", "", "", "", "", "", "", ""],
    ["최대 속도", "Maximum speed", "最大速度", "", "", "", "", "", "", ""],
    ["프런트 스위치", "Front switch", "フロントスイッチ", "", "", "", "", "", "", ""],
    ["화면 조정", "Picture adjustment", "画質調整", "", "", "", "", "", "", ""],
    ["VDP 명령 타이밍", "VDP command timing", "VDPコマンドタイミング", "", "", "", "", "", "", ""],
    ["스프라이트 보이기", "Show sprites", "スプライト表示", "", "", "", "", "", "", ""],
    ["한 줄 스프라이트 제한 풀기 (깜박임 줄임)", "No sprite limit per line (less flicker)", "1ラインのスプライト制限解除 (ちらつき軽減)", "", "", "", "", "", "", ""],
    ["화면 출력", "Screen output", "Screen output", "", "", "", "", "", "", ""],
    ["자동", "Automatic", "自動", "", "", "", "", "", "", ""],
    ["스피커(이어폰)", "Speaker (earphone)", "スピーカー(イヤホン)", "", "", "", "", "", "", ""],
    ["HDMI 출력", "HDMI output", "HDMI出力", "", "", "", "", "", "", ""],
    ["USB 소리 장치", "USB audio device", "USBオーディオ", "", "", "", "", "", "", ""],
    ["음량", "Volume", "音量", "Lautstärke", "Volume", "Volumen", "Volym", "Громкость", "Volume", "Helitugevus"],
    ["스테레오", "Stereo", "ステレオ", "", "", "", "", "", "", ""],
    ["모노", "Mono", "モノラル", "", "", "", "", "", "", ""],
    ["최근 파일", "Recent files", "最近のファイル", "", "", "", "", "", "", ""],
    ["탭", "Tab", "タブ", "", "", "", "", "", "", ""],
    ["소리 출력 장치", "Sound output", "音声出力", "", "", "", "", "", "", ""],
    ["열기 >", "Open >", "開く >", "", "", "", "", "", "", ""],
    ["켬", "On", "オン", "", "", "", "", "", "", ""],
    ["{} (다시 시작한 뒤)", "{} (after restart)", "{} (再起動後)", "", "", "", "", "", "", ""],
    ["기종 상태 저장 1 (실행 중인 상태까지)", "Save machine state 1 (including what is running)", "機種状態保存1（実行中の状態を含む）", "", "", "", "", "", "", ""],
    ["기종 상태 저장 2 (실행 중인 상태 제외, 켤 때 새로 부팅)", "Save machine state 2 (not what is running; cold boot on start)", "機種状態保存2（実行中の状態を除く）", "", "", "", "", "", "", ""],
    ["GT 내장 미디", "GT built-in MIDI", "GT内蔵MIDI", "", "", "", "", "", "", ""],
    ["MIDI 기계 {}", "MIDI device {}", "MIDI機器 {}", "", "", "", "", "", "", ""],
    ["(빈 자리 - Enter: 꽂기)", "(empty - Enter: plug in)", "(空き - Enter: 接続)", "", "", "", "", "", "", ""],
    ["꽂을 기계 종류", "Device kind to plug", "接続する機器の種類", "", "", "", "", "", "", ""],
    ["MT-32 / CM-32L (롬)", "MT-32 / CM-32L (ROM)", "MT-32 / CM-32L (ROM)", "", "", "", "", "", "", ""],
    ["GM 음원 (SoundFont · 내장 FM)", "GM module (SoundFont / built-in FM)", "GM音源 (SoundFont・内蔵FM)", "", "", "", "", "", "", ""],
    ["SC-55 (롬 · GS SoundFont)", "SC-55 (ROM / GS SoundFont)", "SC-55 (ROM・GS SoundFont)", "", "", "", "", "", "", ""],
    ["USB MIDI 장치 (바깥 음원)", "USB MIDI device (external)", "USB MIDI機器 (外部)", "", "", "", "", "", "", ""],
    [".mid 녹음기 (Audio 폴더)", ".mid recorder (Audio folder)", ".mid録音 (Audioフォルダ)", "", "", "", "", "", "", ""],
    ["Enter: 빼기, Left/Right: 순서", "Enter: unplug, Left/Right: order", "Enter: 取り外す、Left/Right: 並替", "", "", "", "", "", "", ""],
    ["  롬 · 음원", "  ROM / engine", "  ROM・音源", "", "", "", "", "", "", ""],
    ["  받는 채널", "  Receiving channels", "  受信ch", "", "", "", "", "", "", ""],
    ["  단자", "  Jack", "  端子", "", "", "", "", "", "", ""],
    ["  시험음 듣기", "  Play test tone", "  テスト音", "", "", "", "", "", "", ""],
    ["모두 (1~16)", "all (1-16)", "全部 (1~16)", "", "", "", "", "", "", ""],
    ["없음", "none", "なし", "", "", "", "", "", "", ""],
    ["모든 OUT 단자", "all OUT jacks", "全OUT端子", "", "", "", "", "", "", ""],
    ["Enter: 도 음 0.9 초", "Enter: C note, 0.9 s", "Enter: ドの音 0.9秒", "", "", "", "", "", "", ""],
    ["보기", "View", "表示", "", "", "", "", "", "", ""],
    ["음원 · {}대  (Enter: 공간 음향 >)", "Devices - {}  (Enter: Space effects >)", "機器 · {}個  (Enter: 空間エフェクト >)", "", "", "", "", "", "", ""],
    ["음원 · {}대 · 롬 확인 필요  (Enter: 공간 음향 >)", "Devices - {} - check ROM  (Enter: Space effects >)", "機器 · {}個 · ROM要確認  (Enter: 空間エフェクト >)", "", "", "", "", "", "", ""],
    ["공간 음향 · 모든 MIDI 에 적용  (Enter: < 음원)", "Space effects - all MIDI  (Enter: < Devices)", "空間エフェクト · 全MIDI  (Enter: < 機器)", "", "", "", "", "", "", ""],
    ["공간 음향 이펙트", "Space effects", "空間エフェクト", "", "", "", "", "", "", ""],
    ["리버브(울림)와 코러스(겹침)를 더해 소리를 풍성하게 합니다", "Adds reverb and chorus to enrich the sound", "リバーブとコーラスを加えます", "", "", "", "", "", "", ""],
    ["  리버브 세기", "  Reverb level", "  リバーブ量", "", "", "", "", "", "", ""],
    ["  잔향 길이", "  Reverb length", "  リバーブ長", "", "", "", "", "", "", ""],
    ["  코러스 세기", "  Chorus level", "  コーラス量", "", "", "", "", "", "", ""],
    ["  기본값으로", "  Defaults", "  既定へ", "", "", "", "", "", "", ""],
    ["Enter: 세기를 모두 100 % 로", "Enter: all levels to 100 %", "Enter: すべて100%に", "", "", "", "", "", "", ""],
    ["  시험음 듣기", "  Play test note", "  テスト音", "", "", "", "", "", "", ""],
    ["기본", "default", "既定", "", "", "", "", "", "", ""],
    ["  MT-32 실기 소리", "  MT-32 real DAC", "  MT-32実機音", "", "", "", "", "", "", ""],
    ["  MT-32 리버브", "  MT-32 reverb", "  MT-32リバーブ", "", "", "", "", "", "", ""],
    ["곡대로", "Song", "曲のまま", "", "", "", "", "", "", ""],
    ["룸", "Room", "ルーム", "", "", "", "", "", "", ""],
    ["홀", "Hall", "ホール", "", "", "", "", "", "", ""],
    ["플레이트", "Plate", "プレート", "", "", "", "", "", "", ""],
    ["탭딜레이", "Tap", "タップ", "", "", "", "", "", "", ""],
    ["공간 음향 설정을 바꿨습니다", "Space effects changed", "空間エフェクトを変更しました", "", "", "", "", "", "", ""],
    ["MIDI 입력 장치", "MIDI input device", "MIDI入力機器", "", "", "", "", "", "", ""],
    ["받지 않음", "Not receiving", "受信しない", "", "", "", "", "", "", ""],
    ["USB MIDI 장치로 받기", "Receive from USB MIDI device", "USB MIDI機器から受信", "", "", "", "", "", "", ""],
    ["USB MIDI 장치 → {}", "USB MIDI device -> {}", "USB MIDI機器 → {}", "", "", "", "", "", "", ""],
    [" · USB 장치 없음", " - no USB device", " · USB機器なし", "", "", "", "", "", "", ""],
    [" · 장치 확인됨", " - device found", " · 機器あり", "", "", "", "", "", "", ""],
    ["MIDI 입력 설정을 바꿨습니다", "MIDI input changed", "MIDI入力を変更しました", "", "", "", "", "", "", ""],
    ["단자: {}", "Jack: {}", "端子: {}", "", "", "", "", "", "", ""],
    ["받는 채널: 모두 (1~16)", "Channels: all (1-16)", "受信ch: 全部", "", "", "", "", "", "", ""],
    ["받는 채널: 기본값 (MT-32 = 2~10, 그 밖 = 모두)", "Channels: default (MT-32 = 2-10, others = all)", "受信ch: 既定", "", "", "", "", "", "", ""],
    ["정상", "OK", "正常", "", "", "", "", "", "", ""],
    ["꺼짐", "muted", "ミュート", "", "", "", "", "", "", ""],
    ["롬 확인됨", "ROM OK", "ROM確認", "", "", "", "", "", "", ""],
    ["읽는 중", "loading", "読込中", "", "", "", "", "", "", ""],
    ["롬 없음", "no ROM", "ROMなし", "", "", "", "", "", "", ""],
    ["USB 못 읽음", "USB unreadable", "USB読めず", "", "", "", "", "", "", ""],
    ["엔진 1대까지", "1 engine max", "1つまで", "", "", "", "", "", "", ""],
    ["엔진 1대만", "1 engine only", "1つのみ", "", "", "", "", "", "", ""],
    ["FM으로", "using FM", "FMで", "", "", "", "", "", "", ""],
    ["연결됨", "connected", "接続", "", "", "", "", "", "", ""],
    ["찾는 중", "searching", "検索中", "", "", "", "", "", "", ""],
    ["대기", "standby", "待機", "", "", "", "", "", "", ""],
    ["녹음 중", "recording", "録音中", "", "", "", "", "", "", ""],
    ["롬 · SoundFont 고르기", "Pick ROM / SoundFont", "ROM・SoundFont を選ぶ", "", "", "", "", "", "", ""],
    ["Up/Down 이동, Enter 고르기, Esc 돌아가기", "Up/Down move, Enter pick, Esc back", "Up/Down 移動、Enter 選ぶ、Esc 戻る", "", "", "", "", "", "", ""],
    ["자동 (롬 종류 이름의 파일을 찾음)", "Auto (find files by ROM-type name)", "自動 (ROM名のファイルを検索)", "", "", "", "", "", "", ""],
    ["내장 FM", "Built-in FM", "内蔵FM", "", "", "", "", "", "", ""],
    ["SoundFont 없음 (MidiSound\\SoundFont 에 .sf2 가 없음)", "No SoundFont (no .sf2 in MidiSound\\SoundFont)", "SoundFontなし (MidiSound\\SoundFont に .sf2 なし)", "", "", "", "", "", "", ""],
    ["자동 (mkII 가 있으면 mkII)", "Auto (mkII if present)", "自動 (mkIIがあればmkII)", "", "", "", "", "", "", ""],
    ["SC-55mkII", "SC-55mkII", "SC-55mkII", "", "", "", "", "", "", ""],
    ["자동", "Auto", "自動", "", "", "", "", "", "", ""],
    ["SoundFont 없음", "no SoundFont", "SoundFontなし", "", "", "", "", "", "", ""],
    ["SC-55 (원판)", "SC-55 (original)", "SC-55 (初代)", "", "", "", "", "", "", ""],
    ["GS SoundFont: GM 음원과 같은 파일", "GS SoundFont: same file as GM module", "GS SoundFont: GM音源と同じ", "", "", "", "", "", "", ""],
    ["MidiSound\\MT32 에서 롬을 찾지 못했습니다", "No ROM found in MidiSound\\MT32", "MidiSound\\MT32 にROMがありません", "", "", "", "", "", "", ""],
    ["  · 같은 롬 · 파일 {}", "  - same ROM - files {}", "  · 同じROM · ファイル {}", "", "", "", "", "", "", ""],
    ["알 수 없는 롬", "Unknown ROM", "不明なROM", "", "", "", "", "", "", ""],
    ["munt 가 알아보지 못하는 롬", "not recognized by munt", "muntが認識できないROM", "", "", "", "", "", "", ""],
    ["소리 롬(PCM) 없음", "PCM ROM missing", "PCM ROMなし", "", "", "", "", "", "", ""],
    ["파일 없음", "not found", "なし", "", "", "", "", "", "", ""],
    ["무거움", "heavy", "重い", "", "", "", "", "", "", ""],
    ["파일 모자람 {}", "missing files {}", "ファイル不足 {}", "", "", "", "", "", "", ""],
    ["소리를 낼 수 없는 기계입니다 (롬·음원 확인)", "This device cannot play now (check ROM/engine)", "この機器は今は鳴らせません (ROM・音源を確認)", "", "", "", "", "", "", ""],
    ["받는 채널이 없습니다", "No receiving channel", "受信chなし", "", "", "", "", "", "", ""],
    ["롬 · 음원을 바꿨습니다", "ROM / engine changed", "ROM・音源を変更しました", "", "", "", "", "", "", ""],
    ["고를 수 없는 롬입니다", "This ROM cannot be used", "このROMは使えません", "", "", "", "", "", "", ""],
    ["기계 순서를 바꿨습니다", "Device order changed", "機器の並びを変更しました", "", "", "", "", "", "", ""],
    ["MIDI 음원을 꽂았습니다: {}", "MIDI device plugged in: {}", "MIDI機器を接続しました: {}", "", "", "", "", "", "", ""],
    ["MIDI 음원을 뺐습니다: {}", "MIDI device unplugged: {}", "MIDI機器を取り外しました: {}", "", "", "", "", "", "", ""],
    ["더 꽂을 자리가 없습니다 (최대 4대)", "No free slot (max 4 devices)", "空きがありません (最大4つ)", "", "", "", "", "", "", ""],
    ["코어가 모자라 쓸 수 없음 (일꾼 1개 필요): {}", "Not enough CPU cores (needs 1 worker core): {}", "コアが足りないため使えません (ワーカー1個必要): {}", "", "", "", "", "", "", ""],
    ["코어가 모자라 쓸 수 없음 (일꾼 2개 필요): {}", "Not enough CPU cores (needs 2 worker cores): {}", "コアが足りないため使えません (ワーカー2個必要): {}", "", "", "", "", "", "", ""],
    ["코어가 모자라 쓸 수 없음 (일꾼 3개 필요): {}", "Not enough CPU cores (needs 3 worker cores): {}", "コアが足りないため使えません (ワーカー3個必要): {}", "", "", "", "", "", "", ""],
    ["코어가 모자라 쓸 수 없음 (일꾼 4개 이상 필요): {}", "Not enough CPU cores (needs 4 or more worker cores): {}", "コアが足りないため使えません (ワーカーが4個は必要): {}", "", "", "", "", "", "", ""],
    ["MIDI 음원 방식을 바꿨습니다", "MIDI synth mode changed", "MIDI音源方式を変更しました", "", "", "", "", "", "", ""],
    ["Up/Down 이동, Left/Right 탭·값 바꾸기, Enter 바꾸기·열기, Esc 닫기", "Up/Down move, Left/Right change tab / value, Enter change / open, Esc close", "Up/Down 移動、Left/Right タブ・値の変更、Enter 変更・開く、Esc 閉じる", "", "", "", "", "", "", ""],
    ["바꾼 설정은 USB 루트의 x86msx.ini 에 자동으로 저장됩니다", "Changed settings are saved to x86msx.ini in the USB root automatically", "変更した設定は USB ルートの x86msx.ini に自動で保存されます", "", "", "", "", "", "", ""],
    ["(비어 있음)", "(empty)", "(空き)", "", "", "", "", "", "", ""],
    ["최근 파일을 찾지 못했습니다", "Recent file not found", "最近使ったファイルが見つかりません", "", "", "", "", "", "", ""],
    ["유선 네트워크", "Wired network", "有線ネットワーク", "", "", "", "", "", "", ""],
    ["유선 (이더넷)", "Wired (Ethernet)", "有線 (イーサネット)", "", "", "", "", "", "", ""],
    ["켜짐", "On", "オン", "", "", "", "", "", "", ""],
    ["꺼짐", "Off", "オフ", "", "", "", "", "", "", ""],
    ["부팅시 기다리는 시간", "Boot wait time", "起動時の待ち時間", "", "", "", "", "", "", ""],
    ["안 기다림", "Off", "待たない", "", "", "", "", "", "", ""],
    ["{}초", "{} s", "{}秒", "", "", "", "", "", "", ""],
    ["시간 자동 맞춤", "Set clock from Internet", "時計を自動で合わせる", "", "", "", "", "", "", ""],
    ["시간 서버", "Time server", "タイムサーバー", "", "", "", "", "", "", ""],
    [" (한국표준)", " (KRISS)", " (韓国標準)", "", "", "", "", "", "", ""],
    ["시간대", "Time zone", "タイムゾーン", "", "", "", "", "", "", ""],
    [" (한국)", " (Korea)", " (韓国)", "", "", "", "", "", "", ""],
    ["주소 설정", "Address", "アドレス設定", "", "", "", "", "", "", ""],
    ["수동", "Manual", "手動", "", "", "", "", "", "", ""],
    ["자동 (DHCP)", "Automatic (DHCP)", "自動 (DHCP)", "", "", "", "", "", "", ""],
    ["서브넷 마스크", "Subnet mask", "サブネットマスク", "", "", "", "", "", "", ""],
    ["게이트웨이", "Gateway", "ゲートウェイ", "", "", "", "", "", "", ""],
    ["다시 연결", "Reconnect", "再接続", "", "", "", "", "", "", ""],
    ["핑 (게이트웨이)", "Ping (gateway)", "Ping (ゲートウェイ)", "", "", "", "", "", "", ""],
    ["Enter", "Enter", "Enter", "", "", "", "", "", "", ""],
    ["상태", "Status", "状態", "", "", "", "", "", "", ""],
    ["진단", "Diagnostics", "診断", "", "", "", "", "", "", ""],
    ["시계", "Clock", "時計", "", "", "", "", "", "", ""],
    ["꺼짐", "Off", "オフ", "", "", "", "", "", "", ""],
    ["연결됨", "Connected", "接続済み", "", "", "", "", "", "", ""],
    ["유선 랜카드 없음", "No wired adapter", "有線LANなし", "", "", "", "", "", "", ""],
    ["연결 안 됨", "Not connected", "未接続", "", "", "", "", "", "", ""],
    ["케이블 연결 안 됨", "Cable unplugged", "ケーブル未接続", "", "", "", "", "", "", ""],
    ["주소 받는 중 (DHCP)", "Getting address (DHCP)", "アドレス待ち (DHCP)", "", "", "", "", "", "", ""],
    ["USB 랜 없음 (부팅 USB 와 같은 컨트롤러의 USB 랜이 필요)", "No USB LAN (needs a USB LAN on the boot USB controller)", "USB LANなし (起動USBと同じコントローラのUSB LANが必要)", "", "", "", "", "", "", ""],
    ["무선(Wi-Fi)은 옵션 > 네트워크 > 무선 네트워크 에서 설정합니다", "Set up Wi-Fi in Options > Network > Wireless network", "無線 (Wi-Fi) はオプション > ネットワーク > 無線ネットワーク で設定します", "", "", "", "", "", "", ""],
    ["Up/Down 고르기   Left/Right 바꾸기   Enter 고치기·실행   Esc 닫기(저장)", "Up/Down select   Left/Right change   Enter edit/run   Esc close (saved)", "Up/Down 選択   Left/Right 変更   Enter 編集・実行   Esc 閉じる(保存)", "", "", "", "", "", "", ""],
    ["Enter 저장   Esc 취소   Backspace 지우기", "Enter save   Esc cancel   Backspace delete", "Enter 保存   Esc 取消   Backspace 削除", "", "", "", "", "", "", ""],
    ["주소 형식이 맞지 않습니다 (예: 192.168.0.10)", "Bad address (e.g. 192.168.0.10)", "アドレスの形式が正しくありません (例: 192.168.0.10)", "", "", "", "", "", "", ""],
    ["{} 에 핑 보냄...", "Pinging {}...", "{} に Ping 送信...", "", "", "", "", "", "", ""],
    ["{} ms 만에 응답", "Reply in {} ms", "{} ms でリプライ", "", "", "", "", "", "", ""],
    ["응답 없음", "No reply", "リプライなし", "", "", "", "", "", "", ""],
    ["핑을 보낼 주소가 없습니다 (주소를 아직 못 받음)", "No address to ping (no IP yet)", "Pingを送るアドレスがありません (IPがまだない)", "", "", "", "", "", "", ""],
    ["다시 연결합니다 (주소를 다시 받습니다)", "Reconnecting (getting the address again)", "再接続します (アドレスをもう一度もらいます)", "", "", "", "", "", "", ""],
    ["주소 설정을 바꿨습니다", "Address settings changed", "アドレス設定を変更しました", "", "", "", "", "", "", ""],
    ["{} (다음 부팅부터)", "{} (from next boot)", "{} (次回起動から)", "", "", "", "", "", "", ""],
    ["무선(Wi-Fi) 창을 열 수 없습니다", "Cannot open the Wi-Fi window", "無線 (Wi-Fi) ウィンドウを開けません", "", "", "", "", "", "", ""],
    ["아직 안 맞춤", "Not set yet", "未設定", "", "", "", "", "", "", ""],
    ["맞추는 중... ({})", "Setting... ({})", "設定中... ({})", "", "", "", "", "", "", ""],
    ["끔", "Off", "オフ", "", "", "", "", "", "", ""],
    ["켬", "On", "オン", "", "", "", "", "", "", ""],
    ["네트워크 설정을 저장했습니다", "Network settings saved", "ネットワーク設定を保存しました", "", "", "", "", "", "", ""],
    ["이 시작에는 유선 드라이버가 없어 다음 시작부터 반영됩니다 (설정에 저장)", "No wired driver in this run - applies from the next start (saved in the settings)", "この起動には有線ドライバーがないため次回起動から反映されます (設定に保存)", "", "", "", "", "", "", ""],
    ["바로 적용했습니다", "Applied now", "すぐに反映しました", "", "", "", "", "", "", ""],
    ["네트워크 카트리지를 꽂을 빈 슬롯이 없습니다", "No free slot for the network cartridge", "ネットワークカートリッジを挿す空きスロットがありません", "", "", "", "", "", "", ""],
    ["네트워크 카트리지는 하나만 쓸 수 있어 뒤의 것을 뺐습니다", "Only one network cartridge is used - the extra one was removed", "ネットワークカートリッジは1つだけ使うため、余分な方を外しました", "", "", "", "", "", "", ""],
    ["무선 네트워크", "Wireless network", "無線ネットワーク", "", "", "", "", "", "", ""],
    ["무선 네트워크 - 찾는 중... (목록이 채워집니다)", "Wireless networks - searching... (list fills in)", "無線ネットワーク - 検索中... (一覧に追加されます)", "", "", "", "", "", "", ""],
    ["찾는 중...", "Searching...", "検索中...", "", "", "", "", "", "", ""],
    ["무선 네트워크 (신호 세기)", "Wireless networks (signal strength)", "無線ネットワーク (電波レベル)", "", "", "", "", "", "", ""],
    ["찾은 네트워크가 없습니다 (F5 = 다시 찾기)", "No networks found (F5 = rescan)", "ネットワークなし (F5 = 再検索)", "", "", "", "", "", "", ""],
    ["암호: ", "Password: ", "パスワード: ", "", "", "", "", "", "", ""],
    ["연결하는 중...", "Connecting...", "接続中...", "", "", "", "", "", "", ""],
    ["무선 네트워크를 고르세요", "Choose a network", "ネットワークを選択", "", "", "", "", "", "", ""],
    ["연결됨 - 주소 받는 중", "Connected - getting IP", "接続済み - アドレス待ち", "", "", "", "", "", "", ""],
    ["공유기를 찾지 못했습니다", "Network not found", "ネットワークが見つかりません", "", "", "", "", "", "", ""],
    ["접속 실패 (암호 확인)", "Failed (check password)", "接続失敗 (パスワード確認)", "", "", "", "", "", "", ""],
    ["암호가 맞지 않습니다. 다시 입력하세요", "Wrong password. Try again", "パスワードが合いません。もう一度入力", "", "", "", "", "", "", ""],
    ["공유기가 연결을 거절했습니다 (보안 방식 WPA2 확인)", "The access point refused (check WPA2)", "接続できません (WPA2 を確認)", "", "", "", "", "", "", ""],
    ["이 공유기는 지원하지 않는 방식입니다 (WPA2 만 연결 가능)", "Not supported (WPA2 only)", "未対応方式です (WPA2 のみ)", "", "", "", "", "", "", ""],
    ["암호는 8~63 글자입니다", "The password must be 8-63 characters", "パスワードは8~63文字です", "", "", "", "", "", "", ""],
    ["연결됨 - 이 공유기와 암호를 저장했습니다", "Connected - network and password saved", "接続済み - ネットワークとパスワードを保存しました", "", "", "", "", "", "", ""],
    ["Up/Down 고르기   Enter 접속   Del 저장 목록   F4 끊기   F5 다시 찾기   Esc 돌아가기", "Up/Down select   Enter connect   Del saved list   F4 disconnect   F5 rescan   Esc back", "Up/Down 選択   Enter 接続   Del 保存一覧   F4 切断   F5 再検索   Esc 戻る", "", "", "", "", "", "", ""],
    ["Up/Down 고르기   Del 지우기   Esc 돌아가기", "Up/Down select   Del remove   Esc back", "Up/Down 選択   Del 削除   Esc 戻る", "", "", "", "", "", "", ""],
    ["저장한 무선 네트워크", "Saved wireless networks", "保存したネットワーク", "", "", "", "", "", "", ""],
    ["저장한 네트워크가 없습니다", "No saved networks", "保存したネットワークなし", "", "", "", "", "", "", ""],
    ["저장한 네트워크를 지웠습니다", "Saved network removed", "保存したネットワークを削除しました", "", "", "", "", "", "", ""],
    ["무선 연결됨", "Wi-Fi connected", "無線で接続しました", "", "", "", "", "", "", ""],
    ["이미 연결되어 있습니다", "Already connected", "すでに接続しています", "", "", "", "", "", "", ""],
    ["저장됨", "saved", "保存済み", "", "", "", "", "", "", ""],
    ["무선 (Wi-Fi)", "Wireless (Wi-Fi)", "無線 (Wi-Fi)", "", "", "", "", "", "", ""],
    ["암호", "Password", "パスワード", "", "", "", "", "", "", ""],
    ["(Enter: 찾기)", "(Enter: scan)", "(Enter: 検索)", "", "", "", "", "", "", ""],
    ["이 시작에는 무선 드라이버가 없어 다음 시작부터 반영됩니다 (설정에 저장)", "No wireless driver in this run - applies from the next start (saved in the settings)", "この起動には無線ドライバーがないため次回起動から反映されます (設定に保存)", "", "", "", "", "", "", ""],
    ["Enter 연결   Esc 취소   Backspace 지우기   우측Alt 대·소문자   Tab 눈(암호 보기)", "Enter connect   Esc cancel   Backspace delete   RAlt upper/lower   Tab eye (show)", "Enter 接続   Esc 取消   Backspace 削除   右Alt 大·小文字   Tab 目(表示)", "", "", "", "", "", "", ""],
    ["영문 소문자", "lower case", "小文字", "", "", "", "", "", "", ""],
    ["영문 대문자", "UPPER CASE", "大文字", "", "", "", "", "", "", ""],
    ["연결하는 중...   Esc 취소", "Connecting...   Esc cancel", "接続中...   Esc 取消", "", "", "", "", "", "", ""],
    ["무선이 꺼져 있습니다 (설정 파일에 NetWifi=1 을 쓰고 다시 시작하세요)", "Wi-Fi is off (write NetWifi=1 in the settings file and restart)", "無線はオフです (設定ファイルに NetWifi=1 を書いて再起動)", "", "", "", "", "", "", ""],
    ["무선 꺼짐: USB 의 DRV\\ATH10K\\firmware-6.bin 과 board-2.bin 이 없습니다", "Wi-Fi off: DRV\\ATH10K\\firmware-6.bin and board-2.bin not found on the USB drive", "無線オフ: USBの DRV\\ATH10K\\firmware-6.bin と board-2.bin がありません", "", "", "", "", "", "", ""],
    ["무선 꺼짐: 무선 어댑터(QCA9377)가 없거나 켜지 못했습니다", "Wi-Fi off: no wireless adapter (QCA9377) or it could not be started", "無線オフ: 無線アダプター(QCA9377)がないか起動できません", "", "", "", "", "", "", ""],
    ["무선 카드", "Wireless card", "無線カード", "", "", "", "", "", "", ""],
    ["내장", "internal", "内蔵", "", "", "", "", "", "", ""],
    ["블록", "block", "ブロック", "", "", "", "", "", "", ""],
    ["붙박이", "built-in driver", "内蔵ドライバー", "", "", "", "", "", "", ""],
    ["사용 중", "In use", "使用中", "", "", "", "", "", "", ""],
    ["대기", "Standby", "待機", "", "", "", "", "", "", ""],
    ["다음 부팅", "Next boot", "次回起動", "", "", "", "", "", "", ""],
    ["안 켜짐", "Not started", "未起動", "", "", "", "", "", "", ""],
    ["무선 카드 고르기", "Choose wireless card", "無線カードの選択", "", "", "", "", "", "", ""],
    ["{}개 찾음", "{} found", "{}個検出", "", "", "", "", "", "", ""],
    ["고른 카드는 다음 부팅부터 씁니다 (켜는 동안 MSX 가 멈추지 않게).", "The chosen card is used from the next boot (so the MSX never stops while it starts).", "選んだカードは次回起動から使います (起動中に MSX が止まらないように)。", "", "", "", "", "", "", ""],
    ["고른 카드는 이 PC 에 기억합니다.", "The choice is remembered for this PC.", "選んだカードはこの PC に記憶します。", "", "", "", "", "", "", ""],
    ["Up/Down 고르기   Enter 쓰기   Esc 닫기", "Up/Down select   Enter use   Esc close", "Up/Down 選択   Enter 使う   Esc 閉じる", "", "", "", "", "", "", ""],
    ["Up/Down 고르기   [ ] 카드 바꾸기   Enter 카드 목록   Esc 닫기(저장)", "Up/Down select   [ ] change card   Enter card list   Esc close (saved)", "Up/Down 選択   [ ] カード変更   Enter カード一覧   Esc 閉じる(保存)", "", "", "", "", "", "", ""],
    ["{} - 다음 부팅부터 이 카드를 씁니다", "{} - used from the next boot", "{} - 次回起動からこのカードを使います", "", "", "", "", "", "", ""],
    ["{} - 지금 쓰는 카드입니다", "{} - the card in use now", "{} - 今使っているカードです", "", "", "", "", "", "", ""],
    ["{} 안 켜짐, 대신 씀", "{} did not start, using this", "{} 未起動、代わりに使用", "", "", "", "", "", "", ""],
    ["{} - 이 부팅에 안 켜져 다른 카드를 씁니다", "{} - did not start this boot, another card is used", "{} - 今回起動しなかったので別のカードを使います", "", "", "", "", "", "", ""],
    ["이 폴더를 가상 하드로 만들까요?", "Make this folder a virtual hard disk?", "このフォルダを仮想ハードディスクにしますか?", "", "", "", "", "", "", ""],
    ["←/→ 단추   Enter 누르기   N 새 가상 하드 만들기   Esc 취소", "Left/Right button   Enter press   N New virtual disk   Esc Cancel", "←/→ ボタン   Enter 押す   N 新しい仮想ディスク   Esc 取消", "", "", "", "", "", "", ""],
    ["이 폴더로 (Enter)", "This folder (Enter)", "このフォルダ (Enter)", "", "", "", "", "", "", ""],
    ["신규 (N)", "New (N)", "新規 (N)", "", "", "", "", "", "", ""],
    ["이름", "Name", "名前", "", "", "", "", "", "", ""],
    ["용량", "Size", "容量", "", "", "", "", "", "", ""],
    ["형식", "Format", "形式", "", "", "", "", "", "", ""],
    ["저장", "Save", "保存", "", "", "", "", "", "", ""],
    ["취소", "Cancel", "取消", "", "", "", "", "", "", ""],
    ["↑/↓ 항목(저장까지)   ←/→ 값·단추   글자 이름   Enter 저장   Esc 취소", "↑/↓ Item   ←/→ Value   Letters Name   Enter Save   Esc Cancel", "↑/↓ 項目   ←/→ 値   文字 名前   Enter 保存   Esc 取消", "", "", "", "", "", "", ""],
    ["같은 이름의 폴더가 있습니다:", "A folder with that name exists:", "同じ名前のフォルダがあります:", "", "", "", "", "", "", ""],
    ["새 가상 하드", "New virtual disk", "新しい仮想ハード", "", "", "", "", "", "", ""],
    ["가상 하드 설정", "Virtual disk settings", "仮想ハード設定", "", "", "", "", "", "", ""],
    ["폴더 안 파일 약 ", "Files in folder about ", "フォルダ内ファイル およそ ", "", "", "", "", "", "", ""],
    ["용량이 모자랍니다", "Not enough room", "容量不足", "", "", "", "", "", "", ""],
    ["모자라서 저장하면 용량을 올립니다", "Saving will raise the size", "不足のため保存すると容量を上げます", "", "", "", "", "", "", ""],
    ["여유 약 ", "Free about ", "空き およそ ", "", "", "", "", "", "", ""],
    ["사용 형식 ", "Format in use ", "使用する形式 ", "", "", "", "", "", "", ""],
    ["자동", "Auto", "自動", "", "", "", "", "", "", ""],
    ["MSX-DOS1 = FAT12 (15 MB까지)  ·  MSX-DOS2·Nextor = FAT16 (4 GB까지)", "MSX-DOS1 = FAT12 (up to 15 MB)  ·  MSX-DOS2/Nextor = FAT16 (up to 4 GB)", "MSX-DOS1 = FAT12 (15MBまで)  ·  MSX-DOS2・Nextor = FAT16 (4GBまで)", "", "", "", "", "", "", ""],
    ["MSX 가 쓴 내용은 2초 뒤 USB 폴더에 반영됩니다.", "What the MSX writes is saved to the USB folder after 2 seconds.", "MSXの書き込みは2秒後にUSBフォルダへ反映されます。", "", "", "", "", "", "", ""],
    ["폴더가 커서 가상 하드 용량을 올렸습니다:", "Folder is large; virtual disk size raised:", "フォルダが大きいため仮想ハードの容量を上げました:", "", "", "", "", "", "", ""],
    ["가상 하드 용량이 모자랍니다", "Virtual disk is too small", "仮想ハードの容量が足りません", "", "", "", "", "", "", ""],
    ["설정 ", "Set ", "設定 ", "", "", "", "", "", "", ""],
    ["필요 ", "Needed ", "必要 ", "", "", "", "", "", "", ""],
    ["폴더가 필요한 용량", "Folder needs", "フォルダに必要", "", "", "", "", "", "", ""],
    ["지금 설정", "Current setting", "現在の設定", "", "", "", "", "", "", ""],
    ["모자란 용량", "Short by", "不足", "", "", "", "", "", "", ""],
    ["권장 설정  ", "Suggested  ", "おすすめ設定  ", "", "", "", "", "", "", ""],
    [" MB 이상", " MB or more", " MB より大きく", "", "", "", "", "", "", ""],
    ["이 형식은 더 못 키웁니다 — 설정에서 형식을 FAT16 으로 바꾸세요.", "This format cannot grow that big - switch the format to FAT16 in settings.", "この形式ではこれより大きくできません。設定で形式をFAT16にしてください。", "", "", "", "", "", "", ""],
    ["4095 MB 로도 모자랍니다. 폴더의 파일을 줄여 주세요.", "Even 4095 MB is not enough. Please remove some files.", "4095MBでも足りません。ファイルを減らしてください。", "", "", "", "", "", "", ""],
    ["폴더 안 파일이 설정한 용량보다 커서 이 가상 하드를 연결하지 못했습니다.", "The folder's files are larger than the setting, so this virtual disk was not connected.", "フォルダ内のファイルが設定容量より大きいため、この仮想ハードは接続されませんでした。", "", "", "", "", "", "", ""],
    ["지금 MSX 에는 이 드라이브가 없습니다. 용량을 올리면 다시 시작해서 연결합니다.", "This drive is not present in the MSX now. Raising the size reconnects it (with a restart).", "いまMSXにこのドライブはありません。容量を上げると再起動して接続します。", "", "", "", "", "", "", ""],
    ["권장 ", "Raise to ", "おすすめ ", "", "", "", "", "", "", ""],
    [" MB 로 올리고 연결", " MB and connect", " MBに上げて接続", "", "", "", "", "", "", ""],
    ["설정 열기", "Open settings", "設定を開く", "", "", "", "", "", "", ""],
    ["닫기", "Close", "閉じる", "", "", "", "", "", "", ""],
    ["Enter 선택   ←/→ 고르기   Y 올리고 연결   S 설정   Esc 닫기", "Enter Select   Left/Right Choose   Y Raise   S Settings   Esc Close", "Enter 選択   ←/→ 選ぶ   Y 上げて接続   S 設定   Esc 閉じる", "", "", "", "", "", "", ""],
    ["가상 하드 용량을 올렸습니다:", "Virtual disk size raised:", "仮想ハードの容量を上げました:", "", "", "", "", "", "", ""],
    [" : 필요 ", " : needs ", " : 必要 ", "", "", "", "", "", "", ""],
    [" MB / 설정 ", " MB / set ", " MB / 設定 ", "", "", "", "", "", "", ""],
    ["스캔라인", "Scanlines", "スキャンライン", "", "", "", "", "", "", ""],
    ["저장", "Save", "セーブ", "", "", "", "", "", "", ""],
    ["불러오기", "Load", "ロード", "", "", "", "", "", "", ""],
    ["멈춤", "Pause", "一時停止", "", "", "", "", "", "", ""],
    ["계속", "Resume", "再開", "", "", "", "", "", "", ""],
    ["화면 저장", "Screenshot", "画面保存", "", "", "", "", "", "", ""],
    ["메뉴", "Menu", "メニュー", "", "", "", "", "", "", ""],
    ["리셋", "Reset", "リセット", "", "", "", "", "", "", ""],
    ["전원", "Power", "電源", "", "", "", "", "", "", ""],
    ["음량", "Volume", "音量", "", "", "", "", "", "", ""],
    ["무음", "Muted", "ミュート", "", "", "", "", "", "", ""],
    ["1배", "1x", "1倍", "", "", "", "", "", "", ""],
    ["최대", "Max", "最大", "", "", "", "", "", "", ""],
    ["카트리지", "Cartridges", "カートリッジ", "", "", "", "", "", "", ""],
    ["디스크 · 하드 · 테이프", "Disk · HDD · Tape", "ディスク・HDD・テープ", "", "", "", "", "", "", ""],
    ["비어 있음 · 눌러서 넣기", "Empty · click to insert", "空き・クリックで挿入", "", "", "", "", "", "", ""],
    ["비어 있음", "Empty", "空き", "", "", "", "", "", "", ""],
    ["누르면 장치 메뉴 · 오른쪽 단추 = 꺼내기", "Click = device menu · right = eject", "クリック=メニュー・右=取り出し", "", "", "", "", "", "", ""],
    ["화면에서 오른쪽 단추 = F10 메뉴", "Right-click screen = F10 menu", "画面を右クリック=F10メニュー", "", "", "", "", "", "", ""],
    ["드라이브", "Drive", "ドライブ", "", "", "", "", "", "", ""],
    ["슬롯", "Slot", "スロット", "", "", "", "", "", "", ""],
    ["쓰기 금지", "Write-protected", "書込禁止", "", "", "", "", "", "", ""],
    ["PC 키 → MSX 키", "PC key → MSX key", "PCキー → MSXキー", "", "", "", "", "", "", ""],
    ["기본 PC 키", "Default PC keys", "標準のPCキー", "", "", "", "", "", "", ""],
    ["바꾼 PC 키", "Remapped PC keys", "変更したPCキー", "", "", "", "", "", "", ""],
    ["없음", "None", "なし", "", "", "", "", "", "", ""],
    ["누를 PC 키 없음", "No PC key", "PCキーなし", "", "", "", "", "", "", ""],
    ["바꾼 키", "Remapped", "変更あり", "", "", "", "", "", "", ""],
    ["(MSX로 보내지 않음)", "(not sent to the MSX)", "(MSXに送らない)", "", "", "", "", "", "", ""],
    ["←/→/↑/↓ 키 고르기   Enter PC 키 정하기   Del 되돌리기   F5 모두 기본으로   Esc 닫기", "←/→/↑/↓ Select key   Enter Set PC key   Del Reset   F5 All defaults   Esc Close", "←/→/↑/↓ キー選択   Enter PCキー設定   Del 元に戻す   F5 すべて標準   Esc 閉じる", "", "", "", "", "", "", ""],
    ["기본 그림", "Default picture", "基本の図", "", "", "", "", "", "", ""],
    ["기종 그림", "Machine picture", "機種の図", "", "", "", "", "", "", ""],
    ["이미 씀:", "In use:", "使用中:", "", "", "", "", "", "", ""],
    ["바꿀까요? Enter 예 / Esc 아니오", "Change? Enter Yes / Esc No", "変更? Enter はい / Esc いいえ", "", "", "", "", "", "", ""],
    ["슬롯 구성", "Slot map", "スロット構成", "", "", "", "", "", "", ""],
    ["음원 · {}대", "Devices · {}", "機器 · {}個", "", "", "", "", "", "", ""],
    ["음원 · {}대 · 롬 확인 필요", "Devices · {} · check ROM", "機器 · {}個 · ROM要確認", "", "", "", "", "", "", ""],
    ["공간 음향 · 모든 MIDI 에 적용", "Space effects · all MIDI", "空間エフェクト · 全MIDI", "", "", "", "", "", "", ""],
    ["꽂힌 음원", "Plugged devices", "接続中の機器", "", "", "", "", "", "", ""],
    ["위에서부터 차례로 울립니다.", "Devices sound in order from the top.", "上から順に鳴ります。", "", "", "", "", "", "", ""],
    ["비어 있음 — Enter 로 음원 꽂기", "Empty — Enter to plug a device", "空き — Enterで機器を接続", "", "", "", "", "", "", ""],
    ["GM 음원", "GM module", "GM音源", "", "", "", "", "", "", ""],
    ["USB MIDI 장치", "USB MIDI device", "USB MIDI機器", "", "", "", "", "", "", ""],
    [".mid 녹음기", ".mid recorder", ".mid録音", "", "", "", "", "", "", ""],
    ["CM-32L · 실제 롬", "CM-32L · real ROM", "CM-32L · 実ROM", "", "", "", "", "", "", ""],
    ["실제 롬", "real ROM", "実ROM", "", "", "", "", "", "", ""],
    ["내장 FM", "built-in FM", "内蔵FM", "", "", "", "", "", "", ""],
    ["SoundFont", "SoundFont", "SoundFont", "", "", "", "", "", "", ""],
    ["GS SoundFont", "GS SoundFont", "GS SoundFont", "", "", "", "", "", "", ""],
    ["바깥 음원", "external", "外部機器", "", "", "", "", "", "", ""],
    ["Audio 폴더에 저장", "saved to Audio folder", "Audioフォルダに保存", "", "", "", "", "", "", ""],
    ["MT-32 / CM-32L 롬", "MT-32 / CM-32L ROM", "MT-32 / CM-32L ROM", "", "", "", "", "", "", ""],
    ["음원", "Engine", "音源", "", "", "", "", "", "", ""],
    ["SoundFont 파일", "SoundFont file", "SoundFontファイル", "", "", "", "", "", "", ""],
    ["GS SoundFont 파일", "GS SoundFont file", "GS SoundFontファイル", "", "", "", "", "", "", ""],
    ["SC-55 롬", "SC-55 ROM", "SC-55 ROM", "", "", "", "", "", "", ""],
    ["장치", "Device", "機器", "", "", "", "", "", "", ""],
    ["저장", "Save", "保存", "", "", "", "", "", "", ""],
    ["받는 채널", "Channels", "受信ch", "", "", "", "", "", "", ""],
    ["모든 채널", "All", "全チャンネル", "", "", "", "", "", "", ""],
    ["소리", "Vol", "音量", "", "", "", "", "", "", ""],
    ["좌우", "L/R", "左右", "", "", "", "", "", "", ""],
    ["소리 {}", "Vol {}", "音量 {}", "", "", "", "", "", "", ""],
    ["가운데", "center", "センター", "", "", "", "", "", "", ""],
    ["시험음", "Test", "テスト", "", "", "", "", "", "", ""],
    ["빼기", "Remove", "外す", "", "", "", "", "", "", ""],
    ["USB 로 보내는 중", "sending over USB", "USBへ送信中", "", "", "", "", "", "", ""],
    ["에뮬레이션 속도", "Emulation speed", "エミュレーション速度", "", "", "", "", "", "", ""],
    ["상태 저장", "State saving", "状態の保存", "", "", "", "", "", "", ""],
    ["기능", "Functions", "機能", "", "", "", "", "", "", ""],
    ["저장된 상태로 켜짐", "Starts in the saved state", "保存した状態で起動", "", "", "", "", "", "", ""],
    ["저장된 구성으로 부팅", "Boots with the saved setup", "保存した構成で起動", "", "", "", "", "", "", ""],
    ["롬 이미지 선택: 카트리지 슬롯", "Select ROM image for Cartridge Slot", "ROMイメージの選択: カートリッジスロット", "", "", "", "", "", "", ""],
    ["디스크 이미지 선택: 드라이브", "Select disk image for Drive", "ディスクイメージの選択: ドライブ", "", "", "", "", "", "", ""],
    ["카세트 테이프 선택", "Select cassette tape", "カセットテープの選択", "", "", "", "", "", "", ""],
    ["하드 디스크 이미지 선택", "Select hard disk image", "ハードディスクイメージの選択", "", "", "", "", "", "", ""],
    ["롬 이미지 (rom, mx1, mx2, ri, zip)", "ROM images (rom, mx1, mx2, ri, zip)", "ROMイメージ (rom, mx1, mx2, ri, zip)", "", "", "", "", "", "", ""],
    ["디스크 이미지 (dsk, di1, di2, 360, 720)", "Disk images (dsk, di1, di2, 360, 720)", "ディスクイメージ (dsk, di1, di2, 360, 720)", "", "", "", "", "", "", ""],
    ["카세트 테이프 (cas, zip)", "Cassette tapes (cas, zip)", "カセットテープ (cas, zip)", "", "", "", "", "", "", ""],
    ["하드 디스크 이미지 (dsk, hdd, ide)", "Hard disk image (dsk, hdd, ide)", "ハードディスクイメージ (dsk, hdd, ide)", "", "", "", "", "", "", ""],
    ["Enter 열기   Backspace 위 폴더   ←/→ 페이지   Ins 새 폴더   Del 지우기   Esc 취소", "Enter open   Backspace up   Left/Right page   Ins new folder   Del delete   Esc cancel", "Enter 開く   Backspace 上へ   ←/→ ページ   Ins 新規フォルダ   Del 削除   Esc 取消", "", "", "", "", "", "", ""],
    ["Enter 열기   Backspace 위 폴더   ←/→ 페이지   Ins 새 폴더   Del 지우기   Esc 취소", "Enter open   Backspace up   Left/Right page   Ins new folder   Del delete   Esc cancel", "Enter 開く   Backspace 上へ   ←/→ ページ   Ins 新規フォルダ   Del 削除   Esc 取消", "", "", "", "", "", "", ""],
    ["Enter 열기   Backspace 위 폴더   ←/→ 페이지   Ins 새 폴더   Del 지우기   F3 ROMtype   F4 다시 읽기   F5 원래대로   Esc 취소", "Enter open   Backspace up   Left/Right page   Ins new folder   Del delete   F3 ROMtype   F4 reload   F5 reset   Esc cancel", "Enter 開く   Backspace 上へ   ←/→ ページ   Ins 新規フォルダ   Del 削除   F3 ROMtype   F4 再読み込み   F5 元に戻す   Esc 取消", "", "", "", "", "", "", ""],
    ["Enter 고르기   Backspace 위 폴더   ↑/↓ 이동   Esc 취소", "Enter select   Backspace up   Up/Down move   Esc cancel", "Enter 選ぶ   Backspace 上へ   ↑/↓ 移動   Esc 取消", "", "", "", "", "", "", ""],
    ["Enter 열기·고르기   Backspace 위 폴더   F3 ROMtype   F4 다시 읽기   F5 원래대로   Esc 취소", "Enter open/pick   Backspace parent folder   F3 ROMtype   F4 reload   F5 reset   Esc cancel", "Enter 開く・選択   Backspace 上のフォルダ   F3 ROMtype   F4 再読み込み   F5 元に戻す   Esc キャンセル", "", "", "", "", "", "", ""],
    ["드라이브", "Drives", "ドライブ", "Laufwerke", "Lecteurs", "Unidades", "Enheter", "Диски", "Unidades", "Kettad"],
    ["파일 이름", "File name", "ファイル名", "Dateiname", "Nom", "Nombre", "Filnamn", "Имя файла", "Nome", "Failinimi"],
    ["형식", "Type", "形式", "Typ", "Type", "Tipo", "Typ", "Тип", "Tipo", "Tüüp"],
    ["ROMtype", "ROMtype", "ROMtype", "Mapper", "Mapper", "Mapper", "Mapper", "Маппер", "Mapper", "Mapper"],
    ["크기", "Size", "サイズ", "Größe", "Taille", "Tamaño", "Storlek", "Размер", "Tamanho", "Suurus"],
    ["파일 이름:", "File Name:", "ファイル名:", "", "", "", "", "", "", ""],
    ["이 폴더를 읽을 수 없습니다", "Cannot read this folder", "このフォルダを読み込めません", "", "", "", "", "", "", ""],
    ["(폴더나 디스크 이미지가 없습니다)", "(no folders or disk images)", "(フォルダやディスクイメージがありません)", "", "", "", "", "", "", ""],
    ["(폴더나 카세트 테이프가 없습니다)", "(no folders or cassette tapes)", "(フォルダやカセットテープがありません)", "", "", "", "", "", "", ""],
    ["(폴더나 하드 디스크 이미지가 없습니다)", "(no folders or hard disk images)", "(フォルダやハードディスクイメージがありません)", "", "", "", "", "", "", ""],
    ["MIDI 파일 고르기", "Select MIDI file", "MIDIファイルの選択", "", "", "", "", "", "", ""],
    ["MIDI 파일 (.mid .midi .rmi .kar)", "MIDI files (.mid .midi .rmi .kar)", "MIDIファイル (.mid .midi .rmi .kar)", "", "", "", "", "", "", ""],
    ["MIDI 파일이 없습니다", "No MIDI files", "MIDIファイルがありません", "", "", "", "", "", "", ""],
    ["Enter 바로 연주 (표시하면 목록에 넣기)   Space 표시   Tab 연주 목록   Backspace 위 폴더   Esc 닫기", "Enter play now (marked: add to list)   Space mark   Tab playlist   Backspace up   Esc close", "Enter すぐ演奏 (選択時: リストに追加)   Space 選択   Tab 演奏リスト   Backspace 上へ   Esc 閉じる", "", "", "", "", "", "", ""],
    ["(zip 안에 이 창에서 쓸 파일이 없습니다)", "(no usable files in this zip)", "(zip内に使えるファイルがありません)", "", "", "", "", "", "", ""],
    ["글자 폴더 이름   Enter 만들기   Backspace 지우기   Esc 취소", "Letters Folder name   Enter Create   Backspace Delete   Esc Cancel", "文字 フォルダ名   Enter 作成   Backspace 削除   Esc 取消", "", "", "", "", "", "", ""],
    ["지울까요?", "Delete?", "削除しますか?", "", "", "", "", "", "", ""],
    ["Enter 지우기   Esc 취소", "Enter Delete   Esc Cancel", "Enter 削除   Esc 取消", "", "", "", "", "", "", ""],
    ["사용 중이라 지우지 않았습니다 (먼저 꺼내세요):", "In use, not deleted (eject it first):", "使用中のため削除しません (先に取り出してください):", "", "", "", "", "", "", ""],
    ["가상 하드", "Virtual Disks", "仮想ディスク", "", "", "", "", "", "", ""],
    ["USB VMFolder 안 폴더 = MSX 하드 디스크", "Folders in USB VMFolder = MSX hard disks", "USB VMFolder内のフォルダ = MSXハードディスク", "", "", "", "", "", "", ""],
    ["Enter 폴더 열기   Ins 가상 하드 추가, 연결 설정   Backspace 위 폴더   Del 연결 끊기   A-Z 이동   Esc 닫기", "Enter Open folder   Ins Add virtual disk, connection settings   Backspace Up   Del Disconnect   A-Z Jump   Esc Close", "Enter フォルダを開く   Ins 仮想ディスク追加・接続設定   Backspace 上へ   Del 切断   A-Z 移動   Esc 閉じる", "", "", "", "", "", "", ""],
    ["폴더 이름:", "Folder:", "フォルダ名:", "", "", "", "", "", "", ""],
    ["게임이 멈춘 것 같아 CTRL을 누른 채 다시 시작했습니다", "Game seems stuck - restarted with CTRL held", "ゲームが止まったようなのでCTRLを押して再起動しました", "", "", "", "", "", "", ""],
    ["CTRL 누르고 자동 재시작", "Restart with CTRL if a game hangs", "ゲームが止まったらCTRLで自動再起動", "", "", "", "", "", "", ""],
    ["켤때 CTRL 자동 누름", "Hold CTRL at power-on", "起動時にCTRLを自動で押す", "", "", "", "", "", "", ""],
    ["FDD·HDD 접근 시 가속", "Speed up on FDD/HDD access", "FDD・HDDアクセス時に加速", "", "", "", "", "", "", ""],
    ["USB 메모리가 빠졌습니다. 다시 꽂아 주세요", "USB drive removed. Please plug it back in", "USBメモリが抜けました。もう一度つないでください", "", "", "", "", "", "", ""],
    ["USB 메모리를 다시 인식했습니다", "USB drive is back", "USBメモリを再認識しました", "", "", "", "", "", "", ""],
    ["머신 설정", "Machine", "マシン設定", "", "", "", "", "", "", ""],
    ["슬롯 배치", "Slot layout", "スロット配置", "", "", "", "", "", "", ""],
    ["메모리", "Memory", "メモリ", "", "", "", "", "", "", ""],
    ["칩 에뮬레이션", "Chip emulation", "チップ設定", "", "", "", "", "", "", ""],
    ["본체설정", "System settings", "本体設定", "", "", "", "", "", "", ""],
    ["시스템", "System", "システム", "", "", "", "", "", "", ""],
    ["시스템 형식", "System type", "システム形式", "", "", "", "", "", "", ""],
    ["기본", "Primary", "基本", "", "", "", "", "", "", ""],
    ["확장 (4개의 서브슬롯)", "Expanded (4 subslots)", "拡張 (4サブスロット)", "", "", "", "", "", "", ""],
    ["외부 슬롯", "External slots", "外部スロット", "", "", "", "", "", "", ""],
    ["카트리지 1:", "Cartridge 1:", "カートリッジ 1:", "", "", "", "", "", "", ""],
    ["카트리지 2:", "Cartridge 2:", "カートリッジ 2:", "", "", "", "", "", "", ""],
    ["비디오", "Video", "ビデオ", "", "", "", "", "", "", ""],
    ["비디오 칩", "Video chip", "ビデオチップ", "", "", "", "", "", "", ""],
    ["비디오 램", "Video RAM", "ビデオRAM", "", "", "", "", "", "", ""],
    ["비디오 램 크기는 저장만 됩니다 — 지금 에뮬레이터는 V99x8 128 kB, V9968 256 kB 고정입니다.", "VRAM size is only saved - the emulator always uses 128 kB (V99x8) or 256 kB (V9968).", "ビデオRAM容量は保存のみ - エミュレータは V99x8 128 kB、V9968 256 kB です。", "", "", "", "", "", "", ""],
    ["CPU 주파수", "CPU frequency", "CPU 周波数", "", "", "", "", "", "", ""],
    ["Z80 주파수", "Z80 frequency", "Z80 周波数", "", "", "", "", "", "", ""],
    ["R800 주파수", "R800 frequency", "R800 周波数", "", "", "", "", "", "", ""],
    ["주파수는 저장만 됩니다 — 에뮬레이터는 Z80 3.579 MHz · R800 고정 속도. R800 은 S1990 기종만.", "Frequencies are only saved - the emulator runs Z80 at 3.579 MHz and R800 at a fixed speed (S1990 only).", "周波数は保存のみ - Z80 は 3.579 MHz、R800 は一定の速度 (S1990 機のみ)。", "", "", "", "", "", "", ""],
    ["플로피 디스크 컨트롤러", "Floppy disk controller", "フロッピーディスクコントローラ", "", "", "", "", "", "", ""],
    ["드라이브의 갯수", "Number of drives", "ドライブ数", "", "", "", "", "", "", ""],
    ["CMOS 사용", "Use CMOS", "CMOS を使う", "", "", "", "", "", "", ""],
    ["충전지 사용", "Use battery", "バッテリーを使う", "", "", "", "", "", "", ""],
    ["MSX2 이상(V99x8)은 CMOS 가 늘 켜집니다. 충전지 사용은 시계·CMOS 값 보관에 반영됩니다.", "CMOS is always on for MSX2 and later. The battery setting keeps clock and CMOS values.", "MSX2 からは CMOS が常に有効です。バッテリー設定は時計・CMOS の保存に反映されます。", "", "", "", "", "", "", ""],
    ["기종 정보", "Machine info", "機種情報", "", "", "", "", "", "", ""],
    ["저장", "Save", "保存", "", "", "", "", "", "", ""],
    ["다른 이름으로...", "Save as...", "名前を付けて保存...", "", "", "", "", "", "", ""],
    ["실행", "Run", "実行", "", "", "", "", "", "", ""],
    ["닫기", "Close", "閉じる", "", "", "", "", "", "", ""],
    ["↑/↓ 항목   ←/→ 값   Enter 열기·고치기   Tab 탭   F3 머신 설정   Ins/Del 줄 추가·지우기", "Up/Down Item   Left/Right Value   Enter Open / edit   Tab Tab   F3 Machine   Ins/Del Add / delete row", "Up/Down 項目   Left/Right 値   Enter 開く・編集   Tab タブ   F3 マシン   Ins/Del 行の追加・削除", "", "", "", "", "", "", ""],
    ["↑/↓ 항목   Enter 고르기   Esc 닫기", "Up/Down Item   Enter Select   Esc Close", "Up/Down 項目   Enter 選ぶ   Esc 閉じる", "", "", "", "", "", "", ""],
    ["바뀐 내용을 저장하지 않았습니다. Enter = 버리고 다른 머신 열기, Esc = 계속 편집", "Changes are not saved. Enter = discard and open the other machine, Esc = keep editing", "変更は保存されていません。Enter = 破棄して別のマシンを開く、Esc = 編集を続ける", "", "", "", "", "", "", ""],
    ["버리기 (Enter)", "Discard (Enter)", "破棄 (Enter)", "", "", "", "", "", "", ""],
    ["계속 편집 (Esc)", "Keep editing (Esc)", "編集を続ける (Esc)", "", "", "", "", "", "", ""],
    ["소리", "Sound", "サウンド", "", "", "", "", "", "", ""],
    ["슬롯", "Slot", "スロット", "", "", "", "", "", "", ""],
    ["디스크", "Disk", "ディスク", "", "", "", "", "", "", ""],
    ["테이프", "Tape", "テープ", "", "", "", "", "", "", ""],
    ["하드", "Hard disk", "ハード", "", "", "", "", "", "", ""],
    ["비어 있음", "Empty", "空き", "", "", "", "", "", "", ""],
    ["가상 하드", "Virtual hard disk", "仮想ハード", "", "", "", "", "", "", ""],
    ["SOUND", "SOUND", "SOUND", "", "", "", "", "", "", ""],
    ["스피커 보정: 끔", "Speaker fix: off", "スピーカーEQ: OFF", "", "", "", "", "", "", ""],
    ["스피커 보정: 약", "Speaker fix: low", "スピーカーEQ: 1", "", "", "", "", "", "", ""],
    ["스피커 보정: 강", "Speaker fix: high", "スピーカーEQ: 2", "", "", "", "", "", "", ""],
    ["MSX 가 MIDI 를 연주하는 중에는 음원을 바꿀 수 없습니다", "The sound module cannot be changed while the MSX is playing MIDI", "MSXがMIDIを演奏中は音源を変更できません", "", "", "", "", "", "", ""],
    ["GS 롬 음원은 한 대만 꽂을 수 있습니다 (둘째는 GS SoundFont 로)", "Only one GS ROM module can be plugged (use GS SoundFont for a second one)", "GS ROM音源は1つだけです (2つ目はGS SoundFontで)", "", "", "", "", "", "", ""],
    ["MT-32 계열 음원은 한 대만 꽂을 수 있습니다", "Only one MT-32 family module can be plugged", "MT-32の音源は1つだけです", "", "", "", "", "", "", ""],
    ["고른 기종을 못 읽어 {} (MSX1) 로 켰습니다", "Could not load that machine - started {} (MSX1)", "機種を読めず {} (MSX1) で起動しました", "", "", "", "", "", "", ""],
    ["시작하기", "Getting started", "はじめに", "", "", "", "", "", "", ""],
    ["메뉴 쓰는 법", "Using the menu", "メニューの使い方", "", "", "", "", "", "", ""],
    ["카트리지와 디스크", "Cartridges and disks", "カートリッジとディスク", "", "", "", "", "", "", ""],
    ["기종 바꾸기", "Changing the machine", "機種の変更", "", "", "", "", "", "", ""],
    ["소리", "Sound", "サウンド", "", "", "", "", "", "", ""],
    ["화면", "Screen", "画面", "", "", "", "", "", "", ""],
    ["키보드와 조이스틱", "Keyboard and joystick", "キーボードとジョイスティック", "", "", "", "", "", "", ""],
    ["상태 저장", "Saving states", "状態の保存", "", "", "", "", "", "", ""],
    ["단축키", "Shortcuts", "ショートカット", "", "", "", "", "", "", ""],
    ["문제가 생기면", "Troubleshooting", "困ったときは", "", "", "", "", "", "", ""],
];

/// 도움말 주제 수·이름·본문 [한국어, 영어] (tools/lang/help.txt — 9.0.23 help.h 꼴: "# " 소제목, "- " 글머리, [키])
pub const HELP_N: usize = 10;
pub static HELP_TOPIC: [S; HELP_N] = [S::HtStart, S::HtMenu, S::HtMedia, S::HtMachine, S::HtSound, S::HtVideo, S::HtInput, S::HtState, S::HtShortcuts, S::HtTrouble];
pub static HELP_TEXT: [[&str; 2]; HELP_N] = [
    ["X86MSX R은 PC를 이 USB 메모리로 켜면 바로 MSX가 되는 에뮬레이터입니다. 윈도우 같은 운영체제는 필요 없습니다.\n\n# 켜는 법\n- PC를 이 USB로 부팅합니다. (UEFI 방식이고, Secure Boot는 꺼 두세요.)\n- 켜지면 지난번에 쓰던 기종으로 MSX 화면이 바로 나옵니다.\n- 처음에는 기본 기종으로 켜지고, 기종은 언제든 바꿀 수 있습니다.\n\n# 끄는 법\n- [F10] 으로 메뉴를 열고 파일 > 끝내기를 고릅니다. 바뀐 내용을 USB에 마저 저장한 뒤 PC 전원이 꺼집니다.\n- USB를 뽑기 전에는 파일 > USB 안전 제거를 쓰세요.", "X86MSX R is an MSX emulator. Boot the PC from this USB stick and it becomes an MSX right away. No operating system such as Windows is needed.\n\n# Starting\n- Boot the PC from this USB stick. (UEFI only, and turn Secure Boot off.)\n- It starts with the machine you used last time and shows the MSX screen.\n- The first time it starts with the default machine. You can change the machine at any time.\n\n# Stopping\n- Press [F10] to open the menu and choose File > Quit. It finishes saving your changes to the USB and then turns the PC off.\n- Before pulling out the USB stick, use File > Safely remove USB."],
    ["# 열고 닫기\n- [F10] 을 누르면 화면 왼쪽에 메뉴가 열립니다. 파일 · 실행 · 옵션 · 도구 · 도움말 다섯 개입니다.\n- [↑] [↓] 로 고르고, [Enter] 로 열거나 실행합니다. 하위 메뉴는 [→] 로 열고 [←] 로 닫습니다.\n- [Esc] 는 한 단계씩 뒤로 갑니다. 끝까지 누르면 MSX 화면으로 돌아옵니다.\n- 메뉴가 열려 있는 동안 MSX와 소리는 잠시 멈춥니다.\n\n# 창 안에서\n- 스위치는 [Enter] 로 켜고 끕니다.\n- 값을 고르는 칸이나 슬라이더는 [←] [→] 로 바꿉니다.\n- 마우스로도 똑같이 쓸 수 있습니다. 오른쪽 단추는 [Esc] 와 같습니다.\n\n# 화면 왼쪽 아래\n- 카트리지 · 디스크 · 하드 디스크가 들어 있는지와 소리 크기가 항상 보입니다.", "# Opening and closing\n- Press [F10] and the menu opens on the left of the screen. It has five parts: File, Run, Options, Tools and Help.\n- Pick with [Up] [Down], and open or run with [Enter]. Open a submenu with [Right] and close it with [Left].\n- [Esc] goes back one step at a time. Keep pressing it to return to the MSX screen.\n- While the menu is open, the MSX and its sound are paused for a moment.\n\n# Inside a window\n- Switches are turned on and off with [Enter].\n- Choice boxes and sliders are changed with [Left] [Right].\n- The mouse works the same way. The right button is the same as [Esc].\n\n# Bottom left of the screen\n- You can always see whether a cartridge, disk or hard disk is inserted, and the sound volume."],
    ["메뉴: 파일 > 미디어\n\n# 카트리지\n- 카트리지 슬롯 창이 열립니다. 슬롯을 고르고 [Enter] 로 USB의 롬 파일을 고르세요.\n- [F1] 최근에 쓴 파일, [F3] 특수 카트리지(SCC, FM-PAC 등), [F4] 꺼내기입니다.\n- [F5] 는 카트리지를 넣고 바로 리셋해서 실행합니다.\n\n# 디스크와 하드 디스크\n- 디스크 A, B 에 .dsk 같은 디스크 이미지를 넣습니다. 하드 디스크는 하드 창에서 A: 부터 차례로 넣습니다.\n- 디스크 안의 내용을 바꾸면 USB의 이미지 파일도 같이 바뀝니다. 원본이 필요하면 미리 복사해 두세요.\n\n# 카세트\n- 테이프 이미지를 넣고, 다시 감거나 위치를 고를 수 있습니다.", "Menu: File > Media\n\n# Cartridges\n- The cartridge slot window opens. Pick a slot and press [Enter] to choose a ROM file on the USB.\n- [F1] recent files, [F3] special cartridges (SCC, FM-PAC and so on), [F4] eject.\n- [F5] inserts the cartridge, resets and runs it right away.\n\n# Disks and hard disks\n- Put disk images such as .dsk files into drive A or B. Hard disks are put in the hard disk window, starting from A:.\n- When something on a disk changes, the image file on the USB changes too. Make a copy first if you need the original.\n\n# Cassette\n- Insert a tape image, then rewind it or pick a position."],
    ["- 실행 > 기종… 에서 MSX / MSX2 / MSX2+ / turbo R 탭을 [←] [→] 로 옮기며 고릅니다. 지금 쓰는 기종에는 \"지금 기종\" 표시가 있습니다.\n- 다른 기종을 고르면 새 기종으로 다시 켜집니다. 지금 기종을 또 고르면 그냥 창만 닫힙니다.\n- 목록에 흐리게 나오는 기종은 USB에 그 기종의 롬 파일이 없다는 뜻입니다.\n\n# 기종을 직접 고치려면\n- 도구 > 머신 구성 편집기를 쓰세요. [Tab] 으로 탭을 옮기고, 슬롯 배치와 메모리를 고치면 아래 슬롯 그림에 바로 보입니다.", "- In Run > Machine… move between the MSX / MSX2 / MSX2+ / turbo R tabs with [Left] [Right] and pick one. The machine in use is marked \"Current\".\n- Picking another machine restarts with it. Picking the current machine again just closes the window.\n- A dimmed machine in the list means its ROM files are not on the USB.\n\n# To edit a machine yourself\n- Use Tools > Machine editor. Move between tabs with [Tab]. When you edit the slot layout or memory, the slot picture below changes at once."],
    ["- 옵션 > 사운드: 음원(FM, PSG, SCC 등)마다 ON / AUTO / OFF 를 고릅니다. AUTO 는 기종과 카트리지에 맞춰 알아서 켭니다.\n- 소리 크기는 [LAlt]+[↑] 로 올리고 [LAlt]+[↓] 로 내립니다.\n- 옵션 > MIDI: MIDI 음원을 고르고 소리 크기와 좌우를 정합니다.\n- MIDI 믹서: [←] [→] 또는 [Tab] 으로 음원을 옮기고, [↑] [↓] 로 줄을 옮기고, 대괄호 키로 값(음량·좌우)을 바꾸고, [Enter] 로 끄고 켭니다. [A] 는 모두 끄기와 모두 켜기, [D] 는 기본값입니다. 창을 닫을 때 바뀐 값이 저장됩니다.\n- 옵션 > 출력장치: 소리가 나가는 곳을 정합니다.", "- Options > Sound: for each sound source (FM, PSG, SCC and so on) choose ON / AUTO / OFF. AUTO turns it on by itself to match the machine and cartridge.\n- Raise the volume with [LAlt]+[Up] and lower it with [LAlt]+[Down].\n- Options > MIDI: choose the MIDI sound sources and set their volume and left/right balance.\n- MIDI mixer: [Left] [Right] or [Tab] moves between sources, [Up] [Down] picks a row, the square bracket keys change the value (volume, balance), [Enter] switches one off or on. [A] switches all off or all on, [D] restores defaults. Changes are saved when you close the window.\n- Options > Output device: choose where the sound goes."],
    ["- 옵션 > 화면: 가로세로 비율과 화면 모양을 고릅니다.\n- 옵션 > 화면 > 효과: 스캔라인, 흐림 같은 옛 모니터 느낌을 더합니다. 밝기와 대비도 여기서 고칩니다.\n- 화면 저장은 [PrtSc], 영상 녹화는 [LShift]+[PrtSc] 입니다.", "- Options > Screen: choose the aspect ratio and the screen shape.\n- Options > Screen > Effects: add an old-monitor look such as scanlines and blur. Brightness and contrast are set here too.\n- Save a screenshot with [PrtSc] and record video with [LShift]+[PrtSc]."],
    ["- PC 키보드가 그대로 MSX 키보드가 됩니다.\n- 키 하나를 다른 PC 키로 바꾸려면 도구 > 키 편집기에서 MSX 키를 고르고 [Enter], 이어서 쓸 PC 키를 누릅니다. 되돌리기는 [Del] 입니다.\n- 도구 > 입력장치에서 조이스틱 포트 1, 2 에 무엇을 연결할지 정합니다.", "- The PC keyboard simply becomes the MSX keyboard.\n- To change one key to another PC key, choose the MSX key in Tools > Key editor, press [Enter], then press the PC key to use. [Del] restores the default.\n- In Tools > Input devices, choose what is connected to joystick ports 1 and 2."],
    ["- [LCtrl]+[F9] 로 지금 상태를 바로 저장하고, [LAlt]+[F9] 로 불러옵니다. 파일 메뉴에도 있습니다.\n- 저장 파일에는 기계 상태만 들어갑니다. 롬과 디스크 파일은 들어 있지 않으니, 불러올 때는 저장할 때와 같은 기종, 카트리지, 디스크가 필요합니다.", "- [LCtrl]+[F9] saves the current state at once and [LAlt]+[F9] loads it. They are in the File menu too.\n- A saved state holds only the machine state, not the ROM and disk files. To load it you need the same machine, cartridges and disks as when you saved."],
    ["- 도구 > 단축키 편집기에서 단축키를 보고 바꿀 수 있습니다.\n\n# 자주 쓰는 키\n- [F10] 메뉴, [Pause] 일시 정지.\n- [LAlt]+[F2] 하드 리셋, [LCtrl]+[F2] 소프트 리셋.\n- [F6] 카트리지 슬롯 창, [F7] 디스크 창, [F8] 카세트 창, [LCtrl]+[F8] 카세트 재생 창.\n- [LCtrl]+[F7] 디스크 A, [LAlt]+[F7] 디스크 B 를 다음 디스크로.\n- [F9] MIDI 전면창, [F11] 파일 관리자.\n- [LShift]+[F12] 누르는 동안 최대 속도, [RShift]+[F12] 보통 속도.\n- [LCtrl]+[F9] 상태 바로 저장, [LAlt]+[F9] 바로 불러오기.\n- [F12] 믹서, [LCtrl]+[F12] MIDI 믹서.\n- [PrtSc] 화면 저장, [LShift]+[PrtSc] 녹화.", "- In Tools > Shortcut editor you can see and change the shortcuts.\n\n# Common keys\n- [F10] menu, [Pause] pause.\n- [LAlt]+[F2] hard reset, [LCtrl]+[F2] soft reset.\n- [F6] cartridge slots, [F7] disks, [F8] cassette, [LCtrl]+[F8] cassette player.\n- [LCtrl]+[F7] next disk in drive A, [LAlt]+[F7] in drive B.\n- [F9] MIDI front panel, [F11] file manager.\n- Hold [LShift]+[F12] for full speed, [RShift]+[F12] for normal speed.\n- [LCtrl]+[F9] quick save, [LAlt]+[F9] quick load.\n- [F12] mixer, [LCtrl]+[F12] MIDI mixer.\n- [PrtSc] screenshot, [LShift]+[PrtSc] record video."],
    ["- 소리가 끊기면: 도움말 > 시스템 > 시스템 보기에서 끊긴 횟수를 확인하세요.\n- USB가 안 보이면: 같은 USB 컨트롤러에 다른 USB 장치가 꽂혀 있는지 보세요.\n- 상태를 못 불러오면: 저장했을 때와 같은 기종, 카트리지, 디스크로 켜져 있는지 보세요.\n- 그래도 안 되면: 쓰는 PC 이름과 어떤 일이 일어나는지 알려 주세요.", "- Sound breaks up: check the dropout count in Help > System > System view.\n- The USB is not seen: check whether other USB devices are plugged into the same USB controller.\n- A state will not load: check that the same machine, cartridges and disks as when you saved are in place.\n- Still stuck: tell us your PC model and what happens."],
];
