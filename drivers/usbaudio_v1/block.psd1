# made in Kim.T.W. 수정일 : 2026-12-19
# 블록 정의 USBAUDIO (tools\build_drv.ps1 이 읽음). 소리(SOUND) 종류의 USB 변형 — 오디오 클래스(인터페이스 01/02) 재생 장치 준비 (UAC1·UAC2). 자료 파일 없음
@{
    Name = 'USBAUDIO'
    Crate = 'drv-usbaudio-v1'
    Bin = 'USBAUDIO_v1'
    Class = 'SOUND'
    Ids = 'USBCLASS:01/02'
    Data = @()
    Protected = 0
    Source = 'frozen USB Audio Class 1/2 setup logic from 0.5.8 (usb-host uac.rs); isochronous schedule stays in the host. No real USB audio device heard yet (QEMU usb-audio + fixtures only)'
}
