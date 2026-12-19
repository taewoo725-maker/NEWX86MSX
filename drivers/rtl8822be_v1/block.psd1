# made in Kim.T.W. 수정일 : 2026-12-18
# 드라이버 블록 RTL8822BE 정의 (tools\build_drv.ps1 이 읽음)
@{
    Name      = 'RTL8822BE'
    Crate     = 'drv-rtl8822be-v1'
    Bin       = 'RTL8822BE_v1'
    Class     = 'WIFI'
    Ids       = '10EC:B822'
    Data      = @('rtw8822b_fw.bin', 'rtw8822b_phy.bin')
    Protected = 0
    Source    = 'frozen built-in rtw driver (rust/crates/wifi rtw*.rs) at commit 4cb55aba, 2026-12-18 (this block not yet run on a real RTL8822BE)'
}
