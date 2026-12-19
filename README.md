# X86MSX (NEWX86MSX)

USB 메모리로 PC 를 켜면 바로 MSX 화면이 나오는 UEFI MSX 에뮬레이터입니다. MSX, MSX2, MSX2+, turbo R 과 여러 확장 음원·MIDI 음원을 지원합니다.

![SC-55mkII 앞면](docs/manual_img/midi_front.png)

- **내려받기:** [Releases](../../releases/latest)
- **사용설명서:** [docs/X86MSX_사용설명서.md](docs/X86MSX_사용설명서.md)
- **기종·MIDI 음원 롬 이름 목록:** [docs/X86MSX_기종_MIDI_롬_목록.md](docs/X86MSX_기종_MIDI_롬_목록.md)

## 써 보기

1. 64비트 PC (UEFI), FAT32 USB 메모리, 키보드를 준비합니다.
2. 릴리스의 `full` zip 을 USB 맨 위에 풉니다.
3. PC 설정에서 Secure Boot 를 끄고 USB 로 부팅합니다.
4. MSX기종롬은 BLUEMSX의 롬을 복사하시면 됩니다.
5. 미디음원롬은 인터넷에서 쉽게 구하실수 있습니다.
   

처음에는 무료 BIOS(C-BIOS)로 켜집니다. 상용 BIOS·게임·음원 롬은 들어 있지 않습니다.

## 지원 하드웨어

