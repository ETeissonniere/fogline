# Fogline

![Clear Dogpatch evening with dinner on the calendar and no special parking rates](docs/clear-evening.png)

![Rainy afternoon with overlapping plans and active event meters at Oracle Park and Chase Center](docs/rainy-afternoon.png)

Mostly slop. This is the dashboard for our e-ink display at home, running
natively on the ESP32 that drives it.

## Device firmware

The display is a Seeed TRMNL 7.5" DIY kit (XIAO ESP32-S3 Plus). `firmware/`
wakes every 15 minutes, fetches the calendar, Open-Meteo and SFMTA feeds over
Wi-Fi, draws the dashboard, refreshes the panel and deep-sleeps. Seven updates
in a row use a quick single-flash refresh; a full refresh that clears ghosting
follows them, and follows any reset.
The last good forecast is kept in flash to cover outages of up to 3 hours.

Wi-Fi credentials and the calendar link are compiled in, so rebuild to change
them. From a `nix develop` shell (fish; on NixOS the ESP-IDF tools it downloads need
`programs.nix-ld.enable`):

```fish
espup install --targets esp32s3   # once
source ~/export-esp.sh             # each shell
cd firmware
set -x FOGLINE_WIFI_SSID 'home'
set -x FOGLINE_WIFI_PASSWORD '…'
set -x FOGLINE_ICS 'webcal://…'   # optional
cargo run --release               # builds, flashes over USB and opens the monitor
```

The USB serial port disappears while the board deep-sleeps, so the monitor
disconnects after each update. To flash a sleeping board, hold BOOT while
pressing RESET to enter download mode first.

`cargo run -- sample out.bmp` at the repository root renders the
same dashboard to a BMP from fictional data, and `preview` renders live feeds.
