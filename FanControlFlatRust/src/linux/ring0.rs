//! Linux 版不使用 WinRing0 内核驱动，保留空壳以兼容接口。
#![allow(dead_code)]

pub struct Ring0;

impl Ring0 {
    pub fn open() -> Result<Self, String> {
        Err("Linux 版不使用 WinRing0 驱动".to_string())
    }
    pub fn read_msr(&self, _index: u32) -> Option<u64> {
        None
    }
    pub fn write_msr(&self, _index: u32, _value: u64) -> bool {
        false
    }
    pub fn io_read(&self, _port: u16) -> u8 {
        0
    }
    pub fn io_write(&self, _port: u16, _value: u8) {}
    pub fn pci_read(&self, _pci_addr: u32, _reg: u8) -> Option<u32> {
        None
    }
    pub fn pci_write(&self, _pci_addr: u32, _reg: u8, _value: u32) -> bool {
        false
    }
}