드라이버가 없거나 켜지지 않는 장치는 **조용히 꺼 두고**, 까닭을 USB 의 `LOG\` 에 남깁니다.

✅ 실제 PC 에서 확인 · ⬜ 만들었지만 실기 전 (0.5.9 기준)

### 무선랜

| 회사 | 칩 | PCI ID | 상태 |
|---|---|---|---|
| Intel | Wi-Fi 6E AX211 | 8086:7AF0·7F70·51F0·54F0·7A70·51F1·7E40 | ✅ |
| Intel | Wireless-AC 3165 / 7265D | 8086:3165·3166·095A·095B | ✅ |
| Intel | Wi-Fi 6 AX200 | 8086:2723 | ⬜ |
| Intel | Wi-Fi 6 AX201 | 8086:02F0·06F0·34F0·3DF0·4DF0·43F0·A0F0 | ⬜ |
| Intel | Wi-Fi 6E AX210 | 8086:2725 | ⬜ |
| Realtek | RTL8822CE | 10EC:C822 | ✅ |
| Realtek | RTL8821CE | 10EC:C821 | ✅ |
| Realtek | RTL8822BE | 10EC:B822 | ⬜ |
| Realtek | RTL8723DE | 10EC:D723 | ⬜ |
| Qualcomm Atheros | QCA9377 / QCA6174 (ath10k) | 168C:0042·003E·0040·0041·0046 | ✅ |
| MediaTek | MT7921 | 14C3:7961·0608 | ⬜ |
| MediaTek | MT7922 | 14C3:0616·7922 | ⬜ |
| MediaTek | MT7902 | 14C3:7902 | ⬜ |

무선랜 펌웨어 파일은 저장소에 없고, 릴리스 zip 의 `DRV\WIFI\<칩>\` 블록 폴더에 라이선스와 함께 들어 있습니다.

### 장치 드라이버 블록 (0.5.9)

무선랜·소리·터치패드·유선랜·기종 특수 처리 드라이버를 USB 의 `DRV\<종류>\<이름>\` 폴더(블록)로도 넣었습니다. 블록 더하기 = 폴더 복사, 빼기 = 폴더 지우기.
블록이 켜지지 않거나 30 초 안에 끝나지 않으면 **같은 부팅 안에서 X86MSX 안의 붙박이 드라이버**로 돌아갑니다 (위·아래 표의 ✅ 는 붙박이 길 기준).
블록 길을 실제 PC 에서 확인한 것은 RTL8822CE(보호 지문 걸림)와 USBAUDIO 뿐입니다.

✅ 블록으로 실제 PC 에서 확인 · ⬜ 블록은 실기 전 (붙박이 길은 위 표대로)

| 종류 | 폴더 | 칩 | ID | 상태 |
|---|---|---|---|---|
| 무선랜 | `DRV\WIFI\RTL8822CE\` | Realtek RTL8822CE (보호 블록) | 10EC:C822 | ✅ |
| 무선랜 | `DRV\WIFI\RTL8821CE\` | Realtek RTL8821CE | 10EC:C821 | ⬜ |
| 무선랜 | `DRV\WIFI\RTL8822BE\` | Realtek RTL8822BE | 10EC:B822 | ⬜ |
| 무선랜 | `DRV\WIFI\RTL8723DE\` | Realtek RTL8723DE | 10EC:D723 | ⬜ |
| 무선랜 | `DRV\WIFI\AX200\` | Intel Wi-Fi 6 AX200 | 8086:2723 | ⬜ |
| 무선랜 | `DRV\WIFI\AX201\` | Intel Wi-Fi 6 AX201 | 8086:02F0·06F0·34F0·3DF0·4DF0·43F0·A0F0 | ⬜ |
| 무선랜 | `DRV\WIFI\AX210\` | Intel Wi-Fi 6E AX210 | 8086:2725 | ⬜ |
| 무선랜 | `DRV\WIFI\AX211\` | Intel Wi-Fi 6E AX211 | 8086:7AF0·7F70·51F0·54F0·7A70·51F1·7E40 | ⬜ |
| 무선랜 | `DRV\WIFI\AC3165\` | Intel Wireless-AC 3165 | 8086:3165·3166 | ⬜ |
| 무선랜 | `DRV\WIFI\AC7265\` | Intel Wireless-AC 7265D | 8086:095A·095B | ⬜ |
| 무선랜 | `DRV\WIFI\MT7902\` | MediaTek MT7902 | 14C3:7902 | ⬜ |
| 무선랜 | `DRV\WIFI\MT7921\` | MediaTek MT7921 | 14C3:7961·0608 | ⬜ |
| 무선랜 | `DRV\WIFI\MT7922\` | MediaTek MT7922 | 14C3:0616·7922 | ⬜ |
| 무선랜 | `DRV\WIFI\QCA9377\` | Qualcomm Atheros QCA9377 | 168C:0042 | ⬜ |
| 무선랜 | `DRV\WIFI\QCA6174\` | Qualcomm Atheros QCA6174 — 꾸러미에 맞는 펌웨어가 없어 켜지지 않음 | 168C:003E·0041 | ⬜ |
| 소리 | `DRV\SOUND\ALC298\` | Realtek ALC298 스피커 앰프 (LG gram·Galaxy Book) | 10EC:0298 | ⬜ |
| 소리 | `DRV\SOUND\USBAUDIO\` | USB Audio Class 1·2 재생 (AB13X/ESSAGER 소리 확인, 마이크 입력은 없음) | USB 분류 01/02 | ✅ |
| 터치패드 | `DRV\TOUCH\I2CHID_AMD\` | AMD I2C HID 터치패드 | ACPI AMDI0010~0015·0018·0019 | ⬜ |
| 터치패드 | `DRV\TOUCH\I2CHID_INTEL\` | 인텔 LPSS I2C HID 터치패드 | ACPI INT33C2·33C3·3432·3433·3442~3445 | ⬜ |
| 유선랜 | `DRV\LAN\RTL8168\` | Realtek RTL8168/8111·RTL810x | 10EC:8168·8136 | ⬜ |
| 유선랜 | `DRV\LAN\RTL8125\` | Realtek RTL8125 | 10EC:8125·3000 | ⬜ |
| 유선랜 | `DRV\LAN\E1000\` | Intel e1000 (8254x) | 8086:100E·100F | ⬜ |
| 유선랜 | `DRV\LAN\E1000E\` | Intel e1000e (82574 등) | 8086:10D3·10F6·150C | ⬜ |
| 기종 | `DRV\BOARD\LG_GRAM\` | LG gram (소리 앰프·열·끄기) | SMBIOS LG Electronics, 하위 1854 | ⬜ |
| 기종 | `DRV\BOARD\LENOVO_V14\` | Lenovo V14 | SMBIOS LENOVO 82DQ* | ⬜ |
| 기종 | `DRV\BOARD\LENOVO_IDEAPAD\` | Lenovo IdeaPad | SMBIOS LENOVO 80TV* | ⬜ |

`DRV\INPUT\` 은 아직 블록 없이 안내 글만 있습니다 (USB 키보드·마우스는 붙박이 드라이버).

### 유선랜

| 회사 | 칩 | 상태 |
|---|---|---|
| Realtek | RTL8168/8111 계열, RTL810x, RTL8125 | ✅ |
| Intel | e1000 (8254x), e1000e (82574) | ⬜ |
| virtio | virtio-net (QEMU·KVM) | ✅ |

### 소리

| 종류 | 내용 | 상태 |
|---|---|---|
| HD Audio | 인텔·AMD 칩셋 내장 소리, Realtek ALC·Conexant 등 표준 코덱 | ✅ |
| 스피커 앰프 | Realtek ALC298 + 앰프 — LG gram 16Z90R·16Z90R-A·17ZD90R·16Z90TR·Style 14·16Z90S, 삼성 Galaxy Book2 Pro(360)·Book3 Pro(360)·Book3 Ultra | ✅ |
| HDMI | HD Audio 디지털 출력 | ✅ |
| USB 오디오 | USB Audio Class 1·2 (출력 목록·켠 채로 바꾸기) | ✅ |
| virtio-snd | QEMU·KVM | ✅ |

### 입력 장치

| 종류 | 내용 | 상태 |
|---|---|---|
| USB | 키보드·마우스·게임패드 (핫플러그) | ✅ |
| PS/2 | 키보드, 마우스·터치패드 (휠 포함) | ✅ |
| I2C 터치패드 (AMD) | DesignWare I2C, HID over I2C | ⬜ |
| I2C 터치패드 (Intel) | LPSS I2C (6세대 이후), HID over I2C — ELAN 등 | ✅ |
| UEFI 포인터 | 위가 모두 없을 때 펌웨어 마우스 | ✅ |

## 소스에서 만들기

이 저장소는 배포판(0.5.9)의 소스입니다. Rust 도구 모음은 `rust-toolchain.toml` 에 적혀 있습니다.

```
cargo build --release --target x86_64-unknown-uefi -p shell --offline
```

만들어진 `target/x86_64-unknown-uefi/release/x86msx-r.efi` 를 USB 의 `EFI/BOOT/BOOTX64.EFI` 로 복사합니다.

드라이버 블록 소스는 `drivers/<칩>_v1/` 에 있습니다 (정의는 각 폴더의 `block.psd1`). 블록 하나 만들기:
`powershell -File tools\build_drv.ps1 -Block RTL8822CE -Check` (나온 파일 `target_drv/x86_64-unknown-uefi/release/<블록>_v1.efi` = `.DRV`). 펌웨어 파일은 저장소에 없고 릴리스 zip 의 `DRV\` 에 있습니다.

## 라이선스

GNU GPL v3 이상 ([LICENSE](LICENSE)). 함께 쓴 코드의 출처는 [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) 에 있습니다.
