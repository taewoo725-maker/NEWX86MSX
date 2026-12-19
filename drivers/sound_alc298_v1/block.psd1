# made in Kim.T.W. 수정일 : 2026-12-18
# 블록 정의 ALC298 (tools\build_drv.ps1 이 읽음). 코덱 10EC:0298 의 스피커 앰프 13 기종 (LG gram·Galaxy Book) — 자료 파일 없음
@{
    Name = 'ALC298'
    Crate = 'drv-sound-alc298-v1'
    Bin = 'ALC298_v1'
    Class = 'SOUND'
    Ids = '10EC:0298'
    Data = @()
    Protected = 0
    Source = 'frozen ALC298 amp table from commit 1cdbff1e (usbfix-1217i; only 1854:051E heard on real hardware, the other 12 SSIDs are Linux values)'
}
