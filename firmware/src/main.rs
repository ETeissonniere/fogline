mod epd;

use chrono::{DateTime, Datelike, Utc};
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    hal::{
        adc::ADC1,
        adc::{
            attenuation::DB_12,
            oneshot::{
                config::{AdcChannelConfig, Calibration},
                AdcChannelDriver, AdcDriver,
            },
        },
        delay::FreeRtos,
        gpio::{Gpio1, Gpio6, PinDriver, Pull},
        modem::Modem,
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
    wifi::{BlockingWifi, ClientConfiguration, Configuration as WifiConfig, EspWifi, ScanMethod},
};
use fogline::{calendar, display, feeds};
use std::{
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Fetched = std::result::Result<String, String>;

const POLL: Duration = Duration::from_secs(900);
const SNTP_TIMEOUT: Duration = Duration::from_secs(20);
const FETCH_TIMEOUT: Duration = Duration::from_secs(12);
const FETCH_STACK_BYTES: usize = 12 * 1024;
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
    let nvs_partition = EspDefaultNvsPartition::take()?;
    let volts = battery_volts(p.adc1, p.pins.gpio1, p.pins.gpio6)
        .map_err(|e| log::warn!("Battery reading failed: {e}"))
        .ok();

    let wifi = connect_wifi(p.modem, nvs_partition.clone())?;
    // The clock syncs in the background while the feeds download.
    let sntp = EspSntp::new_default()?;
    let (calendar, feed_bodies) = fetch_feeds();
    let now = synced_clock(&sntp)?;
    drop(sntp);
    drop(wifi);

    let mut edition = feeds::refresh(now, calendar, |url| {
        feed_bodies
            .iter()
            .find(|(fetched, _)| *fetched == url)
            .map_or_else(|| Err("feed not fetched".into()), |(_, body)| body.clone())
    });

    match EspNvs::new(nvs_partition, "fogline", true) {
        Ok(nvs) => match &edition.weather {
            Some(w) => save_weather(&nvs, w),
            None => edition.weather = load_weather(&nvs),
        },
        Err(e) => log::warn!("Weather cache unavailable: {e}"),
    }

    let pixels = display::render(&edition, volts);
    epd::Panel {
        spi: SpiDeviceDriver::new_single(
            p.spi2,
            p.pins.gpio7,
            p.pins.gpio9,
            None::<esp_idf_svc::hal::gpio::AnyIOPin>,
            Some(p.pins.gpio44),
            &SpiDriverConfig::new(),
            &SpiConfig::new().baudrate(8.MHz().into()),
        )?,
        dc: PinDriver::output(p.pins.gpio10)?,
        rst: PinDriver::output(p.pins.gpio38)?,
        busy: PinDriver::input(p.pins.gpio4, Pull::Floating)?,
    }
    .show(&pixels)
}

fn battery_volts(adc: ADC1<'_>, sense: Gpio1<'_>, gate: Gpio6<'_>) -> Result<f32> {
    let mut enable = PinDriver::output(gate)?;
    enable.set_high()?;
    FreeRtos::delay_ms(10);
    let adc = AdcDriver::new(adc)?;
    let config = AdcChannelConfig {
        attenuation: DB_12,
        calibration: Calibration::Curve,
        ..Default::default()
    };
    let mut channel = AdcChannelDriver::new(&adc, sense, &config)?;
    let mut millivolts = 0u32;
    for _ in 0..8 {
        millivolts += u32::from(adc.read(&mut channel)?);
    }
    // The kit measures the cell through a 1:2 divider; dropping `enable` releases the gate.
    Ok(millivolts as f32 / 8. * 2. / 1000.)
}

fn connect_wifi(
    modem: Modem<'static>,
    nvs: EspDefaultNvsPartition,
) -> Result<BlockingWifi<EspWifi<'static>>> {
    let sysloop = EspSystemEventLoop::take()?;
    let mut wifi = BlockingWifi::wrap(EspWifi::new(modem, sysloop.clone(), Some(nvs))?, sysloop)?;
    wifi.set_configuration(&WifiConfig::Client(ClientConfiguration {
        ssid: SSID.try_into().map_err(|_| "Wi-Fi SSID is too long")?,
        password: PASSWORD
            .try_into()
            .map_err(|_| "Wi-Fi password is too long")?,
        // Join the first access point found instead of scanning every channel for the strongest.
        scan_method: ScanMethod::FastScan,
        ..Default::default()
    }))?;
    wifi.start()?;
    wifi.connect()?;
    wifi.wait_netif_up()?;
    Ok(wifi)
}

