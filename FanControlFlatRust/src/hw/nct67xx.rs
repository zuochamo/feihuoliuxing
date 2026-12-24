use crate::hw::{SensorDump, SType};
use crate::model::{fmt_0_1, fmt_0_2, ControlReading, Reading};
use crate::ring0::Ring0;
use crate::win::{sleep_ms, NamedMutex};

pub const HW_GROUP: &str = "其他";
pub const HW_TYPE: &str = "Super I/O 芯片";

const ADDRESS_REGISTER_OFFSET: u16 = 5;
const DATA_REGISTER_OFFSET: u16 = 6;
const BANK_SELECT_REGISTER: u8 = 0x4E;

const MAX_CHANNELS: usize = 7;

// (value register, half-degree register, half-degree bit, source register, alternate register)
type TempReg = (u16, u16, u8, u16, u16);

struct ChipProfile {
    hw_id: &'static str,
    hw_name: &'static str,
    temp_names: &'static [&'static str],
    temp_regs: &'static [TempReg],
    temp_sources: &'static [i32],
    fan_names: &'static [&'static str],
    control_names: &'static [&'static str],
    fan_count_regs: &'static [u16],
    pwm_output_regs: &'static [u16],
    pwm_command_regs: &'static [u16],
    pwm_mode_regs: &'static [u16],
    voltage_names: &'static [&'static str],
}

const VOLTAGE_NAMES_15: [&str; 15] = [
    "Vcore",
    "Voltage #2",
    "AVCC",
    "+3.3V",
    "Voltage #5",
    "Voltage #6",
    "Voltage #7",
    "+3V Standby",
    "CMOS Battery",
    "CPU Termination",
    "Voltage #11",
    "Voltage #12",
    "Voltage #13",
    "Voltage #14",
    "Voltage #15",
];

const NCT6793D: ChipProfile = ChipProfile {
    hw_id: "/lpc/nct6793d/0",
    hw_name: "Nuvoton NCT6793D",
    temp_names: &[
        "CPU Core",
        "Temperature #1",
        "Temperature #2",
        "Temperature #3",
        "Temperature #4",
        "Temperature #5",
        "Temperature #6",
    ],
    temp_regs: &[
        (0x027, 0, 0, 0x621, 0),
        (0x073, 0x074, 7, 0x100, 0),
        (0x075, 0x076, 7, 0x200, 0x490),
        (0x077, 0x078, 7, 0x300, 0x492),
        (0x079, 0x07A, 7, 0x800, 0x493),
        (0x07B, 0x07C, 7, 0x900, 0x494),
        (0x150, 0x151, 7, 0x622, 0x495),
    ],
    // TemperatureSource enum values from LibreHardwareMonitor's Nct677X.
    temp_sources: &[16, 2, 1, 3, 4, 5, 6],
    fan_names: &["Fan #1", "Fan #2", "Fan #3", "Fan #4", "Fan #5", "Fan #6"],
    control_names: &["Fan #1", "Fan #2", "Fan #3", "Fan #4", "Fan #5", "Fan #6"],
    fan_count_regs: &[0x4B0, 0x4B2, 0x4B4, 0x4B6, 0x4B8, 0x4BA],
    pwm_output_regs: &[0x001, 0x003, 0x011, 0x013, 0x015, 0x017],
    pwm_command_regs: &[0x109, 0x209, 0x309, 0x809, 0x909, 0xA09],
    pwm_mode_regs: &[0x102, 0x202, 0x302, 0x802, 0x902, 0xA02],
    voltage_names: &VOLTAGE_NAMES_15,
};

