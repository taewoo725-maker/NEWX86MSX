// made in Kim.T.W. 수정일 : 2026-12-30
//! 껍데기 동작 번호 [`Act`] — 9.0.23 `kernel/fe.c` 의 `A_*` 열거(메뉴 항목·단축키가 부르는 일)에서 R 의 메뉴 막대·단축키 표가 쓰는 것.
//!
//! 단축키 표([`crate::shortcuts`])와 메뉴 막대([`crate::menubar`])는 이 값만 주고받고, 하는 일은 `main.rs` 의 동작 처리(`run_act`)가 한다.
//! 번호가 붙는 동작(카트리지 슬롯 0~7·드라이브 A/B)은 값으로 가진다. 9.0.23 에 있고 R 에 아직 구현이 없는 동작도 이름은 둔다 —
//! 메뉴에는 보이고 고르면 "아직 지원하지 않음"이 뜬다(9.0.23 `A_NOT_YET` 와 같음). 구현이 생기면 `main.rs` 의 동작 처리에 한 줄 보태면 된다.

/// 동작
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// 아무 일 없음 (빈 단축키 자리)
    None,
    /// F10: 메뉴 막대 열기
    Menu,
    // ---- 실행
    RunPause,
    HardReset,
    SoftReset,
    FullReset,
    /// CTRL 을 누른 채 리셋 (디스크 롬이 키를 볼 때까지)
    ResetCtrl,
    // ---- 소리
    VolUp,
    VolDown,
    Mute,
    // ---- 속도
    SpeedNormal,
    SpeedUp,
    SpeedDown,
    SpeedMax,
    Speed2x,
    Speed4x,
    /// 누르는 동안만 최대 속도 (LShift+F12)
    TurboHold,
    // ---- 미디어
    /// 카트리지 슬롯 창 (`shell::slotwin`)
    Slots,
    /// 디스크 창 (`shell::diskwin`): 드라이브 A·B 와 가운데 디스크 보관함
    Disks,
    /// 하드 디스크 창 (`shell::hardwin`): 이미지 하드 랙 2개·가상 하드 서랍 6개
    HardWin,
    /// 카세트 창 (`shell::tapewin`): 최근 테이프 꽂이와 카세트 녹음기
    TapeWin,
    /// 게임 화면 위의 작은 데이터 레코더 여닫기 (`shell::tapewin::draw_running`)
    TapeCard,
    CartInsert(u8),
    CartEject(u8),
    /// 그 슬롯의 게임을 지금 기종·음원에서 잘 된다고 게임 DB 에 등록 (`shell::gamedb`)
    DbRegister(u8),
    /// 특수 카트리지 꽂기 (슬롯 번호, `msx_core::spcat` 종류 번호 `kind`)
    SpecialKind(u8, u8),
    DiskInsert(u8),
    DiskDir(u8),
    DiskEject(u8),
    DiskNext(u8),
    DiskWp(u8),
    TapeInsert,
    TapeEject,
    TapeRewind,
    TapeNew,
    /// 테이프 안 n 번째 파일로 옮기기 (9.0.23 `A_TAPE_POS` + n, n 0~15)
    TapePos(u8),
    HdInsert(u8),
    HdEject(u8),
    /// 가상 하드 C~H (0~5)
    Vhd(u8),
    EjectAll,
    /// 게임 데이터베이스 창
    GameDb,
    /// 최근 파일 열기 (9.0.23 `A_RECENT` + 메뉴 번호 × 8 + 차례: 메뉴 번호 = `recent::kind_of_menu` 의 0~10, 차례 0~7)
    Recent(u8, u8),
    ResetAfterInsert,
    DiskResetAfter,
    /// 하드 디스크 삽입 뒤 MSX 다시 시작 켜기/끄기 (9.0.23 `A_HD_RESET_INS`, 설정 `HdResetInsert`)
    HdResetInsert,
    /// 하드 디스크를 꺼낸 뒤 MSX 다시 시작 켜기/끄기 (9.0.23 `A_HD_RESET_EJECT`, 설정 `HdResetEject`)
    HdResetEject,
    /// 가상 하드 연결·연결 끊기 뒤 MSX 다시 시작 켜기/끄기 (9.0.23 `A_VHD_RESET_INS`, 설정 `VhdResetInsert`)
    VhdResetInsert,
    /// 미디어 팝업 (RCtrl+RShift+D)
    Media,
    // ---- 상태·저장
    QuickSave,
    QuickLoad,
    StateSave,
    StateLoad,
    Screenshot,
    AudioRec,
    VidRec,
    // ---- 프린터
    PrnOff,
    PrnText,
    PrnRaw,
    PrnEnd,
    PrnView,
    PrnTear,
    /// 인쇄 끝난 뒤 미리보기 팝업 방식 (9.0.23 `A_PRN_POP0~2`: 0 끔 · 1 쪽이 차거나 끝낼 때 · 2 5초 쉬면)
    PrnPop(u8),
    BasConv,
    // ---- 끝내기
    Exit,
    Reboot,
    UsbEject,
    // ---- 창
    PropsEmu,
    PropsVideo,
    PropsEffects,
    PropsSound,
    PropsOutput,
    PropsMidi,
    /// 입력 장치 창 (키보드·마우스·조이스틱)
    PropsKb,
    /// 카메라 창 (USB 카메라가 있을 때만 메뉴에 보임)
    Camera,
    PropsMix,
    MidiMix,
    /// 세부 믹서 (음원 칩의 소리 줄마다, `linemix`)
    LineMix,
    /// MIDI 전면창 (MIDI 설정과 별개의 창: 음원 전면판을 보고 만진다)
    MidiFront,
    LangWin,
    LangMenu,
    MachineSel,
    /// 속성 창 "MSX 기종" 줄의 ←/→ (이전·다음 기종으로 바꿔 켬)
    MachineStep(i8),
    MachineEdit,
    ScEdit,
    KeymapEdit,
    NetWifi,
    NetWired,
    SysView,
    /// 들여다보기 창 (치트 찾기·되감기·화면·메모리·디버거·장면 시간표, `inspwin`)
    Inspect,
    DiskCopy,
    ImageMake,
    UsbGrow,
    Diag,
    Help,
    About,
    // ---- 화면·장치 토글
    IconsToggle,
    SprToggle,
    Stereo,
    PanaFront,
}

impl Act {
    /// 기본 폴더(`shell::defdirs`)가 아직 만들어지는 중이면 마저 만들고 해야 하는 일인가. 메뉴·파일 고르기를 **여는** 일은
    /// 기다리지 않는다 (고르기 창은 처음 폴더가 없으면 스스로 만든다)
    pub fn needs_default_dirs(self) -> bool {
        use Act::*;
        !matches!(
            self,
            Menu | Slots
                | Disks
                | HardWin
                | TapeWin
                | TapeCard
                | CartInsert(_)
                | DiskInsert(_)
                | TapeInsert
                | HdInsert(_)
                | Media
        )
    }
}
