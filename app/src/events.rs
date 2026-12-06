//! Every event the app sends the UI: its name and its payload, typed. `cargo test` writes them
//! (with the commands) into `frontend/src/lib/bindings.ts` as `events.<camelCaseName>`; send one
//! with `XxxEvent(payload).emit(&app)` (`tauri_specta::Event`), never `app.emit("name", …)`.

use crate::prelude::*;
use shotseer::api::{ComponentProgress, ComponentsDone, DoneDto, MergeDone, ProgressDto, SyncDone, SyncProgress};
use shotseer::browse::CardInfo;

macro_rules! events {
    ($($(#[$doc:meta])* $name:literal => $ty:ident($($payload:ty),+);)*) => {
        $(
            $(#[$doc])*
            #[derive(Clone, Serialize, specta::Type, tauri_specta::Event)]
            #[tauri_specta(event_name = $name)]
            pub(crate) struct $ty($(pub(crate) $payload),+);
        )*
        /// Every event, for the bindings and `mount_events`.
        pub(crate) fn all() -> tauri_specta::Events {
            tauri_specta::collect_events![$($ty),*]
        }
    };
}

events! {
    /// The cards present now (the card watcher, on every change).
    "cards" => CardsEvent(Vec<CardInfo>);
    /// macOS refuses to let Shotseer read this volume (Privacy › Files & Folders › Removable
    /// Volumes), or None once it may again.
    "cards-blocked" => CardsBlockedEvent(Option<String>);
    /// A card was just inserted (or picked in the tray menu).
    "card-inserted" => CardInsertedEvent(CardInfo);
    /// A tray or Mac menu item the UI handles (its id).
    "menu" => MenuEvent(String);
    /// The phone library's state changed (serving, a problem, the certificate…).
    "mobile-status" => MobileStatusEvent(shotseer::mobile::Status);
    /// Stream DESKUI: whether phones can reach the library now, and from where (the window's badge).
    "phone-reach" => PhoneReachEvent(crate::mobile::PhoneReach);
    /// A message to show briefly (Mac menu actions).
    "toast" => ToastEvent(String);
    /// A file or folder to open (Explorer menu, shotseer:// link, Finder), and the view a link asked
    /// for: answer with `ack_open`.
    "open-path" => OpenPathEvent(crate::open::OpenRequest);
    /// A tool run (or install) moved on: photos done of how many, the stage, download bytes.
    /// Stream UICLUB: "Apply a look" to a selection moved on (a photo done, or the run ended).
    "looks-progress" => LooksProgressEvent(crate::looks::LooksProgress);
    "tool-progress" => ToolProgressEvent(crate::tools::ToolProgress);
    /// A tool run (or install) ended.
    "tool-done" => ToolDoneEvent(crate::tools::ToolDone);
    /// A Nexxara sign-in ended (approved, refused, expired or cancelled).
    "publish-sign-in" => PublishSignInEvent(crate::publish::SignInDone);
    /// A publish moved on: photos done of how many, the stage, the current file's bytes.
    "publish-progress" => PublishProgressEvent(shotseer::publish::Progress);
    /// A publish ended (finished, cancelled or stopped): each photo's result.
    "publish-done" => PublishDoneEvent(shotseer::publish::Report);
    /// Live publishing while tethering (stream LIVEPUB): each frame's state, the counts, a problem.
    "publish-live" => PublishLiveEvent(shotseer::publish::live::LiveStatus);
    "import-progress" => ImportProgressEvent(ProgressDto);
    "import-done" => ImportDoneEvent(DoneDto);
    "merge-progress" => MergeProgressEvent(ProgressDto);
    "merge-done" => MergeDoneEvent(MergeDone);
    /// Photos exported so far, of how many.
    "export-progress" => ExportProgressEvent(usize, usize);
    /// A photo's edit was saved (any route: the panel, undo, paste, Remove dust, match): the shot's key
    /// file and the stamp its thumbnails are now drawn with (`Shot.edit_stamp`; None: no edit).
    "edit-saved" => EditSavedEvent(String, Option<String>);
    /// A photo's person mask was settled in the background (the person cut-out landed, or failed
    /// for good, ADR 0032): the photo; its person matte may have changed.
    "matte-ready" => MatteReadyEvent(String);
    /// Photos done by "Remove dust" on a day, of how many.
    "dust-progress" => DustProgressEvent(usize, usize);
    /// Shots indexed so far, of how many; (0, 0) when the indexer stops.
    "ai-progress" => AiProgressEvent(usize, usize);
    /// G-X5: clips indexed by what's in them (this run, in one library): searches can look again.
    "clips-indexed" => ClipsIndexedEvent(usize);
    /// People: photos looked at so far, of how many; (0, 0) when the run stops.
    "people-progress" => PeopleProgressEvent(usize, usize);
    /// People: persons, names or faces changed (a run finished, a correction).
    "people-changed" => PeopleChangedEvent(());
    /// A day's face checks finished in the background (the day's folder).
    "cull-faces" => CullFacesEvent(String);
    /// Stream E (J3-12): how far a day's analysis is: the day folder, the stage ("focus", "faces"),
    /// photos done and of how many. Sent at most every 150 ms per stage, and at the end of each.
    "cull-progress" => CullProgressEvent(String, String, usize, usize);
    /// The tether importer brought in a batch.
    "tether-batch" => TetherBatchEvent(shotseer::tether::Batch);
    /// The camera finished uploading a file, over FTP or USB (its name).
    "tether-received" => TetherReceivedEvent(String);
    /// Cameras on USB changed (plugged in or out, a shot received or failed).
    "tether-usb" => TetherUsbEvent(shotseer::tether::usb::UsbStatus);
    /// What the tether bar says changed: a camera logged in or out, a login was refused or locked
    /// out, a shot arrived or stalled, the port couldn't be opened, a USB camera came or went.
    "tether-status" => TetherStatusEvent(shotseer::tether::TetherStatus);
    /// Photos moved or renamed outside Shotseer got their edits back (the quiet note to show).
    "reattached" => ReattachedEvent(String);
    /// A Lightroom sidecar wasn't created because Lightroom's catalog already has the photo (J6-02):
    /// the photo, so the UI can ask once (Settings `xmp.in_catalog`).
    "lightroom-held" => LightroomHeldEvent(String);
    /// A Lightroom sidecar that followed a mark or edit couldn't be written (J6-03): (photo, why).
    "lightroom-failed" => LightroomFailedEvent(String, String);
    /// Main library: what the sync server did.
    "sync-server" => SyncServerEvent(shotseer::sync::ServerEvent);
    "sync-error" => SyncErrorEvent(String);
    "sync-progress" => SyncProgressEvent(SyncProgress);
    "sync-done" => SyncDoneEvent(SyncDone);
    /// Travel machine: its main library appeared on the network (its name).
    "main-found" => MainFoundEvent(String);
    /// Downloading the app update, percent.
    "app-update-progress" => AppUpdateProgressEvent(i16);
    "app-update-error" => AppUpdateErrorEvent(String);
    "updates-available" => UpdatesAvailableEvent(shotseer::api::Available);
    "components-progress" => ComponentsProgressEvent(ComponentProgress);
    "components-done" => ComponentsDoneEvent(ComponentsDone);
    /// stream ONBOARD (J1-07): the window's first close: say that Shotseer keeps running (the text
    /// says where its icon is) and ask whether to hide or quit.
    "first-close" => FirstCloseEvent(String);
}
