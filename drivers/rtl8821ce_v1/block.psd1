# made in Kim.T.W. 수정일 : 2026-12-18
# 드라이버 블록 RTL8821CE 정의 (tools\build_drv.ps1 이 읽음)
@{
    Name      = 'RTL8821CE'
    Crate     = 'drv-rtl8821ce-v1'
    Bin       = 'RTL8821CE_v1'
    Class     = 'WIFI'
    Ids       = '10EC:C821'
    Data      = @('rtw8821c_fw.bin', 'rtw8821c_phy.bin')
    Protected = 0
    Source    = 'frozen built-in rtw driver (rust/crates/wifi rtw*.rs) at commit 4cb55aba, 2026-12-18 (this block not yet run on a real RTL8821CE)'
}
