//! Floating window opened from the menu bar icon: the live action items, editable, and the draft
//! transcript. The page (assets/overlay.html) talks to the app through the `cla://` scheme.

use std::borrow::Cow;
use std::sync::mpsc::Sender;

use anyhow::Result;
use objc2::runtime::AnyObject;
use objc2::msg_send;
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event_loop::EventLoopWindowTarget;
use tao::platform::macos::WindowExtMacOS;
use tao::window::{Window, WindowBuilder, WindowId};
use wry::http::{Request, Response};
use wry::{WebView, WebViewBuilder};

use crate::controller::Command;
use crate::todo::Edit;
use crate::{config, live};

const PAGE: &str = include_str!("../assets/overlay.html");
const WIDTH: f64 = 400.0;
const HEIGHT: f64 = 560.0;
/// NSWindowCollectionBehavior: on every Space, and over apps in full screen (Teams).
const CAN_JOIN_ALL_SPACES: usize = 1 << 0;
const FULL_SCREEN_AUXILIARY: usize = 1 << 8;
/// NSWindowSharingNone: left out of screen sharing and screenshots.
const SHARING_NONE: usize = 0;

pub struct Overlay {
    window: Window,
    _webview: WebView,
}

impl Overlay {
    /// `commands` reaches the controller, for "Ferma".
    pub fn new<T>(target: &EventLoopWindowTarget<T>, commands: Sender<Command>) -> Result<Overlay> {
        let window = WindowBuilder::new()
            .with_title("cl-audio")
            .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
            .with_always_on_top(true)
            .with_visible(false)
            .build(target)?;
        let ns_window = window.ns_window() as *mut AnyObject;
        // SAFETY: tao returns the live NSWindow of `window`; both setters exist since macOS 10.7.
        unsafe {
            let _: () = msg_send![ns_window, setCollectionBehavior: CAN_JOIN_ALL_SPACES | FULL_SCREEN_AUXILIARY];
            let _: () = msg_send![ns_window, setSharingType: SHARING_NONE];
        }
        let webview = WebViewBuilder::new()
            .with_custom_protocol("cla".to_string(), move |_, request| respond(request, &commands))
            .with_url("cla://localhost/")
            .build(&window)?;
        Ok(Overlay { window, _webview: webview })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    /// Opens it centred under the menu bar icon (`icon_x`, `icon_bottom` in physical pixels), or hides it.
    pub fn toggle(&self, icon_x: f64, icon_bottom: f64) {
        if self.window.is_visible() {
            self.hide();
            return;
        }
        let width = WIDTH * self.window.scale_factor();
        self.window.set_outer_position(PhysicalPosition::new(icon_x - width / 2.0, icon_bottom + 6.0));
        self.window.set_visible(true);
        self.window.set_focus();
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
    }
}

fn respond(request: Request<Vec<u8>>, commands: &Sender<Command>) -> Response<Cow<'static, [u8]>> {
    match (request.method().as_str(), request.uri().path()) {
        ("GET", "/") => reply("text/html; charset=utf-8", PAGE.as_bytes().to_vec()),
        ("GET", "/state") => json(state()),
        ("GET", "/transcript") => json(live::current().map_or(serde_json::json!([]), |s| s.segments_json())),
        ("POST", "/edit") => {
            match serde_json::from_slice::<Edit>(request.body()) {
                Ok(edit) => {
                    if let Some(session) = live::current() {
                        session.edit(edit);
                    }
                }
                Err(err) => crate::log(&format!("modifica dall'overlay non valida: {err}")),
            }
            json(state())
        }
        ("POST", "/stop") => {
            let _ = commands.send(Command::Stop);
            json(state())
        }
        ("POST", "/refresh") => {
            if let Some(session) = live::current() {
                session.request_refresh();
            }
            json(state())
        }
        _ => Response::builder().status(404).body(Cow::Borrowed(&[][..])).unwrap(),
    }
}

/// Everything the page shows except the transcript, which it fetches only when it grows.
fn state() -> serde_json::Value {
    let base = serde_json::json!({
        "claude": config::claude_analysis(),
        "us": config::company().unwrap_or_else(|| "Noi".to_string()),
    });
    let Some(session) = live::current() else {
        return serde_json::json!({"recording": false, "base": base});
    };
    serde_json::json!({
        "recording": true,
        "base": base,
        "updating": session.is_updating(),
        "list": session.list_json(),
        "segments": session.segment_count(),
    })
}

fn json(value: serde_json::Value) -> Response<Cow<'static, [u8]>> {
    reply("application/json", value.to_string().into_bytes())
}

fn reply(content_type: &str, body: Vec<u8>) -> Response<Cow<'static, [u8]>> {
    Response::builder().header("Content-Type", content_type).body(Cow::Owned(body)).unwrap()
}
