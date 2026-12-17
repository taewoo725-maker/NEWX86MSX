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

## 소스에서 만들기

이 저장소는 배포판(0.5.6)의 소스입니다. Rust 도구 모음은 `rust-toolchain.toml` 에 적혀 있습니다.

```
cargo build --release --target x86_64-unknown-uefi -p shell --offline
```

만들어진 `target/x86_64-unknown-uefi/release/x86msx-r.efi` 를 USB 의 `EFI/BOOT/BOOTX64.EFI` 로 복사합니다.

## 라이선스

GNU GPL v3 이상 ([LICENSE](LICENSE)). 함께 쓴 코드의 출처는 [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) 에 있습니다.