/// Downloads the calendar on this task and the other feeds on worker threads, so the
/// slow TLS handshakes overlap.
// lwIP's DNS_TABLE_SIZE is 4, so weather and quakes share a worker to stay within
// four concurrent lookups alongside SNTP, parking, and the calendar.
fn fetch_feeds() -> (
    Option<calendar::CalendarResult<String>>,
    [(&'static str, Fetched); 3],
) {
    thread::scope(|scope| {
        let parking = thread::Builder::new()
            .stack_size(FETCH_STACK_BYTES)
            .spawn_scoped(scope, || fetch(feeds::PARKING_URL));
        let weather_and_quakes = thread::Builder::new()
            .stack_size(FETCH_STACK_BYTES)
            .spawn_scoped(scope, || {
                (fetch(feeds::WEATHER_URL), fetch(feeds::QUAKES_URL))
            });
        let calendar = ICS.map(|source| {
            let url = calendar::subscription_url(source).ok_or("invalid subscription URL")?;
            fetch(&url).map_err(|e| {
                log::warn!("Shared calendar fetch: {e}");
                "subscription fetch failed"
            })
        });
        let parking = match parking {
            Ok(worker) => worker
                .join()
                .unwrap_or_else(|_| Err("fetch panicked".into())),
            Err(e) => Err(format!("fetch thread: {e}")),
        };
        let (weather, quakes) = match weather_and_quakes {
            Ok(worker) => worker
                .join()
                .unwrap_or_else(|_| (Err("fetch panicked".into()), Err("fetch panicked".into()))),
            Err(e) => (
                Err(format!("fetch thread: {e}")),
                Err(format!("fetch thread: {e}")),
            ),
        };
        (
            calendar,
            [
                (feeds::PARKING_URL, parking),
                (feeds::WEATHER_URL, weather),
                (feeds::QUAKES_URL, quakes),
            ],
        )
    })
}

/// Syncs the clock, falling back to the time the RTC kept through deep sleep. After a
/// cold boot the clock starts in 1970, so the update fails until a sync succeeds.
fn synced_clock(sntp: &EspSntp) -> Result<DateTime<Utc>> {
    let start = Instant::now();
    // Reading a completed status resets it, so it is read once per poll.
    let synced = loop {
        if sntp.get_sync_status() == SyncStatus::Completed {
            break true;
        }
        if start.elapsed() > SNTP_TIMEOUT {
            break false;
        }
        FreeRtos::delay_ms(100);
    };
    let now = Utc::now();
    if now.year() < 2026 {
        return Err(if synced {
            "clock synced to an implausible time"
        } else {
            "clock did not sync"
        }
        .into());
    }
    if !synced {
        log::warn!("Clock did not sync; using the time kept through deep sleep");
    }
    Ok(now)
}

fn load_weather(nvs: &EspNvs<NvsDefault>) -> Option<feeds::Weather> {
    let mut buf = [0; 4096];
    let bytes = nvs.get_blob("weather", &mut buf).ok()??;
    serde_json::from_slice(bytes).ok()
}

fn save_weather(nvs: &EspNvs<NvsDefault>, weather: &feeds::Weather) {
    let saved = serde_json::to_vec(weather)
        .map_err(|e| e.to_string())
        .and_then(|json| nvs.set_blob("weather", &json).map_err(|e| e.to_string()));
    if let Err(e) = saved {
        log::warn!("Could not save the forecast: {e}");
    }
}

/// Fetches an HTTPS URL within one overall deadline, following HTTPS-only redirects.
fn fetch(url: &str) -> Fetched {
    let deadline = Instant::now() + FETCH_TIMEOUT;
    let mut url = url.to_owned();
    // Heap-allocate the read buffer so it lives in PSRAM instead of internal thread stacks.
    let mut chunk = vec![0u8; 8192];
    for _ in 0..5 {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("fetch timed out")?;
        if !url.starts_with("https://") {
            return Err("refusing a non-HTTPS URL".into());
        }
        let mut conn = EspHttpConnection::new(&HttpConfig {
            buffer_size: Some(8192),
            buffer_size_tx: Some(2048),
            timeout: Some(remaining),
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
            let location = conn.header("Location").ok_or("redirect without Location")?;
            url = if location.starts_with('/') {
                let host_end = url[8..].find('/').map_or(url.len(), |i| i + 8);
                format!("{}{location}", &url[..host_end])
            } else {
                location.to_owned()
            };
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(format!("HTTP {status}"));
        }
        let expected: Option<usize> = conn.header("Content-Length").and_then(|v| v.parse().ok());
        if expected.is_some_and(|len| len > MAX_BODY) {
            return Err("response too large".into());
        }
        let mut body = Vec::with_capacity(expected.unwrap_or(0));
        loop {
            let n = conn.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            if body.len() + n > MAX_BODY {
                return Err("response too large".into());
            }
            body.extend_from_slice(&chunk[..n]);
            if Instant::now() > deadline {
                return Err("fetch timed out".into());
            }
        }
        if expected.is_some_and(|len| len != body.len()) {
            return Err("response ended early".into());
        }
        return String::from_utf8(body).map_err(|e| e.to_string());
    }
    Err("too many redirects".into())
}
