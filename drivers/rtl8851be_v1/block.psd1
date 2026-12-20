# made in Kim.T.W. 수정일 : 2026-12-20
# 블록 정의 RTL8851BE (tools\build_drv.ps1 이 읽음). 자료 파일 순서가 약속: 0 = rtw8851b_fw.bin (펌웨어 묶음, linux-firmware), 1 = 펌웨어 허가 글.
@{
    Name      = 'RTL8851BE'
    Crate     = 'drv-rtl8851be-v1'
    Bin       = 'RTL8851BE_v1'
    Class     = 'WIFI'
    Ids       = '10EC:B851'
    Data      = @('RTW89\rtw8851b_fw.bin', 'RTW89\LICENCE.rtlwifi_firmware.txt')
    Protected = 0
    Source    = 'new rtw89 block (Linux rtw89 GPL-2.0 OR BSD-3-Clause, BSD-3-Clause taken): copy-and-fix of the RTL8852BE block: power on, PCIe, firmware download, efuse, BB/RF tables, channel, scan, connect, RFK (RCK/DACK/RX DCK/IQK), capped TX power; no DPK/TSSI; no real RTL8851BE run yet, only a fake chip'
}
