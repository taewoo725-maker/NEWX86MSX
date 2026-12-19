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

✅ 실제 PC 에서 됨 · ⬜ 만들었지만 실제 PC 확인 전 · ❌ 안 됨 (0.5.9 기준)

| 장치명 | 종류 | 칩 종류 | PCI ID | 상태 |
|---|---|---|---|---|
| Intel Wi-Fi 6E AX211 | 무선랜 | AX211 | 8086:7AF0·7F70·51F0·54F0·7A70·51F1·7E40 | ✅ |
| Intel Wireless-AC 3165 | 무선랜 | AC3165 | 8086:3165·3166 | ✅ |
| Intel Wireless-AC 7265D | 무선랜 | AC7265 | 8086:095A·095B | ✅ |
| Intel Wi-Fi 6 AX200 | 무선랜 | AX200 | 8086:2723 | ⬜ |
| Intel Wi-Fi 6 AX201 | 무선랜 | AX201 | 8086:02F0·06F0·34F0·3DF0·4DF0·43F0·A0F0 | ⬜ |
| Intel Wi-Fi 6E AX210 | 무선랜 | AX210 | 8086:2725 | ⬜ |
| Realtek RTL8822CE | 무선랜 | RTL8822CE | 10EC:C822 | ✅ |
| Realtek RTL8821CE | 무선랜 | RTL8821CE | 10EC:C821 | ✅ |
| Realtek RTL8822BE | 무선랜 | RTL8822BE | 10EC:B822 | ⬜ |
| Realtek RTL8723DE | 무선랜 | RTL8723DE | 10EC:D723 | ⬜ |
| Qualcomm Atheros QCA9377 | 무선랜 | QCA9377 | 168C:0042 | ✅ |
| Qualcomm Atheros QCA6174 | 무선랜 | QCA6174 | 168C:003E·0041 | ❌ 펌웨어 없음 |
| MediaTek MT7921 | 무선랜 | MT7921 | 14C3:7961·0608 | ⬜ |
| MediaTek MT7922 | 무선랜 | MT7922 | 14C3:0616·7922 | ⬜ |
| MediaTek MT7902 | 무선랜 | MT7902 | 14C3:7902 | ⬜ |
| Realtek RTL8168/8111·RTL810x | 유선랜 | RTL8168 | 10EC:8168·8136 | ✅ |
| Realtek RTL8125 | 유선랜 | RTL8125 | 10EC:8125·3000 | ✅ |
| Intel e1000 (8254x) | 유선랜 | E1000 | 8086:100E·100F | ⬜ |
| Intel e1000e (82574 등) | 유선랜 | E1000E | 8086:10D3·10F6·150C | ⬜ |
| virtio-net (QEMU·KVM) | 유선랜 | virtio | 1AF4:1000·1041 | ✅ |
| HD Audio 내장 소리 (인텔·AMD) | 소리 | Realtek ALC·Conexant 등 표준 코덱 | 분류 0403 | ✅ |
| HDMI 소리 | 소리 | HD Audio 디지털 출력 | 분류 0403 | ✅ |
| LG gram·Galaxy Book 스피커 앰프 | 소리 | Realtek ALC298 | 코덱 10EC:0298 | ✅ |
| USB 사운드카드 | 소리 | USB Audio Class 1·2 (재생만) | USB 분류 01 | ✅ |
| virtio-snd (QEMU·KVM) | 소리 | virtio | 1AF4:1059 | ✅ |
| USB 키보드·마우스·게임패드 | 입력 | USB HID | USB 분류 03 | ✅ |
| PS/2 키보드·마우스·터치패드 | 입력 | i8042 | — | ✅ |
| 인텔 노트북 터치패드 | 입력 | LPSS I2C HID | ACPI INT33C2·33C3·3432·3433·3442~3445 | ✅ |
| AMD 노트북 터치패드 | 입력 | DesignWare I2C HID | ACPI AMDI0010~0015·0018·0019 | ⬜ |
| LG gram | 기종 | 소리 앰프·열·끄기 | SMBIOS LG Electronics | ⬜ |
| Lenovo V14 | 기종 | 끄기 | SMBIOS LENOVO 82DQ* | ⬜ |
| Lenovo IdeaPad | 기종 | 끄기 | SMBIOS LENOVO 80TV* | ⬜ |

PCI 장치가 아닌 것은 PCI ID 칸에 USB·ACPI·SMBIOS 번호를 적었습니다. 무선랜 펌웨어는 저장소에 없고, 릴리스 zip 의 `DRV\` 에 라이선스와 함께 들어 있습니다.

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
