# MSX 기종과 MIDI 음원의 롬 이름 목록 (X86MSX 0.5.5)

롬 파일은 들어 있지 않고 **이름만** 적은 목록입니다. 2026-12-17.

## 1. MIDI 음원

폴더는 `MidiSound\<폴더>\` 입니다. 한 칸에 이름이 여럿이면 **그 가운데 하나**만 있으면 됩니다. 쉼표로 나눈 칸은 **모두** 있어야 합니다.

| 음원 | 폴더 | 필요한 롬 | 덧붙임 |
|---|---|---|---|
| MT-32 | `MT32` | `MT32_CONTROL.ROM` / `MT32_CONTROL.1987-10-07.v1.07.ROM` / `mt32_ctrl_1_07.rom` / `mt32_ctrl_2_07.rom` / `mt32_ctrl_1_06.rom` / `mt32_ctrl_1_05.rom`, `MT32_PCM.ROM` | 새 LA 보드로 내려면 리버브 롬: 옛 MT-32 `MT32_REVERB_OLD.ROM`, 새 MT-32 `MT32_REVERB.ROM` (32 KiB, 없으면 전 방식) |
| CM-32L | `MT32` | `CM32L_CONTROL.ROM` / `CM32L_CONTROL.1989-12-05.v1.02.ROM` / `cm32l_ctrl_1_02.rom` / `cm32l_ctrl_1_00.rom`, `CM32L_PCM.ROM` | 리버브 롬 `MT32_REVERB.ROM` |
| CM-64 (위의 MT-32/CM 에 CM-32P 를 더함) | `MT32` | `cm-32_p__1.0.0.am27c512.7d.ic9`, `cm32p_wave0.bin`, `cm32p_wave1.bin`, `cm32p_wave2.bin` |  |
| SC-55mkII | `SC55` | `rom1.bin`, `rom2.bin`, `waverom1.bin`, `waverom2.bin`, `rom_sm.bin` |  |
| SC-55 (원판) | `SC55` | `sc55_rom1.bin`, `sc55_rom2.bin`, `sc55_waverom1.bin`, `sc55_waverom2.bin`, `sc55_waverom3.bin` |  |
| SC-155 | `SC155` | `sc155_internal.bin`, `sc155_program_1.00-rev1.bin` | 웨이브는 `SC55\` 의 `sc55_waverom1~3.bin` (또는 `sc55_wave0~2.bin`) |
| SC-55ST | `SC55ST` | `sc55st_program_1.00.bin` | 그 밖은 SC-55mkII 것 (`SC55MK2\sc55mk2_internal·wave0·wave1.bin` 또는 `SC55\rom1·waverom1·waverom2.bin`, `rom_sm.bin`) |
| SC-B55 | `SCB55` | `scb55_internal.bin`, `scb55_program.bin` | 웨이브는 SC-55mkII 것 |
| SCC-1A | `SCC1A` | `scc1a_internal.bin`, `scc1a_program_1.30.bin`, `scc1a_wave0.bin`, `scc1a_wave1.bin`, `scc1a_wave2.bin` |  |
| SC-88 | `SC88` | `sc88_control_1.01.bin` / `sc88_control.bin` / `ControlROMSC88.bin`, `sc88_wave0.bin` / `PCM_IC_325.bin`, `sc88_wave1.bin` / `PCM_IC_326.bin`, `sc88_wave2.bin` / `PCM_IC_327.bin`, `sc88_wave3.bin` / `PCM_IC_328.bin` | SC-88 펌웨어가 없으면 SC-88VL(`sc88vl_control_1.04.bin`)을 씀 |
| XP-GS | `XPGS` | `xpgs_control.bin`, `xpgs_wave4.bin` | 앞 웨이브 4개는 `SC88\` 것 |
| SC-88Pro | `SC88PRO` | `sc88pro_control_1.02.bin` / `sc88pro_control.bin` / `sc88pro_valid.bin`, `sc88pro_wave0.bin`, `sc88pro_wave1.bin`, `sc88pro_wave2.bin` |  |
| VE-GS Pro | `VEGSPRO` | `vegspro_control.bin` | 웨이브는 `SC88PRO\` 것 |
| SK-88Pro | `SK88PRO` | `sk88pro_program_1.01.bin` / `sk88pro_program.bin` | `SC88PRO\` 한 벌도 필요 |
| SC-880 | `SC880` | `sc880_control_1.04.bin` / `sc880_control.bin` | 웨이브는 `SC88PRO\` 것 |
| SC-8820 | `SC8820` | `sc8820_internal.bin` / `8820CPU.bin`, `sc8820_program_2000-11-28.bin` / `sc8820_program.bin` / `8820.bin`, `sc8820_wave0.bin`, `sc8820_wave1.bin` |  |
| SC-8850 | `SC8850` | `sc8850_internal.bin` / `8850CPU.bin`, `sc8850_data.bin` / `8850Flash.bin`, `sc8850_wave_unscrambled.bin` / `SC8850WaveROMUnscrambled.bin`, `sc8850_program.bin` / `8850.bin` |  |
| JV-1080 | `JV1080` | `jv1080_internal.bin` / `jv1080_cpu.bin`, `jv1080_program.bin`, `jv1080_wave0.bin`, `jv1080_wave1.bin`, `jv1080_wave2.bin`, `jv1080_wave3.bin` |  |
| XV-3080 | `XV3080` | `xv3080_internal.bin` / `xv3080_cpu.bin`, `xv3080_program_1.11.bin` / `xv3080_program.bin`, `xv3080_wave.bin` |  |
| MV-30 | `MV30` | `mv30_boot_1.03.bin` / `mv30_boot.bin`, `mv30_system_1.091.img` / `mv30_system_1.08.img` / `mv30_system.img`, `mv30_wave_d.bin`, `mv30_wave_e.bin`, `mv30_wave_f.bin` | `mv30_lcd_font.bin`(없어도 됨), 웨이브 A~C 는 `cm32p_wave0~2.bin` (`MV30\` 또는 `MT32\`) |

**GM 음원(SoundFont):** `MidiSound\SoundFont\` 의 `.sf2` 파일. 꾸러미에 함께 드리는 것은 `TimGM6mb.sf2` 입니다. 개인판에 있는 것: `ColomboMT32.sf2`, `DSoundFontV4.sf2`, `MT-32-32K-v1-r65-Full-Hedsound.sf2`, `MT32.sf2`, `Phoenix_MT-32.sf2`, `SGM-v2.01-NicePianosGuitarsBass-V1.2.sf2`, `TimGM6mb.sf2`, `Timbres Of Heaven GM_GS_XG_SFX V 3.4 Final.sf2`

## 2. MSX 기종

모두 439 기종입니다. 폴더는 `Machines\<기종 이름>\` 이고, `Shared Roms/…` 로 적은 것은 `Machines\Shared Roms\` 에 둡니다.

**기종 롬은 blueMSX 의 롬을 쓰면 됩니다.** blueMSX 를 설치하면 나오는 `Machines\` 폴더의 기종 폴더와 `Shared Roms` 를 `Machines\` 에 복사하세요 (이미 있는 파일은 덮지 않기). `※` 가 붙은 빠진 롬도 여기서 찾으면 됩니다.

**개인판(0.5.5)에 없는 롬:** 기종 13개가 적어 둔 롬 파일 34곳이 개인판의 그 자리에 없습니다. 아래 표에서 `※` 를 붙인 것입니다.

| 종류 | 기종 수 |
|---|---|
| MSX | 198 |
| MSX2 | 148 |
| MSX2+ | 55 |
| MSX turbo R | 17 |
| ColecoVision | 9 |
| SEGA (SG-1000 등) | 7 |
| Spectravideo (SVI) | 5 |

### MSX (198)

| 기종 폴더 | 롬 파일 |
|---|---|
| C-BIOS | `MSX - C-BIOS/cbios_main_msx1.rom`, `MSX - C-BIOS/cbios_logo_msx1.rom` |
| Forte II Games - Pesadelo | `pesadelo.rom` |
| MSX | `Shared Roms/MSX.rom`, `Shared Roms/PHILIPSDISK.rom` |
| MSX - Al Alamiah AX-100 | `AX100BIOS.ROM`, `AX100ARAB.ROM`, `AX100FM.ROM` |
| MSX - Al Alamiah AX-150 | `AX150BIOS.rom`, `AX150ARAB.ROM` |
| MSX - Al Alamiah AX-170 | `AX170BIOS.rom`, `AX170ARAB.ROM` |
| MSX - Al Alamiah AX-200 | `AX200BIOS.ROM`, `AX200ARAB.ROM`, `AX200FM.ROM` |
| MSX - Arabic | `MSXAR.rom`, `ARAB1.ROM`, `NATIONALDISK.rom` |
| MSX - Brazilian | `MSXBR.rom`, `MICROSOLDISK.rom` |
| MSX - C-BIOS | `cbios_main_msx1.rom`, `cbios_logo_msx1.rom` |
| MSX - C-BIOS - BR | `cbios_main_msx1_br.rom`, `cbios_logo_msx1.rom` |
| MSX - C-BIOS - EU | `cbios_main_msx1_eu.rom`, `cbios_logo_msx1.rom` |
| MSX - C-BIOS - JP | `cbios_main_msx1_jp.rom`, `cbios_logo_msx1.rom` |
| MSX - Canon V-10 | `v10bios.rom` |
| MSX - Canon V-20 | `v20bios.rom` |
| MSX - Canon V-20E | `v20ebios.rom` |
| MSX - Canon V-20F | `v20fbios.rom` |
| MSX - Canon V-20G | `v20gbios.rom` |
| MSX - Canon V-20S | `v20sbios.rom` |
| MSX - Canon V-8 | `v8bios.rom` |
| MSX - Casio MX-10 | `mx10bios.rom` |
| MSX - Casio MX-101 | `mx101bios.rom` |
| MSX - Casio MX-15 | `mx15bios.rom` |
| MSX - Casio PV-16 | `pv16bios.rom` |
| MSX - Casio PV-7 | `pv7bios.rom` |
| MSX - Casio PV-7 + KB-7 | `pv7bios.rom` |
| MSX - Daewoo CPC-88 | `88bios.rom`, `88han.rom` |
| MSX - Daewoo DPC-100 | `100bios.rom`, `100han.rom` |
| MSX - Daewoo DPC-180 | `180bios.rom`, `180han.rom` |
| MSX - Daewoo DPC-200 | `200bios.rom`, `200han.rom` |
| MSX - Daewoo DPC-200E | `dpc200ebios.rom` |
| MSX - Daewoo Zemmix CPC-50A | `50abios.rom` |
| MSX - Daewoo Zemmix CPC-50B | `50bbios.rom` |
| MSX - Daewoo Zemmix CPC-51 | `51bios.rom` |
| MSX - Danish | `MSXDK.rom`, `PHILIPSDISK.rom` |
| MSX - Dragon MSX-64 | `msx64bios.rom` |
| MSX - Estonian | `MSXR2.rom`, `NATIONALDISK.rom` |
| MSX - European | `MSX.rom`, `PHILIPSDISK.rom` |
| MSX - Fenner DPC-200 | `dpc200bios.rom` |
| MSX - Fenner FPC-500 | `fpc500bios.rom` |
| MSX - Fenner SPC-800 | `spc800bios.rom` |
| MSX - Frael Bruc 100-1 | `bruc100-1bios.rom` |
| MSX - Frael Bruc 100-2 | `bruc100-2bios.rom` |
| MSX - French | `Shared Roms/MSXFR.rom`, `Shared Roms/PHILIPSDISK.rom` |
| MSX - Fujitsu FM-X | `fmxbios.rom` |
| MSX - German | `MSXG.rom`, `PHILIPSDISK.rom` |
| MSX - Goldstar FC-200 | `fc200bios.rom` |
| MSX - Goldstar FC-80U | `fc80ubios.rom`, `fc80uhan.rom` |
| MSX - Goldstar GFC-1080 | `gfc1080bios.rom`, `gfc1080han.rom`, `gfc1080pasocalc.rom` |
| MSX - Goldstar GFC-1080A | `gfc1080abios.rom`, `gfc1080ahan.rom` |
| MSX - Gradiente Expert 1.0 | `EXPBIOS10.rom` |
| MSX - Gradiente Expert 1.1 | `EXPBIOS11.rom` |
| MSX - Gradiente Expert 1.3 | `EXPBIOS13.rom` |
| MSX - Gradiente Expert DDPlus | `eddpbios.rom`, `eddpdisk.rom` |
| MSX - Gradiente Expert GPC-11 | `EXPBIOS11.rom` |
| MSX - Gradiente Expert GPC-13 | `EXPBIOS13.rom` |
| MSX - Gradiente Expert Plus | `exppbios.rom`, `exppdemo.rom` |
| MSX - Gradiente Expert XP-800 | `EXPBIOS10.rom` |
| MSX - Hitachi MB-H1 | `mbh1bios.rom`, `mbh1firm.rom` |
| MSX - Hitachi MB-H1E | `mbh1ebios.rom` |
| MSX - Hitachi MB-H2 | `mbh2bios.rom`, `mbh2firm.rom` |
| MSX - Hitachi MB-H25 | `mbh25bios.rom` |
| MSX - Hitachi MB-H50 | `mbh50bios.rom` |
| MSX - Japanese | `MSXJ.rom`, `PANASONICDISK.rom` |
| MSX - JVC HC-7GB | `hc7gbbios.rom` |
| MSX - Korean | `MSXKR.rom`, `MSXHAN.rom`, `NATIONALDISK.rom` |
| MSX - Mitsubishi ML-F110 | `mlf110bios.rom` |
| MSX - Mitsubishi ML-F120 | `mlf120bios.rom`, `mlf120firm.rom` |
| MSX - Mitsubishi ML-F120 (m) | `mlf120bios.rom`, `mlf120firm.rom` |
| MSX - Mitsubishi ML-F48 | `mlf48bios.rom` |
| MSX - Mitsubishi ML-F80 | `mlf80bios.rom` |
| MSX - Mitsubishi ML-F80F | `mlf80fbios.rom` |
| MSX - Mitsubishi ML-FX1 | `mlfx1bios.rom` |
| MSX - Mitsubishi ML-FX2 | `mlfx2bios.rom`, `mlfx2firm.rom` |
| MSX - National CF-1200 | `1200bios.rom` |
| MSX - National CF-2000 | `2000bios.rom` |
| MSX - National CF-2700 | `2700bios.rom` |
| MSX - National CF-2700 (a) | `2700abios.rom` |
| MSX - National CF-3000 | `3000bios.rom` |
| MSX - National CF-3300 | `3300bios.rom`, `3300disk.rom` |
| MSX - National FS-1300 | `1300bios.rom` |
| MSX - National FS-4000 | `4000kfn.rom`, `4000bios.rom`, `4000word.rom`, `4000kdr.rom` |
| MSX - National FS-4000 (a) | `4000kfn.rom`, `4000bios.rom`, `4000wora.rom`, `4000kdra.rom` |
| MSX - Olympia PHC-2 | `phc2bios.rom` |
| MSX - Olympia PHC-28 | `phc28bios.rom` |
| MSX - Panasonic CF-2700 | `2700ebios.rom` |
| MSX - Panasonic CF-2700G | `2700gbios.rom` |
| MSX - Perfect MSX-1 | `perfect1bios.rom`, `perfect1arab.rom` |
| MSX - Philips NMS-801 | `801bios.rom` |
| MSX - Philips VG-8000 | `8000biosp.rom` |
| MSX - Philips VG-8010 | `8010biosp.rom` |
| MSX - Philips VG-8010F | `8010fbiosp.rom` |
| MSX - Philips VG-8020-00 | `8020-00bios.rom` |
| MSX - Philips VG-8020-20 | `8020-20bios.rom` |
| MSX - Philips VG-8020F | `8020fbios.rom` |
| MSX - Pioneer PX-7 | `px7bios.rom`, `px7pbasic.rom` |
| MSX - Pioneer PX-7UK | `px7ukbios.rom`, `px7ukpbasic.rom` |
| MSX - Pioneer PX-V60 | `pxv60bios.rom`, `pxv60pbasic.rom` |
| MSX - Polish | `MSXPL.rom`, `PHILIPSDISK.rom` |
| MSX - Russian | `MSXR.rom`, `NATIONALDISK.rom` |
| MSX - Samsung SPC-800 | `800bios.rom`, `800han.rom` |
| MSX - Sanyo MPC-10 | `mpc10bios.rom`, `mlp001.rom` |
| MSX - Sanyo MPC-100 | `mpc100bios.rom`, `mlp100.rom` |
| MSX - Sanyo MPC-200 | `mpc200bios.rom` |
| MSX - Sanyo MPC-5 | `mpc5bios.rom` |
| MSX - Sanyo MPC-6 | `mpc6bios.rom` |
| MSX - Sanyo MPC-64 | `mpc64bios.rom` |
| MSX - Sanyo PHC-28L | `28lbios.rom` |
| MSX - Sanyo PHC-28P | `28pbios.rom` |
| MSX - Sanyo PHC-28S | `28sbios.rom` |
| MSX - Sanyo Wavy MPC-10 | `mpc10bios.rom` |
| MSX - Sharp Epcom HotBit 1.1 | `MSX - Sharp Epcom Hotbit 1.1/hotbit11.rom` |
| MSX - Sharp Epcom HotBit 1.2 | `MSX - Sharp Epcom Hotbit 1.2/hotbit12.rom` |
| MSX - Sharp Epcom HotBit 1.3b | `MSX - Sharp Epcom Hotbit 1.3b/hotbit13b.rom` |
| MSX - Sharp Epcom HotBit 1.3p | `MSX - Sharp Epcom Hotbit 1.3p/hotbit13p.rom` |
| MSX - Sharp HB-8000-11 | `hotbit11.rom` |
| MSX - Sharp HB-8000-12 | `hotbit12.rom` |
| MSX - Sharp HB-8000-13b | `hotbit13b.rom` |
| MSX - Sharp HB-8000-13p | `hotbit13p.rom` |
| MSX - Sharp HB-8000-14 | `hotbit14.rom` |
| MSX - Sincorp SBX | `sbxbios.rom` |
| MSX - Sony HB-10 | `10bios.rom` |
| MSX - Sony HB-101 | `101bios.rom`, `101note.rom` |
| MSX - Sony HB-101P | `101pbios.rom`, `101pnote.rom` |
| MSX - Sony HB-10P | `10pbios.rom` |
| MSX - Sony HB-201 | `201bios.rom`, `201note.rom` |
| MSX - Sony HB-201P | `201pbios.rom`, `201pnote.rom` |
| MSX - Sony HB-20P | `20pbios.rom` |
| MSX - Sony HB-501P | `501pbios.rom` |
| MSX - Sony HB-55 Version 1 | `55-1bios.rom`, `55-1note.rom` |
| MSX - Sony HB-55D | `55dbios.rom`※, `55dnote.rom`※ |
| MSX - Sony HB-55P | `55pbios.rom`, `55pnote.rom` |
| MSX - Sony HB-701 | `701bios.rom` |
| MSX - Sony HB-701FD | `701fdbios.rom`, `701fddisk.rom` |
| MSX - Sony HB-75D | `75dbios.rom`, `75dnote.rom` |
| MSX - Sony HB-75P | `75pbios.rom`, `75pnote.rom` |
| MSX - Spanish | `MSXSP.rom`, `PHILIPSDISK.rom` |
| MSX - Spectravideo SVI-728 | `728bios.rom`, `707disk.ROM` |
| MSX - Spectravideo SVI-728 Arabic | `728bios.rom`, `728arab.rom`, `707disk.ROM` |
| MSX - Spectravideo SVI-728 Danish | `728dkbios.rom`, `707disk.ROM` |
| MSX - Spectravideo SVI-728 Spanish | `728spbios.rom`, `707disk.ROM` |
| MSX - Spectravideo SVI-728 Swedish | `728sebios.rom`, `707disk.ROM` |
| MSX - Spectravideo SVI-738 | `738bios.rom`, `738232c.ROM`, `738disk.ROM` |
| MSX - Spectravideo SVI-738 Arabic | `738bios.rom`, `738arab.rom`, `738232c.ROM`, `738disk.ROM` |
| MSX - Spectravideo SVI-738 Danish | `738dkbios.rom`, `738dk232c.rom`, `738dkdisk.rom` |
| MSX - Spectravideo SVI-738 Henrik Gilvad | `738bios.rom`, `738232c.rom`, `738hgdisk.rom` |
| MSX - Spectravideo SVI-738 Polish | `738pbios.rom`, `738p232c.rom`, `738pdisk.rom` |
| MSX - Spectravideo SVI-738 Spanish | `738spbios.rom`, `738sp232c.rom`, `738spdisk.rom` |
| MSX - Spectravideo SVI-738 Swedish | `738sebios.rom`, `738se232c.rom`, `738sedisk.rom` |
| MSX - Spectravideo SVI-838 | `838bios.rom`, `838disk.rom` |
| MSX - Swedish | `MSXSE.rom`, `PHILIPSDISK.rom` |
| MSX - Talent DPC-200 | `dpc200bios.rom` |
| MSX - Talent DPC-200A | `dpc200abios.rom` |
| MSX - Toshiba HX-10 | `hx10bios.rom` |
| MSX - Toshiba HX-10D | `hx10dbios.rom` |
| MSX - Toshiba HX-10DP | `hx10dpbios.rom` |
| MSX - Toshiba HX-10E | `hx10ebios.rom` |
| MSX - Toshiba HX-10S | `hx10sbios.rom` |
| MSX - Toshiba HX-10SA | `hx10sabios.rom` |
| MSX - Toshiba HX-20 | `hx20kfn.rom`, `hx20bios.rom`, `hx20word.rom` |
| MSX - Toshiba HX-20I | `hx20ibios.rom`, `hx20iword.rom` |
| MSX - Toshiba HX-21 | `hx21kfn.rom`, `hx21bios.rom`, `hx21word.rom` |
| MSX - Toshiba HX-22 | `hx22kfn.rom`, `hx22bios.rom`, `hx22word.rom` |
| MSX - Toshiba HX-22I | `hx22ibios.rom`, `hx22iword.rom` |
| MSX - Toshiba HX-51 | `hx51bios.rom` |
| MSX - Toshiba HX-51I | `hx51ibios.rom` |
| MSX - Toshiba HX-52 | `hx52bios.rom` |
| MSX - Toshiba HX-52I | `hx52ibios.rom` |
| MSX - Victor HC-30 | `hc30bios.rom` |
| MSX - Victor HC-5 | `hc5bios.rom` |
| MSX - Victor HC-6 | `hc6bios.rom` |
| MSX - Victor HC-60 | `hc60bios.rom` |
| MSX - Victor HC-7 | `hc7bios.rom` |
| MSX - Yamaha CX11 | `cx11bios.rom`, `SFG05.rom` |
| MSX - Yamaha CX5F-1 | `cx5fbios.rom`, `SFG01.ROM` |
| MSX - Yamaha CX5F-2 | `cx5fbios.rom`, `SFG05.rom` |
| MSX - Yamaha CX5M-1 | `cx5mbios.rom`, `SFG01.ROM` |
| MSX - Yamaha CX5M-128 | `CX5M128BIOS.rom`※, `CX5M128EXT.rom`※, `YRM502.ROM`※, `SFG05.rom`※ |
| MSX - Yamaha CX5M-2 | `cx5mbios.rom`, `SFG05.rom` |
| MSX - Yamaha CX5MII | `CX5MIIBIOS.ROM`, `CX5MIIEXT.ROM`, `YRM502.ROM`, `SFG05.rom` |
| MSX - Yamaha CX5MII-128 | `CX5MII128BIOS.ROM`, `CX5MII128EXT.ROM`, `YRM502.ROM`, `SFG05.rom` |
| MSX - Yamaha SX-100 | `sx100bios.rom` |
| MSX - Yamaha YIS303 | `YIS303BIOS.rom` |
| MSX - Yamaha YIS503 | `YIS503BIOS.rom` |
| MSX - Yamaha YIS503F | `YIS503FBIOS.rom` |
| MSX - Yamaha YIS503II | `YIS503IIBIOS.rom` |
| MSX - Yamaha YIS503IIR | `YIS503IIRBIOS.rom`, `YIS503IIRDISK.ROM`, `YIS503IIRNET.ROM` |
| MSX - Yamaha YIS503IIR Estonian | `YIS503IIR2BIOS.rom`, `YIS503IIRDISK.ROM`, `YIS503IIRNET.ROM` |
| MSX - Yamaha YIS503IIR Estonian-Student | `YIS503IIR2BIOS.rom`, `YIS503IIRNET.ROM` |
| MSX - Yamaha YIS503IIR Estonian-Teacher | `YIS503IIR2BIOS.rom`, `YIS503IIRNET.ROM`, `YIS503IIRDISK.ROM` |
| MSX - Yamaha YIS503IIR-Student | `YIS503IIRBIOS.rom`, `YIS503IIRNET.ROM` |
| MSX - Yamaha YIS503IIR-Teacher | `YIS503IIRBIOS.rom`, `YIS503IIRNET.ROM`, `YIS503IIRDISK.ROM` |
| MSX - Yamaha YIS503M | `YIS503MBIOS.rom`, `SFG05.rom` |
| MSX - Yamaha YIS513 | `YIS513BIOS.rom` |
| MSX - Yamaha YIS603 | `YIS603BIOS.rom`, `YRM502.ROM`, `SFG05.rom` |
| MSX - Yashica YC-64 | `yc64bios.rom` |
| MSX - Yeno DPC-64 | `dpc64bios.rom` |
| MSX - Yeno MX64 | `mx64bios.rom` |

### MSX2 (148)

| 기종 폴더 | 롬 파일 |
|---|---|
| MSX2 | `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSX2.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/MSX2EXT.rom`, `Shared Roms/PHILIPSDISK.rom`, `Shared Roms/XBASIC2.rom` |
| MSX2 - Al Alamiah AX-350 | `AX350BIOS.rom`※, `AX350EXT.rom`※, `AX350ARAB.rom`※, `AX350SWP.rom`※, `AX350PAINT.rom`※, `AX350DISK.rom`※ |
| MSX2 - Al Alamiah AX-350II | `AX350IIBIOS.rom`, `AX350IIARAB.rom`, `AX350IISWP.rom`, `AX350IIPAINT.rom`, `AX350IIEXT.rom`, `AX350IIDISK.rom` |
| MSX2 - Al Alamiah AX-350IIF | `AX350IIFBIOS.rom`, `AX350IIFARAB.rom`, `AX350IIFSWP.rom`, `AX350IIFPAINT.rom`, `AX350IIFEXT.rom`, `AX350IIFDISK.ROM` |
| MSX2 - Al Alamiah AX-370 | `AX370BIOS.rom`, `AX370SWP.rom`, `AX370EXT.rom`, `AX370ARAB.rom`, `AX370DISK.ROM`, `AX370PAINT.rom` |
| MSX2 - Arabic | `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSX2AR.rom`, `Shared Roms/MSX2AREXT.rom`, `Shared Roms/ARABIC.rom`, `Shared Roms/SWP.rom`, `Shared Roms/PAINT.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/NATIONALDISK.rom`, `Shared Roms/XBASIC2.rom` |
| MSX2 - Ascii One Chip MSX | `ocm2kfn.rom`, `ocm2bios.rom`, `ocm2mus.rom`, `ocm2ext.rom`, `ocm2dos2.rom` |
| MSX2 - Ascii One Chip MSX East | `ocm2kfn.rom`, `ocm2xbios.rom`, `ocm2xmus.rom`, `ocm2bas.rom`, `ocm2xext.rom`, `ocm2xdos2.rom` |
| MSX2 - Ascii One Chip MSX West | `ocm2kfn.rom`, `ocm2xwbios.rom`, `ocm2xmus.rom`, `ocm2bas.rom`, `ocm2xext.rom`, `ocm2xdos2.rom` |
| MSX2 - Brazilian | `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSX2BR.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/MSX2BREXT.rom`, `Shared Roms/MICROSOLDISK.ROM`, `Shared Roms/XBASIC2.rom` |
| MSX2 - C-BIOS | `cbios_main_msx2.rom`, `cbios_logo_msx2.rom`, `cbios_sub.rom` |
| MSX2 - C-BIOS - BR | `cbios_main_msx2_br.rom`, `cbios_logo_msx2.rom`, `cbios_sub.rom` |
| MSX2 - C-BIOS - EU | `cbios_main_msx2_eu.rom`, `cbios_logo_msx2.rom`, `cbios_sub.rom` |
| MSX2 - C-BIOS - JP | `cbios_main_msx2_jp.rom`, `cbios_logo_msx2.rom`, `cbios_sub.rom` |
| MSX2 - Canon V-25 | `v25bios.rom`, `v25ext.rom` |
| MSX2 - Canon V-30F | `v30fbios.rom`, `v30fext.rom`, `v30fdisk.rom` |
| MSX2 - Daewoo CPC-300 | `300bios.rom`, `300han.rom`, `300ext.rom` |
| MSX2 - Daewoo CPC-300E | `300ebios.rom`, `300ehan.rom`, `300eext.rom` |
| MSX2 - Daewoo CPC-330K | `330kbios.rom`, `330khan.rom`, `330kext.rom` |
| MSX2 - Daewoo CPC-400 | `400kfn.rom`, `400bios.rom`, `400han.rom`, `400ext.rom`, `400disk.rom` |
| MSX2 - Daewoo CPC-400S | `400skfn.rom`, `400sbios.rom`, `400shan.rom`, `400sext.rom`, `400sdisk.rom` |
| MSX2 - Daewoo Zemmix CPC-61 | `61bios.rom`, `61han.rom`, `61ext.rom` |
| MSX2 - Daewoo Zemmix CPG-120 Normal | `120bios.rom`, `120han.rom`, `120ext.rom`, `120musicbox.rom` |
| MSX2 - Daewoo Zemmix CPG-120 Turbo | `120bios.rom`, `120han.rom`, `120ext.rom`, `120musicbox.rom` |
| MSX2 - Danish | `MOONSOUND.rom`, `MSX2DK.rom`, `MSX2PMUS.rom`, `MSX2EXT.rom`, `XBASIC2.rom`, `PHILIPSDISK.rom` |
| MSX2 - Estonian | `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSX2R2.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/MSX2REXT.rom`, `Shared Roms/NATIONALDISK.rom`, `Shared Roms/XBASIC2.rom` |
| MSX2 - European | `MOONSOUND.rom`, `MSX2.rom`, `MSX2PMUS.rom`, `MSX2EXT.rom`, `XBASIC2.rom`, `PHILIPSDISK.rom` |
| MSX2 - Fenner FPC-900 | `fpc900bios.rom`, `fpc900ext.rom`, `fpc900disk.rom` |
| MSX2 - French | `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSX2FR.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/MSX2FREXT.rom`, `Shared Roms/PHILIPSDISK.rom`, `Shared Roms/XBASIC2.rom` |
| MSX2 - German | `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSX2G.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/MSX2GEXT.rom`, `Shared Roms/PHILIPSDISK.rom`, `Shared Roms/XBASIC2.rom` |
| MSX2 - Gradiente Expert 2.0 | `exp20bios.rom`, `exp20ext.rom`, `XBASIC2.rom`, `MICROSOLDISK.ROM`※ |
| MSX2 - Gradiente Expert GPC-20 | `exp20bios.rom`, `exp20ext.rom`, `XBASIC2.rom`, `ddx30e.rom` |
| MSX2 - Haesung Virtual Console | `spinkick7.rom`, `spinkick5.rom` |
| MSX2 - Hitachi MB-H3 | `mbh3bios.rom`, `mbh3ext.rom`, `mbh3firm.rom` |
| MSX2 - Hitachi MB-H70 | `mbh70kfn.rom`, `mbh70bios.rom`, `mbh70ext.rom`, `mbh70disk.rom` |
| MSX2 - Japanese | `Shared Roms/MOONSOUND.rom`, `Shared Roms/KANJI.rom`, `Shared Roms/MSX2J.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/MSX2JEXT.rom`, `Shared Roms/MSXKANJI.rom`, `Shared Roms/PANASONICDISK.rom`, `Shared Roms/XBASIC2.rom` |
| MSX2 - Kawai KMC-5000 | `kmc5000kfn.rom`, `kmc5000bios.rom`, `kmc5000ext.rom`, `kmc5000kdr.rom`, `kmc5000disk.rom` |
| MSX2 - Korean | `MOONSOUND.rom`, `HANGUL.ROM`, `MSX2KR.rom`, `MSX2HAN.rom`, `MSX2KREXT.rom`, `MSX2PMUS.rom`, `NATIONALDISK.rom`, `XBASIC2.rom` |
| MSX2 - Laser MSX2 | `laserbios.rom`, `laserext.rom` |
| MSX2 - Mitsubishi ML-G1 | `mlg1bios.rom`, `mlg1ext.rom`, `ml1g1paint.rom` |
| MSX2 - Mitsubishi ML-G10 | `mlg10kfn.rom`, `mlg10bios.rom`, `mlg10ext.rom` |
| MSX2 - Mitsubishi ML-G3 | `mlg3bios.rom`, `mlg3ext.rom`, `mlg3disk.rom`, `mlg3rs232c.rom` |
| MSX2 - Mitsubishi ML-G30 Model 1 | `mlg30kfn.rom`, `mlg30bios.rom`, `mlg30ext.rom`, `mlg30disk.rom` |
| MSX2 - Mitsubishi ML-G30 Model 2 | `mlg30kfn.rom`, `mlg30bios.rom`, `mlg30ext.rom`, `mlg30disk.rom` |
| MSX2 - Mitsubishi ML-TS2 | `mlts2kfn.rom`, `mlts2bios.rom`, `mlts2ext.rom`, `mlts2firm.rom` |
| MSX2 - MSX-DOS2 | `MOONSOUND.rom`, `MSX2.rom`, `MSXDOS22.ROM`, `MSX2PMUS.rom`, `MSX2EXT.rom`, `XBASIC2.rom`, `PHILIPSDISK.rom` |
| MSX2 - National FS-4500 | `4500kfn.rom`, `4500budi.rom`, `4500bios.rom`, `4500ext.rom`, `4500font.rom`, `4500buns.rom`, `4500jush.rom`, `4500wor1.rom`, `4500kdr1.rom`, `4500wor2.rom`, `4500kdr2.rom` |
| MSX2 - National FS-4600 | `4600kfn.rom`, `4600kf12.rom`, `4600bios.rom`, `4600ext.rom`, `4600fon1.rom`, `4600kdr.rom`, `4600fon2.rom`, `4600firm.rom`, `4600disk.rom` |
| MSX2 - National FS-4700 | `4700kfn.rom`, `4700budi.rom`, `4700bios.rom`, `4700ext.rom`, `4700font.rom`, `4700buns.rom`, `4700jush.rom`, `4700wor1.rom`, `4700kdr1.rom`, `4700wor2.rom`, `4700kdr2.rom`, `4700disk.rom` |
| MSX2 - National FS-5000 | `5000kfn.rom`, `5000bios.rom`, `5000ext.rom`, `5000kdr.rom`, `5000rtc.rom`, `5000disk.rom` |
| MSX2 - National FS-5500F1 | `5500kfn.rom`, `5500bios.rom`, `5500ext.rom`, `5500kdr.rom`, `5500imp.rom`, `5500disk.rom` |
| MSX2 - National FS-5500F2 | `5500kfn.rom`, `5500bios.rom`, `5500ext.rom`, `5500kdr.rom`, `5500imp.rom`, `5500disk.rom` |
| MSX2 - Only PSG | `MSX2.rom`, `MSX2EXT.rom`, `PHILIPSDISK.rom`, `XBASIC2.rom` |
| MSX2 - Panasonic FS-A1 | `a1bios.rom`, `a1ext.rom`, `a1desk1.rom`, `a1desk2.rom` |
| MSX2 - Panasonic FS-A1 (a) | `a1bios.rom`, `a1ext.rom`, `a1desk1a.rom`, `a1desk2.rom` |
| MSX2 - Panasonic FS-A1F | `a1fkfn.rom`, `a1fbios.rom`, `a1fext.rom`, `a1fkdr.rom`, `a1fdisk.rom`, `a1fcock.rom` |
| MSX2 - Panasonic FS-A1FM | `a1fmkfn.rom`, `a1fmkf12.rom`, `a1fmbios.rom`, `a1fmext.rom`, `a1fmfirm.rom`, `a1fmdisk.rom` |
| MSX2 - Panasonic FS-A1MK2 | `a1mkbios.rom`, `a1mkext.rom`, `a1mkcoc1.rom`, `a1mkcoc2.rom`, `a1mkcoc3.rom` |
| MSX2 - Perfect MSX-2 | `perfect2bios.rom`, `perfect2arab.rom`, `perfect2ext.rom` |
| MSX2 - Philips NMS-8220 | `8220bios.rom`, `8220ext.rom`, `8220pen.rom` |
| MSX2 - Philips NMS-8220 (a) | `8220bios.rom`, `8220ext.rom`, `8220pena.rom` |
| MSX2 - Philips NMS-8245 | `8245bios.rom`, `8245ext.rom`, `8245disk.rom` |
| MSX2 - Philips NMS-8245F | `8245fbios.rom`, `8245fext.rom`, `8245fdisk.rom` |
| MSX2 - Philips NMS-8250 | `8250bios.rom`, `8250ext.rom`, `8250disk.rom` |
| MSX2 - Philips NMS-8250F | `8250fbios.rom`, `8250fext.rom`, `8250fdisk.rom` |
| MSX2 - Philips NMS-8250J | `8250jkfn.rom`, `8250jbios.rom`, `8250jext.rom`, `8250jdisk.rom` |
| MSX2 - Philips NMS-8255 | `8255bios.rom`, `8255ext.rom`, `8255disk.rom` |
| MSX2 - Philips NMS-8255F | `8255fbios.rom`, `8255fext.rom`, `8255fdisk.rom` |
| MSX2 - Philips NMS-8260+ | `8260bios.rom`, `SUNRISEIDE.rom`, `8260ext.rom`, `8260disk.rom` |
| MSX2 - Philips NMS-8270 | `8270bios.rom`, `8270ext.rom`, `8270audio.rom`, `8270disk.rom` |
| MSX2 - Philips NMS-8280 | `8280bios.rom`, `8280ext.rom`, `8280disk.rom` |
| MSX2 - Philips NMS-8280F | `8280fbios.rom`, `8280fext.rom`, `8280fdisk.rom` |
| MSX2 - Philips NMS-8280G | `8280gbios.rom`, `8280gext.rom`, `8280gdisk.rom` |
| MSX2 - Philips PTC MSX PC | `MSXPCBIOS.ROM`, `MSXPCEXT.ROM`, `MSXPCDISK.ROM` |
| MSX2 - Philips VG-8230 | `8230bios.rom`, `8230ext.rom`, `8230disk.rom` |
| MSX2 - Philips VG-8230J | `8230jkfn.rom`, `8230jbios.rom`, `8230jext.rom`, `8230jdisk.rom` |
| MSX2 - Philips VG-8235 | `8235bios.rom`※, `8235ext.rom`※, `8235disk.rom`※ |
| MSX2 - Philips VG-8235-00 | `8235-00bios.rom`, `8235-00ext.rom`, `8235-00disk.rom` |
| MSX2 - Philips VG-8235-20 | `8235-20bios.rom`, `8235-20ext.rom`, `8235-20disk.rom` |
| MSX2 - Philips VG-8235F | `8235fbios.rom`, `8235fext.rom`, `8235fdisk.rom` |
| MSX2 - Philips VG-8235G | `8235gbios.rom`, `8235gext.rom`, `8235gdisk.rom` |
| MSX2 - Philips VG-8240 | `8240bios.rom`, `8240ext.rom`, `8240disk.rom` |
| MSX2 - Polish | `MOONSOUND.rom`, `MSX2PL.rom`, `MSX2PMUS.rom`, `MSX2EXT.rom`, `XBASIC2.rom`, `PHILIPSDISK.rom` |
| MSX2 - Russian | `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSX2R.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/MSX2REXT.rom`, `Shared Roms/NATIONALDISK.rom`, `Shared Roms/XBASIC2.rom` |
| MSX2 - Sanyo MPC-2300 | `mpc2300bios.rom`, `mpc2300ext.rom`, `mpc2300net.rom` |
| MSX2 - Sanyo MPC-2500FD | `mpc2500bios.rom`, `mpc2500ext.rom`, `mpc2500disk.rom`, `mpc2500net.rom` |
| MSX2 - Sanyo Wavy MPC-25FD | `MPC25FDBIOS.ROM`, `MPC25FDEXT.ROM`, `MPC25FDDISK.rom` |
| MSX2 - Sanyo Wavy MPC-27 | `mpc27bios.rom`, `mpc27ext.rom`, `mpc27disk.rom`, `mlp27.rom` |
| MSX2 - Sanyo Wavy PHC-23 | `23bios.rom`, `23ext.rom` |
| MSX2 - Sanyo Wavy PHC-55FD2 | `55fd2bios.rom`, `55fd2ext.rom`, `55fd2disk.rom` |
| MSX2 - Sanyo Wavy PHC-77 | `77kfn.rom`, `77bios.rom`, `77ext.rom`, `77disk.rom`, `77msxwrite.rom` |
| MSX2 - Sharp Epcom HotBit 2.0 | `HB2BIOS.rom`, `HB2EXT.rom`, `XBASIC2.rom`, `MICROSOLDISK.ROM`※ |
| MSX2 - Sharp HB-8000-2 | `HB2BIOS.rom`※, `HB2EXT.rom`※, `XBASIC2.rom`※, `HB3600.rom`※ |
| MSX2 - Sony HB-F1 | `f1bios.rom`, `f1ext.rom`, `f1note1.rom`, `f1note2.rom`, `f1note3.rom` |
| MSX2 - Sony HB-F1II | `f12bios.rom`, `f12ext.rom`, `f12note1.rom`, `f12note2.rom`, `f12note3.rom` |
| MSX2 - Sony HB-F1XD | `f1xdbios.rom`, `f1xdext.rom`, `f1xddisk.rom` |
| MSX2 - Sony HB-F1XDMK2 | `f1m2bios.rom`, `f1m2ext.rom`, `f1m2disk.rom` |
| MSX2 - Sony HB-F5 | `f5bios.rom`, `f5ext.rom`, `f5note.rom` |
| MSX2 - Sony HB-F500 | `f500kfn.rom`, `f500bios.rom`, `f500ext.rom`, `f500disk.rom` |
| MSX2 - Sony HB-F500-1 | `f500kfn.rom`, `f500bios.rom`, `f500ext.rom`, `f500disk.rom` |
| MSX2 - Sony HB-F500F | `500fbios.rom`, `500fext.rom`, `500fdisk.rom` |
| MSX2 - Sony HB-F500P | `500pbios.rom`, `500pext.rom`, `500pdisk.rom` |
| MSX2 - Sony HB-F700D | `700dbios.rom`, `700dext.rom`, `700ddisk.rom` |
| MSX2 - Sony HB-F700F | `700fbios.rom`, `700fext.rom`, `700fdisk.rom` |
| MSX2 - Sony HB-F700P | `700pbios.rom`, `700pext.rom`, `700pdisk.rom` |
| MSX2 - Sony HB-F700S | `700sbios.rom`, `700sext.rom`, `700sdisk.rom` |
| MSX2 - Sony HB-F750+ | `f750kfn.rom`, `f750bios.rom`, `f750ext.rom`, `f750disk.rom`, `SUNRISEIDE.rom` |
| MSX2 - Sony HB-F900 | `f900kfn.rom`, `f900bios.rom`, `f900ext.rom`, `f900disk.rom`, `f900util.rom` |
| MSX2 - Sony HB-F900 (a) | `f900kfn.rom`, `f900bios.rom`, `f900ext.rom`, `f900disa.rom`, `f900util.rom` |
| MSX2 - Sony HB-F9P | `f9pbios.rom`, `f9pext.rom`, `f9pfirm1.rom`, `f9pfirm2.rom` |
| MSX2 - Sony HB-F9P Russian | `f9prbios.rom`, `f9prext.rom` |
| MSX2 - Sony HB-F9S | `f9sbios.rom`, `f9sext.rom`, `f9sfirm1.rom`, `f9sfirm2.rom` |
| MSX2 - Sony HB-G900AP | `g900bios.rom`, `g900ext.rom`, `g900disk.rom`, `g900232c.rom`, `g900util.rom` |
| MSX2 - Sony HB-G900D | `g900dbios.rom`, `g900ext.rom`, `g900disk.rom`, `g900232c.rom`, `g900util.rom` |
| MSX2 - Sony HB-G900F | `g900fbios.rom`, `g900ext.rom`, `g900disk.rom`, `g900232c.rom`, `g900util.rom` |
| MSX2 - Sony HB-G900P | `g900bios.rom`, `g900ext.rom`, `g900disk.rom`, `g900232c.rom`, `g900util.rom` |
| MSX2 - Sony HB-T600 | `t600kfn.rom`, `t600bios.rom`, `t600ext.rom`, `t600disk.rom`, `t600firm.rom` |
| MSX2 - Sony HB-T7 | `t7kfn.rom`, `t7bios.rom`, `t7ext.rom`, `t7firm.rom` |
| MSX2 - Spanish | `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSX2SP.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/MSX2SPEXT.rom`, `Shared Roms/PHILIPSDISK.rom`, `Shared Roms/XBASIC2.rom` |
| MSX2 - Spectravideo SVI-738-2 CUC | `738-2cubios.rom`, `738-2cu232c.rom`, `738-2cuext.rom`, `738-2cudisk.rom` |
| MSX2 - Spectravideo SVI-738-2 JP Grobler | `738-2jpbios.rom`, `738-2jp232c.rom`, `738-2jpext.rom`, `738-2jpdisk.rom` |
| MSX2 - Spectravideo SVI-738-2 LC Grosso | `738-2lcbios.rom`, `738-2lc232c.rom`, `738-2lcext.rom`, `738-2lcturbo.rom`, `738-2lcdisk.rom` |
| MSX2 - Spectravideo SVI-838-2 | `838-2bios.rom`, `838-2ext.rom`, `838-2disk.rom` |
| MSX2 - Swedish | `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSX2SE.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/MSX2EXT.rom`, `Shared Roms/PHILIPSDISK.rom`, `Shared Roms/XBASIC2.rom` |
| MSX2 - Talent TPC-310 | `TPC310BIOS.rom`, `TPC310EXT.rom`, `TPC310TURBO.rom`, `TPC310ACC.rom`, `DPF550DISK.rom`※ |
| MSX2 - Talent TPP-311 | `TPP311BIOS.ROM`, `TPP311LOGO.ROM`, `TPP311EXT.ROM` |
| MSX2 - Talent TPS-312 | `TPS312BIOS.ROM`, `TPS312EXT.ROM`, `TPS312WRITE.ROM`, `TPS312PLAN.ROM` |
| MSX2 - Toshiba FS-TM1 | `tm1bios.rom`, `tm1ext.rom`, `tm1desk1.rom`, `tm1desk2.rom` |
| MSX2 - Toshiba HX-23 | `hx23bios.rom`, `hx23ext.rom`, `hx23word.rom` |
| MSX2 - Toshiba HX-23F | `hx23fbios.rom`, `hx23fext.rom`, `hx23fword.rom` |
| MSX2 - Toshiba HX-33 | `hx33kfn.rom`, `hx33bios.rom`, `hx33ext.rom`, `hx33firm.rom` |
| MSX2 - Toshiba HX-34 | `hx34kfn.rom`, `hx34bios.rom`, `hx34ext.rom`, `hx34diskc.rom`, `hx34firm.rom` |
| MSX2 - Victor HC-90 | `hc90kfn.rom`, `hc90bios.rom`, `hc90ext.rom`, `hc90firm.rom`, `hc90disk.rom` |
| MSX2 - Victor HC-95 | `hc95kfn.rom`, `hc95bios.rom`, `hc95ext.rom`, `hc95firm.rom`, `hc95disk.rom` |
| MSX2 - Victor HC-95A | `hc95akfn.rom`, `hc95abios.rom`, `hc95aext.rom`, `hc95afirm.rom`, `hc95adisk.rom` |
| MSX2 - Virtual Haesung Console | `spinkick7.rom`, `spinkick5.rom` |
| MSX2 - Yamaha CX5MII-2 Uwe Neisius | `CX5MII2BIOS.ROM`, `CX5MII2EXT.ROM`, `YRM502.ROM`, `SFG05.rom` |
| MSX2 - Yamaha CX7-128 | `cx7-128bios.rom`, `cx7-128ext.rom`, `YRM502.ROM`, `SFG05.rom` |
| MSX2 - Yamaha CX7M | `cx7mbios.rom`※, `cx7mext.rom`※, `SFG05.rom`※ |
| MSX2 - Yamaha CX7M-128 | `cx7mbios.rom`※, `cx7mext.rom`※, `YRM502.ROM`, `SFG05.rom` |
| MSX2 - Yamaha YIS503IIIR | `YIS503IIIRBIOS.rom`, `YIS503IIIREXT.rom`, `YIS503IIIRCPM.rom`, `YIS503IIIRNET.rom` |
| MSX2 - Yamaha YIS503IIIR Estonian | `YIS503IIIR2BIOS.rom`, `YIS503IIIREXT.rom`, `YIS503IIIRCPM.rom`, `YIS503IIIRNET.rom` |
| MSX2 - Yamaha YIS604 | `yis604kfn.rom`, `yis604bios.rom`, `yis604ext.rom`, `YRM502.ROM`, `SFG05.rom` |
| MSX2 - Yamaha YIS604-128 | `yis604128kfn.rom`, `yis604128bios.rom`, `yis604128ext.rom`, `YRM502.ROM`, `SFG05.rom` |
| MSX2 - Yamaha YIS805-128 | `yis805128kfn.rom`, `yis805128bios.rom`, `yis805128ext.rom`, `yis805128diskp.rom`, `YRM502.ROM`, `SFG05.rom` |
| MSX2 - Yamaha YIS805-128R2 | `YIS805128R2BIOS.rom`, `YIS805128R2PAINT.rom`, `YIS805128R2REXT.rom`, `YIS805128R2DISK.rom`, `YIS805128R2NET.rom` |
| MSX2 - Yamaha YIS805-128R2 Estonian | `YIS805128R22BIOS.rom`, `YIS805128R2PAINT.rom`, `YIS805128R2REXT.rom`, `YIS805128R2DISK.rom`, `YIS805128R2NET.rom` |
| MSX2 - Yamaha YIS805-256 | `yis805256kfn.rom`, `yis805256bios.rom`, `yis805256ext.rom`, `yis805256diskp.rom`, `YRM502.ROM`, `SFG05.rom` |

### MSX2+ (55)

| 기종 폴더 | 롬 파일 |
|---|---|
| CBIOS2P | `cbios_main_msx2+.rom`, `cbios_logo_msx2+.rom`, `cbios_sub.rom`, `cbios_music.rom` |
| MSX2+ | `Shared Roms/KANJI.rom`, `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSX2P.rom`, `Shared Roms/MSX2PMUS.rom`, `Shared Roms/MSX2PEXT.rom`, `Shared Roms/MSXKANJI.rom`, `Shared Roms/PANASONICDISK.rom`, `Shared Roms/XBASIC2.rom` |
| MSX2+ - Arabic | `KANJI.rom`, `MOONSOUND.rom`, `msx2par.rom`, `ARAB3.rom`, `SWP.rom`, `PAINT.rom`, `msx2muse.rom`, `msx2pexte.rom`, `MSXKANJI.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - Ascii MSXPLAYer 2003 | `MPKANJI.rom`, `MPBIOS.rom`, `MPMUS.rom`, `MPEXT.rom`, `MPMSXKANJI.rom`, `MPDISK.rom` |
| MSX2+ - Ascii One Chip MSX+ East | `ocm2pkfn.rom`, `ocm2pbios.rom`, `ocm2pkdr.rom`, `ocm2pmus.rom`, `ocm2pbas.rom`, `ocm2pext.rom`, `ocm2pdos2.rom` |
| MSX2+ - Ascii One Chip MSX+ West | `ocm2pkfn.rom`, `ocm2pwbios.rom`, `ocm2pkdr.rom`, `ocm2pmus.rom`, `ocm2pbas.rom`, `ocm2pext.rom`, `ocm2pdos2.rom` |
| MSX2+ - Brazilian | `KANJI.rom`, `Shared Roms/MOONSOUND.rom`, `MSX2PB.rom`, `MSX2PMUS.rom`, `MSX2PEXTB.rom`, `MSXKANJI.rom`, `MICROSOLDISK.ROM`, `XBASIC2.rom` |
| MSX2+ - C-BIOS | `cbios_main_msx2+.rom`, `cbios_logo_msx2+.rom`, `cbios_sub.rom`, `cbios_music.rom` |
| MSX2+ - C-BIOS - BR | `cbios_main_msx2+_br.rom`, `cbios_logo_msx2+.rom`, `cbios_sub.rom`, `cbios_music.rom` |
| MSX2+ - C-BIOS - EU | `cbios_main_msx2+_eu.rom`, `cbios_logo_msx2+.rom`, `cbios_sub.rom`, `cbios_music.rom` |
| MSX2+ - C-BIOS - JP | `cbios_main_msx2+_jp.rom`, `cbios_logo_msx2+.rom`, `cbios_sub.rom`, `cbios_music.rom` |
| MSX2+ - Ciel Expert 3 IDE | `Exp30bios.rom`, `Exp30ext.rom`, `Exp30mus.rom`, `CIELDISK.rom`, `IDE240a.rom`※ |
| MSX2+ - Ciel Expert 3 IDE Normal | `Exp30bios.rom`, `Exp30ext.rom`, `Exp30mus.rom`, `CIELDISK.rom`, `IDE250a.rom` |
| MSX2+ - Ciel Expert 3 IDE Turbo | `Exp30bios.rom`, `Exp30ext.rom`, `Exp30mus.rom`, `CIELDISK.rom`, `IDE250a.rom` |
| MSX2+ - Ciel Expert 3 Normal | `Exp30bios.rom`, `Exp30ext.rom`, `Exp30mus.rom`, `CIELDISK.rom` |
| MSX2+ - Ciel Expert 3 Turbo | `Exp30bios.rom`, `Exp30ext.rom`, `Exp30mus.rom`, `Turbo.rom`※, `CIELDISK.rom` |
| MSX2+ - Ciel Expert AC88+ | `expertAC88+bios.rom`, `expertAC88+ext.rom`, `expertAC88+asm.rom`, `ddx30e.rom`, `XBASIC2.rom` |
| MSX2+ - Daewoo Zemmix Neo | `ocm2pkfn.rom`, `ocm2pbios.rom`, `zemmixneokdr.rom`, `ocm2pmus.rom`, `ocm2pbas.rom`, `zemmixneoext.rom`, `ocm2pdos2.rom` |
| MSX2+ - Estonian | `KANJI.rom`, `MOONSOUND.rom`, `msx2pr2.rom`, `MSX2PMUS.rom`, `MSX2PEXT.rom`, `MSXKANJI.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - European | `KANJI.rom`, `Shared Roms/MOONSOUND.rom`, `Msx2pe.rom`, `MSXKANJI.rom`, `MSX2PMUS.rom`, `Msx2pexte.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - French | `KANJI.rom`, `MOONSOUND.rom`, `msx2pfr.rom`, `msx2muse.rom`, `msx2pexte.rom`, `MSXKANJI.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - German | `KANJI.rom`, `MOONSOUND.rom`, `msx2pg.rom`, `msx2muse.rom`, `msx2pexte.rom`, `MSXKANJI.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - GR8BIT | `KANJI.rom`, `MOONSOUND.rom`, `MSX2P.rom`, `MSX2PMUS.rom`, `SUNRISEIDE.rom`, `MSXKANJI.rom`, `MSX2PEXT.rom`, `gr8bitlang.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - Gradiente Expert AC88+ | `expertAC88+bios.rom`, `expertAC88+ext.rom`, `expertAC88+asm.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - Gradiente Expert DDX+ | `expertDDX+bios.rom`, `expertDDX+ext.rom`, `XBASIC2.rom`, `PANASONICDISK.rom` |
| MSX2+ - Gradiente Expert GPC-30 | `EXP2PBIOS.rom`, `EXP2PEXT.rom`, `EXP2PFM.rom`, `XBASIC2.rom`, `ddx30e.rom` |
| MSX2+ - Japanese | `KANJI.rom`, `MOONSOUND.rom`, `MSX2P.rom`, `MSX2PMUS.rom`, `MSX2PEXT.rom`, `MSXKANJI.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - Korean | `KANJI.rom`, `MOONSOUND.rom`, `MSX2P.rom`, `MSX2PMUS.rom`, `SCREEN9PLUS.rom`, `MSX2PEXT.rom`, `MSXKANJI.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - MSX-DOS2 | `KANJI.rom`, `MOONSOUND.rom`, `MSX2P.rom`, `MSX2PMUS.rom`, `MSXDOS22.ROM`, `MSX2PEXT.rom`, `MSXKANJI.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - MSXPLAYer 2003 | `MPKANJI.rom`, `MPBIOS.rom`, `MPMUS.rom`, `MPEXT.rom`, `MPMSXKANJI.rom`, `MPDISK.rom` |
| MSX2+ - Panasonic FS-A1FX | `a1fxkfn.rom`, `a1fxbios.rom`, `a1fxext.rom`, `a1fxkdr.rom`, `a1fxdisk.rom`, `a1fxcock.rom` |
| MSX2+ - Panasonic FS-A1FX Luppie | `a1fxlkfn.rom`, `a1fxlbios.rom`, `a1fxlext.rom`, `a1fxlkdr.rom`, `a1fxldisk.rom`, `a1fxlmus.rom` |
| MSX2+ - Panasonic FS-A1WSX | `a1wskfn.rom`, `a1wsbios.rom`, `a1wsmus.rom`, `a1wsext.rom`, `a1wskdr.rom`, `a1wsdisk.rom`, `a1wsfirm.rom` |
| MSX2+ - Panasonic FS-A1WX | `a1wxkfn.rom`, `a1wxbios.rom`, `a1wxmus.rom`, `a1wxext.rom`, `a1wxkdr.rom`, `a1wxdisk.rom`, `a1wxfirm.rom` |
| MSX2+ - Panasonic FS-A1WX (a) | `a1wxkfn.rom`, `a1wxbios.rom`, `a1wxmus.rom`, `a1wxext.rom`, `a1wxkdr.rom`, `a1wxdisk.rom`, `a1wxfira.rom` |
| MSX2+ - Philips NMS-8280+ | `8280pbios.rom`, `8280pext.rom`, `8280pkdr.rom`, `8280pdisk.rom` |
| MSX2+ - Philips NMS-8280F+ | `8280fpbios.rom`, `8280fpext.rom`, `8280fpkdr.rom`, `8280fpdisk.rom` |
| MSX2+ - Philips NMS-8280G+ | `8280gpbios.rom`, `8280gpext.rom`, `8280gpkdr.rom`, `8280gpdisk.rom` |
| MSX2+ - Russian | `KANJI.rom`, `MOONSOUND.rom`, `msx2pr.rom`, `MSX2PMUS.rom`, `MSX2PEXT.rom`, `MSXKANJI.rom`, `PANASONICDISK.rom`, `XBASIC2.rom` |
| MSX2+ - Sanyo Wavy PHC-35J | `35jkfn.rom`, `35jbios.rom`, `35jext.rom`, `35jkdr.rom` |
| MSX2+ - Sanyo Wavy PHC-70FD1 | `70fdkfn.rom`, `70fdbios.rom`, `70fdext.rom`, `70fdkdr.rom`, `70fddisk.rom`, `70fdmus.rom`, `70fdbas.rom` |
| MSX2+ - Sanyo Wavy PHC-70FD2 | `70f2kfn.rom`, `70f2bios.rom`, `70f2ext.rom`, `70f2kdr.rom`, `70f2disk.rom`, `70f2mus.rom`, `70f2bas.rom` |
| MSX2+ - Sharp HB-8000-2+ | `HB2PBIOS.rom`, `HB2PEXT.rom`, `HB2PFM.rom`, `XBASIC2.rom`, `HB3600.rom` |
| MSX2+ - Sony HB-F1XDJ | `f1xjkfn.rom`, `f1xjbios.rom`, `f1xjfirm.rom`, `f1xjext.rom`, `f1xjkdr.rom`, `f1xjdisk.rom`, `f1xjmus.rom` |
| MSX2+ - Sony HB-F1XV | `f1xvkfn.rom`, `f1xvbios.rom`, `f1xvfirm.rom`, `f1xvext.rom`, `f1xvkdr.rom`, `f1xvdisk.rom`, `f1xvmus.rom` |
| MSX2+ - Sony HB-F700D+ | `700d+bios.rom`, `700d+ext.rom`, `700d+kdr.rom`, `700d+disk.rom` |
| MSX2+ - Sony HB-F700F+ | `700f+bios.rom`, `700f+ext.rom`, `700f+kdr.rom`, `700f+disk.rom` |
| MSX2+ - Sony HB-F700P+ | `700p+bios.rom`, `700p+ext.rom`, `700p+kdr.rom`, `700p+disk.rom` |
| MSX2+ - Sony HB-F700S+ | `700s+bios.rom`, `700s+ext.rom`, `700s+kdr.rom`, `700s+disk.rom` |
| MSX2+ - Sony HB-F9P+ | `f9p+bios.rom`, `f9p+ext.rom`, `f9p+firm1.rom`, `f9p+firm2.rom` |
| MSX2+ - Sony HB-F9S+ | `f9s+bios.rom`, `f9s+ext.rom`, `f9s+firm1.rom`, `f9s+firm2.rom` |
| MSX2+ - Spectravideo SVI-738-2+ | `738-2pbios.rom`, `738-2p232c.rom`, `738-2pdisk.rom`, `738-2pfm.rom`, `738-2pext.rom`, `738-2pkdr.rom` |
| MSX2+ - Talent TPC-310+ | `TPC310PBIOS.ROM`, `TPC310PEXT.ROM`, `TPC310PKDR.ROM`, `TPC310PACC.ROM`, `TPC310PTURBO.ROM` |
| MSX2+ - Toshiba FS-TM1+ | `tm1pbios.rom`※, `tm1pext.rom`※, `tm1pkdr.rom`※, `tm1pdesk1.rom`※, `tm1pdesk2.rom`※ |
| MSX2+ - Yamaha YIS805-256-2+ | `yis805256-2pkfn.rom`, `yis805256-2pbios.rom`, `yis805256-2pext.rom`, `yis805256-2pkdr.rom`, `yis805256-2pmus.rom`, `yis805256-2pdiskp.rom`, `YRM502.ROM`, `SFG05.rom` |

### MSX turbo R (17)

| 기종 폴더 | 롬 파일 |
|---|---|
| MSXturboR | `Shared Roms/KANJI.ROM`, `Shared Roms/MOONSOUND.rom`, `Shared Roms/MSXTR.ROM`, `Shared Roms/MSXTRMUS.ROM`, `Shared Roms/MSXTROPT.ROM`, `Shared Roms/MSXTREXT.ROM`, `Shared Roms/MSXKANJI.ROM`, `Shared Roms/MSXDOS23.ROM`, `Shared Roms/XBASIC2.rom` |
| MSXturboR - Arabic | `KANJI.rom`, `MOONSOUND.rom`, `MSXTRAR.ROM`, `MSXTRMUS.ROM`, `MSXTROPT.ROM`, `ARAB4.rom`, `SWP.rom`, `PAINT.rom`, `MSXTREXTE.ROM`, `MSXKANJIE.rom`, `MSXDOS23.ROM`, `XBASIC21.rom` |
| MSXturboR - Brazilian | `KANJI.ROM`, `MOONSOUND.rom`, `MSXTRBR.ROM`, `MSXTRMUS.ROM`, `MSXTROPT.ROM`, `MSXTREXT.ROM`, `MSXKANJI.ROM`, `MSXDOS23.ROM`, `XBASIC21.rom` |
| MSXturboR - Estonian | `KANJI.ROM`, `MOONSOUND.rom`, `MSXTRR2.ROM`, `MSXTRMUS.ROM`, `MSXTROPT.ROM`, `MSXTREXT.ROM`, `MSXKANJI.ROM`, `MSXDOS23.ROM`, `XBASIC21.rom` |
| MSXturboR - European | `KANJI.rom`, `Shared Roms/MOONSOUND.rom`, `MSXTRE.ROM`, `MSXTRMUS.ROM`, `MSXTROPT.ROM`, `MSXTREXTE.ROM`, `MSXKANJIE.rom`, `MSXDOS23.ROM`, `XBASIC2.rom` |
| MSXturboR - French | `KANJI.rom`, `MOONSOUND.rom`, `MSXTRFR.ROM`, `MSXTRMUS.ROM`, `MSXTROPT.ROM`, `MSXTREXTE.ROM`, `MSXKANJIE.rom`, `MSXDOS23.ROM`, `XBASIC21.rom` |
| MSXturboR - German | `KANJI.rom`, `MOONSOUND.rom`, `MSXTRG.ROM`, `MSXTRMUS.ROM`, `MSXTROPT.ROM`, `MSXTREXTE.ROM`, `MSXKANJIE.rom`, `MSXDOS23.ROM`, `XBASIC21.rom` |
| MSXturboR - Japanese | `KANJI.ROM`, `MOONSOUND.rom`, `MSXTR.ROM`, `MSXTRMUS.ROM`, `MSXTROPT.ROM`, `MSXTREXT.ROM`, `MSXKANJI.ROM`, `MSXDOS23.ROM`, `XBASIC21.rom` |
| MSXturboR - Korean | `KANJI.rom`, `MOONSOUND.rom`, `MSXTR.ROM`, `MSXTRMUS.ROM`, `MSXTROPT.ROM`, `SCREEN9PLUS.rom`, `MSXTREXT.ROM`, `MSXKANJI.rom`, `MSXDOS23.ROM`, `XBASIC21.rom` |
| MSXturboR - Panasonic FS-A1GT | `a1gtkfn.rom`, `a1gtbios.rom`, `a1gtmus.rom`, `a1gtopt.rom`, `a1gtext.rom`, `a1gtkdr.rom`, `a1gtdos.rom`, `a1gtfirm.rom` |
| MSXturboR - Panasonic FS-A1GT-Mycom | `MSXturboR - Panasonic FS-A1GT/a1gtkfn.rom`, `MSXturboR - Panasonic FS-A1GT/a1gtbios.rom`, `MSXturboR - Panasonic FS-A1GT/a1gtmus.rom`, `MSXturboR - Panasonic FS-A1GT/a1gtopt.rom`, `MSXturboR - Panasonic FS-A1GT/a1gtext.rom`, `MSXturboR - Panasonic FS-A1GT/a1gtkdr.rom`, `MSXturboR - Panasonic FS-A1GT/a1gtdos.rom`, `MSXturboR - Panasonic FS-A1GT/a1gtfirm.rom` |
| MSXturboR - Panasonic FS-A1ST | `a1stkfn.rom`, `a1stbios.rom`, `a1stmus.rom`, `a1stopt.rom`, `a1stext.rom`, `a1stkdr.rom`, `a1stdos.rom`, `a1stfirm.rom` |
| MSXturboR - Panasonic FS-A1ST (a) | `a1stkfn.rom`, `a1stbios.rom`, `a1stmus.rom`, `a1stopt.rom`, `a1stext.rom`, `a1stkdr.rom`, `a1stdosa.rom`, `a1stfira.rom` |
| MSXturboR - Panasonic FS-A1ST (b) | `a1stkfn.rom`, `a1stbios.rom`, `a1stmus.rom`, `a1stopt.rom`, `a1stext.rom`, `a1stkdr.rom`, `a1stdosb.rom`, `a1stfirb.rom` |
| MSXturboR - Russian | `KANJI.ROM`, `MOONSOUND.rom`, `MSXTRR.ROM`, `MSXTRMUS.ROM`, `MSXTROPT.ROM`, `MSXTREXT.ROM`, `MSXKANJI.ROM`, `MSXDOS23.ROM`, `XBASIC21.rom` |
| MSXturboR - Spanish | `KANJI.rom`, `MOONSOUND.rom`, `MSXTRSP.ROM`, `MSXTRMUS.ROM`, `MSXTROPT.ROM`, `MSXTREXTE.ROM`, `MSXKANJIE.rom`, `MSXDOS23.ROM`, `XBASIC21.rom` |
| MSXturboR - Yamaha YIS805-512-TR | `yis805512-trkfn.rom`, `yis805512-trbios.rom`, `yis805512-trfm.rom`, `yis805512-tropt.rom`, `YRM502.ROM`, `yis805512-trext.rom`, `yis805512-trkdr.rom`, `yis805512-trmsxdos23.rom`, `SFG05.rom` |

### ColecoVision (9)

| 기종 폴더 | 롬 파일 |
|---|---|
| COL - Bit Corporation Dina | `czz50-1.rom`, `czz50-2.rom` |
| COL - ColecoVision | `coleco.rom` |
| COL - ColecoVision LOTD | `coleco.rom`, `lotd.rom` |
| COL - ColecoVision w Opcode Memory Extension | `coleco.rom` |
| COL - ColecoVision w Opgrade Module | `coleco.rom` |
| COL - ColecoVision w Super Game Module | `BIOS_XP.ROM` |
| COL - ColecoVision with Opcode Memory Extension | `coleco.rom` |
| COL - Spectravideo SVI-603 Coleco | `SVI603.ROM` |
| COL - Spectravideo SVI-603 Coleco Adapter | `SVI603.ROM` |

### SEGA (SG-1000 등) (7)

| 기종 폴더 | 롬 파일 |
|---|---|
| SEGA - SC-3000 | - |
| SEGA - Sega SC-3000 | - |
| SEGA - Sega SF-7000 | `SEGA - SF-7000/sf7000.rom` |
| SEGA - Sega SG-1000 | - |
| SEGA - SF-7000 | `sf7000.rom` |
| SEGA - SG-1000 | - |
| SEGA - Tsukuda Original Othello Multivision | `omvbios.rom` |

### Spectravideo (SVI) (5)

| 기종 폴더 | 롬 파일 |
|---|---|
| SVI - Spectravideo SVI-318 | `svi318.rom` |
| SVI - Spectravideo SVI-328 | `svi328.rom` |
| SVI - Spectravideo SVI-328 80 Column | `svi806.rom`, `svi328a.rom` |
| SVI - Spectravideo SVI-328 80 Swedish | `svi806se.rom`, `svi328a.rom` |
| SVI - Spectravideo SVI-328 MK2 | `svi328a.rom` |