const NCT6798D: ChipProfile = ChipProfile {
    hw_id: "/lpc/nct6798d/0",
    hw_name: "Nuvoton NCT6798D",
    temp_names: &[
        "PECI 0",
        "CPUTIN",
        "SYSTIN",
        "AUXTIN0",
        "AUXTIN1",
        "AUXTIN2",
        "AUXTIN3",
        "AUXTIN4",
        "TSENSOR",
        "SMBUSMASTER 0",
    ],
    temp_regs: &[
        (0x073, 0x074, 7, 0x100, 0),
        (0x075, 0x076, 7, 0x200, 0x491),
        (0x077, 0x078, 7, 0x300, 0x490),
        (0x079, 0x07A, 7, 0x800, 0x492),
        (0x07B, 0x07C, 7, 0x900, 0x493),
        (0x07D, 0x07E, 7, 0xA00, 0x494),
        (0x4A0, 0x49E, 6, 0xB00, 0x495),
        (0x027, 0, 0, 0x621, 0),
        (0x4A2, 0x4A1, 7, 0xC00, 0x496),
        (0x150, 0x151, 7, 0x622, 0),
    ],
    temp_sources: &[16, 2, 1, 3, 4, 5, 6, 7, 10, 8],
    fan_names: &["Fan #1", "Fan #2", "Fan #3", "Fan #4", "Fan #5", "Fan #6", "Fan #7"],
    control_names: &["Fan #1", "Fan #2", "Fan #3", "Fan #4", "Fan #5", "Fan #6", "Fan #7"],
    fan_count_regs: &[0x4B0, 0x4B2, 0x4B4, 0x4B6, 0x4B8, 0x4BA, 0x4CC],
    pwm_output_regs: &[0x001, 0x003, 0x011, 0x013, 0x015, 0xA09, 0xB09],
    pwm_command_regs: &[0x109, 0x209, 0x309, 0x809, 0x909, 0xA09, 0xB09],
    pwm_mode_regs: &[0x102, 0x202, 0x302, 0x802, 0x902, 0xA02, 0xB02],
    voltage_names: &[
        "Vcore",
        "Voltage #2",
        "AVCC",
        "+3.3V",
        "Voltage #5",
        "Voltage #6",
        "Voltage #7",
        "+3V Standby",
        "CMOS Battery",
        "CPU Termination",
        "Voltage #11",
        "Voltage #12",
        "Voltage #13",
        "Voltage #14",
        "Voltage #15",
        "Voltage #16",
    ],
};

pub struct Nct67xx {
    profile: &'static ChipProfile,
    base: u16,
    saved: [bool; MAX_CHANNELS],
    initial_mode: [u8; MAX_CHANNELS],
    initial_pwm: [u8; MAX_CHANNELS],
    last_written: [f32; MAX_CHANNELS],
}

pub struct NctReadings {
    pub temps: Vec<Reading>,
    pub fans: Vec<Reading>,
    pub controls: Vec<ControlReading>,
    pub control_raw_percent: Vec<f32>,
    pub sensors: Vec<SensorDump>,
}

