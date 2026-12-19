# made in Kim.T.W. 수정일 : 2026-12-18
# 드라이버 블록 QCA9377 정의 (tools\build_drv.ps1 이 읽음). 자료 파일 이름은 펌웨어 폴더(무선랜에 관한 모든것\펌웨어) 기준 — 블록 폴더 안에도 같은 하위 폴더(ATH10K\)로 들어간다.
# 순서가 약속: 0 = firmware-6.bin, 1 = board-2.bin (드라이버가 이 둘만 씀), 그 뒤는 펌웨어 허가 글.
@{
    Name      = 'QCA9377'
    Crate     = 'drv-qca9377-v1'
    Bin       = 'QCA9377_v1'
    Class     = 'WIFI'
    Ids       = '168C:0042'
    Data      = @('ATH10K\firmware-6.bin', 'ATH10K\board-2.bin', 'ATH10K\LICENCE.atheros_firmware.txt', 'ATH10K\LICENSE.QualcommAtheros_ath10k.txt', 'ATH10K\notice_ath10k_firmware-6.txt')
    Protected = 0
    Source    = 'frozen built-in ath10k driver as of 2026-12-18 (aa8cb281 and later, company PC #2 Lenovo 80TV 12/17)'
}
