// made in Kim.T.W. 수정일 : 2026-12-05
//! 파일 고르기 창의 폴더 목록을 **창을 띄운 채** 채우기.
//!
//! - 적어 둔 목록([`shell::dircache`])이 있으면 부탁 없이 바로 채운다([`cached`]).
//! - 넘겨받은 USB: 목록 조각을 걸어 두고 기다리지 않는다([`crate::pickio`]).
//! - 펌웨어 길(맡길 코어 없음): 펌웨어는 메인 코어에서만 부를 수 있어 MSX 한 프레임 뒤마다 한 조각씩 읽는다.
//!   USB 를 뺐다 꽂은 것을 알 수 없으므로 목록을 적어 두지 않는다.

use crate::pickio::{self, Ans, Ask};
use crate::usbmenu::{self, Vol};
use io_svc::{PostError, status};
use shell::dircache::Cache;
use shell::menu::{self, Listing};
use shell::toolwin::Txt;

/// 한 걸음의 결과
pub enum Step {
    Wait,
    Done,
    Fail,
}

/// 채우는 중인 폴더 하나
pub struct Load {
    dir: Txt<{ io_svc::PATH_MAX }>,
    vol: usize,
    skip: u32,
    ticket: Option<u32>,
    /// 첫 조각을 부탁할 때의 바뀜 번호와 USB 빠짐·꽂힘 세대
    stamp: u64,
    media: u32,
}

fn key(vol: usize, dir: &str) -> u64 {
    shell::typecache::key(vol, dir, "")
}

/// 적어 둔 목록이 아직 맞으면 `l` 을 채우고 `true`
pub fn cached(st: &mut dyn Vol, cache: &mut Cache, dir: &str, l: &mut Listing) -> bool {
    let vol = st.vol_cur();
    let Some(u) = st.storage() else { return false };
    let there = if usbmenu::read_only_path(dir) {
        u.second_present()
    } else {
        u.stick_present()
    };
    cache.sync_media(u.media_gen());
    if !there {
        return false;
    }
    let k = key(vol, dir);
    let now = u.client().change_count();
    let Some((data, stamp)) = cache.get(k) else {
        return false;
    };
    if u.client().changed_since(stamp, io_svc::dir_hash(dir)) {
        cache.remove(k);
        return false;
    }
    l.fill(data);
    cache.restamp(k, now);
    true
}

/// 다시 읽기(F4): 적어 둔 것을 잊는다
pub fn forget(st: &dyn Vol, cache: &mut Cache, dir: &str) {
    cache.remove(key(st.vol_cur(), dir));
}

impl Load {
    pub fn new(vol: usize, dir: &str) -> Self {
        Self {
            dir: Txt::from(dir),
            vol,
            skip: 0,
            ticket: None,
            stamp: 0,
            media: 0,
        }
    }

    /// 한 걸음 (기다리지 않음). `after_frame` = 펌웨어 길에서 지금 한 조각을 읽어도 되는가
    pub fn step(
        &mut self,
        st: &mut dyn Vol,
        tsc_hz: u64,
        scratch: &mut [u8],
        cache: &mut Cache,
        l: &mut Listing,
        after_frame: bool,
    ) -> Step {
        if st.vol_cur() != self.vol {
            return Step::Fail;
        }
        let dir = self.dir;
        let dir = dir.as_str();
        let present = st.storage().map(|u| {
            if usbmenu::read_only_path(dir) {
                u.second_present()
            } else {
                u.stick_present()
            }
        });
        let Some(present) = present else {
            // 펌웨어 길: 한 조각
            if !after_frame {
                return Step::Wait;
            }
            let Some((count, used, more)) = st.list_from(tsc_hz, dir, self.skip, scratch) else {
                return if self.skip == 0 {
                    self.fail(cache, None)
                } else {
                    Step::Done
                };
            };
            return if self.take(l, &scratch[..used.min(scratch.len())], count, more) {
                Step::Wait
            } else {
                Step::Done
            };
        };
        if !present {
            cache.abort();
            usbmenu::read_failed("folder read", dir, None, false);
            return Step::Fail;
        }
        let Some(u) = st.storage() else {
            return Step::Fail;
        };
        let Some(ticket) = self.ticket else {
            if self.skip == 0 {
                (self.stamp, self.media) = (u.client().change_count(), u.media_gen());
                cache.sync_media(self.media);
                cache.begin();
            }
            return match pickio::post(
                u,
                Ask::List {
                    path: dir,
                    skip: self.skip,
                },
            ) {
                Ok(t) => {
                    self.ticket = Some(t);
                    Step::Wait
                }
                Err(PostError::Busy) => Step::Wait,
                Err(PostError::TooBig) => self.fail(cache, None),
            };
        };
        match pickio::poll(ticket, tsc_hz) {
            Ans::Wait => Step::Wait,
            Ans::Gone
            | Ans::Done {
                status: status::BUSY,
                ..
            } => {
                self.ticket = None;
                Step::Wait
            }
            Ans::Done {
                status: status::OK,
                value,
            } => {
                self.ticket = None;
                if u.media_gen() != self.media {
                    self.skip = 0; // 읽는 사이 USB 가 바뀜: 처음부터
                    return Step::Wait;
                }
                let (count, more, used) = (
                    (value & 0xFFFF) as u32,
                    value & 0x1_0000 != 0,
                    (value >> 32) as usize,
                );
                let data = pickio::data();
                let data = &data[..used.min(data.len())];
                cache.push(data);
                if self.take(l, data, count, more) {
                    return Step::Wait;
                }
                cache.commit(key(self.vol, dir), self.stamp);
                Step::Done
            }
            Ans::Done { status, .. } => self.fail(cache, Some(status)),
        }
    }

    /// 조각 하나를 담는다. 더 읽어야 하면 `true`
    fn take(&mut self, l: &mut Listing, data: &[u8], count: u32, more: bool) -> bool {
        if self.skip == 0 {
            l.fill(data);
        } else {
            l.fill_more(data);
        }
        self.skip += count;
        more && count > 0 && (self.skip as usize) < menu::BIG_ENTRIES
    }

    fn fail(&self, cache: &mut Cache, st: Option<u8>) -> Step {
        cache.abort();
        usbmenu::read_failed("folder read", self.dir.as_str(), st, true);
        Step::Fail
    }
}
