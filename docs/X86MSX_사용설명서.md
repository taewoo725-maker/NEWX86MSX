<!-- made in Kim.T.W. 수정일 : 2026-12-17 -->
# X86MSX 사용설명서

**USB 하나 꽂으면, 음원 장비까지 갖춘 MSX 가 됩니다.**

0.5.4 판 기준 · made in Kim.T.W.

<p align="center">
  <img src="manual_img/boot.png" width="720" alt="부팅 화면"><br>
  <sub>▲ 부팅 화면</sub>
</p>

> 그림은 모두 X86MSX 의 실제 화면입니다(가상 PC 에서 찍음). 기종 롬이 필요한 창은 turbo R 기종으로, 나머지는 무료 BIOS(C-BIOS)로 켰습니다.

## 차례

- [1. X86MSX 의 장점](#1-x86msx-의-장점)
- [2. 시작하기](#2-시작하기)
- [3. 폴더](#3-폴더)
- [4. 화면과 조작](#4-화면과-조작)
- [5. 따라 하기](#5-따라-하기)
- [6. 메뉴 한눈에](#6-메뉴-한눈에)
- [7. 카트리지](#7-카트리지)
- [8. 디스크·카세트·하드](#8-디스크카세트하드)
- [9. 저장하고 남기기](#9-저장하고-남기기)
- [10. 기종과 실행](#10-기종과-실행)
- [11. 속성](#11-속성)
- [12. 화면](#12-화면)
- [13. 소리](#13-소리)
- [14. MIDI 음원](#14-midi-음원)
- [15. 도구](#15-도구)
- [16. 도움말·시스템](#16-도움말시스템)
- [17. 단축키 모음](#17-단축키-모음)
- [18. 문제 해결](#18-문제-해결)

---

## 1. X86MSX 의 장점

| 장점 | 내용 |
|---|---|
| **켜면 바로 MSX** | 윈도우 없이 USB 로 부팅합니다. 남는 PC 나 노트북이 MSX 전용기가 됩니다. |
| **멈추지 않고, 끊기지 않게** | 소리 계산, USB 읽기·쓰기 같은 느린 일을 CPU 의 다른 코어에 맡깁니다. |
| **MIDI 음원 장비가 안에** | MT-32, CM-32L, CM-64, SC-55, SC-88, SC-8850, XV-3080, JV-1080 등을 롬으로 돌립니다. 장비도 케이블도 필요 없습니다. |
| **장비를 만지는 느낌** | 음원의 앞면이 화면에 나오고 LCD, 단추, 음량 손잡이가 움직입니다. |
| **MSX 의 모든 세대** | MSX, MSX2, MSX2+, turbo R. 그 밖에 ColecoVision, SG-1000, SVI. |
| **확장 장치가 풍부** | FM-PAC, SCC, MoonSound, Makoto, MSX-AUDIO, GFX9000, Video9000, IDE, SCSI 등 |
| **카트리지를 진짜처럼** | 슬롯에 꽂고 빼며, 슬롯 확장 카트리지도 ON/OFF 합니다. |
| **폴더가 곧 하드 디스크** | USB 폴더에 파일을 넣으면 MSX 의 하드 디스크가 됩니다. |
| **게임 데이터베이스** | 7,600여 개의 정보로 롬 종류를 알아보고 게임 정보를 보여 줍니다. |
| **남기기** | 상태 저장, 화면 저장, 소리 저장, 영상 녹화, 프린터 출력 |
| **고쳐 쓰기** | 머신 구성, 키 배치, 단축키를 직접 바꿉니다. |
| **10개 언어** | 모든 창을 키보드, 마우스, 게임패드로 조작합니다. |

---

## 2. 시작하기

### 필요한 것
- 64비트 PC (UEFI 방식)
- USB 메모리 (FAT32)
- 키보드 (게임패드와 마우스는 있으면 씁니다)

### 처음 켜기
1. 배포받은 **전체파일** zip 을 풀어 USB 메모리의 맨 위에 모두 복사합니다.
2. PC 설정(BIOS)에서 **Secure Boot** 를 끕니다.
3. PC 를 켜면서 부팅 장치 고르기 키를 눌러 USB 를 고릅니다. (PC 마다 `F12`, `F9`, `Esc` 등)
4. 타이틀 화면(어두운 방에서 옛 모니터가 켜지는 그림)이 나오고, 잠시 뒤 MSX 화면이 나옵니다. 처음에는 C-BIOS 로 켜집니다.
   고른 기종의 롬을 못 읽어 C-BIOS 로 켜질 때는 타이틀 아래에 그 까닭이 한 줄 나옵니다.

> **상용 롬은 들어 있지 않습니다.** C-BIOS 에는 BASIC 이 없고 카트리지만 실행합니다. BASIC 이나 디스크를 쓰려면 본인이 가진 기종 롬을 `Machines\기종 이름\` 에 넣으세요.

### 끄기
`F10` → **파일** → **끝내기(전원 끄기)**. 바뀐 내용을 USB 에 저장한 뒤 전원을 끕니다. USB 를 뽑기 전에는 **USB 안전 제거**를 씁니다.

---

## 3. 폴더

롬은 들어 있지 않아도 **폴더 이름은 아래 그대로** 씁니다.

```
USB
├─ EFI\BOOT\              BOOTX64.EFI (X86MSX 본체)
├─ Machines\              기종 롬
│  ├─ Shared Roms\        여러 기종·특수 카트리지가 함께 쓰는 롬
│  ├─ C-BIOS\             무료 BIOS, MSX (들어 있음)
│  ├─ CBIOS2P\            무료 BIOS, MSX2+ (들어 있음)
│  └─ 기종 이름\           예: MSXturboR - Panasonic FS-A1GT\
├─ MidiSound\             MIDI 음원 롬
│  ├─ SoundFont\          .sf2 (TimGM6mb.sf2 들어 있음)
│  ├─ MT32\               MT-32 · CM-32L · CM-32P · CM-64
│  ├─ SC55\  SC55MK2\  SC55ST\  SC155\  SCB55\  SCC1A\
│  ├─ SC88\               SC-88 · SC-88VL
│  ├─ SC88PRO\  SK88PRO\  VEGSPRO\  SC880\
│  ├─ SC8820\  SC8850\  XPGS\
│  └─ XV3080\  JV1080\  MV30\
├─ Storage Device\        MSX 에 넣어 쓰는 파일
│  ├─ ROMS\  DISK\  CAS\  HARDDISK\     게임 롬, 디스크, 카세트, 하드 이미지
│  ├─ VMFolder\           폴더를 하드 디스크로 (MSXDOSA, MSXDOS2A, NEXTORA)
│  ├─ BASIC\              BASIC 텍스트 (.TXT)
│  ├─ GameShots\          게임 고르기 창의 화면 그림
│  └─ X86용프로그램\       MSX 안에서 쓰는 우리 프로그램
├─ Databases\             게임·롬 데이터베이스
├─ DRV\                   무선랜 펌웨어와 설정
├─ Icons\  fonts\          상태 그림, 음원 앞면 그림, 글꼴
├─ Keyboard Config\       단축키 설정
├─ Printer\  SRAM\  States\          프린터, 게임 저장, 상태 저장
├─ Screenshots\  Audio\  Video\      화면 저장, 소리 저장, 녹화
└─ x86msx.ini             설정 (자동으로 만들어짐)
```

---

## 4. 화면과 조작

`F10`(게임패드는 Start)을 누르면 왼쪽에 메뉴가 열립니다. 메뉴가 열려 있는 동안 MSX 와 소리는 잠시 멈춥니다.

<img align="left" hspace="24" vspace="10" src="manual_img/menu.png" height="440" alt="메뉴">

**왼쪽 막대**
- 위: **파일 · 실행 · 옵션 · 도구 · 도움말** 다섯 메뉴
- 아래: 카트리지 슬롯, 테이프, 하드 디스크가 비었는지 들었는지
- 맨 아래: 음원마다의 소리 크기 막대
- 화면 오른쪽 위에는 지금 기종 이름이 나옵니다.

| 키 | 하는 일 |
|---|---|
| `↑` `↓` | 고르기 |
| `Enter` / `→` | 열기·실행 |
| `←` / `Esc` | 한 단계 뒤로 |
| `Tab` | 창 안의 탭 바꾸기 |
| `←` `→` | 값 바꾸기, 슬라이더 |

마우스로도 똑같이 쓰며 오른쪽 단추는 `Esc` 와 같습니다. **창 아래 줄에 그 창에서 쓰는 키가 적혀 있습니다.**

<br clear="all">

---

## 5. 따라 하기

### 게임 롬 실행하기
1. 롬 파일을 USB 의 `Storage Device\ROMS\` 에 넣습니다.
2. MSX 에서 `F6` 을 누릅니다.
3. 슬롯 1 을 고르고 `Enter` → 롬을 고르고 `Enter`
4. `F5` 를 누르면 리셋하고 실행합니다.

### 디스크 게임 실행하기
1. 디스크 이미지를 `Storage Device\DISK\` 에 넣습니다.
2. 디스크 드라이브가 있는 기종을 고릅니다.
3. `F7` → 드라이브 A → `Enter` → 디스크를 고릅니다.
4. `F5` 로 리셋하고 실행합니다.

### 하던 게임 이어 하기
- 저장: `LCtrl+F9`
- 불러오기: `LAlt+F9` (같은 기종·카트리지·디스크가 꽂혀 있어야 합니다)

### 음원 장비 소리 듣기
1. 음원 롬을 `MidiSound\` 의 해당 폴더에 넣습니다.
2. MIDI 단자가 있는 기종(예: FS-A1GT)을 고릅니다.
3. **옵션 → 미디 → 미디** 에서 음원을 꽂습니다.
4. `F9` 로 음원 앞면을 봅니다.

---

## 6. 메뉴 한눈에

### 파일
<img align="left" hspace="24" vspace="10" src="manual_img/menu_file.png" width="380" alt="파일 메뉴">

| 항목 | 단축키 | 하는 일 |
|---|---|---|
| 미디어 ▸ | | 카트리지, 디스크, 하드 디스크, 카세트, 전체해제 |
| 상태 바로 저장 | `LCtrl+F9` | 지금 순간을 저장 |
| 상태 바로 불러오기 | `LAlt+F9` | 저장한 순간부터 다시 |
| 화면 저장 | `PrtSc` | 그림 파일로 |
| 소리 저장 | `RCtrl+F6` | 소리 파일로 |
| 영상 녹화 | `LShift+PrtSc` | 시작/멈춤 |
| 프린터 ▸ | | 인쇄 받는 방법 |
| BASIC TXT변환… | | 텍스트를 BASIC 으로 |
| USB 안전 제거 | | 뽑기 전에 |
| PC 재부팅 / 끝내기 | | |

<br clear="all">

<img align="left" hspace="24" vspace="10" src="manual_img/menu_media.png" width="380" alt="미디어 메뉴">

**미디어 ▸** 를 열면 카트리지, 디스크, 하드 디스크, 카세트를 고릅니다.

**전체해제** 는 꽂은 것을 모두 뺍니다.

<br clear="all">

### 실행 · 옵션

| 실행 | 옵션 |
|---|---|
| <img src="manual_img/menu_run.png" width="340" alt="실행 메뉴"> | <img src="manual_img/menu_option.png" width="340" alt="옵션 메뉴"> |

### 도구 · 도움말

| 도구 | 도움말 |
|---|---|
| <img src="manual_img/menu_tool.png" width="340" alt="도구 메뉴"> | <img src="manual_img/menu_help.png" width="340" alt="도움말 메뉴"> |

> 메뉴 항목은 지금 기종과 꽂힌 장치에 맞춰 달라집니다. 예를 들어 **미디** 는 MIDI 단자가 있을 때만, **디스크** 는 드라이브가 있을 때만 쓸 수 있습니다.

---

## 7. 카트리지

### 7.1 슬롯 창 (`F6`)
실제 MSX 처럼 슬롯에 카트리지를 꽂습니다.

<img align="left" hspace="24" vspace="10" src="manual_img/cart_slots.png" width="520" alt="카트리지 슬롯">

| 키 | 하는 일 |
|---|---|
| `Enter` | 롬 고르기 |
| `F1` | 최근에 쓴 파일 |
| `F3` | 특수 카트리지 |
| `F4` | 꺼내기 |
| `F5` | 리셋하고 실행 |

<br clear="all">

<img align="left" hspace="24" vspace="10" src="manual_img/cart_inserted.png" width="520" alt="카트리지를 꽂은 모습">

꽂으면 슬롯에 카트리지 그림과 파일 이름이 보입니다.

<br clear="all">

### 7.2 롬 고르기

<img align="left" hspace="24" vspace="10" src="manual_img/cart_pick.png" width="520" alt="롬 고르기">

- 왼쪽 위에 지금 폴더 위치, 왼쪽에 파일 목록, 오른쪽에 게임 화면 그림과 정보가 나옵니다.
- **게임과 같은 이름의 PNG 를 두면 선택창에 그 그림이 열립니다.** 예: `Aleste.rom` 옆에 `Aleste.png`. 디스크·테이프 파일도 같습니다.
- 찾는 차례: ① 게임 파일 옆의 같은 이름 `.png` → ② `Storage Device\GameShots\` 의 같은 이름 `.png` → ③ 게임 데이터베이스에 적힌 그림, 없으면 `GameShots\<SHA-1 40글자>.png`.
- 그림은 PNG, 가로 640 · 세로 480 이하, 512 KB 이하여야 합니다.

| 키 | 하는 일 |
|---|---|
| `Enter` | 고르기 |
| `F1` | 정보 칸 |
| `F3` | ROMtype (롬 종류 바꾸기) |
| `F4` | 다시 읽기 |
| `F5` | 원래대로 |
| `Esc` | 취소 |

<br clear="all">

### 7.3 롬 종류 (매퍼)

<img align="left" hspace="24" vspace="10" src="manual_img/cart_romtype.png" width="520" alt="롬 종류">

롬 종류는 데이터베이스로 자동 판별합니다. 게임이 안 뜨면 `F3` 으로 다른 종류를 골라 보세요. 데이터베이스에 없는 롬은 처음에 종류를 묻고 기억합니다.

<br clear="all">

### 7.4 특수 카트리지 (슬롯 창에서 `F3`)
음원, 저장 장치 같은 카트리지를 파일 없이 골라 꽂습니다.

<img align="left" hspace="24" vspace="10" src="manual_img/special.png" width="520" alt="특수 카트리지">

| 분류 | 들어 있는 것 |
|---|---|
| Sound | 음원 카트리지 |
| Storage | 디스크 인터페이스, IDE, SCSI, Nowind |
| Memory | 메모리 확장 |
| Video | 화면 확장 (GFX9000 등) |
| Interface | 연결 장치 |
| MSX-DOS2 | MSX-DOS2 카트리지 |
| X86MSX | X86MSX 만의 카트리지 |

<br clear="all">

<img align="left" hspace="24" vspace="10" src="manual_img/special_sound.png" width="430" alt="음원 카트리지">

**Sound** — PSG 두 개, SCC, FM-PAC, MSX-AUDIO, MoonSound, Yamaha SFG, Makoto 등

<br clear="all">

<img align="left" hspace="24" vspace="10" src="manual_img/special_storage.png" width="430" alt="저장 장치 카트리지">

**Storage**

<br clear="all">

**X86MSX** — X86 Multimedia, X86 MIDI, 가상 하드(Nextor 2.X / 3.X), 네트워크

<img align="left" hspace="24" vspace="10" src="manual_img/special_x86.png" width="520" alt="X86MSX 카트리지">

> 롬이 필요한 카트리지는 `Machines\Shared Roms\` 에 롬을 넣어야 합니다. 네트워크 카트리지는 실기 확인이 더 필요합니다.

<br clear="all">

---

## 8. 디스크·카세트·하드

### 8.1 디스크 (`F7`)

<img align="left" hspace="24" vspace="10" src="manual_img/disk.png" width="520" alt="디스크 창">

가운데는 디스크 보관함, 양옆은 드라이브 A·B 입니다.

| 키 | 하는 일 |
|---|---|
| `Enter` | 디스크 고르기 |
| `F1` | 최근 파일 |
| `F2` | 쓰기 보호 |
| `F3` | 다음 디스크 |
| `F4` | 꺼내기 |
| `F5` | 리셋하고 실행 |

<br clear="all">

<img align="left" hspace="24" vspace="10" src="manual_img/disk_pick.png" width="520" alt="디스크 고르기">

- 여러 장짜리 게임은 창을 열지 않고 `LCtrl+F7`(A), `LAlt+F7`(B)로 다음 장을 넣습니다.
- MSX 가 디스크에 쓴 내용은 **USB 의 이미지 파일에도 저장됩니다.** 원본이 필요하면 미리 복사해 두세요.

<br clear="all">

### 8.2 카세트 (`F8`)

<img align="left" hspace="24" vspace="10" src="manual_img/tape.png" width="520" alt="카세트 창">

데이터 레코더 모양 그대로입니다. 녹음, 재생, 되감기, 빨리감기, 정지·꺼냄 단추와 카운터가 있고, 왼쪽에 최근 테이프가 나옵니다. `F3` 되감기, `F4` 꺼내기.

<br clear="all">

**카세트 재생 창 (`LCtrl+F8`)** — 테이프를 읽는 동안 게임 화면 가운데에 저절로 뜨고, `LCtrl+F8` 로 여닫고 `Esc` 로 닫습니다. 단추는 마우스로 누릅니다.

- **재생**: 멈춘 테이프를 이어서 읽습니다.
- **정지**: 테이프를 멈춥니다. MSX 는 그 자리에서 기다립니다. 그만두려면 MSX 에서 `Ctrl+STOP`(PC 의 `Ctrl+End`).
- **뒤로 감기**: 지금 파일의 처음으로. 한 번 더 누르면 앞 파일로 갑니다.
- **빨리 감기**: 다음에 읽을 파일 바로 앞까지 갑니다.

<br clear="all">

### 8.3 하드 디스크

<img align="left" hspace="24" vspace="10" src="manual_img/hard.png" width="520" alt="하드 디스크 창">

오른쪽 위에서 **이미지 하드**(파일 하나가 하드) 와 **가상 하드**(폴더가 하드) 를 고릅니다.

| 키 | 하는 일 |
|---|---|
| `Enter` | 이미지 고르기 |
| `F2` | 가상 하드로 |
| `F4` | 꺼내기 |
| `F5` | 리셋하고 실행 |
| `Shift+F5` | 디스켓으로 부팅 |
| `I` | 하드 정보 |

부팅 때 `Del` 을 누르고 있으면 디스켓을 먼저 읽습니다.

<br clear="all">

### 8.4 가상 하드: 폴더가 하드 디스크

`Storage Device\VMFolder\` 안의 폴더가 MSX 의 하드 디스크가 됩니다.

| 폴더 | 이 파일을 넣으면 부팅 |
|---|---|
| `MSXDOSA` | MSXDOS.SYS, COMMAND.COM → MSX-DOS1 (FAT12, 15 MB 까지) |
| `MSXDOS2A` | MSXDOS2.SYS, COMMAND2.COM → MSX-DOS2 |
| `NEXTORA` | NEXTOR.SYS, COMMAND2.COM → Nextor |

MSX 가 바꾼 파일은 USB 에 다시 저장됩니다. 저장이 끝나기 전에 전원을 끄지 마세요.

### 8.5 빈 이미지 만들기
**도움말 → 시스템 → 이미지 만들기**

<img align="left" hspace="24" vspace="10" src="manual_img/image_make.png" width="520" alt="이미지 만들기">

1. **종류:** 디스크 이미지 또는 하드 디스크 이미지
2. **형식:** 디스크 용량 (예: 3.5" 2DD 720 KB)
3. **파일 이름** 과 **저장 폴더** 를 정하고 `Enter`

<br clear="all">

---

## 9. 저장하고 남기기

| 하는 일 | 키 | 저장 위치 |
|---|---|---|
| 상태 저장 / 불러오기 | `LCtrl+F9` / `LAlt+F9` | `States\` |
| 화면 저장 | `PrtSc` | `Screenshots\` |
| 소리 저장 | `RCtrl+F6` | `Audio\` |
| 영상 녹화 (시작/멈춤) | `LShift+PrtSc` | `Video\` |
| 프린터 출력 | 파일 → 프린터 | `Printer\` |

화면 저장과 녹화에 창·메뉴까지 담을지, MSX 화면만 담을지는 **옵션 → 화면** 에서 고릅니다.

### 프린터
<img align="left" hspace="24" vspace="10" src="manual_img/menu_printer.png" width="380" alt="프린터 메뉴">

- **출력 안 함 / 텍스트 파일(.txt) / 원본 파일(.prn)**
- **인쇄 끝내기** (`RAlt+F7`): 지금까지 받은 것을 파일로 저장
- **팝업:** 인쇄된 용지를 언제 보여 줄지
- **인쇄한 용지 보기 · 용지 찢기**

<br clear="all">

### 프린터 용지 창

MSX 가 인쇄한 것(`LPRINT`, `LLIST`)이 엡손 FX-80 처럼 연속 용지에 찍혀 나옵니다. 왼쪽은 뽑은 용지 보관함, 가운데는 용지, 오른쪽 위 작은 모니터는 지금 MSX 화면입니다.

<p align="center">
  <img src="manual_img/printer_window.png" width="720" alt="프린터 용지 창"><br>
  <sub>▲ 프린터 용지 창</sub>
</p>

| 키 | 하는 일 |
|---|---|
| `S` | 뜯어서 PDF 로 저장 |
| `G` | 그림(PNG)으로 저장 |
| `T` | 글자(.txt)로 저장 |
| `Del` 두 번 | 버리기 |
| `PgUp` `PgDn` | 쪽 넘겨 보기 |
| `+` `-` | 확대·축소 |
| `Tab` | 보관함 |
| `↑` `↓`, `Enter` | 설정 고르고 바꾸기 |
| `Space` | 인쇄 멈춤/계속 |
| `L` / `F` | 줄 / 쪽 넘기기 |
| `H` / `R` | 16진수로 보기 / 프린터 초기화 |
| `Esc` | 닫기 (인쇄는 계속됩니다) |

설정: 인쇄 모습(실물 속도/바로), 인쇄 소리, 줄무늬 용지, 컬러·검정 리본, 한글 모아쓰기, 용지 길이(11/12인치), **구멍 띠·접는 선**(화면과 저장한 PDF·PNG 에 같이 적용). 저장한 파일은 `Printer\` 폴더에 남습니다.

---

## 10. 기종과 실행

### 10.1 기종 고르기 (실행 → 기종…)

<img align="left" hspace="24" vspace="10" src="manual_img/machine.png" width="490" alt="기종 고르기">

- `MSX` / `MSX2` / `MSX2+` / `turbo R` 탭에서 고릅니다.
- 처음에는 **C-BIOS**(MSX)와 **CBIOS2P**(MSX2+)가 있습니다. 그림은 본인의 turbo R 롬을 넣은 예입니다.
- 흐리게 보이는 기종은 롬 파일이 없는 것입니다.
- 다른 기종을 고르면 그 기종으로 다시 켜집니다.

| 키 | 하는 일 |
|---|---|
| `↑` `↓` | 기종 고르기 |
| `Tab` / `Shift+Tab`, `1`~`4` | 세대 바꾸기 |
| 글자 | 그 글자로 시작하는 기종으로 |

<br clear="all">

### 10.2 리셋

| 항목 | 키 | 뜻 |
|---|---|---|
| 하드 리셋 | `LAlt+F2` | 전원을 껐다 켜기 |
| 소프트 리셋 | `LCtrl+F2` | 리셋 단추 |
| 전체 리셋 | `LCtrl+LAlt+Del` | 카트리지도 빼고 처음부터 |
| 리셋(CTRL 누른 채) | `RCtrl+F2` | 내장 프로그램을 건너뛸 때 |

### 10.3 속도

<img align="left" hspace="24" vspace="10" src="manual_img/menu_speed.png" width="380" alt="속도 메뉴">

보통(100%), 2배, 4배, 최대, 5% 빠르게·느리게. `LShift+F12` 는 누르는 동안만 최대 속도, `RShift+F12` 는 보통 속도입니다.

<br clear="all">

---

## 11. 속성

**옵션 → 속성**

<img align="left" hspace="24" vspace="10" src="manual_img/property.png" width="520" alt="속성">

| 칸 | 내용 |
|---|---|
| **MSX 기종** | 지금 기종. `←` `→` 로 바꿉니다. |
| **카트리지 슬롯 확장** | 슬롯마다 ON/OFF. OFF 는 확장기를 뽑되 안에 꽂은 것을 기억합니다. **RESET** 은 안의 것을 모두 뺍니다. |
| **슬롯 구성** | 슬롯에 무엇이 있는지 |
| **상태 아이콘** | 화면의 상태 그림을 언제 보일지 |
| **에뮬레이션 속도** | Z-80 속도, 최대 속도 |
| **상태 저장** | 1: 실행 중인 상태까지 이어서 / 2: 구성만 저장하고 새로 부팅 |
| **기능** | CTRL 누르고 자동 재시작, 켤 때 CTRL 자동 누름, 디스크·하드 접근 때 가속, 프런트 스위치 |

<br clear="all">

---

## 12. 화면

### 12.1 화면 (옵션 → 화면 → 화면)

<img align="left" hspace="24" vspace="10" src="manual_img/screen.png" width="520" alt="화면 설정">

- **가로 비율:** 4:3 / TV 비율 / 전체화면
- **화면 소스:** 자동 / MSX(VDP)
- **타이밍:** VDP 명령 타이밍
- **화면 저장·녹화에 담을 것:** 보이는 화면 전체 / MSX 화면만

<br clear="all">

### 12.2 효과 (`Tab` 으로 옮깁니다)

<img align="left" hspace="24" vspace="10" src="manual_img/effects.png" width="520" alt="효과">

- **모니터 유형:** 컬러, 흑백, 녹색, 호박색
- **모니터 에뮬레이션, 감마, 밝기, 대비, 채도**
- **스캔라인, 흐림, 잔상, 잡음:** 옛 모니터의 느낌
- **스프라이트 보이기**, **한 줄 스프라이트 제한 풀기**(깜박임 줄임)
- **화면 조정 기본값** 으로 되돌립니다.

<br clear="all">

---

## 13. 소리

### 13.1 사운드 설정 (옵션 → 사운드)

<img align="left" hspace="24" vspace="10" src="manual_img/sound.png" width="520" alt="사운드 설정">

음원마다 고릅니다.
- **ON** 항상 켬 · **AUTO** 기종과 카트리지에 맞춤 · **OFF** 끔
- 초록 점은 지금 켜진 음원, 흐린 칸은 지금 없는 음원입니다.

| 묶음 | 음원 |
|---|---|
| FM 음원 | MSX-MUSIC, MSX-AUDIO |
| 확장 음원 | MoonSound, Dual PSG, Joyrex, Makoto |
| 카트리지·내장 음원 | AY PSG2, SCC, SFG, X86 Multimedia, PCM |
| 기타 | FM Towns, 스테레오 |

<br clear="all">

### 13.2 믹서 (`F12`)

<img align="left" hspace="24" vspace="10" src="manual_img/mixer.png" width="520" alt="믹서">

음원마다 음량·좌우·켜기를 정합니다. **I-O** 줄은 카세트 읽는 소리, 디스크·하드 접근 소리, 프린터 소리이며 처음에는 무음입니다. 전체 음량과 **스피커 보정**(노트북의 작은 스피커용)을 정합니다. **설정 저장** 을 누르면 다음에도 그대로입니다.

<br clear="all">

**세부 믹서** — 믹서에서 `F12` 를 한 번 더 누르면(또는 옵션 → 사운드 → 세부 믹서) 음원 칩 안의 소리 줄을 하나씩 듣고 끄고 음량을 정합니다.

| 키 | 하는 일 |
|---|---|
| `←` `→` | 줄 고르기 |
| `↑` `↓` | 음량 |
| `Tab` | 칩 바꾸기 |
| `Space` `Enter` | 켜기/끄기 |
| `S` / `A` | 이 줄만 듣기 / 모두 켜기 |
| `\` | 처음 값 |
| `Esc` | 닫기 |

<br clear="all">

### 13.3 출력장치 (옵션 → 출력장치)

<img align="left" hspace="24" vspace="10" src="manual_img/output.png" width="520" alt="출력장치">

- **화면 출력:** 화면이 나갈 곳
- **소리 출력:** 자동 / 스피커(이어폰) / HDMI

음량은 `LAlt+↑`, `LAlt+↓`, 둘을 같이 누르면 무음입니다.

<br clear="all">

---

## 14. MIDI 음원

MSX 프로그램이 MIDI 를 쓰려면 MIDI 단자가 있어야 합니다. 단자는 **FS-A1GT 같은 기종**에 있고, **MSX-MIDI, Yamaha SFG, MSX-AUDIO(Philips) 카트리지**로도 생깁니다.
**MIDI 전면창(`F9`)은 단자가 없어도** 혼자 음원을 골라 `.mid` 파일을 연주할 수 있습니다.

<img align="left" hspace="24" vspace="10" src="manual_img/menu_midi.png" width="380" alt="미디 메뉴">

**옵션 → 미디** 안에 세 가지가 있습니다.

- **미디** — 음원 꽂기
- **MIDI 믹서** (`LCtrl+F12`)
- **MIDI 전면창** (`F9`)

<br clear="all">

### 14.1 음원 꽂기 (옵션 → 미디 → 미디)

<img align="left" hspace="24" vspace="10" src="manual_img/midi_setup.png" width="520" alt="MIDI 설정">

그림은 소리가 가는 길입니다. **MIDI OUT 단자 → 음원 → MIDI 믹서 → 공간 음향 → 전체 믹서 → 스피커**

- `Ins` 로 음원 꽂기: MT-32/CM-32L, GM 음원(SoundFont), SC-55, USB MIDI 장치, `.mid` 녹음기
- **CM-64** 는 MT-32/CM-32L 음원의 롬 목록에서 **"CM-64 (… + CM-32P)"** 줄을 골라야 켜집니다. CM-32P 롬(`MidiSound\MT32\` 의 프로그램 롬과 `cm32p_wave0~2.bin`)이 없으면 그 줄이 흐립니다.
- **GS 롬 음원**(SC-55 … MV-30)은 **한 대만** 꽂을 수 있습니다. GS 를 하나 더 꽂으면 GS SoundFont 로 꽂힙니다.
- 롬 목록은 켤 때 USB 를 살펴 둔 것입니다. 켠 뒤 롬을 더 넣었으면 다시 켜야 보입니다.
- 한 음원의 롬을 읽는 동안에도 이미 켜진 다른 음원은 계속 소리 납니다.
- 꽂은 음원마다 **롬, 받는 채널, 소리, 좌우** 를 정하고 **시험음** 을 들어 봅니다. 빼기 단추로 뺍니다.
- `Tab`: **공간 음향**(리버브·코러스) 탭
- USB MIDI 키보드를 꽂으면 MSX 프로그램이 건반을 받습니다.

<br clear="all">

### 14.2 음원 전면창 (`F9`)
실제 기기의 앞면이 나옵니다. MSX 화면은 위에 그대로 보입니다.

**SC-55mkII**

<p align="center">
  <img src="manual_img/midi_front.png" width="720" alt="SC-55 전면창"><br>
  <sub>▲ SC-55 전면창</sub>
</p>

**MT-32**

<p align="center">
  <img src="manual_img/midi_front_mt32.png" width="720" alt="MT-32 전면창"><br>
  <sub>▲ MT-32 전면창</sub>
</p>

| 키 | 하는 일 |
|---|---|
| `↑` `↓` | 단추 고르기 |
| `[` `]` | 단추의 왼쪽 / 오른쪽 누르기 |
| `Space` | 누르기 |
| `\` | 잠금 (단추 여러 개 같이 누르기) |
| `Home` | 음원 고르기 |
| `Ins` | 연주 목록 (MIDI 파일) |
| `Del` | 연주 멈춤 (멈춘 때 누르면 다시 재생) |
| `PgUp` `PgDn` | 이전 · 다음 곡 |
| `←` `→` `Tab` | 음원 탭 바꾸기 (단추가 없는 음원은 숫자 키도) |
| `Esc` `Enter` | 닫기 |

마우스로 단추를 직접 눌러도 됩니다. 왼쪽 위 탭으로 꽂은 음원을 바꿉니다.

**음원 고르기 (`Home`)**

<p align="center">
  <img src="manual_img/midi_front_pick.png" width="720" alt="음원 고르기"><br>
  <sub>▲ 음원 고르기 상자</sub>
</p>

전면창에서 `Home` 을 누르면 지금 탭의 음원을 다른 음원으로 바꿔 들어 볼 수 있습니다. 꽂은 음원이 하나도 없어도 열립니다. MIDI 단자가 없는 기종에서도 됩니다 (전면창이 떠 있는 동안만 소리를 내고, 닫으면 멈춥니다).

- 화살표로 고르고 `Enter` 로 바꿉니다. `Esc` 는 그대로 둡니다. **빼기** 는 그 음원을 뺍니다.
- 롬이 없는 음원은 흐리게 나오고 고를 수 없습니다. 고르면 롬은 저절로 읽힙니다.
- 여기서 고른 음원은 **잠깐 쓰는 것**입니다. 전면창을 닫거나 MSX 가 MIDI 를 내면 **옵션 → 미디** 에서 꽂아 둔 음원으로 돌아가고, 설정 파일에도 남지 않습니다. 계속 쓸 음원은 **옵션 → 미디 → 미디** 에서 꽂으세요.
- MSX 가 MIDI 를 연주하는 중에는 바꿀 수 없습니다.

### 14.3 MIDI 파일 연주
전면창에서 `Ins`(또는 **FILE** 단추)를 누르면 USB 의 `.mid` 파일을 골라 음원으로 연주합니다.

<img align="left" hspace="24" vspace="10" src="manual_img/midi_playlist.png" width="520" alt="연주 목록">

| 키 | 하는 일 |
|---|---|
| `Enter` | 바로 연주 (표시한 곡이 있으면 목록에 넣기) |
| `Space` | 곡 표시 |
| `Tab` | 연주 목록으로 |
| `Backspace` | 위 폴더 |

<br clear="all">

### 14.4 MIDI 믹서 (`LCtrl+F12`)

<img align="left" hspace="24" vspace="10" src="manual_img/midi_mixer.png" width="520" alt="MIDI 믹서">

| 키 | 하는 일 |
|---|---|
| `←` `→` | 음원 옮기기 |
| `↑` `↓` | 줄 옮기기 |
| `[` `]` | 값 바꾸기 |
| `\` | 처음 값 |
| `Enter` | 켜기/끄기 |
| `1`~`0`, `Q`~`Y` | 채널 1~16 켜고 끄기 |
| `A` / `D` | 채널 모두 / 기본값 |
| `←` `→` `Tab` | 음원 옮기기 |
| `Esc` | 닫기 (바꾼 값은 저장됩니다) |

> 음원 롬은 저작권이 있어 들어 있지 않습니다. SoundFont(TimGM6mb)는 들어 있습니다. 어떤 음원은 켜는 데 십몇 초가 걸리고, 코어가 적은 PC 에서는 무거운 음원이 꽂히지 않습니다.

<br clear="all">

---

## 15. 도구

### 15.1 머신 구성 편집기
기종의 슬롯 배치, 메모리, 칩을 직접 고칩니다.

<img align="left" hspace="24" vspace="10" src="manual_img/machine_editor.png" width="520" alt="머신 구성 편집기">

1. 머신 설정 칸에서 `Enter` → 세대 탭에서 머신을 고릅니다.
2. 슬롯 배치 등을 고칩니다.
3. `F2` 저장, `F4` 다른 이름으로, `F5` 실행

<br clear="all">

### 15.2 단축키 편집기

<img align="left" hspace="24" vspace="10" src="manual_img/shortcut_editor.png" width="520" alt="단축키 편집기">

- **프리셋:** 기본 / 게임 안전(리셋을 `Ctrl+Shift` 로) / 키 최소 (`F2`~`F4`)
- 동작을 골라 새 키를 정합니다. `F5` 모두 기본으로.

<br clear="all">

### 15.3 키 편집기
PC 키를 원하는 MSX 키에 연결합니다.

<img align="left" hspace="24" vspace="10" src="manual_img/key_editor.png" width="520" alt="키 편집기">

1. 그림에서 MSX 키를 고릅니다.
2. `Enter` 를 누르고 쓸 PC 키를 누릅니다.
3. `Del` 로 그 키를 되돌리고, `F5` 로 모두 기본으로.

<br clear="all">

### 15.4 입력장치

<img align="left" hspace="24" vspace="10" src="manual_img/input.png" width="440" alt="마우스 설정">

**마우스·터치패드** — 움직여 보며 시험하고, 감도, MSX 마우스 포트, X·Y 반전을 정합니다. 오른쪽 마우스 그림에서 누른 단추와 휠이 켜집니다.

<br clear="all">

<img align="left" hspace="24" vspace="10" src="manual_img/input_joystick.png" width="440" alt="조이스틱 설정">

**조이스틱** (`Tab`) — 게임패드의 방향과 단추를 눌러 MSX 가 읽는 값을 확인하고, 포트 1·2 에 연결할 것을 정합니다. 조이스틱 그림의 막대와 단추가 누른 대로 움직이고, 꽂지 않은 쪽은 어둡게 보입니다. 기본은 `A`·`X` = MSX 버튼 A, `B`·`Y` = MSX 버튼 B 입니다.

<br clear="all">

### 15.5 들여다보기 (`LCtrl+F5`)
게임 속을 들여다보는 창입니다. 메뉴의 **도움말 → 시스템 → 들여다보기** 로도 엽니다. `Tab` 으로 탭을 바꾸고, `Esc` 로 닫습니다.

<img src="manual_img/inspect_cheat.png" width="720" alt="들여다보기의 치트 찾기">

**치트 찾기** — 목숨·돈·시간이 들어 있는 자리를 찾아 고정합니다.

1. 화면에 보이는 숫자를 치고 `Enter`. 숫자를 모르면 늘었다 `U`, 줄었다 `D`, 그대로 `S`, 바뀌었다 `C`.
2. 게임을 하다가 값이 바뀌면 창을 다시 열어 또 좁힙니다. `R` 은 처음부터.
3. 남은 후보에서 `Enter` 를 누르면 "저장한 값" 에 남습니다. `Space` 고정 켜고 끄기, `[` `]` 값 바꾸기, `Del` 지우기.

`N` 은 이름 고치기입니다(영문·숫자). 저장한 값은 게임마다 USB 의 `Cheats` 폴더에 남고 다음에도 씁니다.

**되감기** — 처음에는 꺼져 있습니다. `Space` 로 켜면 1초마다 장면을 담아 둡니다. `←` `→` 1초, `PgUp` `PgDn` 10초를 고르고 `Enter` 를 누르면 그때부터 다시 합니다. `M` 은 표시, `↑` `↓` 는 표시한 곳으로. `S` 는 고른 순간을 상태 파일(`States`)로, `P` 는 그 화면을 그림 파일(`Screenshots`)로 저장합니다.

**화면** — 스프라이트 목록과 팔레트를 봅니다. `↑` `↓` 스프라이트, `Enter` 고른 것만 숨기기, `W` 누가 움직이나, `H` 스프라이트 모두 숨기기, `←` `→` 색 고르기, `[` `]` 밝기, `V` 색 돌리기, `Home` 원래대로, `Space` 장면 멈춤.

**누가 움직이나**는 고른 스프라이트의 자리를 화면에 옮기는 명령을 찾아 디버거에서 멈춥니다. RAM 에서 가져온 것이면 그 RAM 에 값을 쓴 명령까지 보여 줍니다. 게임이 돌면서 그 스프라이트를 다시 옮겨야 잡히고, `F5` 로 그만둡니다.

**메모리** — 16진 값을 보고 고칩니다. 숫자 두 자를 치면 그 자리가 바뀝니다. `G` 주소로 가기, `V` 보는 곳 바꾸기, `H` 값 고정, `W` 누가 바꾸는지 지켜보기, `X` 바뀌면 멈추기.

**디버거** — 명령을 한 줄씩 따라갑니다. `F5` 멈춤·계속, `F7` 한 줄, `Shift+F7` 한 줄 뒤로, `F8` 부름 건너, `Shift+F8` 이 일 끝까지, `F6` 한 장면, `↑` `↓` 줄 고르고 `Enter` 여기까지, `B` 멈춤 표시, `Del` 표시 모두 지움. 표시를 남긴 채 닫으면 그 곳에 닿을 때 창이 다시 열립니다.

**장면 시간표** — 한 장면 안에서 언제 VRAM·VDP·음원을 썼고 인터럽트가 왔는지 봅니다. `Space` 로 그 장면에서 멈춥니다.

> 아무것도 안 켜면 MSX 속도에 영향이 없습니다. 멈춤 표시·지켜보기를 켜 두면 창을 닫아도 느린 길로 돕니다.

---

## 16. 도움말·시스템

### 16.1 도움말

**윈도우 키 + `H`** 를 누르면 보던 창은 그대로 두고 그 위에 작은 팝업으로, 그 창이 무엇을 하는 곳이고 어떻게 쓰는지 설명이 나옵니다. 글이 길면 `↑` `↓` 로 넘기고, `Esc` 로 닫습니다. MSX 화면에서 누르면 전체 도움말입니다.

<p align="center">
  <img src="manual_img/screen_help.png" width="720" alt="화면별 도움말"><br>
  <sub>▲ 롬 고르기 창에서 윈도우+H</sub>
</p>
<img align="left" hspace="24" vspace="10" src="manual_img/help.png" width="520" alt="도움말">

왼쪽에서 주제를 고릅니다.

<br clear="all">

### 16.2 게임 데이터베이스

<img align="left" hspace="24" vspace="10" src="manual_img/game_db.png" width="520" alt="게임 데이터베이스">

게임이 되는 기종(turbo R·MSX2+·MSX2·MSX1)과 쓰는 음원을 보고 고칩니다.

| 키 | 하는 일 |
|---|---|
| 글자 | 제목으로 찾기 |
| `F2` / `F3` / `F4` | 보기 / 정렬 / 종류 |
| `Enter` | 정보 고치기 |
| `Ins` | 지금 게임 넣기 |
| `Del` | 정보 지우기 |

<br clear="all">

### 16.3 시스템

<img align="left" hspace="24" vspace="10" src="manual_img/menu_system.png" width="380" alt="시스템 메뉴">

**도움말 → 시스템** 에는 시스템 보기, [들여다보기](#155-들여다보기-lctrlf5), 파일 관리자, 이미지 만들기, USB 전체 용량 사용이 있습니다.

<br clear="all">

<img align="left" hspace="24" vspace="10" src="manual_img/system_view.png" width="520" alt="시스템 보기">

**시스템 보기** (`RCtrl+RShift+V`) — CPU 코어마다 하는 일, 메모리, 디스크, MSX 속도를 봅니다. `2` 배치 탭, `Tab` 탭 바꾸기.

<br clear="all">

**파일 관리자** (`F11`) — 두 칸을 놓고 파일을 옮깁니다.

<img align="left" hspace="24" vspace="10" src="manual_img/file_manager.png" width="520" alt="파일 관리자">

| 키 | 하는 일 |
|---|---|
| `Tab` | 왼쪽·오른쪽 |
| `Space` | 여러 개 고르기 |
| `F5` | 복사 |
| `F2` | 이름 바꾸기 |
| `Ins` | 새 폴더 |
| `Del` | 지우기 |

복사할 곳에 같은 이름이 있으면 덮어쓸지 묻습니다 (`Enter` 덮어쓰기, `Esc` 취소). 드라이브에 넣어 둔 디스크는 여기서 열거나 지울 수 없으니 먼저 꺼내세요.

**USB 전체 용량 사용** — 큰 USB 의 남은 공간까지 씁니다.

<br clear="all">

### 16.4 언어·글꼴 (옵션 → 언어·글꼴)

<img align="left" hspace="24" vspace="10" src="manual_img/language.png" width="520" alt="언어">

10개 언어를 고릅니다. 한국어 글꼴은 `fonts` 폴더에 `.x8f` 글꼴을 넣으면 늘어납니다. 도움말 글은 한국어와 영어입니다.

<br clear="all">

### 16.5 X86MSX 에 대하여

<img align="left" hspace="24" vspace="10" src="manual_img/about.png" width="520" alt="정보">

판 번호와 지원하는 기종·칩·음원, 지금 PC 의 정보, 글꼴과 라이선스를 보여 줍니다.

<br clear="all">

---

## 17. 단축키 모음

`L` 은 왼쪽, `R` 은 오른쪽 키입니다. 단축키 편집기에서 바꿀 수 있습니다.

| 키 | 하는 일 |
|---|---|
| `F10` | 메뉴 |
| 윈도우 키 + `H` | 지금 화면의 도움말 |
| `Pause` | 일시 정지 |
| `LAlt+F2` / `LCtrl+F2` / `RCtrl+F2` | 하드 / 소프트 / CTRL 누른 채 리셋 |
| `LCtrl+LAlt+Del` | 전체 리셋 |
| `F6` / `F7` / `F8` | 카트리지 / 디스크 / 카세트 창 |
| `LCtrl+F8` | 카세트 재생 창 |
| `LCtrl+F7` / `LAlt+F7` | 디스크 A / B 다음 장 |
| `LCtrl+F5` | 들여다보기 (치트 찾기·되감기·디버거) |
| `LCtrl+F9` / `LAlt+F9` | 상태 바로 저장 / 불러오기 |
| `F9` | MIDI 전면창 |
| `F11` | 파일 관리자 |
| `F12` / `LCtrl+F12` | 믹서 / MIDI 믹서 |
| `LAlt+↑` / `LAlt+↓` | 음량 (같이 누르면 무음) |
| `RAlt+F9` | 스테레오 / 모노 |
| `LShift+F12` / `RShift+F12` | 누르는 동안 최대 속도 / 보통 속도 |
| `PrtSc` / `LShift+PrtSc` | 화면 저장 / 녹화 |
| `RCtrl+F6` | 소리 저장 |
| `RCtrl+F7` | 스프라이트 보이기 |
| `LCtrl+F11` | 상태 아이콘 |
| `RAlt+F6` / `RAlt+F7` | 원본 인쇄 파일 / 인쇄 끝내기 |
| `RCtrl+RShift+V` | 시스템 보기 |

---

## 18. 문제 해결

| 증상 | 해 볼 것 |
|---|---|
| USB 로 부팅이 안 됨 | Secure Boot 끄기, UEFI 부팅 고르기, USB 를 FAT32 로 |
| BASIC 이 안 나옴 | 기종 롬을 넣고 그 기종을 고릅니다. |
| 디스크 메뉴가 흐림 | 디스크 드라이브가 있는 기종을 고릅니다. |
| 게임이 안 뜨거나 화면이 이상함 | 롬 종류(`F3`)를 바꾸고, 맞는 기종을 고른 뒤 하드 리셋 |
| MSX 프로그램의 MIDI 소리가 안 남, 미디 메뉴가 흐림 | MIDI 단자가 있는 기종이나 MIDI 카트리지를 씁니다. `.mid` 파일만 들으려면 `F9` 전면창을 씁니다. |
| MIDI 소리가 FM 처럼 남 | 음원 롬이 폴더에 있는지 확인 |
| 소리가 끊김 | 도움말 → 시스템 → 시스템 보기에서 확인 |
| 상태를 못 불러옴 | 저장할 때와 같은 기종·카트리지·디스크로 켭니다. |
| USB 가 안 보임 | 같은 USB 쪽에 다른 장치가 꽂혀 있는지 확인 |
| 그래도 안 됨 | 쓰는 PC 이름, 기종, 어떤 일이 일어나는지 알려 주세요. |

---

X86MSX 는 GNU GPL v3 자유 소프트웨어입니다(`LICENSE.txt`, `THIRD-PARTY-NOTICES.txt`). MSX 는 MSX Licensing Corporation 의 상표입니다. 본인이 넣은 롬은 본인 기기에서만 쓰고 배포하지 마세요.
