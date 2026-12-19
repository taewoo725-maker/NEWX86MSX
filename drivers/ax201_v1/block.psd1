# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 AX201 (tools\build_drv.ps1 이 읽음). Data= 순서는 src\abi.rs 의 DATA 와 같아야 한다 (시험이 확인)
@{
    Name = 'AX201'
    Crate = 'drv-ax201-v1'
    Bin = 'AX201_v1'
    Class = 'WIFI'
    Ids = '8086:02F0,8086:06F0,8086:34F0,8086:3DF0,8086:4DF0,8086:43F0,8086:A0F0'
    Data = @('iwlwifi-QuZ-a0-hr-b0-77.ucode', 'LICENCE.iwlwifi_firmware.txt')
    Use = @('*=iwlwifi-QuZ-a0-hr-b0-77.ucode')
    Protected = 0
    Source = 'frozen iwl driver from commit 4cb55aba (AX201 not yet on real hardware; only QuZ firmware in the folder)'
}
