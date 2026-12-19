# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 LENOVO_IDEAPAD (tools\build_drv.ps1 이 읽음). 종류 BOARD: Ids 는 PCI 번호가 아니라 SMBIOS·하위 회사 글이다 (drvmgr::board::ids_score).
@{
    Name = 'LENOVO_IDEAPAD'
    Crate = 'drv-lenovo-ideapad-v1'
    Bin = 'LENOVO_IDEAPAD_v1'
    Class = 'BOARD'
    Ids = 'SMBIOS:LENOVO:80TV*'
    Data = @()
    Protected = 0
    Source = 'frozen from commit 5f13b9ba direct_off_machine (17AA) + wifi ath10k ec_wifi_on (QCA9377 17AA:0901); needs real-hardware recheck'
}
