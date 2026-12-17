// made in Kim.T.W. 수정일 : 2026-12-08
//! 스크린샷(PNG)·소리 저장(WAV) 파일 쓰기 (U-9) — UI(2차)가 단축키·메뉴에 연결하는 호출 모음.
//!
//! 내용 만들기는 `msx_core::capture`(9.0.23 `fe_state.inc` 와 바이트까지 같음), 여기는 **다음 빈 이름 찾기 + 쓰기**:
//! 9.0.23 `next_free_name(dir, "X86MSX_", ext)` = `폴더\X86MSX_0001.ext` 부터 없는 첫 이름(최대 9999).
//! 쓰는 길은 하나로 모았다 — `usbmenu::Vol`(넘겨받은 USB 서비스든 펌웨어 볼륨이든): 옵트인 없이 기본으로 쓰고, 기록 폴더는 없으면 만든다
//! (넘겨받은 USB: `io-svc` `auto_dir`, 펌웨어 길: 펌웨어 파일 쓰기가 폴더를 만듦). 실패는 이유와 함께 화면 알림 띠(`shell::wnote`)로 알린다.

use crate::usbmenu::{SaveRes, Vol};
use msx_core::capture;
use shell::wnote::{Fail, What};

/// 쓸 곳: 볼륨(넘겨받은 USB 또는 펌웨어 볼륨), `tsc_hz`, 서비스 응답 `scratch`
pub struct Sink<'a> {
    pub st: &'a mut dyn Vol,
    pub tsc_hz: u64,
    pub scratch: &'a mut [u8],
    /// 있으면 뒤에서 쓴다 (MSX 가 안 서게). 앞의 저장이 아직이면 바로 씀
    pub bg: Option<&'a mut crate::stsave::StSave>,
}

impl Sink<'_> {
    fn exists(&mut self, path: &str) -> bool {
        crate::usbmenu::file_size(self.st, self.tsc_hz, self.scratch, path).is_some()
    }

    fn write(&mut self, what: What, path: &str, data: &[u8]) -> SaveRes {
        if let Some(j) = self.bg.as_deref_mut()
            && j.start_capture(&mut *self.st, self.tsc_hz, path, data, what)
        {
            return SaveRes::Saved; // 진짜 결과는 쓰기가 끝나면 알린다
        }
        let r = self.st.save_big(self.tsc_hz, path, data, self.scratch);
        r.report(what, path);
        r
    }
}

/// `폴더/X86MSX_NNNN.확장자` 중 없는 첫 이름에 `data` 를 쓴다. 돌려줌 = 결과 글(`tr(S::Saved)` 면 성공). 쓴 이름은 `name_out` 에(`Some(길이)`)
/// 이름이 없거나 만들 수 없으면 `what` 으로 실패 알림을 올린다
pub fn save_numbered(
    sink: &mut Sink<'_>,
    what: What,
    dir: &str,
    ext: &str,
    data: &[u8],
    name_out: &mut [u8; 64],
) -> (&'static str, Option<usize>) {
    for k in 1..10000u32 {
        let Some(n) = capture::numbered_name(dir, ext, k, name_out) else {
            return (failed(what, Fail::Path), None);
        };
        let Ok(p) = core::str::from_utf8(&name_out[..n]) else {
            return (failed(what, Fail::Path), None);
        };
        if !sink.exists(p) {
            let r = sink.write(what, p, data);
            return (r.text(), Some(n));
        }
    }
    (failed(what, Fail::Other), None) // 9999 개가 모두 찼다
}

/// 쓰기 전 단계(화면·표본을 파일 꼴로 바꾸기)가 실패했을 때: 알림을 올리고 실패 글
fn failed(what: What, f: Fail) -> &'static str {
    shell::wnote::post(what, f);
    crate::bootlog::diag_warn(format_args!(
        "capture failed before writing: {} ({})",
        what.name(),
        f.name()
    ));
    f.text()
}

/// 소리 저장 끝내기: `rec`(쌓은 표본)·`buf`(44 바이트 머리 자리 + 표본) → `Audio/X86MSX_NNNN.wav`
pub fn audio_finish(
    sink: &mut Sink<'_>,
    rec: &capture::WavRec,
    buf: &mut [u8],
    name_out: &mut [u8; 64],
) -> (&'static str, Option<usize>) {
    let len = rec.finish(buf);
    save_numbered(
        sink,
        What::Audio,
        capture::AUDIO_DIR,
        capture::AUDIO_EXT,
        &buf[..len],
        name_out,
    )
}

/// `.mid` 녹음기 저장 (E-18, 9.0.23 `midi_flush`): SMF `data` → `Audio/MIDI_NNNN.mid` 중 없는 첫 이름 (9.0.23 `next_free_name("Audio", "MIDI_", ".mid")`)
pub fn midi_finish(
    sink: &mut Sink<'_>,
    data: &[u8],
    name_out: &mut [u8; 64],
) -> (&'static str, Option<usize>) {
    for k in 1..10000u32 {
        let Some(n) = msx_core::mididev::rec_name(k, name_out) else {
            return (failed(What::Audio, Fail::Path), None);
        };
        let Ok(p) = core::str::from_utf8(&name_out[..n]) else {
            return (failed(What::Audio, Fail::Path), None);
        };
        if !sink.exists(p) {
            let r = sink.write(What::Audio, p, data);
            return (r.text(), Some(n));
        }
    }
    (failed(What::Audio, Fail::Other), None)
}

/// 영상 녹화 끝내기: `v`(쌓은 AVI)·`buf`(머리 512 + 덩이들 + 끝 색인 자리) → `Video/X86MSX_NNNN.avi`. 한 장도 없으면 실패 글.
/// 한 번에 쓰는 한도는 서비스 모음 버퍼(`io_boot::STAGE` 32 MiB)이므로 녹화 버퍼는 그 안으로.
pub fn video_finish(
    sink: &mut Sink<'_>,
    v: &mut msx_core::vidrec::VidRec,
    buf: &mut [u8],
    name_out: &mut [u8; 64],
) -> (&'static str, Option<usize>) {
    let Some(n) = v.finish(buf) else {
        return (failed(What::Video, Fail::Other), None);
    };
    save_numbered(
        sink,
        What::Video,
        msx_core::vidrec::DIR,
        msx_core::vidrec::EXT,
        &buf[..n],
        name_out,
    )
}
