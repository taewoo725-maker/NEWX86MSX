# made in Kim.T.W. 수정일 : 2026-12-18
# Driver block I2CHID_INTEL definition (read by tools\build_drv.ps1). Intel LPSS I2C-HID touchpad: ACPI names INT33C2, INT33C3, INT3432, INT3433, INT3442..INT3445 (INT3446/INT3447 left out: BLOCK.INI Ids takes up to 8 names)
@{
    Name = 'I2CHID_INTEL'
    Crate = 'drv-i2chid-intel-v1'
    Bin = 'I2CHID_INTEL_v1'
    Class = 'TOUCH'
    Ids = 'ACPI:INT33C2,ACPI:INT33C3,ACPI:INT3432,ACPI:INT3433,ACPI:INT3442,ACPI:INT3443,ACPI:INT3444,ACPI:INT3445'
    Data = @()
    Protected = 0
    Source = 'frozen built-in Intel LPSS I2C-HID touchpad path (hal uefi_i2ctp.rs + tpcore.rs, 2026-12-18 on top of 4cb55aba; laptop #2 Lenovo Kaby Lake-R LPSS 8086:9D60 ELAN 04F3 addr 0x15 worked as built-in at 1218o); not yet run as a block on real hardware'
}
