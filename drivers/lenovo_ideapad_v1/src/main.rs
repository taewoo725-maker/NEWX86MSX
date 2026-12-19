// made in Kim.T.W. 수정일 : 2026-12-19
//! BIN 진입점 (UEFI PE 로 빌드되어 .DRV 가 된다). 호스트에서는 표만 만들어 본다.
#![cfg_attr(target_os = "uefi", no_std)]
#![cfg_attr(target_os = "uefi", no_main)]

#[cfg(target_os = "uefi")]
mod pe {
    static TABLE: drv_lenovo_ideapad_v1::abi::Table = drv_lenovo_ideapad_v1::abi::table();

    /// 진입점 (링커가 이미지의 시작 주소로 쓰는 이름)
    #[unsafe(export_name = "efi_main")]
    pub extern "efiapi" fn efi_main(magic: u64, host_abi: u64) -> usize {
        drv_lenovo_ideapad_v1::abi::entry(&TABLE, magic, host_abi)
    }

    #[panic_handler]
    fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
        drv_lenovo_ideapad_v1::abi::panic_note(info);
        loop {
            core::hint::spin_loop();
        }
    }
}

#[cfg(not(target_os = "uefi"))]
fn main() {
    let _ = drv_lenovo_ideapad_v1::abi::table();
}
