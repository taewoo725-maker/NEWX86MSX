// made in Kim.T.W. 수정일 : 2026-12-29
//! 화면별 도움말 (윈도우+H): 지금 떠 있는 창이 무엇을 하는 곳이고 어떻게 쓰는지. 키 순서표가 아니라 기능 설명.
//! 보여 주는 창은 도움말 창(`helpview`) 그대로 — 왼쪽에서 다른 화면의 설명도 고른다.
//! 본문 꼴은 도움말과 같음 (`# ` 소제목, `- ` 글머리, `[키]` = 키 칩). 한국어가 아니면 영어.

use crate::lang;

/// 화면 번호 (0 = 창 아님: 전체 도움말)
pub const NONE: u8 = 0;
pub const SLOT: u8 = 1;
pub const ROM: u8 = 2;
pub const DISK: u8 = 3;
pub const DISK_PICK: u8 = 4;
pub const HARD: u8 = 5;
pub const HARD_PICK: u8 = 6;
pub const TAPE: u8 = 7;
pub const MACHINE: u8 = 8;
pub const STATE: u8 = 9;
pub const FILES: u8 = 10;
pub const GAMEDB: u8 = 11;
pub const IMAGE: u8 = 12;
pub const MEDIT: u8 = 13;
pub const SHORTCUT: u8 = 14;
pub const KEYEDIT: u8 = 15;
pub const INPUT: u8 = 16;
pub const PROPS: u8 = 17;
pub const MIDI: u8 = 18;
pub const FRONT: u8 = 19;
pub const MIDI_PICK: u8 = 20;
pub const MIDI_MIX: u8 = 21;
pub const MIXER: u8 = 22;
pub const LINE_MIX: u8 = 23;
pub const PRINTER: u8 = 24;
pub const SYSVIEW: u8 = 25;
pub const NET: u8 = 26;
pub const USB: u8 = 27;
pub const LANG: u8 = 28;
pub const CAMERA: u8 = 29;

