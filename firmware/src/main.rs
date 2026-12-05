mod epd;

use chrono::{DateTime, Datelike, Utc};
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    hal::{
        adc::{
            attenuation::DB_12,
            oneshot::{
                config::{AdcChannelConfig, Calibration},
                AdcChannelDriver, AdcDriver,
            },
        },
        delay::FreeRtos,
        gpio::{PinDriver, Pull},
        peripherals::Peripherals,
        spi::{config::Config as SpiConfig, SpiDeviceDriver, SpiDriverConfig},
        units::FromValueType,
    },
    http::{
        client::{Configuration as HttpConfig, EspHttpConnection, FollowRedirectsPolicy},
        Method,
    },
    nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault},
    sntp::{EspSntp, SyncStatus},
    wifi::{BlockingWifi, ClientConfiguration, Configuration as WifiConfig, EspWifi},
};
use fogline::{calendar, display, feeds};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const POLL: Duration = Duration::from_secs(900);
const FETCH_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_BODY: usize = 4 << 20;
const SSID: &str = env!("FOGLINE_WIFI_SSID");
const PASSWORD: &str = env!("FOGLINE_WIFI_PASSWORD");
const ICS: Option<&str> = option_env!("FOGLINE_ICS");

fn main() {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();
    if let Err(e) = update() {
        log::error!("Dashboard not updated: {e}");
    }
    unsafe { esp_idf_svc::sys::esp_deep_sleep(POLL.as_micros() as u64) }
}

fn update() -> Result<()> {
    let p = Peripherals::take()?;
    let sysloop = EspSystemEventLoop::take()?;
    let nvs_partition = EspDefaultNvsPartition::take()?;
    let volts = {
        let mut enable = PinDriver::output(p.pins.gpio6)?;
        enable.set_high()?;
        FreeRtos::delay_ms(10);
        let adc = AdcDriver::new(p.adc1)?;
        let config = AdcChannelConfig {
            attenuation: DB_12,
            calibration: Calibration::Curve,
            ..Default::default()
        };
        let mut channel = AdcChannelDriver::new(&adc, p.pins.gpio1, &config)?;
        let mut millivolts = 0u32;
        for _ in 0..8 {
            millivolts += u32::from(adc.read(&mut channel)?);
        }
        enable.set_low()?;
        // The kit measures the cell through a 1:2 divider.
        Some(millivolts as f32 / 8. * 2. / 1000.)
    };

    let mut wifi = BlockingWifi::wrap(
        EspWifi::new(p.modem, sysloop.clone(), Some(nvs_partition.clone()))?,
        sysloop,
    )?;
    wifi.set_configuration(&WifiConfig::Client(ClientConfiguration {
        ssid: SSID.try_into().map_err(|_| "Wi-Fi SSID is too long")?,
        password: PASSWORD
            .try_into()
            .map_err(|_| "Wi-Fi password is too long")?,
        ..Default::default()
    }))?;
    wifi.start()?;
    wifi.connect()?;
    wifi.wait_netif_up()?;
    let now = synced_clock()?;

    let calendar_input = ICS.map(|source| {
        let url = calendar::subscription_url(source).ok_or("invalid subscription URL")?;
        fetch(&url).map_err(|e| {
            log::warn!("Shared calendar fetch: {e}");
            "subscription fetch failed"
        })
    });
    let mut edition = feeds::refresh(now, calendar::agenda(calendar_input, now), &fetch);
    wifi.stop()?;

    let nvs = EspNvs::new(nvs_partition, "fogline", true)?;
    edition.fall_back_to(load_weather(&nvs));
    if let Some(w) = edition.weather.as_ref().filter(|w| w.fetched == now) {
        nvs.set_blob("weather", &serde_json::to_vec(w)?)?;
    }

    let pixels = display::render(&edition, now, display::battery(volts), false);
    let spi = SpiDeviceDriver::new_single(
        p.spi2,
        p.pins.gpio7,
        p.pins.gpio9,
        None::<esp_idf_svc::hal::gpio::AnyIOPin>,
        Some(p.pins.gpio44),
        &SpiDriverConfig::new(),
        &SpiConfig::new().baudrate(8.MHz().into()),
    )?;
    epd::Panel {
        spi,
        dc: PinDriver::output(p.pins.gpio10)?,
        rst: PinDriver::output(p.pins.gpio38)?,
        busy: PinDriver::input(p.pins.gpio4, Pull::Floating)?,
    }
    .show(&pixels)
}

fn synced_clock() -> Result<DateTime<Utc>> {
    let sntp = EspSntp::new_default()?;
    let start = Instant::now();
    while sntp.get_sync_status() != SyncStatus::Completed {
        if start.elapsed() > Duration::from_secs(20) {
            return Err("clock did not sync".into());
        }
        FreeRtos::delay_ms(100);
    }
    let now = Utc::now();
    if now.year() < 2026 {
        return Err("clock synced to an implausible time".into());
    }
    Ok(now)
}

fn load_weather(nvs: &EspNvs<NvsDefault>) -> Option<feeds::Weather> {
    let mut buf = [0; 4096];
    let bytes = nvs.get_blob("weather", &mut buf).ok()??;
    serde_json::from_slice(bytes).ok()
}

/// Fetches an HTTPS URL, following HTTPS-only redirects.
fn fetch(url: &str) -> std::result::Result<String, String> {
    let deadline = Instant::now() + FETCH_TIMEOUT;
    let mut url = url.to_owned();
    for _ in 0..5 {
        if !url.starts_with("https://") {
            return Err("refusing a non-HTTPS URL".into());
        }
        let mut conn = EspHttpConnection::new(&HttpConfig {
            buffer_size: Some(4096),
            buffer_size_tx: Some(4096),
            timeout: Some(FETCH_TIMEOUT),
            follow_redirects_policy: FollowRedirectsPolicy::FollowNone,
            crt_bundle_attach: Some(esp_idf_svc::sys::esp_crt_bundle_attach),
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
        conn.initiate_request(Method::Get, &url, &[("User-Agent", "Fogline")])
            .map_err(|e| e.to_string())?;
        conn.initiate_response().map_err(|e| e.to_string())?;
        let status = conn.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            url = conn
                .header("Location")
                .ok_or("redirect without Location")?
                .to_owned();
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(format!("HTTP {status}"));
        }
        let mut body = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let n = conn.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
            if body.len() > MAX_BODY {
                return Err("response too large".into());
            }
            if Instant::now() > deadline {
                return Err("fetch timed out".into());
            }
        }
        return String::from_utf8(body).map_err(|e| e.to_string());
    }
    Err("too many redirects".into())
}
