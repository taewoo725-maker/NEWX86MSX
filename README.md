# X86MSX (NEWX86MSX)

**PC 를 켜면 바로 MSX 가 뜨는 UEFI 에뮬레이터**

Windows에서 돌아가는 에뮬을 접할때마다 드는 생각이 Msxbasic에서 키를 눌러보면 알수 있습니다.
이상한 이질감,. 조금 다른 키감이라고 할지.
예전에는 심했는데 지금은 예타 에뮬도 빨라졌을것 같습니다.  그런 연유로 제작하게 된 
윈도도 리눅스도 필요 없습니다. USB 메모리 하나 꽂으면, 음원 장비까지 갖춘 MSX 가 됩니다.
MSX, MSX2, MSX2+, turbo R 의 게임과 프로그램을 키보드·마우스·게임패드로 즐깁니다.

![X86MSX 첫 화면 (C-BIOS)](docs/manual_img/boot.png)

- **내려받기:** [Releases](../../releases/latest)
- **사용설명서:** [docs/X86MSX_사용설명서.md](docs/X86MSX_사용설명서.md)
- **MSX 프로그램 사용설명서** (X86MV·X86MP3·X86FC2·X86MIDI·X86VIEW): [docs/X86프로그램_사용설명서.md](docs/X86프로그램_사용설명서.md)
- **기종·MIDI 음원 롬 이름 목록:** [docs/X86MSX_기종_MIDI_롬_목록.md](docs/X86MSX_기종_MIDI_롬_목록.md)

## 새 소식 — 1.0.7

- **들여다보기** (왼쪽 `Ctrl` + `F5`): 치트 찾기, 되감기, 스프라이트·타일·팔레트 보기, 메모리, 디버거, 장면 시간표. 켜지 않으면 MSX 속도는 전과 같습니다.
- **윈도우 키 + H** 의 설명이 지금 창 위에 작은 창으로 뜹니다.
- 고침: 상태 저장이 "너무 큼"으로 안 되던 것, MSX 가 멈춘 동안(MIDI 전면창·일시 정지) 메인 코어가 100 % 가 될 수 있던 것, 파일 고르기 빈 폴더의 잔상.
- 실제 PC 에서는 MIDI 전면창의 메인 코어 고침만 확인했습니다. 들여다보기는 가상 PC 에서만 확인했습니다.

<img src="docs/manual_img/inspect_cheat.png" width="760" alt="들여다보기 창">

## 새 소식 — 1.0.6

- **프린터 용지 창:** `LPRINT` 한 것이 엡손 FX-80 처럼 연속 용지에 실물 속도로 찍힙니다. PDF·PNG·TXT 로 저장합니다. (진짜 종이 프린터로 보내는 기능은 없습니다.)
- **윈도우 키 + H:** 지금 떠 있는 창이 무엇을 하는 곳이고 어떻게 쓰는지 알려 줍니다.
- 믹서의 **I-O** 줄: 카세트·디스크·하드·프린터 소리 (처음 값 무음)
- 실제 PC 에서 확인하지 않았습니다. 가상 PC 에서만 확인했습니다.

<img src="docs/manual_img/printer_window.png" width="760" alt="프린터 용지 창">

## 새 소식 — 1.0.5

- **MIDI 전면창**(`F9`)은 MIDI 단자가 없는 기종에서도 혼자 음원을 골라 `.mid` 파일을 연주합니다. MSX 프로그램의 MIDI 는 전처럼 단자가 있을 때만입니다.
- MIDI 고침: 음원을 켜는 중에 바꾸면 옛 기종이 켜지던 것, 파일 고르기에서 리셋하면 MSX 가 멈추던 것, MT-32 계열을 둘 꽂았을 때의 소리, 코어가 적은 PC 에서 설정이 지워지던 것 등.
- 타이틀과 시스템 보기의 책상 그림을 X86MSX 컴퓨터·모니터·드라이브로 바꿨습니다.
- 방 그림을 읽는 동안의 멈춤, 아주 큰 화면에서 타이틀이 안 뜨던 것, 도움말·설명서의 틀린 글을 고쳤습니다.
- 확인하지 못한 것: 실제 PC 에서 확인하지 않았습니다. 롬 음원이 필요한 고침과 아주 큰 화면은 가상 PC 에서도 확인하지 못했습니다.

