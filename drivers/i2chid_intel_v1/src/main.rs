// made in Kim.T.W. 수정일 : 2026-12-19
//! 드라이버 파일(`I2CHID_INTEL_v1.DRV`)의 진입점. UEFI 대상(x86_64-unknown-uefi)으로만 실제 내용이 있다.
//!
//! 펌웨어가 실행하는 프로그램이 아니다 — X86MSX 의 적재기가 펼친 뒤 `efi_main` 자리를 `(ENTRY_MAGIC, ABI 판)` 으로 부른다.
//! 첫 인자가 표지가 아니면(펌웨어가 실수로 실행) 아무것도 하지 않고 0 을 돌려준다.
#![cfg_attr(target_os = "uefi", no_std)]
#![cfg_attr(target_os = "uefi", no_main)]

#[cfg(target_os = "uefi")]
mod pe {
    use core::sync::atomic::Ordering;
    use drv_i2chid_intel_v1::abi;

    /// 진입점 (링커가 이미지의 시작 주소로 쓰는 이름)
    #[unsafe(export_name = "efi_main")]
    pub extern "efiapi" fn efi_main(magic: u64, host_abi: u64) -> usize {
        abi::entry(magic, host_abi)
    }

    /// 패닉: 호스트에 글을 남기고 이 드라이버만 멈춘다 (경계를 넘어 풀리지 않는다)
    #[panic_handler]
    fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
        let h = abi::HOST.load(Ordering::Acquire);
        // SAFETY: `open` 이 확인해 둔 호스트 표 (없으면 널)
        if unsafe { abi::host_ok(h) } {
            struct L {
                b: [u8; 160],
                n: usize,
            }
            impl core::fmt::Write for L {
                fn write_str(&mut self, s: &str) -> core::fmt::Result {
                    for &c in s.as_bytes() {
                        if self.n < self.b.len() {
                            self.b[self.n] = c;
                            self.n += 1;
                        }
                    }
                    Ok(())
                }
            }
            let mut l = L { b: [0; 160], n: 0 };
            let _ = core::fmt::Write::write_fmt(&mut l, format_args!("{} panic: {}", drv_i2chid_intel_v1::kind::TAG, info.message()));
            // SAFETY: `host_ok` 로 확인한 호스트 표 (끝까지 산다).
            let api = unsafe { &*h };
            (api.fatal)(api.ctx, l.b.as_ptr(), l.n);
        }
        loop {
            core::hint::spin_loop();
        }
    }
}

#[cfg(not(target_os = "uefi"))]
fn main() {}