/// (이름 [한, 영], 본문 [한, 영]) — 차례 = 화면 번호 - 1
static PAGES: [([&str; 2], [&str; 2]); 29] = [
    (
        ["카트리지 슬롯", "Cartridge slots"],
        [
            "# 이 화면\n실제 MSX 처럼 슬롯에 카트리지를 꽂고 뺍니다. 꽂으면 카트리지 그림과 파일 이름이 보입니다.\n\n# 꽂는 방법\n- 슬롯을 고르고 [Enter] 를 누르면 롬 고르기 창이 열립니다.\n- [F1] 최근에 쓴 파일에서 고릅니다.\n- [F3] 파일 없이 쓰는 특수 카트리지 (음원·저장 장치·메모리·화면 확장·네트워크)\n- [F4] 꺼내기, [F5] 리셋하고 실행\n\n# 알아 두기\n롬이 필요한 특수 카트리지는 롬 파일을 Machines\\Shared Roms 폴더에 넣어야 합니다.",
            "# This screen\nPlug cartridges into slots like on a real MSX.\n\n# How to\n- Pick a slot and press [Enter] to choose a ROM.\n- [F1] recent files\n- [F3] special cartridges (sound, storage, memory, video, network)\n- [F4] eject, [F5] reset and run\n\n# Note\nSpecial cartridges that need a ROM read it from Machines\\Shared Roms.",
        ],
    ),
    (
        ["롬 고르기", "Choosing a ROM"],
        [
            "# 고를 수 있는 파일\n- 롬: .rom .mx1 .mx2 .ri .bin .col\n- 묶음 파일: .zip .lzh .lha .lzs .arj .pma .7z — 폴더처럼 안을 볼 수 있습니다.\n\n# 화면\n왼쪽 위는 지금 폴더, 왼쪽은 파일 목록, 오른쪽은 게임 화면 그림과 정보입니다. 게임 파일과 같은 이름의 PNG 를 옆에 두면 그 그림이 나옵니다.\n\n# 롬 종류 (매퍼)\n데이터베이스로 저절로 알아냅니다. 게임이 안 뜨면 [F3] 으로 다른 종류를 골라 보세요. 처음 보는 롬은 종류를 묻고 기억합니다.\n\n# 키\n[Enter] 고르기, [F1] 정보, [F4] 다시 읽기, [F5] 원래대로, [Esc] 취소",
            "# Files\n- ROM: .rom .mx1 .mx2 .ri .bin .col\n- Archives: .zip .lzh .lha .lzs .arj .pma .7z, browsed like folders\n\n# Screen\nFolder at top left, files on the left, screenshot and info on the right. A PNG with the same name as the game is shown.\n\n# ROM type (mapper)\nDetected from the database. If a game does not start, try another type with [F3].\n\n# Keys\n[Enter] choose, [F1] info, [F4] reload, [F5] restore, [Esc] cancel",
        ],
    ),
    (
        ["디스크 창", "Disk drives"],
        [
            "# 이 화면\n가운데는 디스크 보관함, 양옆은 드라이브 A 와 B 입니다. 기종에 드라이브가 있어야 쓸 수 있습니다.\n\n# 디스크 넣기\n- 드라이브를 고르고 [Enter] 를 누르면 디스크 고르기 창이 열립니다.\n- [F1] 최근 파일, [F3] 다음 장, [F4] 꺼내기\n- [F5] 리셋하고 실행 (그 디스크로 다시 켭니다)\n\n# 쓰기 보호와 저장\n[F2] 로 쓰기 보호를 겁니다. MSX 가 디스크에 쓴 내용은 USB 의 이미지 파일에도 저장되니, 원본이 필요하면 미리 복사해 두세요.\n\n# 여러 장짜리 게임\n창을 열지 않고 [LCtrl+F7] (A), [LAlt+F7] (B) 로 다음 장을 넣습니다.",
            "# This screen\nThe disk box in the middle, drives A and B on the sides.\n\n# Insert\n- Pick a drive and press [Enter].\n- [F1] recent, [F3] next disk, [F4] eject, [F5] reset and run\n\n# Write protect\n[F2]. What the MSX writes is saved into the image file on USB.\n\n# Multi disk games\n[LCtrl+F7] (A) and [LAlt+F7] (B) insert the next disk.",
        ],
    ),
    (
        ["디스크 고르기", "Choosing a disk"],
        [
            "# 디스크 종류\n- 2DD 720K (3.5 인치, 가장 많이 씁니다)\n- 1DD 360K (3.5 인치 한 면)\n- 1.44M, 320K, 180K, 160K\n목록의 구분 칸에 크기로 알아낸 종류가 나옵니다.\n\n# 파일 종류\n- .dsk .di1 .di2 .360 .720\n- 묶음 파일 .zip .lzh .arj .pma .7z — 안의 디스크를 골라 넣습니다.\n\n# 쓰는 법\n파일을 고르고 [Enter] 를 누르면 드라이브에 들어갑니다. 부팅 디스크라면 디스크 창에서 [F5] 로 다시 켜세요. 빈 디스크는 도움말 → 시스템 → 이미지 만들기에서 만듭니다.",
            "# Disk types\n- 2DD 720K (the usual 3.5 inch disk)\n- 1DD 360K (single sided)\n- 1.44M, 320K, 180K, 160K\nThe type column shows what the size says.\n\n# Files\n- .dsk .di1 .di2 .360 .720\n- Archives: .zip .lzh .arj .pma .7z\n\n# How to\nPick a file and press [Enter]. Make blank disks with Help, System, Make image.",
        ],
    ),
    (
        ["하드 디스크 창", "Hard disks"],
        [
            "# 두 가지 하드\n- 이미지 하드: 파일 하나가 하드 디스크입니다.\n- 가상 하드: USB 의 폴더가 MSX 의 하드 디스크가 됩니다 (Storage Device\\VMFolder).\n오른쪽 위에서 고릅니다.\n\n# 쓰는 법\n[Enter] 이미지 고르기, [F2] 가상 하드로, [F4] 꺼내기, [F5] 리셋하고 실행, [Shift+F5] 디스켓으로 부팅, [I] 하드 정보\n부팅 때 [Del] 을 누르고 있으면 디스켓을 먼저 읽습니다.\n\n# 가상 하드 폴더\n- MSXDOSA: MSXDOS.SYS, COMMAND.COM → MSX-DOS1 (15 MB 까지)\n- MSXDOS2A: MSXDOS2.SYS, COMMAND2.COM → MSX-DOS2\n- NEXTORA: NEXTOR.SYS, COMMAND2.COM → Nextor\nMSX 가 바꾼 파일은 USB 에 다시 저장됩니다. 저장이 끝나기 전에 전원을 끄지 마세요.",
            "# Two kinds\n- Image: one file is the hard disk.\n- Virtual: a folder on USB becomes the MSX hard disk (Storage Device\\VMFolder).\n\n# Keys\n[Enter] choose image, [F2] virtual, [F4] eject, [F5] reset and run, [Shift+F5] boot from floppy, [I] info\n\n# Virtual folders\n- MSXDOSA: MSX-DOS1 (up to 15 MB)\n- MSXDOS2A: MSX-DOS2\n- NEXTORA: Nextor\nDo not power off before saving ends.",
        ],
    ),
    (
        ["하드 고르기", "Choosing a hard disk"],
        [
            "# 고를 수 있는 것\n- 하드 이미지: .hdd .hdi .ide, 1.5 MB 보다 큰 .dsk\n- 가상 하드: 폴더 안의 X86MSX.VHD 설정 파일을 고르면 그 폴더가 하드가 됩니다.\n\n# 쓰는 법\n고르고 [Enter]. 하드는 기종이나 카트리지에 디스크·IDE·SCSI 인터페이스가 있어야 읽힙니다. 없으면 필요한 카트리지를 안내합니다.",
            "# Files\n- Hard images: .hdd .hdi .ide, .dsk over 1.5 MB\n- Virtual disk: choose X86MSX.VHD inside a folder.\n\n# How to\nPick and press [Enter]. A disk, IDE or SCSI interface is needed.",
        ],
    ),
    (
        ["카세트 창", "Cassette"],
        [
            "# 이 화면\n데이터 레코더 모양 그대로입니다. 녹음, 재생, 되감기, 빨리감기, 정지·꺼냄 단추와 카운터가 있고 왼쪽에 최근 테이프가 나옵니다.\n\n# 테이프 쓰기\n- 테이프 파일은 .cas 입니다.\n- 넣은 뒤 BASIC 에서 읽습니다: RUN\"CAS: 또는 LOAD\"CAS:\"\n- 기계어 프로그램: BLOAD\"CAS:\",R\n- 저장: SAVE\"CAS:이름\"\n\n# 키\n[Enter] 테이프 넣기, [F3] 되감기, [F4] 꺼내기",
            "# This screen\nA data recorder with record, play, rewind, forward and stop, and recent tapes on the left.\n\n# Tapes\n- Files are .cas\n- In BASIC: RUN\"CAS: or LOAD\"CAS:\"\n- Machine code: BLOAD\"CAS:\",R\n- Save: SAVE\"CAS:name\"\n\n# Keys\n[Enter] insert, [F3] rewind, [F4] eject",
        ],
    ),
    (
        ["기종 고르기", "Choosing a machine"],
        [
            "# 이 화면\n어떤 MSX 컴퓨터로 켤지 고릅니다. MSX, MSX2, MSX2+, turbo R 네 세대로 나뉩니다.\n\n# 알아 두기\n- 흐리게 보이는 기종은 롬 파일이 없는 것입니다.\n- 처음에는 롬 없이 쓰는 C-BIOS 가 있습니다.\n- 다른 기종을 고르면 그 기종으로 다시 켜집니다.\n\n# 키\n[↑] [↓] 기종, [Tab] 또는 [1]~[4] 세대, 글자를 치면 그 글자로 시작하는 기종",
            "# This screen\nChoose which MSX computer to start: MSX, MSX2, MSX2+, turbo R.\n\n# Note\nGreyed machines have no ROM files. C-BIOS needs none. Choosing another machine restarts.\n\n# Keys\n[↑] [↓] machine, [Tab] or [1]~[4] generation, type to jump",
        ],
    ),
    (
        ["상태 저장·불러오기", "Save states"],
        [
            "# 이 화면\n지금 순간을 저장해 두고, 나중에 그 순간부터 이어 합니다. 파일은 States 폴더에 남습니다.\n\n# 알아 두기\n- 창을 열지 않고 [LCtrl+F9] 바로 저장, [LAlt+F9] 바로 불러오기\n- 속성의 상태 저장 방식에 따라 실행 중인 상태까지 이어 가거나, 구성만 저장하고 새로 부팅합니다.",
            "# This screen\nSave this moment and resume later. Files are kept in States.\n\n# Note\n[LCtrl+F9] quick save, [LAlt+F9] quick load.",
        ],
    ),
    (
        ["파일 관리자", "File manager"],
        [
            "# 이 화면\n두 칸을 놓고 USB 의 파일을 옮기고 정리합니다. USB 가 여러 개면 서로 복사할 수 있습니다.\n\n# 키\n- [Tab] 왼쪽·오른쪽 칸, [Space] 여러 개 고르기\n- [F5] 복사, [F2] 이름 바꾸기, [Ins] 새 폴더, [Del] 지우기\n\n# 주의\n지운 파일은 되살릴 수 없습니다.",
            "# This screen\nTwo panes to copy and tidy files on USB drives.\n\n# Keys\n- [Tab] pane, [Space] select\n- [F5] copy, [F2] rename, [Ins] new folder, [Del] delete\n\n# Caution\nDeleted files cannot be restored.",
        ],
    ),
    (
        ["게임 데이터베이스", "Game database"],
        [
            "# 이 화면\n게임마다 되는 기종(turbo R·MSX2+·MSX2·MSX1)과 쓰는 음원을 보고 고칩니다.\n\n# 키\n글자를 치면 제목으로 찾습니다. [F2] 보기, [F3] 정렬, [F4] 종류, [Enter] 정보 고치기, [Ins] 지금 게임 넣기, [Del] 정보 지우기",
            "# This screen\nSee and edit which machines and sound chips each game uses.\n\n# Keys\nType to search. [F2] view, [F3] sort, [F4] kind, [Enter] edit, [Ins] add the running game, [Del] remove",
        ],
    ),
    (
        ["이미지 만들기", "Make image"],
        [
            "# 이 화면\n빈 디스크나 빈 하드 디스크 파일을 만듭니다.\n\n# 차례\n- 종류: 디스크 이미지 또는 하드 디스크 이미지\n- 형식: 용량 (보통 3.5 인치 2DD 720 KB)\n- 파일 이름과 저장 폴더를 정하고 [Enter]",
            "# This screen\nCreate a blank floppy or hard disk file.\n\n# Steps\n- Kind: floppy or hard disk\n- Format: size (usually 3.5 inch 2DD 720 KB)\n- Name and folder, then [Enter]",
        ],
    ),
    (
        ["머신 구성 편집기", "Machine editor"],
        [
            "# 이 화면\n기종의 슬롯 배치, 메모리, 칩을 직접 고쳐 나만의 MSX 를 만듭니다.\n\n# 차례\n- 머신 설정 칸에서 [Enter] → 세대 탭에서 바탕이 될 머신을 고릅니다.\n- 슬롯 배치 등을 고칩니다.\n- [F2] 저장, [F4] 다른 이름으로, [F5] 실행",
            "# This screen\nEdit slots, memory and chips to build your own MSX.\n\n# Steps\n- [Enter] on the machine cell, pick a base machine.\n- Change the layout.\n- [F2] save, [F4] save as, [F5] run",
        ],
    ),
    (
        ["단축키 편집기", "Shortcuts"],
        [
            "# 이 화면\n에뮬레이터 기능에 거는 키를 바꿉니다.\n\n# 프리셋\n- 기본\n- 게임 안전: 리셋을 Ctrl+Shift 로 옮겨 실수로 눌리지 않게\n- 키 최소: F2~F4\n\n동작을 골라 새 키를 정합니다. [F5] 모두 기본으로.",
            "# This screen\nChange the keys for emulator functions.\n\n# Presets\nDefault, game safe (reset needs Ctrl+Shift), minimal.\n\nPick an action and press the new key. [F5] restores all.",
        ],
    ),
    (
        ["키 편집기", "Key mapping"],
        [
            "# 이 화면\nPC 키를 원하는 MSX 키에 연결합니다.\n\n# 차례\n- 그림에서 MSX 키를 고릅니다.\n- [Enter] 를 누르고 쓸 PC 키를 누릅니다.\n- [Del] 그 키를 되돌림, [F5] 모두 기본으로",
            "# This screen\nConnect PC keys to MSX keys.\n\n# Steps\n- Pick an MSX key on the picture.\n- Press [Enter], then the PC key.\n- [Del] restore one, [F5] restore all",
        ],
    ),
    (
        ["입력 장치", "Input devices"],
        [
            "# 마우스·터치패드\n움직여 보며 시험하고, 감도, MSX 마우스 포트, X·Y 반전을 정합니다. 누른 단추와 휠이 그림에 켜집니다.\n\n# 조이스틱\n[Tab] 으로 옮깁니다. 게임패드를 눌러 MSX 가 읽는 값을 확인하고 포트 1·2 에 연결할 것을 정합니다. 기본은 A·X = MSX 버튼 A, B·Y = MSX 버튼 B 입니다.",
            "# Mouse and touchpad\nTest them, set speed, the MSX mouse port and X/Y flip.\n\n# Joystick\n[Tab]. Check what the MSX reads and choose ports 1 and 2.",
        ],
    ),
    (
        ["속성·설정", "Settings"],
        [
            "# 속성\nMSX 기종, 카트리지 슬롯 확장, 상태 아이콘, 에뮬레이션 속도, 상태 저장 방식, 프런트 스위치를 정합니다.\n\n# 화면·효과\n가로 비율(4:3, TV, 전체화면), 모니터 색(컬러·흑백·녹색·호박색), 스캔라인·흐림·잔상, 스프라이트 제한 풀기\n\n# 소리·출력장치\n음원마다 ON·AUTO·OFF, 화면과 소리가 나갈 곳(스피커·HDMI)\n\n# 키\n[Tab] 탭 바꾸기, [←] [→] 값 바꾸기",
            "# Settings\nMachine, slot expansion, status icons, speed, save state mode.\n\n# Video and effects\nAspect ratio, monitor colour, scanlines, blur.\n\n# Sound and output\nChips ON, AUTO, OFF; where picture and sound go.\n\n# Keys\n[Tab] tabs, [←] [→] values",
        ],
    ),
    (
        ["MIDI 음원 꽂기", "MIDI setup"],
        [
            "# 이 화면\nMSX 의 MIDI 단자에 음원을 꽂습니다. 소리는 MIDI OUT → 음원 → MIDI 믹서 → 공간 음향 → 전체 믹서 → 스피커 순서로 갑니다.\n\n# 음원\n- MT-32 / CM-32L / CM-64\n- GM 음원 (SoundFont)\n- SC-55 같은 GS 롬 음원 (한 대만)\n- USB MIDI 장치, .mid 녹음기\n\n# 쓰는 법\n[Ins] 음원 꽂기, 꽂은 음원마다 롬·받는 채널·소리·좌우를 정하고 시험음을 들어 봅니다. [Tab] 공간 음향(리버브·코러스)\n\n# 알아 두기\n음원 롬은 들어 있지 않습니다. 롬이 없는 음원은 흐립니다.",
            "# This screen\nPlug synths into the MSX MIDI port.\n\n# Synths\n- MT-32 / CM-32L / CM-64\n- GM SoundFont\n- GS ROM synths such as SC-55 (one only)\n- USB MIDI devices, .mid recorder\n\n# How to\n[Ins] plug, set ROM, channels, level and pan. [Tab] reverb and chorus.\n\n# Note\nSynth ROMs are not included.",
        ],
    ),
    (
        ["MIDI 전면창", "MIDI front panel"],
        [
            "# 이 화면\n음원의 실제 앞면입니다. LCD 를 보고 단추를 눌러 조작합니다. MIDI 단자가 없는 기종에서도 혼자 .mid 파일을 연주할 수 있습니다.\n\n# 쓰는 법\n- [↑] [↓] 단추 고르기, [[] []] 왼쪽·오른쪽 누르기, [Space] 누르기, 마우스로 눌러도 됩니다.\n- [Home] 음원 고르기, [Ins] 연주 목록, [Del] 멈춤·다시, [PgUp] [PgDn] 이전·다음 곡\n- [Tab] 음원 탭 바꾸기, [Esc] 닫기\n\n# 알아 두기\n여기서 고른 음원은 잠깐 쓰는 것입니다. 계속 쓸 음원은 옵션 → 미디에서 꽂으세요.",
            "# This screen\nThe real front panel of the synth. It also plays .mid files without a MIDI port.\n\n# How to\n- [↑] [↓] button, [Space] press, or click.\n- [Home] choose synth, [Ins] playlist, [Del] stop, [PgUp] [PgDn] previous, next\n\n# Note\nA synth picked here is temporary. Plug permanent ones in Options, MIDI.",
        ],
    ),
    (
        ["MIDI 파일 고르기", "Choosing MIDI files"],
        [
            "# 파일 종류\n.mid .midi .rmi .kar\n\n# 쓰는 법\n- [Enter] 바로 연주 (표시한 곡이 있으면 목록에 넣기)\n- [Space] 곡 표시, [Tab] 연주 목록으로, [Backspace] 위 폴더",
            "# Files\n.mid .midi .rmi .kar\n\n# How to\n- [Enter] play (adds marked songs)\n- [Space] mark, [Tab] playlist, [Backspace] up",
        ],
    ),
    (
        ["MIDI 믹서", "MIDI mixer"],
        [
            "# 이 화면\n음원마다, 채널마다 음량과 값을 정합니다. 바꾼 값은 닫을 때 저장됩니다.\n\n# 키\n- [←] [→] 음원, [↑] [↓] 줄, [[] []] 값, [\\] 처음 값\n- [Enter] 켜기·끄기, [1]~[0] [Q]~[Y] 채널 1~16, [A] 모두, [D] 기본값",
            "# This screen\nLevels per synth and channel, saved on close.\n\n# Keys\n- [←] [→] synth, [↑] [↓] row, [[] []] value, [\\] default\n- [Enter] on/off, [1]~[0] [Q]~[Y] channels, [A] all, [D] defaults",
        ],
    ),
    (
        ["믹서", "Mixer"],
        [
            "# 이 화면\n음원마다 음량·좌우·켜기를 정하고 전체 음량과 스피커 보정(노트북의 작은 스피커용)을 정합니다. 설정 저장을 누르면 다음에도 그대로입니다.\n\n# I-O 줄\n카세트 읽는 소리, 디스크·하드 접근 소리, 프린터 소리입니다. 처음 값은 무음입니다.\n\n# 세부 믹서\n[F12] 를 한 번 더 누르면 칩 안의 소리 줄을 하나씩 다룹니다.",
            "# This screen\nLevel, pan and on/off per sound source, master level and speaker tuning.\n\n# I-O\nCassette, disk, hard disk and printer noises; silent by default.\n\n# Detail mixer\nPress [F12] again.",
        ],
    ),
    (
        ["세부 믹서", "Detail mixer"],
        [
            "# 이 화면\n음원 칩 안의 소리 줄을 하나씩 듣고 끄고 음량을 정합니다.\n\n# 키\n[←] [→] 줄, [↑] [↓] 음량, [Tab] 칩, [Space] 켜기·끄기, [S] 이 줄만 듣기, [A] 모두 켜기, [\\] 처음 값",
            "# This screen\nEach voice inside a sound chip.\n\n# Keys\n[←] [→] voice, [↑] [↓] level, [Tab] chip, [Space] on/off, [S] solo, [A] all, [\\] default",
        ],
    ),
    (
        ["프린터 용지", "Printer paper"],
        [
            "# 이 화면\nMSX 가 인쇄한 것(LPRINT, LLIST)이 엡손 FX-80 처럼 연속 용지에 찍혀 나옵니다. 오른쪽 위 작은 화면은 지금 MSX 화면이고, 창을 닫아도 인쇄는 계속됩니다.\n\n# 저장\n[S] 뜯어서 PDF, [G] 그림(PNG), [T] 글자(.txt), [Del] 두 번 눌러 버리기. Printer 폴더에 남고 왼쪽 보관함에서 다시 엽니다.\n\n# 설정\n인쇄 모습(실물 속도·바로), 소리, 줄무늬, 리본(컬러·검정), 한글 모아쓰기, 용지 길이, 구멍 띠·접는 선\n\n# 다루기\n[Space] 멈춤, [L] 줄 넘김, [F] 쪽 넘김, [H] 16진수, [R] 프린터 초기화, [+] [-] 확대, [Tab] 보관함",
            "# This screen\nWhat the MSX prints (LPRINT, LLIST) comes out on continuous paper like an Epson FX-80. Printing goes on after closing.\n\n# Save\n[S] PDF, [G] PNG, [T] text, [Del] twice to discard.\n\n# Settings\nSpeed, sound, stripes, ribbon, Hangul, paper length, holes and folds.\n\n# Paper\n[Space] pause, [L] line feed, [F] form feed, [H] hex, [R] reset, [+] [-] zoom, [Tab] box",
        ],
    ),
    (
        ["시스템 보기", "System view"],
        [
            "# 이 화면\nCPU 코어마다 하는 일, 메모리, 디스크, MSX 속도를 봅니다. 이 PC 가 얼마나 여유 있는지 알 수 있습니다.\n\n# 키\n[2] 배치 탭, [Tab] 탭 바꾸기",
            "# This screen\nWhat each CPU core does, memory, disks and MSX speed.\n\n# Keys\n[2] layout tab, [Tab] tabs",
        ],
    ),
    (
        ["네트워크·무선랜", "Network"],
        [
            "# 이 화면\n무선랜과 유선랜을 정합니다. 네트워크 카트리지(슬롯 창의 X86MSX)를 꽂은 MSX 프로그램이 씁니다.\n\n# 무선랜\n주변 무선랜 이름을 고르고 비밀번호를 넣으면 이어지고, 다음부터 저절로 이어집니다.\n\n# 알아 두기\n무선랜 칩마다 맞는 드라이버 파일이 DRV 폴더에 있어야 합니다.",
            "# This screen\nWireless and wired network for the network cartridge.\n\n# Wi-Fi\nPick a network and enter the password; it reconnects by itself.\n\n# Note\nEach chip needs its driver file in the DRV folder.",
        ],
    ),
    (
        ["USB 관리", "USB"],
        [
            "# USB 안전 제거\n저장이 끝난 것을 확인하고 뽑아도 되게 합니다.\n\n# 전체 용량 사용\n큰 USB 의 남은 공간까지 쓸 수 있게 넓힙니다.\n\n# 주의\n작업 중에는 USB 를 뽑거나 전원을 끄지 마세요.",
            "# Safe removal\nMakes sure everything is saved before you pull the drive.\n\n# Use full capacity\nLets a large USB drive use its remaining space.\n\n# Caution\nDo not pull the drive or power off meanwhile.",
        ],
    ),
    (
        ["언어·글꼴", "Language and font"],
        [
            "# 이 화면\n10 개 언어 가운데 고릅니다. 한국어 글꼴은 fonts 폴더에 .x8f 글꼴을 넣으면 늘어납니다. 도움말 글은 한국어와 영어입니다.",
            "# This screen\nChoose among 10 languages. Add .x8f Korean fonts to the fonts folder. Help is Korean or English.",
        ],
    ),
    (
        ["카메라", "Camera"],
        [
            "# 이 화면\nPC 에 달린 USB 카메라의 영상을 봅니다.\n\n# 알아 두기\n카메라를 못 찾으면 꽂힌 USB 장치를 확인하세요. [Esc] 로 닫습니다.",
            "# This screen\nShows the USB camera picture. [Esc] closes.",
        ],
    ),
];

/// 화면 설명 수
pub const fn count() -> usize {
    PAGES.len()
}

fn side() -> usize {
    usize::from(lang::get() != 0)
}

pub fn name(i: usize) -> &'static str {
    PAGES[i % PAGES.len()].0[side()]
}

pub fn text(i: usize) -> &'static str {
    PAGES[i % PAGES.len()].1[side()]
}

