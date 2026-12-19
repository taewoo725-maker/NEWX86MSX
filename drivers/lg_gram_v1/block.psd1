# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 LG_GRAM (tools\build_drv.ps1 이 읽음). 종류 BOARD: Ids 는 PCI 번호가 아니라 SMBIOS·하위 회사 글이다 (drvmgr::board::ids_score).
@{
    Name = 'LG_GRAM'
    Crate = 'drv-lg-gram-v1'
    Bin = 'LG_GRAM_v1'
    Class = 'BOARD'
    Ids = 'SMBIOS:LG Electronics,SUB:1854:*'
    Data = @()
    Protected = 0
    Source = 'frozen from commit 5f13b9ba direct_off_machine (1854) + heat_guard (LG gram 16Z90S real hardware 2026-12-17/18)'
}
