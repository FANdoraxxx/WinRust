//! The notifications under the calendar (#126): Windows keeps them, UserNotificationListener reads and dismisses them.
//! The calls wait, so they run in a thread; the flyout paints the last answer.
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};
use windows::UI::Notifications::{KnownNotificationBindings, Management::UserNotificationListener, Management::UserNotificationListenerAccessStatus, NotificationKinds, UserNotification};

#[derive(Clone)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub text: String,
}

/// How many the panel shows.
pub const ROWS: usize = 3;

/// None: not read yet or Windows does not let us.
pub static LIST: Mutex<Option<Vec<Note>>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);

/// One line out of a toast's text elements.
fn one_line(parts: &[String]) -> String {
    parts.iter().flat_map(|p| p.split_whitespace()).collect::<Vec<_>>().join(" ")
}

fn note(n: &UserNotification) -> windows::core::Result<Note> {
    let texts = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?.GetTextElements()?;
    let parts: Vec<String> = texts.into_iter().filter_map(|t| t.Text().ok().map(|s| s.to_string())).collect();
    let app = n.AppInfo().and_then(|a| a.DisplayInfo()).and_then(|d| d.DisplayName()).map(|s| s.to_string()).unwrap_or_default();
    Ok(Note { id: n.Id()?, app, text: one_line(&parts) })
}

fn read(l: &UserNotificationListener, reuse: bool) -> windows::core::Result<Option<Vec<Note>>> {
    if l.GetAccessStatus()? != UserNotificationListenerAccessStatus::Allowed {
        return Ok(None);
    }
    let all = l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    // Do not reopen AppInfo and every toast binding on an unchanged fallback tick.
    // Explicit refreshes and notification events always obtain the latest contents.
    let cached: std::collections::HashMap<_, _> = if reuse {
        LIST.lock().unwrap().iter().flatten().map(|n| (n.id, n.clone())).collect()
    } else { Default::default() };
    let mut v: Vec<Note> = all.into_iter().filter_map(|n| {
        n.Id().ok().and_then(|id| cached.get(&id).cloned()).or_else(|| note(&n).ok())
    }).collect();
    v.reverse(); // newest first
    Ok(Some(v))
}

/// Runs actions serially on one COM-initialized thread. Polls are coalesced; button actions are never dropped.
type Action = Box<dyn FnOnce(&UserNotificationListener) + Send>;

enum Request { Poll, Changed, Refresh, Act(Action) }

fn worker() -> Option<&'static std::sync::mpsc::Sender<Request>> {
    use std::{sync::{OnceLock, mpsc}, time::{Duration, Instant}};
    static WORK: OnceLock<Option<mpsc::Sender<Request>>> = OnceLock::new();
    WORK.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new().name("topbar-notifications".into()).spawn(move || {
            use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let mut listener = None;
            let mut subscription = None;
            while let Ok(req) = rx.recv() {
                let fallback = matches!(req, Request::Poll);
                let is_poll = matches!(req, Request::Poll | Request::Changed);
                let passive = !matches!(req, Request::Act(_));
                if listener.is_none() { listener = UserNotificationListener::Current().ok(); }
                if let Request::Act(f) = req {
                    if let Some(l) = &listener { f(l); }
                }
                let result = listener.as_ref().map(|l| read(l, fallback));
                if subscription.is_none() && matches!(&result, Some(Ok(Some(_)))) {
                    if let Some(l) = &listener {
                        // Some unpackaged sessions never receive this event. The bounded fallback still runs.
                        subscription = l.NotificationChanged(&windows::Foundation::TypedEventHandler::new(|_, _| {
                            schedule(Request::Changed);
                            Ok(())
                        })).ok();
                    }
                }
                if is_poll && !matches!(&result, Some(Ok(Some(_)))) {
                    POLL_RETRY.lock().unwrap().replace(Instant::now() + Duration::from_secs(30));
                } else {
                    POLL_RETRY.lock().unwrap().take();
                }
                if is_poll {
                    if let Some(Ok(Some(v))) = result { publish(v); }
                } else {
                    *LIST.lock().unwrap() = result.and_then(Result::ok).flatten();
                }
                if passive { BUSY.store(false, Relaxed); }
            }
        }).ok().map(|_| tx)
    }).as_ref()
}

