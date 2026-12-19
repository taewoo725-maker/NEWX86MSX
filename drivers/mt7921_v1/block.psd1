# made in Kim.T.W. 수정일 : 2026-12-18
# 드라이버 블록 MT7921 — tools\build_drv.ps1 -Block MT7921 이 읽는다.
# 자료 파일은 펌웨어 폴더의 MT7921\ 아래에 있다: 빌드 앞에 블록 폴더(블록\WIFI\MT7921\)에 같은 이름으로 미리 복사해 둔다
# (build_drv.ps1 은 블록 폴더에 이미 있으면 건너뛰고, 지문은 블록 폴더의 파일로 잰다). 순서 = 드라이버의 파일 번호 (0 패치, 1 RAM, 2 사용 허락).
@{
    Name = 'MT7921'
    Crate = 'drv-mt7921-v1'
    Bin = 'MT7921_v1'
    Class = 'WIFI'
    Ids = '14C3:7961,14C3:0608'
    Data = @('WIFI_MT7961_patch_mcu_1_2_hdr.bin', 'WIFI_RAM_CODE_MT7961_1.bin', 'LICENCE.mediatek.txt')
    Use = @('*=WIFI_MT7961_patch_mcu_1_2_hdr.bin+WIFI_RAM_CODE_MT7961_1.bin')
    Protected = 0
    Source = 'frozen built-in mt7921 driver (mt7921.rs/mt7921_mcu.rs of 5fbad5f8, dev.rs as of 2026-12-18), not yet tested on real hardware'
}
