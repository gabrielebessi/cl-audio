//! Native notifications from the app itself: clicking one opens its folder in the Finder.
//! (osascript notifications belong to Script Editor, which a click would open.)

use std::path::Path;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSBundle, NSError, NSString, NSUUID};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use crate::config;

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "ClAudioNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// Show banners even though the app is "active" (it never has windows).
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _center: &UNUserNotificationCenter, _notification: &UNNotification, completion: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            completion.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,));
        }

        /// The request identifier is the folder to open; other notifications open the meetings folder.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _center: &UNUserNotificationCenter, response: &UNNotificationResponse, completion: &block2::DynBlock<dyn Fn()>) {
            let identifier = response.notification().request().identifier().to_string();
            let folder = Some(Path::new(&identifier)).filter(|p| p.is_dir()).map_or_else(config::meetings_root, Path::to_path_buf);
            open_in_finder(&folder);
            completion.call(());
        }
    }
);

/// Only a bundled app has a notification center; the CLI subcommands just log.
fn available() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

/// Call once on the main thread, before the event loop: a click can arrive right at launch.
pub fn setup() {
    if !available() {
        return;
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let delegate: Retained<Delegate> = unsafe { msg_send![super(Delegate::alloc().set_ivars(())), init] };
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // The center keeps only a weak reference: the delegate lives as long as the app.
    std::mem::forget(delegate);

    let on_reply = RcBlock::new(|granted: Bool, error: *mut NSError| {
        if !granted.as_bool() {
            let reason = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string()).unwrap_or_default();
            crate::log(&format!("notifiche non autorizzate {reason}"));
        }
    });
    center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &on_reply);
}

/// A notification that opens `folder` when clicked (the meetings folder when `None`).
pub fn notify(message: &str, folder: Option<&Path>) {
    crate::log(&format!("notifica: {message}"));
    if !available() {
        return;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(crate::APP_NAME));
    content.setBody(&NSString::from_str(message));
    let identifier = folder.map_or_else(|| NSUUID::new().UUIDString(), |f| NSString::from_str(&f.to_string_lossy()));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&identifier, &content, None);
    let on_added = RcBlock::new(|error: *mut NSError| {
        if let Some(error) = unsafe { error.as_ref() } {
            crate::log(&format!("notifica non inviata: {}", error.localizedDescription()));
        }
    });
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, Some(&on_added));
}

pub fn open_in_finder(folder: &Path) {
    let _ = std::fs::create_dir_all(folder);
    let _ = std::process::Command::new("/usr/bin/open").arg(folder).spawn();
}
