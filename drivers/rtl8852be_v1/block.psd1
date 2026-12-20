# made in Kim.T.W. 수정일 : 2026-12-19
# 블록 정의 RTL8852BE (tools\build_drv.ps1 이 읽음). 자료 파일 순서가 약속: 0 = rtw8852b_fw-2.bin (펌웨어 묶음, linux-firmware), 1 = 펌웨어 허가 글.
@{
    Name      = 'RTL8852BE'
    Crate     = 'drv-rtl8852be-v1'
    Bin       = 'RTL8852BE_v1'
    Class     = 'WIFI'
    Ids       = '10EC:B852,10EC:B85B'
    Data      = @('RTW89\rtw8852b_fw-2.bin', 'RTW89\LICENCE.rtlwifi_firmware.txt')
    Protected = 0
    Source    = 'new rtw89 block (Linux rtw89 GPL-2.0 OR BSD-3-Clause, BSD-3-Clause taken): stage 1 only - power on, PCIe pre-init, H2C/FWDL firmware download, efuse; scan/connect not yet; no real RTL8852BE run yet'
}
