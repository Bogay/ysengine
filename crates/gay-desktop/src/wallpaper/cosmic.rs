//! Which windows are over the wallpaper on COSMIC, from its `zcosmic_overlap_notify_v1`.

use super::wayland::State;
use smithay_client_toolkit as sctk;
use sctk::reexports::client::globals::GlobalList;
use sctk::reexports::client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use sctk::reexports::protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1};
use sctk::reexports::protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1};
use sctk::shell::wlr_layer::{LayerSurface, SurfaceKind};
use protocol::zcosmic_overlap_notification_v1::{self, ZcosmicOverlapNotificationV1};
use protocol::zcosmic_overlap_notify_v1::ZcosmicOverlapNotifyV1;

/// The protocol's Rust, made from its XML file in this folder.
mod protocol {
    use smithay_client_toolkit::reexports::client as wayland_client;
    use smithay_client_toolkit::reexports::protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1;
    use smithay_client_toolkit::reexports::protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

    pub mod __interfaces {
        use smithay_client_toolkit::reexports::client as wayland_client;
        use smithay_client_toolkit::reexports::protocols::ext::foreign_toplevel_list::v1::client::__interfaces::*;
        use smithay_client_toolkit::reexports::protocols_wlr::layer_shell::v1::client::__interfaces::*;
        use wayland_client::backend as wayland_backend;
        wayland_scanner::generate_interfaces!("src/wallpaper/cosmic-overlap-notify-unstable-v1.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("src/wallpaper/cosmic-overlap-notify-unstable-v1.xml");
}

pub(super) struct Cosmic {
    notify: ZcosmicOverlapNotifyV1,
    /// The compositor names a window only to a client that lists the windows.
    _windows: ExtForeignToplevelListV1,
}

impl Cosmic {
    /// None on any other desktop.
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<State>) -> Option<Cosmic> {
        let notify = globals.bind(qh, 1..=1, ()).ok()?;
        Some(Cosmic { notify, _windows: globals.bind(qh, 1..=1, ()).ok()? })
    }

    /// Keep `State::over` up to date for this surface, until the watch is dropped.
    pub fn watch(&self, layer: &LayerSurface, qh: &QueueHandle<State>) -> Watch {
        let SurfaceKind::Wlr(l) = layer.kind() else { return Watch(None) };
        Watch(Some(self.notify.notify_on_overlap(l, qh, ())))
    }
}

#[derive(Debug)]
pub(super) struct Watch(Option<ZcosmicOverlapNotificationV1>);

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(w) = &self.0 {
            w.destroy();
        }
    }
}

impl Dispatch<ZcosmicOverlapNotificationV1, ()> for State {
    fn event(st: &mut Self, _: &ZcosmicOverlapNotificationV1, e: zcosmic_overlap_notification_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            zcosmic_overlap_notification_v1::Event::ToplevelEnter { toplevel, .. } => {
                st.over.insert(toplevel.id());
            }
            zcosmic_overlap_notification_v1::Event::ToplevelLeave { toplevel } => {
                st.over.remove(&toplevel.id());
            }
            // Panels and docks are over every wallpaper.
            _ => {}
        }
    }
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(st: &mut Self, w: &ExtForeignToplevelHandleV1, e: ext_foreign_toplevel_handle_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let ext_foreign_toplevel_handle_v1::Event::Closed = e {
            st.over.remove(&w.id());
            w.destroy();
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(_: &mut Self, _: &ExtForeignToplevelListV1, _: ext_foreign_toplevel_list_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZcosmicOverlapNotifyV1, ()> for State {
    fn event(_: &mut Self, _: &ZcosmicOverlapNotifyV1, _: <ZcosmicOverlapNotifyV1 as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
