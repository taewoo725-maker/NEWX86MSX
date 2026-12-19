# made in Kim.T.W. 수정일 : 2026-12-18
# 드라이버 블록 QCA6174 정의 (tools\build_drv.ps1 이 읽음). 자료 파일 이름은 펌웨어 폴더(무선랜에 관한 모든것\펌웨어) 기준 — 블록 폴더 안에도 같은 하위 폴더(ATH10K\)로 들어간다.
# 순서가 약속: 0 = firmware-6.bin, 1 = board-2.bin (드라이버가 이 둘만 씀), 그 뒤는 펌웨어 허가 글.
# 주의: 펌웨어 폴더의 ATH10K 파일은 QCA9377 용(WLAN.TF, 보드 항목 device=0042 만)이다 — 붙박이 드라이버가 QCA6174 에도 같은 파일을 쓰므로 얼린 판도 같게 둔다.
#       QCA6174 실기에서는 보드 항목이 없어 켜기가 실패할 것 (QCA6174 hw3.0 파일이 생기면 _v2 블록에서 바꾼다).
@{
    Name      = 'QCA6174'
    Crate     = 'drv-qca6174-v1'
    Bin       = 'QCA6174_v1'
    Class     = 'WIFI'
    Ids       = '168C:003E,168C:0041'
    Data      = @('ATH10K\firmware-6.bin', 'ATH10K\board-2.bin', 'ATH10K\LICENCE.atheros_firmware.txt', 'ATH10K\LICENSE.QualcommAtheros_ath10k.txt', 'ATH10K\notice_ath10k_firmware-6.txt')
    Protected = 0
    Source    = 'frozen built-in ath10k driver as of 2026-12-18 (same code as QCA9377_v1; no QCA6174 real-hardware run yet)'
}
