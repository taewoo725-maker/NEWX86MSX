# made in Kim.T.W. 수정일 : 2026-12-18
# Driver block I2CHID_AMD definition (read by tools\build_drv.ps1). AMD laptop I2C-HID touchpad: ACPI controller names AMDI0010..AMDI0019 (BLOCK.INI Ids takes up to 8 names)
@{
    Name = 'I2CHID_AMD'
    Crate = 'drv-i2chid-amd-v1'
    Bin = 'I2CHID_AMD_v1'
    Class = 'TOUCH'
    Ids = 'ACPI:AMDI0010,ACPI:AMDI0011,ACPI:AMDI0012,ACPI:AMDI0013,ACPI:AMDI0014,ACPI:AMDI0015,ACPI:AMDI0018,ACPI:AMDI0019'
    Data = @()
    Protected = 0
    Source = 'frozen built-in AMD I2C-HID touchpad path (hal uefi_i2ctp.rs + tpcore.rs, 2026-12-18 on top of 4cb55aba; laptop #1 Lenovo V14-ARE ELAN 04F3:0400 addr 0x15 INT pin 89 ran 476 reports 0 errors on the IO core); not yet run as a block on real hardware'
}