## 새 소식 — 1.0.4

- 켜면 **타이틀 화면**이 먼저 나옵니다. 켜는 동안의 글은 화면에 나오지 않고 LOG 에만 남습니다.
- **입력 장치 창**: 조이스틱·마우스 그림이 눌린 단추를 보여 줍니다. 꽂지 않은 패드는 흐리게 보입니다.
- **MIDI 전면창**에서 **Home** 으로 음원을 고릅니다 (롬이 없는 음원은 흐림). 잠깐 쓰는 것이라 창을 닫거나 MSX 가 MIDI 를 내면 MSX 쪽 설정으로 돌아갑니다.
- **CM-64** 를 따로 고릅니다 (CM-32L + CM-32P). 전에 CM-32P 롬으로 CM-64 를 쓰던 분은 한 번 CM-64 를 골라 주세요.
- GS 롬 음원은 한 대만 꽂을 수 있습니다. 하나 더 꽂으면 GS SoundFont 로 꽂힙니다.
- MIDI 고침: 다른 음원을 읽는 동안에도 켜진 음원은 계속 소리 나고, MT-32 열기와 SC-8850·SC-8820 켜기는 다른 코어가 맡습니다.
- 확인하지 못한 것: MIDI 쪽 고침은 시험 코드와 가상 PC 로만 확인했습니다.

## 새 소식 — 1.0.3

- 시스템 보기의 **2 배치** 탭이 방 둘러보기가 됐습니다. **←→↑↓** 로 둘러보고 **Space** 로 처음 자리.
- 그림 파일 `Icons\Room3D\room.pan` (35 MB)이 필요합니다. `BOOTX64.EFI` 만 바꿀 때는 이 파일도 넣으세요.
- USB 이미지가 128 MB 로 커졌습니다.

## 새 소식 — 1.0.2

- **F12** 를 누를 때마다 믹서 → 세부 믹서 → 닫힘 으로 돕니다.
- 세부 믹서: 음량은 **↑↓**, 음원 탭은 **Tab**(다음)·**Shift+Tab**(뒤로).
- 가상 PC 에서 확인했고 실제 PC 에서는 확인하지 않았습니다.

## 새 소식 — 1.0.1

- `옵션 > 사운드` 메뉴에 **믹서…**(F12) 줄을 넣고 그 아래에 **세부 믹서…**를 두었습니다. 가상 PC 에서 확인했고 실제 PC 에서는 확인하지 않았습니다.

## 새 소식 — 1.0.0

첫 1.0 판입니다. 0.7.0 뒤에 새로 넣고 고친 내용입니다.

- **새로: 세부 믹서** — `옵션 > 사운드 > 세부 믹서…` (믹서 창의 단추로도 열림). 음원의 줄마다 파형·음이름·음량·계기를 보고, 끄거나 그 줄만 듣습니다.
  PSG·SCC·OPLL·OPL·OPM·SN76489·MoonSound·Makoto·FM Towns·MIDI. 지금 있는 음원만 나오고 줄 설정은 `x86msx.ini` 에 남습니다. MIDI 는 파형·계기가 없고 바깥 USB MIDI 기기에는 먹지 않습니다.
  (세부 믹서는 실제 PC 에서 확인하지 않았습니다.)