impl Nct67xx {
    pub fn hw_id(&self) -> &'static str {
        self.profile.hw_id
    }

    pub fn hw_name(&self) -> &'static str {
        self.profile.hw_name
    }

    pub fn detect(r0: &Ring0) -> Option<Self> {
        let _lock = NamedMutex::acquire("Global\\Access_ISABUS.HTP.Method");
        for &port in &[0x2Eu16, 0x4Eu16] {
            r0.io_write(port, 0x87);
            r0.io_write(port, 0x87);
            let id = superio_read(r0, port, 0x20);
            let rev = superio_read(r0, port, 0x21);
            let profile = match (id, rev) {
                (0xD1, 0x21) => &NCT6793D,
                (0xD4, 0x28) | (0xD4, 0x2B) => &NCT6798D,
                _ => {
                    r0.io_write(port, 0xAA);
                    continue;
                }
            };

            superio_write(r0, port, 0x07, 0x0B);
            let read_base = || -> u16 {
                let hi = superio_read(r0, port, 0x60) as u16;
                let lo = superio_read(r0, port, 0x61) as u16;
                (hi << 8) | lo
            };
            let first = read_base();
            sleep_ms(1);
            let second = read_base();
            let mut addr = if first == second { first } else { 0 };
            if addr != 0 {
                let options = superio_read(r0, port, 0x28);
                if options & 0x10 != 0 {
                    superio_write(r0, port, 0x28, options & !0x10);
                }
            } else {
                addr = read_base();
            }
            r0.io_write(port, 0xAA);

            if addr >= 0x100 && (addr & 0xF007) == 0 {
                return Some(Self {
                    profile,
                    base: addr,
                    saved: [false; MAX_CHANNELS],
                    initial_mode: [0; MAX_CHANNELS],
                    initial_pwm: [0; MAX_CHANNELS],
                    last_written: [0.0; MAX_CHANNELS],
                });
            }
            return None;
        }
        None
    }

    fn read(&self, r0: &Ring0, addr: u16) -> u8 {
        r0.io_write(self.base + ADDRESS_REGISTER_OFFSET, BANK_SELECT_REGISTER);
        r0.io_write(self.base + DATA_REGISTER_OFFSET, (addr >> 8) as u8);
        r0.io_write(self.base + ADDRESS_REGISTER_OFFSET, (addr & 0xFF) as u8);
        r0.io_read(self.base + DATA_REGISTER_OFFSET)
    }

    fn write(&self, r0: &Ring0, addr: u16, value: u8) {
        r0.io_write(self.base + ADDRESS_REGISTER_OFFSET, BANK_SELECT_REGISTER);
        r0.io_write(self.base + DATA_REGISTER_OFFSET, (addr >> 8) as u8);
        r0.io_write(self.base + ADDRESS_REGISTER_OFFSET, (addr & 0xFF) as u8);
        r0.io_write(self.base + DATA_REGISTER_OFFSET, value);
    }

    pub fn update(&self, r0: &Ring0) -> NctReadings {
        let p = self.profile;
        let temp_count = p.temp_names.len();
        let mut temps = Vec::with_capacity(temp_count);
        let mut fans = Vec::with_capacity(p.fan_count_regs.len());
        let mut controls = Vec::with_capacity(p.control_names.len());
        let mut control_raw_percent = Vec::with_capacity(p.control_names.len());
        let mut sensors = Vec::new();

        // Temperatures
        let mut values: Vec<Option<f32>> = vec![None; temp_count];
        let mut mask: u32 = 0;
        for i in 0..temp_count {
            let (reg, half_reg, half_bit, source_reg, _) = p.temp_regs[i];
            let mut raw = ((self.read(r0, reg) as i8) as i32) << 1;
            if half_bit > 0 {
                raw |= ((self.read(r0, half_reg) >> half_bit) & 1) as i32;
            }
            let source = self.read(r0, source_reg) as i32;
            if (0..32).contains(&source) {
                mask |= 1u32 << source;
            }
            let temp = 0.5 * raw as f32;
            if temp > 125.0 || temp < -55.0 {
                continue;
            }
            for j in 0..temp_count {
                if p.temp_sources[j] == source {
                    values[j] = Some(temp);
                }
            }
        }
        for i in 0..temp_count {
            let alt = p.temp_regs[i].4;
            if alt != 0 && (mask & (1u32 << p.temp_sources[i])) == 0 {
                let t = self.read(r0, alt) as i8 as f32;
                values[i] = if t > 125.0 || t <= 0.0 { None } else { Some(t) };
            }
        }
        for i in 0..temp_count {
            let id = format!("{}/temperature/{}", p.hw_id, i);
            let name = p.temp_names[i].to_string();
            temps.push(Reading {
                id,
                name: name.clone(),
                hardware_name: p.hw_name.to_string(),
                group: HW_GROUP.to_string(),
                value: values[i],
            });
            if let Some(v) = values[i] {
                sensors.push(SensorDump {
                    stype: SType::Temperature,
                    name,
                    display: format!("{} °C", fmt_0_1(v)),
                });
            }
        }

        // Fans
        for (i, &reg) in p.fan_count_regs.iter().enumerate() {
            let high = self.read(r0, reg) as u16;
            let low = self.read(r0, reg + 1) as u16;
            let count = (high << 5) | (low & 0x1F);
            let rpm: Option<f32> = if count < 0x1FFF {
                if count >= 0x15 {
                    Some(1.35e6 / count as f32)
                } else {
                    None
                }
            } else {
                Some(0.0)
            };
            let id = format!("{}/fan/{}", p.hw_id, i);
            let name = p.fan_names[i].to_string();
            fans.push(Reading {
                id,
                name: name.clone(),
                hardware_name: p.hw_name.to_string(),
                group: HW_GROUP.to_string(),
                value: rpm,
            });
            if let Some(v) = rpm {
                sensors.push(SensorDump {
                    stype: SType::Fan,
                    name,
                    display: format!("{:.0} RPM", v),
                });
            }
        }

        // Controls (PWM read-back)
        for (i, &out_reg) in p.pwm_output_regs.iter().enumerate() {
            let raw = self.read(r0, out_reg);
            let pct = raw as f32 / 2.55;
            let id = format!("{}/control/{}", p.hw_id, i);
            let name = p.control_names[i].to_string();
            controls.push(ControlReading {
                id,
                name: name.clone(),
                hardware_name: p.hw_name.to_string(),
                output_percent: None,
                warning: None,
                paired_rpm: None,
            });
            control_raw_percent.push(pct);
            sensors.push(SensorDump {
                stype: SType::Control,
                name,
                display: format!("{:.0} %", pct),
            });
        }

        // Voltages (summary only)
        for (i, &name) in p.voltage_names.iter().enumerate() {
            let raw = self.read(r0, 0x480 + i as u16);
            let mut value = raw as f32 * 0.008;
            if i == 8 && (self.read(r0, 0x005D) & 0x01) == 0 {
                value = 0.0;
            }
            if value > 0.0 {
                sensors.push(SensorDump {
                    stype: SType::Voltage,
                    name: name.to_string(),
                    display: format!("{} V", fmt_0_2(value)),
                });
            }
        }

        NctReadings {
            temps,
            fans,
            controls,
            control_raw_percent,
            sensors,
        }
    }

    pub fn set_control(&mut self, r0: &Ring0, index: usize, percent: Option<f32>) {
        if index >= self.profile.control_names.len() {
            return;
        }
        match percent {
            Some(pct) => {
                if !self.saved[index] {
                    self.initial_mode[index] = self.read(r0, self.profile.pwm_mode_regs[index]);
                    self.initial_pwm[index] = self.read(r0, self.profile.pwm_command_regs[index]);
                    self.saved[index] = true;
                }
                let pct = pct.clamp(0.0, 100.0);
                self.write(r0, self.profile.pwm_mode_regs[index], 0);
                let duty = (pct * 2.55).round().clamp(0.0, 255.0) as u8;
                self.write(r0, self.profile.pwm_command_regs[index], duty);
                self.last_written[index] = pct;
            }
            None => {
                if self.saved[index] {
                    self.write(r0, self.profile.pwm_mode_regs[index], self.initial_mode[index]);
                    self.write(r0, self.profile.pwm_command_regs[index], self.initial_pwm[index]);
                    self.saved[index] = false;
                }
            }
        }
    }

    pub fn is_software_controlled(&self, index: usize) -> bool {
        self.saved.get(index).copied().unwrap_or(false)
    }

    pub fn last_written(&self, index: usize) -> f32 {
        self.last_written.get(index).copied().unwrap_or(0.0)
    }

    pub fn restore_all(&mut self, r0: &Ring0) {
        for i in 0..self.profile.control_names.len() {
            self.set_control(r0, i, None);
        }
    }
}

fn superio_read(r0: &Ring0, port: u16, reg: u8) -> u8 {
    r0.io_write(port, reg);
    r0.io_read(port + 1)
}

fn superio_write(r0: &Ring0, port: u16, reg: u8, value: u8) {
    r0.io_write(port, reg);
    r0.io_write(port + 1, value);
}
