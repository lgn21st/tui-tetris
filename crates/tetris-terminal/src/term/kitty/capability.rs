//! Resolve framing from the environment and verify the actual graphics path.

/// How terminal graphics commands must be framed for this terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KittySupport {
    pub tmux_passthrough: bool,
}

/// Explicit policy bypasses I/O. Terminal identity never proves graphics support.
pub fn detect(
    env: &impl Fn(&str) -> Option<String>,
    probe: impl FnOnce(KittySupport) -> Result<(), String>,
) -> Result<KittySupport, String> {
    let setting = |key| env(key).unwrap_or_default().trim().to_ascii_lowercase();
    let term = setting("TERM");
    let route = KittySupport {
        tmux_passthrough: env("TMUX").is_some()
            || env("STY").is_some()
            || term.starts_with("tmux")
            || term.starts_with("screen"),
    };
    match setting("TUI_TETRIS_GRAPHICS").as_str() {
        "off" | "none" | "never" | "0" | "false" => {
            return Err("TUI_TETRIS_GRAPHICS=off: the playfield is graphics-only".into());
        }
        "kitty" | "on" | "force" | "1" | "true" => return Ok(route),
        _ => {}
    }
    if route.tmux_passthrough && setting("TUI_TETRIS_TMUX_PASSTHROUGH") == "off" {
        return Err("Kitty graphics passthrough disabled by TUI_TETRIS_TMUX_PASSTHROUGH".into());
    }
    probe(route)?;
    Ok(route)
}

#[cfg(unix)]
pub fn probe(route: KittySupport) -> Result<(), String> {
    use crossterm::terminal::{disable_raw_mode, enable_raw_mode, is_raw_mode_enabled};
    use std::io::{self, IsTerminal};
    use std::os::unix::fs::OpenOptionsExt;

    if !io::stdout().is_terminal() {
        return Err("Kitty graphics probe requires terminal output".into());
    }
    // Separate file description: O_NONBLOCK must not affect the shell or crossterm.
    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open("/dev/tty")
        .map_err(|e| format!("Kitty graphics probe cannot open /dev/tty: {e}"))?;
    let raw = is_raw_mode_enabled().map_err(|e| e.to_string())?;
    if !raw {
        enable_raw_mode().map_err(|e| format!("cannot enter raw mode for Kitty probe: {e}"))?;
    }
    let result = exchange(&mut tty, route);
    if !raw {
        disable_raw_mode()
            .map_err(|e| format!("cannot restore terminal after Kitty probe: {e}"))?;
    }
    result.map_err(|e| {
        let hint = if route.tmux_passthrough {
            " Check tmux allow-passthrough."
        } else {
            ""
        };
        format!("Kitty graphics probe: {e}.{hint} If the terminal supports graphics but filters replies, set TUI_TETRIS_GRAPHICS=kitty")
    })
}

#[cfg(not(unix))]
pub fn probe(_: KittySupport) -> Result<(), String> {
    Err("Automatic Kitty probing requires a Unix tty. Set TUI_TETRIS_GRAPHICS=kitty for a compatible terminal.".into())
}

#[cfg(unix)]
fn exchange(tty: &mut std::fs::File, route: KittySupport) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Read, Write};
    use std::time::{Duration, Instant};
    let id = std::process::id();
    let mut query = Vec::with_capacity(80);
    super::apc::begin_apc(&mut query, route.tmux_passthrough);
    write!(query, "a=q,i={id},s=1,v=1,t=d,f=24;AAAA")?;
    super::apc::end_apc(&mut query, route.tmux_passthrough);
    // Ask the same terminal for primary device attributes as a response boundary.
    if route.tmux_passthrough {
        query.extend_from_slice(b"\x1bPtmux;\x1b\x1b[c\x1b\\");
    } else {
        query.extend_from_slice(b"\x1b[c");
    }
    tty.write_all(&query)?;
    let deadline = Instant::now() + Duration::from_millis(500);
    let prefix = format!("\x1b_Gi={id};");
    let mut response = [0u8; 1024];
    let mut used = 0;
    // Stop at the DA boundary without reading subsequent keystrokes.
    while Instant::now() < deadline && used < response.len() {
        match tty.read(&mut response[used..=used]) {
            Ok(0) => break,
            Ok(count) => used += count,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            Err(e) => return Err(e),
        }
        let bytes = &response[..used];
        let Some(body) = bytes.strip_suffix(b"c") else {
            continue;
        };
        let Some(start) = body.windows(3).rposition(|w| w == b"\x1b[?") else {
            continue;
        };
        let params = &body[start + 3..];
        if params.first().is_some_and(u8::is_ascii_digit)
            && params.iter().all(|b| b.is_ascii_digit() || *b == b';')
        {
            break;
        }
    }
    let bytes = &response[..used];
    let answer = bytes
        .windows(prefix.len())
        .position(|w| w == prefix.as_bytes())
        .and_then(|start| {
            let payload = &bytes[start + prefix.len()..];
            payload
                .windows(2)
                .position(|w| w == b"\x1b\\")
                .map(|end| &payload[..end] == b"OK")
        });
    match answer {
        Some(true) => Ok(()),
        Some(false) => Err(Error::other("terminal rejected the test image")),
        None if used == 0 => Err(Error::new(
            ErrorKind::TimedOut,
            "no terminal reply within 500 ms",
        )),
        None => Err(Error::other("no matching graphics acknowledgement")),
    }
}
