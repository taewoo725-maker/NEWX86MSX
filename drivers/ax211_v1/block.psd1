# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 AX211 (tools\build_drv.ps1 이 읽음). Data= 순서는 src\abi.rs 의 DATA 와 같아야 한다 (시험이 확인)
@{
    Name = 'AX211'
    Crate = 'drv-ax211-v1'
    Bin = 'AX211_v1'
    Class = 'WIFI'
    Ids = '8086:7AF0,8086:7F70,8086:51F0,8086:54F0,8086:7A70,8086:51F1,8086:7E40'
    Data = @('iwlwifi-so-a0-gf-a0-89.ucode', 'iwlwifi-so-a0-gf-a0.pnvm', 'iwlwifi-ma-b0-gf-a0-89.ucode', 'iwlwifi-ma-b0-gf-a0.pnvm', 'LICENCE.iwlwifi_firmware.txt')
    Use = @('8086:7E40=iwlwifi-ma-b0-gf-a0-89.ucode+iwlwifi-ma-b0-gf-a0.pnvm', '*=iwlwifi-so-a0-gf-a0-89.ucode+iwlwifi-so-a0-gf-a0.pnvm')
    Protected = 0
    Source = 'frozen iwl driver from commit 4cb55aba (7E40 = laptop #0 LG gram, working since 752329f7 1217x; so 51F0/7AF0 not yet on real hardware)'
}
