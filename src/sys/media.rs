//! Now playing: the media session Windows shows in its own flyout (music players, browsers playing video), read and
//! controlled through `GlobalSystemMediaTransportControlsSessionManager`. Call from an MTA worker: the calls wait.
//!
//! Privacy: titles stay in memory for the control centre; they are never logged.

use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};

#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Toggle,
    Next,
    Prev,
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
    Some(Now { title, artist, playing })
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
        };
        op.join()
    };
    run().unwrap_or(false)
}
