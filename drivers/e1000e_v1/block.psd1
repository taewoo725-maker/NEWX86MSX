# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 E1000E (tools\build_drv.ps1 이 읽음). 자료 파일 없음.
@{
    Name = 'E1000E'
    Crate = 'drv-e1000e-v1'
    Bin = 'E1000E_v1'
    Class = 'LAN'
    Ids = '8086:10D3,8086:10F6,8086:150C'
    Data = @()
    Protected = 0
    Source = 'frozen nic-pci driver (nic-pci e1000.rs 82574 branch + chips.rs + desc.rs (commit 4cb55aba state)); not yet proven on real hardware, built-in driver stays as same-boot fallback'
}
