# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 RTL8168 (tools\build_drv.ps1 이 읽음). 자료 파일 없음.
@{
    Name = 'RTL8168'
    Crate = 'drv-rtl8168-v1'
    Bin = 'RTL8168_v1'
    Class = 'LAN'
    Ids = '10EC:8168,10EC:8136'
    Data = @()
    Protected = 0
    Source = 'frozen nic-pci driver (nic-pci rtl.rs 8168 branch + chips.rs + desc.rs (commit 4cb55aba state)); not yet proven on real hardware, built-in driver stays as same-boot fallback'
}
