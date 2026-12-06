//! UC8179 driver for the 7.5" 800x480 black-and-white panel. Init, refresh and sleep
//! follow bb_epaper's EP75_800x480 sequences, and like the TRMNL firmware for this kit
//! only the new-data plane (0x13) is written.

use crate::Result;
use esp_idf_svc::hal::{
    delay::FreeRtos,
    gpio::{Input, Output, PinDriver},
    spi::{SpiDeviceDriver, SpiDriver},
};
use std::time::{Duration, Instant};

const BUSY_TIMEOUT: Duration = Duration::from_secs(15);

pub struct Panel<'d> {
    pub spi: SpiDeviceDriver<'d, SpiDriver<'d>>,
    pub dc: PinDriver<'d, Output>,
    pub rst: PinDriver<'d, Output>,
    pub busy: PinDriver<'d, Input>,
}

impl Panel<'_> {
    /// Fully refreshes the panel with 1-bit rows (1 = white), then powers it down even if
    /// the refresh failed, so the high-voltage rails never stay on through deep sleep.
    pub fn show(&mut self, pixels: &[u8]) -> Result<()> {
        let drawn = self.draw(pixels);
        let slept = self.sleep();
        drawn.and(slept)
    }

    fn draw(&mut self, pixels: &[u8]) -> Result<()> {
        self.rst.set_low()?;
        FreeRtos::delay_ms(20);
        self.rst.set_high()?;
        FreeRtos::delay_ms(20);
        self.wait()?;
        self.command(0x01, &[0x07, 0x07, 0x3f, 0x3f])?; // power setting
        self.command(0x04, &[])?; // power on
        self.wait()?;
        self.command(0x00, &[0x1f])?; // panel setting: black/white, LUT from OTP
        self.command(0x61, &[0x03, 0x20, 0x01, 0xe0])?; // 800x480
        self.command(0x15, &[0x00])?;
        self.command(0x50, &[0x29, 0x07])?; // VCOM and data interval
        self.command(0x60, &[0x22])?; // TCON
        self.command(0x13, pixels)?; // new data
        self.command(0x12, &[0x00])?; // display refresh
        self.wait()
    }

    fn sleep(&mut self) -> Result<()> {
        self.command(0x02, &[0x00])?; // power off
        let powered_off = self.wait();
        self.command(0x50, &[0x17])?; // floating border
        self.command(0x07, &[0xa5])?; // deep sleep
        powered_off
    }

    fn command(&mut self, command: u8, data: &[u8]) -> Result<()> {
        self.dc.set_low()?;
        self.spi.write(&[command])?;
        self.dc.set_high()?;
        if !data.is_empty() {
            self.spi.write(data)?;
        }
        Ok(())
    }

    /// BUSY is low while the controller works.
    fn wait(&mut self) -> Result<()> {
        FreeRtos::delay_ms(10);
        let start = Instant::now();
        while self.busy.is_low() {
            if start.elapsed() > BUSY_TIMEOUT {
                return Err("e-paper panel stayed busy".into());
            }
            FreeRtos::delay_ms(10);
        }
        Ok(())
    }
}
