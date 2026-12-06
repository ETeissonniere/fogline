use chrono::Utc;
use fogline::{calendar, display, feeds, sample};
use std::{
    env, fs,
    io::Write,
    process::{Command, Stdio},
};

/// Fetches an HTTPS URL. curl reads the URL from stdin so a calendar token never appears in argv.
fn fetch(url: &str) -> Result<String, String> {
    let mut child = Command::new("curl")
        .args([
            "-q",
            "-fsSL",
            "--max-time",
            "12",
            "--max-filesize",
            "16777216",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "-K",
            "-",
        ])
        .env_remove("FOGLINE_ICS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut input = child.stdin.take().ok_or("missing curl input")?;
    let written = writeln!(input, "url = \"{url}\"");
    drop(input);
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if written.is_err() || !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}

fn calendar_input() -> Option<calendar::CalendarResult<String>> {
    Some(match env::var("FOGLINE_ICS") {
        Ok(source) => match calendar::subscription_url(&source) {
            Some(url) => fetch(&url).map_err(|_| "subscription fetch failed"),
            None => fs::read_to_string(source).map_err(|_| "could not read configured calendar"),
        },
        Err(env::VarError::NotPresent) => match fs::read_to_string("calendar.ics") {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            other => other.map_err(|_| "could not read calendar.ics"),
        },
        Err(_) => Err("invalid calendar source"),
    })
}

fn main() -> std::io::Result<()> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some(mode @ ("sample" | "sample-busy" | "sample-quiet" | "sample-dry" | "preview")) => {
            let sample_mode = mode != "preview";
            let data = if sample_mode {
                sample(mode)
            } else {
                feeds::refresh(Utc::now(), calendar_input(), fetch)
            };
            let volts = if sample_mode { Some(3.86) } else { None };
            let pixels = display::render(&data, volts, sample_mode);
            let path = args.next().unwrap_or_else(|| "dogpatch.bmp".into());
            fs::write(path, display::bmp(&pixels))
        }
        _ => {
            println!(
                "Fogline · Dogpatch household dashboard

fogline preview [FILE.bmp]        Render live feeds
fogline sample [FILE.bmp]         Preview a fictional household calendar
fogline sample-busy [FILE.bmp]    Preview overlapping plans and both event venues
fogline sample-dry [FILE.bmp]     Preview clear weather and no event meters today
fogline sample-quiet [FILE.bmp]   Preview a day without plans

To connect Apple Calendar, set FOGLINE_ICS to a webcal/HTTPS subscription
link or a local .ics path. The default file is calendar.ics in the working
directory. The display itself runs the firmware in firmware/."
            );
            Ok(())
        }
    }
}
