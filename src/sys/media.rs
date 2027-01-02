//! Now playing: the media session Windows shows in its own flyout (music players, browsers playing video), read and
//! controlled through `GlobalSystemMediaTransportControlsSessionManager`. Call from an MTA worker: the calls wait.
//!
//! Privacy: titles stay in memory for the control centre; they are never logged.

use std::sync::Mutex;

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};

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
fn position(s: &Session, playing: bool) -> Option<(f64, f64)> {
    let t = s.GetTimelineProperties().ok()?;
    let start = t.StartTime().ok()?.duration as f64 / TICKS;
    let len = t.EndTime().ok()?.duration as f64 / TICKS - start;
    let told = t.Position().ok()?.duration as f64 / TICKS - start;
    let since = if playing {
        // Since 1601, as every file time.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64() + 11_644_473_600.0;
        (now - t.LastUpdatedTime().ok()?.ticks() as f64 / TICKS).max(0.0)
    } else {
        0.0
    };
    // A time that was never told is centuries ago.
    let since = if since > 24.0 * 3600.0 { 0.0 } else { since };
    (len > 1.0 && len < 48.0 * 3600.0).then(|| ((told + since).clamp(0.0, len), len))
}

/// What Windows is asked to tell of: which program plays, and what that one plays.
struct Followed {
    manager: Manager,
    session: Option<(Session, i64, i64)>,
}

static FOLLOWED: Mutex<Option<Followed>> = Mutex::new(None);

/// Has `heard` called, on a thread of Windows', whenever another program plays or what plays changes (not for how far it has
/// got). Once is enough. Returns whether Windows will.
pub fn follow(heard: fn()) -> bool {
    let run = || -> windows::core::Result<Manager> {
        // Windows' threads tell of it: they are there as long as somebody counts on them.
        unsafe { windows::Win32::System::Com::CoIncrementMTAUsage()? };
        let m = Manager::RequestAsync()?.join()?;
        m.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            follow_session(heard);
            heard();
            Ok(())
        }))?;
        Ok(m)
    };
    match run() {
        Ok(manager) => {
            *FOLLOWED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Followed { manager, session: None });
            follow_session(heard);
            true
        }
        Err(e) => {
            crate::log!("what plays: Windows does not tell ({e}); asked every other second");
            false
        }
    }
}

/// The program that plays now is the one listened to.
fn follow_session(heard: fn()) {
    let mut f = FOLLOWED.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = f.as_mut() else { return };
    if let Some((s, props, info)) = f.session.take() {
        let _ = s.RemoveMediaPropertiesChanged(props);
        let _ = s.RemovePlaybackInfoChanged(info);
    }
    f.session = f.manager.GetCurrentSession().ok().and_then(|s| {
        let props = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            heard();
            Ok(())
        }));
        let info = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            heard();
            Ok(())
        }));
        Some((s, props.ok()?, info.ok()?))
    });
}

/// What is playing (or paused) now, if any app has a media session.
pub fn now() -> Option<Now> {
    let m = Manager::RequestAsync().ok()?.join().ok()?;
    let s = m.GetCurrentSession().ok()?;
    let props = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = props.Title().map(|t| t.to_string_lossy()).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let artist = props.Artist().map(|t| t.to_string_lossy()).unwrap_or_default();
    let playing = s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).map(|p| p == Status::Playing).unwrap_or(false);
    Some(Now { title, artist, playing, at: position(&s, playing) })
}

/// Which program plays (its Windows app ID) and the title it names, to go to it.
pub fn source() -> Option<(String, String)> {
    let m = Manager::RequestAsync().ok()?.join().ok()?;
    let s = m.GetCurrentSession().ok()?;
    let id = s.SourceAppUserModelId().ok()?.to_string_lossy();
    let title = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?.Title().map(|t| t.to_string_lossy()).unwrap_or_default();
    Some((id, title))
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
                let start = s.GetTimelineProperties()?.StartTime()?.duration;
                s.TryChangePlaybackPositionAsync(start + (at * TICKS) as i64)?
            }
        };
        op.join()
    };
    run().unwrap_or(false)
}
