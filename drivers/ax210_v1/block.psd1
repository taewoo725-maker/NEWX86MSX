# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 AX210 (tools\build_drv.ps1 이 읽음). Data= 순서는 src\abi.rs 의 DATA 와 같아야 한다 (시험이 확인)
@{
    Name = 'AX210'
    Crate = 'drv-ax210-v1'
    Bin = 'AX210_v1'
    Class = 'WIFI'
    Ids = '8086:2725'
    Data = @('iwlwifi-ty-a0-gf-a0-89.ucode', 'iwlwifi-ty-a0-gf-a0.pnvm', 'LICENCE.iwlwifi_firmware.txt')
    Use = @('*=iwlwifi-ty-a0-gf-a0-89.ucode+iwlwifi-ty-a0-gf-a0.pnvm')
    Protected = 0
    Source = 'frozen iwl driver from commit 4cb55aba (AX210 not yet on real hardware)'
}
