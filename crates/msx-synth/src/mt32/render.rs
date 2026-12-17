// made in Kim.T.W. 수정일 : 2026-11-28
//! 렌더링 — `Synth.cpp` 의 `RendererImpl<IntSample>` (정수 표본): MIDI 사건을 시각에 맞춰 넣으며 DAC 열(32 kHz)을 만든다.

use super::core::*;
use super::midi::MidiQueue;
use super::reverb::clip_sample_ex;

pub const DAC_NICE: u8 = 0;
pub const DAC_PURE: u8 = 1;
pub const DAC_GENERATION1: u8 = 2;
pub const DAC_GENERATION2: u8 = 3;

/// DAC 출력 열 여섯 개 (`DACOutputStreams<Bit16s>`)
pub struct Streams<'a> {
    pub non_reverb_left: &'a mut [i16],
    pub non_reverb_right: &'a mut [i16],
    pub reverb_dry_left: &'a mut [i16],
    pub reverb_dry_right: &'a mut [i16],
    pub reverb_wet_left: &'a mut [i16],
    pub reverb_wet_right: &'a mut [i16],
}

fn mute(buf: &mut [i16]) {
    for v in buf.iter_mut() {
        *v = 0;
    }
}

impl Core {
    /// `produceLA32Output`
    fn produce_la32_output(&self, buf: &mut [i16]) {
        match self.dac_input_mode {
            DAC_GENERATION2 => {
                for v in buf.iter_mut() {
                    let x = i32::from(*v);
                    *v = ((x & 0x8000) | ((x << 1) & 0x7FFE) | ((x >> 14) & 0x0001)) as i16;
                }
            }
            DAC_NICE => {
                for v in buf.iter_mut() {
                    *v = clip_sample_ex(i32::from(*v) << 1);
                }
            }
            _ => {}
        }
    }

    /// `convertSamplesToOutput`
    fn convert_samples_to_output(&self, buf: &mut [i16]) {
        if self.dac_input_mode == DAC_GENERATION1 {
            for v in buf.iter_mut() {
                let x = i32::from(*v);
                *v = ((x & 0x8000) | ((x << 1) & 0x7FFE)) as i16;
            }
        }
    }

    /// `RendererImpl::produceStreams` — `len` 표본을 `st` 의 `pos` 부터 쓴다
    fn produce_streams(&mut self, st: &mut Streams, pos: usize, len: usize) {
        if self.activated {
            let r = pos..pos + len;
            mute(&mut st.non_reverb_left[r.clone()]);
            mute(&mut st.non_reverb_right[r.clone()]);
            mute(&mut st.reverb_dry_left[r.clone()]);
            mute(&mut st.reverb_dry_right[r.clone()]);
            for i in 0..PARTIAL_COUNT {
                if self.partial_should_reverb(i) {
                    self.partial_produce_output_dispatch(i, &mut st.reverb_dry_left[r.clone()], &mut st.reverb_dry_right[r.clone()], len);
                } else {
                    self.partial_produce_output_dispatch(i, &mut st.non_reverb_left[r.clone()], &mut st.non_reverb_right[r.clone()], len);
                }
            }
            self.produce_la32_output(&mut st.reverb_dry_left[r.clone()]);
            self.produce_la32_output(&mut st.reverb_dry_right[r.clone()]);
            if self.reverb_mode.is_some() {
                self.reverb.process(
                    &st.reverb_dry_left[r.clone()],
                    &st.reverb_dry_right[r.clone()],
                    &mut st.reverb_wet_left[r.clone()],
                    &mut st.reverb_wet_right[r.clone()],
                    len,
                );
                self.convert_samples_to_output(&mut st.reverb_wet_left[r.clone()]);
                self.convert_samples_to_output(&mut st.reverb_wet_right[r.clone()]);
            } else {
                mute(&mut st.reverb_wet_left[r.clone()]);
                mute(&mut st.reverb_wet_right[r.clone()]);
            }
            self.produce_la32_output(&mut st.non_reverb_left[r.clone()]);
            self.convert_samples_to_output(&mut st.non_reverb_left[r.clone()]);
            self.produce_la32_output(&mut st.non_reverb_right[r.clone()]);
            self.convert_samples_to_output(&mut st.non_reverb_right[r.clone()]);
            self.convert_samples_to_output(&mut st.reverb_dry_left[r.clone()]);
            self.convert_samples_to_output(&mut st.reverb_dry_right[r.clone()]);
        } else {
            let r = pos..pos + len;
            mute(&mut st.non_reverb_left[r.clone()]);
            mute(&mut st.non_reverb_right[r.clone()]);
            mute(&mut st.reverb_dry_left[r.clone()]);
            mute(&mut st.reverb_dry_right[r.clone()]);
            mute(&mut st.reverb_wet_left[r.clone()]);
            mute(&mut st.reverb_wet_right[r]);
        }
        self.partial_manager_clear_already_outputed();
        self.rendered_sample_count = self.rendered_sample_count.wrapping_add(len as u32);
        self.display_check_updated();
    }

    fn partial_produce_output_dispatch(&mut self, i: usize, left: &mut [i16], right: &mut [i16], len: usize) {
        self.partial_produce_output(i, left, right, len);
    }

    /// `RendererImpl::doRenderStreams`: DAC 표본 `len` 개를 만들며 큐의 사건을 시각에 맞춰 연주한다
    pub fn do_render_streams(&mut self, queue: &mut MidiQueue, st: &mut Streams, len: usize) {
        let mut len = len;
        let mut pos = 0usize;
        while len > 0 {
            let mut this_len = 1usize;
            if self.aborting_poly.is_none() {
                let next_event = queue.peek();
                let samples_to_next_event: i32 = match next_event {
                    Some(ev) => ev.timestamp.wrapping_sub(self.rendered_sample_count) as i32,
                    None => MAX_SAMPLES_PER_RUN as i32,
                };
                if samples_to_next_event > 0 {
                    this_len = if len > MAX_SAMPLES_PER_RUN { MAX_SAMPLES_PER_RUN } else { len };
                    if this_len > samples_to_next_event as usize {
                        this_len = samples_to_next_event as usize;
                    }
                } else if let Some(ev) = next_event {
                    self.queue_nonempty = true;
                    match ev.sysex_off {
                        None => {
                            self.play_msg_now(ev.len_or_msg);
                            if self.aborting_poly.is_none() {
                                queue.drop_event();
                            }
                        }
                        Some(off) => {
                            let data = queue.sysex_data(off, ev.len_or_msg);
                            self.play_sysex_now(data);
                            queue.drop_event();
                        }
                    }
                    self.queue_nonempty = !queue.is_empty();
                }
            }
            self.produce_streams(st, pos, this_len);
            pos += this_len;
            len -= this_len;
        }
    }
}
