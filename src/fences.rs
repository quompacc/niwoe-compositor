//! Programs hand over a picture while the graphics card still draws it. It is
//! taken only once it is finished, or a half one could be seen.

use smithay::reexports::calloop::Interest;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, Resource};
use smithay::wayland::compositor::{
    BufferAssignment, CompositorHandler, SurfaceAttributes, add_blocker, add_pre_commit_hook,
    with_states,
};
use smithay::wayland::dmabuf::get_dmabuf;
use smithay::wayland::drm_syncobj::{DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState};

use crate::state::State;

impl DrmSyncobjHandler for State {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.protocols.sync.as_mut()
    }
}

/// Before anything of this surface is taken, wait for its picture.
pub fn watch(surface: &WlSurface) {
    add_pre_commit_hook::<State, _>(surface, |state, _, surface| {
        let (buffer, point) = with_states(surface, |states| {
            let mut sync = states.cached_state.get::<DrmSyncobjCachedState>();
            let point = sync.pending().acquire_point.clone();
            let mut given = states.cached_state.get::<SurfaceAttributes>();
            let buffer = match &given.pending().buffer {
                Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).ok().cloned(),
                _ => None,
            };
            (buffer, point)
        });
        let (Some(buffer), Some(client)) = (buffer, surface.client()) else {
            return;
        };
        if let Some((blocker, source)) = point.and_then(|p| p.generate_blocker().ok()) {
            let added = state.events.insert_source(source, move |(), _, state| {
                state.finished(&client);
                Ok(())
            });
            if added.is_ok() {
                add_blocker(surface, blocker);
            }
        } else if let Ok((blocker, source)) = buffer.generate_blocker(Interest::READ) {
            let added = state.events.insert_source(source, move |(), _, state| {
                state.finished(&client);
                Ok(())
            });
            if added.is_ok() {
                add_blocker(surface, blocker);
            }
        }
    });
}

impl State {
    fn finished(&mut self, client: &Client) {
        let display = self.display.clone();
        let about = self.client_compositor_state(client);
        about.blocker_cleared(self, &display);
    }
}
