# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 AX200 (tools\build_drv.ps1 이 읽음). Data= 순서는 src\abi.rs 의 DATA 와 같아야 한다 (시험이 확인)
@{
    Name = 'AX200'
    Crate = 'drv-ax200-v1'
    Bin = 'AX200_v1'
    Class = 'WIFI'
    Ids = '8086:2723'
    Data = @('iwlwifi-cc-a0-77.ucode', 'LICENCE.iwlwifi_firmware.txt')
    Use = @('*=iwlwifi-cc-a0-77.ucode')
    Protected = 0
    Source = 'frozen iwl driver from commit 4cb55aba (AX200 not yet on real hardware)'
}
