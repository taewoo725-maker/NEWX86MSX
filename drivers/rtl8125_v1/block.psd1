# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 RTL8125 (tools\build_drv.ps1 이 읽음). 자료 파일 없음.
@{
    Name = 'RTL8125'
    Crate = 'drv-rtl8125-v1'
    Bin = 'RTL8125_v1'
    Class = 'LAN'
    Ids = '10EC:8125,10EC:3000'
    Data = @()
    Protected = 0
    Source = 'frozen nic-pci driver (nic-pci rtl.rs 8125 branch + chips.rs + desc.rs (commit 4cb55aba state)); not yet proven on real hardware, built-in driver stays as same-boot fallback'
}
