# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 E1000 (tools\build_drv.ps1 이 읽음). 자료 파일 없음.
@{
    Name = 'E1000'
    Crate = 'drv-e1000-v1'
    Bin = 'E1000_v1'
    Class = 'LAN'
    Ids = '8086:100E,8086:100F'
    Data = @()
    Protected = 0
    Source = 'frozen nic-pci driver (nic-pci e1000.rs 8254x branch + chips.rs + desc.rs (commit 4cb55aba state)); not yet proven on real hardware, built-in driver stays as same-boot fallback'
}