- **새로: HRA! Y8960 사운드 카트리지** — 카트리지 슬롯 창에서 `F3 > Sound > HRA! Y8960` (SSG 2개, OPLL-EX, OPL2+ADPCM, OPM, SCC, turbo R PCM).
  전용 BASIC 확장 롬(`y8960bas.rom`)은 들어 있지 않습니다. `Machines\Shared Roms\` 에 직접 넣으면 씁니다.
- **새로: 기종 "FPGA MSX turbo R"** — FS-A1GT + V9968 + Y8960 내장. 기종 폴더와 FS-A1GT 롬은 들어 있지 않습니다.
- **고침: turbo R PCM 의 음소거**를 PCM 에만 겁니다. 실물 회로는 카트리지 전체를 끄지만, BASIC 확장이 음소거를 풀지 않아 소리가 나지 않기 때문입니다.
- **확인한 것:** Y8960 카트리지 소리는 실제 PC 한 대에서 시험판(0.7.1)으로 확인했습니다. 1.0.0 제품판과 새 기종은 실제 PC 에서 확인하지 않았고, Y8960 용으로 만든 프로그램으로도 확인하지 않았습니다.

## 장점

- **켜면 바로 MSX:** 남는 PC 나 노트북이 MSX 전용기가 됩니다.
- **멈추지 않고, 끊기지 않게:** 소리 계산, USB·네트워크·저장 같은 느린 일을 CPU 의 다른 코어에 맡깁니다.
- **MSX 의 모든 세대:** MSX1 부터 turbo R 까지, ColecoVision·SG-1000·SVI. V9990, V9968 과 geo3d 3D.
- **풍부한 음원과 확장 장치:** FM-PAC, SCC, MSX-AUDIO, MoonSound, Makoto, HRA! Y8960, GFX9000, IDE, SCSI
- **PC 하드웨어를 넓게 지원:** 무선랜(인텔·리얼텍·퀄컴·미디어텍), 유선랜, 내장·HDMI·USB 소리, USB·PS/2 입력, 노트북 터치패드 ([지원 하드웨어 표](#지원-하드웨어) — 칩마다 확인 상태가 다릅니다)
- **폴더가 곧 하드 디스크:** USB 폴더에 파일을 넣으면 MSX 의 하드 디스크가 됩니다.
- **쓰기 편함:** 상태 저장, 화면·소리·영상 녹화, 게임 데이터베이스, 카세트 녹음기와 카트리지 슬롯 창, 눌린 단추가 보이는 입력 장치 창, 여러 언어

<img src="docs/manual_img/cart_slots.png" width="560" alt="카트리지 슬롯 창">

<img src="docs/manual_img/tape.png" width="560" alt="카세트 창">

## X86MSX 의 특징


### 1. 운영체제 없이, PC 가 곧 MSX
X86MSX 는 펌웨어(UEFI)에서 바로 시작합니다. 켜면 타이틀 화면이 나오고, 그동안 USB·드라이버·롬 준비를 마친 뒤 MSX 가 켜집니다.
그래서 무선랜·유선랜·소리·터치패드 드라이버를 직접 가지고 있고, 드라이버는 `DRV\` 의 블록 파일로 끼워 넣습니다.

### 2. MIDI 음원 장비가 안에
MT-32, CM-32L, CM-64, SC-55, SC-88, SC-8850, JV-1080, XV-3080 같은 음원을 안에서 직접 돌립니다. (음원 롬은 따로 준비)
무거운 음원을 읽고 켜는 일은 다른 코어가 맡고, 한 음원을 읽는 동안에도 이미 켜진 음원은 계속 소리 납니다.

### 3. 실제 장비처럼 만지는 음원 앞면
음원의 앞면이 화면에 나오고 LCD, 단추, 음량 손잡이가 움직입니다. USB 의 `.mid` 파일을 골라 바로 연주합니다. MIDI 단자가 없는 기종에서도 `F9` 로 열어 혼자 연주합니다.
**Home** 을 누르면 그 자리에서 다른 음원으로 바꿔 들어 볼 수 있습니다 (롬이 있는 음원만 고를 수 있고, 창을 닫으면 MSX 쪽 설정으로 돌아갑니다).

<img src="docs/manual_img/midi_front.png" width="760" alt="SC-55mkII 전면창">

<img src="docs/manual_img/midi_front_mt32.png" width="760" alt="MT-32 전면창">

### 4. X86 Multimedia 카트리지
저희가 새로 만든 카트리지입니다. **MSX 에서 MP4·MKV 영상과 MP3 를 틉니다.**
영상 해독과 소리 출력은 카트리지가 맡고, MSX 프로그램(X86MV·X86MP3)은 부르기만 합니다.
MSX 화면 위에 영상을 겹칠 수 있고, USB 의 파일을 도스 드라이브 없이 바로 읽습니다.

## 써 보기

1. 64비트 PC (UEFI), FAT32 USB 메모리, 키보드를 준비합니다.
2. 릴리스의 `full` zip 을 USB 맨 위에 풉니다.
3. PC 설정에서 Secure Boot 를 끄고 USB 로 부팅합니다.
4. MSX기종롬은 BLUEMSX의 롬을 복사하시면 됩니다.
5. 미디음원롬은 인터넷에서 쉽게 구하실수 있습니다.
   

처음에는 무료 BIOS(C-BIOS)로 켜집니다. 상용 BIOS·게임·음원 롬은 들어 있지 않습니다.

## 지원 하드웨어

드라이버가 없거나 켜지지 않는 장치는 **조용히 꺼 두고**, 까닭을 USB 의 `LOG\` 에 남깁니다.

✅ 동작함 · ⬜ 동작하나 테스트 안 함 · ❌ 펌웨어가 없음, 동작 안 함

| 종류 | 장치명 | 칩 종류 | PCI ID | 상태 |
|---|---|---|---|---|
| 무선랜 | Intel Wi-Fi 6E AX211 | AX211 | 8086:7AF0·7F70·51F0·54F0·7A70·51F1·7E40 | ✅ |
|  | Intel Wireless-AC 3165 | AC3165 | 8086:3165·3166 | ✅ |
|  | Intel Wireless-AC 7265D | AC7265 | 8086:095A·095B | ✅ |
|  | Intel Wi-Fi 6 AX200 | AX200 | 8086:2723 | ⬜ |
|  | Intel Wi-Fi 6 AX201 | AX201 | 8086:02F0·06F0·34F0·3DF0·4DF0·43F0·A0F0 | ⬜ |
|  | Intel Wi-Fi 6E AX210 | AX210 | 8086:2725 | ⬜ |
|  | Realtek RTL8822CE | RTL8822CE | 10EC:C822 | ✅ |
|  | Realtek RTL8821CE | RTL8821CE | 10EC:C821 | ✅ |
|  | Realtek RTL8822BE | RTL8822BE | 10EC:B822 | ⬜ |
|  | Realtek RTL8723DE | RTL8723DE | 10EC:D723 | ⬜ |
|  | Realtek RTL8852BE | RTL8852BE | 10EC:B852·B85B | ⬜ |
|  | Realtek RTL8851BE | RTL8851BE | 10EC:B851 | ⬜ |
|  | Realtek RTL8852AE | RTL8852AE | 10EC:8852·A85A | ⬜ |
|  | Realtek RTL8852BTE | RTL8852BTE | 10EC:B520 | ⬜ |
|  | Intel Wireless-AC 9260·9560 | AC9260 | 8086:2526·271B·271C·30DC·31DC·9DF0·A370 | ⬜ |
|  | Qualcomm Atheros QCA9377 | QCA9377 | 168C:0042 | ✅ |
|  | Qualcomm Atheros QCA6174 | QCA6174 | 168C:003E | ⬜ |
|  | MediaTek MT7921 | MT7921 | 14C3:7961·0608 | ⬜ |
|  | MediaTek MT7922 | MT7922 | 14C3:0616·7922 | ⬜ |
|  | MediaTek MT7902 | MT7902 | 14C3:7902 | ⬜ |
|  | Intel Dual Band Wireless-AC 8265·8260 | AC8265 | 8086:24F3·24F4·24F5·24F6·24FD | ⬜ |
|  | Qualcomm Atheros QCA9565 (AR9565) | ATH9K | 168C:0036 | ⬜ |
|  | MediaTek MT7610U USB 무선랜 동글 | MT7610U | USB 0E8D:7610·148F:7610·13B1:003E·7392:A711·B711·C711·148F:761A·760A·0B05:17D1·17DB·0DF6:0075·0079·2019:AB31·2001:3D02·0586:3425·07B8:7610·04BB:0951·057C:8502·293C:5702·20F4:806B·2357:0123·010B·0105·0E8D:7630·7650 | ✅ |
| 유선랜 | Realtek RTL8168/8111·RTL810x | RTL8168 | 10EC:8168·8136 | ✅ |
|  | Realtek RTL8125 | RTL8125 | 10EC:8125·3000 | ✅ |
|  | Intel e1000 (8254x) | E1000 | 8086:100E·100F | ⬜ |
|  | Intel e1000e (82574 등) | E1000E | 8086:10D3·10F6·150C | ⬜ |
|  | virtio-net (QEMU·KVM) | virtio | 1AF4:1000·1041 | ✅ |
| 소리 | HD Audio 내장 소리 (인텔·AMD) | Realtek ALC·Conexant 등 표준 코덱 | 분류 0403 | ✅ |
|  | HDMI 소리 | HD Audio 디지털 출력 | 분류 0403 | ✅ |
|  | LG gram·Galaxy Book 스피커 앰프 | Realtek ALC298 | 코덱 10EC:0298 | ✅ |
|  | USB 사운드카드 | USB Audio Class 1·2 (재생만) | USB 분류 01 | ✅ |
|  | virtio-snd (QEMU·KVM) | virtio | 1AF4:1059 | ✅ |
| 입력 | USB 키보드·마우스·게임패드 | USB HID | USB 분류 03 | ✅ |
|  | PS/2 키보드·마우스·터치패드 | i8042 | — | ✅ |
|  | 인텔 노트북 터치패드 | LPSS I2C HID | ACPI INT33C2·33C3·3432·3433·3442~3445 | ✅ |
|  | AMD 노트북 터치패드 | DesignWare I2C HID | ACPI AMDI0010~0015·0018·0019 | ⬜ |
| 기종 | LG gram | 소리 앰프·열·끄기 | SMBIOS LG Electronics | ⬜ |
|  | Lenovo V14 | 끄기 | SMBIOS LENOVO 82DQ* | ⬜ |
|  | Lenovo IdeaPad | 끄기 | SMBIOS LENOVO 80TV* | ⬜ |

PCI 장치가 아닌 것은 PCI ID 칸에 USB·ACPI·SMBIOS 번호를 적었습니다. 무선랜 펌웨어는 저장소에 없고, 릴리스 zip 의 `DRV\` 에 라이선스와 함께 들어 있습니다.

## 소스에서 만들기

이 저장소는 배포판(1.0.7)의 소스입니다. Rust 도구 모음은 `rust-toolchain.toml` 에 적혀 있습니다.

```
cargo build --release --target x86_64-unknown-uefi -p shell --offline
```

만들어진 `target/x86_64-unknown-uefi/release/x86msx-r.efi` 를 USB 의 `EFI/BOOT/BOOTX64.EFI` 로 복사합니다.

드라이버 블록 소스는 `drivers/<칩>_v1/` 에 있습니다 (정의는 각 폴더의 `block.psd1`). 블록 하나 만들기:
`powershell -File tools\build_drv.ps1 -Block RTL8822CE -Check` (나온 파일 `target_drv/x86_64-unknown-uefi/release/<블록>_v1.efi` = `.DRV`). 펌웨어 파일은 저장소에 없고 릴리스 zip 의 `DRV\` 에 있습니다.

## 라이선스

GNU GPL v3 이상 ([LICENSE](LICENSE)). 함께 쓴 코드의 출처는 [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) 에 있습니다.