static POLL_RETRY: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static FALLBACK_NEXT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn schedule(req: Request) {
    let passive = matches!(req, Request::Poll | Request::Changed | Request::Refresh);
    if passive && BUSY.swap(true, Relaxed) { return; }
    if worker().is_none_or(|tx| tx.send(req).is_err()) && passive { BUSY.store(false, Relaxed); }
}

fn run(f: Option<Action>) {
    schedule(f.map_or(Request::Refresh, Request::Act));
}

pub fn refresh() {
    run(None);
}

/// Notifications that came since the last look, for the bar's pop-up.
pub static FRESH: Mutex<Vec<Note>> = Mutex::new(Vec::new());
static SEEN: Mutex<Option<Vec<u32>>> = Mutex::new(None);

/// What is new in `now`; the first look only remembers.
fn fresh(seen: &mut Option<Vec<u32>>, now: &[Note]) -> Vec<Note> {
    let old = seen.replace(now.iter().map(|n| n.id).collect());
    old.map(|o| now.iter().filter(|n| !o.contains(&n.id)).cloned().collect()).unwrap_or_default()
}

/// Looks for new notifications and tells the bar; nothing pops up over a game, a presentation or in quiet hours.
// Keep a periodic fallback even when the runtime accepted the change subscription.
pub fn poll() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    if POLL_RETRY.lock().unwrap().is_some_and(|t| now < t) { return; }
    let mut next = FALLBACK_NEXT.lock().unwrap();
    if next.is_some_and(|t| now < t) { return; }
    *next = Some(now + Duration::from_secs(16));
    drop(next);
    schedule(Request::Poll);
}

fn publish(v: Vec<Note>) {
    let new = fresh(&mut SEEN.lock().unwrap(), &v);
    *LIST.lock().unwrap() = Some(v);
    if new.is_empty() { return; }
    let mut quns = 0;
    let free = unsafe { windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut quns) } < 0 || quns == 5;
    if free {
        FRESH.lock().unwrap().extend(new.into_iter().take(ROWS));
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(super::BAR.load(Relaxed) as _, super::TOAST, 0, 0) };
    }
}

/// The row has room for one line: the whole text in a box (#339).
pub fn open(id: u32) {
    let Some(n) = LIST.lock().unwrap().iter().flatten().find(|n| n.id == id).cloned() else { return };
    std::thread::spawn(move || {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        unsafe { MessageBoxW(std::ptr::null_mut(), wide(&n.text).as_ptr(), wide(&n.app).as_ptr(), MB_TOPMOST | MB_SETFOREGROUND) };
    });
}

pub fn dismiss(id: u32) {
    if let Some(v) = LIST.lock().unwrap().as_mut() {
        v.retain(|n| n.id != id); // the row goes at once; the read after corrects it
    }
    run(Some(Box::new(move |l| _ = l.RemoveNotification(id))));
}

pub fn clear() {
    let ids: Vec<u32> = LIST.lock().unwrap().as_mut().map(|v| v.drain(..).map(|n| n.id).collect()).unwrap_or_default();
    run(Some(Box::new(move |l| {
        let _ = l.ClearNotifications(); // fails for an unpackaged app like this one: they came back on the next look (#315)
        for id in ids {
            let _ = l.RemoveNotification(id);
        }
    })));
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_what_came_since_the_last_look_is_fresh() {
        let n = |id| super::Note { id, app: String::new(), text: String::new() };
        let ids = |v: Vec<super::Note>| v.iter().map(|n| n.id).collect::<Vec<_>>();
        let mut seen = None;
        assert!(super::fresh(&mut seen, &[n(1), n(2)]).is_empty()); // the bar just started
        assert_eq!(ids(super::fresh(&mut seen, &[n(3), n(2)])), [3]);
        assert!(super::fresh(&mut seen, &[n(2)]).is_empty());
    }

    #[test]
    fn toast_lines_become_one() {
        assert_eq!(super::one_line(&["Title".into(), "two\r\n lines".into(), String::new()]), "Title two lines");
    }
}
