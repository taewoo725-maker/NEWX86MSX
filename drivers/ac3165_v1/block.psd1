# made in Kim.T.W. 수정일 : 2026-12-18
# 드라이버 블록 AC3165 정의 (tools\build_drv.ps1 이 읽음). 자료 파일은 무선랜에 관한 모든것\펌웨어\IWLWIFI\ 에서 블록 폴더로 미리 옮겨 둔다 (보고서 참조)
@{
    Name = 'AC3165'
    Crate = 'drv-ac3165-v1'
    Bin = 'AC3165_v1'
    Class = 'WIFI'
    Ids = '8086:3165,8086:3166'
    Data = @('iwlwifi-7265D-29.ucode', 'LICENCE.iwlwifi_firmware.txt')
    Use = @('*=iwlwifi-7265D-29.ucode')
    Protected = 0
    Source = 'frozen built-in iwl7 driver (Intel AC 3165/7265D, 7000 family) from 2026-12-18 on top of commit 4cb55aba, not yet run on real hardware'
}
