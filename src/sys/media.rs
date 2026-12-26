//! Now playing: the media session Windows shows in its own flyout (music players, browsers playing video), read and
//! controlled through `GlobalSystemMediaTransportControlsSessionManager`. Call from an MTA worker: the calls wait.
//!
//! Privacy: titles stay in memory for the control centre; they are never logged.

use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Now {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// How far it is and how long it is, in seconds (None: it does not say, or it has no end, as a live stream).
    pub at: Option<(f64, f64)>,
}

impl Now {
    /// Whether it is the same in every way but how far it has got.
    pub fn same(&self, o: &Now) -> bool {
        (&self.title, &self.artist, self.playing) == (&o.title, &o.artist, o.playing)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Toggle,
    Next,
    Prev,
    /// To this many seconds from its beginning.
    Seek(f64),
}

/// Windows counts in 100 ns.
const TICKS: f64 = 1e7;

/// Programs tell where they are now and then; between that, it goes on as the clock does.
fn position(s: &windows::Media::Control::GlobalSystemMediaTransportControlsSession, playing: bool) -> Option<(f64, f64)> {
    let t = s.GetTimelineProperties().ok()?;
    let start = t.StartTime().ok()?.Duration as f64 / TICKS;
    let len = t.EndTime().ok()?.Duration as f64 / TICKS - start;
    let told = t.Position().ok()?.Duration as f64 / TICKS - start;
    let since = if playing {
        // Since 1601, as every file time.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64() + 11_644_473_600.0;
        (now - t.LastUpdatedTime().ok()?.UniversalTime as f64 / TICKS).max(0.0)
    } else {
        0.0
    };
    // A time that was never told is centuries ago.
    let since = if since > 24.0 * 3600.0 { 0.0 } else { since };
    (len > 1.0 && len < 48.0 * 3600.0).then(|| ((told + since).clamp(0.0, len), len))
}

/// What is playing (or paused) now, if any app has a media session.
pub fn now() -> Option<Now> {
    let m = Manager::RequestAsync().ok()?.join().ok()?;
    let s = m.GetCurrentSession().ok()?;
    let props = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = props.Title().map(|t| t.to_string()).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let artist = props.Artist().map(|t| t.to_string()).unwrap_or_default();
    let playing = s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).map(|p| p == Status::Playing).unwrap_or(false);
    Some(Now { title, artist, playing, at: position(&s, playing) })
}

/// The current session's thumbnail (album art, a video's frame), decoded to fit `max` pixels.
pub fn thumbnail(max: u32) -> Option<std::sync::Arc<super::image::Image>> {
    let m = Manager::RequestAsync().ok()?.join().ok()?;
    let props = m.GetCurrentSession().ok()?.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let bytes = super::image::read_stream(&props.Thumbnail().ok()?)?;
    super::image::decode(&bytes, max)
}

pub fn send(cmd: Cmd) -> bool {
    let run = || -> windows::core::Result<bool> {
        let s = Manager::RequestAsync()?.join()?.GetCurrentSession()?;
        let op = match cmd {
            Cmd::Toggle => s.TryTogglePlayPauseAsync()?,
            Cmd::Next => s.TrySkipNextAsync()?,
            Cmd::Prev => s.TrySkipPreviousAsync()?,
            Cmd::Seek(at) => {
                let start = s.GetTimelineProperties()?.StartTime()?.Duration;
                s.TryChangePlaybackPositionAsync(start + (at * TICKS) as i64)?
            }
        };
        op.join()
    };
    run().unwrap_or(false)
}
