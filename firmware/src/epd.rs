//! UC8179 driver for the 7.5" 800x480 black-and-white panel. Init, waveforms and sleep
//! follow bb_epaper's EP75_800x480 sequences, and like the TRMNL firmware for this kit
//! only the new-data plane (0x13) is written.

use crate::Result;
use esp_idf_svc::hal::{
    delay::FreeRtos,
    gpio::{Input, Output, PinDriver},
    spi::{SpiDeviceDriver, SpiDriver},
};
use std::{
    sync::atomic::{AtomicU8, Ordering::Relaxed},
    time::{Duration, Instant},
};

const BUSY_TIMEOUT: Duration = Duration::from_secs(15);
const FAST_REFRESHES_PER_FULL: u8 = 7;

/// Kept in RTC memory, so it survives deep sleep and reads 0 after any other reset,
/// when what the panel shows is unknown.
#[link_section = ".rtc.data.fast_refreshes_left"]
static FAST_REFRESHES_LEFT: AtomicU8 = AtomicU8::new(0);

#[derive(Clone, Copy, Debug)]
enum Refresh {
    /// The panel's factory waveform: several flashes that clear ghosting.
    Full,
    /// One flash that drives each pixel by its new colour alone, so the old-data plane (0x10)
    /// never has to hold the previous frame.
    Fast,
}

const UNDRIVEN: [u8; 12] = [0x00, 34, 1, 34, 1, 1, 0x00, 34, 1, 0, 0, 1];
const BLACK_THEN_WHITE: [u8; 12] = [0x04, 34, 1, 34, 1, 1, 0x80, 34, 1, 0, 0, 1];
const WHITE_THEN_BLACK: [u8; 12] = [0x84, 34, 1, 34, 1, 1, 0x00, 34, 1, 0, 0, 1];

/// The used steps of each fast waveform register; a register holds 42 bytes.
const FAST_WAVEFORMS: [(u8, [u8; 12]); 6] = [
    (0x20, UNDRIVEN),         // VCOM
    (0x21, BLACK_THEN_WHITE), // white pixel staying white
    (0x22, BLACK_THEN_WHITE), // black pixel turning white
    (0x23, WHITE_THEN_BLACK), // white pixel turning black
    (0x24, WHITE_THEN_BLACK), // black pixel staying black
    (0x25, UNDRIVEN),         // border
];

pub struct Panel<'d> {
    pub spi: SpiDeviceDriver<'d, SpiDriver<'d>>,
    pub dc: PinDriver<'d, Output>,
    pub rst: PinDriver<'d, Output>,
    pub busy: PinDriver<'d, Input>,
}

impl Panel<'_> {
    /// Refreshes the panel with 1-bit rows (1 = white), then powers it down even if the
    /// refresh failed, so the high-voltage rails never stay on through deep sleep. A full
    /// refresh follows every reset, failure and run of fast refreshes.
    pub fn show(&mut self, pixels: &[u8]) -> Result<()> {
        let fast_refreshes_left = FAST_REFRESHES_LEFT.load(Relaxed);
        let refresh = if fast_refreshes_left == 0 {
            Refresh::Full
        } else {
            Refresh::Fast
        };
        log::info!("{refresh:?} panel refresh, {fast_refreshes_left} fast left before a full one");
        let drawn = self.draw(pixels, refresh);
        let slept = self.sleep();
        let shown = drawn.and(slept);
        FAST_REFRESHES_LEFT.store(
            match (&shown, refresh) {
                (Err(_), _) => 0,
                (Ok(()), Refresh::Full) => FAST_REFRESHES_PER_FULL,
                (Ok(()), Refresh::Fast) => fast_refreshes_left - 1,
            },
            Relaxed,
        );
        shown
    }

    fn draw(&mut self, pixels: &[u8], refresh: Refresh) -> Result<()> {
        self.rst.set_low()?;
        FreeRtos::delay_ms(20);
        self.rst.set_high()?;
        FreeRtos::delay_ms(20);
        self.wait()?;
        self.command(0x01, &[0x07, 0x07, 0x3f, 0x3f])?; // power setting
        if let Refresh::Fast = refresh {
            // Register waveforms otherwise run at the -0.10 V reset value, which fades black to grey.
            self.command(0x82, &[0x1e])?; // VCOM -1.60 V
        }
        self.command(0x04, &[])?; // power on
        self.wait()?;
        let waveform_source = match refresh {
            Refresh::Full => 0x1f, // factory OTP
            Refresh::Fast => 0x3f, // registers
        };
        self.command(0x00, &[waveform_source])?; // panel setting: black/white
        self.command(0x61, &[0x03, 0x20, 0x01, 0xe0])?; // 800x480
        self.command(0x15, &[0x00])?;
        self.command(0x50, &[0x29, 0x07])?; // VCOM and data interval
        self.command(0x60, &[0x22])?; // TCON
        if let Refresh::Fast = refresh {
            for (register, steps) in FAST_WAVEFORMS {
                let mut waveform = [0; 42];
                waveform[..steps.len()].copy_from_slice(&steps);
                self.command(register, &waveform)?;
            }
        }
        self.command(0x13, pixels)?; // new data
        let start = Instant::now();
        self.command(0x12, &[0x00])?; // display refresh
        self.wait()?;
        log::info!("Panel refresh took {} ms", start.elapsed().as_millis());
        Ok(())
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
